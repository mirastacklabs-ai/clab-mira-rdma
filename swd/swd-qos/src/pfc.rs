// SPDX-License-Identifier: Apache-2.0
//! PFC (802.1Qbb) frame codec, generation schedule and honour-side pause state (spec p3-lossless section 3).
//!
//! Integration (mira-swd): feed [`crate::PgTransition`]s from the MMU into [`PfcPortTx::set_xoff`] (one call per
//! priority mapped to the PG), call [`PfcPortTx::poll`] on the data-plane tick and send the returned
//! [`PfcFrame`] via [`PfcFrame::encode`]; use [`PfcPortTx::next_deadline`] as a timer for idle sleep.
//! On receive, [`PfcFrame::decode`] then [`PfcRx::on_frame`]; the scheduler skips queues for which
//! [`PfcRx::is_paused`] is true.

/// Destination MAC of PFC/pause frames.
pub const PFC_DST_MAC: [u8; 6] = [0x01, 0x80, 0xC2, 0x00, 0x00, 0x01];
/// MAC control ethertype.
pub const ETHERTYPE_MAC_CONTROL: u16 = 0x8808;
/// PFC opcode.
pub const PFC_OPCODE: u16 = 0x0101;
/// Minimum Ethernet frame size (without FCS) that `encode` produces.
pub const PFC_FRAME_LEN: usize = 60;
/// Number of priorities.
pub const NUM_PRIOS: usize = 8;

/// A decoded PFC frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PfcFrame {
    /// Bit `p` set: `quanta[p]` is valid for priority `p`.
    pub class_enable: u8,
    /// Pause quanta per priority (0 = resume).
    pub quanta: [u16; NUM_PRIOS],
}

/// Why a frame was not a PFC frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PfcDecodeError {
    /// Shorter than 14 + 2 + 2 + 16 bytes.
    Short,
    /// Not the PFC multicast destination.
    BadDst,
    /// Not ethertype 0x8808.
    BadEthertype,
    /// Not opcode 0x0101 (e.g. 802.3x pause 0x0001).
    BadOpcode,
}

impl PfcFrame {
    /// Frame pausing `prio` for `quanta` (0 = resume).
    pub fn single(prio: usize, quanta: u16) -> Self {
        let mut f = Self {
            class_enable: 1 << prio,
            ..Self::default()
        };
        f.quanta[prio] = quanta;
        f
    }

    /// Quanta for `prio` if its class-enable bit is set.
    pub fn quanta_for(&self, prio: usize) -> Option<u16> {
        (self.class_enable >> prio & 1 == 1).then_some(self.quanta[prio])
    }

    /// Serialises to a 60-byte frame (no FCS), zero padded.
    pub fn encode(&self, src: [u8; 6]) -> [u8; PFC_FRAME_LEN] {
        let mut b = [0u8; PFC_FRAME_LEN];
        b[0..6].copy_from_slice(&PFC_DST_MAC);
        b[6..12].copy_from_slice(&src);
        b[12..14].copy_from_slice(&ETHERTYPE_MAC_CONTROL.to_be_bytes());
        b[14..16].copy_from_slice(&PFC_OPCODE.to_be_bytes());
        b[16..18].copy_from_slice(&u16::from(self.class_enable).to_be_bytes());
        for (i, q) in self.quanta.iter().enumerate() {
            b[18 + 2 * i..20 + 2 * i].copy_from_slice(&q.to_be_bytes());
        }
        b
    }

