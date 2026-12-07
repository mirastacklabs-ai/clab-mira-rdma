// SPDX-License-Identifier: Apache-2.0
use super::*;
use proptest::prelude::*;

const SAMPLE: &str = r#"{
  "DEVICE_METADATA": {"localhost": {"hostname": "leaf1", "scale_profile": "400G"}},
  "PORT": {
    "Ethernet0": {"alias": "eth1", "speed": "1000", "mtu": "3000", "admin_status": "up"},
    "Ethernet4": {"speed": "500"}
  },
  "INTERFACE": {"Ethernet0": {}, "Ethernet0|10.0.1.254/24": {}, "Ethernet4|10.0.2.254/24": {}},
  "DSCP_TO_TC_MAP": {"DEFAULT": {"26": "3", "46": "5"}},
  "PORT_QOS_MAP": {"Ethernet0": {"dscp_to_tc_map": "DEFAULT"}},
  "SCHEDULER": {"scheduler.0": {"type": "DWRR", "weight": "70"}, "scheduler.1": {"type": "STRICT"}},
  "QUEUE": {
    "Ethernet0|3": {"scheduler": "scheduler.0", "wred_profile": "ROCE", "max_bytes": "100000"},
    "Ethernet0|5": {"scheduler": "scheduler.1"}
  },
  "WRED_PROFILE": {"ROCE": {"ecn": "ecn_all", "wred": "false", "min_bytes": "1000", "max_bytes": "5000", "max_prob": "20"}},
  "ECMP": {"global": {"hash_seed": "7", "hash_fields": "src_ip,dst_ip"}}
}"#;

#[test]
fn parse_validate_sample() {
    let db = ConfigDb::from_json_str(SAMPLE).unwrap();
    let e = db.validate().unwrap();
    assert_eq!(e.hostname, "leaf1");
    assert_eq!(e.scale_real_mbps, 400_000);
    assert_eq!(e.scale_factor(), 400.0);
    assert_eq!(e.ports.len(), 2);
    let p0 = e.port("Ethernet0").unwrap();
    assert_eq!(
        (p0.alias.as_str(), p0.speed_mbps, p0.mtu, p0.admin_up),
        ("eth1", 1000, 3000, true)
    );
    assert_eq!(p0.addresses, vec!["10.0.1.254/24"]);
    assert_eq!(p0.dscp_to_tc[26], 3);
    assert_eq!(p0.dscp_to_tc[46], 5);
    assert_eq!(
        p0.dscp_to_tc[48], 0,
        "a present map is taken as written; absent DSCPs are TC 0"
    );
    let q3 = &p0.queues[3];
    assert_eq!(
        (q3.kind, q3.weight, q3.max_bytes),
        (SchedType::Dwrr, 70, 100_000)
    );
    assert_eq!(q3.wred.as_ref().unwrap().max_prob, 20);
    assert!(q3.wred.as_ref().unwrap().ecn);
    assert_eq!(p0.queues[5].kind, SchedType::Strict);
    let p1 = e.port("Ethernet4").unwrap();
    assert_eq!(
        (p1.alias.as_str(), p1.speed_mbps, p1.mtu),
        ("eth2", 500, DEFAULT_MTU)
    );
    assert_eq!(
        p1.dscp_to_tc[26], 3,
        "DEFAULT map is used when PORT_QOS_MAP is absent"
    );
    assert_eq!(e.ecmp.hash_seed, 7);
    assert_eq!(e.ecmp.hash_fields, vec!["src_ip", "dst_ip"]);
}

