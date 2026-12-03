// SPDX-License-Identifier: Apache-2.0
//! P3 commands: PFC counters, shared-buffer watermarks and information, PFC watchdog, and their `config` edits.
//! Tables follow real NOS output; sizes are sim bytes plus real-equivalents (sim x scale factor, D5/D31).
//! Every `show` takes `--json`; JSON field names are the control-protocol names, plus `real_*` equivalents.

use crate::args::Args;
use crate::ctx::{CliError, Ctx, failed, usage};
use crate::render::{bytes_human, table};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use swd_config::control::{PortQos, QosCounters};
use swd_config::{
    BufferThreshold, ConfigDb, EffectiveConfig, NUM_PGS, NUM_QUEUES, PFC_WD_GLOBAL, naming,
};

pub const SHOW_USAGE: &str = "usage: show pfc counters [port] | priority-group watermark|persistent-watermark [headroom] [port] | queue watermark|persistent-watermark [port] | buffer pool watermark | buffer information | pfcwd config|stats [port]  [--json]";
pub const CONFIG_USAGE: &str = "usage: config pfcwd start|stop [--action drop|forward] [--detection-time MS] [--restoration-time MS] [port] | interface pfc priority <port> <prio> on|off | buffer profile add|set <name> --pool P --size B --dynamic-th N|--static-th B --xoff B --xon B --xon-offset B | buffer profile remove <name> | buffer pg|queue <[port|]range> --profile NAME|none";

fn to_port(p: &str) -> Result<String, CliError> {
    naming::normalize_port(p).ok_or_else(|| CliError::Usage(format!("invalid port {p:?}")))
}

fn opt_port(w: Option<&&str>) -> Result<Option<String>, CliError> {
    w.map(|p| to_port(p)).transpose()
}

/// QoS counters, optionally restricted to one port.
fn qos(ctx: &mut Ctx, port: &Option<String>) -> Result<QosCounters, CliError> {
    let mut q = ctx.get_qos_counters()?;
    if let Some(p) = port {
        if !q.ports.iter().any(|x| &x.port == p) {
            return failed(format!("unknown port {p}"));
        }
        q.ports.retain(|x| &x.port == p);
    }
    Ok(q)
}

fn note(ctx: &mut Ctx, eff: &EffectiveConfig) -> Result<(), CliError> {
    writeln!(
        ctx.out,
        "\nSizes are simulated bytes; real-equivalent = sim x {} (scale profile {}).",
        eff.scale_factor(),
        eff.scale_profile
    )?;
    Ok(())
}

fn prios(p: &PortQos) -> [swd_config::control::PrioCounters; 8] {
    let mut a: [swd_config::control::PrioCounters; 8] = Default::default();
    for (i, x) in a.iter_mut().enumerate() {
        x.priority = i as u8;
    }
    for c in &p.priorities {
        if let Some(x) = a.get_mut(usize::from(c.priority)) {
            *x = c.clone();
        }
    }
    a
}

/// One row per port, one column per index 0..8, from a value function.
fn grid(label: &str, col: &str, ports: &[PortQos], f: impl Fn(&PortQos, usize) -> u64) -> String {
    let heads: Vec<String> = std::iter::once(label.to_string())
        .chain((0..8).map(|i| format!("{col}{i}")))
        .collect();
    let h: Vec<&str> = heads.iter().map(String::as_str).collect();
    let rows = ports
        .iter()
        .map(|p| {
            std::iter::once(p.port.clone())
                .chain((0..8).map(|i| f(p, i).to_string()))
                .collect()
        })
        .collect::<Vec<Vec<String>>>();
    table(&h, &format!("l{}", "r".repeat(8)), &rows)
}

