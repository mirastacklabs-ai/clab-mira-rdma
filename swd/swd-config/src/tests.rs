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
        db.port_qos_map.insert("Ethernet0".into(), PortQosMap { dscp_to_tc_map: Some("M".into()) });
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
