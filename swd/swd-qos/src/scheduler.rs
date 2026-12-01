// SPDX-License-Identifier: Apache-2.0
use crate::NUM_QUEUES;

/// Scheduling class of one queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchedKind {
    /// Served before any DWRR queue; higher queue index wins among strict queues.
    Strict,
    /// Deficit round robin with this weight (quantum = weight x MTU). Weight 0 is treated as 1.
    Dwrr(u32),
}

/// Strict-priority then DWRR queue selection.
#[derive(Clone, Debug)]
pub struct Scheduler {
    kinds: [SchedKind; NUM_QUEUES],
    mtu: u32,
    deficit: [u64; NUM_QUEUES],
    cursor: usize,
    /// DWRR queue currently being served (its quantum for this round was already added).
    current: Option<usize>,
}

impl Scheduler {
    /// New scheduler.
    pub fn new(kinds: [SchedKind; NUM_QUEUES], mtu: u32) -> Self {
        Self {
            kinds,
            mtu: mtu.max(1),
            deficit: [0; NUM_QUEUES],
            cursor: 0,
            current: None,
        }
    }

    /// Replaces the kind of one queue (resets its deficit).
    pub fn set_kind(&mut self, q: usize, kind: SchedKind) {
        self.kinds[q] = kind;
        self.deficit[q] = 0;
        if self.current == Some(q) {
            self.current = None;
        }
    }

    fn quantum(&self, q: usize) -> u64 {
        match self.kinds[q] {
            SchedKind::Dwrr(w) => u64::from(w.max(1)) * u64::from(self.mtu),
            SchedKind::Strict => 0,
        }
    }

    /// Picks the queue to serve. `heads[q]` is the head frame length of queue `q` (0 = empty).
    /// Charges the DWRR deficit for the chosen frame; the caller must dequeue from that queue.
    pub fn select(&mut self, heads: &[u32; NUM_QUEUES]) -> Option<usize> {
        for q in (0..NUM_QUEUES).rev() {
            if self.kinds[q] == SchedKind::Strict && heads[q] > 0 {
                return Some(q);
            }
        }
        let backlogged =
            |s: &Self, q: usize| matches!(s.kinds[q], SchedKind::Dwrr(_)) && heads[q] > 0;
        if !(0..NUM_QUEUES).any(|q| backlogged(self, q)) {
            self.deficit = [0; NUM_QUEUES];
            self.current = None;
            return None;
        }
        loop {
            if let Some(q) = self.current {
                if backlogged(self, q) && self.deficit[q] >= u64::from(heads[q]) {
                    self.deficit[q] -= u64::from(heads[q]);
                    return Some(q);
                }
                if heads[q] == 0 {
                    self.deficit[q] = 0;
                }
                self.current = None;
                self.cursor = (q + 1) % NUM_QUEUES;
            } else {
                let q = (0..NUM_QUEUES)
                    .map(|i| (self.cursor + i) % NUM_QUEUES)
                    .find(|&q| backlogged(self, q))
                    .expect("a backlogged DWRR queue exists");
                for i in 0..NUM_QUEUES {
                    if !backlogged(self, i) {
                        self.deficit[i] = 0;
                    }
                }
                self.deficit[q] += self.quantum(q);
                self.current = Some(q);
            }
        }
    }
}
