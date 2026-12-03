// SPDX-License-Identifier: Apache-2.0
//! Control socket (`/run/mira/swd.sock`, newline-delimited JSON) and the counter/state/FIB views it serves.

use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read, Write},
    net::Ipv4Addr,
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

use swd_config::{
    ConfigDb,
    control::{
        self, Counters, Fib, Neighbor, NextHop, PortCounters, PortDrops, PortState, QueueCounters,
        QueueDrops, Request, Response, Route, State,
    },
};

use crate::{cfg, shared::Shared};

/// Raw (monotonic) values of one port at one instant.
#[derive(Clone, Default)]
struct Raw {
    rx_packets: u64,
    rx_bytes: u64,
    tx_packets: u64,
    tx_bytes: u64,
    drops: PortDrops,
    q: [(u64, u64, u64, u64, u64); 8], // tx_packets, tx_bytes, tail, wred, ecn
}

pub struct Control {
    pub shared: Arc<Shared>,
    db: Mutex<ConfigDb>,
    applied_addrs: Mutex<HashSet<(String, String)>>,
    eff: Mutex<Arc<swd_config::EffectiveConfig>>,
    baseline: Mutex<Vec<Raw>>,
}

fn raw_all(shared: &Shared) -> (Vec<Raw>, Vec<[crate::shared::QSnap; 8]>) {
    let snap = shared.fresh_snapshot();
    let raws = shared
        .ports
        .iter()
        .zip(&snap)
        .map(|(p, qs)| {
            let c = &p.ctr;
            let mut r = Raw {
                rx_packets: c.rx_packets.load(Relaxed),
                rx_bytes: c.rx_bytes.load(Relaxed),
                tx_packets: c.tx_packets.load(Relaxed),
                tx_bytes: c.tx_bytes.load(Relaxed),
                drops: PortDrops {
                    parse_error: c.drop_parse.load(Relaxed),
                    no_route: c.drop_no_route.load(Relaxed),
                    neigh_miss: c.drop_neigh_miss.load(Relaxed),
                    ttl_expired: c.drop_ttl.load(Relaxed),
                    tx_error: 0,
                    tx_full: 0,
                    no_port: c.drop_no_port.load(Relaxed),
                    hairpin: c.drop_hairpin.load(Relaxed),
                    local_dst: c.drop_local.load(Relaxed),
                    egress_mtu: c.drop_mtu.load(Relaxed),
                    admin_down: c.drop_admin.load(Relaxed),
                },
                ..Raw::default()
            };
            for (d, q) in r.q.iter_mut().zip(qs) {
                *d = (
                    q.tx_packets,
                    q.tx_bytes,
                    q.drops_tail,
                    q.drops_wred,
                    q.ecn_marked,
                );
            }
            r
        })
        .collect();
    (raws, snap)
}

impl Control {
    pub fn new(
        shared: Arc<Shared>,
        db: ConfigDb,
        eff: Arc<swd_config::EffectiveConfig>,
        applied: HashSet<(String, String)>,
    ) -> Self {
        let n = shared.ports.len();
        Control {
            shared,
            db: Mutex::new(db),
            applied_addrs: Mutex::new(applied),
            eff: Mutex::new(eff),
            baseline: Mutex::new(vec![Raw::default(); n]),
        }
    }

    /// Counters since the last `clear_counters` (queue depth is instantaneous).
    pub fn counters(&self) -> Counters {
        self.counters_with(true)
    }

