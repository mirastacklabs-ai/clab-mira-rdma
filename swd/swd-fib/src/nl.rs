// SPDX-License-Identifier: Apache-2.0
//! Netlink (NETLINK_ROUTE) implementation of [`KernelSync`]: full dumps of links, IPv4 addresses, IPv4 routes
//! (incl. multipath) and IPv4 neighbours, plus a multicast subscription that only signals "something changed".
//! The wire parsing is pure and fuzzed; the socket code is a thin layer over libc.

use std::{io, time::Duration};

use crate::{Addr, KernelState, KernelSync, Link, Neigh, NextHop, Route};

const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
const RTM_NEWLINK: u16 = 16;
const RTM_GETLINK: u16 = 18;
const RTM_NEWADDR: u16 = 20;
const RTM_GETADDR: u16 = 22;
const RTM_NEWROUTE: u16 = 24;
const RTM_GETROUTE: u16 = 26;
const RTM_NEWNEIGH: u16 = 28;
const RTM_GETNEIGH: u16 = 30;
const NLM_F_REQUEST: u16 = 0x1;
const NLM_F_REPLACE: u16 = 0x100;
const NLM_F_DUMP: u16 = 0x300;
const NLM_F_CREATE: u16 = 0x400;
const NTF_USE: u8 = 0x01;
const MAIN_TABLE: u32 = 254;
const RTN_UNICAST: u8 = 1;
const NUD_VALID_MAC: u16 = 0x02 | 0x04 | 0x08 | 0x10 | 0x40 | 0x80;
const IFF_UP: u32 = 1;
const NLM_F_DUMP_INTR: u16 = 0x10;
const RTNH_F_DEAD: u32 = 1;
const RTNH_F_LINKDOWN: u32 = 16;

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_ne_bytes(b.get(o..o + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn be32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn align4(n: usize) -> usize {
    (n + 3) & !3
}

/// Iterate `(type, payload)` of a netlink attribute stream.
fn attrs(mut b: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let len = usize::from(u16_at(b, 0)?);
        let ty = u16_at(b, 2)? & 0x3fff;
        if len < 4 || len > b.len() {
            return None;
        }
        let data = &b[4..len];
        b = &b[align4(len).min(b.len())..];
        Some((ty, data))
    })
}

fn mac6(d: &[u8]) -> Option<[u8; 6]> {
    d.get(..6)?.try_into().ok()
}

fn parse_link(p: &[u8], st: &mut KernelState) -> Option<()> {
    // ifinfomsg: family u8, pad u8, type u16, index i32, flags u32, change u32
    let ifindex = u32_at(p, 4)?;
    let flags = u32_at(p, 8)?;
    let (mut name, mut mac, mut mtu) = (String::new(), [0u8; 6], 0);
    for (t, d) in attrs(p.get(16..)?) {
        match t {
            1 => mac = mac6(d).unwrap_or(mac),
            3 => name = String::from_utf8_lossy(d.split(|&c| c == 0).next()?).into_owned(),
            4 => mtu = u32_at(d, 0)?,
            _ => {}
        }
    }
    st.links.push(Link {
        ifindex,
        name,
        mac,
        mtu,
        up: flags & IFF_UP != 0,
    });
    Some(())
}

fn parse_addr(p: &[u8], st: &mut KernelState) -> Option<()> {
    // ifaddrmsg: family, prefixlen, flags, scope, index u32
    if *p.first()? != libc::AF_INET as u8 {
        return None;
    }
    let (prefix_len, ifindex) = (*p.get(1)?, u32_at(p, 4)?);
    let mut addr = None;
    for (t, d) in attrs(p.get(8..)?) {
        match t {
            1 if addr.is_none() => addr = be32_at(d, 0),
            2 => addr = be32_at(d, 0), // IFA_LOCAL wins
            _ => {}
        }
    }
    st.addrs.push(Addr {
        ifindex,
        addr: addr?,
        prefix_len,
    });
    Some(())
}