pub fn show(ctx: &mut Ctx, a: &Args) -> Result<(), CliError> {
    let w = a.words();
    let json = a.has("json");
    a.allow(&["json"]).or_else(usage)?;
    match w.get(1..).unwrap_or_default() {
        ["pfc", "counters"] | ["pfc", "counters", _] => {
            pfc_counters(ctx, json, opt_port(w.get(3))?)
        }
        [
            "priority-group",
            kind @ ("watermark" | "persistent-watermark"),
            rest @ ..,
        ] => {
            let (headroom, port) = match rest {
                [] => (false, None),
                ["headroom"] => (true, None),
                ["headroom", p] | [p] if *p != "headroom" => (rest.len() == 2, Some(to_port(p)?)),
                _ => return usage(SHOW_USAGE),
            };
            pg_watermark(ctx, json, *kind == "persistent-watermark", headroom, port)
        }
        ["queue", kind @ ("watermark" | "persistent-watermark")]
        | ["queue", kind @ ("watermark" | "persistent-watermark"), _] => queue_watermark(
            ctx,
            json,
            *kind == "persistent-watermark",
            opt_port(w.get(3))?,
        ),
        ["buffer", "pool", "watermark"] => pool_watermark(ctx, json),
        ["buffer", "information"] => buffer_information(ctx, json),
        ["pfcwd", "config"] | ["pfcwd", "config", _] => {
            pfcwd_config(ctx, json, opt_port(w.get(3))?)
        }
        ["pfcwd", "stats"] | ["pfcwd", "stats", _] => pfcwd_stats(ctx, json, opt_port(w.get(3))?),
        _ => usage(SHOW_USAGE),
    }
}

fn pfc_counters(ctx: &mut Ctx, json: bool, port: Option<String>) -> Result<(), CliError> {
    let q = qos(ctx, &port)?;
    if json {
        let ports: Vec<Value> = q
            .ports
            .iter()
            .map(|p| json!({"port": p.port, "priorities": prios(p)}))
            .collect();
        return ctx.print_json(&json!({"ports": ports}));
    }
    let mut out = String::new();
    for (title, f) in [
        (
            "Port Rx",
            (|c: &swd_config::control::PrioCounters| c.pfc_rx) as fn(&_) -> u64,
        ),
        ("Port Tx XOFF", |c| c.pfc_tx_xoff),
        ("Port Tx XON", |c| c.pfc_tx_xon),
        ("Port Pause(us)", |c| c.pause_duration_us),
    ] {
        out.push_str(&grid(title, "PFC", &q.ports, |p, i| f(&prios(p)[i])));
        out.push('\n');
    }
    write!(ctx.out, "{}", out.trim_end_matches('\n'))?;
    writeln!(ctx.out)?;
    Ok(())
}

fn pg_watermark(
    ctx: &mut Ctx,
    json: bool,
    persistent: bool,
    headroom: bool,
    port: Option<String>,
) -> Result<(), CliError> {
    let q = qos(ctx, &port)?;
    let (_, eff) = ctx.get_effective()?;
    let f = eff.scale_factor();
    if json {
        let ports: Vec<Value> = q.ports.iter().map(|p| {
            let pgs: Vec<Value> = p.pgs.iter().map(|g| json!({
                "pg": g.pg, "watermark_bytes": g.watermark_bytes, "headroom_watermark_bytes": g.headroom_watermark_bytes,
                "peak_bytes": g.peak_bytes, "headroom_peak_bytes": g.headroom_peak_bytes,
                "headroom_bytes": g.headroom_bytes, "shared_bytes": g.shared_bytes, "xoff": g.xoff,
                "headroom_overflow": g.headroom_overflow,
                "real_watermark_bytes": g.watermark_bytes as f64 * f, "real_peak_bytes": g.peak_bytes as f64 * f,
            })).collect();
            json!({"port": p.port, "priority_groups": pgs})
        }).collect();
        return ctx.print_json(&json!({"scale_factor": f, "ports": ports}));
    }
    let get = |p: &PortQos, i: usize| {
        p.pgs
            .iter()
            .find(|g| usize::from(g.pg) == i)
            .map_or(0, |g| match (persistent, headroom) {
                (false, false) => g.watermark_bytes,
                (false, true) => g.headroom_watermark_bytes,
                (true, false) => g.peak_bytes,
                (true, true) => g.headroom_peak_bytes,
            })
    };
    let title = format!(
        "Ingress PG {}{} (bytes)",
        if headroom { "headroom " } else { "total " },
        if persistent {
            "persistent watermark"
        } else {
            "watermark"
        }
    );
    writeln!(ctx.out, "{title}")?;
    write!(ctx.out, "{}", grid("Port", "PG", &q.ports, get))?;
    note(ctx, &eff)
}

