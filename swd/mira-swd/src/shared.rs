// SPDX-License-Identifier: Apache-2.0
//! State shared between the data-plane thread and the control, metrics and netlink threads.

use std::{
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use swd_config::EffectiveConfig;
use swd_fib::{Fib, KernelState};

use crate::port::Counters;

/// FIB snapshot published by the netlink thread.
pub struct SharedFib {
    pub fib: RwLock<Arc<Fib>>,
    pub kstate: RwLock<Arc<KernelState>>,
    pub version: AtomicU64,
}

impl SharedFib {
    pub fn new() -> Self {
        SharedFib {
            fib: RwLock::new(Arc::new(Fib::default())),
            kstate: RwLock::new(Arc::new(KernelState::default())),
            version: AtomicU64::new(0),
        }
    }

    pub fn publish(&self, fib: Fib, st: KernelState) {
        *self.kstate.write().expect("kstate lock") = Arc::new(st);
        *self.fib.write().expect("fib lock") = Arc::new(fib);
        self.version.fetch_add(1, Relaxed);
    }
}

/// Static facts about a data port.
pub struct PortMeta {
    /// `EthernetN`.
    pub name: String,
    /// `ethK`.
    pub alias: String,
    pub ifindex: u32,
    pub ctr: Arc<Counters>,
    pub xsk_fd: i32,
}

/// Egress queue snapshot taken by the data-plane thread.
#[derive(Clone, Copy, Default, Debug)]
pub struct QSnap {
    pub tx_packets: u64,
    pub tx_bytes: u64,
    pub drops_tail: u64,
    pub drops_wred: u64,
    pub ecn_marked: u64,
    pub depth_bytes: u64,
}

pub type PortSnap = [QSnap; 8];

pub struct Shared {
    pub started: Instant,
    pub fib: SharedFib,
    pub ports: Vec<PortMeta>,
    /// Config waiting for the data plane to switch to it.
    pub cfg_pending: Mutex<Option<Arc<EffectiveConfig>>>,
    pub cfg_ver: AtomicU64,
    pub cfg_applied: AtomicU64,
    pub snap_req: AtomicU64,
    pub snap_done: AtomicU64,
    pub snap: Mutex<Vec<PortSnap>>,
    /// Loop iteration counters of the data plane (busy, idle).
    pub loops_busy: AtomicU64,
    pub loops_idle: AtomicU64,
}

impl Shared {
    pub fn new(ports: Vec<PortMeta>) -> Self {
        let n = ports.len();
        Shared {
            started: Instant::now(),
            fib: SharedFib::new(),
            ports,
            cfg_pending: Mutex::new(None),
            cfg_ver: AtomicU64::new(0),
            cfg_applied: AtomicU64::new(0),
            snap_req: AtomicU64::new(0),
            snap_done: AtomicU64::new(0),
            snap: Mutex::new(vec![[QSnap::default(); 8]; n]),
            loops_busy: AtomicU64::new(0),
            loops_idle: AtomicU64::new(0),
        }
    }

    /// Ask the data plane for a fresh queue snapshot and wait (briefly) for it.
    pub fn fresh_snapshot(&self) -> Vec<PortSnap> {
        let r = self.snap_req.fetch_add(1, Relaxed) + 1;
        let t0 = Instant::now();
        while self.snap_done.load(Relaxed) < r && t0.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_micros(200));
        }
        self.snap.lock().expect("snap lock").clone()
    }

    /// Hand a validated config to the data plane and wait until it has switched.
    pub fn apply(&self, eff: Arc<EffectiveConfig>) -> Result<(), String> {
        *self.cfg_pending.lock().expect("cfg lock") = Some(eff);
        let v = self.cfg_ver.fetch_add(1, Relaxed) + 1;
        let t0 = Instant::now();
        while self.cfg_applied.load(Relaxed) < v {
            if t0.elapsed() > Duration::from_secs(2) {
                // Withdraw the config so it cannot be applied after we reported failure.
                self.cfg_pending.lock().expect("cfg lock").take();
                return Err("data plane did not pick up the config in time".into());
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        Ok(())
    }
}
