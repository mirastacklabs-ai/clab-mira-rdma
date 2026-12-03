// SPDX-License-Identifier: Apache-2.0
//! Prometheus text exporter on `:9101/metrics` (names are stable for the P5 dashboards).

use std::{
    fmt::Write as _,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

use crate::control::Control;

fn render(ctl: &Control) -> String {
    let c = ctl.counters_with(false);
    let mut o = String::new();
    let fam = |o: &mut String, name: &str, help: &str, ty: &str| {
        let _ = writeln!(o, "# HELP {name} {help}\n# TYPE {name} {ty}");
    };
    for (name, help, f) in [
        (
            "mira_port_rx_packets_total",
            "Packets received on the port.",
            0,
        ),
        ("mira_port_rx_bytes_total", "Bytes received on the port.", 1),
        (
            "mira_port_tx_packets_total",
            "Packets transmitted on the port.",
            2,
        ),
        (
            "mira_port_tx_bytes_total",
            "Bytes transmitted on the port.",
            3,
        ),
    ] {
        fam(&mut o, name, help, "counter");
        for p in &c.ports {
            let v = [p.rx_packets, p.rx_bytes, p.tx_packets, p.tx_bytes][f];
            let _ = writeln!(o, "{name}{{port=\"{}\"}} {v}", p.port);
        }
    }
    fam(
        &mut o,
        "mira_port_drops_total",
        "Packets dropped before queueing, by reason.",
        "counter",
    );
    for p in &c.ports {
        for (r, v) in [
            ("parse_error", p.drops.parse_error),
            ("no_route", p.drops.no_route),
            ("neigh_miss", p.drops.neigh_miss),
            ("ttl_expired", p.drops.ttl_expired),
            ("tx_error", p.drops.tx_error),
            ("no_port", p.drops.no_port),
            ("hairpin", p.drops.hairpin),
            ("local_dst", p.drops.local_dst),
            ("egress_mtu", p.drops.egress_mtu),
            ("admin_down", p.drops.admin_down),
        ] {
            let _ = writeln!(
                o,
                "mira_port_drops_total{{port=\"{}\",reason=\"{r}\"}} {v}",
                p.port
            );
        }
    }
    for (name, help, f) in [
        (
            "mira_queue_tx_packets_total",
            "Packets dequeued from the queue.",
            0,
        ),
        (
            "mira_queue_tx_bytes_total",
            "Bytes dequeued from the queue.",
            1,
        ),
        (
            "mira_queue_drops_total",
            "Packets dropped at enqueue (tail and WRED).",
            2,
        ),
        (
            "mira_queue_ecn_marked_total",
            "Packets marked CE by the queue.",
            3,
        ),
    ] {
        fam(&mut o, name, help, "counter");
        for p in &c.ports {
            for q in &p.queues {
                let v = [q.tx_packets, q.tx_bytes, q.drops.total(), q.ecn_marked][f];
                let _ = writeln!(o, "{name}{{port=\"{}\",queue=\"{}\"}} {v}", p.port, q.queue);
            }
        }
    }
    fam(
        &mut o,
        "mira_queue_depth_bytes",
        "Instantaneous queue depth in bytes.",
        "gauge",
    );
    for p in &c.ports {
        for q in &p.queues {
            let _ = writeln!(
                o,
                "mira_queue_depth_bytes{{port=\"{}\",queue=\"{}\"}} {}",
                p.port, q.queue, q.depth_bytes
            );
        }
    }
    let s = ctl.state();
    fam(
        &mut o,
        "mira_neigh_miss_total",
        "Forwarding lookups that found no neighbour entry.",
        "counter",
    );
    let _ = writeln!(o, "mira_neigh_miss_total {}", s.neigh_miss_total);
    let sh = &ctl.shared;
    fam(
        &mut o,
        "mira_dp_loop_busy_total",
        "Data-plane loop iterations that did work.",
        "counter",
    );
    let _ = writeln!(o, "mira_dp_loop_busy_total {}", sh.loops_busy.load(Relaxed));
    fam(
        &mut o,
        "mira_dp_loop_idle_total",
        "Data-plane loop iterations with nothing to do.",
        "counter",
    );
    let _ = writeln!(o, "mira_dp_loop_idle_total {}", sh.loops_idle.load(Relaxed));
    if ctl.qos_enabled() {
        render_qos(&mut o, ctl);
    }
    o
}

fn render_qos(o: &mut String, ctl: &Control) {
    let q = ctl.qos_with(false);
    let fam = |o: &mut String, name: &str, help: &str, ty: &str| {
        let _ = writeln!(o, "# HELP {name} {help}\n# TYPE {name} {ty}");
    };
    for (name, help, ty, f) in [
        (
            "mira_pg_reserved_bytes",
            "Reserved bytes in use by the priority group.",
            "gauge",
            0,
        ),
        (
            "mira_pg_shared_bytes",
            "Shared-pool bytes in use by the priority group.",
            "gauge",
            1,
        ),
        (
            "mira_pg_headroom_bytes",
            "Headroom bytes in use by the priority group.",
            "gauge",
            2,
        ),
        (
            "mira_pg_watermark_bytes",
            "Peak PG bytes since the last clear.",
            "gauge",
            3,
        ),
        (
            "mira_pg_xoff",
            "1 while the priority group asserts XOFF.",
            "gauge",
            4,
        ),
        (
            "mira_pg_headroom_overflow_total",
            "Lossless drops: headroom exhausted.",
            "counter",
            5,
        ),
    ] {
        fam(o, name, help, ty);
        for p in &q.ports {
            for g in &p.pgs {
                let v = [
                    g.reserved_bytes,
                    g.shared_bytes,
                    g.headroom_bytes,
                    g.watermark_bytes,
                    u64::from(g.xoff),
                    g.headroom_overflow,
                ][f];
                let _ = writeln!(o, "{name}{{port=\"{}\",pg=\"{}\"}} {v}", p.port, g.pg);
            }
        }
    }
    fam(
        o,
        "mira_pfc_tx_total",
        "PFC frames sent, by priority and type.",
        "counter",
    );
    for p in &q.ports {
        for r in &p.priorities {
            let _ = writeln!(
                o,
                "mira_pfc_tx_total{{port=\"{0}\",priority=\"{1}\",type=\"xoff\"}} {2}\nmira_pfc_tx_total{{port=\"{0}\",priority=\"{1}\",type=\"xon\"}} {3}",
                p.port, r.priority, r.pfc_tx_xoff, r.pfc_tx_xon
            );
        }
    }
    fam(
        o,
        "mira_pfc_rx_total",
        "PFC frames received that pause the priority.",
        "counter",
    );
    for p in &q.ports {
        for r in &p.priorities {
            let _ = writeln!(
                o,
                "mira_pfc_rx_total{{port=\"{}\",priority=\"{}\"}} {}",
                p.port, r.priority, r.pfc_rx
            );
        }
    }
    fam(
        o,
        "mira_pause_duration_seconds_total",
        "Time the egress queue was held by a PFC pause.",
        "counter",
    );
    for p in &q.ports {
        for r in &p.priorities {
            let _ = writeln!(
                o,
                "mira_pause_duration_seconds_total{{port=\"{}\",priority=\"{}\"}} {}",
                p.port,
                r.priority,
                r.pause_duration_us as f64 / 1e6
            );
        }
    }
    for (name, help, ty, f) in [
        (
            "mira_pfcwd_storms_total",
            "PFC watchdog storms detected.",
            "counter",
            0,
        ),
        (
            "mira_pfcwd_restorations_total",
            "PFC watchdog storms restored.",
            "counter",
            1,
        ),
        (
            "mira_pfcwd_drop_packets_total",
            "Packets dropped by the watchdog.",
            "counter",
            2,
        ),
        (
            "mira_pfcwd_drop_bytes_total",
            "Bytes dropped by the watchdog.",
            "counter",
            3,
        ),
        (
            "mira_pfcwd_stormed",
            "1 while the queue is in a watchdog storm.",
            "gauge",
            4,
        ),
    ] {
        fam(o, name, help, ty);
        for p in &q.ports {
            for w in &p.pfcwd {
                let v = [
                    w.storms,
                    w.restorations,
                    w.drop_pkts,
                    w.drop_bytes,
                    u64::from(w.state == swd_config::control::WdState::Stormed),
                ][f];
                let _ = writeln!(o, "{name}{{port=\"{}\",queue=\"{}\"}} {v}", p.port, w.queue);
            }
        }
    }
    for (name, help, f) in [
        ("mira_buffer_pool_size_bytes", "Buffer pool size.", 0),
        (
            "mira_buffer_pool_used_bytes",
            "Buffer pool bytes in use.",
            1,
        ),
        (
            "mira_buffer_pool_watermark_bytes",
            "Peak pool bytes since the last clear.",
            2,
        ),
    ] {
        fam(o, name, help, "gauge");
        for p in &q.pools {
            let v = [p.size_bytes, p.used_bytes, p.watermark_bytes][f];
            let _ = writeln!(
                o,
                "{name}{{pool=\"{}\",kind=\"{}\"}} {v}",
                p.name,
                p.kind.as_str()
            );
        }
    }
}

fn handle(ctl: &Control, mut s: TcpStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
    let mut buf = [0u8; 1024];
    let n = s.read(&mut buf).unwrap_or(0);
    let first = String::from_utf8_lossy(&buf[..n]);
    let (status, body) = if first.starts_with("GET /metrics") {
        ("200 OK", render(ctl))
    } else {
        ("404 Not Found", "see /metrics\n".to_string())
    };
    let _ = write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; version=0.0.4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

pub fn serve(ctl: Arc<Control>, addr: &str, stop: &AtomicBool) -> Result<(), String> {
    let l = TcpListener::bind(addr).map_err(|e| format!("bind {addr}: {e}"))?;
    l.set_nonblocking(true).map_err(|e| e.to_string())?;
    while !stop.load(Relaxed) {
        match l.accept() {
            Ok((s, _)) => {
                let _ = s.set_nonblocking(false);
                handle(&ctl, s);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => eprintln!("swd: metrics accept: {e}"),
        }
    }
    Ok(())
}
