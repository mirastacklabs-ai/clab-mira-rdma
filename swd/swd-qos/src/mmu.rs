// SPDX-License-Identifier: Apache-2.0
//! Shared-buffer MMU (spec p3-lossless section 2): pure accounting, no I/O, no allocation per packet.
//!
//! Three pools: a shared **ingress lossless** pool (per-PG shared bytes), an **egress lossy** pool and an
//! **egress lossless** pool (per-queue shared bytes; a queue charges the pool matching its `lossless` flag).
//! Every PG and queue also has a reserved minimum (`size`) outside the pools.
//! The egress lossless pool is accounting only (SONiC `egress_lossless_pool`, D37): lossless frames are gated at
//! ingress (PG thresholds, PFC, headroom), so egress never refuses them, and their backlog can never take space
//! from lossy queues (queue 0 control traffic) as it did when both shared one pool.
//! Lossless PGs additionally own `xoff` bytes of headroom that sit outside the pool.
//!
//! Integration (mira-swd): [`Mmu::admit`] on ingress with `(ingress port, PG, egress port, queue, len)`;
//! on `Ok` keep the [`Ticket`] next to the descriptor; on dequeue or any later drop call [`Mmu::release`].
//! Both return an optional [`PgTransition`] that drives `PfcPortTx::set_xoff` (see `pfc`). Thresholds depend on
//! pool free bytes, so call [`Mmu::poll_pg`] from a timer to re-evaluate PGs that saw no event.

/// Number of priority groups per port.
pub const NUM_PGS: usize = 8;
const NQ: usize = crate::NUM_QUEUES;

/// Admission threshold of a PG or queue on its pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Threshold {
    /// `alpha * pool_free`, `alpha = 2^dynamic_th` (SONiC), `dynamic_th` in -7..=3.
    Dynamic(i8),
    /// Fixed number of shared bytes.
    Static(u64),
}

/// Maximum shared bytes allowed by `th` when the pool has `free` bytes free. Monotone in `free`
/// and in `dynamic_th`.
pub fn threshold_limit(th: Threshold, free: u64) -> u64 {
    match th {
        Threshold::Static(b) => b,
        Threshold::Dynamic(d) => {
            let d = d.clamp(-7, 3);
            if d >= 0 {
                free.saturating_mul(1 << d)
            } else {
                free >> (-d)
            }
        }
    }
}

/// Per (ingress port, PG) profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PgConfig {
    /// Lossless PGs are gated by the ingress pool + headroom and generate XOFF/XON; lossy PGs are only counted.
    pub lossless: bool,
    /// Reserved minimum, not taken from the pool.
    pub size: u64,
    /// Shared-pool threshold.
    pub th: Threshold,
    /// Headroom bytes available after XOFF.
    pub xoff: u64,
    /// Static profiles: XON when shared usage is below this.
    pub xon: u64,
    /// Dynamic profiles: XON when shared usage is below `threshold - xon_offset`.
    pub xon_offset: u64,
}

impl Default for PgConfig {
    fn default() -> Self {
        Self {
            lossless: false,
            size: 0,
            th: Threshold::Dynamic(0),
            xoff: 0,
            xon: 0,
            xon_offset: 0,
        }
    }
}

/// Per (egress port, queue) profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueMmuConfig {
    /// Lossless queues are never dropped at egress (ingress PG accounting protects them) and charge the egress
    /// lossless pool instead of the lossy one.
    pub lossless: bool,
    /// Reserved minimum, not taken from the pool.
    pub size: u64,
    /// Shared-pool threshold (lossy queues).
    pub th: Threshold,
    /// Absolute cap on the queue's total bytes (lossy queues).
    pub max_bytes: u64,
}

impl Default for QueueMmuConfig {
    fn default() -> Self {
        Self {
            lossless: false,
            size: 0,
            th: Threshold::Dynamic(0),
            max_bytes: u64::MAX,
        }
    }
}

