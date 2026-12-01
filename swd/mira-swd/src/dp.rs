// SPDX-License-Identifier: Apache-2.0
//! The data plane: one busy-polling thread over all ports. No QoS yet: a plain FIFO per egress port.

use std::{
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc::SyncSender,
    },
    time::{Duration, Instant},
};

use swd_fib::{Fib, ecmp_hash, ecmp_pick};
use xdpilone::xdp::XdpDesc;

use crate::{
    pkt,
    port::{FRAME, Port},
};

const BATCH: usize = 64;
/// Spin this many empty iterations before backing off to short sleeps.
const SPIN_LIMIT: u32 = 20_000;

/// FIB snapshot published by the control thread.
pub struct SharedFib {
    pub fib: RwLock<Arc<Fib>>,
    pub version: AtomicU64,
}

impl SharedFib {
    pub fn new() -> Self {
        SharedFib {
            fib: RwLock::new(Arc::new(Fib::default())),
            version: AtomicU64::new(0),
        }
    }

    pub fn publish(&self, fib: Fib) {
        *self.fib.write().expect("fib lock") = Arc::new(fib);
        self.version.fetch_add(1, Relaxed);
    }
}

fn two_mut(ports: &mut [Port], a: usize, b: usize) -> (&mut Port, &mut Port) {
    debug_assert!(a != b);
    if a < b {
        let (l, r) = ports.split_at_mut(b);
        (&mut l[a], &mut r[0])
    } else {
        let (l, r) = ports.split_at_mut(a);
        (&mut r[0], &mut l[b])
    }
}

/// Forward one received frame from port `i`. Returns after counting; the RX frame is recycled by the caller.
fn forward(
    ports: &mut [Port],
    i: usize,
    d: XdpDesc,
    fib: &Fib,
    seed: u32,
    resolve: &SyncSender<(u32, u32)>,
) {
    let len = d.len;
    let ctr = ports[i].ctr.clone();
    ctr.rx_packets.fetch_add(1, Relaxed);
    ctr.rx_bytes.fetch_add(u64::from(len), Relaxed);
    let Some(ip) = pkt::parse(ports[i].frame(d.addr, len)) else {
        ctr.drop_parse.fetch_add(1, Relaxed);
        return;
    };
    if ip.ttl <= 1 || len > FRAME - 256 {
        ctr.drop_parse.fetch_add(1, Relaxed);
        return;
    }
    let Some(hops) = fib.route(ip.dst) else {
        ctr.drop_no_route.fetch_add(1, Relaxed);
        return;
    };
    let hop = if hops.len() > 1 {
        hops[ecmp_pick(ecmp_hash(seed, &ip.tuple()), hops.len())]
    } else {
        hops[0]
    };
    let Some(j) = ports.iter().position(|p| p.ifindex == hop.ifindex) else {
        ctr.drop_no_port.fetch_add(1, Relaxed);
        return;
    };
    if j == i {
        ctr.drop_hairpin.fetch_add(1, Relaxed);
        return;
    }
    let nh = hop.gw.unwrap_or(ip.dst);
    let Some(dmac) = fib.neigh(hop.ifindex, nh) else {
        ctr.drop_neigh_miss.fetch_add(1, Relaxed);
        let _ = resolve.try_send((hop.ifindex, nh));
        return;
    };
    let (src, dst) = two_mut(ports, i, j);
    let Some(taddr) = dst.free_tx.pop() else {
        dst.ctr.drop_tx_full.fetch_add(1, Relaxed);
        return;
    };
    let smac = dst.mac;
    let out = dst.frame_mut(taddr, len);
    out.copy_from_slice(src.frame(d.addr, len));
    pkt::rewrite(out, dmac, smac);
    dst.fifo.push_back((taddr, len));
}

/// Run until `stop` is set.
pub fn run(
    mut ports: Vec<Port>,
    shared: &SharedFib,
    seed: u32,
    resolve: SyncSender<(u32, u32)>,
    stop: &AtomicBool,
) {
    let mut ver = u64::MAX;
    let mut fib = Arc::new(Fib::default());
    let mut idle = 0u32;
    let (mut busy_loops, mut idle_loops) = (0u64, 0u64);
    let mut descs = [XdpDesc {
        addr: 0,
        len: 0,
        options: 0,
    }; BATCH];
    let mut frames = [0u64; BATCH];
    while !stop.load(Relaxed) {
        if (busy_loops + idle_loops) >= 4096 {
            ports[0].ctr.loops_busy.fetch_add(busy_loops, Relaxed);
            ports[0].ctr.loops_idle.fetch_add(idle_loops, Relaxed);
            (busy_loops, idle_loops) = (0, 0);
        }
        let v = shared.version.load(Relaxed);
        if v != ver {
            fib = shared.fib.read().expect("fib lock").clone();
            ver = v;
        }
        let now = Instant::now();
        let mut work = 0u32;
        for p in ports.iter_mut() {
            work += p.reap();
            p.refill(&[]);
        }
        for i in 0..ports.len() {
            let n = {
                let mut r = ports[i].rx.receive(BATCH as u32);
                let mut k = 0;
                while let Some(d) = r.read() {
                    descs[k] = d;
                    frames[k] = d.addr;
                    k += 1;
                }
                r.release();
                k
            };
            if n == 0 {
                continue;
            }
            work += n as u32;
            if n == BATCH {
                ports[i].ctr.full_batches.fetch_add(1, Relaxed);
            }
            for d in &descs[..n] {
                forward(&mut ports, i, *d, &fib, seed, &resolve);
            }
            ports[i].refill(&frames[..n]);
        }
        let mut pending = false;
        for p in ports.iter_mut() {
            work += p.release(now);
            pending |= !p.fifo.is_empty();
        }
        if work > 0 {
            busy_loops += 1;
            idle = 0;
        } else if pending {
            busy_loops += 1;
            std::hint::spin_loop(); // waiting for shaper tokens
        } else {
            idle_loops += 1;
            idle = idle.saturating_add(1);
            if idle > SPIN_LIMIT {
                std::thread::sleep(Duration::from_micros(50));
            } else {
                std::hint::spin_loop();
            }
        }
    }
}