fn parse_route(p: &[u8], st: &mut KernelState) -> Option<()> {
    // rtmsg: family, dst_len, src_len, tos, table, protocol, scope, type, flags u32
    if *p.first()? != libc::AF_INET as u8 || *p.get(7)? != RTN_UNICAST {
        return None;
    }
    let prefix_len = *p.get(1)?;
    if prefix_len > 32 {
        return None;
    }
    let rtm_flags = u32_at(p, 8)?;
    if rtm_flags & (RTNH_F_DEAD | RTNH_F_LINKDOWN) != 0 {
        return None;
    }
    let mut table = u32::from(*p.get(4)?);
    let (mut dst, mut metric, mut gw, mut oif) = (0, 0, None, None);
    let mut hops = Vec::new();
    for (t, d) in attrs(p.get(12..)?) {
        match t {
            1 => dst = be32_at(d, 0)?,
            4 => oif = u32_at(d, 0),
            5 => gw = be32_at(d, 0),
            6 => metric = u32_at(d, 0)?,
            15 => table = u32_at(d, 0)?,
            9 => {
                // rtnexthop: len u16, flags u8, hops u8, ifindex i32, then attributes
                let mut m = d;
                while let Some(len) = u16_at(m, 0)
                    .map(usize::from)
                    .filter(|&l| l >= 8 && l <= m.len())
                {
                    let ifindex = u32_at(m, 4)?;
                    let hop_flags = u32::from(*m.get(2)?);
                    if hop_flags & (RTNH_F_DEAD | RTNH_F_LINKDOWN) != 0 {
                        m = &m[align4(len).min(m.len())..];
                        continue;
                    }
                    let g = attrs(&m[8..len])
                        .find(|(t, _)| *t == 5)
                        .and_then(|(_, d)| be32_at(d, 0));
                    hops.push(NextHop { gw: g, ifindex });
                    m = &m[align4(len).min(m.len())..];
                }
            }
            _ => {}
        }
    }
    if table != MAIN_TABLE {
        return None;
    }
    if hops.is_empty() {
        hops.push(NextHop { gw, ifindex: oif? });
    }
    st.routes.push(Route {
        dst,
        prefix_len,
        metric,
        nexthops: hops,
    });
    Some(())
}

fn parse_neigh(p: &[u8], st: &mut KernelState) -> Option<()> {
    // ndmsg: family, pad1, pad2 u16, ifindex i32, state u16, flags u8, type u8
    if *p.first()? != libc::AF_INET as u8 {
        return None;
    }
    let (ifindex, state) = (u32_at(p, 4)?, u16_at(p, 8)?);
    let (mut ip, mut mac) = (None, None);
    for (t, d) in attrs(p.get(12..)?) {
        match t {
            1 => ip = be32_at(d, 0),
            2 => mac = mac6(d),
            _ => {}
        }
    }
    if state & NUD_VALID_MAC != 0 {
        st.neighs.push(Neigh {
            ifindex,
            ip: ip?,
            mac: mac?,
        });
    }
    Some(())
}

/// Parse a buffer of netlink messages into `st`. Returns `Ok(true)` once NLMSG_DONE was seen.
/// Malformed or irrelevant messages are skipped; a kernel error message becomes `Err`.
pub fn parse_messages(mut b: &[u8], st: &mut KernelState) -> io::Result<bool> {
    while let Some(len) = u32_at(b, 0).map(|l| l as usize) {
        if len < 16 || len > b.len() {
            break;
        }
        let ty = u16_at(b, 4).unwrap_or(0);
        let flags = u16_at(b, 6).unwrap_or(0);
        let payload = &b[16..len];
        if flags & NLM_F_DUMP_INTR != 0 {
            return Err(io::Error::from_raw_os_error(libc::EINTR));
        }
        match ty {
            NLMSG_DONE => {
                let code = i32::from_ne_bytes(
                    payload
                        .get(..4)
                        .and_then(|s| s.try_into().ok())
                        .unwrap_or([0; 4]),
                );
                return if code < 0 {
                    Err(io::Error::from_raw_os_error(-code))
                } else {
                    Ok(true)
                };
            }
            NLMSG_ERROR => {
                let code = i32::from_ne_bytes(
                    payload
                        .get(..4)
                        .and_then(|s| s.try_into().ok())
                        .unwrap_or([0; 4]),
                );
                if code != 0 {
                    return Err(io::Error::from_raw_os_error(-code));
                }
            }
            RTM_NEWLINK => drop(parse_link(payload, st)),
            RTM_NEWADDR => drop(parse_addr(payload, st)),
            RTM_NEWROUTE => drop(parse_route(payload, st)),
            RTM_NEWNEIGH => drop(parse_neigh(payload, st)),
            _ => {}
        }
        b = &b[align4(len).min(b.len())..];
    }
    Ok(false)
}

