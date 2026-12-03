// SPDX-License-Identifier: GPL-2.0-only
//! swd XDP program (spec §3). Transit IPv4 (unicast, TTL > 1, no options, destination not a local address) is
//! redirected to the AF_XDP socket of the ingress port; everything else (ARP, traffic to the switch itself,
//! multicast, TTL expiry, non-IPv4) is passed to the kernel stack. PFC frames (0x8808) always go to the XSK.

#![no_std]
#![no_main]

use aya_ebpf::{
    bindings::xdp_action,
    macros::{map, xdp},
    maps::{HashMap, XskMap},
    programs::XdpContext,
};

/// AF_XDP sockets, indexed by the ingress interface index (all ports use rx queue 0; ifindex grows on busy hosts).
#[map]
static XSKS: XskMap = XskMap::with_max_entries(65536, 0);

/// IPv4 addresses (network byte order) that belong to the switch itself. Filled by userspace from netlink.
#[map]
static LOCAL4: HashMap<u32, u8> = HashMap::with_max_entries(1024, 0);

const ETH_HLEN: usize = 14;
const IP_HLEN: usize = 20;

#[inline(always)]
fn classify(ctx: &XdpContext) -> Result<u32, ()> {
    // One bounds check for Ethernet + minimal IPv4 header; all reads below are constant offsets inside it.
    let start = ctx.data();
    if start + ETH_HLEN + IP_HLEN > ctx.data_end() {
        return Err(());
    }
    let p = start as *const u8;
    let b = |o: usize| unsafe { *p.add(o) };
    // PFC / MAC control (ethertype 0x8808, multicast dst 01:80:C2:00:00:01): consumed by userspace, never by the
    // kernel stack. A port without a socket drops them.
    if b(12) == 0x88 && b(13) == 0x08 {
        let ifindex = ctx.ingress_ifindex() as u32;
        return Ok(XSKS
            .redirect(ifindex, xdp_action::XDP_DROP as u64)
            .unwrap_or(xdp_action::XDP_DROP));
    }
    // Ethernet: dst MAC must be unicast, ethertype IPv4.
    if b(0) & 1 != 0 || b(12) != 0x08 || b(13) != 0x00 {
        return Ok(xdp_action::XDP_PASS);
    }
    // IPv4: no options, TTL > 1, destination not multicast/reserved and not local.
    if b(ETH_HLEN) != 0x45 || b(ETH_HLEN + 8) <= 1 || b(ETH_HLEN + 16) >= 224 {
        return Ok(xdp_action::XDP_PASS);
    }
    let dst = u32::from_ne_bytes([b(ETH_HLEN + 16), b(ETH_HLEN + 17), b(ETH_HLEN + 18), b(ETH_HLEN + 19)]);
    if unsafe { LOCAL4.get(&dst) }.is_some() {
        return Ok(xdp_action::XDP_PASS);
    }
    let ifindex = ctx.ingress_ifindex() as u32;
    // Flags carry the fallback action when no socket is registered for this port.
    Ok(XSKS
        .redirect(ifindex, xdp_action::XDP_PASS as u64)
        .unwrap_or(xdp_action::XDP_PASS))
}

#[xdp]
pub fn swd_xdp(ctx: XdpContext) -> u32 {
    classify(&ctx).unwrap_or(xdp_action::XDP_PASS)
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}

// The kernel only allows GPL-compatible programs to use GPL-only helpers.
#[unsafe(link_section = "license")]
#[unsafe(no_mangle)]
static LICENSE: [u8; 4] = *b"GPL\0";
