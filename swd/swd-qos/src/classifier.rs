// SPDX-License-Identifier: Apache-2.0
use crate::NUM_QUEUES;

/// DSCP (0..=63) to traffic class (0..=7) map. Queue index equals the TC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Classifier {
    map: [u8; 64],
}

impl Default for Classifier {
    /// Spec default: DSCP 26 -> TC 3, DSCP 48 -> TC 6, everything else TC 0.
    fn default() -> Self {
        let mut map = [0u8; 64];
        map[26] = 3;
        map[48] = 6;
        Self { map }
    }
}

impl Classifier {
    /// Builds a classifier from a full map. Returns `None` if any TC is out of range.
    pub fn new(map: [u8; 64]) -> Option<Self> {
        map.iter()
            .all(|&t| usize::from(t) < NUM_QUEUES)
            .then_some(Self { map })
    }

    /// Sets one entry. Returns false (and changes nothing) if `dscp > 63` or `tc > 7`.
    pub fn set(&mut self, dscp: u8, tc: u8) -> bool {
        if dscp > 63 || usize::from(tc) >= NUM_QUEUES {
            return false;
        }
        self.map[usize::from(dscp)] = tc;
        true
    }

    /// Traffic class for a DSCP value (upper bits are masked off).
    pub fn tc(&self, dscp: u8) -> u8 {
        self.map[usize::from(dscp & 63)]
    }

    /// Egress queue for a DSCP value (queue = TC).
    pub fn queue(&self, dscp: u8) -> usize {
        usize::from(self.tc(dscp))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn defaults() {
        let c = Classifier::default();
        assert_eq!(c.tc(26), 3);
        assert_eq!(c.tc(48), 6);
        for d in (0..64).filter(|d| *d != 26 && *d != 48) {
            assert_eq!(c.tc(d), 0);
        }
    }

    #[test]
    fn rejects_bad_input() {
        let mut c = Classifier::default();
        assert!(!c.set(64, 1));
        assert!(!c.set(1, 8));
        assert!(c.set(1, 7));
        assert_eq!(c.queue(1), 7);
        let mut m = [0u8; 64];
        m[5] = 8;
        assert!(Classifier::new(m).is_none());
    }

    proptest! {
        #[test]
        fn queue_always_in_range(d in any::<u8>()) {
            prop_assert!(Classifier::default().queue(d) < NUM_QUEUES);
        }
    }
}
