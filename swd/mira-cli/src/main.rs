// SPDX-License-Identifier: Apache-2.0
//! mira-cli: config and show commands for the switch, over the swd control socket.

mod args;
mod client;
mod config_cmd;
mod ctx;
mod pfc_cmd;
mod render;
mod show_cmd;

use args::Args;
use ctx::{CliError, Ctx};

const USAGE: &str = "usage: mira-cli [--help] <command>

  config reload [file] | save
  config qos dscp-tc <dscp> <tc> [--map NAME]
  config scheduler <queue | port|queue | name> [--type STRICT|DWRR] [--weight N]
  config wred <profile> [--min B] [--max B] [--prob PCT] [--ecn on|off] [--wred on|off]
  config queue <queue | port|queue> [--wred-profile NAME|none] [--max-bytes B]
  config interface ip add|remove <port> <cidr>
  show interfaces status | interfaces counters | queue counters [port] | qos map dscp-tc
       scheduler | wred | ip route | arp | version | runningconfiguration  (all take --json)
  config pfcwd start|stop [--action drop|forward] [--detection-time MS] [--restoration-time MS] [port]
  config interface pfc priority <port> <prio> on|off
  config buffer profile add|set <name> --pool P --size B --dynamic-th N|--static-th B --xoff B --xon B --xon-offset B
  config buffer profile remove <name>
  config buffer pg|queue <[port|]range> --profile NAME|none
  show pfc counters [port] | priority-group watermark|persistent-watermark [headroom] [port]
       queue watermark|persistent-watermark [port] | buffer pool watermark | buffer information
       pfcwd config|stats [port]                           (all take --json)
  clear counters | clear watermarks [port]

Environment: MIRA_SWD_SOCKET (default /run/mira/swd.sock), MIRA_CONFIG (default /etc/mira/config_db.json)";

/// Dispatch one command line (without argv[0]).
pub fn run(ctx: &mut Ctx, tokens: &[String]) -> Result<(), CliError> {
    let a = Args::parse(tokens).map_err(CliError::Usage)?;
    if a.has("help") || a.pos.is_empty() {
        writeln!(ctx.out, "{USAGE}")?;
        return Ok(());
    }
    match a.pos[0].as_str() {
        "config" => config_cmd::run(ctx, &a),
        "show" => show_cmd::run(ctx, &a),
        "clear" => show_cmd::clear(ctx, &a),
        other => Err(CliError::Usage(format!(
            "unknown command {other:?}; try --help"
        ))),
    }
}

fn main() {
    let tokens: Vec<String> = std::env::args().skip(1).collect();
    let mut client = client::UnixClient {
        path: std::env::var("MIRA_SWD_SOCKET")
            .unwrap_or_else(|_| swd_config::control::SOCKET_PATH.into()),
    };
    let mut out = std::io::stdout().lock();
    let mut ctx = Ctx {
        client: &mut client,
        config_path: std::env::var("MIRA_CONFIG")
            .unwrap_or_else(|_| swd_config::DEFAULT_CONFIG_PATH.into())
            .into(),
        out: &mut out,
        sleep: std::thread::sleep,
    };
    match run(&mut ctx, &tokens) {
        Ok(()) => {}
        Err(CliError::Usage(m)) => {
            eprintln!("mira-cli: {m}");
            std::process::exit(2);
        }
        Err(CliError::Failed(m)) => {
            eprintln!("mira-cli: {m}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests;
