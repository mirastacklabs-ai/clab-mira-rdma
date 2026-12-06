// SPDX-License-Identifier: Apache-2.0
//! P3 lossless config (spec p3-lossless sections 2, 5, 6): buffer pools/profiles, PG and queue assignment,
//! PFC enable and priority-to-PG maps, the PFC watchdog, with defaults derived from the scale profile.
//!
//! The types are plain data, numerically identical to the `swd-qos` ones (`Threshold`, `PgConfig`,
//! `QueueMmuConfig`, `PfcTxConfig`, `WdConfig`); `mira-swd` converts them. (`swd-qos` depends on this crate, so
//! the scale model is mirrored here; a dev-test keeps the two in sync.)
//!
//! Defaults when the tables are absent: every PG and queue is lossy, `pfc_enable` is empty, the watchdog is off,
//! and [`crate::EffectiveConfig::buffer_configured`] is `false` (P2 data-plane behaviour unchanged).

use crate::effective::{ConfigError, NUM_QUEUES, PortConfig};
use crate::schema::{BufferProfileEntry, ConfigDb};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Priority groups per port.
pub const NUM_PGS: usize = 8;
/// PFC priorities.
pub const NUM_PRIOS: usize = 8;
pub const DEFAULT_INGRESS_POOL: &str = "ingress_lossless_pool";
pub const DEFAULT_EGRESS_POOL: &str = "egress_lossy_pool";
/// SONiC-like egress pool charged by lossless queues (`type: egress`, recognised by this name; D37).
pub const DEFAULT_EGRESS_LOSSLESS_POOL: &str = "egress_lossless_pool";
/// Built-in priority-to-PG map (identity).
pub const DEFAULT_PG_MAP: &str = "DEFAULT";
/// PFC quanta sent with XOFF when not configured.
pub const DEFAULT_PFC_QUANTA: u16 = 0xFFFF;
pub const DEFAULT_WD_DETECTION_MS: u64 = 200;
pub const DEFAULT_WD_RESTORATION_MS: u64 = 200;
/// `PFC_WD` key that applies to all ports.
pub const PFC_WD_GLOBAL: &str = "GLOBAL";

/// Max descriptors submitted to a port's TX ring but not yet consumed by the kernel (`mira-swd` `port.rs`). A PFC
/// pause cannot recall them, so they are the dominant overshoot at a switch-fed ingress. One definition: the TX path
/// and the headroom slack both use it (D34), so they cannot drift.
pub const TX_INFLIGHT_CAP: u32 = 128;
/// Frame size charged per in-flight TX frame, bytes. Measured: the upstream switch's in-flight frames occupied about
/// 242-258 KB at a switch-fed ingress, i.e. about 2 KB each, even at port MTU 1500 (RoCE bursts and ring/batch
/// effects), so the floor is 2 KB payload + 64 B headers. Larger port MTUs use `mtu + L2` instead.
pub const MIN_INFLIGHT_FRAME_BYTES: u64 = 2112;
/// L2 overhead added to the MTU (Ethernet header 14 + VLAN 4).
pub const L2_OVERHEAD_BYTES: u64 = 18;

/// Userspace data plane slack (D34): `TX_INFLIGHT_CAP * max(mtu + 18, 2112) + margin_bytes`. Modelled, not ASIC
/// behaviour: it covers frames that keep arriving after XOFF because the upstream TX ring cannot be recalled.
pub fn userspace_slack_bytes(mtu: u32, margin_bytes: u64) -> u64 {
    let frame = (u64::from(mtu) + L2_OVERHEAD_BYTES).max(MIN_INFLIGHT_FRAME_BYTES);
    u64::from(TX_INFLIGHT_CAP) * frame + margin_bytes
}

