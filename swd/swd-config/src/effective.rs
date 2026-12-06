// SPDX-License-Identifier: Apache-2.0
//! Validation and the resolved ("effective") configuration with defaults applied.

use crate::naming;
use crate::qos::{self, BufferPoolConfig, BufferProfileConfig, PfcWdConfig, PgBuffer, QueueBuffer};
use crate::schema::ConfigDb;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::net::Ipv4Addr;

/// Queues per port.
pub const NUM_QUEUES: usize = 8;
/// DSCP code points.
pub const NUM_DSCP: usize = 64;
/// Queue that is `STRICT` by default.
pub const DEFAULT_STRICT_QUEUE: usize = 6;
pub const DEFAULT_QUEUE_MAX_BYTES: u64 = 256 * 1024;
pub const DEFAULT_SPEED_MBPS: u64 = 1000;
pub const DEFAULT_MTU: u32 = 1500;
/// Native XDP on veth handles single-buffer frames only.
pub const MAX_MTU: u32 = 3498;
pub const DEFAULT_SCALE_PROFILE: &str = "400G";
/// Sim speed that the scale profile's real speed corresponds to (D5: 1 Gb/s sim = 400G real).
pub const SCALE_BASE_SIM_MBPS: u64 = 1000;
pub const HASH_FIELDS: [&str; 5] = ["src_ip", "dst_ip", "proto", "src_port", "dst_port"];
pub const DEFAULT_DSCP_MAP: &str = "DEFAULT";

/// Validation or parse error. Names the table, key and field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub table: String,
    pub key: String,
    pub field: String,
    pub message: String,
}

