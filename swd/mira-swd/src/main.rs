// SPDX-License-Identifier: Apache-2.0
//! mira-swd: the switch data-plane daemon (P2 spike: IPv4 forwarding over AF_XDP, no QoS yet).
//!
//! Usage:
//!   mira-swd run [--ports eth1,eth2] [--shaper-mbps N] [--ecmp-seed N] [--stats-secs N]
//!   mira-swd check            load the embedded XDP object into the kernel and exit

mod ctl;
mod dp;
mod pkt;
mod port;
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
    shaper_mbps: u64,
    seed: u32,
    stats_secs: u64,
}

fn parse_opts(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        ports: Vec::new(),
        shaper_mbps: 0,
        seed: 0,
        stats_secs: 5,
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
            "--shaper-mbps" => o.shaper_mbps = val(a)?.parse().map_err(|e| format!("{a}: {e}"))?,
            "--ecmp-seed" => o.seed = val(a)?.parse().map_err(|e| format!("{a}: {e}"))?,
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

fn run(args: &[String]) -> Result<(), String> {
    let mut o = parse_opts(args)?;
    if o.ports.is_empty() {
        o.ports = auto_ports();
    }
    if o.ports.len() < 2 {
        return Err(format!(
            "need at least 2 ports (eth1..), found {:?}",
            o.ports
        ));
    }
    let mut ebpf = load()?;
    let mut ports = Vec::new();
    for name in &o.ports {
        let ifindex: u32 = sysfs(name, "ifindex")?
            .parse()
            .map_err(|e| format!("{name}: ifindex: {e}"))?;
        let mtu: u32 = sysfs(name, "mtu")?
            .parse()
            .map_err(|e| format!("{name}: mtu: {e}"))?;
        if mtu + 256 + 320 > port::FRAME {
            return Err(format!(
                "{name}: MTU {mtu} too large for native XDP (max {})",
                port::FRAME - 256 - 14
            ));
        }
        let mac = parse_mac(&sysfs(name, "address")?)?;
        ports.push(port::Port::open(name, ifindex, mac, o.shaper_mbps)?);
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
    {
        let mut xsks = XskMap::try_from(ebpf.map_mut("XSKS").ok_or("map XSKS missing")?)
            .map_err(|e| e.to_string())?;
        for p in &ports {
            xsks.set(p.ifindex, p.socket_fd(), 0)
                .map_err(|e| format!("XSKS set {}: {e}", p.name))?;
        }
    }
    let local4: BpfHashMap<_, u32, u8> =
        BpfHashMap::try_from(ebpf.take_map("LOCAL4").ok_or("map LOCAL4 missing")?)
            .map_err(|e| e.to_string())?;
    let nl = NetlinkSync::new().map_err(|e| format!("netlink: {e}"))?;

    // SAFETY: the handler only stores to an atomic.
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }
    let shared = Arc::new(dp::SharedFib::new());
    let (tx, rx) = sync_channel(1024);
    let counters: Vec<_> = ports
        .iter()
        .map(|p| (p.name.clone(), p.ctr.clone(), p.socket_fd()))
        .collect();
    println!(
        "swd: forwarding on {} ports, shaper {} Mb/s (0 = off), ecmp seed {}",
        ports.len(),
        o.shaper_mbps,
        o.seed
    );

    let ctl = {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("swd-ctl".into())
            .spawn(move || ctl::run(nl, local4, &shared, rx, &STOP))
            .map_err(|e| e.to_string())?
    };
    let seed = o.seed;
    let dp = {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("swd-dp".into())
            .spawn(move || dp::run(ports, &shared, seed, tx, &STOP))
            .map_err(|e| e.to_string())?
    };

    let mut tick = 0u64;
    while !STOP.load(Relaxed) && !dp.is_finished() {
        std::thread::sleep(Duration::from_millis(200));
        tick += 1;
        if o.stats_secs > 0 && tick.is_multiple_of(o.stats_secs * 5) {
            for (n, c, fd) in &counters {
                println!(
                    "swd: {n} rx {}p/{}B tx {}p/{}B drops parse={} no_route={} no_port={} hairpin={} neigh_miss={} tx_full={} full_batches={} dp_busy={}/{} xsk[{}]",
                    c.rx_packets.load(Relaxed),
                    c.rx_bytes.load(Relaxed),
                    c.tx_packets.load(Relaxed),
                    c.tx_bytes.load(Relaxed),
                    c.drop_parse.load(Relaxed),
                    c.drop_no_route.load(Relaxed),
                    c.drop_no_port.load(Relaxed),
                    c.drop_hairpin.load(Relaxed),
                    c.drop_neigh_miss.load(Relaxed),
                    c.drop_tx_full.load(Relaxed),
                    c.full_batches.load(Relaxed),
                    c.loops_busy.load(Relaxed),
                    c.loops_idle.load(Relaxed),
                    xsk_stats(*fd),
                );
            }
        }
    }
    STOP.store(true, Relaxed);
    let _ = dp.join();
    let _ = ctl.join();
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
