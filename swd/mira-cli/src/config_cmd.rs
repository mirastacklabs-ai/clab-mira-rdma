// SPDX-License-Identifier: Apache-2.0
//! `config ...` commands: read the full config, edit, validate, apply. `config save` writes the file.

use crate::args::Args;
use crate::ctx::{CliError, Ctx, usage};
use crate::pfc_cmd as pfc;
use std::path::PathBuf;
use swd_config::{
    ConfigDb, DEFAULT_DSCP_MAP, EffectiveConfig, NUM_DSCP, NUM_QUEUES, default_dscp_map, naming,
};

pub fn run(ctx: &mut Ctx, a: &Args) -> Result<(), CliError> {
    let w = a.words();
    match w.get(1..).unwrap_or_default() {
        ["reload"] | ["reload", _] => {
            a.allow(&[]).or_else(usage)?;
            reload(ctx, w.get(2).copied())
        }
        ["save"] => {
            a.allow(&[]).or_else(usage)?;
            save(ctx)
        }
        ["qos", "dscp-tc", dscp, tc] => {
            a.allow(&["map"]).or_else(usage)?;
            edit(ctx, |db, _| {
                dscp_tc(db, dscp, tc, a.flag("map").unwrap_or(DEFAULT_DSCP_MAP))
            })
        }
        ["scheduler", target] => {
            a.allow(&["type", "weight"]).or_else(usage)?;
            edit(ctx, |db, eff| {
                scheduler(db, eff, target, a.flag("type"), a.flag("weight"))
            })
        }
        ["wred", profile] => {
            a.allow(&["min", "max", "prob", "ecn", "wred"])
                .or_else(usage)?;
            edit(ctx, |db, _| wred(db, profile, a))
        }
        ["queue", target] => {
            a.allow(&["wred-profile", "max-bytes"]).or_else(usage)?;
            edit(ctx, |db, eff| {
                queue(db, eff, target, a.flag("wred-profile"), a.flag("max-bytes"))
            })
        }
        ["interface", "ip", op @ ("add" | "remove"), port, cidr] => {
            a.allow(&[]).or_else(usage)?;
            edit(ctx, |db, _| interface_ip(db, *op == "add", port, cidr))
        }
        ["pfcwd", op @ ("start" | "stop"), rest @ ..] if rest.len() <= 1 => {
            let start = *op == "start";
            if start {
                a.allow(&["action", "detection-time", "restoration-time"])
                    .or_else(usage)?;
            } else {
                a.allow(&[]).or_else(usage)?;
            }
            let port = match rest.first() {
                Some(p) => Some(
                    naming::normalize_port(p)
                        .ok_or_else(|| CliError::Usage(format!("invalid port {p:?}")))?,
                ),
                None => None,
            };
            edit(ctx, |db, _| {
                pfc::pfcwd(
                    db,
                    start,
                    port.as_deref(),
                    a.flag("action"),
                    a.flag("detection-time"),
                    a.flag("restoration-time"),
                )
            })
        }
        [
            "interface",
            "pfc",
            "priority",
            port,
            prio,
            state @ ("on" | "off"),
        ] => {
            a.allow(&[]).or_else(usage)?;
            let port = naming::normalize_port(port)
                .ok_or_else(|| CliError::Usage(format!("invalid port {port:?}")))?;
            edit(ctx, |db, eff| {
                pfc::pfc_priority(db, eff, &port, prio, *state == "on")
            })
        }
        ["buffer", "profile", op @ ("add" | "set"), name] => {
            const F: [&str; 7] = [
                "pool",
                "size",
                "dynamic-th",
                "static-th",
                "xoff",
                "xon",
                "xon-offset",
            ];
            a.allow(&F).or_else(usage)?;
            let flags: std::collections::BTreeMap<String, String> = F
                .iter()
                .filter_map(|f| a.flag(f).map(|v| (f.to_string(), v.to_string())))
                .collect();
            edit(ctx, |db, _| {
                pfc::buffer_profile(db, *op == "add", name, &flags)
            })
        }
        ["buffer", "profile", "remove", name] => {
            a.allow(&[]).or_else(usage)?;
            edit(ctx, |db, _| {
                db.buffer_profile
                    .remove(*name)
                    .map(|_| ())
                    .ok_or_else(|| format!("unknown buffer profile {name:?}"))
            })
        }
        ["buffer", which @ ("pg" | "queue"), target] => {
            a.allow(&["profile"]).or_else(usage)?;
            let profile = a
                .flag("profile")
                .ok_or_else(|| CliError::Usage("--profile NAME|none is required".into()))?;
            edit(ctx, |db, _| {
                pfc::buffer_assign(db, *which == "pg", target, profile)
            })
        }
        _ => usage(format!(
            "usage: config reload [file] | save | qos dscp-tc <dscp> <tc> | scheduler <q|port|q> --type --weight | wred <profile> --min --max --prob --ecn on|off | queue <q|port|q> --wred-profile --max-bytes | interface ip add|remove <port> <cidr>\n       {}",
            pfc::CONFIG_USAGE
        )),
    }
}

