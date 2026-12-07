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
    assert_eq!(j["profiles"][0]["derived"], false);
    assert_eq!(j["profiles"][1]["name"], "ROCE_LOSSLESS");
    assert_eq!(j["profiles"][1]["derived"], true);
    assert_eq!(j["profiles"][1]["ecn"], "ecn_all");
    assert_eq!(j["profiles"][1]["max_prob"], 1);
    assert!(out.contains("ROCE_LOSSLESS") && out.contains("derived") && out.contains("configured"));
    // Derived, applied to no queue.
    assert!(eff(&f).ports.iter().all(|p| {
        p.queues
            .iter()
            .all(|q| q.wred_profile.as_deref() != Some("ROCE_LOSSLESS"))
    }));
    // A configured override keeps the derived rest.
    ok(&mut f, "config wred ROCE_LOSSLESS --prob 7");
    let w = eff(&f)
        .wred_profiles
        .into_iter()
        .find(|w| w.name == "ROCE_LOSSLESS")
        .unwrap();
    assert!(w.ecn && !w.wred && w.max_prob == 7 && w.derived && w.min_bytes < w.max_bytes);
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

// ---- P3 commands ----

use swd_config::control::{
    PfcwdCounters, PgCounters, PoolCounters, PortQos, PrioCounters, QosCounters, QueueQosCounters,
    WdState,
};

const CFG_P3: &str = r#"{
  "PORT": {"Ethernet0": {}, "Ethernet4": {"speed": "500"}},
  "PORT_QOS_MAP": {"Ethernet0": {"pfc_enable": "3"}},
  "BUFFER_PROFILE": {"lossless": {"pool": "ingress_lossless_pool", "dynamic_th": "1", "xoff": "20000"}},
  "BUFFER_PG": {"Ethernet0|3": {"profile": "lossless"}},
  "PFC_WD": {"Ethernet0": {"detection_time": "150", "action": "forward"}}
}"#;

fn port_qos(name: &str, k: u64) -> PortQos {
    PortQos {
        port: name.into(),
        pgs: (0..8u8)
            .map(|pg| PgCounters {
                pg,
                watermark_bytes: if pg == 3 { 1000 * k } else { 0 },
                headroom_watermark_bytes: if pg == 3 { 200 * k } else { 0 },
                peak_bytes: if pg == 3 { 3000 * k } else { 0 },
                headroom_peak_bytes: if pg == 3 { 700 * k } else { 0 },
                headroom_overflow: if pg == 3 { 5 } else { 0 },
                xoff: pg == 3,
                ..Default::default()
            })
            .collect(),
        queues: (0..8u8)
            .map(|queue| QueueQosCounters {
                queue,
                watermark_bytes: u64::from(queue) * 10 * k,
                peak_bytes: u64::from(queue) * 100 * k,
                pfc_paused: queue == 3,
                ..Default::default()
            })
            .collect(),
        priorities: (0..8u8)
            .map(|priority| PrioCounters {
                priority,
                pfc_tx_xoff: if priority == 3 { 7 * k } else { 0 },
                pfc_tx_xon: if priority == 3 { 6 * k } else { 0 },
                pfc_rx: if priority == 3 { 4 * k } else { 0 },
                pause_duration_us: if priority == 3 { 1234 * k } else { 0 },
            })
            .collect(),
        pfcwd: vec![PfcwdCounters {
            queue: 3,
            state: WdState::Stormed,
            storms: 2,
            restorations: 1,
            drop_pkts: 9,
            drop_bytes: 9000,
            action: "drop".into(),
        }],
    }
}

fn fake_p3() -> FakeClient {
    let mut f = FakeClient::new(ConfigDb::from_json_str(CFG_P3).unwrap());
    f.qos = QosCounters {
        ports: vec![port_qos("Ethernet0", 1), port_qos("Ethernet4", 2)],
        pools: vec![
            PoolCounters {
                name: "ingress_lossless_pool".into(),
                kind: swd_config::PoolKind::Ingress,
                size_bytes: 83_886,
                used_bytes: 100,
                watermark_bytes: 5000,
                peak_bytes: 9000,
            },
            PoolCounters {
                name: "egress_lossless_pool".into(),
                kind: swd_config::PoolKind::EgressLossless,
                size_bytes: 167_772,
                used_bytes: 7000,
                watermark_bytes: 134_000,
                peak_bytes: 150_000,
            },
        ],
    };
    f
}

