// SPDX-License-Identifier: Apache-2.0
//! Config schema for swd (SONiC-like CONFIG_DB JSON): raw tables, validation, defaults, the
//! resolved effective config, port naming, and the control protocol shared by `mira-swd` and `mira-cli`.

pub mod control;
mod effective;
pub mod naming;
mod qos;
mod schema;

pub use effective::*;
pub use qos::*;
pub use schema::*;

/// Default path of the switch configuration.
pub const DEFAULT_CONFIG_PATH: &str = "/etc/mira/config_db.json";

#[cfg(test)]
mod tests;