/// Name of the derived ECN profile (D46).
pub const ROCE_LOSSLESS_WRED: &str = "ROCE_LOSSLESS";
/// Real 400G ECN defaults (p4-dcqcn section 3, D46): "chosen" extrapolation of the paper's 5 KB / 200 KB / 1% at 40G
/// (x10). See `rp/dcqcn/PARAMS.md`. The sim Kmax does not scale the real one: it sits at the calibrated cap (see
/// [`ecn_thresholds`] and docs/findings/p4-dcqcn-tuning.md).
pub const REAL_ECN_KMIN_BYTES: u64 = 50_000;
pub const REAL_ECN_KMAX_BYTES: u64 = 2_000_000;
pub const ECN_PMAX_PCT: u32 = 1;
/// Cap on Kmax at 200 Mb/s sim: 0.8 x the egress queue depth at PFC XOFF under 2:1 incast
/// (6700 B measured; docs/findings/p4-calibration.md).
pub const ECN_KMAX_CAP_200_BYTES: u64 = 6_700;
/// Same at 1000 Mb/s sim: 0.8 x 33750 B at XOFF (27000 B; docs/findings/p4-calibration.md).
pub const ECN_KMAX_CAP_1000_BYTES: u64 = 27_000;

/// Kmax cap at a sim speed: piecewise linear through the two calibrated points, proportional to the nearest point
/// outside them. Monotone in the speed.
pub fn ecn_kmax_cap_bytes(sim_mbps: u64) -> u64 {
    let (s, lo, hi) = (
        u128::from(sim_mbps),
        u128::from(ECN_KMAX_CAP_200_BYTES),
        u128::from(ECN_KMAX_CAP_1000_BYTES),
    );
    let v = if s <= 200 {
        lo * s / 200
    } else if s >= 1000 {
        hi * s / 1000
    } else {
        lo + (hi - lo) * (s - 200) / 800
    };
    v as u64
}

/// Derived ECN thresholds `(kmin, kmax)` in sim bytes. Kmin = `real_kmin * sim_speed / real_speed`, floored at
/// `2 * frame` (`frame = mtu + 18`). Kmax = the calibrated cap (0.8 x the queue depth at the first PFC XOFF), floored
/// at `kmin + 2 * frame`, so `kmin < kmax` always. Kmax is not the scaled real value (2 MB x sim/real = 5 KB at
/// 1000 Mb/s): the sim's queue noise (pacing bursts, batches, data-plane stalls) is in bytes and exceeds a few frames,
/// and a queue above Kmax marks every packet, so the NP sends a CNP every K to every flow and, with K < T_i, no rate
/// ever increases (frozen, unfair, under-used). Measured: docs/findings/p4-dcqcn-tuning.md.
pub fn ecn_thresholds(
    real_kmin: u64,
    real_speed_mbps: u64,
    sim_mbps: u64,
    mtu: u32,
    kmax_cap: u64,
) -> (u64, u64) {
    let sc = |b: u64| {
        let n = u128::from(b) * u128::from(sim_mbps);
        let d = u128::from(real_speed_mbps.max(1));
        ((n + d / 2) / d) as u64
    };
    let frame = u64::from(mtu) + L2_OVERHEAD_BYTES;
    let kmin = sc(real_kmin).max(2 * frame);
    let kmax = kmax_cap.max(kmin + 2 * frame);
    (kmin, kmax)
}

/// Mirror of `swd_qos::ScaleProfile` (spec section 6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScaleModel {
    pub real_speed_mbps: u64,
    pub real_shared_buffer_bytes: u64,
    pub cable_delay_ns: u64,
    pub response_time_ns: u64,
    /// Margin on top of the TX-in-flight-derived slack (D34); see `swd_qos::ScaleProfile`.
    pub userspace_margin_bytes: u64,
    pub default_dynamic_th: i8,
    pub ingress_pool_pct: u8,
}

/// The `400G` profile (generic 400G-class switch, 64 MiB shared buffer).
pub const MODEL_400G: ScaleModel = ScaleModel {
    real_speed_mbps: 400_000,
    real_shared_buffer_bytes: 64 << 20,
    cable_delay_ns: 1_000,
    response_time_ns: 50_000,
    userspace_margin_bytes: 60_000,
    default_dynamic_th: 0,
    ingress_pool_pct: 50,
};