fn json_of(f: &mut FakeClient, line: &str) -> serde_json::Value {
    serde_json::from_str(&ok(f, line)).unwrap()
}

#[test]
fn show_pfc_counters() {
    let mut f = fake_p3();
    let t = ok(&mut f, "show pfc counters");
    assert!(t.contains("Port Rx") && t.contains("Port Tx XOFF") && t.contains("Port Tx XON"));
    assert!(t.contains("PFC0") && t.contains("PFC7"));
    let l = t
        .lines()
        .find(|l| l.starts_with("Ethernet0") && l.contains(" 7 "))
        .unwrap();
    assert_eq!(
        l.split_whitespace().collect::<Vec<_>>(),
        ["Ethernet0", "0", "0", "0", "7", "0", "0", "0", "0"]
    );
    assert!(t.contains("1234") && t.contains("2468"));
    let one = ok(&mut f, "show pfc counters eth2");
    assert!(one.contains("Ethernet4") && !one.contains("Ethernet0"));
    let j = json_of(&mut f, "show pfc counters Ethernet0 --json");
    let p = &j["ports"][0]["priorities"][3];
    assert_eq!(j["ports"].as_array().unwrap().len(), 1);
    assert_eq!(
        (
            p["priority"].as_u64(),
            p["pfc_tx_xoff"].as_u64(),
            p["pfc_tx_xon"].as_u64(),
            p["pfc_rx"].as_u64(),
            p["pause_duration_us"].as_u64()
        ),
        (Some(3), Some(7), Some(6), Some(4), Some(1234))
    );
    assert_eq!(j["ports"][0]["priorities"].as_array().unwrap().len(), 8);
    assert!(matches!(
        err(&mut f, "show pfc counters Ethernet8"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "show pfc counters bogus"),
        CliError::Usage(_)
    ));
    assert!(matches!(err(&mut f, "show pfc"), CliError::Usage(_)));
}

#[test]
fn show_priority_group_watermarks() {
    let mut f = fake_p3();
    let t = ok(&mut f, "show priority-group watermark");
    assert!(t.contains("watermark") && t.contains("PG3") && t.contains("Ethernet4"));
    assert!(t.contains("1000") && t.contains("2000"));
    assert!(!t.contains("3000"));
    assert!(t.contains("sim x 400"), "{t}");
    let p = ok(&mut f, "show priority-group persistent-watermark Ethernet0");
    assert!(p.contains("persistent watermark") && p.contains("3000") && !p.contains("Ethernet4"));
    let h = ok(&mut f, "show priority-group watermark headroom");
    assert!(h.contains("headroom") && h.contains("200") && h.contains("400"));
    let hp = ok(
        &mut f,
        "show priority-group persistent-watermark headroom eth1",
    );
    assert!(hp.contains("700") && !hp.contains("Ethernet4"));
    let j = json_of(&mut f, "show priority-group watermark --json");
    assert_eq!(j["scale_factor"], 400.0);
    let g = &j["ports"][0]["priority_groups"][3];
    assert_eq!(g["watermark_bytes"], 1000);
    assert_eq!(g["peak_bytes"], 3000);
    assert_eq!(g["headroom_watermark_bytes"], 200);
    assert_eq!(g["headroom_overflow"], 5);
    assert_eq!(g["xoff"], true);
    assert_eq!(g["real_watermark_bytes"], 400_000.0);
    assert!(matches!(
        err(&mut f, "show priority-group watermark headroom headroom"),
        CliError::Usage(_)
    ));
}

