// SPDX-License-Identifier: Apache-2.0
//! Command context, error type and daemon helpers shared by `config`, `show` and `clear` commands.

use crate::client::Client;
use std::path::PathBuf;
use std::time::Duration;
use swd_config::control::{Counters, Fib, QosCounters, Request, Response, State};
use swd_config::{ConfigDb, EffectiveConfig};

#[derive(Debug, PartialEq, Eq)]
pub enum CliError {
    /// Bad command line: exit 2.
    Usage(String),
    /// The command failed: exit 1.
    Failed(String),
}

impl From<std::io::Error> for CliError {
    fn from(e: std::io::Error) -> Self {
        CliError::Failed(format!("io: {e}"))
    }
}

pub fn usage<T>(m: impl Into<String>) -> Result<T, CliError> {
    Err(CliError::Usage(m.into()))
}

pub fn failed<T>(m: impl Into<String>) -> Result<T, CliError> {
    Err(CliError::Failed(m.into()))
}

pub struct Ctx<'a> {
    pub client: &'a mut dyn Client,
    pub config_path: PathBuf,
    pub out: &'a mut dyn std::io::Write,
    pub sleep: fn(Duration),
}

impl Ctx<'_> {
    fn call(&mut self, req: Request) -> Result<Response, CliError> {
        match self.client.call(&req) {
            Ok(Response::Error { message }) => failed(message),
            Ok(r) => Ok(r),
            Err(e) => failed(e),
        }
    }

    fn unexpected<T>(&self, what: &str, r: Response) -> Result<T, CliError> {
        failed(format!("unexpected response to {what}: {r:?}"))
    }

    pub fn get_config(&mut self) -> Result<ConfigDb, CliError> {
        match self.call(Request::GetConfig)? {
            Response::Config { config } => Ok(config),
            r => self.unexpected("get_config", r),
        }
    }

    /// Running config, validated and resolved.
    pub fn get_effective(&mut self) -> Result<(ConfigDb, EffectiveConfig), CliError> {
        let db = self.get_config()?;
        let eff = db
            .validate()
            .map_err(|e| CliError::Failed(format!("running config invalid: {e}")))?;
        Ok((db, eff))
    }

    /// Validate locally, then apply the whole config.
    pub fn apply(&mut self, db: &ConfigDb) -> Result<(), CliError> {
        db.validate().map_err(|e| CliError::Failed(e.to_string()))?;
        match self.call(Request::ApplyConfig { config: db.clone() })? {
            Response::Applied => Ok(()),
            r => self.unexpected("apply_config", r),
        }
    }

    pub fn get_counters(&mut self) -> Result<Counters, CliError> {
        match self.call(Request::GetCounters)? {
            Response::Counters { counters } => Ok(counters),
            r => self.unexpected("get_counters", r),
        }
    }

    pub fn clear_counters(&mut self, port: Option<String>) -> Result<(), CliError> {
        match self.call(Request::ClearCounters { port })? {
            Response::Cleared => Ok(()),
            r => self.unexpected("clear_counters", r),
        }
    }

    pub fn get_qos_counters(&mut self) -> Result<QosCounters, CliError> {
        match self.call(Request::GetQosCounters)? {
            Response::QosCounters { qos } => Ok(qos),
            r => self.unexpected("get_qos_counters", r),
        }
    }

    pub fn clear_watermarks(&mut self, port: Option<String>) -> Result<(), CliError> {
        match self.call(Request::ClearWatermarks { port })? {
            Response::Cleared => Ok(()),
            r => self.unexpected("clear_watermarks", r),
        }
    }

    pub fn get_fib(&mut self) -> Result<Fib, CliError> {
        match self.call(Request::GetFib)? {
            Response::Fib { fib } => Ok(fib),
            r => self.unexpected("get_fib", r),
        }
    }

    pub fn get_state(&mut self) -> Result<State, CliError> {
        match self.call(Request::GetState)? {
            Response::State { state } => Ok(state),
            r => self.unexpected("get_state", r),
        }
    }

    pub fn print_json(&mut self, v: &serde_json::Value) -> Result<(), CliError> {
        let s = serde_json::to_string_pretty(v).map_err(|e| CliError::Failed(e.to_string()))?;
        writeln!(self.out, "{s}")?;
        Ok(())
    }
}
