// SPDX-License-Identifier: Apache-2.0
//! The data plane: one busy-polling thread over all ports. Classify -> route -> neighbour -> rewrite -> egress
//! queues (`swd-qos`) -> shaper/scheduler -> TX ring.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::SyncSender,
    },
    time::Instant,
};

use swd_config::EffectiveConfig;
use swd_fib::{Fib, ecmp_hash, ecmp_pick};
use swd_qos::{Descriptor, EgressPort, Enqueue, XorShift64Star};

use crate::{
    cfg, pkt,
    port::{FRAME, Port},
    shared::{QSnap, Shared},
    xsk::XdpDesc,
};

const BATCH: usize = 64;
/// TX frames kept back for strict queues once the pool runs low, so exhaustion by DWRR queues cannot starve them.
const POOL_RESERVE: usize = 1024;
/// Busy-poll while there is work, or a timer is due within this window; otherwise block in `ppoll`.
const SPIN_WINDOW_NS: u64 = 50_000;
/// Longest block: bounds the latency of the control threads' config, snapshot, FIB and stop requests.
const MAX_SLEEP_NS: u64 = 2_000_000;

/// A frame in an egress port's UMEM, as queued by `swd-qos`.
#[derive(Debug)]
pub struct Frame {
    pub addr: u64,
    pub len: u32,
    ect: bool,
    ptr: *mut u8,
}

impl Descriptor for Frame {
    fn frame_len(&self) -> u32 {
        self.len
    }
    fn ect(&self) -> bool {
        self.ect
    }
    fn set_ce(&mut self) {
        // SAFETY: `ptr` points at `len` bytes of a TX frame owned by this descriptor.
        let f = unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len as usize) };
        pkt::set_ce(f);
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

/// Per-port data-plane view of the config.
struct PortCfg {
    cls: [u8; 64],
    admin_up: bool,
    mtu: u32,
    strict: [bool; 8],
}

fn port_cfgs(eff: &EffectiveConfig) -> Vec<PortCfg> {
    eff.ports
        .iter()
        .map(|p| {
            let mut strict = [false; 8];
            for q in &p.queues {
                strict[usize::from(q.queue) & 7] = q.kind == swd_config::SchedType::Strict;
            }
            PortCfg {
                cls: cfg::dscp_table(p),
                admin_up: p.admin_up,
                mtu: p.mtu,
                strict,
            }
        })
        .collect()
}

struct Ctx<'a> {
    fib: &'a Fib,
    seed: u32,
    cfg: &'a [PortCfg],
    resolve: &'a SyncSender<(u32, u32)>,
}

