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
use swd_fib::{Fib, HashFields, ecmp_hash_fields, ecmp_pick};
use swd_qos::{Descriptor, EgressPort, Enqueue, Ticket, WdAction, XorShift64Star};

use crate::{
    cfg,
    lossless::Lossless,
    pkt,
    port::{FRAME, Port},
    shared::{QSnap, Shared, Snap},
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
    /// MMU charge of this frame (P3); released on dequeue or drop.
    pub ticket: Option<Ticket>,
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
    hash_fields: HashFields,
    cfg: &'a [PortCfg],
    resolve: &'a SyncSender<(u32, u32)>,
    /// Loop epoch: a PFC frame re-reads the clock so the pause starts at reception, not at the top of the loop.
    t0: Instant,
}

/// Forward one received frame from port `i`. The RX frame is recycled by the caller.
fn forward(
    ports: &mut [Port],
    eg: &mut [EgressPort<Frame>],
    ll: &mut Lossless,
    rng: &mut XorShift64Star,
    i: usize,
    d: XdpDesc,
    c: &Ctx,
) {
    let len = d.len;
    {
        // PFC / MAC control frames are consumed here, never forwarded.
        let f = ports[i].frame(d.addr, len);
        if len >= 34 && f[12] == 0x88 && f[13] == 0x08 {
            ll.pfc_rx(i, f, c.t0.elapsed().as_nanos() as u64);
            return;
        }
    }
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
        hops[ecmp_pick(
            ecmp_hash_fields(c.seed, &c.hash_fields, &ip.tuple()),
            hops.len(),
        )]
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
    if ll.enabled && ll.wd_action(j, q) == Some(WdAction::Drop) {
        // Watchdog storm on the egress queue: drop at ingress too, so the buffers do not refill.
        ll.wd_record_drop(j, q, len);
        return;
    }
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
    let ticket = if ll.enabled {
        match ll.admit(i, q, j, len) {
            Ok(t) => Some(t),
            Err(_) => {
                // Counted by the MMU (headroom_overflow / threshold / cap).
                dst.free_tx.push(taddr);
                return;
            }
        }
    } else {
        None
    };
    let frame = Frame {
        addr: taddr,
        len,
        ect: tos & 3 != 0,
        ptr: dst.frame_ptr(taddr),
        ticket,
    };
    if let Enqueue::Dropped(_, f) = eg[j].enqueue(q, frame, rng) {
        if let Some(t) = f.ticket {
            ll.release(t);
        }
        dst.free_tx.push(f.addr);
    }
}

fn build_egress(eff: &EffectiveConfig) -> Vec<EgressPort<Frame>> {
    eff.ports
        .iter()
        .map(|p| EgressPort::new(cfg::qos_port(p, eff.buffer_configured)))
        .collect()
}