#[test]
fn defaults() {
    let e = ConfigDb::from_json_str(r#"{"PORT":{"Ethernet0":{}}}"#)
        .unwrap()
        .validate()
        .unwrap();
    assert_eq!(e.hostname, "switch");
    assert_eq!(e.scale_profile, "400G");
    let p = &e.ports[0];
    assert_eq!(
        (p.alias.as_str(), p.speed_mbps, p.admin_up),
        ("eth1", 1000, true)
    );
    assert_eq!(p.dscp_to_tc, default_dscp_map());
    assert_eq!(p.queues.len(), 8);
    for q in &p.queues {
        assert_eq!(q.max_bytes, 256 * 1024);
        assert!(q.wred.is_none() && q.scheduler.is_none());
        if q.queue == 6 {
            assert_eq!(q.kind, SchedType::Strict);
        } else {
            assert_eq!((q.kind, q.weight), (SchedType::Dwrr, 1));
        }
    }
    assert_eq!(e.ecmp.hash_fields.len(), 5);
    assert_eq!(ConfigDb::default().to_json_string(), "{}\n");
    assert!(ConfigDb::default().validate().unwrap().ports.is_empty());
}

#[test]
fn roundtrip() {
    let db = ConfigDb::from_json_str(SAMPLE).unwrap();
    let back = ConfigDb::from_json_str(&db.to_json_string()).unwrap();
    assert_eq!(db, back);
    assert_eq!(db.validate().unwrap(), back.validate().unwrap());
}

fn bad(json: &str) -> String {
    let db = ConfigDb::from_json_str(json).unwrap();
    db.validate().unwrap_err().to_string()
}

#[test]
fn errors_name_table_key_field() {
    assert!(
        bad(r#"{"PORT":{"Ethernet0":{"mtu":"3499"}}}"#)
            .contains("XDP on veth supports MTU up to 3498")
    );
    assert_eq!(
        bad(r#"{"PORT":{"Ethernet0":{"speed":"fast"}}}"#),
        "PORT[Ethernet0].speed: invalid number \"fast\""
    );
    assert!(bad(r#"{"PORT":{"Ethernet0":{"mtu":"100"}}}"#).starts_with("PORT[Ethernet0].mtu:"));
    assert!(bad(r#"{"PORT":{"Ethernet2":{}}}"#).starts_with("PORT[Ethernet2]:"));
    assert!(
        bad(r#"{"PORT":{"Ethernet0":{"admin_status":"maybe"}}}"#)
            .starts_with("PORT[Ethernet0].admin_status:")
    );
    assert!(bad(r#"{"INTERFACE":{"Ethernet0|1.2.3.4/24":{}}}"#).contains("unknown port"));
    assert!(
        bad(r#"{"PORT":{"Ethernet0":{}},"INTERFACE":{"Ethernet0|1.2.3.4/33":{}}}"#)
            .starts_with("INTERFACE[Ethernet0|1.2.3.4/33]:")
    );
    assert!(
        bad(r#"{"DSCP_TO_TC_MAP":{"DEFAULT":{"64":"1"}}}"#)
            .starts_with("DSCP_TO_TC_MAP[DEFAULT].64:")
    );
    assert!(
        bad(r#"{"DSCP_TO_TC_MAP":{"DEFAULT":{"1":"8"}}}"#)
            .starts_with("DSCP_TO_TC_MAP[DEFAULT].1:")
    );
    assert!(
        bad(r#"{"PORT":{"Ethernet0":{}},"PORT_QOS_MAP":{"Ethernet0":{"dscp_to_tc_map":"X"}}}"#)
            .starts_with("PORT_QOS_MAP[Ethernet0].dscp_to_tc_map:")
    );
    assert!(bad(r#"{"SCHEDULER":{"s":{"type":"WFQ"}}}"#).starts_with("SCHEDULER[s].type:"));
    assert!(bad(r#"{"SCHEDULER":{"s":{"weight":"0"}}}"#).starts_with("SCHEDULER[s].weight:"));
    assert!(
        bad(r#"{"PORT":{"Ethernet0":{}},"QUEUE":{"Ethernet0|8":{}}}"#)
            .starts_with("QUEUE[Ethernet0|8]:")
    );
    assert!(
        bad(r#"{"PORT":{"Ethernet0":{}},"QUEUE":{"Ethernet0|1":{"scheduler":"nope"}}}"#)
            .starts_with("QUEUE[Ethernet0|1].scheduler:")
    );
    assert!(
        bad(r#"{"PORT":{"Ethernet0":{}},"QUEUE":{"Ethernet0|1":{"wred_profile":"nope"}}}"#)
            .starts_with("QUEUE[Ethernet0|1].wred_profile:")
    );
    assert!(
        bad(r#"{"PORT":{"Ethernet0":{}},"QUEUE":{"Ethernet0|1":{"max_bytes":"0"}}}"#)
            .starts_with("QUEUE[Ethernet0|1].max_bytes:")
    );
    assert!(
        bad(r#"{"WRED_PROFILE":{"R":{"min_bytes":"9","max_bytes":"5"}}}"#)
            .starts_with("WRED_PROFILE[R].min_bytes:")
    );
    assert!(
        bad(r#"{"WRED_PROFILE":{"R":{"min_bytes":"9"}}}"#)
            .starts_with("WRED_PROFILE[R].max_bytes:")
    );
    assert!(
        bad(r#"{"WRED_PROFILE":{"R":{"min_bytes":"1","max_bytes":"5","max_prob":"101"}}}"#)
            .starts_with("WRED_PROFILE[R].max_prob:")
    );
    assert!(
        bad(r#"{"WRED_PROFILE":{"R":{"min_bytes":"1","max_bytes":"5","ecn":"yes"}}}"#)
            .starts_with("WRED_PROFILE[R].ecn:")
    );
    assert!(
        bad(r#"{"ECMP":{"global":{"hash_fields":"src_ip,vlan"}}}"#)
            .starts_with("ECMP[global].hash_fields:")
    );
    assert!(
        bad(r#"{"ECMP":{"global":{"hash_fields":"src_ip,src_ip"}}}"#)
            .starts_with("ECMP[global].hash_fields:")
    );
    assert!(
        bad(r#"{"ECMP":{"global":{"hash_fields":""}}}"#).starts_with("ECMP[global].hash_fields:")
    );
    assert!(bad(r#"{"ECMP":{"x":{}}}"#).starts_with("ECMP[x]:"));
    assert!(
        bad(r#"{"DEVICE_METADATA":{"localhost":{"scale_profile":"big"}}}"#)
            .starts_with("DEVICE_METADATA[localhost].scale_profile:")
    );
    assert!(
        bad(r#"{"PORT":{"Ethernet0":{"alias":"x"},"Ethernet4":{"alias":"x"}}}"#)
            .contains("already used")
    );
}

#[test]
fn parse_errors() {
    let e = ConfigDb::from_json_str(r#"{"NOPE":{}}"#).unwrap_err();
    assert!(e.to_string().starts_with("config parse error:"), "{e}");
    assert!(ConfigDb::from_json_str(r#"{"PORT":{"Ethernet0":{"bogus":"1"}}}"#).is_err());
    assert!(ConfigDb::from_json_str("{").is_err());
}

#[test]
fn scale_profile_parse() {
    assert_eq!(parse_scale_profile("400G"), Some(400_000));
    assert_eq!(parse_scale_profile("800G"), Some(800_000));
    assert_eq!(parse_scale_profile("1T"), Some(1_000_000));
    assert_eq!(parse_scale_profile("0G"), None);
    assert_eq!(parse_scale_profile("G"), None);
    assert_eq!(parse_scale_profile("400"), None);
}

proptest! {
    #[test]
    fn dscp_map_resolves(entries in proptest::collection::btree_map(0usize..64, 0u8..8, 0..64)) {
        let mut db = ConfigDb::default();
        db.port.insert("Ethernet0".into(), PortEntry::default());
        let m = entries.iter().map(|(d, t)| (d.to_string(), t.to_string())).collect();
        db.dscp_to_tc_map.insert("M".into(), m);
        db.port_qos_map.insert("Ethernet0".into(), PortQosMap {
                dscp_to_tc_map: Some("M".into()),
                ..Default::default()
            });
        let json = db.to_json_string();
        let e = ConfigDb::from_json_str(&json).unwrap().validate().unwrap();
        let got = &e.port("Ethernet0").unwrap().dscp_to_tc;
        prop_assert_eq!(got.len(), 64);
        for (d, g) in got.iter().enumerate() {
            prop_assert_eq!(*g, entries.get(&d).copied().unwrap_or(0));
        }
    }

    #[test]
    fn dscp_map_rejects_out_of_range(d in 64usize..1000, t in 0u8..8) {
        let mut db = ConfigDb::default();
        db.dscp_to_tc_map.insert("M".into(), [(d.to_string(), t.to_string())].into());
        prop_assert!(db.validate().is_err());
    }

    #[test]
    fn ports_sorted_and_named(ks in proptest::collection::btree_set(1u32..200, 1..10)) {
        let mut db = ConfigDb::default();
        for k in &ks {
            db.port.insert(naming::ethernet_name(*k), PortEntry::default());
        }
        let e = db.validate().unwrap();
        let idx: Vec<u32> = e.ports.iter().map(|p| p.index).collect();
        prop_assert_eq!(idx, ks.iter().copied().collect::<Vec<_>>());
        for p in &e.ports {
            prop_assert_eq!(&p.alias, &naming::alias_name(p.index));
        }
    }
}

// ---- P3: buffers, PFC, watchdog ----

const LOSSLESS: &str = r#"{
  "DEVICE_METADATA": {"localhost": {"scale_profile": "400G"}},
  "PORT": {"Ethernet0": {"speed": "1000", "mtu": "1500"}, "Ethernet4": {"speed": "200"}},
  "PORT_QOS_MAP": {
    "Ethernet0": {"pfc_enable": "3,4", "pfc_to_pg_map": "M", "pfc_quanta": "1000"},
    "Ethernet4": {"pfc_enable": "3"}
  },
  "PFC_PRIORITY_TO_PRIORITY_GROUP_MAP": {"M": {"3": "3", "4": "3"}},
  "BUFFER_POOL": {"ingress_lossless_pool": {"type": "ingress", "size": "100000"}},
  "BUFFER_PROFILE": {
    "lossless": {"pool": "ingress_lossless_pool", "size": "0", "dynamic_th": "1", "xoff": "20000", "xon_offset": "3000"},
    "fixed": {"pool": "ingress_lossless_pool", "size": "1500", "static_th": "9000", "xon": "4000", "xoff": "1"},
    "q": {"pool": "egress_lossy_pool", "size": "3000", "dynamic_th": "-2"},
    "ql": {"pool": "egress_lossless_pool", "size": "1000"}
  },
  "BUFFER_PG": {"Ethernet0|3-4": {"profile": "lossless"}, "Ethernet4|0": {"profile": "fixed"}},
  "BUFFER_QUEUE": {"Ethernet0,Ethernet4|0-2": {"profile": "q"}, "Ethernet0|3": {"profile": "ql"}},
  "PFC_WD": {"GLOBAL": {"detection_time": "100", "action": "forward"}, "Ethernet4": {"status": "disabled"}}
}"#;

fn lossless() -> EffectiveConfig {
    ConfigDb::from_json_str(LOSSLESS)
        .unwrap()
        .validate()
        .unwrap()
}

#[test]
fn p2_configs_stay_lossy() {
    let e = ConfigDb::from_json_str(SAMPLE).unwrap().validate().unwrap();
    assert!(!e.buffer_configured);
    for p in &e.ports {
        assert!(p.pfc_enable.is_empty());
        assert_eq!(p.pfc_quanta, DEFAULT_PFC_QUANTA);
        assert_eq!(p.prio_to_pg, (0..8).collect::<Vec<u8>>());
        assert_eq!(p.pgs.len(), 8);
        assert!(p.pgs.iter().all(|g| !g.lossless && g.xoff == 0));
        assert!(p.queues.iter().all(|q| !q.buffer.lossless));
        assert!(!p.pfcwd.enabled);
    }
    // Derived pools exist even so: 1000 Mb/s sim -> 64 MiB * 1000/400000 split 50/50.
    let ing = e
        .buffer_pools
        .iter()
        .find(|p| p.kind == PoolKind::Ingress)
        .unwrap();
    assert_eq!(ing.name, DEFAULT_INGRESS_POOL);
    assert!(ing.derived);
    assert_eq!(ing.size, 83_886);
    let eg = e
        .buffer_pools
        .iter()
        .find(|p| p.kind == PoolKind::Egress)
        .unwrap();
    assert_eq!(eg.size, 83_886);
    let ell = e
        .buffer_pools
        .iter()
        .find(|p| p.kind == PoolKind::EgressLossless)
        .unwrap();
    assert_eq!(
        (ell.name.as_str(), ell.size),
        (DEFAULT_EGRESS_LOSSLESS_POOL, 167_772)
    );
}

#[test]
fn egress_lossless_pool_config() {
    // SONiC form: type egress + mode, recognised by name; size configurable; mode validated.
    let e = ConfigDb::from_json_str(
        r#"{"PORT":{"Ethernet0":{"speed":"1000"}},"BUFFER_POOL":{"egress_lossless_pool":{"type":"egress","mode":"dynamic","size":"5000"}}}"#,
    )
    .unwrap()
    .validate()
    .unwrap();
    let p = e
        .buffer_pools
        .iter()
        .find(|p| p.kind == PoolKind::EgressLossless)
        .unwrap();
    assert_eq!((p.size, p.derived), (5000, false));
    assert!(
        e.buffer_pools
            .iter()
            .any(|p| p.kind == PoolKind::Egress && p.name == DEFAULT_EGRESS_POOL)
    );
    let bad = ConfigDb::from_json_str(
        r#"{"PORT":{"Ethernet0":{"speed":"1000"}},"BUFFER_POOL":{"egress_lossless_pool":{"type":"egress","mode":"x"}}}"#,
    )
    .unwrap()
    .validate()
    .unwrap_err();
    assert_eq!(bad.field, "mode");
}

#[test]
fn lossless_resolves() {
    let e = lossless();
    assert!(e.buffer_configured);
    let p0 = e.port("Ethernet0").unwrap();
    assert_eq!(p0.pfc_enable, vec![3, 4]);
    assert_eq!(p0.pfc_quanta, 1000);
    assert_eq!(p0.prio_to_pg, vec![0, 1, 2, 3, 3, 5, 6, 7]);
    let pg3 = &p0.pgs[3];
    assert!(pg3.lossless);
    assert_eq!(pg3.profile.as_deref(), Some("lossless"));
    assert_eq!(pg3.threshold, BufferThreshold::Dynamic(1));
    assert_eq!(
        (pg3.size, pg3.xoff, pg3.xon, pg3.xon_offset),
        (0, 20_000, 0, 3000)
    );
    // PG 4 has no priority mapped to it any more: lossy, but keeps its profile reservation.
    assert!(!p0.pgs[4].lossless);
    assert_eq!(p0.pgs[4].xoff, 0);
    assert!(!p0.pgs[0].lossless);
    // Queue 3 and 4 are lossless (priority == queue); queues 0..2 use profile q.
    assert!(p0.queues[3].buffer.lossless && p0.queues[4].buffer.lossless);
    assert!(!p0.queues[5].buffer.lossless);
    assert_eq!(p0.queues[1].buffer.size, 3000);
    assert_eq!(p0.queues[1].buffer.threshold, BufferThreshold::Dynamic(-2));
    assert_eq!(p0.queues[3].buffer.profile.as_deref(), Some("ql"));
    assert_eq!(p0.queues[3].buffer.size, 1000);
    // Ethernet4: identity map, lossless PG 3 gets derived headroom at 200 Mb/s: 2*1500 + 51us*200/8 + (128*2112 + 60000) slack = 334611.
    let p1 = e.port("Ethernet4").unwrap();
    let g = &p1.pgs[3];
    assert!(g.lossless && g.profile.is_none());
    assert_eq!((g.xoff, g.xon, g.xon_offset), (334_611, 0, 3000));
    assert_eq!(g.threshold, BufferThreshold::Dynamic(0));
    // Static profile on a lossy PG: size and threshold kept, headroom zeroed.
    let f = &p1.pgs[0];
    assert_eq!(
        (f.size, f.threshold, f.xoff, f.xon),
        (1500, BufferThreshold::Static(9000), 0, 0)
    );
    // Pools: the configured ingress pool and the derived egress pool (max port speed 1000).
    let ing = e
        .buffer_pools
        .iter()
        .find(|p| p.kind == PoolKind::Ingress)
        .unwrap();
    assert_eq!((ing.size, ing.derived), (100_000, false));
    assert!(
        e.buffer_pools
            .iter()
            .any(|p| p.kind == PoolKind::Egress && p.derived)
    );
    assert_eq!(e.buffer_profiles.len(), 4);
    // The lossless egress pool (D37): derived default is the whole scaled shared buffer, listed after the lossy one.
    let ell = e
        .buffer_pools
        .iter()
        .find(|p| p.kind == PoolKind::EgressLossless)
        .unwrap();
    assert_eq!(ell.name, DEFAULT_EGRESS_LOSSLESS_POOL);
    assert_eq!((ell.size, ell.derived), (167_772, true));
    let kinds: Vec<_> = e.buffer_pools.iter().map(|p| p.kind).collect();
    assert_eq!(
        kinds,
        [
            PoolKind::Ingress,
            PoolKind::Egress,
            PoolKind::EgressLossless
        ]
    );
}

#[test]
fn derived_headroom_matches_spec_example() {
    let e = ConfigDb::from_json_str(
        r#"{"PORT":{"Ethernet0":{}},"PORT_QOS_MAP":{"Ethernet0":{"pfc_enable":"3"}}}"#,
    )
    .unwrap()
    .validate()
    .unwrap();
    assert!(e.buffer_configured);
    let g = &e.ports[0].pgs[3];
    assert_eq!((g.xoff, g.xon_offset), (339_711, 3000));
}

#[test]
fn pfcwd_resolves() {
    let e = lossless();
    let p0 = &e.port("Ethernet0").unwrap().pfcwd;
    assert!(p0.enabled);
    assert_eq!(
        (p0.detection_ms, p0.restoration_ms, p0.action),
        (100, 200, WdActionCfg::Forward)
    );
    assert_eq!(p0.queues, vec![3, 4]);
    assert!(
        !e.port("Ethernet4").unwrap().pfcwd.enabled,
        "port entry disables GLOBAL"
    );
}

fn bad_err(db: &str) -> ConfigError {
    ConfigDb::from_json_str(db).unwrap().validate().unwrap_err()
}

fn bad_with(extra: &str) -> ConfigError {
    bad_err(&format!(r#"{{"PORT":{{"Ethernet0":{{}}}},{extra}}}"#))
}

#[test]
fn p3_validation_errors() {
    let e = bad_with(r#""PORT_QOS_MAP":{"Ethernet0":{"pfc_enable":"3,9"}}"#);
    assert_eq!(
        (e.table.as_str(), e.key.as_str(), e.field.as_str()),
        ("PORT_QOS_MAP", "Ethernet0", "pfc_enable")
    );
    assert!(
        bad_with(r#""PORT_QOS_MAP":{"Ethernet0":{"pfc_enable":"3,3"}}"#)
            .message
            .contains("duplicate")
    );
    assert_eq!(
        bad_with(r#""PORT_QOS_MAP":{"Ethernet0":{"pfc_to_pg_map":"nope"}}"#).field,
        "pfc_to_pg_map"
    );
    assert_eq!(
        bad_with(r#""PORT_QOS_MAP":{"Ethernet0":{"pfc_quanta":"0"}}"#).field,
        "pfc_quanta"
    );
    let e = bad_with(r#""BUFFER_POOL":{"x":{"size":"1"}}"#);
    assert_eq!(
        (e.table.as_str(), e.field.as_str()),
        ("BUFFER_POOL", "type")
    );
    assert!(
        bad_with(r#""BUFFER_POOL":{"a":{"type":"ingress"},"b":{"type":"ingress"}}"#)
            .message
            .contains("only one")
    );
    let e = bad_with(r#""BUFFER_PROFILE":{"p":{"pool":"ingress_lossless_pool","dynamic_th":"4"}}"#);
    assert_eq!(
        (e.table.as_str(), e.key.as_str(), e.field.as_str()),
        ("BUFFER_PROFILE", "p", "dynamic_th")
    );
    assert!(bad_with(r#""BUFFER_PROFILE":{"p":{"pool":"ingress_lossless_pool","dynamic_th":"1","static_th":"5"}}"#).message.contains("exclusive"));
    assert_eq!(
        bad_with(r#""BUFFER_PROFILE":{"p":{"pool":"zzz"}}"#).field,
        "pool"
    );
    assert_eq!(bad_with(r#""BUFFER_PROFILE":{"p":{}}"#).field, "pool");
    let prof = r#""BUFFER_PROFILE":{"p":{"pool":"ingress_lossless_pool"},"e":{"pool":"egress_lossy_pool"}}"#;
    let e = bad_with(&format!(
        r#"{prof},"BUFFER_PG":{{"Ethernet0|3":{{"profile":"e"}}}}"#
    ));
    assert_eq!(
        (e.table.as_str(), e.field.as_str()),
        ("BUFFER_PG", "profile")
    );
    assert!(e.message.contains("egress"));
    let e = bad_with(&format!(
        r#"{prof},"BUFFER_QUEUE":{{"Ethernet0|3":{{"profile":"p"}}}}"#
    ));
    assert_eq!(e.table, "BUFFER_QUEUE");
    let e = bad_with(&format!(
        r#"{prof},"BUFFER_PG":{{"Ethernet0|3":{{"profile":"p"}},"Ethernet0|2-4":{{"profile":"p"}}}}"#
    ));
    assert!(e.message.contains("already assigned"), "{e}");
    for key in [
        "Ethernet0",
        "Ethernet0|8",
        "Ethernet0|4-3",
        "Ethernet0|a",
        "Ethernet8|3",
    ] {
        let e = bad_with(&format!(
            r#"{prof},"BUFFER_PG":{{"{key}":{{"profile":"p"}}}}"#
        ));
        assert_eq!((e.table.as_str(), e.key.as_str()), ("BUFFER_PG", key));
    }
    assert_eq!(
        bad_with(&format!(r#"{prof},"BUFFER_PG":{{"Ethernet0|3":{{}}}}"#)).field,
        "profile"
    );
    assert_eq!(
        bad_with(&format!(
            r#"{prof},"BUFFER_PG":{{"Ethernet0|3":{{"profile":"zz"}}}}"#
        ))
        .field,
        "profile"
    );
    let e = bad_with(r#""PFC_PRIORITY_TO_PRIORITY_GROUP_MAP":{"M":{"8":"1"}}"#);
    assert_eq!(e.table, "PFC_PRIORITY_TO_PRIORITY_GROUP_MAP");
    assert_eq!(
        bad_with(r#""PFC_PRIORITY_TO_PRIORITY_GROUP_MAP":{"M":{"1":"8"}}"#).field,
        "1"
    );
    assert_eq!(
        bad_with(r#""PFC_WD":{"GLOBAL":{"action":"stop"}}"#).field,
        "action"
    );
    assert_eq!(
        bad_with(r#""PFC_WD":{"GLOBAL":{"detection_time":"0"}}"#).field,
        "detection_time"
    );
    assert_eq!(
        bad_with(r#""PFC_WD":{"GLOBAL":{"restoration_time":"x"}}"#).field,
        "restoration_time"
    );
    assert_eq!(
        bad_with(r#""PFC_WD":{"Ethernet0":{"status":"maybe"}}"#).field,
        "status"
    );
    assert_eq!(bad_with(r#""PFC_WD":{"Ethernet8":{}}"#).table, "PFC_WD");
}

#[test]
fn p3_roundtrip_and_unknown_fields() {
    let db = ConfigDb::from_json_str(LOSSLESS).unwrap();
    assert_eq!(ConfigDb::from_json_str(&db.to_json_string()).unwrap(), db);
    assert!(ConfigDb::from_json_str(r#"{"BUFFER_PG":{"Ethernet0|3":{"profil":"x"}}}"#).is_err());
}

#[test]
fn scale_model_mirrors_swd_qos() {
    let q = &swd_qos::PROFILE_400G;
    let m = &MODEL_400G;
    assert_eq!(
        (
            q.real_speed_mbps,
            q.real_shared_buffer_bytes,
            q.cable_delay_ns,
            q.response_time_ns,
            q.userspace_margin_bytes,
            q.default_dynamic_th,
            q.ingress_pool_pct
        ),
        (
            m.real_speed_mbps,
            m.real_shared_buffer_bytes,
            m.cable_delay_ns,
            m.response_time_ns,
            m.userspace_margin_bytes,
            m.default_dynamic_th,
            m.ingress_pool_pct
        )
    );
    for speed in [100, 200, 500, 1000, 10_000] {
        assert_eq!(q.pools(speed), m.pools(speed));
        for mtu in [576, 1500, 3000] {
            assert_eq!(q.headroom(mtu, speed), m.headroom(mtu, speed));
        }
    }
}

#[test]
fn qos_types_convert_to_swd_qos() {
    // The numbers feed swd-qos directly.
    let e = lossless();
    let g = &e.port("Ethernet0").unwrap().pgs[3];
    let cfg = swd_qos::PgConfig {
        lossless: g.lossless,
        size: g.size,
        th: match g.threshold {
            BufferThreshold::Dynamic(d) => swd_qos::Threshold::Dynamic(d),
            BufferThreshold::Static(b) => swd_qos::Threshold::Static(b),
        },
        xoff: g.xoff,
        xon: g.xon,
        xon_offset: g.xon_offset,
    };
    assert!(cfg.lossless && cfg.xoff == 20_000);
}

proptest! {
    #[test]
    fn derived_pools_and_headroom_follow_speed(speed in 1u64..=100_000, mtu in 576u32..=3498) {
        let db = format!(
            r#"{{"PORT":{{"Ethernet0":{{"speed":"{speed}","mtu":"{mtu}"}}}},"PORT_QOS_MAP":{{"Ethernet0":{{"pfc_enable":"3"}}}}}}"#
        );
        let e = ConfigDb::from_json_str(&db).unwrap().validate().unwrap();
        let g = &e.ports[0].pgs[3];
        prop_assert_eq!(g.xoff, swd_qos::PROFILE_400G.headroom(mtu, speed));
        let (i, x) = swd_qos::PROFILE_400G.pools(speed);
        for p in &e.buffer_pools {
            let want = match p.kind {
                PoolKind::Ingress => i,
                PoolKind::Egress => x,
                PoolKind::EgressLossless => i + x,
            };
            prop_assert_eq!(p.size, want);
        }
    }
}

#[test]
fn roce_lossless_derived_and_overridable() {
    let db =
        ConfigDb::from_json_str(r#"{"PORT":{"Ethernet0":{"speed":"1000","mtu":"1500"}}}"#).unwrap();
    let e = db.validate().unwrap();
    let w = e
        .wred_profiles
        .iter()
        .find(|w| w.name == "ROCE_LOSSLESS")
        .unwrap();
    assert!(w.derived && w.ecn && !w.wred && w.max_prob == 1);
    assert_eq!((w.min_bytes, w.max_bytes), (3036, 27_000));
    // Not applied to any queue by default.
    assert!(
        e.ports
            .iter()
            .all(|p| p.queues.iter().all(|q| q.wred_profile.is_none()))
    );
    // Explicit entry overrides single fields.
    let db = ConfigDb::from_json_str(
        r#"{"PORT":{"Ethernet0":{"speed":"1000"}},"WRED_PROFILE":{"ROCE_LOSSLESS":{"min_bytes":"4000","max_bytes":"9000","max_prob":"5"}}}"#,
    )
    .unwrap();
    let e = db.validate().unwrap();
    let w = e
        .wred_profiles
        .iter()
        .find(|w| w.name == "ROCE_LOSSLESS")
        .unwrap();
    assert_eq!(
        (w.min_bytes, w.max_bytes, w.max_prob, w.ecn),
        (4000, 9000, 5, true)
    );
}
