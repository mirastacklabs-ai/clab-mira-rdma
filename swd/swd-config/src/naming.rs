// SPDX-License-Identifier: Apache-2.0
//! Port naming: containerlab `ethK` (K >= 1) <-> SONiC-style `Ethernet{4*(K-1)}`.

/// Largest supported `ethK` index.
pub const MAX_PORT_INDEX: u32 = 4096;

fn canonical_number(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) || (s.len() > 1 && s.starts_with('0'))
    {
        return None;
    }
    s.parse().ok()
}

/// `Ethernet{4*(k-1)}` for the 1-based port index `k`.
pub fn ethernet_name(k: u32) -> String {
    format!("Ethernet{}", 4 * (k - 1))
}

/// `ethK` for the 1-based port index `k`.
pub fn alias_name(k: u32) -> String {
    format!("eth{k}")
}

/// 1-based index of an `EthernetN` name (`Ethernet0` is 1). Rejects non-canonical forms.
pub fn parse_ethernet(name: &str) -> Option<u32> {
    let n = canonical_number(name.strip_prefix("Ethernet")?)?;
    if n % 4 != 0 || n / 4 >= MAX_PORT_INDEX {
        return None;
    }
    Some(n / 4 + 1)
}

/// 1-based index of an `ethK` alias. Rejects `eth0` and non-canonical forms.
pub fn parse_alias(alias: &str) -> Option<u32> {
    let k = canonical_number(alias.strip_prefix("eth")?)?;
    (1..=MAX_PORT_INDEX).contains(&k).then_some(k)
}

/// `eth3` -> `Ethernet8`.
pub fn alias_to_ethernet(alias: &str) -> Option<String> {
    parse_alias(alias).map(ethernet_name)
}

/// `Ethernet8` -> `eth3`.
pub fn ethernet_to_alias(name: &str) -> Option<String> {
    parse_ethernet(name).map(alias_name)
}

/// Accepts either spelling and returns the `EthernetN` name.
pub fn normalize_port(s: &str) -> Option<String> {
    parse_ethernet(s)
        .map(ethernet_name)
        .or_else(|| alias_to_ethernet(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn examples() {
        assert_eq!(ethernet_name(1), "Ethernet0");
        assert_eq!(ethernet_name(3), "Ethernet8");
        assert_eq!(alias_to_ethernet("eth2").as_deref(), Some("Ethernet4"));
        assert_eq!(ethernet_to_alias("Ethernet12").as_deref(), Some("eth4"));
        for bad in [
            "eth0",
            "eth01",
            "eth",
            "Ethernet",
            "Ethernet2",
            "Ethernet04",
            "Ethernet+4",
            "eth-1",
            "lo",
            "eth99999",
        ] {
            assert_eq!(normalize_port(bad), None, "{bad}");
        }
    }

    proptest! {
        #[test]
        fn roundtrip(k in 1u32..=MAX_PORT_INDEX) {
            let e = ethernet_name(k);
            prop_assert_eq!(parse_ethernet(&e), Some(k));
            prop_assert_eq!(parse_alias(&alias_name(k)), Some(k));
            prop_assert_eq!(ethernet_to_alias(&e), Some(alias_name(k)));
            prop_assert_eq!(alias_to_ethernet(&alias_name(k)), Some(e.clone()));
            prop_assert_eq!(normalize_port(&e), Some(e));
        }

        #[test]
        fn garbage_never_panics(s in ".*") {
            if let Some(e) = normalize_port(&s) {
                prop_assert!(parse_ethernet(&e).is_some());
            }
        }
    }
}
