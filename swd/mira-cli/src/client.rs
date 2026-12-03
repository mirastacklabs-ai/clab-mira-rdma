// SPDX-License-Identifier: Apache-2.0
//! Control-socket client: a trait so commands are tested against a fake.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use swd_config::control::{self, Request, Response};

pub trait Client {
    /// Send one request, return the daemon's response. `Response::Error` is returned as `Ok`.
    fn call(&mut self, req: &Request) -> Result<Response, String>;
}

/// Connects to the Unix socket for each request.
pub struct UnixClient {
    pub path: String,
}

impl Client for UnixClient {
    fn call(&mut self, req: &Request) -> Result<Response, String> {
        let mut s = UnixStream::connect(&self.path).map_err(|e| {
            format!(
                "cannot connect to swd at {}: {e} (is mira-swd running?)",
                self.path
            )
        })?;
        let mut line = control::encode(req);
        line.push('\n');
        s.write_all(line.as_bytes())
            .map_err(|e| format!("write to swd: {e}"))?;
        let mut resp = String::new();
        BufReader::new(s)
            .read_line(&mut resp)
            .map_err(|e| format!("read from swd: {e}"))?;
        if resp.trim().is_empty() {
            return Err("swd closed the connection without a response".into());
        }
        control::decode(&resp)
    }
}

#[cfg(test)]
pub mod fake {
    use super::*;
    use swd_config::ConfigDb;
    use swd_config::control::{Counters, Fib, QosCounters, State};

    /// In-memory swd: applies configs the way the daemon does (validate, then replace).
    pub struct FakeClient {
        pub config: ConfigDb,
        /// Returned in order by `get_counters`; the last one repeats.
        pub counters: Vec<Counters>,
        pub fib: Fib,
        pub state: State,
        pub requests: Vec<Request>,
        pub cleared: Vec<Option<String>>,
        /// Returned by `get_qos_counters`.
        pub qos: QosCounters,
        pub cleared_watermarks: Vec<Option<String>>,
    }

    impl FakeClient {
        pub fn new(config: ConfigDb) -> Self {
            Self {
                config,
                counters: vec![Counters::default()],
                fib: Fib::default(),
                state: State {
                    version: "0.2.0-test".into(),
                    uptime_secs: 42,
                    ports: vec![],
                    neigh_miss_total: 0,
                },
                requests: vec![],
                cleared: vec![],
                qos: QosCounters::default(),
                cleared_watermarks: vec![],
            }
        }
    }

    impl Client for FakeClient {
        fn call(&mut self, req: &Request) -> Result<Response, String> {
            self.requests.push(req.clone());
            Ok(match req {
                Request::GetConfig => Response::Config {
                    config: self.config.clone(),
                },
                Request::ApplyConfig { config } => match config.validate() {
                    Ok(_) => {
                        self.config = config.clone();
                        Response::Applied
                    }
                    Err(e) => Response::Error {
                        message: e.to_string(),
                    },
                },
                Request::GetCounters => {
                    let c = if self.counters.len() > 1 {
                        self.counters.remove(0)
                    } else {
                        self.counters[0].clone()
                    };
                    Response::Counters { counters: c }
                }
                Request::ClearCounters { port } => {
                    self.cleared.push(port.clone());
                    Response::Cleared
                }
                Request::GetFib => Response::Fib {
                    fib: self.fib.clone(),
                },
                Request::GetState => Response::State {
                    state: self.state.clone(),
                },
                Request::GetQosCounters => Response::QosCounters {
                    qos: self.qos.clone(),
                },
                Request::ClearWatermarks { port } => {
                    self.cleared_watermarks.push(port.clone());
                    Response::Cleared
                }
            })
        }
    }
}