#[test]
fn show_queue_watermarks() {
    let mut f = fake_p3();
    let t = ok(&mut f, "show queue watermark");
    assert!(t.contains("Q0") && t.contains("Q7") && t.contains("70") && t.contains("140"));
    let p = ok(&mut f, "show queue persistent-watermark eth1");
    assert!(p.contains("700") && !p.contains("Ethernet4"));
    let j = json_of(&mut f, "show queue watermark Ethernet4 --json");
    let q = &j["ports"][0]["queues"][3];
    assert_eq!(
        (
            q["watermark_bytes"].as_u64(),
            q["peak_bytes"].as_u64(),
            q["pfc_paused"].as_bool()
        ),
        (Some(60), Some(600), Some(true))
    );
    // The P2 command is untouched.
    assert!(ok(&mut f, "show queue counters").contains("TxPkts"));
}

#[test]
fn show_buffer_pool_and_information() {
    let mut f = fake_p3();
    let t = ok(&mut f, "show buffer pool watermark");
    assert!(
        t.contains("ingress_lossless_pool")
            && t.contains("83886")
            && t.contains("5000")
            && t.contains("9000")
    );
    assert!(t.contains("32.0 MiB"), "real-eq of 83886 B x400: {t}");
    assert!(
        t.contains("egress_lossless_pool") && t.contains("egress_lossless") && t.contains("134000"),
        "{t}"
    );
    let j = json_of(&mut f, "show buffer pool watermark --json");
    let p = &j["pools"][0];
    assert_eq!(
        (
            p["kind"].as_str(),
            p["size_bytes"].as_u64(),
            p["watermark_bytes"].as_u64(),
            p["peak_bytes"].as_u64()
        ),
        (Some("ingress"), Some(83_886), Some(5000), Some(9000))
    );

    let t = ok(&mut f, "show buffer information");
    assert!(
        t.contains("Buffer pools")
            && t.contains("egress_lossy_pool")
            && t.contains("egress_lossless_pool")
            && t.contains("scale profile")
    );
    assert!(t.contains("lossless") && t.contains("dynamic 1") && t.contains("20000"));
    assert!(t.contains("(derived)") || t.contains("Ethernet0"));
    assert!(t.contains("Prio->PG") && t.contains("65535"));
    let j = json_of(&mut f, "show buffer information --json");
    assert_eq!(j["buffer_configured"], true);
    assert_eq!(j["pools"].as_array().unwrap().len(), 3);
    assert_eq!(j["pools"][2]["name"], "egress_lossless_pool");
    assert_eq!(j["pools"][2]["kind"], "egress_lossless");
    assert_eq!(j["profiles"][0]["name"], "lossless");
    let e0 = &j["ports"][0];
    assert_eq!(e0["pfc_enable"], serde_json::json!([3]));
    assert_eq!(e0["priority_groups"][3]["xoff"], 20_000);
    assert_eq!(e0["priority_groups"][3]["lossless"], true);
    // Ethernet4 runs at 500 Mb/s with no pfc: all PGs lossy.
    assert_eq!(j["ports"][1]["priority_groups"][3]["lossless"], false);
}

#[test]
fn show_buffer_information_defaults() {
    let mut f = fake();
    let t = ok(&mut f, "show buffer information");
    assert!(t.contains("All PGs lossy"), "{t}");
    assert_eq!(
        json_of(&mut f, "show buffer information --json")["buffer_configured"],
        false
    );
}

#[test]
fn show_pfcwd() {
    let mut f = fake_p3();
    let c = ok(&mut f, "show pfcwd config");
    let l0 = c.lines().find(|l| l.starts_with("Ethernet0")).unwrap();
    assert_eq!(
        l0.split_whitespace().collect::<Vec<_>>(),
        ["Ethernet0", "enabled", "forward", "150", "200", "3"]
    );
    assert!(
        c.lines()
            .any(|l| l.starts_with("Ethernet4") && l.contains("disabled"))
    );
    let j = json_of(&mut f, "show pfcwd config eth1 --json");
    assert_eq!(j["ports"][0]["enabled"], true);
    assert_eq!(j["ports"][0]["detection_time_ms"], 150);
    assert_eq!(j["ports"][0]["action"], "forward");
    assert_eq!(j["ports"][0]["queues"], serde_json::json!([3]));
    let s = ok(&mut f, "show pfcwd stats");
    assert!(s.contains("stormed") && s.contains("9000") && s.contains("StormDetected"));
    let j = json_of(&mut f, "show pfcwd stats Ethernet0 --json");
    let w = &j["ports"][0]["pfcwd"][0];
    assert_eq!(
        (
            w["state"].as_str(),
            w["storms"].as_u64(),
            w["restorations"].as_u64(),
            w["drop_pkts"].as_u64(),
            w["drop_bytes"].as_u64()
        ),
        (Some("stormed"), Some(2), Some(1), Some(9), Some(9000))
    );
    f.qos.ports.iter_mut().for_each(|p| p.pfcwd.clear());
    assert!(ok(&mut f, "show pfcwd stats").contains("No PFC watchdog queues"));
    assert!(matches!(err(&mut f, "show pfcwd"), CliError::Usage(_)));
}