impl ScaleModel {
    /// Model for a profile name. Only `400G` is built in; any other well-formed name (`100G`) reuses the 400G
    /// buffer model at that real speed, so buffer bytes grow as the real port speed shrinks (buffer time kept).
    pub fn for_profile(name: &str, real_mbps: u64) -> Self {
        if name == "400G" {
            MODEL_400G
        } else {
            ScaleModel {
                real_speed_mbps: real_mbps,
                ..MODEL_400G
            }
        }
    }

    /// Derived ECN thresholds `(kmin, kmax)` for a port speed and MTU (see [`ecn_thresholds`]).
    pub fn ecn_thresholds(&self, mtu: u32, sim_mbps: u64) -> (u64, u64) {
        ecn_thresholds(
            REAL_ECN_KMIN_BYTES,
            self.real_speed_mbps,
            sim_mbps,
            mtu,
            ecn_kmax_cap_bytes(sim_mbps),
        )
    }

    /// `real_bytes * sim / real`, rounded to nearest.
    pub fn scale(&self, real_bytes: u64, sim_mbps: u64) -> u64 {
        let n = u128::from(real_bytes) * u128::from(sim_mbps);
        let d = u128::from(self.real_speed_mbps.max(1));
        ((n + d / 2) / d) as u64
    }

    /// `(ingress lossless pool, egress lossy pool)` in sim bytes.
    pub fn pools(&self, sim_mbps: u64) -> (u64, u64) {
        let total = self.scale(self.real_shared_buffer_bytes, sim_mbps);
        let ing = total * u64::from(self.ingress_pool_pct.min(100)) / 100;
        (ing, total - ing)
    }

    /// Egress lossless pool in sim bytes: the whole shared buffer, like SONiC's `egress_lossless_pool` (its size
    /// is the full buffer). Accounting only: lossless frames are admitted at ingress, so it never drops.
    pub fn egress_lossless_pool(&self, sim_mbps: u64) -> u64 {
        self.scale(self.real_shared_buffer_bytes, sim_mbps)
    }

    /// Headroom per lossless PG: `2*MTU + (cable + response) * rate + userspace_slack_bytes(mtu, margin)`.
    pub fn headroom(&self, mtu: u32, sim_mbps: u64) -> u64 {
        let t = u128::from(self.cable_delay_ns) + u128::from(self.response_time_ns);
        let bw = (t * u128::from(sim_mbps)).div_ceil(8000) as u64;
        2 * u64::from(mtu) + bw + userspace_slack_bytes(mtu, self.userspace_margin_bytes)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PoolKind {
    Ingress,
    /// Egress pool of lossy queues (`egress_lossy_pool`).
    Egress,
    /// Egress pool of lossless queues (`egress_lossless_pool`, D37): accounting only, never drops.
    #[serde(rename = "egress_lossless")]
    EgressLossless,
}

impl PoolKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ingress => "ingress",
            Self::Egress => "egress",
            Self::EgressLossless => "egress_lossless",
        }
    }

    /// `BUFFER_POOL` `type` of the pool (both egress pools are `egress`).
    pub fn db_type(self) -> &'static str {
        match self {
            Self::Ingress => "ingress",
            Self::Egress | Self::EgressLossless => "egress",
        }
    }
}

