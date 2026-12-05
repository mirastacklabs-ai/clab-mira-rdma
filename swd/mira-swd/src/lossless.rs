// SPDX-License-Identifier: Apache-2.0
//! P3 state of the data plane: shared-buffer MMU, PFC generation/honouring and the PFC watchdog, glued to the
//! pure models in `swd-qos` (spec p3-lossless sections 2-3). Everything here runs on the data-plane thread.
//!
//! `enabled` mirrors `EffectiveConfig::buffer_configured`: when false the P2 queueing path is untouched (no tickets,
//! static `max_bytes`); the MMU object stays alive so tickets of frames queued before a config flip can still be
//! released.

use swd_config::{BufferThreshold, EffectiveConfig, PoolKind, WdActionCfg};
use swd_qos::{
    Mmu, MmuDrop, NUM_PGS, NUM_PRIOS, PFC_FRAME_LEN, PfcFrame, PfcPortTx, PfcRx, PfcTxConfig,
    PfcWatchdog, PgConfig, PgTransition, QueueMmuConfig, Threshold, Ticket, WdAction, WdConfig,
    WdEvent,
};

use crate::shared::{PgSnap, PoolSnap, PortQosSnap, PrioSnap, QQSnap, QosSnap, WdSnap};

/// PG poll period while PGs may need an XON decision (thresholds move with pool occupancy).
const PG_POLL_NS: u64 = 100_000;

fn threshold(t: BufferThreshold) -> Threshold {
    match t {
        BufferThreshold::Dynamic(d) => Threshold::Dynamic(d),
        BufferThreshold::Static(b) => Threshold::Static(b),
    }
}

/// Per-port PFC view of the config.
#[derive(Clone, Debug)]
struct PortPfc {
    /// Bit p: priority p is lossless / PFC enabled.
    enable: u8,
    prio_to_pg: [u8; NUM_PRIOS],
    watch: [bool; NUM_PRIOS],
}

/// Persistent (since swd start) maxima; `Mmu::clear_peaks` resets the MMU's own.
#[derive(Clone, Copy, Debug, Default)]
struct Persist {
    pg: [(u64, u64); NUM_PGS],
    q: [u64; 8],
}

pub struct Lossless {
    pub enabled: bool,
    pub mmu: Mmu,
    tx: Vec<PfcPortTx>,
    rx: Vec<PfcRx>,
    wd: Vec<[PfcWatchdog; 8]>,
    pp: Vec<PortPfc>,
    persist: Vec<Persist>,
    pool_persist: [u64; 3],
    pool_names: [String; 3],
    next_poll_ns: u64,
    /// Watchdog events to print (drained by the caller).
    pub events: Vec<String>,
    names: Vec<String>,
}

fn action_name(a: WdAction) -> &'static str {
    match a {
        WdAction::Drop => "drop",
        WdAction::Forward => "forward",
    }
}

fn wd_cfg(eff: &swd_config::PortConfig) -> WdConfig {
    WdConfig {
        detection_ns: eff.pfcwd.detection_ms * 1_000_000,
        restoration_ns: eff.pfcwd.restoration_ms * 1_000_000,
        action: match eff.pfcwd.action {
            WdActionCfg::Drop => WdAction::Drop,
            WdActionCfg::Forward => WdAction::Forward,
        },
    }
}

fn port_pfc(p: &swd_config::PortConfig) -> PortPfc {
    let mut enable = 0u8;
    for q in &p.pfc_enable {
        enable |= 1 << (q & 7);
    }
    let mut watch = [false; NUM_PRIOS];
    if p.pfcwd.enabled {
        for q in &p.pfcwd.queues {
            watch[usize::from(*q) & 7] = true;
        }
    }
    let mut prio_to_pg = [0u8; NUM_PRIOS];
    for (i, g) in p.prio_to_pg.iter().enumerate().take(NUM_PRIOS) {
        prio_to_pg[i] = *g & 7;
    }
    PortPfc {
        enable,
        prio_to_pg,
        watch,
    }
}

