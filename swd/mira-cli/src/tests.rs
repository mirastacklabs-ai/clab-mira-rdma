// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::client::fake::FakeClient;
use std::time::Duration;
use swd_config::ConfigDb;
use swd_config::control::{
    Counters, Fib, Neighbor, NextHop, PortCounters, PortState, QueueCounters, QueueDrops, Request,
    Route,
};

const CFG: &str = r#"{
  "DEVICE_METADATA": {"localhost": {"hostname": "leaf1", "scale_profile": "400G"}},
  "PORT": {"Ethernet0": {"mtu": "3000"}, "Ethernet4": {"speed": "500"}},
  "INTERFACE": {"Ethernet0|10.0.1.254/24": {}},
  "SCHEDULER": {"scheduler.0": {"type": "DWRR", "weight": "70"}},
  "QUEUE": {"Ethernet0|3": {"scheduler": "scheduler.0", "wred_profile": "ROCE"}},
  "WRED_PROFILE": {"ROCE": {"ecn": "ecn_all", "min_bytes": "1000", "max_bytes": "5000", "max_prob": "20"}}
}"#;

fn no_sleep(_: Duration) {}

fn fake() -> FakeClient {
    let mut f = FakeClient::new(ConfigDb::from_json_str(CFG).unwrap());
    f.state.ports = vec![
        PortState {
            port: "Ethernet0".into(),
            oper_up: true,
        },
        PortState {
            port: "Ethernet4".into(),
            oper_up: false,
        },
    ];
    f
}

fn exec(f: &mut FakeClient, line: &str) -> (Result<(), CliError>, String) {
    let dir = std::env::temp_dir().join(format!("mira-cli-test-{}", std::process::id()));
    exec_in(f, line, dir.join("config_db.json"))
}

fn exec_in(
    f: &mut FakeClient,
    line: &str,
    config_path: std::path::PathBuf,
) -> (Result<(), CliError>, String) {
    let mut out = Vec::new();
    let r = {
        let mut ctx = Ctx {
            client: f,
            config_path,
            out: &mut out,
            sleep: no_sleep,
        };
        let toks: Vec<String> = line.split_whitespace().map(String::from).collect();
        run(&mut ctx, &toks)
    };
    (r, String::from_utf8(out).unwrap())
}

fn ok(f: &mut FakeClient, line: &str) -> String {
    let (r, out) = exec(f, line);
    r.unwrap_or_else(|e| panic!("{line}: {e:?}"));
    out
}

fn err(f: &mut FakeClient, line: &str) -> CliError {
    exec(f, line).0.unwrap_err()
}

fn eff(f: &FakeClient) -> swd_config::EffectiveConfig {
    f.config.validate().unwrap()
}

fn ctr(bytes: u64) -> Counters {
    Counters {
        ports: vec![PortCounters {
            port: "Ethernet0".into(),
            tx_packets: 10,
            tx_bytes: bytes,
            rx_bytes: bytes,
            queues: vec![
                QueueCounters {
                    queue: 0,
                    ..Default::default()
                },
                QueueCounters {
                    queue: 3,
                    tx_packets: 7,
                    tx_bytes: bytes,
                    drops: QueueDrops { tail: 2, wred: 1 },
                    ecn_marked: 4,
                    depth_bytes: 1500,
                },
            ],
            ..Default::default()
        }],
    }
}

#[test]
fn dscp_tc_edit_keeps_defaults() {
    let mut f = fake();
    ok(&mut f, "config qos dscp-tc 46 5");
    let e = eff(&f);
    let m = &e.port("Ethernet0").unwrap().dscp_to_tc;
    assert_eq!((m[46], m[26], m[48], m[0]), (5, 3, 6, 0));
    assert!(matches!(
        err(&mut f, "config qos dscp-tc 64 1"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config qos dscp-tc 1 8"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config qos dscp-tc 1"),
        CliError::Usage(_)
    ));
}

