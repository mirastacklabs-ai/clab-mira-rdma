// SPDX-License-Identifier: Apache-2.0
//! Control protocol on `/run/mira/swd.sock`: one JSON object per line, request then response.
//! Field names are stable: lab checks and the exporter depend on them.

use crate::ConfigDb;
use serde::{Deserialize, Serialize};

/// Default control socket path.
pub const SOCKET_PATH: &str = "/run/mira/swd.sock";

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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Config { config: ConfigDb },
    Applied,
    Counters { counters: Counters },
    Cleared,
    Fib { fib: Fib },
    State { state: State },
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