impl Lossless {
    pub fn new(eff: &EffectiveConfig) -> Self {
        let n = eff.ports.len();
        let mut s = Self {
            enabled: false,
            mmu: Mmu::new(n, 0, 0),
            tx: eff
                .ports
                .iter()
                .map(|p| PfcPortTx::new(PfcTxConfig::for_speed(p.pfc_quanta, p.speed_mbps)))
                .collect(),
            rx: eff.ports.iter().map(|p| PfcRx::new(p.speed_mbps)).collect(),
            wd: eff
                .ports
                .iter()
                .map(|p| std::array::from_fn(|_| PfcWatchdog::new(wd_cfg(p))))
                .collect(),
            pp: eff.ports.iter().map(port_pfc).collect(),
            persist: vec![Persist::default(); n],
            pool_persist: [0; 3],
            pool_names: [String::new(), String::new(), String::new()],
            next_poll_ns: 0,
            events: Vec::new(),
            names: eff.ports.iter().map(|p| p.name.clone()).collect(),
        };
        s.reconfigure(eff);
        s
    }

    /// Apply a validated config in place (counters, tickets and PFC state are kept).
    pub fn reconfigure(&mut self, eff: &EffectiveConfig) {
        self.enabled = eff.buffer_configured;
        let pool = |k: PoolKind| {
            eff.buffer_pools
                .iter()
                .find(|p| p.kind == k)
                .map(|p| (p.name.clone(), p.size))
                .unwrap_or_default()
        };
        let (ing_name, ing) = pool(PoolKind::Ingress);
        let (eg_name, eg) = pool(PoolKind::Egress);
        let (ell_name, ell) = pool(PoolKind::EgressLossless);
        self.pool_names = [ing_name, eg_name, ell_name];
        self.mmu.set_pools(ing, eg, ell);
        for (i, p) in eff.ports.iter().enumerate() {
            for g in &p.pgs {
                self.mmu.set_pg(
                    i,
                    usize::from(g.pg) & 7,
                    PgConfig {
                        lossless: g.lossless,
                        size: g.size,
                        th: threshold(g.threshold),
                        xoff: g.xoff,
                        xon: g.xon,
                        xon_offset: g.xon_offset,
                    },
                );
            }
            for q in &p.queues {
                self.mmu.set_queue(
                    i,
                    usize::from(q.queue) & 7,
                    QueueMmuConfig {
                        lossless: q.buffer.lossless,
                        size: q.buffer.size,
                        th: threshold(q.buffer.threshold),
                        max_bytes: q.max_bytes,
                    },
                );
            }
            self.tx[i].reconfigure(PfcTxConfig::for_speed(p.pfc_quanta, p.speed_mbps));
            self.rx[i].set_speed(p.speed_mbps);
            for w in &mut self.wd[i] {
                w.reconfigure(wd_cfg(p));
            }
            self.pp[i] = port_pfc(p);
        }
    }

    // ---- admission ------------------------------------------------------------------------------------------

    fn apply_transition(&mut self, t: PgTransition) {
        let pp = &self.pp[t.port];
        for prio in 0..NUM_PRIOS {
            if usize::from(pp.prio_to_pg[prio]) == t.pg && pp.enable >> prio & 1 == 1 {
                self.tx[t.port].set_xoff(prio, t.xoff);
            }
        }
    }

    /// Admit a frame of `len` bytes: ingress `port`, priority/queue `q`, egress `eg_port`.
    pub fn admit(
        &mut self,
        port: usize,
        q: usize,
        eg_port: usize,
        len: u32,
    ) -> Result<Ticket, MmuDrop> {
        let pg = usize::from(self.pp[port].prio_to_pg[q]);
        let a = self.mmu.admit(port, pg, eg_port, q, len)?;
        if let Some(t) = a.transition {
            self.apply_transition(t);
        }
        Ok(a.ticket)
    }

    pub fn release(&mut self, t: Ticket) {
        if let Some(tr) = self.mmu.release(t) {
            self.apply_transition(tr);
        }
    }

    // ---- PFC honour -----------------------------------------------------------------------------------------

    /// Handle a received 0x8808 frame on `port`. Returns true if it was a PFC frame.
    pub fn pfc_rx(&mut self, port: usize, frame: &[u8], now_ns: u64) -> bool {
        match PfcFrame::decode(frame) {
            Ok(f) => {
                // Only PFC-enabled priorities are honoured.
                let mut f = f;
                f.class_enable &= self.pp[port].enable;
                if f.class_enable != 0 {
                    self.rx[port].on_frame(&f, now_ns);
                }
                true
            }
            Err(_) => false,
        }
    }