    /// Parses a frame (extra trailing bytes/padding are ignored).
    pub fn decode(b: &[u8]) -> Result<Self, PfcDecodeError> {
        if b.len() < 34 {
            return Err(PfcDecodeError::Short);
        }
        if b[0..6] != PFC_DST_MAC {
            return Err(PfcDecodeError::BadDst);
        }
        if u16::from_be_bytes([b[12], b[13]]) != ETHERTYPE_MAC_CONTROL {
            return Err(PfcDecodeError::BadEthertype);
        }
        if u16::from_be_bytes([b[14], b[15]]) != PFC_OPCODE {
            return Err(PfcDecodeError::BadOpcode);
        }
        let mut f = Self {
            class_enable: b[17],
            ..Self::default()
        };
        for i in 0..NUM_PRIOS {
            f.quanta[i] = u16::from_be_bytes([b[18 + 2 * i], b[19 + 2 * i]]);
        }
        Ok(f)
    }
}

/// Duration of `quanta` (512 bit times each) at `speed_mbps`, in ns, rounded up.
pub fn quanta_to_ns(quanta: u16, speed_mbps: u64) -> u64 {
    // 512 bit times = 512 * 1000 / speed_mbps ns.
    (u64::from(quanta) * 512_000).div_ceil(speed_mbps.max(1))
}

/// Generation parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PfcTxConfig {
    /// Quanta sent with XOFF.
    pub quanta: u16,
    /// Refresh interval while XOFF persists (should be below the pause time of `quanta`).
    pub refresh_ns: u64,
}

impl PfcTxConfig {
    /// Default for a port: `quanta` as given, refresh at half the pause duration.
    pub fn for_speed(quanta: u16, speed_mbps: u64) -> Self {
        Self {
            quanta,
            refresh_ns: (quanta_to_ns(quanta, speed_mbps) / 2).max(1),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TxState {
    Idle,
    /// XOFF asserted; next refresh due at the value (0 = send now).
    Xoff {
        due: u64,
    },
    /// Release pending: send quanta 0.
    SendXon,
}

/// PFC generation counters per priority.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PfcTxCounters {
    /// XOFF frames sent for this priority (initial and refreshes).
    pub tx_xoff: [u64; NUM_PRIOS],
    /// XON (quanta 0) frames sent.
    pub tx_xon: [u64; NUM_PRIOS],
}

/// Generation schedule for one port (8 priorities).
#[derive(Clone, Debug)]
pub struct PfcPortTx {
    cfg: PfcTxConfig,
    st: [TxState; NUM_PRIOS],
    /// Counters.
    pub counters: PfcTxCounters,
}

impl PfcPortTx {
    /// New idle generator.
    pub fn new(cfg: PfcTxConfig) -> Self {
        Self {
            cfg,
            st: [TxState::Idle; NUM_PRIOS],
            counters: PfcTxCounters::default(),
        }
    }

    /// Replaces the parameters (takes effect at the next refresh).
    pub fn reconfigure(&mut self, cfg: PfcTxConfig) {
        self.cfg = cfg;
    }

    /// MMU edge for `prio`: XOFF starts pausing (sent at the next `poll`), XON schedules quanta 0.
    /// Redundant edges are ignored.
    pub fn set_xoff(&mut self, prio: usize, xoff: bool) {
        let s = &mut self.st[prio];
        *s = match (*s, xoff) {
            (TxState::Idle | TxState::SendXon, true) => TxState::Xoff { due: 0 },
            (TxState::Xoff { .. }, false) => TxState::SendXon,
            (s, _) => s,
        };
    }

    /// Whether `prio` is currently asserted XOFF.
    pub fn is_xoff(&self, prio: usize) -> bool {
        matches!(self.st[prio], TxState::Xoff { .. })
    }

    /// Returns the frame to send now (all due priorities coalesced), if any.
    pub fn poll(&mut self, now_ns: u64) -> Option<PfcFrame> {
        let mut f = PfcFrame::default();
        for p in 0..NUM_PRIOS {
            match self.st[p] {
                TxState::Xoff { due } if due <= now_ns => {
                    f.class_enable |= 1 << p;
                    f.quanta[p] = self.cfg.quanta;
                    self.counters.tx_xoff[p] += 1;
                    self.st[p] = TxState::Xoff {
                        due: now_ns + self.cfg.refresh_ns,
                    };
                }
                TxState::SendXon => {
                    f.class_enable |= 1 << p;
                    self.counters.tx_xon[p] += 1;
                    self.st[p] = TxState::Idle;
                }
                _ => {}
            }
        }
        (f.class_enable != 0).then_some(f)
    }

    /// Earliest time `poll` will produce a frame (`Some(0)`-like values mean "now"); `None` when idle.
    pub fn next_deadline(&self) -> Option<u64> {
        self.st
            .iter()
            .filter_map(|s| match s {
                TxState::Xoff { due } => Some(*due),
                TxState::SendXon => Some(0),
                TxState::Idle => None,
            })
            .min()
    }
}

/// Honour-side counters per priority.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PfcRxCounters {
    /// Frames received that carried this priority (pause or resume).
    pub rx: [u64; NUM_PRIOS],
}

/// Pause state of one egress port (8 priorities).
#[derive(Clone, Debug)]
pub struct PfcRx {
    speed_mbps: u64,
    until: [u64; NUM_PRIOS],
    start: [Option<u64>; NUM_PRIOS],
    acc_ns: [u64; NUM_PRIOS],
    /// Counters.
    pub counters: PfcRxCounters,
}

impl PfcRx {
    /// New state for a port at sim speed `speed_mbps`.
    pub fn new(speed_mbps: u64) -> Self {
        Self {
            speed_mbps,
            until: [0; NUM_PRIOS],
            start: [None; NUM_PRIOS],
            acc_ns: [0; NUM_PRIOS],
            counters: PfcRxCounters::default(),
        }
    }