#[test]
fn clear_watermarks_cmd() {
    let mut f = fake_p3();
    assert!(ok(&mut f, "clear watermarks").contains("cleared"));
    ok(&mut f, "clear watermarks eth2");
    assert_eq!(f.cleared_watermarks, vec![None, Some("Ethernet4".into())]);
    assert!(f.cleared.is_empty(), "counters untouched");
    assert!(matches!(
        err(&mut f, "clear watermarks bogus"),
        CliError::Usage(_)
    ));
    assert!(matches!(err(&mut f, "clear nothing"), CliError::Usage(_)));
}

#[test]
fn config_pfcwd() {
    let mut f = fake_p3();
    ok(
        &mut f,
        "config pfcwd start --action drop --detection-time 300",
    );
    let db = &f.config;
    // A global start replaces per-port overrides.
    assert_eq!(db.pfc_wd.len(), 1);
    let g = &db.pfc_wd["GLOBAL"];
    assert_eq!(
        (
            g.action.as_deref(),
            g.detection_time.as_deref(),
            g.restoration_time.as_deref()
        ),
        (Some("drop"), Some("300"), None)
    );
    let e = eff(&f);
    assert!(e.port("Ethernet0").unwrap().pfcwd.enabled);
    assert_eq!(e.port("Ethernet0").unwrap().pfcwd.detection_ms, 300);
    // Per-port stop while GLOBAL is on writes a disabled override.
    ok(&mut f, "config pfcwd stop eth1");
    assert_eq!(
        f.config.pfc_wd["Ethernet0"].status.as_deref(),
        Some("disabled")
    );
    assert!(!eff(&f).port("Ethernet0").unwrap().pfcwd.enabled);
    // Per-port start re-enables it with its own settings and keeps GLOBAL for the others.
    ok(&mut f, "config pfcwd start --restoration-time 50 Ethernet0");
    let p = &f.config.pfc_wd["Ethernet0"];
    assert_eq!(
        (p.status.as_deref(), p.restoration_time.as_deref()),
        (None, Some("50"))
    );
    assert!(f.config.pfc_wd.contains_key("GLOBAL"));
    // Global stop clears everything.
    ok(&mut f, "config pfcwd stop");
    assert!(f.config.pfc_wd.is_empty());
    // Per-port start without GLOBAL, then stop removes the entry.
    ok(&mut f, "config pfcwd start Ethernet4");
    assert!(f.config.pfc_wd.contains_key("Ethernet4"));
    ok(&mut f, "config pfcwd stop Ethernet4");
    assert!(f.config.pfc_wd.is_empty());
    // Errors
    for l in [
        "config pfcwd start --action stop",
        "config pfcwd start --detection-time 0",
        "config pfcwd start --restoration-time abc",
        "config pfcwd start Ethernet44",
    ] {
        assert!(
            matches!(err(&mut f, l), CliError::Failed(_) | CliError::Usage(_)),
            "{l}"
        );
    }
    assert!(matches!(
        err(&mut f, "config pfcwd stop --action drop"),
        CliError::Usage(_)
    ));
    assert!(matches!(
        err(&mut f, "config pfcwd restart"),
        CliError::Usage(_)
    ));
    assert!(matches!(
        err(&mut f, "config pfcwd start bogus"),
        CliError::Usage(_)
    ));
}

