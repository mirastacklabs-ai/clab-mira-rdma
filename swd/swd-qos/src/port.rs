// SPDX-License-Identifier: Apache-2.0
use std::collections::VecDeque;

use crate::NUM_QUEUES;
use crate::scheduler::{SchedKind, Scheduler};
use crate::shaper::Shaper;
use crate::wred::{Decision, Rng, WredProfile};

/// What the queues need to know about a packet descriptor.
pub trait Descriptor {
    /// Frame length in bytes.
    fn frame_len(&self) -> u32;
    /// True if the IP header is ECN-capable (ECT(0) or ECT(1)).
    fn ect(&self) -> bool;
    /// Marks the packet CE (the caller fixes the checksum when it transmits).
    fn set_ce(&mut self);
}

/// Per-queue configuration.
#[derive(Clone, Copy, Debug)]
pub struct QueueConfig {
    /// Tail-drop threshold in bytes.
    pub max_bytes: u64,
    /// Scheduling class.
    pub sched: SchedKind,
    /// Optional WRED/ECN profile.
    pub wred: Option<WredProfile>,
}

impl Default for QueueConfig {
    fn default() -> Self {
        Self {
            max_bytes: 256 * 1024,
            sched: SchedKind::Dwrr(1),
            wred: None,
        }
    }
}

/// Per-port configuration.
#[derive(Clone, Debug)]
pub struct PortConfig {
    /// Sim speed in Mb/s.
    pub speed_mbps: u64,
    /// MTU in bytes (DWRR quantum unit).
    pub mtu: u32,
    /// Shaper burst in bytes (default 2 x MTU).
    pub burst_bytes: u32,
    /// Pre-allocated descriptor slots per queue; a full ring tail-drops (`DropReason::RingFull`).
    pub ring_slots: usize,
    /// Queue configs.
    pub queues: [QueueConfig; NUM_QUEUES],
}

impl Default for PortConfig {
    /// Spec defaults: 1000 Mb/s, MTU 1500, every queue DWRR weight 1 / 256 KiB, queue 6 strict.
    fn default() -> Self {
        let mut queues = [QueueConfig::default(); NUM_QUEUES];
        queues[6].sched = SchedKind::Strict;
        Self {
            speed_mbps: 1000,
            mtu: 1500,
            burst_bytes: 3000,
            ring_slots: 4096,
            queues,
        }
    }
}

/// Why a packet was dropped on enqueue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropReason {
    /// Queue bytes + frame would exceed `max_bytes`.
    Tail,
    /// Dropped by the WRED profile.
    Wred,
    /// Descriptor ring has no free slot.
    RingFull,
}

/// Result of an enqueue; dropped descriptors are handed back so the caller can recycle the frame.
#[derive(Debug)]
pub enum Enqueue<D> {
    /// Queued unchanged.
    Queued,
    /// Queued and marked CE.
    Marked,
    /// Not queued.
    Dropped(DropReason, D),
}

/// Per-queue counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueueCounters {
    /// Packets accepted (including CE-marked ones).
    pub enq_pkts: u64,
    /// Bytes accepted.
    pub enq_bytes: u64,
    /// Packets dequeued.
    pub deq_pkts: u64,
    /// Bytes dequeued.
    pub deq_bytes: u64,
    /// Tail drops (packets).
    pub drops_tail: u64,
    /// WRED drops (packets).
    pub drops_wred: u64,
    /// Ring-full drops (packets).
    pub drops_ring_full: u64,
    /// Packets marked CE.
    pub ecn_marked: u64,
}

#[derive(Debug)]
struct Queue<D> {
    ring: VecDeque<D>,
    bytes: u64,
    counters: QueueCounters,
}

/// One egress port: 8 queues, scheduler and shaper.
#[derive(Debug)]
pub struct EgressPort<D> {
    cfg: PortConfig,
    queues: [Queue<D>; NUM_QUEUES],
    sched: Scheduler,
    shaper: Shaper,
    ring_slots: usize,
    /// Bit `q` set: queue `q` is held by a PFC pause and skipped by the scheduler.
    paused: u8,
}

impl<D: Descriptor> EgressPort<D> {
    /// Builds the port, pre-allocating every ring.
    pub fn new(cfg: PortConfig) -> Self {
        let kinds = std::array::from_fn(|q| cfg.queues[q].sched);
        let slots = cfg.ring_slots;
        Self {
            queues: std::array::from_fn(|_| Queue {
                ring: VecDeque::with_capacity(slots),
                bytes: 0,
                counters: QueueCounters::default(),
            }),
            sched: Scheduler::new(kinds, cfg.mtu),
            shaper: Shaper::new(cfg.speed_mbps, cfg.burst_bytes),
            ring_slots: slots,
            paused: 0,
            cfg,
        }
    }