    /// Changes the port speed used for later frames.
    pub fn set_speed(&mut self, speed_mbps: u64) {
        self.speed_mbps = speed_mbps;
    }

    fn settle(&mut self, p: usize, now: u64) {
        if let Some(s) = self.start[p]
            && self.until[p] <= now
        {
            self.acc_ns[p] += self.until[p].saturating_sub(s);
            self.start[p] = None;
        }
    }

    /// Applies a received frame at `now_ns`: quanta > 0 sets (replaces) the pause deadline, 0 clears it.
    pub fn on_frame(&mut self, f: &PfcFrame, now_ns: u64) {
        for p in 0..NUM_PRIOS {
            let Some(q) = f.quanta_for(p) else { continue };
            self.counters.rx[p] += 1;
            self.settle(p, now_ns);
            if q == 0 {
                if let Some(s) = self.start[p].take() {
                    self.acc_ns[p] += now_ns.saturating_sub(s);
                }
                self.until[p] = 0;
            } else {
                self.start[p].get_or_insert(now_ns);
                self.until[p] = now_ns.saturating_add(quanta_to_ns(q, self.speed_mbps));
            }
        }
    }

    /// Paused strictly before the deadline: at `now == until` the queue is released.
    pub fn is_paused(&self, prio: usize, now_ns: u64) -> bool {
        self.until[prio] > now_ns
    }

    /// Bitmask of paused priorities.
    pub fn paused_mask(&self, now_ns: u64) -> u8 {
        (0..NUM_PRIOS).fold(0, |m, p| m | (u8::from(self.is_paused(p, now_ns)) << p))
    }

    /// Earliest future expiry (for timers), if any priority is paused at `now_ns`.
    pub fn next_expiry(&self, now_ns: u64) -> Option<u64> {
        self.until.iter().copied().filter(|&u| u > now_ns).min()
    }