fn header(ty: u16, flags: u16, seq: u32, payload: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(16 + payload.len());
    m.extend_from_slice(&((16 + payload.len()) as u32).to_ne_bytes());
    m.extend_from_slice(&ty.to_ne_bytes());
    m.extend_from_slice(&flags.to_ne_bytes());
    m.extend_from_slice(&seq.to_ne_bytes());
    m.extend_from_slice(&0u32.to_ne_bytes());
    m.extend_from_slice(payload);
    m
}

/// A dump request for one message class; `family_body_len` is the size of the class' fixed header.
fn dump_request(ty: u16, family: u8, body_len: usize, seq: u32) -> Vec<u8> {
    let mut body = vec![0u8; body_len];
    body[0] = family;
    header(ty, NLM_F_REQUEST | NLM_F_DUMP, seq, &body)
}

/// RTM_NEWNEIGH with NTF_USE: make the kernel start resolving `ip` on `ifindex`.
pub fn neigh_use_request(ifindex: u32, ip: u32, seq: u32) -> Vec<u8> {
    let mut body = vec![0u8; 12];
    body[0] = libc::AF_INET as u8;
    body[4..8].copy_from_slice(&ifindex.to_ne_bytes());
    body[10] = NTF_USE;
    body.extend_from_slice(&8u16.to_ne_bytes());
    body.extend_from_slice(&1u16.to_ne_bytes()); // NDA_DST
    body.extend_from_slice(&ip.to_be_bytes());
    header(
        RTM_NEWNEIGH,
        NLM_F_REQUEST | NLM_F_CREATE | NLM_F_REPLACE,
        seq,
        &body,
    )
}

struct Fd(libc::c_int);
impl Drop for Fd {
    fn drop(&mut self) {
        // SAFETY: we own the descriptor.
        unsafe { libc::close(self.0) };
    }
}

fn nl_socket(groups: u32) -> io::Result<Fd> {
    // SAFETY: plain syscalls with valid arguments; the fd is wrapped immediately.
    unsafe {
        let fd = libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            libc::NETLINK_ROUTE,
        );
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = Fd(fd);
        let mut sa: libc::sockaddr_nl = std::mem::zeroed();
        sa.nl_family = libc::AF_NETLINK as u16;
        sa.nl_groups = groups;
        let rc = libc::bind(
            fd.0,
            (&raw const sa).cast(),
            std::mem::size_of::<libc::sockaddr_nl>() as u32,
        );
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(fd)
    }
}

fn send(fd: &Fd, msg: &[u8]) -> io::Result<()> {
    // SAFETY: msg is a valid buffer for the duration of the call.
    let n = unsafe { libc::send(fd.0, msg.as_ptr().cast(), msg.len(), 0) };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Receive one datagram into `buf`; `Ok(0)` on EAGAIN with `nonblock`.
fn recv(fd: &Fd, buf: &mut [u8], nonblock: bool) -> io::Result<usize> {
    let flags = if nonblock { libc::MSG_DONTWAIT } else { 0 };
    // SAFETY: buf is valid for writes of its length.
    let n = unsafe { libc::recv(fd.0, buf.as_mut_ptr().cast(), buf.len(), flags) };
    if n >= 0 {
        return Ok(n as usize);
    }
    let e = io::Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::EAGAIN) => Ok(0),
        _ => Err(e),
    }
}