#[test]
fn config_interface_pfc_priority() {
    let mut f = fake_p3();
    ok(&mut f, "config interface pfc priority Ethernet0 4 on");
    assert_eq!(eff(&f).port("Ethernet0").unwrap().pfc_enable, vec![3, 4]);
    ok(&mut f, "config interface pfc priority eth1 3 off");
    assert_eq!(eff(&f).port("Ethernet0").unwrap().pfc_enable, vec![4]);
    ok(&mut f, "config interface pfc priority eth2 3 on");
    assert_eq!(eff(&f).port("Ethernet4").unwrap().pfc_enable, vec![3]);
    // Idempotent
    ok(&mut f, "config interface pfc priority eth2 3 on");
    assert_eq!(
        f.config.port_qos_map["Ethernet4"].pfc_enable.as_deref(),
        Some("3")
    );
    ok(&mut f, "config interface pfc priority eth2 3 off");
    assert!(eff(&f).port("Ethernet4").unwrap().pfc_enable.is_empty());
    assert!(matches!(
        err(&mut f, "config interface pfc priority eth1 8 on"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config interface pfc priority Ethernet40 1 on"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config interface pfc priority eth1 1 maybe"),
        CliError::Usage(_)
    ));
}

#[test]
fn config_buffer_profile() {
    let mut f = fake_p3();
    ok(
        &mut f,
        "config buffer profile add pg_lossless --pool ingress_lossless_pool --size 1500 --static-th 9000 --xoff 12000 --xon 4000 --xon-offset 2000",
    );
    let p = &f.config.buffer_profile["pg_lossless"];
    assert_eq!(
        (
            p.pool.as_deref(),
            p.size.as_deref(),
            p.static_th.as_deref(),
            p.dynamic_th.as_deref(),
            p.xoff.as_deref(),
            p.xon.as_deref(),
            p.xon_offset.as_deref()
        ),
        (
            Some("ingress_lossless_pool"),
            Some("1500"),
            Some("9000"),
            None,
            Some("12000"),
            Some("4000"),
            Some("2000")
        )
    );
    // set switches the threshold mode and keeps other fields.
    ok(
        &mut f,
        "config buffer profile set pg_lossless --dynamic-th 2 --xoff 8000",
    );
    let p = &f.config.buffer_profile["pg_lossless"];
    assert_eq!(
        (
            p.static_th.as_deref(),
            p.dynamic_th.as_deref(),
            p.xoff.as_deref(),
            p.size.as_deref()
        ),
        (None, Some("2"), Some("8000"), Some("1500"))
    );
    let e = eff(&f);
    assert_eq!(
        e.buffer_profiles
            .iter()
            .find(|p| p.name == "pg_lossless")
            .unwrap()
            .xoff,
        Some(8000)
    );
    // Errors: duplicate add, set of unknown, missing pool, both thresholds, bad values, unknown pool.
    for (l, kind) in [
        (
            "config buffer profile add pg_lossless --pool ingress_lossless_pool",
            "failed",
        ),
        ("config buffer profile set nope --size 1", "failed"),
        ("config buffer profile add x --size 1", "failed"),
        (
            "config buffer profile add x --pool ingress_lossless_pool --dynamic-th 1 --static-th 2",
            "failed",
        ),
        (
            "config buffer profile add x --pool ingress_lossless_pool --dynamic-th 9",
            "failed",
        ),
        ("config buffer profile add x --pool nowhere", "failed"),
        ("config buffer profile set pg_lossless", "failed"),
        ("config buffer profile add x --bogus 1", "usage"),
    ] {
        let e = err(&mut f, l);
        assert!(
            matches!(
                (&e, kind),
                (CliError::Failed(_), "failed") | (CliError::Usage(_), "usage")
            ),
            "{l}: {e:?}"
        );
    }
    assert!(
        !f.config.buffer_profile.contains_key("x"),
        "failed edits are not applied"
    );
    ok(&mut f, "config buffer profile remove pg_lossless");
    assert!(!f.config.buffer_profile.contains_key("pg_lossless"));
    assert!(matches!(
        err(&mut f, "config buffer profile remove pg_lossless"),
        CliError::Failed(_)
    ));
    // A profile that a PG uses cannot be removed (the whole config would be invalid).
    assert!(matches!(
        err(&mut f, "config buffer profile remove lossless"),
        CliError::Failed(_)
    ));
}

