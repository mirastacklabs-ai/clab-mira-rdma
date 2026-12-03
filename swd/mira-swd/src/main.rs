// SPDX-License-Identifier: Apache-2.0
//! mira-swd: the switch data-plane daemon (P2 spike: IPv4 forwarding over AF_XDP, no QoS yet).
//!
//! Usage:
//!   mira-swd run [--ports eth1,eth2] [--shaper-mbps N] [--ecmp-seed N] [--stats-secs N]
//!   mira-swd check            load the embedded XDP object into the kernel and exit

mod cfg;
mod control;
mod ctl;
mod dp;
mod lossless;
mod metrics;
mod pkt;
mod port;
mod shared;
mod xsk;

use std::{
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::sync_channel,
    },
    time::Duration,
};

use aya::{
    Ebpf,
    maps::{HashMap as BpfHashMap, XskMap},
    programs::{Xdp, XdpMode},
};
use swd_fib::nl::NetlinkSync;

/// XDP object embedded at build time (empty unless SWD_EBPF_OBJ was set; see build.rs).
static XDP_OBJ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/swd-xdp.o"));

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Relaxed);
}

fn load() -> Result<Ebpf, String> {
    if XDP_OBJ.is_empty() {
        return Err(
            "no XDP object embedded: build with `make swd-build` (sets SWD_EBPF_OBJ)".into(),
        );
    }
    Ebpf::load(XDP_OBJ).map_err(|e| format!("loading XDP object: {e}"))
}

struct Opts {
    ports: Vec<String>,
    /// Override of the generated config's port speed (`0` = effectively unshaped); benchmarks use it.
    shaper_mbps: Option<u64>,
    seed: Option<u32>,
    stats_secs: u64,
}

fn parse_opts(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        ports: Vec::new(),
        shaper_mbps: None,
        seed: None,
        stats_secs: 0,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |n: &str| it.next().cloned().ok_or(format!("{n} needs a value"));
        match a.as_str() {
            "--ports" => {
                o.ports = val(a)?
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            }
            "--shaper-mbps" => {
                o.shaper_mbps = Some(val(a)?.parse().map_err(|e| format!("{a}: {e}"))?)
            }
            "--ecmp-seed" => o.seed = Some(val(a)?.parse().map_err(|e| format!("{a}: {e}"))?),
            "--stats-secs" => o.stats_secs = val(a)?.parse().map_err(|e| format!("{a}: {e}"))?,
            _ => return Err(format!("unknown option {a}")),
        }
    }
    Ok(o)
}

/// ethN ports (N >= 1) present in the netns, in numeric order.
fn auto_ports() -> Vec<String> {
    let mut v: Vec<(u32, String)> = std::fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            let k: u32 = n.strip_prefix("eth")?.parse().ok()?;
            (k >= 1).then_some((k, n))
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, n)| n).collect()
}

fn sysfs(port: &str, f: &str) -> Result<String, String> {
    std::fs::read_to_string(format!("/sys/class/net/{port}/{f}"))
        .map(|s| s.trim().to_string())
        .map_err(|e| format!("{port}: {f}: {e}"))
}

fn parse_mac(s: &str) -> Result<[u8; 6], String> {
    let b: Vec<u8> = s
        .split(':')
        .filter_map(|x| u8::from_str_radix(x, 16).ok())
        .collect();
    b.try_into().map_err(|_| format!("bad MAC {s}"))
}

