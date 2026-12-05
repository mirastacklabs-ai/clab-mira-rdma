// SPDX-License-Identifier: Apache-2.0
//! Raw CONFIG_DB tables: SONiC-style string values, `|`-joined keys. Use [`ConfigDb::validate`]
//! to turn them into an [`crate::EffectiveConfig`].

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

type Table<T> = BTreeMap<String, T>;

fn is_empty<T>(t: &Table<T>) -> bool {
    t.is_empty()
}

/// Whole `config_db.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigDb {
    #[serde(rename = "DEVICE_METADATA", default, skip_serializing_if = "is_empty")]
    pub device_metadata: Table<DeviceMetadata>,
    #[serde(rename = "PORT", default, skip_serializing_if = "is_empty")]
    pub port: Table<PortEntry>,
    /// Key `Ethernet0|10.0.1.254/24` (fields empty), or plain `Ethernet0` (SONiC-style, ignored).
    #[serde(rename = "INTERFACE", default, skip_serializing_if = "is_empty")]
    pub interface: Table<Table<String>>,
    /// Key = map name; fields `"0".."63"` -> `"0".."7"`.
    #[serde(rename = "DSCP_TO_TC_MAP", default, skip_serializing_if = "is_empty")]
    pub dscp_to_tc_map: Table<Table<String>>,
    #[serde(rename = "PORT_QOS_MAP", default, skip_serializing_if = "is_empty")]
    pub port_qos_map: Table<PortQosMap>,
    #[serde(rename = "SCHEDULER", default, skip_serializing_if = "is_empty")]
    pub scheduler: Table<SchedulerEntry>,
    /// Key `Ethernet0|3`.
    #[serde(rename = "QUEUE", default, skip_serializing_if = "is_empty")]
    pub queue: Table<QueueEntry>,
    #[serde(rename = "WRED_PROFILE", default, skip_serializing_if = "is_empty")]
    pub wred_profile: Table<WredProfileEntry>,
    #[serde(rename = "ECMP", default, skip_serializing_if = "is_empty")]
    pub ecmp: Table<EcmpEntry>,
    /// Key = pool name (`ingress_lossless_pool`, `egress_lossy_pool`, `egress_lossless_pool` when absent).
    #[serde(rename = "BUFFER_POOL", default, skip_serializing_if = "is_empty")]
    pub buffer_pool: Table<BufferPoolEntry>,
    #[serde(rename = "BUFFER_PROFILE", default, skip_serializing_if = "is_empty")]
    pub buffer_profile: Table<BufferProfileEntry>,
    /// Key `Ethernet0|3-4` (port list `Ethernet0,Ethernet4` and PG range `3-4` allowed).
    #[serde(rename = "BUFFER_PG", default, skip_serializing_if = "is_empty")]
    pub buffer_pg: Table<BufferAssignEntry>,
    /// Key `Ethernet0|0-2` (same key syntax as `BUFFER_PG`).
    #[serde(rename = "BUFFER_QUEUE", default, skip_serializing_if = "is_empty")]
    pub buffer_queue: Table<BufferAssignEntry>,
    /// Key = map name; fields `"0".."7"` (priority) -> `"0".."7"` (PG).
    #[serde(
        rename = "PFC_PRIORITY_TO_PRIORITY_GROUP_MAP",
        default,
        skip_serializing_if = "is_empty"
    )]
    pub pfc_priority_to_priority_group_map: Table<Table<String>>,
    /// Key `GLOBAL` or a port name. An entry enables the watchdog (unless `status` is `disabled`).
    #[serde(rename = "PFC_WD", default, skip_serializing_if = "is_empty")]
    pub pfc_wd: Table<PfcWdEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_profile: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    /// Sim speed in Mb/s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtu: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_status: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortQosMap {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dscp_to_tc_map: Option<String>,
    /// Comma-joined lossless priorities, e.g. `3,4`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pfc_enable: Option<String>,
    /// Name of a `PFC_PRIORITY_TO_PRIORITY_GROUP_MAP` (default: identity).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pfc_to_pg_map: Option<String>,
    /// Quanta sent with a PFC XOFF (1..=65535, default 65535).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pfc_quanta: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BufferPoolEntry {
    /// `ingress` or `egress`. An egress pool named `egress_lossless_pool` is the lossless egress pool (D37).
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// SONiC `dynamic` or `static`; accepted for compatibility, thresholds come from the `BUFFER_PROFILE`s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Sim bytes. Default: derived from the scale profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BufferProfileEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    /// Reserved bytes per PG or queue (outside the pool).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// `-7..=3`, `alpha = 2^dynamic_th`. Exclusive with `static_th`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_th: Option<String>,
    /// Fixed shared bytes. Exclusive with `dynamic_th`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub static_th: Option<String>,
    /// Headroom bytes (ingress lossless PGs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xoff: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xon_offset: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BufferAssignEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PfcWdEntry {
    /// `enabled` (default) or `disabled` (a port entry that overrides `GLOBAL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Milliseconds (default 200).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detection_time: Option<String>,
    /// Milliseconds (default 200).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restoration_time: Option<String>,
    /// `drop` (default) or `forward`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerEntry {
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduler: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wred_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WredProfileEntry {
    /// `ecn_all` or `ecn_none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ecn: Option<String>,
    /// `true` / `false`: drop non-ECT packets between min and max.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wred: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_bytes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<String>,
    /// Percent, 0..=100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_prob: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EcmpEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash_seed: Option<String>,
    /// Comma-joined subset of `src_ip,dst_ip,proto,src_port,dst_port`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash_fields: Option<String>,
}

impl ConfigDb {
    /// Parse `config_db.json` text (syntax and unknown tables/fields only; see [`ConfigDb::validate`]).
    pub fn from_json_str(s: &str) -> Result<Self, crate::ConfigError> {
        serde_json::from_str(s).map_err(|e| crate::ConfigError::parse(e.to_string()))
    }

    /// Pretty JSON with a trailing newline.
    pub fn to_json_string(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("ConfigDb serializes");
        s.push('\n');
        s
    }
}
