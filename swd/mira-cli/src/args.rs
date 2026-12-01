// SPDX-License-Identifier: Apache-2.0
//! Tiny argument parser: positional words plus `--flag value`, `--flag=value` and boolean flags.

use std::collections::BTreeMap;

/// Flags that take no value.
const BOOL_FLAGS: &[&str] = &["json", "help"];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub pos: Vec<String>,
    flags: BTreeMap<String, String>,
}

impl Args {
    pub fn parse(tokens: &[String]) -> Result<Args, String> {
        let mut a = Args::default();
        let mut it = tokens.iter();
        while let Some(t) = it.next() {
            let Some(flag) = t.strip_prefix("--").filter(|f| !f.is_empty()) else {
                a.pos.push(t.clone());
                continue;
            };
            let (name, value) = match flag.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (flag, None),
            };
            let value = if BOOL_FLAGS.contains(&name) {
                value.unwrap_or_else(|| "true".into())
            } else {
                match value {
                    Some(v) => v,
                    None => it
                        .next()
                        .cloned()
                        .ok_or_else(|| format!("flag --{name} needs a value"))?,
                }
            };
            if a.flags.insert(name.to_string(), value).is_some() {
                return Err(format!("flag --{name} given twice"));
            }
        }
        Ok(a)
    }

    /// Error if any flag is not in `allowed`.
    pub fn allow(&self, allowed: &[&str]) -> Result<(), String> {
        match self.flags.keys().find(|k| !allowed.contains(&k.as_str())) {
            Some(k) => Err(format!("unknown flag --{k}")),
            None => Ok(()),
        }
    }

    pub fn flag(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str)
    }

    pub fn has(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }

    /// Positional words as `&str`.
    pub fn words(&self) -> Vec<&str> {
        self.pos.iter().map(String::as_str).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Result<Args, String> {
        Args::parse(&s.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn parses() {
        let a = p("show queue counters --json Ethernet0 --interval=2 --type DWRR").unwrap();
        assert_eq!(a.words(), ["show", "queue", "counters", "Ethernet0"]);
        assert!(a.has("json"));
        assert_eq!(a.flag("interval"), Some("2"));
        assert_eq!(a.flag("type"), Some("DWRR"));
        assert!(a.allow(&["json", "interval", "type"]).is_ok());
        assert_eq!(a.allow(&["json"]), Err("unknown flag --interval".into()));
    }

    #[test]
    fn errors() {
        assert!(p("x --min").is_err());
        assert!(p("x --min 1 --min 2").is_err());
    }
}
