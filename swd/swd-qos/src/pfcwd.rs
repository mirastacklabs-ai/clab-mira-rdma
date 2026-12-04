// SPDX-License-Identifier: Apache-2.0
//! PFC watchdog per (port, lossless queue) (spec p3-lossless section 3, SONiC `PFC_WD`).
//!
//! Integration (mira-swd): on every data-plane tick (and whenever the queue state changes) call
//! [`PfcWatchdog::update`] with `paused = PfcRx::is_paused(prio, now)` and `queued = queue has frames`.
//! While [`PfcWatchdog::action`] is `Some`, the scheduler ignores the pause for this queue; with
//! [`WdAction::Drop`] the caller also drops the queue's frames and arriving frames for the priority and reports
//! them through [`PfcWatchdog::record_drop`]. Use [`PfcWatchdog::next_deadline`] for timers.

/// What to do while a storm is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WdAction {
    /// Drop the queue's frames (and ingress for the priority); pause is ignored.
    Drop,
    /// Ignore the pause and keep forwarding.
    Forward,
}

/// Watchdog parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WdConfig {
    /// Continuous paused-with-frames-queued time that declares a storm.
    pub detection_ns: u64,
    /// Pause-free time that ends the storm.
    pub restoration_ns: u64,
    /// Storm action.
    pub action: WdAction,
}

/// State change reported by [`PfcWatchdog::update`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WdEvent {
    /// Storm detected; the action is now active.
    StormDetected,
    /// Pause has been absent for `restoration_ns`; back to normal.
    Restored,
}

/// Per-queue counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WdCounters {
    /// Storms detected.
    pub storms_detected: u64,
    /// Storms restored.
    pub storms_restored: u64,
    /// Frames dropped by the action.
    pub drop_pkts: u64,
    /// Bytes dropped by the action.
    pub drop_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// `since`: start of the current continuous paused-with-frames period.
    Normal { since: Option<u64> },
    /// `last_pause`: last time a pause was observed.
    Storm { last_pause: u64 },
}

/// Watchdog for one (port, queue).
#[derive(Clone, Debug)]
pub struct PfcWatchdog {
    cfg: WdConfig,
    st: State,
    /// Counters.
    pub counters: WdCounters,
}

impl PfcWatchdog {
    /// New watchdog in normal state.
    pub fn new(cfg: WdConfig) -> Self {
        Self {
            cfg,
            st: State::Normal { since: None },
            counters: WdCounters::default(),
        }
    }

    /// Replaces the parameters (state is kept).
    pub fn reconfigure(&mut self, cfg: WdConfig) {
        self.cfg = cfg;
    }

    /// Feeds the observed state at `now_ns`. Call at least once per tick; detection happens at the first
    /// call where the continuous paused-with-frames time reaches `detection_ns`, so it trips within
    /// `detection_ns` plus one tick.
    pub fn update(&mut self, now_ns: u64, paused: bool, queued: bool) -> Option<WdEvent> {
        match self.st {
            State::Normal { since } => {
                if paused && queued {
                    let s = since.unwrap_or(now_ns);
                    if now_ns.saturating_sub(s) >= self.cfg.detection_ns {
                        self.st = State::Storm { last_pause: now_ns };
                        self.counters.storms_detected += 1;
                        return Some(WdEvent::StormDetected);
                    }
                    self.st = State::Normal { since: Some(s) };
                } else {
                    self.st = State::Normal { since: None };
                }
                None
            }
            State::Storm { last_pause } => {
                if paused {
                    self.st = State::Storm { last_pause: now_ns };
                    None
                } else if now_ns.saturating_sub(last_pause) >= self.cfg.restoration_ns {
                    self.st = State::Normal { since: None };
                    self.counters.storms_restored += 1;
                    Some(WdEvent::Restored)
                } else {
                    None
                }
            }
        }
    }

    /// Action in force (`None` when normal).
    pub fn action(&self) -> Option<WdAction> {
        matches!(self.st, State::Storm { .. }).then_some(self.cfg.action)
    }

    /// Configured storm action (in force only while a storm is active, see [`Self::action`]).
    pub fn cfg_action(&self) -> WdAction {
        self.cfg.action
    }

    /// Accounts a frame dropped by the `Drop` action.
    pub fn record_drop(&mut self, bytes: u32) {
        self.counters.drop_pkts += 1;
        self.counters.drop_bytes += u64::from(bytes);
    }

    /// Time at which the state could change with no new input (detection or restoration), if any.
    pub fn next_deadline(&self) -> Option<u64> {
        match self.st {
            State::Normal { since: Some(s) } => Some(s.saturating_add(self.cfg.detection_ns)),
            State::Normal { since: None } => None,
            State::Storm { last_pause } => Some(last_pause.saturating_add(self.cfg.restoration_ns)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const CFG: WdConfig = WdConfig {
        detection_ns: 1000,
        restoration_ns: 2000,
        action: WdAction::Drop,
    };

    #[test]
    fn trip_and_restore() {
        let mut w = PfcWatchdog::new(CFG);
        assert_eq!(w.update(0, true, true), None);
        assert_eq!(w.update(999, true, true), None);
        assert_eq!(w.update(1000, true, true), Some(WdEvent::StormDetected));
        assert_eq!(w.action(), Some(WdAction::Drop));
        w.record_drop(100);
        assert_eq!(w.update(1500, true, true), None); // pause persists
        assert_eq!(w.update(3000, false, true), None); // only 1500 since last pause
        assert_eq!(w.update(3500, false, true), Some(WdEvent::Restored));
        assert_eq!(w.action(), None);
        assert_eq!(w.counters.drop_bytes, 100);
    }

    #[test]
    fn empty_queue_resets_detection() {
        let mut w = PfcWatchdog::new(CFG);
        w.update(0, true, true);
        w.update(900, true, false);
        assert_eq!(w.update(1000, true, true), None);
    }

    proptest! {
        // A pause-free observation within every window shorter than detection_ns: never trips.
        #[test]
        fn never_trips_with_gaps(dts in proptest::collection::vec(1u64..=100, 1..400), every in 1usize..=9) {
            let mut w = PfcWatchdog::new(CFG);
            let mut now = 0;
            for (i, dt) in dts.into_iter().enumerate() {
                now += dt;
                // 9 ticks * 100 ns < detection_ns
                let paused = i % every != 0;
                prop_assert_eq!(w.update(now, paused, true), None);
            }
        }

        #[test]
        fn trips_within_detection_plus_tick(dts in proptest::collection::vec(1u64..=100, 40..200)) {
            let mut w = PfcWatchdog::new(CFG);
            let mut now = 0;
            let start = 0;
            prop_assert_eq!(w.update(start, true, true), None);
            let mut tripped = None;
            for dt in dts {
                now += dt;
                if w.update(now, true, true).is_some() { tripped = Some(now); break; }
            }
            let t = tripped.expect("must trip");
            prop_assert!(t - start >= CFG.detection_ns);
            prop_assert!(t - start < CFG.detection_ns + 100);
        }
    }
}