/// Admission threshold (`swd_qos::Threshold`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", content = "value", rename_all = "snake_case")]
pub enum BufferThreshold {
    /// `alpha = 2^n`, `n` in -7..=3.
    Dynamic(i8),
    /// Fixed shared bytes.
    Static(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BufferPoolConfig {
    pub name: String,
    pub kind: PoolKind,
    /// Sim bytes.
    pub size: u64,
    /// `true` when the size comes from the scale profile (not `BUFFER_POOL`).
    pub derived: bool,
}

/// A `BUFFER_PROFILE` as configured (absent optional fields get defaults at assignment).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BufferProfileConfig {
    pub name: String,
    pub pool: String,
    pub kind: PoolKind,
    pub size: u64,
    pub threshold: BufferThreshold,
    pub xoff: Option<u64>,
    pub xon: Option<u64>,
    pub xon_offset: Option<u64>,
}

/// Resolved ingress PG of a port (feeds `swd_qos::PgConfig`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PgBuffer {
    pub pg: u8,
    /// Some pfc-enabled priority maps to this PG.
    pub lossless: bool,
    /// Assigned `BUFFER_PROFILE`, `None` = derived defaults.
    pub profile: Option<String>,
    pub size: u64,
    pub threshold: BufferThreshold,
    /// Headroom (0 for lossy PGs).
    pub xoff: u64,
    pub xon: u64,
    pub xon_offset: u64,
}

/// Resolved MMU profile of an egress queue (feeds `swd_qos::QueueMmuConfig`, with the queue's `max_bytes`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueBuffer {
    /// The queue's priority is pfc-enabled.
    pub lossless: bool,
    pub profile: Option<String>,
    pub size: u64,
    pub threshold: BufferThreshold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WdActionCfg {
    Drop,
    Forward,
}

impl WdActionCfg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Drop => "drop",
            Self::Forward => "forward",
        }
    }
}

/// Watchdog of one port (feeds `swd_qos::WdConfig`; times are milliseconds of sim time).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PfcWdConfig {
    pub enabled: bool,
    pub detection_ms: u64,
    pub restoration_ms: u64,
    pub action: WdActionCfg,
    /// Watched queues = the port's pfc-enabled priorities.
    pub queues: Vec<u8>,
}

impl Default for PfcWdConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            detection_ms: DEFAULT_WD_DETECTION_MS,
            restoration_ms: DEFAULT_WD_RESTORATION_MS,
            action: WdActionCfg::Drop,
            queues: vec![],
        }
    }
}

/// Per-port QoS defaults, set when a port is created.
pub(crate) fn port_defaults() -> (Vec<u8>, String, Vec<u8>, u16) {
    (
        vec![],
        DEFAULT_PG_MAP.to_string(),
        (0..NUM_PGS as u8).collect(),
        DEFAULT_PFC_QUANTA,
    )
}

pub(crate) struct Resolved {
    pub pools: Vec<BufferPoolConfig>,
    pub profiles: Vec<BufferProfileConfig>,
    pub pg_maps: BTreeMap<String, Vec<u8>>,
    pub buffer_configured: bool,
}

fn num<T: std::str::FromStr + PartialOrd + std::fmt::Display>(
    table: &str,
    key: &str,
    field: &str,
    v: &str,
    lo: T,
    hi: T,
) -> Result<T, ConfigError> {
    let n: T = v
        .parse()
        .map_err(|_| ConfigError::new(table, key, field, format!("invalid number {v:?}")))?;
    if n < lo || n > hi {
        return Err(ConfigError::new(
            table,
            key,
            field,
            format!("{v} out of range {lo}..={hi}"),
        ));
    }
    Ok(n)
}

/// Expands `Ethernet0,Ethernet4|3-4` into ports and indices `0..=7`.
fn expand_key(
    table: &str,
    key: &str,
    ports: &BTreeMap<u32, PortConfig>,
    what: &str,
) -> Result<(Vec<u32>, Vec<usize>), ConfigError> {
    let err = |m: String| ConfigError::new(table, key, "", m);
    let (pl, rl) = key.split_once('|').ok_or_else(|| {
        err(format!(
            "key must be <port>|<{what}>, e.g. Ethernet0|3-4 (ranges allowed)"
        ))
    })?;
    let mut idx = vec![];
    for name in pl.split(',') {
        let i = crate::naming::parse_ethernet(name)
            .filter(|i| ports.contains_key(i))
            .ok_or_else(|| err(format!("unknown port {name:?}")))?;
        if idx.contains(&i) {
            return Err(err(format!("duplicate port {name:?}")));
        }
        idx.push(i);
    }
    let bad = || {
        err(format!(
            "invalid {what} range {rl:?}, expected N or N-M within 0..7"
        ))
    };
    let (lo, hi) = match rl.split_once('-') {
        Some((a, b)) => (
            a.parse::<usize>().map_err(|_| bad())?,
            b.parse::<usize>().map_err(|_| bad())?,
        ),
        None => {
            let a = rl.parse::<usize>().map_err(|_| bad())?;
            (a, a)
        }
    };
    if lo > hi || hi >= NUM_QUEUES {
        return Err(bad());
    }
    Ok((idx, (lo..=hi).collect()))
}

