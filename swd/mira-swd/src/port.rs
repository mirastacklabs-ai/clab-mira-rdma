// SPDX-License-Identifier: Apache-2.0
//! One AF_XDP port: UMEM, rings, TX frame pool, the (plain FIFO) egress queue and the token-bucket shaper.

use std::{
    alloc::{Layout, alloc_zeroed},
    collections::VecDeque,
    ptr::NonNull,
    sync::{Arc, atomic::AtomicU64},
    time::Instant,
};

use crate::xsk::{XdpDesc, Xsk};

pub const FRAME: u32 = 4096;
const RX_FRAMES: u32 = 1024;
const TX_FRAMES: u32 = 1024;
/// Ethernet preamble + inter-frame gap, counted against the shaper.
const WIRE_OVERHEAD: u64 = 20;

/// Per-port counters, read by the stats thread.
#[derive(Default)]
pub struct Counters {
    pub rx_packets: AtomicU64,
    pub rx_bytes: AtomicU64,
    pub tx_packets: AtomicU64,
    pub tx_bytes: AtomicU64,
    pub drop_parse: AtomicU64,
    pub drop_no_route: AtomicU64,
    pub drop_no_port: AtomicU64,
    pub drop_hairpin: AtomicU64,
    pub drop_neigh_miss: AtomicU64,
    /// Egress queue full (no free TX frame) on this port as egress.
    pub drop_tx_full: AtomicU64,
    /// RX bursts that filled a whole batch.
    pub full_batches: AtomicU64,
    /// Data-plane loop iterations that did work / found nothing to do (kept on the first port).
    pub loops_busy: AtomicU64,
    pub loops_idle: AtomicU64,
}

/// Token bucket in bytes (including preamble/IFG). Rate 0 disables shaping.
pub struct Shaper {
    rate_bps: u64,
    tokens: f64,
    burst: f64,
    last: Instant,
}

impl Shaper {
    pub fn new(rate_mbps: u64) -> Self {
        let rate_bps = rate_mbps * 1_000_000;
        let burst = ((rate_bps / 8) as f64 * 0.0002).max(4.0 * 1538.0);
        Shaper {
            rate_bps,
            tokens: burst,
            burst,
            last: Instant::now(),
        }
    }

    pub fn refill(&mut self, now: Instant) {
        if self.rate_bps == 0 {
            return;
        }
        let dt = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + dt * (self.rate_bps / 8) as f64).min(self.burst);
    }

    /// Take tokens for a frame of `len` bytes; false if not enough yet.
    pub fn take(&mut self, len: u32) -> bool {
        if self.rate_bps == 0 {
            return true;
        }
        let cost = (u64::from(len) + WIRE_OVERHEAD) as f64;
        if self.tokens >= cost {
            self.tokens -= cost;
            true
        } else {
            false
        }
    }
}

pub struct Port {
    pub name: String,
    pub ifindex: u32,
    pub mac: [u8; 6],
    pub ctr: Arc<Counters>,
    pub free_tx: Vec<u64>,
    pub fifo: VecDeque<(u64, u32)>,
    pending_fill: Vec<u64>,
    pub shaper: Shaper,
    xsk: Xsk,
    base: NonNull<u8>,
}

// SAFETY: the UMEM area is leaked, process-lifetime memory; a Port is only ever used by one thread at a time.
unsafe impl Send for Port {}

impl Port {
    pub fn open(name: &str, ifindex: u32, mac: [u8; 6], shaper_mbps: u64) -> Result<Port, String> {
        let total = (RX_FRAMES + TX_FRAMES) as usize * FRAME as usize;
        let layout = Layout::from_size_align(total, 4096).map_err(|e| e.to_string())?;
        // SAFETY: non-zero size, valid layout; the memory is intentionally leaked (lives as long as the process).
        let base = NonNull::new(unsafe { alloc_zeroed(layout) }).ok_or("out of memory")?;
        // SAFETY: the area is page aligned, writable and never freed.
        let xsk = unsafe {
            Xsk::open(
                base.as_ptr(),
                total,
                FRAME,
                ifindex,
                0,
                [2048, 2048, RX_FRAMES, TX_FRAMES],
            )
        }
        .map_err(|e| format!("{name}: {e}"))?;
        let pending_fill = (0..RX_FRAMES)
            .map(|i| u64::from(i) * u64::from(FRAME))
            .collect();
        let free_tx = (RX_FRAMES..RX_FRAMES + TX_FRAMES)
            .map(|i| u64::from(i) * u64::from(FRAME))
            .collect();
        Ok(Port {
            name: name.to_string(),
            ifindex,
            mac,
            ctr: Arc::new(Counters::default()),
            free_tx,
            fifo: VecDeque::new(),
            pending_fill,
            shaper: Shaper::new(shaper_mbps),
            xsk,
            base,
        })
    }