    /// Total time `prio` has been paused, up to `now_ns`.
    pub fn pause_duration_ns(&self, prio: usize, now_ns: u64) -> u64 {
        let open = self.start[prio]
            .map(|s| self.until[prio].min(now_ns).saturating_sub(s))
            .unwrap_or(0);
        self.acc_ns[prio] + open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn wire_format() {
        let f = PfcFrame::single(3, 0xFFFF);
        let b = f.encode([2, 0, 0, 0, 0, 1]);
        assert_eq!(b.len(), 60);
        assert_eq!(&b[0..6], &[0x01, 0x80, 0xC2, 0, 0, 1]);
        assert_eq!(&b[12..16], &[0x88, 0x08, 0x01, 0x01]);
        assert_eq!(&b[16..18], &[0, 0x08]);
        assert_eq!(&b[24..26], &[0xFF, 0xFF]); // prio 3
        assert_eq!(PfcFrame::decode(&b), Ok(f));
        let mut bad = b;
        bad[15] = 1 ^ 0x01;
        assert_eq!(PfcFrame::decode(&bad), Err(PfcDecodeError::BadOpcode));
        assert_eq!(PfcFrame::decode(&b[..20]), Err(PfcDecodeError::Short));
    }

    #[test]
    fn quanta_time() {
        // 1 Gb/s: 512 bits = 512 ns.
        assert_eq!(quanta_to_ns(1, 1000), 512);
        assert_eq!(quanta_to_ns(10, 200), 25_600);
    }

    #[test]
    fn tx_schedule() {
        let mut tx = PfcPortTx::new(PfcTxConfig {
            quanta: 100,
            refresh_ns: 1000,
        });
        assert_eq!(tx.poll(0), None);
        tx.set_xoff(3, true);
        tx.set_xoff(4, true);
        let f = tx.poll(10).unwrap();
        assert_eq!(f.class_enable, 0b11000);
        assert_eq!(f.quanta[3], 100);
        assert_eq!(tx.poll(500), None);
        assert_eq!(tx.next_deadline(), Some(1010));
        assert!(tx.poll(1010).is_some()); // refresh
        tx.set_xoff(3, false);
        let f = tx.poll(1100).unwrap();
        assert_eq!(f.class_enable, 0b01000);
        assert_eq!(f.quanta[3], 0);
        assert!(!tx.is_xoff(3) && tx.is_xoff(4));
        assert_eq!(tx.counters.tx_xoff[3], 2);
        assert_eq!(tx.counters.tx_xon[3], 1);
        tx.set_xoff(3, false); // redundant
        assert_eq!(tx.poll(1100), None);
    }

    #[test]
    fn rx_clear_and_duration() {
        let mut rx = PfcRx::new(1000);
        rx.on_frame(&PfcFrame::single(3, 100), 1000); // 51_200 ns
        assert!(rx.is_paused(3, 1000 + 51_199));
        assert!(!rx.is_paused(3, 1000 + 51_200));
        assert_eq!(rx.pause_duration_ns(3, 11_000), 10_000);
        rx.on_frame(&PfcFrame::single(3, 0), 21_000);
        assert!(!rx.is_paused(3, 21_000));
        assert_eq!(rx.pause_duration_ns(3, 99_000), 20_000);
        assert_eq!(rx.counters.rx[3], 2);
    }

    proptest! {
        #[test]
        fn codec_round_trip(ce in any::<u8>(), q in any::<[u16; 8]>(), src in any::<[u8; 6]>()) {
            let f = PfcFrame { class_enable: ce, quanta: q };
            prop_assert_eq!(PfcFrame::decode(&f.encode(src)), Ok(f));
        }

        #[test]
        fn pause_expiry_exact(q in 1u16..=u16::MAX, speed in 1u64..=100_000, now in 0u64..1<<40, prio in 0usize..8) {
            let mut rx = PfcRx::new(speed);
            rx.on_frame(&PfcFrame::single(prio, q), now);
            let d = quanta_to_ns(q, speed);
            prop_assert!(d >= 1);
            prop_assert!(rx.is_paused(prio, now));
            prop_assert!(rx.is_paused(prio, now + d - 1));
            prop_assert!(!rx.is_paused(prio, now + d));
            prop_assert_eq!(rx.pause_duration_ns(prio, now + d + 5), d);
            prop_assert_eq!(rx.paused_mask(now + d), 0);
        }
    }
}
