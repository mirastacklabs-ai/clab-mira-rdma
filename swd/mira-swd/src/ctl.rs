// SPDX-License-Identifier: Apache-2.0
//! Control thread: keeps the FIB snapshot and the XDP local-address map in sync with the kernel (netlink) and
//! serves neighbour-resolution requests from the data plane (rate limited).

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

/// Network-byte-order key as the XDP program reads it.
fn map_key(addr: u32) -> u32 {
    u32::from_ne_bytes(addr.to_be_bytes())
}

pub fn run(
    mut nl: impl KernelSync,
    mut local4: BpfHashMap<MapData, u32, u8>,
    shared: &SharedFib,
    resolve: Receiver<(u32, u32)>,
    stop: &AtomicBool,
) {
    let mut local: HashSet<u32> = HashSet::new();
    let mut last_resolve: HashMap<(u32, u32), Instant> = HashMap::new();
    let mut dirty = true;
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
        if dirty {
            match nl.snapshot() {
                Ok(st) => {
                    let now: HashSet<u32> = st.addrs.iter().map(|a| a.addr).collect();
                    for a in now.difference(&local) {
                        if let Err(e) = local4.insert(&map_key(*a), &1, 0) {
                            eprintln!("swd: local4 insert: {e}");
                        }
                    }
                    for a in local.difference(&now) {
                        let _ = local4.remove(&map_key(*a));
                    }
                    local = now;
                    shared.publish(Fib::build(&st), st);
                }
                Err(e) => eprintln!("swd: netlink snapshot failed: {e}"),
            }
            dirty = false;
        }
        match nl.wait_change(Duration::from_millis(10)) {
            Ok(true) => {
                std::thread::sleep(Duration::from_millis(3)); // coalesce bursts
                dirty = true;
            }
            Ok(false) => {}
            Err(e) => {
                eprintln!("swd: netlink wait failed: {e}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}