fn snapshot(
    eg: &[EgressPort<Frame>],
    ports: &[Port],
    ll: &mut Lossless,
    now_ns: u64,
    paused: &[u8],
) -> Snap {
    let qos = ll.snapshot(now_ns, paused);
    let queues = eg
        .iter()
        .zip(ports)
        .enumerate()
        .map(|(pi, (e, p))| {
            std::array::from_fn(|q| {
                let c = e.counters(q);
                QSnap {
                    tx_packets: c.deq_pkts,
                    tx_bytes: c.deq_bytes,
                    drops_tail: c.drops_tail
                        + c.drops_ring_full
                        + p.pool_drops[q]
                        + if ll.enabled {
                            qos.ports[pi].queues[q].drops_threshold
                                + qos.ports[pi].queues[q].drops_cap
                        } else {
                            0
                        },
                    drops_wred: c.drops_wred,
                    ecn_marked: c.ecn_marked,
                    depth_bytes: e.queue_bytes(q),
                }
            })
        })
        .collect();
    Snap { queues, qos }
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
    let mut ll = Lossless::new(&eff);
    let mut pcfg = port_cfgs(&eff);
    let mut seed = eff.ecmp.hash_seed;
    let mut hash_fields = HashFields::from_names(&eff.ecmp.hash_fields);
    let mut cfg_ver = 0u64;
    let mut snap_seen = 0u64;
    let mut clear_seen = 0u64;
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
    let n = ports.len();
    let mut paused = vec![0u8; n];
    let mut queued = vec![0u8; n];
    while !stop.load(Relaxed) {
        if busy_loops + idle_loops >= 4096 {
            shared.loops_busy.fetch_add(busy_loops, Relaxed);
            shared.loops_idle.fetch_add(idle_loops, Relaxed);
            (busy_loops, idle_loops) = (0, 0);
        }
        let now_ns = t0.elapsed().as_nanos() as u64;
        // Config swap happens only here, between iterations: queues keep their frames (reconfigure).
        let cv = shared.cfg_ver.load(Relaxed);
        if cv != cfg_ver {
            if let Some(new) = shared.cfg_pending.lock().expect("cfg lock").take() {
                for (e, p) in eg.iter_mut().zip(&new.ports) {
                    e.reconfigure(cfg::qos_port(p, new.buffer_configured));
                }
                ll.reconfigure(&new);
                pcfg = port_cfgs(&new);
                seed = new.ecmp.hash_seed;
                hash_fields = HashFields::from_names(&new.ecmp.hash_fields);
            }
            cfg_ver = cv;
            shared.cfg_applied.store(cv, Relaxed);
        }
        let cw = shared.clear_wm_req.load(Relaxed);
        if cw != clear_seen {
            ll.clear_watermarks();
            shared.clear_wm_done.store(cw, Relaxed);
            clear_seen = cw;
        }
        let sr = shared.snap_req.load(Relaxed);
        if sr != snap_seen {
            *shared.snap.lock().expect("snap lock") =
                snapshot(&eg, &ports, &mut ll, now_ns, &paused);
            shared.snap_done.store(sr, Relaxed);
            snap_seen = sr;
        }
        let v = shared.fib.version.load(Relaxed);
        if v != ver {
            fib = shared.fib.fib.read().expect("fib lock").clone();
            ver = v;
        }
        let mut work = 0u32;
        for p in ports.iter_mut() {
            work += p.reap();
            p.refill(&[]);
        }
        let c = Ctx {
            fib: &fib,
            seed,
            hash_fields,
            cfg: &pcfg,
            resolve: &resolve,
            t0,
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
                forward(&mut ports, &mut eg, &mut ll, &mut rng, i, *d, &c);
            }
            ports[i].refill(&frames[..n]);
        }
        if ll.enabled {
            for (i, e) in eg.iter().enumerate() {
                queued[i] = (0..8).fold(0u8, |m, q| m | (u8::from(e.queue_pkts(q) > 0) << q));
            }
            ll.watchdog_tick(now_ns, &queued);
            // Storm action `drop`: empty the stormed queues (their MMU charges go back).
            for (i, e) in eg.iter_mut().enumerate() {
                for q in 0..8 {
                    if queued[i] >> q & 1 == 1 && ll.wd_action(i, q) == Some(WdAction::Drop) {
                        while let Some(f) = e.pop_queue(q) {
                            ll.wd_record_drop(i, q, f.len);
                            if let Some(t) = f.ticket {
                                ll.release(t);
                            }
                            ports[i].free_tx.push(f.addr);
                        }
                    }
                }
            }
            for ev in ll.events.drain(..) {
                println!("{ev}");
            }
            ll.poll_pgs(now_ns);
        }
        for i in 0..n {
            paused[i] = if ll.enabled {
                ll.paused_mask(i, now_ns)
            } else {
                0
            };
            eg[i].set_paused_mask(paused[i]);
            // PFC frames go straight to the TX ring, ahead of the data queues.
            if ll.enabled && ll.pfc_tx_due(i, now_ns) && ports[i].can_send_raw() {
                let mac = ports[i].mac;
                if let Some(b) = ll.pfc_tx_poll(i, now_ns, mac) {
                    ports[i].send_raw(&b);
                    work += 1;
                }
            }
        }
        let mut next_ns = u64::MAX; // earliest timer due: shaper, PFC refresh/expiry, watchdog, PG poll
        for (i, (p, e)) in ports.iter_mut().zip(eg.iter_mut()).enumerate() {
            work += p.release(e, now_ns, |f| {
                if let Some(t) = f.ticket {
                    ll.release(t);
                }
            });
            if let Some(t) = e.next_eligible(now_ns) {
                next_ns = next_ns.min(t);
            }
            queued[i] = (0..8).fold(0u8, |m, q| m | (u8::from(e.queue_pkts(q) > 0) << q));
        }
        if let Some(t) = ll.next_deadline(now_ns, &queued) {
            next_ns = next_ns.min(t);
        }
        if work > 0 {
            busy_loops += 1;
            last_work_ns = now_ns;
        } else if next_ns <= now_ns + SPIN_WINDOW_NS {
            busy_loops += 1;
            std::hint::spin_loop(); // a timer (shaper tokens, PFC, watchdog) is due within the spin window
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