fn queue_watermark(
    ctx: &mut Ctx,
    json: bool,
    persistent: bool,
    port: Option<String>,
) -> Result<(), CliError> {
    let q = qos(ctx, &port)?;
    let (_, eff) = ctx.get_effective()?;
    let f = eff.scale_factor();
    if json {
        let ports: Vec<Value> = q.ports.iter().map(|p| {
            let qs: Vec<Value> = p.queues.iter().map(|c| json!({
                "queue": c.queue, "watermark_bytes": c.watermark_bytes, "peak_bytes": c.peak_bytes,
                "shared_bytes": c.shared_bytes, "pfc_paused": c.pfc_paused,
                "real_watermark_bytes": c.watermark_bytes as f64 * f, "real_peak_bytes": c.peak_bytes as f64 * f,
            })).collect();
            json!({"port": p.port, "queues": qs})
        }).collect();
        return ctx.print_json(&json!({"scale_factor": f, "ports": ports}));
    }
    let get = |p: &PortQos, i: usize| {
        p.queues
            .iter()
            .find(|c| usize::from(c.queue) == i)
            .map_or(0, |c| {
                if persistent {
                    c.peak_bytes
                } else {
                    c.watermark_bytes
                }
            })
    };
    writeln!(
        ctx.out,
        "Egress queue {} (bytes)",
        if persistent {
            "persistent watermark"
        } else {
            "watermark"
        }
    )?;
    write!(ctx.out, "{}", grid("Port", "Q", &q.ports, get))?;
    note(ctx, &eff)
}

fn pool_watermark(ctx: &mut Ctx, json: bool) -> Result<(), CliError> {
    let q = ctx.get_qos_counters()?;
    let (_, eff) = ctx.get_effective()?;
    let f = eff.scale_factor();
    if json {
        let pools: Vec<Value> = q.pools.iter().map(|p| json!({
            "name": p.name, "kind": p.kind.as_str(), "size_bytes": p.size_bytes, "used_bytes": p.used_bytes,
            "watermark_bytes": p.watermark_bytes, "peak_bytes": p.peak_bytes,
            "real_size_bytes": p.size_bytes as f64 * f, "real_watermark_bytes": p.watermark_bytes as f64 * f,
        })).collect();
        return ctx.print_json(&json!({"scale_factor": f, "pools": pools}));
    }
    let rows = q
        .pools
        .iter()
        .map(|p| {
            vec![
                p.name.clone(),
                p.kind.as_str().into(),
                p.size_bytes.to_string(),
                p.used_bytes.to_string(),
                p.watermark_bytes.to_string(),
                p.peak_bytes.to_string(),
                bytes_human(p.size_bytes as f64 * f),
                bytes_human(p.watermark_bytes as f64 * f),
            ]
        })
        .collect::<Vec<_>>();
    write!(
        ctx.out,
        "{}",
        table(
            &[
                "Pool",
                "Type",
                "Size(B)",
                "Used(B)",
                "Watermark(B)",
                "Peak(B)",
                "Real-eq size",
                "Real-eq watermark"
            ],
            "llrrrrrr",
            &rows
        )
    )?;
    note(ctx, &eff)
}

fn th_str(t: &BufferThreshold) -> String {
    match t {
        BufferThreshold::Dynamic(d) => format!("dynamic {d}"),
        BufferThreshold::Static(b) => format!("static {b}"),
    }
}