    pub fn socket_fd(&self) -> i32 {
        self.xsk.fd()
    }

    /// Dequeue received descriptors (the frames stay ours until returned with `refill`).
    pub fn rx_pop(&mut self, out: &mut [XdpDesc]) -> usize {
        self.xsk.rx.pop(out)
    }

    /// Frame bytes at UMEM offset `addr`.
    pub fn frame(&self, addr: u64, len: u32) -> &[u8] {
        assert!(addr + u64::from(len) <= u64::from((RX_FRAMES + TX_FRAMES) * FRAME));
        // SAFETY: bounds checked above; the area outlives self.
        unsafe { std::slice::from_raw_parts(self.base.as_ptr().add(addr as usize), len as usize) }
    }

    pub fn frame_mut(&mut self, addr: u64, len: u32) -> &mut [u8] {
        assert!(addr + u64::from(len) <= u64::from((RX_FRAMES + TX_FRAMES) * FRAME));
        // SAFETY: as above; &mut self guarantees exclusive access on our side.
        unsafe {
            std::slice::from_raw_parts_mut(self.base.as_ptr().add(addr as usize), len as usize)
        }
    }

    /// Reap TX completions back into the free pool; returns the number reaped.
    pub fn reap(&mut self) -> u32 {
        let mut buf = [0u64; 256];
        let n = self.xsk.comp.pop(&mut buf);
        self.free_tx
            .extend(buf[..n].iter().map(|a| a & !u64::from(FRAME - 1)));
        n as u32
    }

    /// Return RX frames to the fill ring. The ring can take fewer entries than offered; the rest stays in
    /// `pending_fill` and is retried on the next call (frames are never lost).
    pub fn refill(&mut self, addrs: &[u64]) {
        self.pending_fill
            .extend(addrs.iter().map(|a| a & !u64::from(FRAME - 1)));
        if self.pending_fill.is_empty() {
            return;
        }
        let n = self.xsk.fill.push(&self.pending_fill);
        self.pending_fill.drain(..n);
    }

    /// Move shaped frames from the FIFO to the TX ring; returns the number sent.
    pub fn release(&mut self, now: Instant) -> u32 {
        use std::sync::atomic::Ordering::Relaxed;
        // Copy-mode TX sends at most one budget (32 frames) per syscall: keep kicking while descriptors are pending.
        let backlog = self.xsk.tx.pending();
        if backlog > 0 {
            self.xsk.kick_tx();
        }
        if self.fifo.is_empty() {
            return backlog.min(1);
        }
        self.shaper.refill(now);
        let cap = self.xsk.tx.free(self.fifo.len().min(64) as u32) as usize;
        let mut batch = [XdpDesc::default(); 64];
        let mut k = 0;
        let mut by = 0u64;
        while k < cap {
            let Some(&(addr, len)) = self.fifo.front() else {
                break;
            };
            if !self.shaper.take(len) {
                break;
            }
            batch[k] = XdpDesc {
                addr,
                len,
                options: 0,
            };
            self.fifo.pop_front();
            k += 1;
            by += u64::from(len);
        }
        if k > 0 {
            let sent = self.xsk.tx.push(&batch[..k]);
            debug_assert_eq!(sent, k);
            self.xsk.kick_tx();
            self.ctr.tx_packets.fetch_add(k as u64, Relaxed);
            self.ctr.tx_bytes.fetch_add(by, Relaxed);
        }
        (k as u32).max(backlog.min(1))
    }
}