    /// `since_clear`: subtract the `clear counters` baseline; Prometheus output uses raw monotonic values.
    pub fn counters_with(&self, since_clear: bool) -> Counters {
        let (raws, snap) = raw_all(&self.shared);
        let mut base = self.baseline.lock().expect("baseline lock").clone();
        if !since_clear {
            base = vec![Raw::default(); base.len()];
        }
        let sub = |a: u64, b: u64| a.saturating_sub(b);
        let ports = self
            .shared
            .ports
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let (r, b) = (&raws[i], &base[i]);
                PortCounters {
                    port: p.name.clone(),
                    rx_packets: sub(r.rx_packets, b.rx_packets),
                    rx_bytes: sub(r.rx_bytes, b.rx_bytes),
                    tx_packets: sub(r.tx_packets, b.tx_packets),
                    tx_bytes: sub(r.tx_bytes, b.tx_bytes),
                    drops: PortDrops {
                        parse_error: sub(r.drops.parse_error, b.drops.parse_error),
                        no_route: sub(r.drops.no_route, b.drops.no_route),
                        neigh_miss: sub(r.drops.neigh_miss, b.drops.neigh_miss),
                        ttl_expired: sub(r.drops.ttl_expired, b.drops.ttl_expired),
                        tx_error: sub(r.drops.tx_error, b.drops.tx_error),
                        tx_full: 0,
                        no_port: sub(r.drops.no_port, b.drops.no_port),
                        hairpin: sub(r.drops.hairpin, b.drops.hairpin),
                        local_dst: sub(r.drops.local_dst, b.drops.local_dst),
                        egress_mtu: sub(r.drops.egress_mtu, b.drops.egress_mtu),
                        admin_down: sub(r.drops.admin_down, b.drops.admin_down),
                    },
                    queues: (0..8)
                        .map(|q| {
                            let (x, y) = (r.q[q], b.q[q]);
                            QueueCounters {
                                queue: q as u8,
                                tx_packets: sub(x.0, y.0),
                                tx_bytes: sub(x.1, y.1),
                                drops: QueueDrops {
                                    tail: sub(x.2, y.2),
                                    wred: sub(x.3, y.3),
                                },
                                ecn_marked: sub(x.4, y.4),
                                depth_bytes: snap[i][q].depth_bytes,
                            }
                        })
                        .collect(),
                }
            })
            .collect();
        Counters { ports }
    }

    fn clear(&self, port: Option<&str>) -> Result<(), String> {
        let want = match port {
            None => None,
            Some(p) => Some(
                swd_config::naming::normalize_port(p)
                    .ok_or_else(|| format!("unknown port {p:?}"))?,
            ),
        };
        if let Some(w) = &want
            && !self.shared.ports.iter().any(|p| &p.name == w)
        {
            return Err(format!("unknown port {w:?}"));
        }
        let (raws, _) = raw_all(&self.shared);
        let mut base = self.baseline.lock().expect("baseline lock");
        for (i, p) in self.shared.ports.iter().enumerate() {
            if want.as_ref().is_none_or(|w| w == &p.name) {
                base[i] = raws[i].clone();
            }
        }
        Ok(())
    }

    fn fib(&self) -> Fib {
        let st = self.shared.fib.kstate.read().expect("kstate").clone();
        let port_of = |ifindex: u32| {
            self.shared
                .ports
                .iter()
                .find(|p| p.ifindex == ifindex)
                .map(|p| p.name.clone())
        };
        let ip = |v: u32| Ipv4Addr::from(v).to_string();
        let mut routes = Vec::new();
        for r in &st.routes {
            let hops: Vec<NextHop> = r
                .nexthops
                .iter()
                .filter_map(|h| {
                    Some(NextHop {
                        via: h.gw.map(ip),
                        port: port_of(h.ifindex)?,
                    })
                })
                .collect();
            if hops.is_empty() {
                continue;
            }
            let proto = if hops.iter().all(|h| h.via.is_none()) {
                "connected"
            } else {
                "kernel"
            };
            routes.push(Route {
                prefix: format!("{}/{}", ip(r.dst), r.prefix_len),
                proto: proto.into(),
                next_hops: hops,
            });
        }
        let neighbors = st
            .neighs
            .iter()
            .filter_map(|n| {
                let m = n.mac;
                Some(Neighbor {
                    ip: ip(n.ip),
                    mac: format!(
                        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                        m[0], m[1], m[2], m[3], m[4], m[5]
                    ),
                    port: port_of(n.ifindex)?,
                    state: "reachable".into(),
                })
            })
            .collect();
        Fib { routes, neighbors }
    }

    pub fn state(&self) -> State {
        let miss = self
            .shared
            .ports
            .iter()
            .map(|p| p.ctr.drop_neigh_miss.load(Relaxed))
            .sum();
        State {
            version: env!("CARGO_PKG_VERSION").into(),
            uptime_secs: self.shared.started.elapsed().as_secs(),
            ports: self
                .shared
                .ports
                .iter()
                .map(|p| PortState {
                    port: p.name.clone(),
                    oper_up: std::fs::read_to_string(format!("/sys/class/net/{}/carrier", p.alias))
                        .is_ok_and(|s| s.trim() == "1"),
                })
                .collect(),
            neigh_miss_total: miss,
        }
    }

    fn apply(&self, new: ConfigDb) -> Result<(), String> {
        let eff = new.validate().map_err(|e| e.to_string())?;
        let cur: Vec<_> = self
            .shared
            .ports
            .iter()
            .map(|p| (p.name.clone(), p.alias.clone()))
            .collect();
        let new_ports: Vec<_> = eff
            .ports
            .iter()
            .map(|p| (p.name.clone(), p.alias.clone()))
            .collect();
        if cur != new_ports {
            return Err(format!(
                "the port set cannot change at run time (running {cur:?}); restart mira-swd"
            ));
        }
        let eff = Arc::new(eff);
        let prev = self.eff.lock().expect("eff lock").clone();
        let mut applied = self.applied_addrs.lock().expect("addrs lock");
        // Validate (done) -> swap the data plane -> kernel changes; undo the swap if the kernel step fails.
        self.shared.apply(eff.clone())?;
        if let Err(e) = cfg::apply_kernel(&eff, &mut applied) {
            let _ = self.shared.apply(prev.clone());
            let _ = cfg::apply_kernel(&prev, &mut applied);
            return Err(format!("kernel: {e} (previous config restored)"));
        }
        *self.eff.lock().expect("eff lock") = eff;
        *self.db.lock().expect("db lock") = new;
        Ok(())
    }

    pub fn handle(&self, req: Request) -> Response {
        let err = |m: String| Response::Error { message: m };
        match req {
            Request::GetConfig => Response::Config {
                config: self.db.lock().expect("db lock").clone(),
            },
            Request::ApplyConfig { config } => match self.apply(config) {
                Ok(()) => Response::Applied,
                Err(m) => err(m),
            },
            Request::GetCounters => Response::Counters {
                counters: self.counters(),
            },
            Request::ClearCounters { port } => match self.clear(port.as_deref()) {
                Ok(()) => Response::Cleared,
                Err(m) => err(m),
            },
            Request::GetFib => Response::Fib { fib: self.fib() },
            Request::GetState => Response::State {
                state: self.state(),
            },
            Request::GetQosCounters | Request::ClearWatermarks { .. } => {
                err("not implemented yet (P3 milestone 2)".into())
            }
        }
    }
}