fn env_num<T: std::str::FromStr>(name: &str) -> Result<Option<T>, String> {
    match std::env::var(name) {
        Ok(v) if !v.is_empty() => v
            .parse()
            .map(Some)
            .map_err(|_| format!("{name}={v:?} is not a number")),
        _ => Ok(None),
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let o = parse_opts(args)?;
    let cfg_path =
        std::env::var("MIRA_CONFIG").unwrap_or_else(|_| swd_config::DEFAULT_CONFIG_PATH.into());
    let mut db = match cfg::load_db(std::path::Path::new(&cfg_path))? {
        Some(db) => {
            println!("swd: config loaded from {cfg_path}");
            db
        }
        None => {
            let aliases = if o.ports.is_empty() {
                auto_ports()
            } else {
                o.ports.clone()
            };
            let speed = match o.shaper_mbps {
                Some(0) => 1_000_000,
                Some(n) => n,
                None => env_num("MIRA_PORT_SPEED")?.unwrap_or(1000),
            };
            let mtu = match env_num("MIRA_PORT_MTU")? {
                Some(m) => m,
                None => aliases
                    .first()
                    .and_then(|a| sysfs(a, "mtu").ok()?.parse().ok())
                    .unwrap_or(1500),
            };
            println!(
                "swd: no {cfg_path}: generated defaults for {aliases:?} at {speed} Mb/s, MTU {mtu}"
            );
            let db = cfg::default_db(&aliases, speed, mtu)?;
            // Reference copy for `mira-cli config reload /run/mira/config_db.default.json` (tests, `reset`).
            let _ = std::fs::create_dir_all("/run/mira");
            let _ = std::fs::write("/run/mira/config_db.default.json", db.to_json_string());
            db
        }
    };
    if let Some(seed) = o.seed {
        db.ecmp.entry("global".into()).or_default().hash_seed = Some(seed.to_string());
    }
    let eff = db.validate().map_err(|e| format!("config: {e}"))?;
    if eff.ports.len() < 2 {
        return Err(format!(
            "need at least 2 ports (eth1..), config has {}",
            eff.ports.len()
        ));
    }
    let mut applied = std::collections::HashSet::new();
    cfg::apply_kernel(&eff, &mut applied)?;

    let mut ebpf = load()?;
    // One XSK per port on rx queue 0 (the XSKS map is keyed by ifindex): refuse multi-queue ports.
    for pc in &eff.ports {
        let rxq = std::fs::read_dir(format!("/sys/class/net/{}/queues", pc.alias))
            .map(|d| {
                d.flatten()
                    .filter(|e| e.file_name().to_string_lossy().starts_with("rx-"))
                    .count()
            })
            .unwrap_or(1);
        if rxq != 1 {
            return Err(format!(
                "{}: {rxq} RX queues; swd binds queue 0 only (run `ethtool -L {} combined 1`)",
                pc.alias, pc.alias
            ));
        }
    }
    let mut ports = Vec::new();
    for pc in &eff.ports {
        let name = &pc.alias;
        let ifindex: u32 = sysfs(name, "ifindex")?
            .parse()
            .map_err(|e| format!("{name}: ifindex: {e}"))?;
        if pc.mtu + 256 + 320 > port::FRAME {
            return Err(format!(
                "{name}: MTU {} too large for native XDP (max {})",
                pc.mtu,
                port::FRAME - 256 - 320
            ));
        }
        let mac = parse_mac(&sysfs(name, "address")?)?;
        ports.push(port::Port::open(name, ifindex, mac)?);
    }
    {
        let prog: &mut Xdp = ebpf
            .program_mut("swd_xdp")
            .ok_or("program swd_xdp not found in object")?
            .try_into()
            .map_err(|e| format!("swd_xdp is not an XDP program: {e}"))?;
        prog.load().map_err(|e| format!("kernel load: {e}"))?;
        for p in &ports {
            let cname = std::ffi::CString::new(p.name.as_str()).map_err(|e| e.to_string())?;
            match prog.attach(&cname, XdpMode::Driver) {
                Ok(_) => println!("swd: {}: XDP attached (native)", p.name),
                Err(e) => {
                    eprintln!(
                        "swd: {}: native XDP failed ({e}); falling back to generic",
                        p.name
                    );
                    prog.attach(&cname, XdpMode::Skb)
                        .map_err(|e| format!("attach {}: {e}", p.name))?;
                }
            }
        }
    }
    let local4: BpfHashMap<_, u32, u8> =
        BpfHashMap::try_from(ebpf.take_map("LOCAL4").ok_or("map LOCAL4 missing")?)
            .map_err(|e| e.to_string())?;
    let nl = NetlinkSync::new().map_err(|e| format!("netlink: {e}"))?;

    // Local addresses must be in the map before any traffic is redirected to userspace (never forward them).
    let mut local4 = local4;
    let mut nl = nl;
    let mut local = std::collections::HashSet::new();
    let fibs = shared::SharedFib::new();
    ctl::sync_once(&mut nl, &mut local4, &mut local, &fibs)?;
    {
        let mut xsks = XskMap::try_from(ebpf.map_mut("XSKS").ok_or("map XSKS missing")?)
            .map_err(|e| e.to_string())?;
        for p in &ports {
            xsks.set(p.ifindex, p.socket_fd(), 0)
                .map_err(|e| format!("XSKS set {}: {e}", p.name))?;
        }
    }
    // SAFETY: the handler only stores to an atomic.
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }
    let metas: Vec<_> = eff
        .ports
        .iter()
        .zip(&ports)
        .map(|(pc, p)| shared::PortMeta {
            name: pc.name.clone(),
            alias: pc.alias.clone(),
            ifindex: p.ifindex,
            ctr: p.ctr.clone(),
            xsk_fd: p.socket_fd(),
        })
        .collect();
    let eff_arc = Arc::new(eff.clone());
    let shared = Arc::new(shared::Shared::new(metas));
    let (tx, rx) = sync_channel(1024);
    println!(
        "swd: forwarding on {} ports ({}), ecmp seed {}",
        ports.len(),
        eff.ports
            .iter()
            .map(|p| format!("{}={}Mb/s", p.name, p.speed_mbps))
            .collect::<Vec<_>>()
            .join(" "),
        eff.ecmp.hash_seed
    );

    let ctl_t = {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("swd-ctl".into())
            .spawn(move || ctl::run(nl, local4, local, &shared.fib, rx, &STOP))
            .map_err(|e| e.to_string())?
    };
    let dp_t = {
        let shared = shared.clone();
        let eff = eff_arc.clone();
        std::thread::Builder::new()
            .name("swd-dp".into())
            .spawn(move || dp::run(ports, eff, &shared, tx, &STOP))
            .map_err(|e| e.to_string())?
    };
    let control = Arc::new(control::Control::new(
        shared.clone(),
        db,
        eff_arc.clone(),
        applied,
    ));
    let sock = std::env::var("MIRA_SWD_SOCKET")
        .unwrap_or_else(|_| swd_config::control::SOCKET_PATH.into());
    let sock_t = {
        let c = control.clone();
        std::thread::Builder::new()
            .name("swd-sock".into())
            .spawn(move || {
                if let Err(e) = control::serve(c, &sock, &STOP) {
                    eprintln!("swd: control socket: {e}");
                }
            })
            .map_err(|e| e.to_string())?
    };
    let met_t = {
        let c = control.clone();
        std::thread::Builder::new()
            .name("swd-metrics".into())
            .spawn(move || {
                if let Err(e) = metrics::serve(c, "0.0.0.0:9101", &STOP) {
                    eprintln!("swd: metrics: {e}");
                }
            })
            .map_err(|e| e.to_string())?
    };

    let mut tick = 0u64;
    while !STOP.load(Relaxed) && !dp_t.is_finished() {
        std::thread::sleep(Duration::from_millis(200));
        tick += 1;
        if o.stats_secs > 0 && tick.is_multiple_of(o.stats_secs * 5) {
            for p in &shared.ports {
                let c = &p.ctr;
                println!(
                    "swd: {} rx {}p/{}B tx {}p/{}B drops parse={} no_route={} no_port={} hairpin={} neigh_miss={} xsk[{}]",
                    p.alias,
                    c.rx_packets.load(Relaxed),
                    c.rx_bytes.load(Relaxed),
                    c.tx_packets.load(Relaxed),
                    c.tx_bytes.load(Relaxed),
                    c.drop_parse.load(Relaxed),
                    c.drop_no_route.load(Relaxed),
                    c.drop_no_port.load(Relaxed),
                    c.drop_hairpin.load(Relaxed),
                    c.drop_neigh_miss.load(Relaxed),
                    xsk_stats(p.xsk_fd),
                );
            }
        }
    }
    STOP.store(true, Relaxed);
    for t in [dp_t, ctl_t, sock_t, met_t] {
        let _ = t.join();
    }
    println!("swd: stopped");
    drop(ebpf); // detaches XDP
    Ok(())
}