    /// Replaces the configuration (speed, scheduler, thresholds, WRED) in place. Queued descriptors and counters
    /// are kept, so an applied config never loses in-flight frames.
    pub fn reconfigure(&mut self, cfg: PortConfig) {
        let kinds = std::array::from_fn(|q| cfg.queues[q].sched);
        self.sched = Scheduler::new(kinds, cfg.mtu);
        self.shaper = Shaper::new(cfg.speed_mbps, cfg.burst_bytes);
        self.ring_slots = cfg.ring_slots;
        self.cfg = cfg;
    }

    /// Sets or clears the WRED profile of a queue.
    pub fn set_wred(&mut self, q: usize, wred: Option<WredProfile>) {
        self.cfg.queues[q].wred = wred;
    }

    /// Enqueues `d` on queue `q` (spec section 3, "Enqueue").
    pub fn enqueue(&mut self, q: usize, mut d: D, rng: &mut impl Rng) -> Enqueue<D> {
        let qc = self.cfg.queues[q];
        let queue = &mut self.queues[q];
        let len = u64::from(d.frame_len());
        if queue.bytes + len > qc.max_bytes {
            queue.counters.drops_tail += 1;
            return Enqueue::Dropped(DropReason::Tail, d);
        }
        let decision = qc
            .wred
            .map_or(Decision::Enqueue, |w| w.decide(queue.bytes, d.ect(), rng));
        if decision == Decision::Drop {
            queue.counters.drops_wred += 1;
            return Enqueue::Dropped(DropReason::Wred, d);
        }
        if queue.ring.len() >= self.ring_slots {
            queue.counters.drops_ring_full += 1;
            return Enqueue::Dropped(DropReason::RingFull, d);
        }
        let marked = decision == Decision::Mark;
        if marked {
            d.set_ce();
            queue.counters.ecn_marked += 1;
        }
        queue.bytes += len;
        queue.counters.enq_pkts += 1;
        queue.counters.enq_bytes += len;
        queue.ring.push_back(d);
        if marked {
            Enqueue::Marked
        } else {
            Enqueue::Queued
        }
    }

    /// Dequeues the next frame allowed at `now_ns` (shaper, then strict, then DWRR).
    pub fn dequeue(&mut self, now_ns: u64) -> Option<(usize, D)> {
        let mut heads = [0u32; NUM_QUEUES];
        let mut any = false;
        for (i, (h, q)) in heads.iter_mut().zip(&self.queues).enumerate() {
            *h = if self.paused >> i & 1 == 1 {
                0
            } else {
                q.ring.front().map_or(0, |d| d.frame_len().max(1))
            };
            any |= *h > 0;
        }
        if !any || !self.shaper.eligible(now_ns) {
            return None;
        }
        let q = self.sched.select(&heads)?;
        let queue = &mut self.queues[q];
        let d = queue.ring.pop_front()?;
        let len = d.frame_len();
        queue.bytes -= u64::from(len);
        queue.counters.deq_pkts += 1;
        queue.counters.deq_bytes += u64::from(len);
        self.shaper.consume(len);
        Some((q, d))
    }

    /// Sets the PFC-paused queue mask (bit `q` = queue `q`). Paused queues keep their frames but are never
    /// selected by the scheduler.
    pub fn set_paused_mask(&mut self, mask: u8) {
        self.paused = mask;
    }

    /// True if some queue that is not paused holds a frame.
    pub fn has_unpaused(&self) -> bool {
        self.queues
            .iter()
            .enumerate()
            .any(|(i, q)| self.paused >> i & 1 == 0 && !q.ring.is_empty())
    }

    /// Removes the oldest frame of queue `q` without scheduling or counting it as transmitted (watchdog drop).
    pub fn pop_queue(&mut self, q: usize) -> Option<D> {
        let queue = &mut self.queues[q];
        let d = queue.ring.pop_front()?;
        queue.bytes -= u64::from(d.frame_len());
        Some(d)
    }

    /// Earliest time a frame can be dequeued, or `None` if no unpaused queue holds a frame.
    pub fn next_eligible(&mut self, now_ns: u64) -> Option<u64> {
        if !self.has_unpaused() {
            return None;
        }
        Some(self.shaper.next_eligible(now_ns))
    }

    /// True if no queue holds a frame.
    pub fn is_empty(&self) -> bool {
        self.queues.iter().all(|q| q.ring.is_empty())
    }

    /// Bytes currently queued on `q`.
    pub fn queue_bytes(&self, q: usize) -> u64 {
        self.queues[q].bytes
    }

