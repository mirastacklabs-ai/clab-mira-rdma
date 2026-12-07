// SPDX-License-Identifier: Apache-2.0
//! `show ...` and `clear counters`. Human tables are modelled on real NOS output; every `show` takes `--json`.
//! Rates and thresholds are printed as sim values and as real-equivalents (sim x scale factor, D5).

use crate::args::Args;
use crate::ctx::{CliError, Ctx, failed, usage};
use crate::render::{bytes_human, rate, speed, table};
use serde_json::{Value, json};
use std::time::Duration;
use swd_config::control::Counters;
use swd_config::{EffectiveConfig, naming};

const SHOW_USAGE: &str = "usage: show interfaces status|counters | queue counters [port] | qos map dscp-tc | scheduler | wred | ip route | arp | version | runningconfiguration  [--json]";

pub fn run(ctx: &mut Ctx, a: &Args) -> Result<(), CliError> {
    let w = a.words();
    let json = a.has("json");
    match w.get(1..).unwrap_or_default() {
        ["interfaces", "status"] => {
            a.allow(&["json"]).or_else(usage)?;
            interfaces_status(ctx, json)
        }
        ["interfaces", "counters"] => {
            a.allow(&["json", "interval"]).or_else(usage)?;
            interfaces_counters(ctx, json, interval(a)?)
        }
        ["queue", "counters"] | ["queue", "counters", _] => {
            a.allow(&["json", "interval"]).or_else(usage)?;
            let port = match w.get(3) {
                Some(p) => Some(
                    naming::normalize_port(p)
                        .ok_or_else(|| CliError::Usage(format!("invalid port {p:?}")))?,
                ),
                None => None,
            };
            queue_counters(ctx, json, interval(a)?, port)
        }
        ["qos", "map", "dscp-tc"] => {
            a.allow(&["json"]).or_else(usage)?;
            dscp_tc(ctx, json)
        }
        ["scheduler"] => {
            a.allow(&["json"]).or_else(usage)?;
            scheduler(ctx, json)
        }
        ["wred"] => {
            a.allow(&["json"]).or_else(usage)?;
            wred(ctx, json)
        }
        ["ip", "route"] => {
            a.allow(&["json"]).or_else(usage)?;
            route(ctx, json)
        }
        ["runningconfiguration"] => {
            // Read-only: prints the running CONFIG_DB as JSON (never touches the saved file).
            a.allow(&["json"]).or_else(usage)?;
            let db = ctx.get_config()?;
            writeln!(ctx.out, "{}", db.to_json_string())?;
            Ok(())
        }
        ["arp"] => {
            a.allow(&["json"]).or_else(usage)?;
            arp(ctx, json)
        }
        ["version"] => {
            a.allow(&["json"]).or_else(usage)?;
            version(ctx, json)
        }
        ["pfc", ..]
        | ["priority-group", ..]
        | ["queue", "watermark" | "persistent-watermark", ..]
        | ["buffer", ..]
        | ["pfcwd", ..] => crate::pfc_cmd::show(ctx, a),
        _ => usage(format!(
            "{SHOW_USAGE}\n       {}",
            crate::pfc_cmd::SHOW_USAGE
        )),
    }
}

pub fn clear(ctx: &mut Ctx, a: &Args) -> Result<(), CliError> {
    a.allow(&[]).or_else(usage)?;
    match a.words().as_slice() {
        ["clear", "counters"] => {
            ctx.clear_counters(None)?;
            writeln!(ctx.out, "Counters cleared")?;
            Ok(())
        }
        ["clear", "watermarks"] => crate::pfc_cmd::clear_watermarks(ctx, None),
        ["clear", "watermarks", p] => {
            let port = naming::normalize_port(p)
                .ok_or_else(|| CliError::Usage(format!("invalid port {p:?}")))?;
            crate::pfc_cmd::clear_watermarks(ctx, Some(port))
        }
        _ => usage("usage: clear counters | clear watermarks [port]"),
    }
}

