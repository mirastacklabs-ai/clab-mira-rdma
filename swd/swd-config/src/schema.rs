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