fn reload(ctx: &mut Ctx, file: Option<&str>) -> Result<(), CliError> {
    let path = file
        .map(PathBuf::from)
        .unwrap_or_else(|| ctx.config_path.clone());
    let text = std::fs::read_to_string(&path)
        .map_err(|e| CliError::Failed(format!("{}: {e}", path.display())))?;
    let db = ConfigDb::from_json_str(&text)
        .map_err(|e| CliError::Failed(format!("{}: {e}", path.display())))?;
    ctx.apply(&db).map_err(|e| match e {
        CliError::Failed(m) => CliError::Failed(format!("{}: {m}", path.display())),
        o => o,
    })?;
    writeln!(ctx.out, "Applied {}", path.display())?;
    Ok(())
}

fn save(ctx: &mut Ctx) -> Result<(), CliError> {
    let db = ctx.get_config()?;
    let path = ctx.config_path.clone();
    let tmp = path.with_extension("json.tmp");
    let io = |e: std::io::Error| CliError::Failed(format!("{}: {e}", path.display()));
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    std::fs::write(&tmp, db.to_json_string()).map_err(io)?;
    std::fs::rename(&tmp, &path).map_err(io)?;
    writeln!(ctx.out, "Saved {}", path.display())?;
    Ok(())
}

/// Read the running config, apply `f`, validate and apply the whole result.
fn edit(
    ctx: &mut Ctx,
    f: impl FnOnce(&mut ConfigDb, &EffectiveConfig) -> Result<(), String>,
) -> Result<(), CliError> {
    let (mut db, eff) = ctx.get_effective()?;
    f(&mut db, &eff).map_err(CliError::Failed)?;
    ctx.apply(&db)?;
    writeln!(ctx.out, "OK (running config; `config save` to persist)")?;
    Ok(())
}

fn dscp_tc(db: &mut ConfigDb, dscp: &str, tc: &str, map: &str) -> Result<(), String> {
    let d: usize = dscp
        .parse()
        .ok()
        .filter(|d| *d < NUM_DSCP)
        .ok_or("dscp must be 0..63")?;
    let t: usize = tc
        .parse()
        .ok()
        .filter(|t| *t < NUM_QUEUES)
        .ok_or("tc must be 0..7")?;
    if map == DEFAULT_DSCP_MAP && !db.dscp_to_tc_map.contains_key(map) {
        // Materialise the built-in defaults so that editing one entry keeps the others.
        db.dscp_to_tc_map.insert(
            map.into(),
            default_dscp_map()
                .iter()
                .enumerate()
                .map(|(i, t)| (i.to_string(), t.to_string()))
                .collect(),
        );
    }
    db.dscp_to_tc_map
        .entry(map.into())
        .or_default()
        .insert(d.to_string(), t.to_string());
    Ok(())
}

/// Targets: `Ethernet0|3` / `eth1|3` (one queue) or `3` (queue 3 on every port).
fn parse_queue_target(
    db: &ConfigDb,
    target: &str,
) -> Result<(Option<String>, usize, Vec<String>), String> {
    let q = |s: &str| {
        s.parse::<usize>()
            .ok()
            .filter(|q| *q < NUM_QUEUES)
            .ok_or_else(|| format!("invalid queue {s:?}, expected 0..7"))
    };
    match target.split_once('|') {
        Some((p, qs)) => {
            let port = naming::normalize_port(p).ok_or_else(|| format!("invalid port {p:?}"))?;
            if !db.port.contains_key(&port) {
                return Err(format!("unknown port {port}"));
            }
            Ok((Some(port.clone()), q(qs)?, vec![port]))
        }
        None => Ok((None, q(target)?, db.port.keys().cloned().collect())),
    }
}

fn parse_sched_type(s: &str) -> Result<String, String> {
    match s.to_ascii_uppercase().as_str() {
        t @ ("STRICT" | "DWRR") => Ok(t.into()),
        _ => Err(format!("invalid --type {s:?}, expected STRICT or DWRR")),
    }
}

