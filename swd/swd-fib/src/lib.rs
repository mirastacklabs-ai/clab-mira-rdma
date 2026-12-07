// SPDX-License-Identifier: Apache-2.0
//! FIB for swd: LPM table, neighbour table and ECMP hash (all pure), and the kernel state they are built from.
//! The kernel is read through the [`KernelSync`] trait; [`nl::NetlinkSync`] is the netlink implementation.
//! Addresses are host-order `u32`.

pub mod ecmp;
pub mod fib;
pub mod nl;

pub use ecmp::{FiveTuple, HashFields, ecmp_hash, ecmp_hash_fields, ecmp_pick};
pub use fib::{Fib, Lpm};

use std::{io, time::Duration};

/// A kernel network interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub ifindex: u32,
    pub name: String,
    pub mac: [u8; 6],
    pub mtu: u32,
    pub up: bool,
}

/// An IPv4 address assigned to an interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Addr {
    pub ifindex: u32,
    pub addr: u32,
    pub prefix_len: u8,
}

/// One next hop of a route; `gw == None` means the destination is on-link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NextHop {
    pub gw: Option<u32>,
    pub ifindex: u32,
}

/// An IPv4 unicast route of the main table (multipath routes have several next hops).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub dst: u32,
    pub prefix_len: u8,
    pub metric: u32,
    pub nexthops: Vec<NextHop>,
}

/// An IPv4 neighbour with a known link-layer address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Neigh {
    pub ifindex: u32,
    pub ip: u32,
    pub mac: [u8; 6],
}

/// Everything swd reads from the kernel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KernelState {
    pub links: Vec<Link>,
    pub addrs: Vec<Addr>,
    pub routes: Vec<Route>,
    pub neighs: Vec<Neigh>,
}

/// Source of kernel state (netlink in production, a fake in tests).
pub trait KernelSync {
    /// Read a full, consistent-enough snapshot.
    fn snapshot(&mut self) -> io::Result<KernelState>;
    /// Block up to `timeout` for a change notification. `Ok(true)` if something changed (or events were lost).
    fn wait_change(&mut self, timeout: Duration) -> io::Result<bool>;
    /// Ask the kernel to resolve `ip` on `ifindex` (neighbour miss).
    fn resolve(&mut self, ifindex: u32, ip: u32) -> io::Result<()>;
}