fn buffer_information(ctx: &mut Ctx, json: bool) -> Result<(), CliError> {
    let (_, eff) = ctx.get_effective()?;
    let f = eff.scale_factor();
    if json {
        let ports: Vec<Value> = eff.ports.iter().map(|p| json!({
            "port": p.name, "pfc_enable": p.pfc_enable, "pfc_to_pg_map": p.pfc_pg_map, "pfc_quanta": p.pfc_quanta,
            "priority_groups": p.pgs.iter().map(|g| {
                let mut v = serde_json::to_value(g).unwrap_or(Value::Null);
                v["real_xoff"] = json!(g.xoff as f64 * f);
                v
            }).collect::<Vec<_>>(),
            "queues": p.queues.iter().map(|q| json!({"queue": q.queue, "lossless": q.buffer.lossless,
                "profile": q.buffer.profile, "size": q.buffer.size, "threshold": q.buffer.threshold, "max_bytes": q.max_bytes})).collect::<Vec<_>>(),
        })).collect();
        return ctx.print_json(&json!({
            "scale_profile": eff.scale_profile, "scale_factor": f, "buffer_configured": eff.buffer_configured,
            "pools": eff.buffer_pools, "profiles": eff.buffer_profiles, "ports": ports,
        }));
    }
    let mut out = String::new();
    out.push_str("Buffer pools\n");
    let rows = eff
        .buffer_pools
        .iter()
        .map(|p| {
            vec![
                p.name.clone(),
                p.kind.as_str().into(),
                p.size.to_string(),
                bytes_human(p.size as f64 * f),
                if p.derived {
                    "scale profile"
                } else {
                    "configured"
                }
                .into(),
            ]
        })
        .collect::<Vec<_>>();
    out.push_str(&table(
        &["Pool", "Type", "Size(B)", "Real-eq", "Source"],
        "llrrl",
        &rows,
    ));
    let opt = |v: Option<u64>| v.map_or("-".to_string(), |v| v.to_string());
    if !eff.buffer_profiles.is_empty() {
        out.push_str("\nBuffer profiles\n");
        let rows = eff
            .buffer_profiles
            .iter()
            .map(|p| {
                vec![
                    p.name.clone(),
                    p.pool.clone(),
                    p.size.to_string(),
                    th_str(&p.threshold),
                    opt(p.xoff),
                    opt(p.xon),
                    opt(p.xon_offset),
                ]
            })
            .collect::<Vec<_>>();
        out.push_str(&table(
            &[
                "Profile",
                "Pool",
                "Size(B)",
                "Threshold",
                "Xoff(B)",
                "Xon(B)",
                "XonOffset(B)",
            ],
            "llrlrrr",
            &rows,
        ));
    }
    out.push_str("\nIngress priority groups\n");
    let mut rows = vec![];
    for p in &eff.ports {
        for g in &p.pgs {
            // Lossy PGs without a profile are the default and only listed once per port (PG 0..7 identical).
            if !g.lossless && g.profile.is_none() {
                continue;
            }
            rows.push(vec![
                p.name.clone(),
                g.pg.to_string(),
                if g.lossless { "lossless" } else { "lossy" }.into(),
                g.profile.clone().unwrap_or_else(|| "(derived)".into()),
                g.size.to_string(),
                th_str(&g.threshold),
                g.xoff.to_string(),
                g.xon.to_string(),
                g.xon_offset.to_string(),
                bytes_human(g.xoff as f64 * f),
            ]);
        }
    }
    if rows.is_empty() {
        out.push_str(
            "All PGs lossy with default profile (no lossless priorities, no BUFFER_PG).\n",
        );
    } else {
        out.push_str(&table(
            &[
                "Port",
                "PG",
                "Class",
                "Profile",
                "Size(B)",
                "Threshold",
                "Xoff(B)",
                "Xon(B)",
                "XonOffset(B)",
                "Real-eq xoff",
            ],
            "lrllrlrrrr",
            &rows,
        ));
    }
    let rows = eff
        .ports
        .iter()
        .map(|p| {
            vec![
                p.name.clone(),
                if p.pfc_enable.is_empty() {
                    "-".into()
                } else {
                    p.pfc_enable
                        .iter()
                        .map(u8::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                },
                p.pfc_pg_map.clone(),
                format!("{:?}", p.prio_to_pg),
                p.pfc_quanta.to_string(),
            ]
        })
        .collect::<Vec<_>>();
    out.push_str("\nPFC\n");
    out.push_str(&table(
        &[
            "Port",
            "PFC priorities",
            "Prio->PG map",
            "Prio->PG",
            "XOFF quanta",
        ],
        "llllr",
        &rows,
    ));
    let mut qrows = vec![];
    for p in &eff.ports {
        for qq in p.queues.iter().filter(|q| q.buffer.profile.is_some()) {
            qrows.push(vec![
                p.name.clone(),
                qq.queue.to_string(),
                qq.buffer.profile.clone().unwrap_or_default(),
                qq.buffer.size.to_string(),
                th_str(&qq.buffer.threshold),
                qq.max_bytes.to_string(),
            ]);
        }
    }
    if !qrows.is_empty() {
        out.push_str("\nEgress queues with a buffer profile\n");
        out.push_str(&table(
            &[
                "Port",
                "Queue",
                "Profile",
                "Size(B)",
                "Threshold",
                "MaxBytes",
            ],
            "lrlrlr",
            &qrows,
        ));
    }
    write!(ctx.out, "{out}")?;
    note(ctx, &eff)
}

fn pfcwd_config(ctx: &mut Ctx, json: bool, port: Option<String>) -> Result<(), CliError> {
    let (_, eff) = ctx.get_effective()?;
    let ports: Vec<_> = eff
        .ports
        .iter()
        .filter(|p| port.as_ref().is_none_or(|n| &p.name == n))
        .collect();
    if ports.is_empty() {
        return failed(format!("unknown port {}", port.unwrap_or_default()));
    }
    if json {
        let v: Vec<Value> = ports.iter().map(|p| json!({
            "port": p.name, "enabled": p.pfcwd.enabled, "action": p.pfcwd.action.as_str(),
            "detection_time_ms": p.pfcwd.detection_ms, "restoration_time_ms": p.pfcwd.restoration_ms,
            "queues": p.pfcwd.queues,
        })).collect();
        return ctx.print_json(&json!({"ports": v}));
    }
    let rows = ports
        .iter()
        .map(|p| {
            let c = &p.pfcwd;
            vec![
                p.name.clone(),
                if c.enabled { "enabled" } else { "disabled" }.into(),
                c.action.as_str().into(),
                c.detection_ms.to_string(),
                c.restoration_ms.to_string(),
                if c.queues.is_empty() {
                    "-".into()
                } else {
                    c.queues
                        .iter()
                        .map(u8::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                },
            ]
        })
        .collect::<Vec<_>>();
    write!(
        ctx.out,
        "{}",
        table(
            &[
                "Port",
                "Status",
                "Action",
                "Detection(ms)",
                "Restoration(ms)",
                "Queues"
            ],
            "lllrrl",
            &rows
        )
    )?;
    Ok(())
}

fn pfcwd_stats(ctx: &mut Ctx, json: bool, port: Option<String>) -> Result<(), CliError> {
    let q = qos(ctx, &port)?;
    if json {
        let v: Vec<Value> = q
            .ports
            .iter()
            .map(|p| json!({"port": p.port, "pfcwd": p.pfcwd}))
            .collect();
        return ctx.print_json(&json!({"ports": v}));
    }
    let mut rows = vec![];
    for p in &q.ports {
        for c in &p.pfcwd {
            rows.push(vec![
                p.port.clone(),
                c.queue.to_string(),
                c.state.as_str().into(),
                c.storms.to_string(),
                c.restorations.to_string(),
                c.drop_pkts.to_string(),
                c.drop_bytes.to_string(),
            ]);
        }
    }
    if rows.is_empty() {
        writeln!(
            ctx.out,
            "No PFC watchdog queues (watchdog off or no lossless priorities)."
        )?;
        return Ok(());
    }
    write!(
        ctx.out,
        "{}",
        table(
            &[
                "Port",
                "Queue",
                "Status",
                "StormDetected",
                "Restored",
                "DroppedPkts",
                "DroppedBytes"
            ],
            "lrlrrrr",
            &rows
        )
    )?;
    Ok(())
}

pub fn clear_watermarks(ctx: &mut Ctx, port: Option<String>) -> Result<(), CliError> {
    ctx.clear_watermarks(port)?;
    writeln!(ctx.out, "Watermarks cleared (persistent peaks are kept)")?;
    Ok(())
}

// ---- config ----

fn num_err(flag: &str, v: &str, lo: i64, hi: i64) -> Result<(), String> {
    match v.parse::<i64>() {
        Ok(n) if (lo..=hi).contains(&n) => Ok(()),
        _ => Err(format!("invalid --{flag} {v:?}, expected {lo}..{hi}")),
    }
}

pub fn pfcwd(
    db: &mut ConfigDb,
    start: bool,
    port: Option<&str>,
    action: Option<&str>,
    det: Option<&str>,
    res: Option<&str>,
) -> Result<(), String> {
    if let Some(p) = port
        && !db.port.contains_key(p)
    {
        return Err(format!("unknown port {p}"));
    }
    if !start {
        match port {
            None => db.pfc_wd.clear(),
            Some(p) => {
                let global_on = db
                    .pfc_wd
                    .get(PFC_WD_GLOBAL)
                    .is_some_and(|g| g.status.as_deref() != Some("disabled"));
                if global_on {
                    db.pfc_wd.insert(
                        p.into(),
                        swd_config::PfcWdEntry {
                            status: Some("disabled".into()),
                            ..Default::default()
                        },
                    );
                } else {
                    db.pfc_wd.remove(p);
                }
            }
        }
        return Ok(());
    }
    if let Some(v) = action
        && v != "drop"
        && v != "forward"
    {
        return Err(format!("invalid --action {v:?}, expected drop or forward"));
    }
    if let Some(v) = det {
        num_err("detection-time", v, 1, 3_600_000)?;
    }
    if let Some(v) = res {
        num_err("restoration-time", v, 1, 3_600_000)?;
    }
    let key = port.unwrap_or(PFC_WD_GLOBAL).to_string();
    if port.is_none() {
        // A global start replaces per-port overrides.
        db.pfc_wd.retain(|k, _| k == PFC_WD_GLOBAL);
    }
    let e = db.pfc_wd.entry(key).or_default();
    e.status = None;
    if let Some(v) = action {
        e.action = Some(v.into());
    }
    if let Some(v) = det {
        e.detection_time = Some(v.into());
    }
    if let Some(v) = res {
        e.restoration_time = Some(v.into());
    }
    Ok(())
}

pub fn pfc_priority(
    db: &mut ConfigDb,
    eff: &EffectiveConfig,
    port: &str,
    prio: &str,
    on: bool,
) -> Result<(), String> {
    let prio: u8 = prio
        .parse()
        .ok()
        .filter(|p| *p < 8)
        .ok_or("priority must be 0..7")?;
    let cur = eff
        .port(port)
        .ok_or_else(|| format!("unknown port {port}"))?;
    let mut set = cur.pfc_enable.clone();
    set.retain(|p| *p != prio);
    if on {
        set.push(prio);
    }
    set.sort_unstable();
    let e = db.port_qos_map.entry(port.into()).or_default();
    e.pfc_enable = Some(set.iter().map(u8::to_string).collect::<Vec<_>>().join(","));
    Ok(())
}

pub fn buffer_profile(
    db: &mut ConfigDb,
    add: bool,
    name: &str,
    f: &BTreeMap<String, String>,
) -> Result<(), String> {
    if add && db.buffer_profile.contains_key(name) {
        return Err(format!(
            "buffer profile {name:?} exists; use `config buffer profile set`"
        ));
    }
    if !add && !db.buffer_profile.contains_key(name) {
        return Err(format!(
            "unknown buffer profile {name:?}; use `config buffer profile add`"
        ));
    }
    if add && !f.contains_key("pool") {
        return Err("--pool is required".into());
    }
    if f.is_empty() {
        return Err("give at least one of --pool, --size, --dynamic-th, --static-th, --xoff, --xon, --xon-offset".into());
    }
    if f.contains_key("dynamic-th") && f.contains_key("static-th") {
        return Err("--dynamic-th and --static-th are mutually exclusive".into());
    }
    let e = db.buffer_profile.entry(name.into()).or_default();
    let g = |k: &str| f.get(k).cloned();
    if let Some(v) = g("pool") {
        e.pool = Some(v);
    }
    if let Some(v) = g("size") {
        e.size = Some(v);
    }
    if let Some(v) = g("dynamic-th") {
        e.dynamic_th = Some(v);
        e.static_th = None;
    }
    if let Some(v) = g("static-th") {
        e.static_th = Some(v);
        e.dynamic_th = None;
    }
    if let Some(v) = g("xoff") {
        e.xoff = Some(v);
    }
    if let Some(v) = g("xon") {
        e.xon = Some(v);
    }
    if let Some(v) = g("xon-offset") {
        e.xon_offset = Some(v);
    }
    Ok(())
}

type Assign = BTreeMap<(String, usize), String>;

/// Expand `Ethernet0,Ethernet4|3-4` keys into per-(port, index) assignments.
fn expand(src: &BTreeMap<String, swd_config::BufferAssignEntry>) -> Result<Assign, String> {
    let mut out = Assign::new();
    for (k, e) in src {
        let (ports, idx) = parse_target(k, &[])?;
        let Some(p) = &e.profile else { continue };
        for port in &ports {
            for i in &idx {
                out.insert((port.clone(), *i), p.clone());
            }
        }
    }
    Ok(out)
}

/// `Ethernet0|3-4`, `eth1|3`, or `3-4` (all `all_ports`). Returns canonical ports and indices.
fn parse_target(t: &str, all_ports: &[String]) -> Result<(Vec<String>, Vec<usize>), String> {
    let (ports, range) = match t.split_once('|') {
        Some((p, r)) => (
            p.split(',')
                .map(|x| naming::normalize_port(x).ok_or_else(|| format!("invalid port {x:?}")))
                .collect::<Result<Vec<_>, _>>()?,
            r,
        ),
        None => (all_ports.to_vec(), t),
    };
    let bad = || {
        format!(
            "invalid range {range:?}, expected N or N-M within 0..{}",
            NUM_PGS.max(NUM_QUEUES) - 1
        )
    };
    let (lo, hi) = match range.split_once('-') {
        Some((a, b)) => (
            a.parse::<usize>().map_err(|_| bad())?,
            b.parse::<usize>().map_err(|_| bad())?,
        ),
        None => {
            let a = range.parse::<usize>().map_err(|_| bad())?;
            (a, a)
        }
    };
    if lo > hi || hi >= NUM_PGS {
        return Err(bad());
    }
    Ok((ports, (lo..=hi).collect()))
}

/// Compact assignments back into `port|a-b` keys (per port and profile, contiguous runs).
fn compact(a: &Assign) -> BTreeMap<String, swd_config::BufferAssignEntry> {
    let mut out = BTreeMap::new();
    let mut run: Option<(String, usize, usize, String)> = None;
    let flush = |r: Option<(String, usize, usize, String)>,
                 out: &mut BTreeMap<String, swd_config::BufferAssignEntry>| {
        if let Some((p, lo, hi, prof)) = r {
            let key = if lo == hi {
                format!("{p}|{lo}")
            } else {
                format!("{p}|{lo}-{hi}")
            };
            out.insert(
                key,
                swd_config::BufferAssignEntry {
                    profile: Some(prof),
                },
            );
        }
    };
    for ((p, i), prof) in a {
        run = match run.take() {
            Some((rp, lo, hi, rprof)) if &rp == p && hi + 1 == *i && &rprof == prof => {
                Some((rp, lo, *i, rprof))
            }
            other => {
                flush(other, &mut out);
                Some((p.clone(), *i, *i, prof.clone()))
            }
        };
    }
    flush(run, &mut out);
    out
}

pub fn buffer_assign(
    db: &mut ConfigDb,
    pg: bool,
    target: &str,
    profile: &str,
) -> Result<(), String> {
    let all: Vec<String> = db.port.keys().cloned().collect();
    let (ports, idx) = parse_target(target, &all)?;
    for p in &ports {
        if !db.port.contains_key(p) {
            return Err(format!("unknown port {p}"));
        }
    }
    let max = if pg { NUM_PGS } else { NUM_QUEUES };
    if idx.iter().any(|i| *i >= max) {
        return Err(format!("index out of range 0..{}", max - 1));
    }
    let table = if pg {
        &mut db.buffer_pg
    } else {
        &mut db.buffer_queue
    };
    let mut a = expand(table)?;
    for p in &ports {
        for i in &idx {
            if profile == "none" {
                a.remove(&(p.clone(), *i));
            } else {
                a.insert((p.clone(), *i), profile.to_string());
            }
        }
    }
    *table = compact(&a);
    Ok(())
}
