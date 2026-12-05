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

#[derive(Clone, Copy, Default, Debug)]
pub struct PgSnap {
    pub reserved: u64,
    pub shared: u64,
    pub headroom: u64,
    pub watermark: u64,
    pub headroom_watermark: u64,
    pub peak: u64,
    pub headroom_peak: u64,
    pub xoff: bool,
    pub headroom_overflow: u64,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct QQSnap {
    pub reserved: u64,
    pub shared: u64,
    pub watermark: u64,
    pub peak: u64,
    pub paused: bool,
    pub drops_threshold: u64,
    pub drops_cap: u64,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct PrioSnap {
    pub tx_xoff: u64,
    pub tx_xon: u64,
    pub rx: u64,
    pub pause_duration_us: u64,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct WdSnap {
    pub queue: u8,
    pub stormed: bool,
    pub storms: u64,
    pub restorations: u64,
    pub drop_pkts: u64,
    pub drop_bytes: u64,
    /// Configured storm action.
    pub action: &'static str,
}

#[derive(Clone, Default, Debug)]
pub struct PoolSnap {
    pub name: String,
    pub size: u64,
    pub used: u64,
    pub watermark: u64,
    pub peak: u64,
}

#[derive(Clone, Debug)]
pub struct PortQosSnap {
    pub pgs: [PgSnap; 8],
    pub queues: [QQSnap; 8],
    pub prios: [PrioSnap; 8],
    pub wd: Vec<WdSnap>,
}

#[derive(Clone, Default, Debug)]
pub struct QosSnap {
    pub enabled: bool,
    pub ports: Vec<PortQosSnap>,
    /// `[ingress lossless, egress lossy, egress lossless]`.
    pub pools: [PoolSnap; 3],
}

/// Everything the data plane publishes on request.
#[derive(Clone, Default, Debug)]
pub struct Snap {
    pub queues: Vec<PortSnap>,
    pub qos: QosSnap,
}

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
    pub snap: Mutex<Snap>,
    /// `clear watermarks` request/ack counters.
    pub clear_wm_req: AtomicU64,
    pub clear_wm_done: AtomicU64,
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
            snap: Mutex::new(Snap {
                queues: vec![[QSnap::default(); 8]; n],
                qos: QosSnap::default(),
            }),
            clear_wm_req: AtomicU64::new(0),
            clear_wm_done: AtomicU64::new(0),
            loops_busy: AtomicU64::new(0),
            loops_idle: AtomicU64::new(0),
        }
    }

    /// Ask the data plane for a fresh queue snapshot and wait (briefly) for it.
    pub fn fresh_snapshot(&self) -> Snap {
        let r = self.snap_req.fetch_add(1, Relaxed) + 1;
        let t0 = Instant::now();
        while self.snap_done.load(Relaxed) < r && t0.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_micros(200));
        }
        self.snap.lock().expect("snap lock").clone()
    }

    /// Reset the MMU watermarks (persistent maxima are kept) and wait for the data plane to do it.
    pub fn clear_watermarks(&self) {
        let r = self.clear_wm_req.fetch_add(1, Relaxed) + 1;
        let t0 = Instant::now();
        while self.clear_wm_done.load(Relaxed) < r && t0.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_micros(200));
        }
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