    /// Packets currently queued on `q`.
    pub fn queue_pkts(&self, q: usize) -> usize {
        self.queues[q].ring.len()
    }

    /// Counters of `q`.
    pub fn counters(&self, q: usize) -> QueueCounters {
        self.queues[q].counters
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::wred::XorShift64Star;
    use proptest::prelude::*;

    #[derive(Clone, Debug)]
    struct Pkt {
        len: u32,
        ect: bool,
        ce: bool,
    }

    impl Descriptor for Pkt {
        fn frame_len(&self) -> u32 {
            self.len
        }
        fn ect(&self) -> bool {
            self.ect
        }
        fn set_ce(&mut self) {
            self.ce = true;
        }
    }

    fn pkt(len: u32) -> Pkt {
        Pkt {
            len,
            ect: true,
            ce: false,
        }
    }

    fn all_dwrr(weights: [u32; NUM_QUEUES]) -> PortConfig {
        let mut c = PortConfig::default();
        for (q, w) in weights.iter().enumerate() {
            c.queues[q].sched = if *w == 0 {
                SchedKind::Strict
            } else {
                SchedKind::Dwrr(*w)
            };
            c.queues[q].max_bytes = 10_000_000;
        }
        c
    }

    proptest! {
        #[test]
        fn dwrr_byte_shares_match_weights(
            weights in proptest::collection::vec(1u32..=8, 2..=8),
            sizes in proptest::collection::vec(64u32..=1500, 256),
        ) {
            let mut w = [1u32; NUM_QUEUES];
            let n = weights.len();
            w[..n].copy_from_slice(&weights);
            let mut cfg = all_dwrr(w);
            for qc in &mut cfg.queues[n..] { qc.sched = SchedKind::Dwrr(1); }
            let mut p = EgressPort::new(cfg);
            let mut rng = XorShift64Star::new(7);
            let mut k = 0usize;
            let mut next_len = || { k += 1; sizes[k % sizes.len()] };
            for q in 0..n { for _ in 0..8 { let _ = p.enqueue(q, pkt(next_len()), &mut rng); } }
            let mut served = [0u64; NUM_QUEUES];
            let mut t = 0u64;
            for _ in 0..30_000 {
                let (q, d) = p.dequeue(t).expect("backlogged");
                served[q] += u64::from(d.len);
                let _ = p.enqueue(q, pkt(next_len()), &mut rng);
                t = p.next_eligible(t).unwrap();
            }
            let total: u64 = served[..n].iter().sum();
            let wsum: u32 = weights.iter().sum();
            for q in 0..n {
                let share = served[q] as f64 / total as f64;
                let want = f64::from(weights[q]) / f64::from(wsum);
                prop_assert!((share - want).abs() <= 0.05 * want, "q{} share {} want {}", q, share, want);
            }
        }

        #[test]
        fn strict_always_preempts_dwrr(
            ops in proptest::collection::vec((0usize..NUM_QUEUES, 64u32..=1500, any::<bool>()), 1..400),
        ) {
            let mut cfg = PortConfig::default();
            cfg.speed_mbps = 1_000_000;
            cfg.queues[5].sched = SchedKind::Strict;
            for q in &mut cfg.queues { q.max_bytes = 10_000_000; }
            let mut p = EgressPort::new(cfg);
            let mut rng = XorShift64Star::new(1);
            let mut t = 0u64;
            for (q, len, deq) in ops {
                let _ = p.enqueue(q, pkt(len), &mut rng);
                if deq {
                    let want = [6usize, 5].into_iter().find(|&s| p.queue_pkts(s) > 0);
                    t += 1_000_000;
                    if let (Some((got, _)), Some(w)) = (p.dequeue(t), want) {
                        prop_assert_eq!(got, w);
                    }
                }
            }
        }

        #[test]
        fn conservation_and_occupancy_bound(
            ops in proptest::collection::vec((0usize..NUM_QUEUES, 64u32..=1500, 0u8..3, any::<bool>()), 1..600),
            max in 1_500u64..30_000,
            seed: u64,
        ) {
            let mut cfg = PortConfig::default();
            cfg.ring_slots = 32;
            for q in &mut cfg.queues {
                q.max_bytes = max;
                q.wred = Some(WredProfile { ecn: true, wred: true, min_bytes: max / 4, max_bytes: max / 2, max_prob_pct: 50 });
            }
            let mut p = EgressPort::new(cfg);
            let mut rng = XorShift64Star::new(seed);
            let mut t = 0u64;
            for (q, len, kind, deq) in ops {
                let d = Pkt { len, ect: kind != 0, ce: false };
                let _ = p.enqueue(q, d, &mut rng);
                if deq { t += 20_000; let _ = p.dequeue(t); }
                for q in 0..NUM_QUEUES {
                    prop_assert!(p.queue_bytes(q) <= max);
                    let c = p.counters(q);
                    prop_assert_eq!(c.enq_pkts, c.deq_pkts + p.queue_pkts(q) as u64);
                    prop_assert_eq!(c.enq_bytes, c.deq_bytes + p.queue_bytes(q));
                }
            }
        }

        #[test]
        fn ect_never_wred_dropped_with_ecn(lens in proptest::collection::vec(64u32..=1500, 1..300), seed: u64) {
            let mut cfg = PortConfig::default();
            cfg.queues[3].wred = Some(WredProfile { ecn: true, wred: true, min_bytes: 1000, max_bytes: 5000, max_prob_pct: 100 });
            let mut p = EgressPort::new(cfg);
            let mut rng = XorShift64Star::new(seed);
            for len in lens { let _ = p.enqueue(3, pkt(len), &mut rng); }
            prop_assert_eq!(p.counters(3).drops_wred, 0);
        }
    }

    #[test]
    fn tail_drop_and_marking() {
        let mut cfg = PortConfig::default();
        cfg.queues[3].max_bytes = 4500;
        cfg.queues[3].wred = Some(WredProfile {
            ecn: true,
            wred: false,
            min_bytes: 1000,
            max_bytes: 3000,
            max_prob_pct: 10,
        });
        let mut p = EgressPort::new(cfg);
        let mut rng = XorShift64Star::new(3);
        assert!(matches!(p.enqueue(3, pkt(1500), &mut rng), Enqueue::Queued)); // depth 0
        assert!(matches!(
            p.enqueue(3, pkt(1500), &mut rng),
            Enqueue::Queued | Enqueue::Marked
        )); // 1500
        assert!(matches!(p.enqueue(3, pkt(1500), &mut rng), Enqueue::Marked)); // 3000 >= max
        let r = p.enqueue(3, pkt(1500), &mut rng); // 4500 + 1500 > 4500
        assert!(matches!(r, Enqueue::Dropped(DropReason::Tail, _)));
        let c = p.counters(3);
        assert_eq!((c.drops_tail, c.enq_pkts), (1, 3));
        assert!(c.ecn_marked >= 1);
    }

    #[test]
    fn ring_full_hands_descriptor_back() {
        let mut cfg = PortConfig::default();
        cfg.ring_slots = 2;
        let mut p = EgressPort::new(cfg);
        let mut rng = XorShift64Star::new(3);
        for _ in 0..2 {
            assert!(matches!(p.enqueue(0, pkt(64), &mut rng), Enqueue::Queued));
        }
        assert!(matches!(
            p.enqueue(0, pkt(64), &mut rng),
            Enqueue::Dropped(DropReason::RingFull, _)
        ));
    }

    #[test]
    fn paused_queue_is_skipped_and_can_be_drained() {
        let mut cfg = PortConfig::default();
        cfg.speed_mbps = 1_000_000;
        let mut p = EgressPort::new(cfg);
        let mut rng = XorShift64Star::new(5);
        for _ in 0..3 {
            let _ = p.enqueue(3, pkt(1000), &mut rng);
            let _ = p.enqueue(0, pkt(500), &mut rng);
        }
        p.set_paused_mask(1 << 3);
        let mut t = 1_000_000;
        let mut got = vec![];
        while let Some((q, _)) = p.dequeue(t) {
            got.push(q);
            t += 1_000_000;
        }
        assert_eq!(got, vec![0, 0, 0], "only the unpaused queue is served");
        assert!(!p.has_unpaused() && !p.is_empty());
        assert_eq!(p.next_eligible(t), None, "nothing eligible while paused");
        p.set_paused_mask(0);
        assert!(p.has_unpaused());
        assert!(p.pop_queue(3).is_some());
        assert_eq!(p.queue_bytes(3), 2000);
        assert!(p.dequeue(t + 1_000_000).is_some());
    }

    #[test]
    fn shaper_gates_dequeue() {
        let mut p = EgressPort::new(PortConfig::default());
        let mut rng = XorShift64Star::new(3);
        for _ in 0..10 {
            let _ = p.enqueue(0, pkt(1500), &mut rng);
        }
        let mut n = 0;
        while p.dequeue(0).is_some() {
            n += 1;
        }
        assert!((1..10).contains(&n), "burst bounded, got {n}");
        let t = p.next_eligible(0).unwrap();
        assert!(t > 0 && p.dequeue(t).is_some());
    }
}
