// SPDX-License-Identifier: Apache-2.0
//! Control protocol on `/run/mira/swd.sock`: one JSON object per line, request then response.
//! Field names are stable: lab checks and the exporter depend on them.

use crate::ConfigDb;
use serde::{Deserialize, Serialize};

/// Default control socket path.
pub const SOCKET_PATH: &str = "/run/mira/swd.sock";

// ConfigDb grew with P3 tables; the variants are short-lived messages, so keep the wire types unboxed.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    GetConfig,
    /// Validate the whole config, then switch the data path to it atomically.
    ApplyConfig {
        config: ConfigDb,
    },
    GetCounters,
    /// All ports, or only `port` (`EthernetN`).
    ClearCounters {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<String>,
    },
    GetFib,
    GetState,
    /// Shared-buffer, PFC and watchdog counters (P3). Separate from `get_counters`, whose shape is unchanged.
    GetQosCounters,
    /// Reset the resettable watermarks (`watermark_bytes`, `headroom_watermark_bytes`); the persistent `peak_*`
    /// fields are never reset. All ports, or only `port`. Answered with `cleared`.
    ClearWatermarks {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<String>,
    },
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Config { config: ConfigDb },
    Applied,
    Counters { counters: Counters },
    Cleared,
    Fib { fib: Fib },
    State { state: State },
    QosCounters { qos: QosCounters },
    Error { message: String },
}

/// Encode as one line (no trailing newline).
pub fn encode<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("control types serialize")
}

/// Decode one line.
pub fn decode<'a, T: Deserialize<'a>>(line: &'a str) -> Result<T, String> {
    serde_json::from_str(line.trim()).map_err(|e| format!("bad control message: {e}"))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counters {
    pub ports: Vec<PortCounters>,
}

/// Drops that happen before queueing, by reason.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortDrops {
    #[serde(default)]
    pub parse_error: u64,
    #[serde(default)]
    pub no_route: u64,
    #[serde(default)]
    pub neigh_miss: u64,
    #[serde(default)]
    pub ttl_expired: u64,
    #[serde(default)]
    pub tx_error: u64,
    /// No free TX frame on the egress port (frame pool exhausted).
    #[serde(default)]
    pub tx_full: u64,
    /// Egress interface is not a swd port.
    #[serde(default)]
    pub no_port: u64,
    /// Route points back out of the ingress port.
    #[serde(default)]
    pub hairpin: u64,
    /// Destination is a local address (never forwarded).
    #[serde(default)]
    pub local_dst: u64,
    /// Frame larger than the egress port MTU.
    #[serde(default)]
    pub egress_mtu: u64,
    /// Ingress or egress port is administratively down.
    #[serde(default)]
    pub admin_down: u64,
}