/// Forward one received frame from port `i`. The RX frame is recycled by the caller.
fn forward(
    ports: &mut [Port],
    eg: &mut [EgressPort<Frame>],
    rng: &mut XorShift64Star,
    i: usize,
    d: XdpDesc,
    c: &Ctx,
) {
    let len = d.len;
    let ctr = ports[i].ctr.clone();
    ctr.rx_packets.fetch_add(1, Relaxed);
    ctr.rx_bytes.fetch_add(u64::from(len), Relaxed);
    let Some(ip) = pkt::parse(ports[i].frame(d.addr, len)) else {
        ctr.drop_parse.fetch_add(1, Relaxed);
        return;
    };
    if ip.ttl <= 1 {
        // Normally the XDP program passes these to the kernel; there is no ICMP Time Exceeded in P2.
        ctr.drop_ttl.fetch_add(1, Relaxed);
        return;
    }
    if len > FRAME - 256 {
        ctr.drop_parse.fetch_add(1, Relaxed);
        return;
    }
    if !c.cfg[i].admin_up {
        ctr.drop_admin.fetch_add(1, Relaxed);
        return;
    }
    if c.fib.is_local(ip.dst) {
        ctr.drop_local.fetch_add(1, Relaxed);
        return;
    }
    let Some(hops) = c.fib.route(ip.dst) else {
        ctr.drop_no_route.fetch_add(1, Relaxed);
        return;
    };
    let hop = if hops.len() > 1 {
        hops[ecmp_pick(ecmp_hash(c.seed, &ip.tuple()), hops.len())]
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
    if !c.cfg[j].admin_up {
        ctr.drop_admin.fetch_add(1, Relaxed);
        return;
    }
    if len > c.cfg[j].mtu + 14 {
        ctr.drop_mtu.fetch_add(1, Relaxed);
        return;
    }
    let nh = hop.gw.unwrap_or(ip.dst);
    let Some(dmac) = c.fib.neigh(hop.ifindex, nh) else {
        ctr.drop_neigh_miss.fetch_add(1, Relaxed);
        let _ = c.resolve.try_send((hop.ifindex, nh));
        return;
    };
    let tos = pkt::tos(ports[i].frame(d.addr, len));
    let q = usize::from(c.cfg[i].cls[usize::from(tos >> 2)] & 7);
    let (src, dst) = two_mut(ports, i, j);
    let scarce = dst.free_tx.len() <= POOL_RESERVE && !c.cfg[j].strict[q];
    let Some(taddr) = (if scarce { None } else { dst.free_tx.pop() }) else {
        dst.pool_drops[q] += 1;
        return;
    };
    let smac = dst.mac;
    let out = dst.frame_mut(taddr, len);
    out.copy_from_slice(src.frame(d.addr, len));
    pkt::rewrite(out, dmac, smac);
    let frame = Frame {
        addr: taddr,
        len,
        ect: tos & 3 != 0,
        ptr: dst.frame_ptr(taddr),
    };
    if let Enqueue::Dropped(_, f) = eg[j].enqueue(q, frame, rng) {
        dst.free_tx.push(f.addr);
    }
}

fn build_egress(eff: &EffectiveConfig) -> Vec<EgressPort<Frame>> {
    eff.ports
        .iter()
        .map(|p| EgressPort::new(cfg::qos_port(p)))
        .collect()
}

fn snapshot(eg: &[EgressPort<Frame>], ports: &[Port]) -> Vec<[QSnap; 8]> {
    eg.iter()
        .zip(ports)
        .map(|(e, p)| {
            std::array::from_fn(|q| {
                let c = e.counters(q);
                QSnap {
                    tx_packets: c.deq_pkts,
                    tx_bytes: c.deq_bytes,
                    drops_tail: c.drops_tail + c.drops_ring_full + p.pool_drops[q],
                    drops_wred: c.drops_wred,
                    ecn_marked: c.ecn_marked,
                    depth_bytes: e.queue_bytes(q),
                }
            })
        })
        .collect()
}

/// Run until `stop` is set. `eff` is the initial config (ports in the same order as `ports`).
pub fn run(
    mut ports: Vec<Port>,
    eff: Arc<EffectiveConfig>,
    shared: &Shared,
    resolve: SyncSender<(u32, u32)>,
    stop: &AtomicBool,
) {
    let t0 = Instant::now();
    let mut ver = u64::MAX;
    let mut fib = Arc::new(Fib::default());
    let mut eg = build_egress(&eff);
    let mut pcfg = port_cfgs(&eff);
    let mut seed = eff.ecmp.hash_seed;
    let mut cfg_ver = 0u64;
    let mut snap_seen = 0u64;
    let mut rng = XorShift64Star::new(0x5eed_1234_abcd);
    let mut last_work_ns = 0u64;
    let mut pfds: Vec<libc::pollfd> = ports
        .iter()
        .map(|p| libc::pollfd {
            fd: p.socket_fd(),
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    let (mut busy_loops, mut idle_loops) = (0u64, 0u64);
    let mut descs = [XdpDesc::default(); BATCH];
    let mut frames = [0u64; BATCH];
    while !stop.load(Relaxed) {
        if busy_loops + idle_loops >= 4096 {
            shared.loops_busy.fetch_add(busy_loops, Relaxed);
            shared.loops_idle.fetch_add(idle_loops, Relaxed);
            (busy_loops, idle_loops) = (0, 0);
        }
        // Config swap happens only here, between iterations: queues keep their frames (reconfigure).
        let cv = shared.cfg_ver.load(Relaxed);
        if cv != cfg_ver {
            if let Some(new) = shared.cfg_pending.lock().expect("cfg lock").take() {
                for (e, p) in eg.iter_mut().zip(&new.ports) {
                    e.reconfigure(cfg::qos_port(p));
                }
                pcfg = port_cfgs(&new);
                seed = new.ecmp.hash_seed;
            }
            cfg_ver = cv;
            shared.cfg_applied.store(cv, Relaxed);
        }
        let sr = shared.snap_req.load(Relaxed);
        if sr != snap_seen {
            *shared.snap.lock().expect("snap lock") = snapshot(&eg, &ports);
            shared.snap_done.store(sr, Relaxed);
            snap_seen = sr;
        }
        let v = shared.fib.version.load(Relaxed);
        if v != ver {
            fib = shared.fib.fib.read().expect("fib lock").clone();
            ver = v;
        }
        let now_ns = t0.elapsed().as_nanos() as u64;
        let mut work = 0u32;
        for p in ports.iter_mut() {
            work += p.reap();
            p.refill(&[]);
        }
        let c = Ctx {
            fib: &fib,
            seed,
            cfg: &pcfg,
            resolve: &resolve,
        };
        for i in 0..ports.len() {
            let n = ports[i].rx_pop(&mut descs);
            for (f, d) in frames.iter_mut().zip(&descs[..n]) {
                *f = d.addr;
            }
            if n == 0 {
                continue;
            }
            work += n as u32;
            for d in &descs[..n] {
                forward(&mut ports, &mut eg, &mut rng, i, *d, &c);
            }
            ports[i].refill(&frames[..n]);
        }
        let mut pending = false;
        let mut next_ns = u64::MAX; // earliest timer due (shaper release; P3: PFC refresh, watchdog)
        for (p, e) in ports.iter_mut().zip(eg.iter_mut()) {
            work += p.release(e, now_ns);
            pending |= !e.is_empty();
            if let Some(t) = e.next_eligible(now_ns) {
                next_ns = next_ns.min(t);
            }
        }
        // Hook for P3 timers: `next_ns = next_ns.min(<pfc refresh | watchdog deadline>)`.
        if work > 0 {
            busy_loops += 1;
            last_work_ns = now_ns;
        } else if pending && next_ns <= now_ns + SPIN_WINDOW_NS {
            busy_loops += 1;
            std::hint::spin_loop(); // shaper tokens due within the spin window
        } else if now_ns.saturating_sub(last_work_ns) < SPIN_WINDOW_NS {
            idle_loops += 1;
            std::hint::spin_loop(); // just had work: more is likely, stay hot
        } else {
            // Idle: block until a frame arrives on any port or the next timer is due.
            idle_loops += 1;
            let wait = next_ns.saturating_sub(now_ns).min(MAX_SLEEP_NS);
            shared.loops_busy.fetch_add(busy_loops, Relaxed);
            shared.loops_idle.fetch_add(idle_loops, Relaxed);
            (busy_loops, idle_loops) = (0, 0);
            wait_rx(&mut pfds, wait);
        }
    }
}

/// Block until any XSK fd has RX data or `timeout_ns` elapsed (microsecond-scale precision via `ppoll`).
fn wait_rx(pfds: &mut [libc::pollfd], timeout_ns: u64) {
    let ts = libc::timespec {
        tv_sec: (timeout_ns / 1_000_000_000) as libc::time_t,
        tv_nsec: (timeout_ns % 1_000_000_000) as libc::c_long,
    };
    // SAFETY: `pfds` is a valid array of pollfd and `ts` outlives the call; no signal mask.
    unsafe {
        libc::ppoll(
            pfds.as_mut_ptr(),
            pfds.len() as libc::nfds_t,
            &ts,
            std::ptr::null(),
        );
    }
}