fn th_of(
    key: &str,
    e: &BufferProfileEntry,
    default_dyn: i8,
) -> Result<BufferThreshold, ConfigError> {
    const T: &str = "BUFFER_PROFILE";
    match (&e.dynamic_th, &e.static_th) {
        (Some(_), Some(_)) => Err(ConfigError::new(
            T,
            key,
            "static_th",
            "dynamic_th and static_th are mutually exclusive",
        )),
        (Some(d), None) => Ok(BufferThreshold::Dynamic(num(
            T,
            key,
            "dynamic_th",
            d,
            -7i8,
            3,
        )?)),
        (None, Some(s)) => Ok(BufferThreshold::Static(num(
            T,
            key,
            "static_th",
            s,
            0u64,
            u64::MAX,
        )?)),
        (None, None) => Ok(BufferThreshold::Dynamic(default_dyn)),
    }
}

/// Resolve everything and fill the per-port fields.
pub(crate) fn resolve(
    db: &ConfigDb,
    ports: &mut BTreeMap<u32, PortConfig>,
    scale_profile: &str,
    scale_real_mbps: u64,
) -> Result<Resolved, ConfigError> {
    let model = ScaleModel::for_profile(scale_profile, scale_real_mbps);

    // BUFFER_POOL (+ derived defaults at the fastest port's sim speed)
    let max_speed = ports.values().map(|p| p.speed_mbps).max().unwrap_or(1000);
    let (ing_default, eg_default) = model.pools(max_speed);
    let ell_default = model.egress_lossless_pool(max_speed);
    let mut pools: Vec<BufferPoolConfig> = vec![];
    for (name, e) in &db.buffer_pool {
        const T: &str = "BUFFER_POOL";
        let kind = match e.kind.as_deref() {
            Some("ingress") => PoolKind::Ingress,
            Some("egress") if name == DEFAULT_EGRESS_LOSSLESS_POOL => PoolKind::EgressLossless,
            Some("egress") => PoolKind::Egress,
            Some(o) => {
                return Err(ConfigError::new(
                    T,
                    name,
                    "type",
                    format!("expected ingress or egress, got {o:?}"),
                ));
            }
            None => return Err(ConfigError::new(T, name, "type", "required field missing")),
        };
        if let Some(o) = pools.iter().find(|p| p.kind == kind) {
            return Err(ConfigError::new(
                T,
                name,
                "type",
                format!(
                    "only one {} pool is supported (already {:?})",
                    kind.db_type(),
                    o.name
                ),
            ));
        }
        match e.mode.as_deref() {
            None | Some("dynamic" | "static") => {}
            Some(o) => {
                return Err(ConfigError::new(
                    T,
                    name,
                    "mode",
                    format!("expected dynamic or static, got {o:?}"),
                ));
            }
        }
        let (derived, dflt) = match kind {
            PoolKind::Ingress => (e.size.is_none(), ing_default),
            PoolKind::Egress => (e.size.is_none(), eg_default),
            PoolKind::EgressLossless => (e.size.is_none(), ell_default),
        };
        let size = match &e.size {
            Some(s) => num(T, name, "size", s, 1u64, u64::MAX)?,
            None => dflt,
        };
        pools.push(BufferPoolConfig {
            name: name.clone(),
            kind,
            size,
            derived,
        });
    }
    for (kind, name, size) in [
        (PoolKind::Ingress, DEFAULT_INGRESS_POOL, ing_default),
        (PoolKind::Egress, DEFAULT_EGRESS_POOL, eg_default),
        (
            PoolKind::EgressLossless,
            DEFAULT_EGRESS_LOSSLESS_POOL,
            ell_default,
        ),
    ] {
        if pools.iter().any(|p| p.kind == kind) {
            continue;
        }
        if pools.iter().any(|p| p.name == name) {
            return Err(ConfigError::new(
                "BUFFER_POOL",
                name,
                "type",
                "name is reserved for the default pool of another kind",
            ));
        }
        pools.push(BufferPoolConfig {
            name: name.into(),
            kind,
            size,
            derived: true,
        });
    }
    pools.sort_by_key(|p| p.kind as u8);

    // PFC_PRIORITY_TO_PRIORITY_GROUP_MAP
    let mut pg_maps: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (name, fields) in &db.pfc_priority_to_priority_group_map {
        const T: &str = "PFC_PRIORITY_TO_PRIORITY_GROUP_MAP";
        let mut m: Vec<u8> = (0..NUM_PGS as u8).collect();
        for (p, pg) in fields {
            let prio: usize = p
                .parse()
                .ok()
                .filter(|n| *n < NUM_PRIOS && p.len() == 1)
                .ok_or_else(|| ConfigError::new(T, name, p, "priority must be 0..7"))?;
            m[prio] = num(T, name, p, pg, 0u8, (NUM_PGS - 1) as u8)?;
        }
        pg_maps.insert(name.clone(), m);
    }
    pg_maps
        .entry(DEFAULT_PG_MAP.into())
        .or_insert_with(|| (0..NUM_PGS as u8).collect());

    // BUFFER_PROFILE
    let mut profiles: Vec<BufferProfileConfig> = vec![];
    for (name, e) in &db.buffer_profile {
        const T: &str = "BUFFER_PROFILE";
        let pool_name = e
            .pool
            .as_deref()
            .ok_or_else(|| ConfigError::new(T, name, "pool", "required field missing"))?;
        let pool = pools.iter().find(|p| p.name == pool_name).ok_or_else(|| {
            ConfigError::new(
                T,
                name,
                "pool",
                format!("unknown BUFFER_POOL {pool_name:?}"),
            )
        })?;
        let opt = |f: &str, v: &Option<String>| -> Result<Option<u64>, ConfigError> {
            v.as_deref()
                .map(|v| num(T, name, f, v, 0u64, u64::MAX))
                .transpose()
        };
        profiles.push(BufferProfileConfig {
            name: name.clone(),
            pool: pool.name.clone(),
            kind: pool.kind,
            size: opt("size", &e.size)?.unwrap_or(0),
            threshold: th_of(name, e, model.default_dynamic_th)?,
            xoff: opt("xoff", &e.xoff)?,
            xon: opt("xon", &e.xon)?,
            xon_offset: opt("xon_offset", &e.xon_offset)?,
        });
    }

    // PORT_QOS_MAP: pfc_enable, pfc_to_pg_map, pfc_quanta
    for (port, e) in &db.port_qos_map {
        const T: &str = "PORT_QOS_MAP";
        let i = crate::naming::parse_ethernet(port).expect("validated earlier");
        let p = ports.get_mut(&i).expect("validated earlier");
        if let Some(list) = &e.pfc_enable {
            let mut v: Vec<u8> = vec![];
            for part in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let n: u8 = part
                    .parse()
                    .ok()
                    .filter(|n| (*n as usize) < NUM_PRIOS)
                    .ok_or_else(|| {
                        ConfigError::new(
                            T,
                            port,
                            "pfc_enable",
                            format!("invalid priority {part:?}, expected 0..7"),
                        )
                    })?;
                if v.contains(&n) {
                    return Err(ConfigError::new(
                        T,
                        port,
                        "pfc_enable",
                        format!("duplicate priority {n}"),
                    ));
                }
                v.push(n);
            }
            v.sort_unstable();
            p.pfc_enable = v;
        }
        if let Some(m) = &e.pfc_to_pg_map {
            let map = pg_maps.get(m).ok_or_else(|| {
                ConfigError::new(
                    T,
                    port,
                    "pfc_to_pg_map",
                    format!("unknown PFC_PRIORITY_TO_PRIORITY_GROUP_MAP {m:?}"),
                )
            })?;
            p.pfc_pg_map = m.clone();
            p.prio_to_pg = map.clone();
        }
        if let Some(q) = &e.pfc_quanta {
            p.pfc_quanta = num(T, port, "pfc_quanta", q, 1u16, u16::MAX)?;
        }
    }
    for p in ports.values_mut() {
        if p.pfc_pg_map == DEFAULT_PG_MAP {
            p.prio_to_pg = pg_maps[DEFAULT_PG_MAP].clone();
        }
    }

    // BUFFER_PG / BUFFER_QUEUE assignments: (port index, pg or queue) -> profile index
    let assign = |table: &str,
                  src: &BTreeMap<String, crate::schema::BufferAssignEntry>,
                  want: &[PoolKind],
                  what: &str|
     -> Result<BTreeMap<(u32, usize), usize>, ConfigError> {
        let mut out: BTreeMap<(u32, usize), (usize, &str)> = BTreeMap::new();
        for (key, e) in src {
            let (pi, idx) = expand_key(table, key, ports, what)?;
            let pname = e
                .profile
                .as_deref()
                .ok_or_else(|| ConfigError::new(table, key, "profile", "required field missing"))?;
            let pr = profiles
                .iter()
                .position(|p| p.name == pname)
                .ok_or_else(|| {
                    ConfigError::new(
                        table,
                        key,
                        "profile",
                        format!("unknown BUFFER_PROFILE {pname:?}"),
                    )
                })?;
            if !want.contains(&profiles[pr].kind) {
                return Err(ConfigError::new(
                    table,
                    key,
                    "profile",
                    format!(
                        "profile {pname:?} is in the {} pool {:?}; {table} needs an {} pool",
                        profiles[pr].kind.db_type(),
                        profiles[pr].pool,
                        want[0].db_type()
                    ),
                ));
            }
            for &p in &pi {
                for &x in &idx {
                    if let Some((_, other)) = out.insert((p, x), (pr, key)) {
                        return Err(ConfigError::new(
                            table,
                            key,
                            "",
                            format!(
                                "{} {x} of {} is already assigned by {other:?}",
                                what,
                                naming_of(ports, p)
                            ),
                        ));
                    }
                }
            }
        }
        Ok(out.into_iter().map(|(k, (v, _))| (k, v)).collect())
    };
    let pg_assign = assign("BUFFER_PG", &db.buffer_pg, &[PoolKind::Ingress], "PG")?;
    let q_assign = assign(
        "BUFFER_QUEUE",
        &db.buffer_queue,
        &[PoolKind::Egress, PoolKind::EgressLossless],
        "queue",
    )?;

    for p in ports.values_mut() {
        let speed = p.speed_mbps;
        let lossless_pg = |pg: usize| {
            p.prio_to_pg
                .iter()
                .enumerate()
                .any(|(prio, g)| *g as usize == pg && p.pfc_enable.contains(&(prio as u8)))
        };
        let pgs: Vec<PgBuffer> = (0..NUM_PGS)
            .map(|pg| {
                let lossless = lossless_pg(pg);
                let prof = pg_assign.get(&(p.index, pg)).map(|i| &profiles[*i]);
                let (size, threshold) = prof.map_or(
                    (0, BufferThreshold::Dynamic(model.default_dynamic_th)),
                    |q| (q.size, q.threshold),
                );
                let (xoff, xon, xon_offset) = if lossless {
                    (
                        prof.and_then(|q| q.xoff)
                            .unwrap_or_else(|| model.headroom(p.mtu, speed)),
                        prof.and_then(|q| q.xon).unwrap_or(0),
                        prof.and_then(|q| q.xon_offset)
                            .unwrap_or(2 * u64::from(p.mtu)),
                    )
                } else {
                    (0, 0, 0)
                };
                PgBuffer {
                    pg: pg as u8,
                    lossless,
                    profile: prof.map(|q| q.name.clone()),
                    size,
                    threshold,
                    xoff,
                    xon,
                    xon_offset,
                }
            })
            .collect();
        p.pgs = pgs;
        for q in 0..NUM_QUEUES {
            let prof = q_assign.get(&(p.index, q)).map(|i| &profiles[*i]);
            p.queues[q].buffer = QueueBuffer {
                lossless: p.pfc_enable.contains(&(q as u8)),
                profile: prof.map(|x| x.name.clone()),
                size: prof.map_or(0, |x| x.size),
                threshold: prof.map_or(BufferThreshold::Dynamic(model.default_dynamic_th), |x| {
                    x.threshold
                }),
            };
        }
    }

    // PFC_WD
    let mut global: Option<PfcWdConfig> = None;
    let parse_wd = |key: &str,
                    e: &crate::schema::PfcWdEntry,
                    base: &PfcWdConfig|
     -> Result<PfcWdConfig, ConfigError> {
        const T: &str = "PFC_WD";
        let mut c = base.clone();
        c.enabled = true;
        match e.status.as_deref() {
            None | Some("enabled") => {}
            Some("disabled") => c.enabled = false,
            Some(o) => {
                return Err(ConfigError::new(
                    T,
                    key,
                    "status",
                    format!("expected enabled or disabled, got {o:?}"),
                ));
            }
        }
        if let Some(v) = &e.detection_time {
            c.detection_ms = num(T, key, "detection_time", v, 1u64, 3_600_000)?;
        }
        if let Some(v) = &e.restoration_time {
            c.restoration_ms = num(T, key, "restoration_time", v, 1u64, 3_600_000)?;
        }
        match e.action.as_deref() {
            None => {}
            Some("drop") => c.action = WdActionCfg::Drop,
            Some("forward") => c.action = WdActionCfg::Forward,
            Some(o) => {
                return Err(ConfigError::new(
                    T,
                    key,
                    "action",
                    format!("expected drop or forward, got {o:?}"),
                ));
            }
        }
        Ok(c)
    };
    if let Some(e) = db.pfc_wd.get(PFC_WD_GLOBAL) {
        global = Some(parse_wd(PFC_WD_GLOBAL, e, &PfcWdConfig::default())?);
    }
    for key in db.pfc_wd.keys() {
        if key != PFC_WD_GLOBAL
            && !crate::naming::parse_ethernet(key).is_some_and(|i| ports.contains_key(&i))
        {
            return Err(ConfigError::new(
                "PFC_WD",
                key,
                "",
                "key must be GLOBAL or a configured port",
            ));
        }
    }
    for p in ports.values_mut() {
        let base = global.clone().unwrap_or_default();
        let mut c = match db.pfc_wd.get(&p.name) {
            Some(e) => parse_wd(&p.name, e, &base)?,
            None => base,
        };
        c.queues = p.pfc_enable.clone();
        p.pfcwd = c;
    }

    let buffer_configured = !db.buffer_pool.is_empty()
        || !db.buffer_profile.is_empty()
        || !db.buffer_pg.is_empty()
        || !db.buffer_queue.is_empty()
        || ports.values().any(|p| !p.pfc_enable.is_empty());
    Ok(Resolved {
        pools,
        profiles,
        pg_maps,
        buffer_configured,
    })
}

fn naming_of(ports: &BTreeMap<u32, PortConfig>, idx: u32) -> String {
    ports
        .get(&idx)
        .map_or_else(|| idx.to_string(), |p| p.name.clone())
}