fn scheduler(
    db: &mut ConfigDb,
    eff: &EffectiveConfig,
    target: &str,
    kind: Option<&str>,
    weight: Option<&str>,
) -> Result<(), String> {
    if kind.is_none() && weight.is_none() {
        return Err("give at least one of --type, --weight".into());
    }
    let kind = kind.map(parse_sched_type).transpose()?;
    let set = |e: &mut swd_config::SchedulerEntry| {
        if let Some(k) = &kind {
            e.kind = Some(k.clone());
        }
        if let Some(w) = weight {
            e.weight = Some(w.to_string());
        }
    };
    // An existing SCHEDULER profile name edits the profile in place.
    if db.scheduler.contains_key(target) {
        set(db.scheduler.get_mut(target).expect("checked"));
        return Ok(());
    }
    let (port, q, ports) = parse_queue_target(db, target)
        .map_err(|e| format!("{e} (target is a scheduler name, <port>|<queue> or <queue>)"))?;
    let name = match &port {
        Some(p) => format!("sched.{p}.q{q}"),
        None => format!("sched.q{q}"),
    };
    // New profile starts from what the first affected queue runs now, so unset flags keep their value.
    let cur = eff
        .port(ports.first().ok_or("no ports configured")?)
        .map(|p| &p.queues[q]);
    let mut entry =
        db.scheduler
            .get(&name)
            .cloned()
            .unwrap_or_else(|| swd_config::SchedulerEntry {
                kind: cur.map(|c| c.kind.as_str().to_string()),
                weight: cur.map(|c| c.weight.to_string()),
            });
    set(&mut entry);
    db.scheduler.insert(name.clone(), entry);
    for p in ports {
        db.queue.entry(format!("{p}|{q}")).or_default().scheduler = Some(name.clone());
    }
    Ok(())
}

fn on_off(flag: &str, v: &str) -> Result<bool, String> {
    match v {
        "on" | "true" => Ok(true),
        "off" | "false" => Ok(false),
        _ => Err(format!("--{flag} expects on or off, got {v:?}")),
    }
}

fn wred(db: &mut ConfigDb, profile: &str, a: &Args) -> Result<(), String> {
    if !["min", "max", "prob", "ecn", "wred"]
        .iter()
        .any(|f| a.has(f))
    {
        return Err("give at least one of --min, --max, --prob, --ecn, --wred".into());
    }
    let e = db.wred_profile.entry(profile.into()).or_default();
    if let Some(v) = a.flag("min") {
        e.min_bytes = Some(v.into());
    }
    if let Some(v) = a.flag("max") {
        e.max_bytes = Some(v.into());
    }
    if let Some(v) = a.flag("prob") {
        e.max_prob = Some(v.into());
    }
    if let Some(v) = a.flag("ecn") {
        e.ecn = Some(
            if on_off("ecn", v)? {
                "ecn_all"
            } else {
                "ecn_none"
            }
            .into(),
        );
    }
    if let Some(v) = a.flag("wred") {
        e.wred = Some(on_off("wred", v)?.to_string());
    }
    Ok(())
}

fn queue(
    db: &mut ConfigDb,
    _eff: &EffectiveConfig,
    target: &str,
    profile: Option<&str>,
    max_bytes: Option<&str>,
) -> Result<(), String> {
    if profile.is_none() && max_bytes.is_none() {
        return Err("give at least one of --wred-profile, --max-bytes".into());
    }
    let (_, q, ports) = parse_queue_target(db, target)?;
    for p in ports {
        let e = db.queue.entry(format!("{p}|{q}")).or_default();
        match profile {
            Some("none") => e.wred_profile = None,
            Some(n) => e.wred_profile = Some(n.into()),
            None => {}
        }
        if let Some(m) = max_bytes {
            e.max_bytes = Some(m.into());
        }
    }
    Ok(())
}

fn interface_ip(db: &mut ConfigDb, add: bool, port: &str, cidr: &str) -> Result<(), String> {
    let port = naming::normalize_port(port).ok_or_else(|| format!("invalid port {port:?}"))?;
    if !db.port.contains_key(&port) {
        return Err(format!("unknown port {port}"));
    }
    if swd_config::parse_cidr(cidr).is_none() {
        return Err(format!("invalid IPv4 CIDR {cidr:?}"));
    }
    let key = format!("{port}|{cidr}");
    if add {
        // Idempotent: adding an address that is already there is a no-op.
        db.interface.entry(key).or_default();
    } else {
        db.interface.remove(&key);
    }
    Ok(())
}
