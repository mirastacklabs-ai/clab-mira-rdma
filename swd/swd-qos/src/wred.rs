// SPDX-License-Identifier: Apache-2.0

/// Source of randomness, injected so tests are deterministic.
pub trait Rng {
    /// Uniform 32-bit sample.
    fn next_u32(&mut self) -> u32;
}

/// Small deterministic PRNG (xorshift64*), good enough for WRED sampling.
#[derive(Clone, Debug)]
pub struct XorShift64Star(u64);

impl XorShift64Star {
    /// Seeds the generator (a zero seed is replaced by a constant).
    pub fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    }
}

impl Rng for XorShift64Star {
    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }
}

/// WRED/ECN outcome for one arriving packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Enqueue unchanged.
    Enqueue,
    /// Enqueue and mark CE.
    Mark,
    /// Drop.
    Drop,
}

/// WRED/ECN profile (spec section 3, "Enqueue").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WredProfile {
    /// ECT packets are marked CE instead of dropped.
    pub ecn: bool,
    /// Non-marked packets are dropped by WRED.
    pub wred: bool,
    /// Below this instantaneous depth: always enqueue.
    pub min_bytes: u64,
    /// At or above this depth: always act (mark or drop).
    pub max_bytes: u64,
    /// Probability (percent, 0..=100) reached at `max_bytes`.
    pub max_prob_pct: u8,
}

impl WredProfile {
    /// Decides on the instantaneous queue `depth` (bytes already queued).
    /// Draws from `rng` only between `min_bytes` and `max_bytes`.
    pub fn decide(&self, depth: u64, ect: bool, rng: &mut impl Rng) -> Decision {
        if depth < self.min_bytes {
            return Decision::Enqueue;
        }
        let act = if depth >= self.max_bytes {
            true
        } else {
            // P(act) = pct/100 * (depth-min)/(max-min); compare sample/2^32 against it exactly.
            let num = u128::from(self.max_prob_pct.min(100)) * u128::from(depth - self.min_bytes);
            let den = 100 * u128::from(self.max_bytes - self.min_bytes);
            u128::from(rng.next_u32()) * den < (num << 32)
        };
        if !act {
            Decision::Enqueue
        } else if ect && self.ecn {
            Decision::Mark
        } else if self.wred {
            Decision::Drop
        } else {
            Decision::Enqueue
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn profile() -> impl Strategy<Value = WredProfile> {
        (
            any::<bool>(),
            any::<bool>(),
            0u64..100_000,
            1u64..100_000,
            1u8..=100,
        )
            .prop_map(|(ecn, wred, min, span, p)| WredProfile {
                ecn,
                wred,
                min_bytes: min,
                max_bytes: min + span,
                max_prob_pct: p,
            })
    }

    proptest! {
        #[test]
        fn below_min_always_enqueues(p in profile(), ect: bool, seed: u64) {
            prop_assume!(p.min_bytes > 0);
            let mut r = XorShift64Star::new(seed);
            let depth = seed % p.min_bytes;
            prop_assert_eq!(p.decide(depth, ect, &mut r), Decision::Enqueue);
        }

        #[test]
        fn at_or_above_max_acts(p in profile(), extra in 0u64..1_000_000, seed: u64) {
            let mut r = XorShift64Star::new(seed);
            let d = p.max_bytes + extra;
            let want_ect = if p.ecn { Decision::Mark } else if p.wred { Decision::Drop } else { Decision::Enqueue };
            let want_non = if p.wred { Decision::Drop } else { Decision::Enqueue };
            prop_assert_eq!(p.decide(d, true, &mut r), want_ect);
            prop_assert_eq!(p.decide(d, false, &mut r), want_non);
        }

        #[test]
        fn ect_never_dropped_when_ecn_on(mut p in profile(), depth in 0u64..300_000, seed: u64) {
            p.ecn = true;
            let mut r = XorShift64Star::new(seed);
            prop_assert_ne!(p.decide(depth, true, &mut r), Decision::Drop);
        }

        #[test]
        fn mark_rate_matches_linear_probability(
            min in 0u64..50_000, span in 1_000u64..50_000, frac in 5u64..95, pct in 10u8..=100, seed: u64,
        ) {
            let p = WredProfile { ecn: true, wred: false, min_bytes: min, max_bytes: min + span, max_prob_pct: pct };
            let depth = min + span * frac / 100;
            let expect = f64::from(pct) / 100.0 * ((depth - min) as f64 / span as f64);
            let n = 20_000u32;
            let mut r = XorShift64Star::new(seed);
            let marks = (0..n).filter(|_| p.decide(depth, true, &mut r) == Decision::Mark).count() as f64;
            let sigma = (f64::from(n) * expect * (1.0 - expect)).sqrt().max(1.0);
            prop_assert!((marks - f64::from(n) * expect).abs() <= 6.0 * sigma + 2.0,
                "marks {} expect {}", marks, f64::from(n) * expect);
        }
    }

    #[test]
    fn non_ect_in_zone_drops_only_with_wred() {
        let mut p = WredProfile {
            ecn: true,
            wred: false,
            min_bytes: 0,
            max_bytes: 100,
            max_prob_pct: 100,
        };
        let mut r = XorShift64Star::new(1);
        assert_eq!(p.decide(100, false, &mut r), Decision::Enqueue);
        p.wred = true;
        assert_eq!(p.decide(100, false, &mut r), Decision::Drop);
    }
}
