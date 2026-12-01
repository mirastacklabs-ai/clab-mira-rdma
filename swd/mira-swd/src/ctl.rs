// SPDX-License-Identifier: Apache-2.0
//! Control thread: keeps the FIB snapshot and the XDP local-address map in sync with the kernel (netlink), serves
//! neighbour-resolution requests from the data plane (rate limited) and re-probes neighbours periodically.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::Receiver,
    },
    time::{Duration, Instant},
};

use aya::maps::{HashMap as BpfHashMap, MapData};
use swd_fib::{Fib, KernelSync};

use crate::shared::SharedFib;

const RESOLVE_INTERVAL: Duration = Duration::from_millis(100);
const RESYNC_INTERVAL: Duration = Duration::from_secs(5);

/// Network-byte-order key as the XDP program reads it.
fn map_key(addr: u32) -> u32 {
    u32::from_ne_bytes(addr.to_be_bytes())
}

/// Kernel state -> FIB snapshot + LOCAL4 map. `local` holds the addresses that are really in the map.
pub fn sync_once(
    nl: &mut impl KernelSync,
    local4: &mut BpfHashMap<MapData, u32, u8>,
    local: &mut HashSet<u32>,
    shared: &SharedFib,
) -> Result<swd_fib::KernelState, String> {
    let st = nl
        .snapshot()
        .map_err(|e| format!("netlink snapshot: {e}"))?;
    let now: HashSet<u32> = st.addrs.iter().map(|a| a.addr).collect();
    for a in now.difference(&local.clone()) {
        // Only record the address once the map insert succeeded, so a failure is retried on the next sync.
        match local4.insert(&map_key(*a), &1, 0) {
            Ok(()) => {
                local.insert(*a);
            }
            Err(e) => eprintln!("swd: local4 insert: {e}"),
        }
    }
    for a in local.clone().difference(&now) {
        if local4.remove(&map_key(*a)).is_ok() {
            local.remove(a);
        }
    }
    shared.publish(Fib::build(&st), st.clone());
    Ok(st)
}

pub fn run(
    mut nl: impl KernelSync,
    mut local4: BpfHashMap<MapData, u32, u8>,
    mut local: HashSet<u32>,
    shared: &SharedFib,
    resolve: Receiver<(u32, u32)>,
    stop: &AtomicBool,
) {
    let mut last_resolve: HashMap<(u32, u32), Instant> = HashMap::new();
    let mut dirty = true;
    let mut backoff = Duration::from_millis(50);
    let mut last_sync = Instant::now();
    let mut last_probe = Instant::now();
    while !stop.load(Relaxed) {
        for (ifindex, ip) in resolve.try_iter().collect::<Vec<_>>() {
            let due = last_resolve
                .get(&(ifindex, ip))
                .is_none_or(|t| t.elapsed() >= RESOLVE_INTERVAL);
            if due {
                last_resolve.insert((ifindex, ip), Instant::now());
                if let Err(e) = nl.resolve(ifindex, ip) {
                    eprintln!("swd: neighbour resolve request failed: {e}");
                }
            }
        }
        if last_resolve.len() > 4096 {
            last_resolve.retain(|_, t| t.elapsed() < RESOLVE_INTERVAL);
        }
        if last_sync.elapsed() >= RESYNC_INTERVAL {
            dirty = true; // periodic resync catches anything an event notification missed
        }
        if dirty {
            match sync_once(&mut nl, &mut local4, &mut local, shared) {
                Ok(st) => {
                    dirty = false;
                    backoff = Duration::from_millis(50);
                    last_sync = Instant::now();
                    // Re-probe known neighbours (a STALE entry keeps an old MAC after a peer restarted).
                    if last_probe.elapsed() >= RESYNC_INTERVAL {
                        last_probe = Instant::now();
                        for n in &st.neighs {
                            let _ = nl.resolve(n.ifindex, n.ip);
                        }
                    }
                }
                Err(e) => {
                    eprintln!("swd: {e}; retrying in {backoff:?}");
                    std::thread::sleep(backoff);
                    backoff = (backoff * 2).min(Duration::from_secs(2));
                }
            }
        }
        match nl.wait_change(Duration::from_millis(10)) {
            Ok(true) => {
                std::thread::sleep(Duration::from_millis(3)); // coalesce bursts
                dirty = true;
            }
            Ok(false) => {}
            Err(e) => {
                eprintln!("swd: netlink wait failed: {e}");
                dirty = true;
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}
