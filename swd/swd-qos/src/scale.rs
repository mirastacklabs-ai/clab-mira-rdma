// SPDX-License-Identifier: Apache-2.0
//! Scale profiles (spec p3-lossless section 6): buffer time is preserved, so
//! `sim_bytes = real_bytes * sim_speed / real_speed`. Profiles are data; callers select one by name.

/// Scales a real-switch byte quantity to the simulated port speed (rounded to nearest).
pub fn scale_bytes(real_bytes: u64, sim_speed_mbps: u64, real_speed_mbps: u64) -> u64 {
    let n = u128::from(real_bytes) * u128::from(sim_speed_mbps);
    let d = u128::from(real_speed_mbps.max(1));
    ((n + d / 2) / d) as u64
}

/// PFC headroom per lossless PG: `2 * MTU + (cable_delay + response_time) * rate`, in bytes.
/// Times are in ns and `cable_delay_ns` is the round-trip propagation; `rate_mbps` is the sim rate.
pub fn headroom_bytes(mtu: u32, cable_delay_ns: u64, response_time_ns: u64, rate_mbps: u64) -> u64 {
    // bytes = ns * (Mb/s) / 8000
    let t = u128::from(cable_delay_ns) + u128::from(response_time_ns);
    let bw = (t * u128::from(rate_mbps)).div_ceil(8000) as u64;
    2 * u64::from(mtu) + bw
}

/// A named model of a real switch class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScaleProfile {
    /// Profile name (`DEVICE_METADATA.scale_profile`).
    pub name: &'static str,
    /// Real port speed (Mb/s) the numbers below refer to.
    pub real_speed_mbps: u64,
    /// Real shared packet buffer of the whole switch, bytes.
    pub real_shared_buffer_bytes: u64,
    /// Round-trip cable propagation delay used for headroom, ns.
    pub cable_delay_ns: u64,
    /// Peer response time for headroom, ns. For the userspace data plane this is much larger than ASIC
    /// hardware (documented in the labs), because swd reacts per batch.
    pub response_time_ns: u64,
    /// Default `dynamic_th` for lossless PGs.
    pub default_dynamic_th: i8,
    /// Share of the shared buffer given to the ingress lossless pool, percent (rest is the egress lossy pool).
    pub ingress_pool_pct: u8,
}

/// Generic 400G-class switch, 64 MiB shared buffer.
pub const PROFILE_400G: ScaleProfile = ScaleProfile {
    name: "400G",
    real_speed_mbps: 400_000,
    real_shared_buffer_bytes: 64 << 20,
    cable_delay_ns: 1_000,
    response_time_ns: 50_000,
    default_dynamic_th: 0,
    ingress_pool_pct: 50,
};

/// All built-in profiles.
pub const PROFILES: &[ScaleProfile] = &[PROFILE_400G];

impl ScaleProfile {
    /// Looks a profile up by name.
    pub fn by_name(name: &str) -> Option<&'static ScaleProfile> {
        PROFILES.iter().find(|p| p.name == name)
    }

    /// Scales any real byte quantity to `sim_speed_mbps`.
    pub fn scale(&self, real_bytes: u64, sim_speed_mbps: u64) -> u64 {
        scale_bytes(real_bytes, sim_speed_mbps, self.real_speed_mbps)
    }

    /// Total shared buffer in sim bytes.
    pub fn shared_buffer_bytes(&self, sim_speed_mbps: u64) -> u64 {
        self.scale(self.real_shared_buffer_bytes, sim_speed_mbps)
    }

    /// `(ingress lossless pool, egress lossy pool)` in sim bytes.
    pub fn pools(&self, sim_speed_mbps: u64) -> (u64, u64) {
        let total = self.shared_buffer_bytes(sim_speed_mbps);
        let ing = total * u64::from(self.ingress_pool_pct.min(100)) / 100;
        (ing, total - ing)
    }

    /// Headroom per lossless PG in sim bytes.
    pub fn headroom(&self, mtu: u32, sim_speed_mbps: u64) -> u64 {
        headroom_bytes(
            mtu,
            self.cable_delay_ns,
            self.response_time_ns,
            sim_speed_mbps,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn spec_numbers() {
        let p = &PROFILE_400G;
        assert_eq!(p.shared_buffer_bytes(1000) / 1000, 167); // ~168 KB
        assert_eq!(p.shared_buffer_bytes(200) / 1000, 33); // ~34 KB
        let (i, e) = p.pools(1000);
        assert_eq!(i + e, p.shared_buffer_bytes(1000));
        // 2*1500 + 51 us * 1 Gb/s / 8 = 3000 + 6375
        assert_eq!(p.headroom(1500, 1000), 9375);
        assert_eq!(ScaleProfile::by_name("400G"), Some(&PROFILE_400G));
        assert_eq!(ScaleProfile::by_name("x"), None);
    }

    proptest! {
        #[test]
        fn scale_preserves_buffer_time(real in 0u64..1<<36, sim in 1u64..=100_000) {
            let b = scale_bytes(real, sim, 400_000);
            // buffer time = bytes*8/speed; equal up to rounding of half a byte.
            let lhs = u128::from(b) * 400_000;
            let rhs = u128::from(real) * u128::from(sim);
            prop_assert!(lhs.abs_diff(rhs) <= 200_000);
        }

        #[test]
        fn headroom_monotone(mtu in 64u32..9300, t in 0u64..1_000_000, r1 in 1u64..100_000, r2 in 1u64..100_000) {
            let (lo, hi) = (r1.min(r2), r1.max(r2));
            prop_assert!(headroom_bytes(mtu, t, 0, lo) <= headroom_bytes(mtu, t, 0, hi));
            prop_assert!(headroom_bytes(mtu, t, 0, lo) >= 2 * u64::from(mtu));
        }
    }
}