/// Kernel AF_XDP socket statistics (getsockopt XDP_STATISTICS) as a short string.
fn xsk_stats(fd: i32) -> String {
    const SOL_XDP: libc::c_int = 283;
    const XDP_STATISTICS: libc::c_int = 7;
    let mut v = [0u64; 6]; // rx_dropped, rx_invalid, tx_invalid, rx_ring_full, fill_empty, tx_empty
    let mut len = std::mem::size_of_val(&v) as libc::socklen_t;
    // SAFETY: v is a valid buffer of `len` bytes.
    let rc =
        unsafe { libc::getsockopt(fd, SOL_XDP, XDP_STATISTICS, v.as_mut_ptr().cast(), &mut len) };
    if rc != 0 {
        return "n/a".into();
    }
    format!(
        "rx_dropped={} rx_ring_full={} fill_empty={} tx_invalid={}",
        v[0], v[3], v[4], v[2]
    )
}

fn check() -> Result<(), String> {
    let mut ebpf = load()?;
    let prog: &mut Xdp = ebpf
        .program_mut("swd_xdp")
        .ok_or("program swd_xdp not found in object")?
        .try_into()
        .map_err(|e| format!("swd_xdp is not an XDP program: {e}"))?;
    prog.load().map_err(|e| format!("kernel load: {e}"))?;
    println!("swd_xdp loaded OK");
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.split_first() {
        Some((c, rest)) if c == "run" => run(rest),
        Some((c, _)) if c == "check" => check(),
        _ => Err(
            "usage: mira-swd run [--ports eth1,eth2] [--shaper-mbps N] [--ecmp-seed N] | check"
                .into(),
        ),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mira-swd: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn placeholder_refuses_to_start() {
        // Unit tests build without SWD_EBPF_OBJ; when it is set, the object must be non-empty.
        assert_eq!(
            super::XDP_OBJ.is_empty(),
            std::env::var_os("SWD_EBPF_OBJ").is_none()
        );
    }

    #[test]
    fn mac_parse() {
        assert_eq!(
            super::parse_mac("02:42:ac:11:00:02").unwrap(),
            [2, 0x42, 0xac, 0x11, 0, 2]
        );
        assert!(super::parse_mac("zz").is_err());
    }
}