    /// Queues of `port` held by a pause right now (watchdog-stormed queues ignore the pause).
    pub fn paused_mask(&self, port: usize, now_ns: u64) -> u8 {
        let mut m = self.rx[port].paused_mask(now_ns) & self.pp[port].enable;
        for (q, w) in self.wd[port].iter().enumerate() {
            if w.action().is_some() {
                m &= !(1 << q);
            }
        }
        m
    }

    /// Storm action in force for `(port, q)`.
    pub fn wd_action(&self, port: usize, q: usize) -> Option<WdAction> {
        self.wd[port][q].action()
    }

    pub fn wd_record_drop(&mut self, port: usize, q: usize, bytes: u32) {
        self.wd[port][q].record_drop(bytes);
    }

    /// Drive the watchdogs. `queued[port]` bit q = queue has frames.
    pub fn watchdog_tick(&mut self, now_ns: u64, queued: &[u8]) {
        for port in 0..self.wd.len() {
            for q in 0..8 {
                if !self.pp[port].watch[q] {
                    continue;
                }
                let paused = self.rx[port].is_paused(q, now_ns);
                let qd = queued[port] >> q & 1 == 1;
                if let Some(ev) = self.wd[port][q].update(now_ns, paused, qd) {
                    let (what, act) = match ev {
                        WdEvent::StormDetected => ("storm detected", true),
                        WdEvent::Restored => ("storm restored", false),
                    };
                    let action = action_name(self.wd[port][q].cfg_action());
                    self.events.push(format!(
                        "swd: pfcwd {} queue {q}: {what}{}",
                        self.names[port],
                        if act {
                            format!(" (action {action} active)")
                        } else {
                            String::new()
                        }
                    ));
                }
            }
        }
    }

    // ---- PFC generation ---------------------------------------------------------------------------------------

    /// Encoded PFC frame to send out of `port` now, if one is due.
    pub fn pfc_tx_poll(
        &mut self,
        port: usize,
        now_ns: u64,
        src: [u8; 6],
    ) -> Option<[u8; PFC_FRAME_LEN]> {
        self.tx[port].poll(now_ns).map(|f| f.encode(src))
    }

    /// True if `port` has a PFC frame due at `now_ns` (so the caller can make room before polling).
    pub fn pfc_tx_due(&self, port: usize, now_ns: u64) -> bool {
        self.tx[port].next_deadline().is_some_and(|d| d <= now_ns)
    }

    // ---- PG polling and timers ----------------------------------------------------------------------------------

    /// Re-evaluate lossless PGs: XON/XOFF thresholds move with pool free bytes, which changes without an event
    /// on the PG itself.
    pub fn poll_pgs(&mut self, now_ns: u64) {
        if !self.enabled || now_ns < self.next_poll_ns {
            return;
        }
        let busy = self.mmu.ingress_pool().0 > 0
            || (0..self.mmu.ports()).any(|p| (0..NUM_PGS).any(|g| self.mmu.pg_stats(p, g).xoff));
        if !busy {
            return;
        }
        self.next_poll_ns = now_ns + PG_POLL_NS;
        for p in 0..self.mmu.ports() {
            for g in 0..NUM_PGS {
                if let Some(t) = self.mmu.poll_pg(p, g) {
                    self.apply_transition(t);
                }
            }
        }
    }

    /// Earliest absolute time (ns) at which something needs the data plane, given queued frames per port.
    pub fn next_deadline(&self, now_ns: u64, queued: &[u8]) -> Option<u64> {
        if !self.enabled {
            return None;
        }
        let mut d: Option<u64> = None;
        let mut min = |t: u64| d = Some(d.map_or(t, |c| c.min(t)));
        for p in 0..self.tx.len() {
            if let Some(t) = self.tx[p].next_deadline() {
                min(t);
            }
            if queued[p] != 0
                && let Some(t) = self.rx[p].next_expiry(now_ns)
            {
                min(t);
            }
            for w in &self.wd[p] {
                if let Some(t) = w.next_deadline() {
                    min(t);
                }
            }
        }
        let ing = self.mmu.ingress_pool().0 > 0
            || (0..self.mmu.ports()).any(|p| (0..NUM_PGS).any(|g| self.mmu.pg_stats(p, g).xoff));
        if ing {
            min(self.next_poll_ns.max(now_ns));
        }
        d
    }