/// Why the MMU refused a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MmuDrop {
    /// Lossless PG: shared threshold reached and headroom exhausted (the "lossless violation").
    HeadroomOverflow,
    /// Lossy queue above its dynamic/static threshold (or the egress pool is empty).
    EgressThreshold,
    /// Lossy queue above its absolute `max_bytes`.
    EgressQueueCap,
}

/// Where the ingress bytes of an admitted frame were charged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IngressCharge {
    /// Fully within reserved/shared (below XOFF).
    Shared,
    /// At least part went into headroom (PG is, or just became, XOFF).
    Headroom,
}

/// Proof of a charge; hand it back to [`Mmu::release`]. Small and `Copy`: store it in the descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
    ing_port: u16,
    pg: u8,
    eg_port: u16,
    queue: u8,
    ing_reserved: u32,
    ing_shared: u32,
    ing_headroom: u32,
    eg_reserved: u32,
    eg_shared: u32,
    /// Egress shared bytes were charged to the egress lossless pool.
    eg_lossless: bool,
}

impl Ticket {
    /// Frame length charged.
    pub fn len(&self) -> u32 {
        self.ing_reserved + self.ing_shared + self.ing_headroom
    }
    /// Never true (zero-length frames are not admitted meaningfully); present for clippy symmetry.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// PG state change to turn into a PFC frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PgTransition {
    /// Ingress port.
    pub port: usize,
    /// Priority group.
    pub pg: usize,
    /// `true` = entered XOFF (send pause), `false` = back to XON (send quanta 0).
    pub xoff: bool,
}

/// Successful admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Admitted {
    /// Charge to release later.
    pub ticket: Ticket,
    /// Shared vs headroom.
    pub charge: IngressCharge,
    /// XOFF/XON edge of the ingress PG caused by this admission.
    pub transition: Option<PgTransition>,
}

/// Snapshot of a PG's accounting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PgStats {
    /// Reserved bytes in use.
    pub reserved: u64,
    /// Shared-pool bytes in use.
    pub shared: u64,
    /// Headroom bytes in use.
    pub headroom: u64,
    /// Peak of the sum since last clear.
    pub peak: u64,
    /// Peak headroom since last clear.
    pub peak_headroom: u64,
    /// PG currently in XOFF.
    pub xoff: bool,
    /// Lifetime `HeadroomOverflow` drops.
    pub headroom_overflow: u64,
}

impl PgStats {
    /// Total resident bytes charged to the PG.
    pub fn bytes(&self) -> u64 {
        self.reserved + self.shared + self.headroom
    }
}

/// Snapshot of a queue's accounting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueueStats {
    /// Reserved bytes in use.
    pub reserved: u64,
    /// Shared-pool bytes in use.
    pub shared: u64,
    /// Peak total since last clear.
    pub peak: u64,
    /// Lifetime threshold drops.
    pub drops_threshold: u64,
    /// Lifetime cap drops.
    pub drops_cap: u64,
}