impl ConfigError {
    pub fn new(table: &str, key: &str, field: &str, message: impl Into<String>) -> Self {
        Self {
            table: table.into(),
            key: key.into(),
            field: field.into(),
            message: message.into(),
        }
    }
    pub fn parse(message: impl Into<String>) -> Self {
        Self {
            table: String::new(),
            key: String::new(),
            field: String::new(),
            message: message.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.table.is_empty() {
            return write!(f, "config parse error: {}", self.message);
        }
        write!(f, "{}[{}]", self.table, self.key)?;
        if !self.field.is_empty() {
            write!(f, ".{}", self.field)?;
        }
        write!(f, ": {}", self.message)
    }
}

impl std::error::Error for ConfigError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum SchedType {
    Strict,
    Dwrr,
}

impl SchedType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "STRICT",
            Self::Dwrr => "DWRR",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WredConfig {
    pub name: String,
    /// `ecn_all`: mark CE on ECT packets.
    pub ecn: bool,
    /// Drop non-ECT packets between min and max.
    pub wred: bool,
    pub min_bytes: u64,
    pub max_bytes: u64,
    /// Percent, 0..=100.
    pub max_prob: u32,
    /// Derived from the scale profile (`ROCE_LOSSLESS`, D46) rather than fully configured. A configured entry of
    /// that name overrides single fields and keeps the derived rest, still `derived: true`.
    #[serde(default)]
    pub derived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueConfig {
    pub queue: u8,
    /// Name of the SCHEDULER entry, `None` for the built-in default.
    pub scheduler: Option<String>,
    #[serde(rename = "type")]
    pub kind: SchedType,
    pub weight: u32,
    pub max_bytes: u64,
    pub wred_profile: Option<String>,
    pub wred: Option<WredConfig>,
    /// Shared-buffer profile of the queue (P3).
    pub buffer: QueueBuffer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortConfig {
    pub name: String,
    pub alias: String,
    /// 1-based `ethK` index.
    pub index: u32,
    pub speed_mbps: u64,
    pub mtu: u32,
    pub admin_up: bool,
    /// CIDRs, e.g. `10.0.1.254/24`.
    pub addresses: Vec<String>,
    pub dscp_tc_map: String,
    /// 64 entries, DSCP -> TC.
    pub dscp_to_tc: Vec<u8>,
    /// 8 entries, queue 0..7.
    pub queues: Vec<QueueConfig>,
    /// Lossless priorities (`PORT_QOS_MAP.pfc_enable`), sorted. A queue's priority is its index.
    pub pfc_enable: Vec<u8>,
    /// Name of the priority-to-PG map.
    pub pfc_pg_map: String,
    /// 8 entries, priority -> PG.
    pub prio_to_pg: Vec<u8>,
    /// Quanta sent with a PFC XOFF (`swd_qos::PfcTxConfig::for_speed(pfc_quanta, speed_mbps)`).
    pub pfc_quanta: u16,
    /// 8 ingress PGs.
    pub pgs: Vec<PgBuffer>,
    pub pfcwd: PfcWdConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EcmpConfig {
    pub hash_seed: u32,
    pub hash_fields: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerConfig {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: SchedType,
    pub weight: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveConfig {
    pub hostname: String,
    pub scale_profile: String,
    /// Real speed of the scale profile in Mb/s (`400G` -> 400000).
    pub scale_real_mbps: u64,
    /// Sorted by port index.
    pub ports: Vec<PortConfig>,
    pub dscp_tc_maps: BTreeMap<String, Vec<u8>>,
    pub schedulers: Vec<SchedulerConfig>,
    pub wred_profiles: Vec<WredConfig>,
    pub ecmp: EcmpConfig,
    /// Ingress and egress pools (configured or derived from the scale profile).
    pub buffer_pools: Vec<BufferPoolConfig>,
    /// `BUFFER_PROFILE` entries as configured.
    pub buffer_profiles: Vec<BufferProfileConfig>,
    /// Priority-to-PG maps (including the built-in identity `DEFAULT`).
    pub pfc_pg_maps: BTreeMap<String, Vec<u8>>,
    /// Any BUFFER_* table or `pfc_enable` is present. When `false`, swd keeps the P2 queueing behaviour
    /// (static `max_bytes`, no MMU).
    pub buffer_configured: bool,
}

impl EffectiveConfig {
    /// Real-equivalent multiplier for sim rates: 1 Gb/s sim = `scale_real_mbps` real.
    pub fn scale_factor(&self) -> f64 {
        self.scale_real_mbps as f64 / SCALE_BASE_SIM_MBPS as f64
    }
    pub fn port(&self, name: &str) -> Option<&PortConfig> {
        self.ports.iter().find(|p| p.name == name)
    }
}

/// Built-in DSCP map: all 0, DSCP 26 -> TC 3, DSCP 48 -> TC 6.
pub fn default_dscp_map() -> Vec<u8> {
    let mut m = vec![0u8; NUM_DSCP];
    m[26] = 3;
    m[48] = 6;
    m
}

/// `400G` -> 400000 Mb/s. Accepts `M`, `G`, `T` suffixes.
pub fn parse_scale_profile(s: &str) -> Option<u64> {
    let (num, mult) = match s.chars().last()? {
        'M' => (&s[..s.len() - 1], 1),
        'G' => (&s[..s.len() - 1], 1_000),
        'T' => (&s[..s.len() - 1], 1_000_000),
        _ => return None,
    };
    let n: u64 = num.parse().ok().filter(|n| *n > 0)?;
    n.checked_mul(mult)
}

fn num<T: std::str::FromStr + PartialOrd + fmt::Display>(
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

/// Parse `a.b.c.d/len`. Returns the address and prefix length.
pub fn parse_cidr(s: &str) -> Option<(Ipv4Addr, u8)> {
    let (a, l) = s.split_once('/')?;
    let len: u8 = l.parse().ok().filter(|l| *l <= 32)?;
    Some((a.parse().ok()?, len))
}

fn resolve_wred(
    key: &str,
    e: &crate::schema::WredProfileEntry,
    derived: Option<&WredConfig>,
) -> Result<WredConfig, ConfigError> {
    const T: &str = "WRED_PROFILE";
    let ecn = match e.ecn.as_deref() {
        None => derived.is_some_and(|d| d.ecn),
        Some("ecn_none") => false,
        Some("ecn_all") => true,
        Some(o) => {
            return Err(ConfigError::new(
                T,
                key,
                "ecn",
                format!("expected ecn_all or ecn_none, got {o:?}"),
            ));
        }
    };
    let wred = match e.wred.as_deref() {
        None => derived.is_some_and(|d| d.wred),
        Some("false") => false,
        Some("true") => true,
        Some(o) => {
            return Err(ConfigError::new(
                T,
                key,
                "wred",
                format!("expected true or false, got {o:?}"),
            ));
        }
    };
    let req = |f: &str, v: &Option<String>, d: Option<u64>| -> Result<u64, ConfigError> {
        match (v.as_deref(), d) {
            (Some(v), _) => num(T, key, f, v, 0u64, u64::MAX),
            (None, Some(d)) => Ok(d),
            (None, None) => Err(ConfigError::new(T, key, f, "required field missing")),
        }
    };
    let min_bytes = req("min_bytes", &e.min_bytes, derived.map(|d| d.min_bytes))?;
    let max_bytes = req("max_bytes", &e.max_bytes, derived.map(|d| d.max_bytes))?;
    if min_bytes > max_bytes {
        return Err(ConfigError::new(
            T,
            key,
            "min_bytes",
            format!("min_bytes {min_bytes} exceeds max_bytes {max_bytes}"),
        ));
    }
    let max_prob = match e.max_prob.as_deref() {
        None => derived.map_or(100, |d| d.max_prob),
        Some(v) => num(T, key, "max_prob", v, 0u32, 100)?,
    };
    Ok(WredConfig {
        name: key.into(),
        ecn,
        wred,
        min_bytes,
        max_bytes,
        max_prob,
        derived: derived.is_some(),
    })
}

impl ConfigDb {
    /// Validate the whole config and resolve defaults. Nothing is partially applied: any error rejects it.
    pub fn validate(&self) -> Result<EffectiveConfig, ConfigError> {
        // DEVICE_METADATA
        let mut hostname = "switch".to_string();
        let mut scale_profile = DEFAULT_SCALE_PROFILE.to_string();
        for (k, m) in &self.device_metadata {
            if k != "localhost" {
                return Err(ConfigError::new(
                    "DEVICE_METADATA",
                    k,
                    "",
                    "only key \"localhost\" is allowed",
                ));
            }
            if let Some(h) = &m.hostname {
                if h.is_empty() || h.chars().any(|c| c.is_whitespace()) {
                    return Err(ConfigError::new(
                        "DEVICE_METADATA",
                        k,
                        "hostname",
                        "must be non-empty without spaces",
                    ));
                }
                hostname = h.clone();
            }
            if let Some(s) = &m.scale_profile {
                scale_profile = s.clone();
            }
        }
        let scale_real_mbps = parse_scale_profile(&scale_profile).ok_or_else(|| {
            ConfigError::new(
                "DEVICE_METADATA",
                "localhost",
                "scale_profile",
                format!("invalid {scale_profile:?}, expected e.g. 400G"),
            )
        })?;

        // WRED_PROFILE
        let mut wreds: BTreeMap<String, WredConfig> = BTreeMap::new();
        // Derived ROCE_LOSSLESS (D46): speed of the fastest port, frame of the largest MTU; applied to no queue.
        let (dmin, dmax) = {
            let speed = self
                .port
                .values()
                .filter_map(|p| p.speed.as_deref()?.parse::<u64>().ok())
                .max()
                .unwrap_or(1000);
            let mtu = self
                .port
                .values()
                .filter_map(|p| p.mtu.as_deref()?.parse::<u32>().ok())
                .max()
                .unwrap_or(DEFAULT_MTU);
            crate::qos::ScaleModel::for_profile(&scale_profile, scale_real_mbps)
                .ecn_thresholds(mtu, speed)
        };
        let roce = WredConfig {
            name: crate::qos::ROCE_LOSSLESS_WRED.into(),
            ecn: true,
            wred: false,
            min_bytes: dmin,
            max_bytes: dmax,
            max_prob: crate::qos::ECN_PMAX_PCT,
            derived: true,
        };
        wreds.insert(roce.name.clone(), roce.clone());
        for (k, e) in &self.wred_profile {
            let d = (k == crate::qos::ROCE_LOSSLESS_WRED).then_some(&roce);
            wreds.insert(k.clone(), resolve_wred(k, e, d)?);
        }

        // SCHEDULER
        let mut scheds: BTreeMap<String, SchedulerConfig> = BTreeMap::new();
        for (k, e) in &self.scheduler {
            let kind = match e.kind.as_deref() {
                None | Some("DWRR") => SchedType::Dwrr,
                Some("STRICT") => SchedType::Strict,
                Some(o) => {
                    return Err(ConfigError::new(
                        "SCHEDULER",
                        k,
                        "type",
                        format!("expected STRICT or DWRR, got {o:?}"),
                    ));
                }
            };
            let weight = match e.weight.as_deref() {
                None => 1,
                Some(v) => num("SCHEDULER", k, "weight", v, 1u32, 100_000)?,
            };
            scheds.insert(
                k.clone(),
                SchedulerConfig {
                    name: k.clone(),
                    kind,
                    weight,
                },
            );
        }

        // DSCP_TO_TC_MAP
        let mut maps: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for (name, fields) in &self.dscp_to_tc_map {
            let mut m = vec![0u8; NUM_DSCP];
            for (d, tc) in fields {
                let canon = !d.is_empty()
                    && d.bytes().all(|b| b.is_ascii_digit())
                    && (d.len() == 1 || !d.starts_with('0'));
                let dscp: usize = d
                    .parse()
                    .ok()
                    .filter(|n| canon && *n < NUM_DSCP)
                    .ok_or_else(|| {
                        ConfigError::new("DSCP_TO_TC_MAP", name, d, "DSCP must be 0..63")
                    })?;
                m[dscp] = num("DSCP_TO_TC_MAP", name, d, tc, 0u8, (NUM_QUEUES - 1) as u8)?;
            }
            maps.insert(name.clone(), m);
        }
        maps.entry(DEFAULT_DSCP_MAP.into())
            .or_insert_with(default_dscp_map);

        // PORT
        let mut ports: BTreeMap<u32, PortConfig> = BTreeMap::new();
        for (name, p) in &self.port {
            let index = naming::parse_ethernet(name).ok_or_else(|| {
                ConfigError::new(
                    "PORT",
                    name,
                    "",
                    "name must be Ethernet<4*(k-1)>, e.g. Ethernet0",
                )
            })?;
            let alias = p.alias.clone().unwrap_or_else(|| naming::alias_name(index));
            if let Some(other) = ports.values().find(|o| o.alias == alias) {
                return Err(ConfigError::new(
                    "PORT",
                    name,
                    "alias",
                    format!("alias {alias:?} already used by {}", other.name),
                ));
            }
            let speed_mbps = match p.speed.as_deref() {
                None => DEFAULT_SPEED_MBPS,
                Some(v) => num("PORT", name, "speed", v, 1u64, 1_000_000)?,
            };
            let mtu = match p.mtu.as_deref() {
                None => DEFAULT_MTU,
                Some(v) => num("PORT", name, "mtu", v, 576u32, MAX_MTU).map_err(|mut e| {
                    e.message.push_str(" (XDP on veth supports MTU up to 3498)");
                    e
                })?,
            };
            let admin_up = match p.admin_status.as_deref() {
                None | Some("up") => true,
                Some("down") => false,
                Some(o) => {
                    return Err(ConfigError::new(
                        "PORT",
                        name,
                        "admin_status",
                        format!("expected up or down, got {o:?}"),
                    ));
                }
            };
            let queues = (0..NUM_QUEUES)
                .map(|q| QueueConfig {
                    queue: q as u8,
                    scheduler: None,
                    kind: if q == DEFAULT_STRICT_QUEUE {
                        SchedType::Strict
                    } else {
                        SchedType::Dwrr
                    },
                    weight: 1,
                    max_bytes: DEFAULT_QUEUE_MAX_BYTES,
                    wred_profile: None,
                    wred: None,
                    buffer: QueueBuffer {
                        lossless: false,
                        profile: None,
                        size: 0,
                        threshold: qos::BufferThreshold::Dynamic(0),
                    },
                })
                .collect();
            let (pfc_enable, pfc_pg_map, prio_to_pg, pfc_quanta) = qos::port_defaults();
            ports.insert(
                index,
                PortConfig {
                    name: name.clone(),
                    alias,
                    index,
                    speed_mbps,
                    mtu,
                    admin_up,
                    addresses: vec![],
                    dscp_tc_map: DEFAULT_DSCP_MAP.into(),
                    dscp_to_tc: default_dscp_map(),
                    queues,
                    pfc_enable,
                    pfc_pg_map,
                    prio_to_pg,
                    pfc_quanta,
                    pgs: vec![],
                    pfcwd: PfcWdConfig::default(),
                },
            );
        }
        let by_name = |ports: &mut BTreeMap<u32, PortConfig>, n: &str| -> Option<u32> {
            let i = naming::parse_ethernet(n)?;
            ports.contains_key(&i).then_some(i)
        };

        // INTERFACE
        for key in self.interface.keys() {
            let Some((port, cidr)) = key.split_once('|') else {
                if by_name(&mut ports, key).is_none() {
                    return Err(ConfigError::new("INTERFACE", key, "", "unknown port"));
                }
                continue;
            };
            let i = by_name(&mut ports, port).ok_or_else(|| {
                ConfigError::new("INTERFACE", key, "", format!("unknown port {port:?}"))
            })?;
            if parse_cidr(cidr).is_none() {
                return Err(ConfigError::new(
                    "INTERFACE",
                    key,
                    "",
                    format!("invalid IPv4 CIDR {cidr:?}"),
                ));
            }
            let p = ports.get_mut(&i).expect("port exists");
            if p.addresses.iter().any(|a| a == cidr) {
                return Err(ConfigError::new("INTERFACE", key, "", "duplicate address"));
            }
            p.addresses.push(cidr.to_string());
        }

        // PORT_QOS_MAP
        for (port, e) in &self.port_qos_map {
            let i = by_name(&mut ports, port)
                .ok_or_else(|| ConfigError::new("PORT_QOS_MAP", port, "", "unknown port"))?;
            if let Some(mname) = &e.dscp_to_tc_map {
                let m = maps.get(mname).ok_or_else(|| {
                    ConfigError::new(
                        "PORT_QOS_MAP",
                        port,
                        "dscp_to_tc_map",
                        format!("unknown DSCP_TO_TC_MAP {mname:?}"),
                    )
                })?;
                let p = ports.get_mut(&i).expect("port exists");
                p.dscp_tc_map = mname.clone();
                p.dscp_to_tc = m.clone();
            }
        }
        for p in ports.values_mut() {
            if p.dscp_tc_map == DEFAULT_DSCP_MAP {
                p.dscp_to_tc = maps[DEFAULT_DSCP_MAP].clone();
            }
        }

        // QUEUE
        for (key, e) in &self.queue {
            let (port, q) = key.split_once('|').ok_or_else(|| {
                ConfigError::new(
                    "QUEUE",
                    key,
                    "",
                    "key must be <port>|<queue>, e.g. Ethernet0|3",
                )
            })?;
            let i = by_name(&mut ports, port).ok_or_else(|| {
                ConfigError::new("QUEUE", key, "", format!("unknown port {port:?}"))
            })?;
            let qi = num("QUEUE", key, "", q, 0usize, NUM_QUEUES - 1)
                .map_err(|_| ConfigError::new("QUEUE", key, "", "queue must be 0..7"))?;
            let qc = &mut ports.get_mut(&i).expect("port exists").queues[qi];
            if let Some(s) = &e.scheduler {
                let sc = scheds.get(s).ok_or_else(|| {
                    ConfigError::new(
                        "QUEUE",
                        key,
                        "scheduler",
                        format!("unknown SCHEDULER {s:?}"),
                    )
                })?;
                qc.scheduler = Some(s.clone());
                qc.kind = sc.kind;
                qc.weight = sc.weight;
            }
            if let Some(w) = &e.wred_profile {
                let wc = wreds.get(w).ok_or_else(|| {
                    ConfigError::new(
                        "QUEUE",
                        key,
                        "wred_profile",
                        format!("unknown WRED_PROFILE {w:?}"),
                    )
                })?;
                qc.wred_profile = Some(w.clone());
                qc.wred = Some(wc.clone());
            }
            if let Some(m) = &e.max_bytes {
                qc.max_bytes = num("QUEUE", key, "max_bytes", m, 1u64, u64::MAX)?;
            }
        }

        // Buffers, PFC, watchdog (P3)
        let q = qos::resolve(self, &mut ports, &scale_profile, scale_real_mbps)?;

        // ECMP
        let mut ecmp = EcmpConfig {
            hash_seed: 0,
            hash_fields: HASH_FIELDS.iter().map(|s| s.to_string()).collect(),
        };
        for (k, e) in &self.ecmp {
            if k != "global" {
                return Err(ConfigError::new(
                    "ECMP",
                    k,
                    "",
                    "only key \"global\" is allowed",
                ));
            }
            if let Some(s) = &e.hash_seed {
                ecmp.hash_seed = num("ECMP", k, "hash_seed", s, 0u32, u32::MAX)?;
            }
            if let Some(f) = &e.hash_fields {
                let mut fields: Vec<String> = Vec::new();
                for part in f.split(',') {
                    if !HASH_FIELDS.contains(&part) {
                        return Err(ConfigError::new(
                            "ECMP",
                            k,
                            "hash_fields",
                            format!("unknown field {part:?}, allowed: {}", HASH_FIELDS.join(",")),
                        ));
                    }
                    if fields.iter().any(|x| x == part) {
                        return Err(ConfigError::new(
                            "ECMP",
                            k,
                            "hash_fields",
                            format!("duplicate field {part:?}"),
                        ));
                    }
                    fields.push(part.into());
                }
                ecmp.hash_fields = fields;
            }
        }

        Ok(EffectiveConfig {
            hostname,
            scale_profile,
            scale_real_mbps,
            ports: ports.into_values().collect(),
            dscp_tc_maps: maps,
            schedulers: scheds.into_values().collect(),
            wred_profiles: wreds.into_values().collect(),
            ecmp,
            buffer_pools: q.pools,
            buffer_profiles: q.profiles,
            pfc_pg_maps: q.pg_maps,
            buffer_configured: q.buffer_configured,
        })
    }
}