    // ---- counters ---------------------------------------------------------------------------------------------

    fn fold_peaks(&mut self) {
        for p in 0..self.persist.len() {
            for g in 0..NUM_PGS {
                let s = self.mmu.pg_stats(p, g);
                let e = &mut self.persist[p].pg[g];
                e.0 = e.0.max(s.peak);
                e.1 = e.1.max(s.peak_headroom);
            }
            for q in 0..8 {
                let s = self.mmu.queue_stats(p, q);
                let e = &mut self.persist[p].q[q];
                *e = (*e).max(s.peak);
            }
        }
        self.pool_persist[0] = self.pool_persist[0].max(self.mmu.ingress_pool().1);
        self.pool_persist[1] = self.pool_persist[1].max(self.mmu.egress_pool().1);
        self.pool_persist[2] = self.pool_persist[2].max(self.mmu.egress_lossless_pool().1);
    }

    /// `clear watermarks`: persistent maxima keep the old peaks, the MMU's restart from the current values.
    pub fn clear_watermarks(&mut self) {
        self.fold_peaks();
        self.mmu.clear_peaks();
    }

    pub fn snapshot(&mut self, now_ns: u64, paused: &[u8]) -> QosSnap {
        self.fold_peaks();
        let ports = (0..self.persist.len())
            .map(|p| {
                let pgs = std::array::from_fn(|g| {
                    let s = self.mmu.pg_stats(p, g);
                    PgSnap {
                        reserved: s.reserved,
                        shared: s.shared,
                        headroom: s.headroom,
                        watermark: s.peak,
                        headroom_watermark: s.peak_headroom,
                        peak: self.persist[p].pg[g].0,
                        headroom_peak: self.persist[p].pg[g].1,
                        xoff: s.xoff,
                        headroom_overflow: s.headroom_overflow,
                    }
                });
                let queues = std::array::from_fn(|q| {
                    let s = self.mmu.queue_stats(p, q);
                    QQSnap {
                        reserved: s.reserved,
                        shared: s.shared,
                        watermark: s.peak,
                        peak: self.persist[p].q[q],
                        paused: paused[p] >> q & 1 == 1,
                        drops_threshold: s.drops_threshold,
                        drops_cap: s.drops_cap,
                    }
                });
                let prios = std::array::from_fn(|q| PrioSnap {
                    tx_xoff: self.tx[p].counters.tx_xoff[q],
                    tx_xon: self.tx[p].counters.tx_xon[q],
                    rx: self.rx[p].counters.rx[q],
                    pause_duration_us: self.rx[p].pause_duration_ns(q, now_ns) / 1000,
                });
                let wd = (0..8)
                    .filter(|q| self.pp[p].watch[*q])
                    .map(|q| {
                        let w = &self.wd[p][q];
                        WdSnap {
                            queue: q as u8,
                            stormed: w.action().is_some(),
                            storms: w.counters.storms_detected,
                            restorations: w.counters.storms_restored,
                            drop_pkts: w.counters.drop_pkts,
                            drop_bytes: w.counters.drop_bytes,
                            action: action_name(w.cfg_action()),
                        }
                    })
                    .collect();
                PortQosSnap {
                    pgs,
                    queues,
                    prios,
                    wd,
                }
            })
            .collect();
        let (iu, iw, is) = self.mmu.ingress_pool();
        let (eu, ew, es) = self.mmu.egress_pool();
        let (lu, lw, ls) = self.mmu.egress_lossless_pool();
        QosSnap {
            enabled: self.enabled,
            ports,
            pools: [
                PoolSnap {
                    name: self.pool_names[0].clone(),
                    size: is,
                    used: iu,
                    watermark: iw,
                    peak: self.pool_persist[0],
                },
                PoolSnap {
                    name: self.pool_names[1].clone(),
                    size: es,
                    used: eu,
                    watermark: ew,
                    peak: self.pool_persist[1],
                },
                PoolSnap {
                    name: self.pool_names[2].clone(),
                    size: ls,
                    used: lu,
                    watermark: lw,
                    peak: self.pool_persist[2],
                },
            ],
        }
    }
}