/// Seconds between the two samples used for rates; 0 disables rates.
fn interval(a: &Args) -> Result<f64, CliError> {
    match a.flag("interval") {
        None => Ok(1.0),
        Some(v) => v
            .parse::<f64>()
            .ok()
            .filter(|s| s.is_finite() && (0.0..=3600.0).contains(s))
            .ok_or_else(|| CliError::Usage(format!("invalid --interval {v:?}, expected seconds"))),
    }
}

/// Counters now plus, when `secs` > 0, the previous sample that rates are computed from.
fn sample(ctx: &mut Ctx, secs: f64, json: bool) -> Result<(Counters, Option<Counters>), CliError> {
    if secs <= 0.0 || json {
        return Ok((ctx.get_counters()?, None));
    }
    let first = ctx.get_counters()?;
    (ctx.sleep)(Duration::from_secs_f64(secs));
    Ok((ctx.get_counters()?, Some(first)))
}

/// Sim Mb/s from a byte delta over `secs`.
fn mbps(now: u64, before: u64, secs: f64) -> f64 {
    now.saturating_sub(before) as f64 * 8.0 / 1e6 / secs
}

fn dash() -> String {
    "-".into()
}

fn opt_or_dash(o: &Option<String>) -> String {
    o.clone().unwrap_or_else(dash)
}

fn interfaces_status(ctx: &mut Ctx, json: bool) -> Result<(), CliError> {
    let (_, eff) = ctx.get_effective()?;
    let state = ctx.get_state()?;
    let factor = eff.scale_factor();
    let oper = |name: &str| {
        state
            .ports
            .iter()
            .find(|p| p.port == name)
            .map(|p| p.oper_up)
    };
    if json {
        let v: Vec<Value> = eff
            .ports
            .iter()
            .map(|p| {
                json!({
                    "interface": p.name, "alias": p.alias,
                    "oper_status": oper(&p.name).map(|u| if u { "up" } else { "down" }),
                    "admin_status": if p.admin_up { "up" } else { "down" },
                    "speed_mbps": p.speed_mbps, "real_speed_mbps": p.speed_mbps as f64 * factor,
                    "mtu": p.mtu, "addresses": p.addresses,
                })
            })
            .collect();
        return ctx.print_json(&Value::Array(v));
    }
    let rows = eff
        .ports
        .iter()
        .map(|p| {
            vec![
                p.name.clone(),
                p.alias.clone(),
                oper(&p.name)
                    .map_or("unknown", |u| if u { "up" } else { "down" })
                    .into(),
                if p.admin_up { "up" } else { "down" }.into(),
                speed(p.speed_mbps as f64),
                speed(p.speed_mbps as f64 * factor),
                p.mtu.to_string(),
                if p.addresses.is_empty() {
                    dash()
                } else {
                    p.addresses.join(",")
                },
            ]
        })
        .collect::<Vec<_>>();
    let t = table(
        &[
            "Interface",
            "Alias",
            "Oper",
            "Admin",
            "Speed",
            "Real-eq",
            "MTU",
            "IPv4 address",
        ],
        "lllllrrl",
        &rows,
    );
    write!(ctx.out, "{t}")?;
    Ok(())
}