/// Netlink-backed kernel state source.
pub struct NetlinkSync {
    req: Fd,
    events: Fd,
    seq: u32,
    buf: Vec<u8>,
}

impl NetlinkSync {
    pub fn new() -> io::Result<Self> {
        // RTMGRP_LINK | RTMGRP_NEIGH | RTMGRP_IPV4_IFADDR | RTMGRP_IPV4_ROUTE
        let events = nl_socket(0x1 | 0x4 | 0x10 | 0x40)?;
        Ok(NetlinkSync {
            req: nl_socket(0)?,
            events,
            seq: 1,
            buf: vec![0; 1 << 17],
        })
    }

    fn dump(&mut self, ty: u16, body_len: usize, st: &mut KernelState) -> io::Result<()> {
        // A dump interrupted by a concurrent change (NLM_F_DUMP_INTR) is inconsistent: start over.
        for _ in 0..4 {
            let mut part = KernelState::default();
            match self.dump_once(ty, body_len, &mut part) {
                Ok(()) => {
                    st.links.append(&mut part.links);
                    st.addrs.append(&mut part.addrs);
                    st.routes.append(&mut part.routes);
                    st.neighs.append(&mut part.neighs);
                    return Ok(());
                }
                Err(e) if e.raw_os_error() == Some(libc::EINTR) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("netlink dump kept being interrupted"))
    }

    fn dump_once(&mut self, ty: u16, body_len: usize, st: &mut KernelState) -> io::Result<()> {
        self.seq = self.seq.wrapping_add(1);
        // Drop leftovers (e.g. errors of earlier fire-and-forget requests).
        while recv(&self.req, &mut self.buf, true)? > 0 {}
        send(
            &self.req,
            &dump_request(ty, libc::AF_INET as u8, body_len, self.seq),
        )?;
        loop {
            let n = recv(&self.req, &mut self.buf, false)?;
            if parse_messages(&self.buf[..n], st)? {
                return Ok(());
            }
        }
    }
}

impl KernelSync for NetlinkSync {
    fn snapshot(&mut self) -> io::Result<KernelState> {
        let mut st = KernelState::default();
        self.dump(RTM_GETLINK, 16, &mut st)?;
        self.dump(RTM_GETADDR, 8, &mut st)?;
        self.dump(RTM_GETROUTE, 12, &mut st)?;
        self.dump(RTM_GETNEIGH, 12, &mut st)?;
        Ok(st)
    }

    fn wait_change(&mut self, timeout: Duration) -> io::Result<bool> {
        let mut p = libc::pollfd {
            fd: self.events.0,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: p is a valid pollfd.
        let rc = unsafe { libc::poll(&mut p, 1, timeout.as_millis().min(i32::MAX as u128) as i32) };
        if rc < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::Interrupted {
                Ok(false)
            } else {
                Err(e)
            };
        }
        let mut changed = false;
        loop {
            match recv(&self.events, &mut self.buf, true) {
                Ok(0) => return Ok(changed),
                Ok(_) => changed = true,
                Err(e) if e.raw_os_error() == Some(libc::ENOBUFS) => changed = true,
                Err(e) => return Err(e),
            }
        }
    }