#[test]
fn scheduler_edits() {
    let mut f = fake();
    // profile name edits in place
    ok(&mut f, "config scheduler scheduler.0 --weight 30");
    assert_eq!(eff(&f).port("Ethernet0").unwrap().queues[3].weight, 30);
    // bare queue: all ports, unspecified flags keep the current value
    ok(&mut f, "config scheduler 0 --weight 30");
    for p in ["Ethernet0", "Ethernet4"] {
        let e = eff(&f);
        let q = &e.port(p).unwrap().queues[0];
        assert_eq!((q.weight, q.kind), (30, swd_config::SchedType::Dwrr), "{p}");
    }
    assert_eq!(
        eff(&f).port("Ethernet4").unwrap().queues[3].weight,
        1,
        "other queues untouched"
    );
    // port|queue with the eth alias
    ok(&mut f, "config scheduler eth2|5 --type strict");
    let e = eff(&f);
    let q = &e.port("Ethernet4").unwrap().queues[5];
    assert_eq!(q.kind, swd_config::SchedType::Strict);
    assert_eq!(
        eff(&f).port("Ethernet0").unwrap().queues[5].kind,
        swd_config::SchedType::Dwrr
    );
    assert!(matches!(
        err(&mut f, "config scheduler 0"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config scheduler 9 --weight 1"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config scheduler 0 --type wfq"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config scheduler 0 --weight 0"),
        CliError::Failed(_)
    ));
}

#[test]
fn wred_and_queue_edits() {
    let mut f = fake();
    ok(
        &mut f,
        "config wred ROCE --min 2000 --max 8000 --prob 50 --ecn off --wred on",
    );
    let w = eff(&f)
        .wred_profiles
        .into_iter()
        .find(|w| w.name == "ROCE")
        .unwrap();
    assert_eq!(
        (w.min_bytes, w.max_bytes, w.max_prob, w.ecn, w.wred),
        (2000, 8000, 50, false, true)
    );
    // new profile needs min and max: error names the field, config unchanged
    let e = err(&mut f, "config wred NEW --prob 5");
    assert!(
        matches!(&e, CliError::Failed(m) if m.contains("WRED_PROFILE[NEW].min_bytes")),
        "{e:?}"
    );
    assert!(!f.config.wred_profile.contains_key("NEW"));
    ok(&mut f, "config wred NEW --min 1 --max 2");
    ok(&mut f, "config queue 4 --wred-profile NEW --max-bytes 9000");
    for p in ["Ethernet0", "Ethernet4"] {
        let e = eff(&f);
        let q = &e.port(p).unwrap().queues[4];
        assert_eq!(
            (q.wred_profile.as_deref(), q.max_bytes),
            (Some("NEW"), 9000)
        );
    }
    ok(&mut f, "config queue Ethernet0|3 --wred-profile none");
    assert!(
        eff(&f).port("Ethernet0").unwrap().queues[3]
            .wred_profile
            .is_none()
    );
    assert!(matches!(
        err(&mut f, "config queue 4 --wred-profile missing"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config wred ROCE --ecn maybe"),
        CliError::Failed(_)
    ));
}

#[test]
fn interface_ip() {
    let mut f = fake();
    ok(&mut f, "config interface ip add eth2 10.0.2.254/24");
    assert_eq!(
        eff(&f).port("Ethernet4").unwrap().addresses,
        vec!["10.0.2.254/24"]
    );
    // Idempotent: adding twice is a no-op.
    ok(&mut f, "config interface ip add Ethernet4 10.0.2.254/24");
    assert_eq!(eff(&f).port("Ethernet4").unwrap().addresses.len(), 1);
    assert!(matches!(
        err(&mut f, "config interface ip add Ethernet4 10.0.2.254"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config interface ip add Ethernet8 10.0.3.1/24"),
        CliError::Failed(_)
    ));
    ok(&mut f, "config interface ip remove Ethernet4 10.0.2.254/24");
    assert!(eff(&f).port("Ethernet4").unwrap().addresses.is_empty());
    ok(&mut f, "config interface ip remove Ethernet4 10.0.2.254/24"); // idempotent
}

#[test]
fn edits_apply_the_full_config_once() {
    let mut f = fake();
    ok(&mut f, "config qos dscp-tc 10 2");
    let applies = f
        .requests
        .iter()
        .filter(|r| matches!(r, Request::ApplyConfig { .. }))
        .count();
    assert_eq!(applies, 1);
    // edits do not write the file
    assert!(
        !std::env::temp_dir()
            .join(format!("mira-cli-test-{}", std::process::id()))
            .join("config_db.json")
            .exists()
    );
}

#[test]
fn reload_and_save() {
    let dir = std::env::temp_dir().join(format!("mira-cli-rs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let good = dir.join("good.json");
    std::fs::write(&good, r#"{"PORT":{"Ethernet0":{"speed":"250"}}}"#).unwrap();
    let bad = dir.join("bad.json");
    std::fs::write(&bad, r#"{"PORT":{"Ethernet0":{"speed":"x"}}}"#).unwrap();
    let mut f = fake();
    let (r, out) = exec(&mut f, &format!("config reload {}", good.display()));
    r.unwrap();
    assert!(out.starts_with("Applied "));
    assert_eq!(eff(&f).ports.len(), 1);
    let before = f.config.clone();
    let (r, _) = exec(&mut f, &format!("config reload {}", bad.display()));
    assert!(matches!(r, Err(CliError::Failed(m)) if m.contains("PORT[Ethernet0].speed")));
    assert_eq!(f.config, before);
    assert!(matches!(
        exec(&mut f, "config reload /nonexistent/x.json").0,
        Err(CliError::Failed(_))
    ));

    // default path = ctx.config_path
    let (r, _) = exec_in(&mut f, "config reload", good.clone());
    r.unwrap();
    let saved = dir.join("etc").join("config_db.json");
    let mut f = fake();
    ok_in(&mut f, "config save", saved.clone());
    assert_eq!(
        ConfigDb::from_json_str(&std::fs::read_to_string(&saved).unwrap()).unwrap(),
        f.config
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

fn ok_in(f: &mut FakeClient, line: &str, p: std::path::PathBuf) {
    exec_in(f, line, p).0.unwrap();
}

#[test]
fn show_interfaces_status() {
    let mut f = fake();
    let out = ok(&mut f, "show interfaces status");
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("Interface"), "{out}");
    assert!(
        lines[2].contains("Ethernet0")
            && lines[2].contains("eth1")
            && lines[2].contains("up")
            && lines[2].contains("400G"),
        "{out}"
    );
    assert!(lines[2].contains("10.0.1.254/24"));
    assert!(
        lines[3].contains("down") && lines[3].contains("500M") && lines[3].contains("200G"),
        "{out}"
    );
    let j: serde_json::Value =
        serde_json::from_str(&ok(&mut f, "show interfaces status --json")).unwrap();
    assert_eq!(j[0]["interface"], "Ethernet0");
    assert_eq!(j[0]["real_speed_mbps"], 400_000.0);
    assert_eq!(j[1]["oper_status"], "down");
    assert_eq!(j[0]["mtu"], 3000);
}

#[test]
fn show_counters_with_rates() {
    let mut f = fake();
    // 12.5 MB in 1 s = 100 Mb/s sim = 40 Gb/s real
    f.counters = vec![ctr(0), ctr(12_500_000)];
    let out = ok(&mut f, "show interfaces counters");
    assert!(
        out.contains("100.00 Mb/s") && out.contains("40.00 Gb/s"),
        "{out}"
    );
    assert!(out.contains("x400"));
    f.counters = vec![ctr(0), ctr(12_500_000)];
    let out = ok(&mut f, "show queue counters Ethernet0");
    let q3 = out
        .lines()
        .find(|l| l.contains("Ethernet0") && l.contains("1500"))
        .unwrap();
    for want in ["12500000", "100.00 Mb/s", "40.00 Gb/s"] {
        assert!(q3.contains(want), "{q3}");
    }
    assert!(
        out.lines()
            .any(|l| l.contains("Ethernet0") && l.split_whitespace().nth(4) == Some("3")),
        "drops total 3: {out}"
    );
    // --interval 0: no rates, one sample
    f.counters = vec![ctr(5)];
    let out = ok(&mut f, "show queue counters eth1 --interval 0");
    assert!(out.contains("N/A"));
    assert!(matches!(
        err(&mut f, "show queue counters Ethernet4x"),
        CliError::Usage(_)
    ));
    assert!(
        matches!(
            err(&mut f, "show queue counters Ethernet4"),
            CliError::Failed(_)
        ),
        "port not in counters"
    );
}

#[test]
fn show_counters_json_is_raw_and_filtered() {
    let mut f = fake();
    f.counters = vec![ctr(100)];
    let j: serde_json::Value =
        serde_json::from_str(&ok(&mut f, "show queue counters Ethernet0 --json")).unwrap();
    assert_eq!(j["ports"][0]["port"], "Ethernet0");
    assert_eq!(j["ports"][0]["queues"][1]["queue"], 3);
    assert_eq!(j["ports"][0]["queues"][1]["ecn_marked"], 4);
    assert_eq!(j["ports"][0]["queues"][1]["drops"]["tail"], 2);
    assert_eq!(j["ports"][0]["queues"][1]["depth_bytes"], 1500);
    // JSON takes a single sample (no sleeping, no second request)
    assert_eq!(
        f.requests
            .iter()
            .filter(|r| matches!(r, Request::GetCounters))
            .count(),
        1
    );
}

#[test]
fn show_qos_scheduler_wred() {
    let mut f = fake();
    let out = ok(&mut f, "show qos map dscp-tc");
    assert!(
        out.contains("DEFAULT")
            && out.contains("26")
            && out
                .lines()
                .any(|l| l.trim().starts_with('6') && l.contains("48")),
        "{out}"
    );
    let j: serde_json::Value =
        serde_json::from_str(&ok(&mut f, "show qos map dscp-tc --json")).unwrap();
    assert_eq!(j["maps"]["DEFAULT"][26], 3);
    assert_eq!(j["ports"][0]["map"], "DEFAULT");

    let out = ok(&mut f, "show scheduler");
    assert!(
        out.contains("scheduler.0") && out.contains("DWRR") && out.contains("70"),
        "{out}"
    );
    let j: serde_json::Value = serde_json::from_str(&ok(&mut f, "show scheduler --json")).unwrap();
    assert_eq!(j["queues"][3]["scheduler"], "scheduler.0");
    assert_eq!(j["queues"][6]["type"], "STRICT");

    let out = ok(&mut f, "show wred");
    assert!(
        out.contains("ROCE")
            && out.contains("ecn_all")
            && out.contains("20%")
            && out.contains("Ethernet0|3"),
        "{out}"
    );
    assert!(out.contains("390.6 KiB"), "1000 B x400 real-eq: {out}");
    let j: serde_json::Value = serde_json::from_str(&ok(&mut f, "show wred --json")).unwrap();
    assert_eq!(j["profiles"][0]["max_bytes"], 5000);
    assert_eq!(j["profiles"][0]["real_max_bytes"], 2_000_000.0);
}

#[test]
fn show_route_arp_version() {
    let mut f = fake();
    f.fib = Fib {
        routes: vec![
            Route {
                prefix: "10.0.1.0/24".into(),
                proto: "connected".into(),
                next_hops: vec![NextHop {
                    via: None,
                    port: "Ethernet0".into(),
                }],
            },
            Route {
                prefix: "10.9.0.0/16".into(),
                proto: "static".into(),
                next_hops: vec![
                    NextHop {
                        via: Some("10.0.1.1".into()),
                        port: "Ethernet0".into(),
                    },
                    NextHop {
                        via: Some("10.0.2.1".into()),
                        port: "Ethernet4".into(),
                    },
                ],
            },
        ],
        neighbors: vec![Neighbor {
            ip: "10.0.1.1".into(),
            mac: "aa:bb:cc:00:00:01".into(),
            port: "Ethernet0".into(),
            state: "reachable".into(),
        }],
    };
    let out = ok(&mut f, "show ip route");
    assert!(
        out.contains("directly connected") && out.contains("10.0.2.1"),
        "{out}"
    );
    let j: serde_json::Value = serde_json::from_str(&ok(&mut f, "show ip route --json")).unwrap();
    assert_eq!(j[1]["next_hops"][1]["via"], "10.0.2.1");
    assert!(j[0]["next_hops"][0].get("via").is_none());
    let out = ok(&mut f, "show arp");
    assert!(out.contains("aa:bb:cc:00:00:01") && out.contains("Total entries: 1"));
    let j: serde_json::Value = serde_json::from_str(&ok(&mut f, "show arp --json")).unwrap();
    assert_eq!(j[0]["state"], "reachable");
    let out = ok(&mut f, "show version");
    assert!(out.contains("0.2.0-test") && out.contains("mira-cli"));
    let j: serde_json::Value = serde_json::from_str(&ok(&mut f, "show version --json")).unwrap();
    assert_eq!(j["mira_swd"], "0.2.0-test");
}

#[test]
fn clear_counters_and_usage() {
    let mut f = fake();
    ok(&mut f, "clear counters");
    assert_eq!(f.cleared, vec![None]);
    assert!(matches!(err(&mut f, "clear"), CliError::Usage(_)));
    assert!(matches!(err(&mut f, "bogus"), CliError::Usage(_)));
    assert!(matches!(err(&mut f, "show"), CliError::Usage(_)));
    assert!(matches!(
        err(&mut f, "show arp --bogus"),
        CliError::Usage(_)
    ));
    assert!(matches!(
        err(&mut f, "show arp --interval"),
        CliError::Usage(_)
    ));
    assert!(ok(&mut f, "--help").contains("usage:"));
}

#[test]
fn daemon_error_is_reported() {
    struct Down;
    impl client::Client for Down {
        fn call(&mut self, _: &Request) -> Result<swd_config::control::Response, String> {
            Err("cannot connect".into())
        }
    }
    let mut out = Vec::new();
    let mut c = Down;
    let mut ctx = Ctx {
        client: &mut c,
        config_path: "x".into(),
        out: &mut out,
        sleep: no_sleep,
    };
    assert_eq!(
        run(&mut ctx, &["show".into(), "arp".into()]),
        Err(CliError::Failed("cannot connect".into()))
    );
}