fn interfaces_counters(ctx: &mut Ctx, json: bool, secs: f64) -> Result<(), CliError> {
    let (now, before) = sample(ctx, secs, json)?;
    if json {
        return ctx
            .print_json(&serde_json::to_value(&now).map_err(|e| CliError::Failed(e.to_string()))?);
    }
    let (_, eff) = ctx.get_effective()?;
    let factor = eff.scale_factor();
    let rows = now
        .ports
        .iter()
        .map(|p| {
            let prev = before
                .as_ref()
                .and_then(|b| b.ports.iter().find(|x| x.port == p.port));
            let (rx, tx) = match prev {
                Some(b) => (
                    Some(mbps(p.rx_bytes, b.rx_bytes, secs)),
                    Some(mbps(p.tx_bytes, b.tx_bytes, secs)),
                ),
                None => (None, None),
            };
            let fmt = |v: Option<f64>| v.map_or_else(|| "N/A".to_string(), rate);
            let real = |v: Option<f64>| v.map_or_else(|| "N/A".to_string(), |v| rate(v * factor));
            let d = &p.drops;
            vec![
                p.port.clone(),
                p.rx_packets.to_string(),
                p.rx_bytes.to_string(),
                fmt(rx),
                real(rx),
                p.tx_packets.to_string(),
                p.tx_bytes.to_string(),
                fmt(tx),
                real(tx),
                d.total().to_string(),
            ]
        })
        .collect::<Vec<_>>();
    let t = table(
        &[
            "Interface",
            "RX_OK",
            "RX_BYTES",
            "RX_RATE",
            "RX_REAL",
            "TX_OK",
            "TX_BYTES",
            "TX_RATE",
            "TX_REAL",
            "DROPS",
        ],
        "lrrrrrrrrr",
        &rows,
    );
    write!(ctx.out, "{t}")?;
    writeln!(
        ctx.out,
        "\nRX/TX_RATE: simulated rate; *_REAL: real-equivalent at x{factor} (scale profile {}).",
        eff.scale_profile
    )?;
    Ok(())
}

fn queue_counters(
    ctx: &mut Ctx,
    json: bool,
    secs: f64,
    port: Option<String>,
) -> Result<(), CliError> {
    let (mut now, mut before) = sample(ctx, secs, json)?;
    if let Some(p) = &port {
        if !now.ports.iter().any(|x| &x.port == p) {
            return failed(format!("unknown port {p}"));
        }
        now.ports.retain(|x| &x.port == p);
        if let Some(b) = before.as_mut() {
            b.ports.retain(|x| &x.port == p);
        }
    }
    if json {
        return ctx
            .print_json(&serde_json::to_value(&now).map_err(|e| CliError::Failed(e.to_string()))?);
    }
    let (_, eff) = ctx.get_effective()?;
    let factor = eff.scale_factor();
    let mut rows = vec![];
    for p in &now.ports {
        for q in &p.queues {
            let prev = before
                .as_ref()
                .and_then(|b| b.ports.iter().find(|x| x.port == p.port))
                .and_then(|b| b.queues.iter().find(|x| x.queue == q.queue));
            let r = prev.map(|b| mbps(q.tx_bytes, b.tx_bytes, secs));
            rows.push(vec![
                p.port.clone(),
                q.queue.to_string(),
                q.tx_packets.to_string(),
                q.tx_bytes.to_string(),
                q.drops.total().to_string(),
                q.drops.tail.to_string(),
                q.drops.wred.to_string(),
                q.ecn_marked.to_string(),
                q.depth_bytes.to_string(),
                r.map_or_else(|| "N/A".into(), rate),
                r.map_or_else(|| "N/A".into(), |v| rate(v * factor)),
            ]);
        }
    }
    let t = table(
        &[
            "Port",
            "Queue",
            "TxPkts",
            "TxBytes",
            "Drops",
            "TailDrop",
            "WredDrop",
            "EcnMarked",
            "Depth(B)",
            "TxRate",
            "TxReal",
        ],
        "lrrrrrrrrrr",
        &rows,
    );
    write!(ctx.out, "{t}")?;
    writeln!(
        ctx.out,
        "\nTxRate: simulated rate; TxReal: real-equivalent at x{factor} (scale profile {}).",
        eff.scale_profile
    )?;
    Ok(())
}

