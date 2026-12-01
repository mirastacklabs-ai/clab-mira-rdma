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