    fn resolve(&mut self, ifindex: u32, ip: u32) -> io::Result<()> {
        self.seq = self.seq.wrapping_add(1);
        send(&self.req, &neigh_use_request(ifindex, ip, self.seq))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn attr(ty: u16, data: &[u8]) -> Vec<u8> {
        let mut a = ((4 + data.len()) as u16).to_ne_bytes().to_vec();
        a.extend_from_slice(&ty.to_ne_bytes());
        a.extend_from_slice(data);
        a.resize(align4(a.len()), 0);
        a
    }

    fn msg(ty: u16, body: Vec<u8>) -> Vec<u8> {
        let mut m = header(ty, 0, 1, &body);
        m.resize(align4(m.len()), 0);
        m
    }

    #[test]
    fn parses_unicast_and_multipath_routes() {
        let mut rt = vec![
            libc::AF_INET as u8,
            24,
            0,
            0,
            254,
            4,
            0,
            RTN_UNICAST,
            0,
            0,
            0,
            0,
        ];
        rt.extend(attr(1, &[10, 2, 2, 0]));
        rt.extend(attr(5, &[10, 0, 0, 1]));
        rt.extend(attr(4, &3u32.to_ne_bytes()));
        let mut mp = Vec::new();
        for (gw, ifx) in [([10, 0, 1, 1], 4u32), ([10, 0, 2, 1], 5u32)] {
            let g = attr(5, &gw);
            mp.extend(((8 + g.len()) as u16).to_ne_bytes());
            mp.extend([0, 0]);
            mp.extend(ifx.to_ne_bytes());
            mp.extend(g);
        }
        let mut rt2 = vec![
            libc::AF_INET as u8,
            16,
            0,
            0,
            254,
            4,
            0,
            RTN_UNICAST,
            0,
            0,
            0,
            0,
        ];
        rt2.extend(attr(1, &[10, 9, 0, 0]));
        rt2.extend(attr(9, &mp));
        let mut local = rt.clone();
        local[4] = 255; // local table: ignored
        let mut buf = msg(RTM_NEWROUTE, rt);
        buf.extend(msg(RTM_NEWROUTE, rt2));
        buf.extend(msg(RTM_NEWROUTE, local));
        buf.extend(msg(NLMSG_DONE, vec![0; 4]));
        let mut st = KernelState::default();
        assert!(parse_messages(&buf, &mut st).unwrap());
        assert_eq!(st.routes.len(), 2);
        assert_eq!(st.routes[0].dst, 0x0a02_0200);
        assert_eq!(
            st.routes[0].nexthops,
            vec![NextHop {
                gw: Some(0x0a00_0001),
                ifindex: 3
            }]
        );
        assert_eq!(st.routes[1].nexthops.len(), 2);
        assert_eq!(
            st.routes[1].nexthops[1],
            NextHop {
                gw: Some(0x0a00_0201),
                ifindex: 5
            }
        );
    }

    #[test]
    fn parses_neighbour_and_skips_failed() {
        let mk = |state: u16| {
            let mut n = vec![libc::AF_INET as u8, 0, 0, 0];
            n.extend(7u32.to_ne_bytes());
            n.extend(state.to_ne_bytes());
            n.extend([0, 0]);
            n.extend(attr(1, &[10, 1, 1, 1]));
            n.extend(attr(2, &[2, 0, 0, 0, 0, 9]));
            msg(RTM_NEWNEIGH, n)
        };
        let mut buf = mk(0x02);
        buf.extend(mk(0x20));
        let mut st = KernelState::default();
        parse_messages(&buf, &mut st).unwrap();
        assert_eq!(
            st.neighs,
            vec![Neigh {
                ifindex: 7,
                ip: 0x0a01_0101,
                mac: [2, 0, 0, 0, 0, 9]
            }]
        );
    }

    #[test]
    fn kernel_error_is_reported() {
        let buf = msg(NLMSG_ERROR, (-1i32).to_ne_bytes().to_vec());
        let mut st = KernelState::default();
        assert_eq!(
            parse_messages(&buf, &mut st).unwrap_err().raw_os_error(),
            Some(1)
        );
    }

    proptest! {
        /// Arbitrary bytes never panic the parser.
        #[test]
        fn garbage_does_not_panic(b in proptest::collection::vec(any::<u8>(), 0..512)) {
            let mut st = KernelState::default();
            let _ = parse_messages(&b, &mut st);
        }

        /// Well-framed messages with arbitrary payloads never panic either.
        #[test]
        fn framed_garbage_does_not_panic(
            ty in prop::sample::select(vec![RTM_NEWLINK, RTM_NEWADDR, RTM_NEWROUTE, RTM_NEWNEIGH]),
            body in proptest::collection::vec(any::<u8>(), 0..128),
        ) {
            let mut st = KernelState::default();
            let _ = parse_messages(&msg(ty, body), &mut st);
        }
    }
}