fn dscp_tc(ctx: &mut Ctx, json: bool) -> Result<(), CliError> {
    let (_, eff) = ctx.get_effective()?;
    if json {
        let ports: Vec<Value> = eff
            .ports
            .iter()
            .map(|p| json!({"port": p.name, "map": p.dscp_tc_map}))
            .collect();
        return ctx.print_json(&json!({"maps": eff.dscp_tc_maps, "ports": ports}));
    }
    let mut out = String::new();
    for (name, m) in &eff.dscp_tc_maps {
        let users: Vec<&str> = eff
            .ports
            .iter()
            .filter(|p| &p.dscp_tc_map == name)
            .map(|p| p.name.as_str())
            .collect();
        out.push_str(&format!(
            "DSCP to TC map {name} (ports: {})\n",
            if users.is_empty() {
                dash()
            } else {
                users.join(",")
            }
        ));
        let rows = (0..8u8)
            .filter_map(|tc| {
                let d: Vec<String> = m
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| **t == tc)
                    .map(|(d, _)| d.to_string())
                    .collect();
                (!d.is_empty()).then(|| vec![tc.to_string(), d.join(",")])
            })
            .collect::<Vec<_>>();
        out.push_str(&table(&["TC", "DSCP"], "rl", &rows));
        out.push('\n');
    }
    writeln!(ctx.out, "{}", out.trim_end())?;
    Ok(())
}

fn scheduler(ctx: &mut Ctx, json: bool) -> Result<(), CliError> {
    let (_, eff) = ctx.get_effective()?;
    if json {
        let queues: Vec<Value> = eff
            .ports
            .iter()
            .flat_map(|p| {
                p.queues.iter().map(|q| {
                    json!({"port": p.name, "queue": q.queue, "scheduler": q.scheduler, "type": q.kind.as_str(),
                           "weight": q.weight, "max_bytes": q.max_bytes, "wred_profile": q.wred_profile})
                })
            })
            .collect();
        let scheds: Vec<Value> = eff
            .schedulers
            .iter()
            .map(|s| json!({"name": s.name, "type": s.kind.as_str(), "weight": s.weight}))
            .collect();
        return ctx.print_json(&json!({"schedulers": scheds, "queues": queues}));
    }
    let mut out = String::new();
    if !eff.schedulers.is_empty() {
        let rows = eff
            .schedulers
            .iter()
            .map(|s| vec![s.name.clone(), s.kind.as_str().into(), s.weight.to_string()])
            .collect::<Vec<_>>();
        out.push_str(&table(&["Scheduler", "Type", "Weight"], "llr", &rows));
        out.push('\n');
    }
    let mut rows = vec![];
    for p in &eff.ports {
        for q in &p.queues {
            rows.push(vec![
                p.name.clone(),
                q.queue.to_string(),
                q.scheduler.clone().unwrap_or_else(|| "(default)".into()),
                q.kind.as_str().into(),
                q.weight.to_string(),
                q.max_bytes.to_string(),
                opt_or_dash(&q.wred_profile),
            ]);
        }
    }
    out.push_str(&table(
        &[
            "Port",
            "Queue",
            "Scheduler",
            "Type",
            "Weight",
            "MaxBytes",
            "WRED",
        ],
        "lrllrrl",
        &rows,
    ));
    write!(ctx.out, "{out}")?;
    Ok(())
}

