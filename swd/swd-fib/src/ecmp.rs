// SPDX-License-Identifier: Apache-2.0
//! Seeded ECMP hash over the IPv4 5-tuple.

/// The flow identity used for next-hop selection (ports are 0 for non-TCP/UDP).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FiveTuple {
    pub src: u32,
    pub dst: u32,
    pub proto: u8,
    pub sport: u16,
    pub dport: u16,
}

fn mix(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Deterministic 32-bit hash of the tuple, keyed by `seed`.
pub fn ecmp_hash(seed: u32, t: &FiveTuple) -> u32 {
    let a = (u64::from(t.src) << 32) | u64::from(t.dst);
    let b = (u64::from(t.proto) << 32) | (u64::from(t.sport) << 16) | u64::from(t.dport);
    let h = mix(a ^ mix(u64::from(seed) ^ 0x9e37_79b9_7f4a_7c15));
    (mix(h ^ b) >> 32) as u32
}

/// Which tuple fields enter the hash (`ECMP.hash_fields`). Precomputed on config reload; the default is all five.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HashFields {
    pub src_ip: bool,
    pub dst_ip: bool,
    pub proto: bool,
    pub src_port: bool,
    pub dst_port: bool,
}

impl Default for HashFields {
    fn default() -> Self {
        Self {
            src_ip: true,
            dst_ip: true,
            proto: true,
            src_port: true,
            dst_port: true,
        }
    }
}

impl HashFields {
    /// Build from the validated field names (`src_ip`, `dst_ip`, `proto`, `src_port`, `dst_port`).
    /// Unknown names are ignored (the config layer rejects them); an empty list hashes nothing.
    pub fn from_names<S: AsRef<str>>(names: &[S]) -> Self {
        let has = |n: &str| names.iter().any(|x| x.as_ref() == n);
        Self {
            src_ip: has("src_ip"),
            dst_ip: has("dst_ip"),
            proto: has("proto"),
            src_port: has("src_port"),
            dst_port: has("dst_port"),
        }
    }

    /// The tuple with excluded fields zeroed.
    #[inline]
    pub fn apply(&self, t: &FiveTuple) -> FiveTuple {
        FiveTuple {
            src: if self.src_ip { t.src } else { 0 },
            dst: if self.dst_ip { t.dst } else { 0 },
            proto: if self.proto { t.proto } else { 0 },
            sport: if self.src_port { t.sport } else { 0 },
            dport: if self.dst_port { t.dport } else { 0 },
        }
    }
}

/// [`ecmp_hash`] over only the configured fields.
#[inline]
pub fn ecmp_hash_fields(seed: u32, f: &HashFields, t: &FiveTuple) -> u32 {
    ecmp_hash(seed, &f.apply(t))
}

/// Map a hash onto `0..n` (`n > 0`) without modulo bias to the low bits.
pub fn ecmp_pick(hash: u32, n: usize) -> usize {
    ((u64::from(hash) * n as u64) >> 32) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn tuple() -> impl Strategy<Value = FiveTuple> {
        (
            any::<u32>(),
            any::<u32>(),
            any::<u8>(),
            any::<u16>(),
            any::<u16>(),
        )
            .prop_map(|(src, dst, proto, sport, dport)| FiveTuple {
                src,
                dst,
                proto,
                sport,
                dport,
            })
    }

    proptest! {
        #[test]
        fn pick_in_range(h in any::<u32>(), n in 1usize..64) {
            prop_assert!(ecmp_pick(h, n) < n);
        }

        #[test]
        fn deterministic(seed in any::<u32>(), t in tuple()) {
            prop_assert_eq!(ecmp_hash(seed, &t), ecmp_hash(seed, &t));
        }
    }

    proptest! {
        #[test]
        fn default_fields_equal_full_hash(seed in any::<u32>(), t in tuple()) {
            prop_assert_eq!(ecmp_hash_fields(seed, &HashFields::default(), &t), ecmp_hash(seed, &t));
        }

        #[test]
        fn excluded_fields_do_not_change_hash(
            seed in any::<u32>(), t in tuple(), u in tuple(),
            mask in 0u8..32,
        ) {
            let f = HashFields {
                src_ip: mask & 1 != 0,
                dst_ip: mask & 2 != 0,
                proto: mask & 4 != 0,
                src_port: mask & 8 != 0,
                dst_port: mask & 16 != 0,
            };
            // u takes t's values on included fields and its own on excluded ones.
            let v = FiveTuple {
                src: if f.src_ip { t.src } else { u.src },
                dst: if f.dst_ip { t.dst } else { u.dst },
                proto: if f.proto { t.proto } else { u.proto },
                sport: if f.src_port { t.sport } else { u.sport },
                dport: if f.dst_port { t.dport } else { u.dport },
            };
            prop_assert_eq!(ecmp_hash_fields(seed, &f, &t), ecmp_hash_fields(seed, &f, &v));
        }
    }

    #[test]
    fn included_field_changes_pick() {
        let t = FiveTuple {
            src: 1,
            dst: 2,
            proto: 17,
            sport: 100,
            dport: 4791,
        };
        let ips = HashFields::from_names(&["src_ip", "dst_ip"]);
        // IPs only: every source port lands on the same path.
        let picks: std::collections::HashSet<_> = (1000..1200u16)
            .map(|sp| ecmp_pick(ecmp_hash_fields(7, &ips, &FiveTuple { sport: sp, ..t }), 4))
            .collect();
        assert_eq!(picks.len(), 1);
        // Adding src_port spreads them.
        let sp = HashFields::from_names(&["src_ip", "dst_ip", "src_port"]);
        let picks: std::collections::HashSet<_> = (1000..1200u16)
            .map(|p| ecmp_pick(ecmp_hash_fields(7, &sp, &FiveTuple { sport: p, ..t }), 4))
            .collect();
        assert_eq!(picks.len(), 4);
        assert!(
            HashFields::from_names(&["src_ip", "dst_ip", "proto", "src_port", "dst_port"])
                == HashFields::default()
        );
    }

    #[test]
    fn spreads_over_two_paths() {
        let mut c = [0u32; 2];
        for sport in 1000..3000u16 {
            let t = FiveTuple {
                src: 0x0a01_0101,
                dst: 0x0a02_0201,
                proto: 17,
                sport,
                dport: 4791,
            };
            c[ecmp_pick(ecmp_hash(7, &t), 2)] += 1;
        }
        assert!(c[0] > 800 && c[1] > 800, "{c:?}");
    }

    #[test]
    fn seed_changes_mapping() {
        let t = FiveTuple {
            src: 1,
            dst: 2,
            proto: 6,
            sport: 3,
            dport: 4,
        };
        assert!((0..16u32).any(|s| ecmp_hash(s, &t) != ecmp_hash(0, &t)));
    }
}