impl PortDrops {
    /// Sum over all reasons.
    pub fn total(&self) -> u64 {
        self.parse_error
            + self.no_route
            + self.neigh_miss
            + self.ttl_expired
            + self.tx_error
            + self.tx_full
            + self.no_port
            + self.hairpin
            + self.local_dst
            + self.egress_mtu
            + self.admin_down
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortCounters {
    /// `EthernetN`.
    pub port: String,
    pub rx_packets: u64,
    pub rx_bytes: u64,
    pub tx_packets: u64,
    pub tx_bytes: u64,
    #[serde(default)]
    pub drops: PortDrops,
    /// Egress queues 0..7.
    pub queues: Vec<QueueCounters>,
}

/// Drops at enqueue, by reason.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueDrops {
    /// Queue full (`max_bytes`).
    #[serde(default)]
    pub tail: u64,
    /// Dropped by a WRED profile.
    #[serde(default)]
    pub wred: u64,
}

impl QueueDrops {
    pub fn total(&self) -> u64 {
        self.tail + self.wred
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueCounters {
    pub queue: u8,
    pub tx_packets: u64,
    pub tx_bytes: u64,
    #[serde(default)]
    pub drops: QueueDrops,
    pub ecn_marked: u64,
    /// Instantaneous depth.
    pub depth_bytes: u64,
}

/// Shared-buffer, PFC and watchdog state of the switch. Field names are stable (lab checks use them via `--json`).
///
/// Watermarks: `watermark_bytes` is the maximum since the last `clear_watermarks` (SONiC "watermark");
/// `peak_bytes` is the maximum since swd started (SONiC "persistent watermark").
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QosCounters {
    pub ports: Vec<PortQos>,
    pub pools: Vec<PoolCounters>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortQos {
    /// `EthernetN`.
    pub port: String,
    /// Ingress PGs 0..7.
    #[serde(default)]
    pub pgs: Vec<PgCounters>,
    /// Egress queues 0..7.
    #[serde(default)]
    pub queues: Vec<QueueQosCounters>,
    /// PFC priorities 0..7.
    #[serde(default)]
    pub priorities: Vec<PrioCounters>,
    /// One entry per watchdog-watched queue (empty when the watchdog is off).
    #[serde(default)]
    pub pfcwd: Vec<PfcwdCounters>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PgCounters {
    pub pg: u8,
    /// Reserved (profile `size`) bytes in use.
    pub reserved_bytes: u64,
    /// Shared-pool bytes in use.
    pub shared_bytes: u64,
    /// Headroom bytes in use (after XOFF).
    pub headroom_bytes: u64,
    /// Max of reserved + shared + headroom since the last clear.
    pub watermark_bytes: u64,
    /// Max headroom since the last clear.
    pub headroom_watermark_bytes: u64,
    /// Persistent max of reserved + shared + headroom.
    pub peak_bytes: u64,
    /// Persistent max headroom.
    pub headroom_peak_bytes: u64,
    /// PG is in XOFF now.
    pub xoff: bool,
    /// Lossless drops: shared threshold reached and headroom exhausted.
    pub headroom_overflow: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueQosCounters {
    pub queue: u8,
    pub reserved_bytes: u64,
    pub shared_bytes: u64,
    /// Max queue bytes since the last clear.
    pub watermark_bytes: u64,
    /// Persistent max queue bytes.
    pub peak_bytes: u64,
    /// Queue is held by a received PFC pause now.
    pub pfc_paused: bool,
    /// Lifetime MMU drops at the dynamic/static threshold.
    #[serde(default)]
    pub drops_threshold: u64,
    /// Lifetime MMU drops at the `max_bytes` cap.
    #[serde(default)]
    pub drops_cap: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrioCounters {
    pub priority: u8,
    /// PFC frames sent that pause this priority.
    pub pfc_tx_xoff: u64,
    /// PFC frames sent that resume this priority (quanta 0).
    pub pfc_tx_xon: u64,
    /// PFC frames received that pause this priority.
    pub pfc_rx: u64,
    /// Accumulated time the egress queue of this priority was paused, microseconds of sim time.
    pub pause_duration_us: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WdState {
    #[default]
    Operational,
    Stormed,
}

impl WdState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Operational => "operational",
            Self::Stormed => "stormed",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PfcwdCounters {
    pub queue: u8,
    pub state: WdState,
    /// Storms detected.
    pub storms: u64,
    /// Storms restored.
    pub restorations: u64,
    /// Frames dropped by the `drop` action.
    pub drop_pkts: u64,
    pub drop_bytes: u64,
    /// Configured storm action (`drop` or `forward`): what the watchdog does while `state` is `stormed`.
    #[serde(default)]
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolCounters {
    pub name: String,
    pub kind: crate::PoolKind,
    pub size_bytes: u64,
    pub used_bytes: u64,
    /// Max used since the last clear.
    pub watermark_bytes: u64,
    /// Persistent max used.
    pub peak_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fib {
    pub routes: Vec<Route>,
    pub neighbors: Vec<Neighbor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    /// `10.0.2.0/24`.
    pub prefix: String,
    /// `connected`, `static`, `kernel`, `bgp`, ...
    pub proto: String,
    /// More than one entry means ECMP.
    pub next_hops: Vec<NextHop>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextHop {
    /// Gateway, absent for connected routes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// `EthernetN`.
    pub port: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Neighbor {
    pub ip: String,
    /// `aa:bb:cc:dd:ee:ff`.
    pub mac: String,
    /// `EthernetN`.
    pub port: String,
    /// `reachable`, `stale`, `failed`, ...
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub version: String,
    pub uptime_secs: u64,
    pub ports: Vec<PortState>,
    /// Counts neighbour lookups that missed (also in the port drop counters).
    #[serde(default)]
    pub neigh_miss_total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortState {
    pub port: String,
    pub oper_up: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_wire_format() {
        assert_eq!(encode(&Request::GetConfig), r#"{"cmd":"get_config"}"#);
        assert_eq!(
            encode(&Request::ClearCounters { port: None }),
            r#"{"cmd":"clear_counters"}"#
        );
        let r: Request = decode(r#"{"cmd":"clear_counters","port":"Ethernet4"}"#).unwrap();
        assert_eq!(
            r,
            Request::ClearCounters {
                port: Some("Ethernet4".into())
            }
        );
        let r: Request =
            decode(r#"{"cmd":"apply_config","config":{"PORT":{"Ethernet0":{"mtu":"1500"}}}}"#)
                .unwrap();
        assert!(matches!(r, Request::ApplyConfig { .. }));
        assert!(decode::<Request>(r#"{"cmd":"nope"}"#).is_err());
        assert_eq!(
            encode(&Request::GetQosCounters),
            r#"{"cmd":"get_qos_counters"}"#
        );
        assert_eq!(
            encode(&Request::ClearWatermarks { port: None }),
            r#"{"cmd":"clear_watermarks"}"#
        );
        let r: Request = decode(r#"{"cmd":"clear_watermarks","port":"Ethernet0"}"#).unwrap();
        assert_eq!(
            r,
            Request::ClearWatermarks {
                port: Some("Ethernet0".into())
            }
        );
    }

    #[test]
    fn qos_counters_wire_format() {
        let q = QosCounters {
            ports: vec![PortQos {
                port: "Ethernet0".into(),
                pgs: vec![PgCounters {
                    pg: 3,
                    headroom_overflow: 2,
                    ..Default::default()
                }],
                pfcwd: vec![PfcwdCounters {
                    queue: 3,
                    state: WdState::Stormed,
                    ..Default::default()
                }],
                ..Default::default()
            }],
            pools: vec![PoolCounters {
                name: "ingress_lossless_pool".into(),
                kind: crate::PoolKind::Ingress,
                size_bytes: 1,
                used_bytes: 0,
                watermark_bytes: 0,
                peak_bytes: 0,
            }],
        };
        let r = Response::QosCounters { qos: q };
        let s = encode(&r);
        assert!(s.starts_with(
            r#"{"type":"qos_counters","qos":{"ports":[{"port":"Ethernet0","pgs":[{"pg":3,"#
        ));
        assert!(s.contains(r#""headroom_overflow":2"#));
        assert!(s.contains(r#""state":"stormed""#));
        assert!(s.contains(r#""kind":"ingress""#));
        assert_eq!(decode::<Response>(&s).unwrap(), r);
    }

    #[test]
    fn response_roundtrip() {
        let c = Counters {
            ports: vec![PortCounters {
                port: "Ethernet0".into(),
                queues: vec![QueueCounters {
                    queue: 3,
                    tx_packets: 5,
                    ecn_marked: 2,
                    ..Default::default()
                }],
                ..Default::default()
            }],
        };
        for r in [
            Response::Applied,
            Response::Cleared,
            Response::Error {
                message: "bad".into(),
            },
            Response::Counters { counters: c },
            Response::Fib {
                fib: Fib::default(),
            },
            Response::State {
                state: State {
                    version: "x".into(),
                    uptime_secs: 1,
                    ports: vec![],
                    neigh_miss_total: 0,
                },
            },
        ] {
            let s = encode(&r);
            assert!(!s.contains('\n'));
            assert_eq!(decode::<Response>(&s).unwrap(), r);
        }
        assert_eq!(encode(&Response::Applied), r#"{"type":"applied"}"#);
    }
}