fn wred(ctx: &mut Ctx, json: bool) -> Result<(), CliError> {
    let (_, eff) = ctx.get_effective()?;
    let f = eff.scale_factor();
    if json {
        let v: Vec<Value> = eff
            .wred_profiles
            .iter()
            .map(|w| {
                json!({"name": w.name, "ecn": if w.ecn { "ecn_all" } else { "ecn_none" }, "wred": w.wred,
                       "min_bytes": w.min_bytes, "max_bytes": w.max_bytes, "max_prob": w.max_prob,
                       "derived": w.derived,
                       "real_min_bytes": w.min_bytes as f64 * f, "real_max_bytes": w.max_bytes as f64 * f})
            })
            .collect();
        return ctx.print_json(&json!({"profiles": v}));
    }
    if eff.wred_profiles.is_empty() {
        writeln!(ctx.out, "No WRED/ECN profiles configured.")?;
        return Ok(());
    }
    let rows = eff
        .wred_profiles
        .iter()
        .map(|w| {
            vec![
                w.name.clone(),
                if w.ecn { "ecn_all" } else { "ecn_none" }.into(),
                w.wred.to_string(),
                w.min_bytes.to_string(),
                w.max_bytes.to_string(),
                format!("{}%", w.max_prob),
                format!(
                    "{} / {}",
                    bytes_human(w.min_bytes as f64 * f),
                    bytes_human(w.max_bytes as f64 * f)
                ),
                users(&eff, &w.name),
                if w.derived { "derived" } else { "configured" }.into(),
            ]
        })
        .collect::<Vec<_>>();
    let t = table(
        &[
            "Profile",
            "ECN",
            "WRED",
            "MinBytes",
            "MaxBytes",
            "MaxProb",
            "Real-eq min / max",
            "Queues",
            "Source",
        ],
        "lllrrrlll",
        &rows,
    );
    write!(ctx.out, "{t}")?;
    Ok(())
}

fn users(eff: &EffectiveConfig, profile: &str) -> String {
    let v: Vec<String> = eff
        .ports
        .iter()
        .flat_map(|p| {
            p.queues
                .iter()
                .filter(|q| q.wred_profile.as_deref() == Some(profile))
                .map(move |q| format!("{}|{}", p.name, q.queue))
        })
        .collect();
    if v.is_empty() { dash() } else { v.join(",") }
}

fn route(ctx: &mut Ctx, json: bool) -> Result<(), CliError> {
    let fib = ctx.get_fib()?;
    if json {
        return ctx.print_json(
            &serde_json::to_value(&fib.routes).map_err(|e| CliError::Failed(e.to_string()))?,
        );
    }
    let mut rows = vec![];
    for r in &fib.routes {
        for (i, nh) in r.next_hops.iter().enumerate() {
            rows.push(vec![
                if i == 0 {
                    r.prefix.clone()
                } else {
                    String::new()
                },
                if i == 0 {
                    r.proto.clone()
                } else {
                    String::new()
                },
                nh.via
                    .clone()
                    .unwrap_or_else(|| "directly connected".into()),
                nh.port.clone(),
            ]);
        }
    }
    write!(
        ctx.out,
        "{}",
        table(
            &["Destination", "Proto", "Next hop", "Interface"],
            "llll",
            &rows
        )
    )?;
    Ok(())
}

fn arp(ctx: &mut Ctx, json: bool) -> Result<(), CliError> {
    let fib = ctx.get_fib()?;
    if json {
        return ctx.print_json(
            &serde_json::to_value(&fib.neighbors).map_err(|e| CliError::Failed(e.to_string()))?,
        );
    }
    let rows = fib
        .neighbors
        .iter()
        .map(|n| vec![n.ip.clone(), n.mac.clone(), n.port.clone(), n.state.clone()])
        .collect::<Vec<_>>();
    write!(
        ctx.out,
        "{}",
        table(&["Address", "MacAddress", "Iface", "State"], "llll", &rows)
    )?;
    writeln!(ctx.out, "\nTotal entries: {}", fib.neighbors.len())?;
    Ok(())
}

fn version(ctx: &mut Ctx, json: bool) -> Result<(), CliError> {
    let st = ctx.get_state()?;
    let cli = env!("CARGO_PKG_VERSION");
    if json {
        return ctx.print_json(
            &json!({"mira_cli": cli, "mira_swd": st.version, "uptime_secs": st.uptime_secs}),
        );
    }
    writeln!(
        ctx.out,
        "mira-swd:  {}\nmira-cli:  {cli}\nUptime:    {}s",
        st.version, st.uptime_secs
    )?;
    Ok(())
}