/// Peer uid via SO_PEERCRED (only root may use the control socket).
fn peer_uid(s: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: cred is a valid buffer of len bytes.
    let rc = unsafe {
        libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &mut len,
        )
    };
    (rc == 0).then_some(cred.uid)
}

fn serve_one(ctl: &Control, s: UnixStream) {
    if peer_uid(&s) != Some(0) {
        return;
    }
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
    let mut line = String::new();
    let Ok(rs) = s.try_clone() else { return };
    // One request line, at most 1 MiB.
    if BufReader::new(rs.take(1 << 20))
        .read_line(&mut line)
        .is_err()
    {
        return;
    }
    let resp = match control::decode::<Request>(&line) {
        Ok(r) => ctl.handle(r),
        Err(m) => Response::Error { message: m },
    };
    let mut out = control::encode(&resp);
    out.push('\n');
    let _ = (&s).write_all(out.as_bytes());
}

pub fn serve(ctl: Arc<Control>, path: &str, stop: &AtomicBool) -> Result<(), String> {
    if let Some(dir) = Path::new(path).parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let _ = std::fs::remove_file(path);
    // SAFETY: umask only affects this process's file creation mode.
    let old = unsafe { libc::umask(0o177) };
    let l = UnixListener::bind(path);
    // SAFETY: restore the previous umask.
    unsafe { libc::umask(old) };
    let l = l.map_err(|e| format!("bind {path}: {e}"))?;
    l.set_nonblocking(true).map_err(|e| e.to_string())?;
    while !stop.load(Relaxed) {
        match l.accept() {
            Ok((s, _)) => {
                let _ = s.set_nonblocking(false);
                serve_one(&ctl, s);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => eprintln!("swd: control accept: {e}"),
        }
    }
    let _ = std::fs::remove_file(path);
    Ok(())
}