#[test]
fn config_buffer_pg_and_queue() {
    let mut f = fake_p3();
    ok(
        &mut f,
        "config buffer profile add other --pool ingress_lossless_pool --xoff 5000",
    );
    // Range on one port merges with the existing Ethernet0|3 assignment per profile.
    ok(&mut f, "config buffer pg eth1|3-4 --profile lossless");
    assert_eq!(
        f.config.buffer_pg.keys().collect::<Vec<_>>(),
        ["Ethernet0|3-4"]
    );
    // Replace one PG inside the range.
    ok(&mut f, "config buffer pg Ethernet0|4 --profile other");
    assert_eq!(
        f.config.buffer_pg.keys().collect::<Vec<_>>(),
        ["Ethernet0|3", "Ethernet0|4"]
    );
    assert_eq!(
        f.config.buffer_pg["Ethernet0|4"].profile.as_deref(),
        Some("other")
    );
    // A bare range applies to all ports.
    ok(&mut f, "config buffer pg 0-1 --profile other");
    let keys: Vec<_> = f.config.buffer_pg.keys().cloned().collect();
    assert_eq!(
        keys,
        [
            "Ethernet0|0-1",
            "Ethernet0|3",
            "Ethernet0|4",
            "Ethernet4|0-1"
        ]
    );
    // none removes.
    ok(&mut f, "config buffer pg Ethernet0|0-4 --profile none");
    let keys: Vec<_> = f.config.buffer_pg.keys().cloned().collect();
    assert_eq!(keys, ["Ethernet4|0-1"]);
    let e = eff(&f);
    assert_eq!(
        e.port("Ethernet4").unwrap().pgs[1].profile.as_deref(),
        Some("other")
    );
    // Queues use egress profiles.
    ok(
        &mut f,
        "config buffer profile add q --pool egress_lossy_pool --size 3000 --dynamic-th -2",
    );
    ok(&mut f, "config buffer queue 0-2 --profile q");
    assert_eq!(
        eff(&f).port("Ethernet4").unwrap().queues[2].buffer.size,
        3000
    );
    assert_eq!(
        f.config.buffer_queue.keys().collect::<Vec<_>>(),
        ["Ethernet0|0-2", "Ethernet4|0-2"]
    );
    // Wrong pool kind, unknown profile/port, bad range, missing flag.
    assert!(matches!(
        err(&mut f, "config buffer pg 0 --profile q"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config buffer queue 0 --profile other"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config buffer pg 0 --profile zzz"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config buffer pg Ethernet40|0 --profile other"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config buffer pg 9 --profile other"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config buffer pg 4-3 --profile other"),
        CliError::Failed(_)
    ));
    assert!(matches!(
        err(&mut f, "config buffer pg 0"),
        CliError::Usage(_)
    ));
    assert!(matches!(err(&mut f, "config buffer"), CliError::Usage(_)));
}

#[test]
fn p3_edits_apply_whole_config_once() {
    let mut f = fake_p3();
    ok(&mut f, "config interface pfc priority eth1 4 on");
    let kinds: Vec<_> = f
        .requests
        .iter()
        .map(|r| matches!(r, Request::GetConfig | Request::ApplyConfig { .. }))
        .collect();
    assert_eq!(kinds, [true, true]);
}

#[test]
fn show_runningconfiguration_is_read_only() {
    let mut f = fake();
    let dir = std::env::temp_dir().join(format!("mira-cli-rc-{}", std::process::id()));
    let p = dir.join("config_db.json");
    let out = exec_in(&mut f, "show runningconfiguration", p.clone());
    out.0.unwrap();
    let j: serde_json::Value = serde_json::from_str(&out.1).unwrap();
    assert_eq!(j["PORT"]["Ethernet4"]["speed"], "500");
    assert!(!p.exists(), "show must not write the saved config");
}