impl QueueStats {
    /// Total resident bytes charged to the queue.
    pub fn bytes(&self) -> u64 {
        self.reserved + self.shared
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Pool {
    size: u64,
    used: u64,
    peak: u64,
}

impl Pool {
    fn free(&self) -> u64 {
        self.size.saturating_sub(self.used)
    }
    fn add(&mut self, b: u64) {
        self.used += b;
        self.peak = self.peak.max(self.used);
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Pg {
    cfg: PgConfig,
    s: PgStats,
}

#[derive(Clone, Copy, Debug, Default)]
struct Q {
    cfg: QueueMmuConfig,
    s: QueueStats,
}

/// The MMU for one switch (all ports).
#[derive(Clone, Debug)]
pub struct Mmu {
    ports: usize,
    ingress: Pool,
    egress: Pool,
    egress_lossless: Pool,
    pgs: Vec<Pg>,
    queues: Vec<Q>,
    accounting_errors: u64,
}

impl Mmu {
    /// New MMU with `ports` ports and the given pool sizes (sim bytes). All PGs/queues start default
    /// (lossy, dynamic alpha 1, no reserve); configure with [`Mmu::set_pg`] / [`Mmu::set_queue`].
    pub fn new(ports: usize, ingress_pool: u64, egress_pool: u64) -> Self {
        Self {
            ports,
            ingress: Pool {
                size: ingress_pool,
                ..Pool::default()
            },
            egress: Pool {
                size: egress_pool,
                ..Pool::default()
            },
            egress_lossless: Pool::default(),
            pgs: vec![Pg::default(); ports * NUM_PGS],
            queues: vec![Q::default(); ports * NQ],
            accounting_errors: 0,
        }
    }

    /// Number of ports.
    pub fn ports(&self) -> usize {
        self.ports
    }

    /// Resizes the pools; resident bytes are kept (free saturates at 0). The egress lossless pool size is
    /// informational (watermark percentages): it never refuses a frame.
    pub fn set_pools(&mut self, ingress_pool: u64, egress_pool: u64, egress_lossless_pool: u64) {
        self.ingress.size = ingress_pool;
        self.egress.size = egress_pool;
        self.egress_lossless.size = egress_lossless_pool;
    }

    /// Replaces a PG profile; resident bytes and state are kept (apply while traffic is flowing).
    pub fn set_pg(&mut self, port: usize, pg: usize, cfg: PgConfig) {
        self.pgs[port * NUM_PGS + pg].cfg = cfg;
    }

    /// Replaces a queue profile; resident bytes are kept.
    pub fn set_queue(&mut self, port: usize, q: usize, cfg: QueueMmuConfig) {
        self.queues[port * NQ + q].cfg = cfg;
    }

    /// Admits a frame of `len` bytes from ingress `(port, pg)` towards egress `(eg_port, q)`.
    /// Charges both sides atomically (nothing is charged on `Err`).
    pub fn admit(
        &mut self,
        port: usize,
        pg: usize,
        eg_port: usize,
        q: usize,
        len: u32,
    ) -> Result<Admitted, MmuDrop> {
        let l = u64::from(len);
        let pgi = port * NUM_PGS + pg;
        let qi = eg_port * NQ + q;

        // Ingress plan: (reserved, shared, headroom).
        let g = self.pgs[pgi];
        let (ir, is, ih) = if !g.cfg.lossless {
            (l, 0, 0)
        } else {
            let r = l.min(g.cfg.size.saturating_sub(g.s.reserved));
            let rest = l - r;
            if rest == 0 {
                (r, 0, 0)
            } else {
                let lim = threshold_limit(g.cfg.th, self.ingress.free());
                if g.s.shared + rest <= lim && rest <= self.ingress.free() && !g.s.xoff {
                    (r, rest, 0)
                } else if g.s.headroom + rest <= g.cfg.xoff {
                    (r, 0, rest)
                } else {
                    self.pgs[pgi].s.headroom_overflow += 1;
                    return Err(MmuDrop::HeadroomOverflow);
                }
            }
        };

        // Egress plan: (reserved, shared).
        let e = self.queues[qi];
        let er = l.min(e.cfg.size.saturating_sub(e.s.reserved));
        let erest = l - er;
        if !e.cfg.lossless {
            if e.s.bytes() + l > e.cfg.max_bytes {
                self.queues[qi].s.drops_cap += 1;
                return Err(MmuDrop::EgressQueueCap);
            }
            let lim = threshold_limit(e.cfg.th, self.egress.free());
            if erest > 0 && (e.s.shared + erest > lim || erest > self.egress.free()) {
                self.queues[qi].s.drops_threshold += 1;
                return Err(MmuDrop::EgressThreshold);
            }
        }

        // Commit.
        let g = &mut self.pgs[pgi];
        g.s.reserved += ir;
        g.s.shared += is;
        g.s.headroom += ih;
        g.s.peak = g.s.peak.max(g.s.bytes());
        g.s.peak_headroom = g.s.peak_headroom.max(g.s.headroom);
        self.ingress.add(is);
        let e = &mut self.queues[qi];
        let eg_lossless = e.cfg.lossless;
        e.s.reserved += er;
        e.s.shared += erest;
        e.s.peak = e.s.peak.max(e.s.bytes());
        if eg_lossless {
            self.egress_lossless.add(erest);
        } else {
            self.egress.add(erest);
        }

        let transition = self.eval_pg(pgi);
        Ok(Admitted {
            ticket: Ticket {
                ing_port: port as u16,
                pg: pg as u8,
                eg_port: eg_port as u16,
                queue: q as u8,
                ing_reserved: ir as u32,
                ing_shared: is as u32,
                ing_headroom: ih as u32,
                eg_reserved: er as u32,
                eg_shared: erest as u32,
                eg_lossless,
            },
            charge: if ih > 0 {
                IngressCharge::Headroom
            } else {
                IngressCharge::Shared
            },
            transition,
        })
    }

    /// Releases a charge (dequeue or drop after admission). Returns the XON edge it may cause.
    ///
    /// Ingress side: the frame's bytes come off the PG's counters pooled per PG, in the order
    /// headroom, shared, reserved (not per the ticket's split). While a PG is XOFF every arrival is charged
    /// to headroom, so headroom frames are the newest in the FIFO; releasing per ticket would only reach
    /// XON after the whole backlog drained. Real MMUs drain headroom first for the same reason. The
    /// ingress pool's `used` follows exactly what comes off `shared`. Underflow saturates at 0 and is
    /// counted in [`Mmu::accounting_errors`] (debug builds assert).
    pub fn release(&mut self, t: Ticket) -> Option<PgTransition> {
        let pgi = usize::from(t.ing_port) * NUM_PGS + usize::from(t.pg);
        let qi = usize::from(t.eg_port) * NQ + usize::from(t.queue);
        let mut err = false;
        let g = &mut self.pgs[pgi];
        let mut left = u64::from(t.len());
        let h = left.min(g.s.headroom);
        g.s.headroom -= h;
        left -= h;
        let sh = left.min(g.s.shared);
        g.s.shared -= sh;
        left -= sh;
        let r = left.min(g.s.reserved);
        g.s.reserved -= r;
        left -= r;
        err |= left > 0;
        self.ingress.used = match self.ingress.used.checked_sub(sh) {
            Some(v) => v,
            None => {
                err = true;
                0
            }
        };
        let e = &mut self.queues[qi];
        for (cur, d) in [
            (&mut e.s.reserved, u64::from(t.eg_reserved)),
            (&mut e.s.shared, u64::from(t.eg_shared)),
        ] {
            *cur = match cur.checked_sub(d) {
                Some(v) => v,
                None => {
                    err = true;
                    0
                }
            };
        }
        let pool = if t.eg_lossless {
            &mut self.egress_lossless
        } else {
            &mut self.egress
        };
        pool.used = match pool.used.checked_sub(u64::from(t.eg_shared)) {
            Some(v) => v,
            None => {
                err = true;
                0
            }
        };
        if err {
            self.accounting_errors += 1;
            debug_assert!(false, "MMU accounting underflow on release");
        }
        self.eval_pg(pgi)
    }

    /// Lifetime count of release underflows (should stay 0; non-zero means an accounting bug).
    pub fn accounting_errors(&self) -> u64 {
        self.accounting_errors
    }

    /// Re-evaluates a PG's XOFF/XON state (thresholds move with pool free bytes).
    pub fn poll_pg(&mut self, port: usize, pg: usize) -> Option<PgTransition> {
        self.eval_pg(port * NUM_PGS + pg)
    }

    fn eval_pg(&mut self, pgi: usize) -> Option<PgTransition> {
        let g = self.pgs[pgi];
        if !g.cfg.lossless {
            return None;
        }
        let lim = threshold_limit(g.cfg.th, self.ingress.free());
        let flip = if !g.s.xoff {
            g.s.headroom > 0 || (g.s.shared > 0 && g.s.shared >= lim)
        } else {
            let on = match g.cfg.th {
                Threshold::Dynamic(_) => lim.saturating_sub(g.cfg.xon_offset),
                Threshold::Static(_) => g.cfg.xon,
            };
            g.s.headroom == 0 && (g.s.shared == 0 || g.s.shared < on)
        };
        if !flip {
            return None;
        }
        let xoff = !g.s.xoff;
        self.pgs[pgi].s.xoff = xoff;
        Some(PgTransition {
            port: pgi / NUM_PGS,
            pg: pgi % NUM_PGS,
            xoff,
        })
    }

    /// PG accounting snapshot.
    pub fn pg_stats(&self, port: usize, pg: usize) -> PgStats {
        self.pgs[port * NUM_PGS + pg].s
    }

    /// Queue accounting snapshot.
    pub fn queue_stats(&self, port: usize, q: usize) -> QueueStats {
        self.queues[port * NQ + q].s
    }

    /// `(used, peak, size)` of the ingress lossless pool.
    pub fn ingress_pool(&self) -> (u64, u64, u64) {
        (self.ingress.used, self.ingress.peak, self.ingress.size)
    }

    /// `(used, peak, size)` of the egress lossy pool.
    pub fn egress_pool(&self) -> (u64, u64, u64) {
        (self.egress.used, self.egress.peak, self.egress.size)
    }

    /// `(used, peak, size)` of the egress lossless pool (accounting only, never refuses a frame).
    pub fn egress_lossless_pool(&self) -> (u64, u64, u64) {
        (
            self.egress_lossless.used,
            self.egress_lossless.peak,
            self.egress_lossless.size,
        )
    }

    /// Resets all peak watermarks to the current values.
    pub fn clear_peaks(&mut self) {
        for g in &mut self.pgs {
            g.s.peak = g.s.bytes();
            g.s.peak_headroom = g.s.headroom;
        }
        for q in &mut self.queues {
            q.s.peak = q.s.bytes();
        }
        self.ingress.peak = self.ingress.used;
        self.egress.peak = self.egress.used;
        self.egress_lossless.peak = self.egress_lossless.used;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn lossless_pg(size: u64, th: Threshold, xoff: u64) -> PgConfig {
        PgConfig {
            lossless: true,
            size,
            th,
            xoff,
            xon: 0,
            xon_offset: 1000,
        }
    }

    #[test]
    fn reserved_then_shared_then_headroom_then_drop() {
        let mut m = Mmu::new(2, 10_000, 10_000);
        m.set_pg(0, 3, lossless_pg(1000, Threshold::Static(3000), 2000));
        m.set_queue(
            1,
            3,
            QueueMmuConfig {
                lossless: true,
                ..Default::default()
            },
        );
        let mut xoff_seen = false;
        let mut tickets = vec![];
        for _ in 0..8 {
            match m.admit(0, 3, 1, 3, 1000) {
                Ok(a) => {
                    xoff_seen |= a.transition.is_some_and(|t| t.xoff);
                    tickets.push(a.ticket);
                }
                Err(e) => {
                    assert_eq!(e, MmuDrop::HeadroomOverflow);
                    break;
                }
            }
        }
        // 1000 reserved + 3000 shared + 2000 headroom = 6 frames, 7th drops.
        assert_eq!(tickets.len(), 6);
        assert!(xoff_seen);
        let s = m.pg_stats(0, 3);
        assert_eq!((s.reserved, s.shared, s.headroom), (1000, 3000, 2000));
        assert_eq!(s.headroom_overflow, 1);
        let mut xon = false;
        for t in tickets {
            xon |= m.release(t).is_some_and(|t| !t.xoff);
        }
        assert!(xon);
        assert_eq!(m.pg_stats(0, 3).bytes(), 0);
        assert_eq!(m.ingress_pool().0, 0);
    }

    #[test]
    fn lossy_queue_drops_at_dynamic_threshold() {
        let mut m = Mmu::new(1, 0, 3000);
        m.set_queue(
            0,
            0,
            QueueMmuConfig {
                th: Threshold::Dynamic(0),
                ..Default::default()
            },
        );
        // alpha=1: admits while shared+len <= free.
        assert!(m.admit(0, 0, 0, 0, 1000).is_ok()); // limit 3000
        assert!(m.admit(0, 0, 0, 0, 1000).is_ok()); // limit 2000, shared 1000+1000
        assert_eq!(
            m.admit(0, 0, 0, 0, 1000).unwrap_err(),
            MmuDrop::EgressThreshold
        );
    }

    #[test]
    fn lossless_backlog_never_reduces_lossy_admission() {
        // Egress lossy pool of 3000; the lossless queue 3 holds 100x that and still queue 0 gets in (D37).
        let mut m = Mmu::new(2, 1_000_000, 3000);
        m.set_pools(1_000_000, 3000, 1_000_000);
        m.set_pg(0, 3, lossless_pg(0, Threshold::Static(1_000_000), 0));
        m.set_queue(
            1,
            3,
            QueueMmuConfig {
                lossless: true,
                ..Default::default()
            },
        );
        m.set_queue(
            1,
            0,
            QueueMmuConfig {
                th: Threshold::Dynamic(0),
                ..Default::default()
            },
        );
        let mut held = vec![];
        for _ in 0..200 {
            held.push(m.admit(0, 3, 1, 3, 1500).unwrap().ticket);
        }
        assert_eq!(m.egress_lossless_pool().0, 300_000);
        assert_eq!(m.egress_pool().0, 0);
        assert_eq!(m.queue_stats(1, 3).drops_threshold, 0);
        let a = m
            .admit(0, 0, 1, 0, 1500)
            .expect("queue 0 admitted despite lossless backlog");
        assert_eq!(m.egress_pool().0, 1500);
        assert_eq!(m.queue_stats(1, 0).drops_threshold, 0);
        m.release(a.ticket);
        for t in held {
            m.release(t);
        }
        assert_eq!(m.egress_lossless_pool().0 + m.egress_pool().0, 0);
        assert_eq!(m.egress_lossless_pool().1, 300_000);
        assert_eq!(m.accounting_errors(), 0);
    }

    #[test]
    fn queue_cap_applies() {
        let mut m = Mmu::new(1, 0, 100_000);
        m.set_queue(
            0,
            1,
            QueueMmuConfig {
                max_bytes: 1500,
                ..Default::default()
            },
        );
        assert!(m.admit(0, 0, 0, 1, 1000).is_ok());
        assert_eq!(
            m.admit(0, 0, 0, 1, 1000).unwrap_err(),
            MmuDrop::EgressQueueCap
        );
    }

    #[test]
    fn watermarks_and_clear() {
        let mut m = Mmu::new(1, 10_000, 10_000);
        let a = m.admit(0, 0, 0, 0, 500).unwrap();
        let b = m.admit(0, 0, 0, 0, 500).unwrap();
        m.release(a.ticket);
        m.release(b.ticket);
        assert_eq!(m.queue_stats(0, 0).peak, 1000);
        assert_eq!(m.pg_stats(0, 0).peak, 1000);
        assert_eq!(m.egress_pool().1, 1000);
        m.clear_peaks();
        assert_eq!(m.queue_stats(0, 0).peak, 0);
        assert_eq!(m.egress_pool().1, 0);
    }

    #[test]
    fn hysteresis_no_flap_within_xon_offset() {
        let mut m = Mmu::new(2, 100_000, 100_000);
        let mut cfg = lossless_pg(0, Threshold::Static(4000), 10_000);
        cfg.xon = 3000;
        m.set_pg(0, 3, cfg);
        m.set_queue(
            1,
            3,
            QueueMmuConfig {
                lossless: true,
                ..Default::default()
            },
        );
        let mut ts = vec![];
        for _ in 0..4 {
            ts.push(m.admit(0, 3, 1, 3, 1000).unwrap());
        }
        assert!(ts[3].transition.is_some_and(|t| t.xoff)); // shared reached 4000
        assert!(m.release(ts[3].ticket).is_none()); // 3000 not below xon 3000
        assert!(m.release(ts[2].ticket).is_some_and(|t| !t.xoff)); // 2000 < 3000
    }

    #[test]
    fn xon_fires_mid_drain_not_when_empty() {
        // Static 4000 shared, xon 2500, headroom 6000: fill to XOFF with headroom frames at the tail.
        let mut m = Mmu::new(2, 100_000, 100_000);
        let mut cfg = lossless_pg(0, Threshold::Static(4000), 6000);
        cfg.xon = 2500;
        m.set_pg(0, 3, cfg);
        m.set_queue(
            1,
            3,
            QueueMmuConfig {
                lossless: true,
                ..Default::default()
            },
        );
        let mut fifo = std::collections::VecDeque::new();
        let mut xoff = false;
        for _ in 0..10 {
            let a = m.admit(0, 3, 1, 3, 1000).unwrap();
            xoff |= a.transition.is_some_and(|t| t.xoff);
            fifo.push_back(a.ticket);
        }
        assert!(xoff);
        assert_eq!(m.pg_stats(0, 3).headroom, 6000);
        let mut resident_at_xon = None;
        while let Some(t) = fifo.pop_front() {
            if m.release(t).is_some_and(|t| !t.xoff) {
                resident_at_xon = Some(m.pg_stats(0, 3).bytes());
                break;
            }
        }
        let r = resident_at_xon.expect("XON must fire");
        // Headroom (6000) drains first, then shared falls below 2500: 2 more frames; 4000+6000-... => 2000 left.
        assert_eq!(r, 2000);
        assert!(!m.pg_stats(0, 3).xoff);
        assert_eq!(m.pg_stats(0, 3).headroom, 0);
        assert_eq!(m.ingress_pool().0, m.pg_stats(0, 3).shared);
        assert_eq!(m.accounting_errors(), 0);
    }

    fn th_strategy() -> impl Strategy<Value = Threshold> {
        prop_oneof![
            (-7i8..=3).prop_map(Threshold::Dynamic),
            (0u64..20_000).prop_map(Threshold::Static)
        ]
    }

    proptest! {
        #[test]
        fn dynamic_threshold_monotone(a in 0u64..1<<40, b in 0u64..1<<40, d in -7i8..=3) {
            let (lo, hi) = (a.min(b), a.max(b));
            prop_assert!(threshold_limit(Threshold::Dynamic(d), lo) <= threshold_limit(Threshold::Dynamic(d), hi));
            if d < 3 {
                prop_assert!(threshold_limit(Threshold::Dynamic(d), hi) <= threshold_limit(Threshold::Dynamic(d + 1), hi));
            }
        }

        // Ops: (true, port, pg, eport, q, len) = admit; (false, idx, ..) = release the idx-th held ticket.
        #[test]
        fn conservation_and_lossless_no_drop_with_headroom(
            ing_th in th_strategy(),
            eg_th in th_strategy(),
            xoff in 0u64..8000,
            ops in proptest::collection::vec((any::<bool>(), 0usize..3, 0usize..2, 0usize..3, 0usize..2, 1u32..2500), 1..300),
        ) {
            let mut m = Mmu::new(3, 20_000, 20_000);
            for p in 0..3 {
                m.set_pg(p, 0, lossless_pg(1500, ing_th, xoff));
                m.set_pg(p, 1, PgConfig::default());
                m.set_queue(p, 0, QueueMmuConfig { lossless: true, size: 500, ..Default::default() });
                m.set_queue(p, 1, QueueMmuConfig { size: 500, th: eg_th, max_bytes: 9000, ..Default::default() });
            }
            let mut held: Vec<Ticket> = vec![];
            for (adm, p, pg, ep, q, len) in ops {
                if adm {
                    let before = m.pg_stats(p, pg);
                    let r = m.admit(p, pg, ep, q, len);
                    match r {
                        Ok(a) => held.push(a.ticket),
                        Err(MmuDrop::HeadroomOverflow) => {
                            // Dropped although the frame would have fit in remaining headroom.
                            prop_assert!(before.headroom + u64::from(len) > xoff);
                        }
                        Err(_) => prop_assert_eq!(q, 1),
                    }
                } else if !held.is_empty() {
                    let t = held.swap_remove(p * 7 % held.len());
                    m.release(t);
                }
                let resident: u64 = held.iter().map(|t| u64::from(t.len())).sum();
                let mut pgsum = 0; let mut qsum = 0; let mut sh = 0; let mut esh = 0; let mut elsh = 0;
                for p in 0..3 { for g in 0..NUM_PGS {
                    let s = m.pg_stats(p, g); pgsum += s.bytes(); sh += s.shared;
                    prop_assert!(s.headroom <= xoff);
                }
                for q in 0..NQ { let s = m.queue_stats(p, q); qsum += s.bytes(); if q == 0 { elsh += s.shared } else { esh += s.shared } } }
                prop_assert_eq!(pgsum, resident);
                prop_assert_eq!(qsum, resident);
                prop_assert_eq!(m.ingress_pool().0, sh);
                prop_assert_eq!(m.egress_pool().0, esh);
                prop_assert_eq!(m.egress_lossless_pool().0, elsh);
                prop_assert_eq!(m.accounting_errors(), 0);
            }
            for t in held { m.release(t); }
            prop_assert_eq!(m.accounting_errors(), 0);
            prop_assert_eq!(m.ingress_pool().0 + m.egress_pool().0 + m.egress_lossless_pool().0, 0);
        }

        // XOFF/XON alternate, and XON only when usage is under the hysteresis band.
        #[test]
        fn xoff_xon_hysteresis(
            off in 0u64..3000,
            ops in proptest::collection::vec((any::<bool>(), 100u32..1500), 1..300),
        ) {
            let mut m = Mmu::new(2, 30_000, 30_000);
            let mut cfg = lossless_pg(0, Threshold::Dynamic(-1), 1_000_000);
            cfg.xon_offset = off;
            m.set_pg(0, 0, cfg);
            m.set_queue(1, 0, QueueMmuConfig { lossless: true, ..Default::default() });
            let mut held = vec![];
            let mut xoff = false;
            for (adm, len) in ops {
                let tr = if adm {
                    let a = m.admit(0, 0, 1, 0, len).unwrap();
                    held.push(a.ticket);
                    a.transition
                } else if let Some(t) = held.pop() {
                    m.release(t)
                } else { None };
                if let Some(t) = tr {
                    prop_assert_ne!(t.xoff, xoff);
                    xoff = t.xoff;
                    if !t.xoff {
                        let lim = threshold_limit(Threshold::Dynamic(-1), m.ingress_pool().2 - m.ingress_pool().0);
                        let s = m.pg_stats(0, 0);
                        prop_assert!(s.shared == 0 || s.shared + off < lim);
                    }
                }
                prop_assert_eq!(m.pg_stats(0, 0).xoff, xoff);
            }
        }
    }
}
