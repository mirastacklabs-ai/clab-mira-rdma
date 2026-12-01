// SPDX-License-Identifier: Apache-2.0

/// Preamble + inter-frame gap bytes counted on the wire for every frame.
pub const WIRE_OVERHEAD: u32 = 20;

/// Scaling: tokens are held in (bytes x 8000) so that `speed` Mb/s is exactly `speed` tokens per ns.
const SCALE: i128 = 8000;

/// Token-bucket shaper. Sending is allowed while the balance is non-negative; the cost of a frame
/// (len + 20 B) may drive it negative (debt), which keeps the long-run rate exact.
#[derive(Clone, Debug)]
pub struct Shaper {
    speed_mbps: u64,
    cap: i128,
    tokens: i128,
    last_ns: Option<u64>,
}

impl Shaper {
    /// New shaper at `speed_mbps` with a burst of `burst_bytes` (starts full).
    pub fn new(speed_mbps: u64, burst_bytes: u32) -> Self {
        let cap = i128::from(burst_bytes) * SCALE;
        Self {
            speed_mbps,
            cap,
            tokens: cap,
            last_ns: None,
        }
    }

    fn refill(&mut self, now_ns: u64) {
        if let Some(last) = self.last_ns {
            let dt = now_ns.saturating_sub(last);
            self.tokens =
                (self.tokens + i128::from(dt) * i128::from(self.speed_mbps)).min(self.cap);
        }
        self.last_ns = Some(self.last_ns.map_or(now_ns, |l| l.max(now_ns)));
    }

    /// True if a frame may be sent at `now_ns`.
    pub fn eligible(&mut self, now_ns: u64) -> bool {
        self.refill(now_ns);
        self.tokens >= 0
    }

    /// Earliest time (ns) at which a frame may be sent; `u64::MAX` if the speed is 0.
    pub fn next_eligible(&mut self, now_ns: u64) -> u64 {
        self.refill(now_ns);
        if self.tokens >= 0 {
            return now_ns;
        }
        if self.speed_mbps == 0 {
            return u64::MAX;
        }
        let s = i128::from(self.speed_mbps);
        let wait = (-self.tokens + s - 1) / s;
        u64::try_from(i128::from(now_ns) + wait).unwrap_or(u64::MAX)
    }

    /// Charges a frame of `frame_len` bytes (plus wire overhead). Call after `eligible` returned true.
    pub fn consume(&mut self, frame_len: u32) {
        self.tokens -= i128::from(frame_len + WIRE_OVERHEAD) * SCALE;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn long_run_rate_within_1pct(
            speed in 10u64..100_000, sizes in proptest::collection::vec(64u32..=1500, 20_000),
        ) {
            let mut s = Shaper::new(speed, 3000);
            let mut t = 0u64;
            let mut bytes = 0u128;
            for len in sizes {
                t = s.next_eligible(t);
                prop_assert!(s.eligible(t));
                s.consume(len);
                bytes += u128::from(len + WIRE_OVERHEAD);
            }
            // bytes*8000 / (t*speed) == 1 at the exact rate.
            let ratio = (bytes * 8000) as f64 / (t as f64 * speed as f64);
            prop_assert!((0.99..=1.01).contains(&ratio), "ratio {}", ratio);
        }
    }

    #[test]
    fn zero_speed_never_eligible_after_burst() {
        let mut s = Shaper::new(0, 100);
        assert!(s.eligible(0));
        s.consume(1500);
        assert_eq!(s.next_eligible(10), u64::MAX);
    }

    #[test]
    fn burst_is_bounded() {
        let mut s = Shaper::new(1000, 3000);
        assert!(s.eligible(0));
        // After a long idle period the balance is capped at the burst.
        assert!(s.eligible(10_000_000_000));
        s.consume(1500);
        s.consume(1500);
        s.consume(1500);
        assert!(!s.eligible(10_000_000_000));
    }
}
