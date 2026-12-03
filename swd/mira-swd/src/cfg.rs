// SPDX-License-Identifier: Apache-2.0
//! Configuration: load or generate `config_db.json`, derive per-port QoS settings, apply addresses/MTU to the kernel.

use std::{collections::HashSet, path::Path, process::Command};

use swd_config::{ConfigDb, EffectiveConfig, PortEntry, SchedType, naming};
use swd_qos::{PortConfig as QosPort, QueueConfig as QosQueue, SchedKind, WredProfile};

/// Load a config file; `Ok(None)` if it does not exist.
pub fn load_db(path: &Path) -> Result<Option<ConfigDb>, String> {
    match std::fs::read_to_string(path) {
        Ok(s) => ConfigDb::from_json_str(&s)
            .map(Some)
            .map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Default config for the given `ethK` ports: all defaults except speed and MTU.
pub fn default_db(aliases: &[String], speed_mbps: u64, mtu: u32) -> Result<ConfigDb, String> {
    let mut db = ConfigDb::default();
    for a in aliases {
        let name = naming::alias_to_ethernet(a).ok_or(format!("bad port name {a:?}"))?;
        db.port.insert(
            name,
            PortEntry {
                alias: Some(a.clone()),
                speed: Some(speed_mbps.to_string()),
                mtu: Some(mtu.to_string()),
                admin_status: None,
            },
        );
    }
    Ok(db)
}

/// QoS port config derived from the effective config of one port.
/// With `buffer_mode` (P3 MMU) the static per-queue `max_bytes` tail drop is off: the MMU thresholds and caps decide.
pub fn qos_port(p: &swd_config::PortConfig, buffer_mode: bool) -> QosPort {
    let mut c = QosPort {
        speed_mbps: p.speed_mbps,
        mtu: p.mtu,
        burst_bytes: (2 * p.mtu).max(3000),
        ..QosPort::default()
    };
    for q in &p.queues {
        c.queues[usize::from(q.queue)] = QosQueue {
            max_bytes: if buffer_mode { u64::MAX } else { q.max_bytes },
            sched: match q.kind {
                SchedType::Strict => SchedKind::Strict,
                SchedType::Dwrr => SchedKind::Dwrr(q.weight),
            },
            wred: q.wred.as_ref().map(|w| WredProfile {
                ecn: w.ecn,
                wred: w.wred,
                min_bytes: w.min_bytes,
                max_bytes: w.max_bytes,
                max_prob_pct: w.max_prob.min(100) as u8,
            }),
        };
    }
    c
}

/// 64-entry DSCP -> queue table of a port.
pub fn dscp_table(p: &swd_config::PortConfig) -> [u8; 64] {
    let mut t = [0u8; 64];
    for (d, tc) in p.dscp_to_tc.iter().enumerate().take(64) {
        t[d] = *tc;
    }
    t
}

fn ip(args: &[&str]) -> Result<(), String> {
    let out = Command::new("ip")
        .args(args)
        .output()
        .map_err(|e| format!("ip: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    if err.contains("File exists") || err.contains("Cannot assign") && err.contains("exists") {
        return Ok(());
    }
    Err(format!("ip {}: {}", args.join(" "), err.trim()))
}

fn link_is_up(alias: &str) -> Option<bool> {
    let f = std::fs::read_to_string(format!("/sys/class/net/{alias}/flags")).ok()?;
    let v = u32::from_str_radix(f.trim().trim_start_matches("0x"), 16).ok()?;
    Some(v & 1 != 0)
}

/// Apply MTU, admin state and INTERFACE addresses to the kernel. `applied` tracks the addresses swd added (updated as
/// each one succeeds), so only those are removed again; addresses configured by other means are left alone.
pub fn apply_kernel(
    eff: &EffectiveConfig,
    applied: &mut HashSet<(String, String)>,
) -> Result<(), String> {
    let mut want = HashSet::new();
    for p in &eff.ports {
        let cur_mtu = std::fs::read_to_string(format!("/sys/class/net/{}/mtu", p.alias))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok());
        if cur_mtu != Some(p.mtu) {
            ip(&["link", "set", "dev", &p.alias, "mtu", &p.mtu.to_string()])?;
        }
        if link_is_up(&p.alias) != Some(p.admin_up) {
            ip(&[
                "link",
                "set",
                "dev",
                &p.alias,
                if p.admin_up { "up" } else { "down" },
            ])?;
        }
        for a in &p.addresses {
            want.insert((p.alias.clone(), a.clone()));
        }
    }
    for (alias, a) in want.difference(&applied.clone()) {
        ip(&["addr", "add", a, "dev", alias])?;
        applied.insert((alias.clone(), a.clone()));
    }
    for (alias, a) in applied.clone().difference(&want) {
        let _ = ip(&["addr", "del", a, "dev", alias]);
        applied.remove(&(alias.clone(), a.clone()));
    }
    Ok(())
}
