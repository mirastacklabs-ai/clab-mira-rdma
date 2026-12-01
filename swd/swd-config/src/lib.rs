// SPDX-License-Identifier: Apache-2.0
//! Config schema for swd (SONiC-like CONFIG_DB JSON). Stub: tables are added in P2 step 2.

/// Default path of the switch configuration.
pub const DEFAULT_CONFIG_PATH: &str = "/etc/mira/config_db.json";

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn json_string_roundtrip(s in ".*") {
            let v = serde_json::Value::String(s.clone());
            let back: serde_json::Value = serde_json::from_str(&v.to_string()).unwrap();
            prop_assert_eq!(back, v);
        }
    }

    #[test]
    fn default_path() {
        assert!(DEFAULT_CONFIG_PATH.ends_with("config_db.json"));
    }
}
