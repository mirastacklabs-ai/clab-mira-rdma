// SPDX-License-Identifier: Apache-2.0
//! One AF_XDP port: UMEM, rings, TX frame pool and the drain of the egress queues into the TX ring.

use std::{
    alloc::{Layout, alloc_zeroed},
    ptr::NonNull,
    sync::{Arc, atomic::AtomicU64},
};

use swd_config::TX_INFLIGHT_CAP;
use swd_qos::EgressPort;

use crate::{
    dp::Frame,
    xsk::{XdpDesc, Xsk},
};

pub const FRAME: u32 = 4096;
const RX_FRAMES: u32 = 1024;
const TX_FRAMES: u32 = 8192;
// Max descriptors submitted to the TX ring but not yet consumed by the kernel, per port: 2x the per-loop
// dequeue batch (64). A PFC pause cannot recall descriptors already in the ring and swd's own PFC frames
// (`send_raw`) queue behind them, so a deep ring (up to 1024 entries) delays pause onset by that many frames
// of wire time. Frames wait in the swd egress queues instead, where pause takes effect at the next dequeue.
// It also bounds the MMU's release lag: the MMU releases at ring push, not when the frame is on the wire,
// so at most this many frames are uncharged but not yet sent. Throughput risk: the loop must refill within
// the kernel's drain time of 128 frames (copy mode sends 32 per syscall); we kick whenever a backlog exists.
// The constant lives in `swd_config` because the PFC headroom slack is derived from it (D34).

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
    pub drop_ttl: AtomicU64,
    pub drop_local: AtomicU64,
    pub drop_mtu: AtomicU64,
    pub drop_admin: AtomicU64,
}

pub struct Port {
    pub name: String,
    pub ifindex: u32,
    pub mac: [u8; 6],
    pub ctr: Arc<Counters>,
    pub free_tx: Vec<u64>,
    /// Frames refused because the TX frame pool was exhausted (counted as tail drops of the target queue).
    pub pool_drops: [u64; 8],
    pending_fill: Vec<u64>,
    xsk: Xsk,
    base: NonNull<u8>,
}

// SAFETY: the UMEM area is leaked, process-lifetime memory; a Port is only ever used by one thread at a time.
unsafe impl Send for Port {}

impl Port {
    pub fn open(name: &str, ifindex: u32, mac: [u8; 6]) -> Result<Port, String> {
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
                [2048, 2048, RX_FRAMES, 1024],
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
            pool_drops: [0; 8],
            pending_fill,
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
        if n > 0 && self.xsk.fill_needs_wakeup() {
            self.xsk.wake_rx();
        }
    }

    /// Pointer to the frame at UMEM offset `addr` (valid for `FRAME` bytes while the port lives).
    pub fn frame_ptr(&mut self, addr: u64) -> *mut u8 {
        self.frame_mut(addr, 1).as_mut_ptr()
    }

    /// True if a control frame can be sent right now (a free TX frame and a TX ring slot).
    pub fn can_send_raw(&mut self) -> bool {
        !self.free_tx.is_empty() && self.xsk.tx.free(1) >= 1
    }

    /// Send a locally generated frame (PFC) straight to the TX ring, ahead of the data queues. Uses any free TX
    /// frame, ignoring the strict-queue reserve. Returns false if there is no room.
    pub fn send_raw(&mut self, bytes: &[u8]) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        if bytes.len() > FRAME as usize || !self.can_send_raw() {
            return false;
        }
        let Some(addr) = self.free_tx.pop() else {
            return false;
        };
        self.frame_mut(addr, bytes.len() as u32)
            .copy_from_slice(bytes);
        let d = XdpDesc {
            addr,
            len: bytes.len() as u32,
            options: 0,
        };
        let sent = self.xsk.tx.push(&[d]);
        debug_assert_eq!(sent, 1);
        self.xsk.kick_tx();
        self.ctr.tx_packets.fetch_add(1, Relaxed);
        self.ctr.tx_bytes.fetch_add(bytes.len() as u64, Relaxed);
        true
    }

    /// Dequeue from the egress queues (shaper + scheduler) into the TX ring; returns the work done.
    pub fn release(
        &mut self,
        eg: &mut EgressPort<Frame>,
        now_ns: u64,
        mut on_deq: impl FnMut(&Frame),
    ) -> u32 {
        use std::sync::atomic::Ordering::Relaxed;
        // Copy-mode TX sends at most one budget (32 frames) per syscall: keep kicking while descriptors are pending.
        let backlog = self.xsk.tx.pending();
        if backlog > 0 {
            self.xsk.kick_tx(); // copy mode sends one budget per syscall, so a backlog always needs a kick
        }
        if !eg.has_unpaused() {
            return backlog.min(1);
        }
        let cap = (self
            .xsk
            .tx
            .free(64)
            .min(TX_INFLIGHT_CAP.saturating_sub(backlog))) as usize;
        if cap == 0 {
            return backlog.min(1);
        }
        let mut batch = [XdpDesc::default(); 64];
        let mut k = 0;
        let mut by = 0u64;
        while k < cap {
            let Some((_, f)) = eg.dequeue(now_ns) else {
                break;
            };
            on_deq(&f);
            batch[k] = XdpDesc {
                addr: f.addr,
                len: f.len,
                options: 0,
            };
            k += 1;
            by += u64::from(f.len);
        }
        if k > 0 {
            let sent = self.xsk.tx.push(&batch[..k]);
            debug_assert_eq!(sent, k);
            if self.xsk.tx_needs_wakeup() || backlog > 0 {
                self.xsk.kick_tx();
            }
            self.ctr.tx_packets.fetch_add(k as u64, Relaxed);
            self.ctr.tx_bytes.fetch_add(by, Relaxed);
        }
        (k as u32).max(backlog.min(1))
    }
}
