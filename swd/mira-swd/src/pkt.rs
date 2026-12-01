// SPDX-License-Identifier: Apache-2.0
//! Packet parsing and header rewrite (pure functions on frame bytes).

use swd_fib::FiveTuple;

pub const ETH_HLEN: usize = 14;
const IP_TTL: usize = ETH_HLEN + 8;
const IP_CSUM: usize = ETH_HLEN + 10;

/// The fields of an IPv4 packet that forwarding needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ipv4 {
    pub src: u32,
    pub dst: u32,
    pub ttl: u8,
    pub proto: u8,
    pub sport: u16,
    pub dport: u16,
}

impl Ipv4 {
    pub fn tuple(&self) -> FiveTuple {
        FiveTuple {
            src: self.src,
            dst: self.dst,
            proto: self.proto,
            sport: self.sport,
            dport: self.dport,
        }
    }
}

/// Parse Ethernet + IPv4 (+ TCP/UDP ports). `None` for anything that is not a well-formed IPv4 frame.
pub fn parse(f: &[u8]) -> Option<Ipv4> {
    if f.len() < ETH_HLEN + 20 || f[12..14] != [0x08, 0x00] || f[ETH_HLEN] >> 4 != 4 {
        return None;
    }
    let ihl = usize::from(f[ETH_HLEN] & 0x0f) * 4;
    if ihl < 20 || f.len() < ETH_HLEN + ihl {
        return None;
    }
    let be32 = |o: usize| u32::from_be_bytes([f[o], f[o + 1], f[o + 2], f[o + 3]]);
    let proto = f[ETH_HLEN + 9];
    let l4 = ETH_HLEN + ihl;
    let frag = u16::from_be_bytes([f[ETH_HLEN + 6], f[ETH_HLEN + 7]]) & 0x1fff;
    let (sport, dport) = if matches!(proto, 6 | 17) && frag == 0 && f.len() >= l4 + 4 {
        (
            u16::from_be_bytes([f[l4], f[l4 + 1]]),
            u16::from_be_bytes([f[l4 + 2], f[l4 + 3]]),
        )
    } else {
        (0, 0)
    };
    Some(Ipv4 {
        src: be32(ETH_HLEN + 12),
        dst: be32(ETH_HLEN + 16),
        ttl: f[IP_TTL],
        proto,
        sport,
        dport,
    })
}

/// RFC 1624 incremental checksum update for one changed 16-bit word.
fn csum_update(hc: u16, old: u16, new: u16) -> u16 {
    let mut sum = u32::from(!hc) + u32::from(!old) + u32::from(new);
    sum = (sum & 0xffff) + (sum >> 16);
    sum = (sum & 0xffff) + (sum >> 16);
    !(sum as u16)
}

/// The IPv4 TOS byte (DSCP << 2 | ECN) of a frame that parsed OK.
pub fn tos(f: &[u8]) -> u8 {
    f[ETH_HLEN + 1]
}

/// Mark the packet CE (ECN bits = 0b11), fixing the IPv4 checksum incrementally.
pub fn set_ce(f: &mut [u8]) {
    let old = u16::from_be_bytes([f[ETH_HLEN], f[ETH_HLEN + 1]]);
    let new = old | 3;
    if old == new {
        return;
    }
    let hc = u16::from_be_bytes([f[IP_CSUM], f[IP_CSUM + 1]]);
    f[ETH_HLEN + 1] |= 3;
    f[IP_CSUM..IP_CSUM + 2].copy_from_slice(&csum_update(hc, old, new).to_be_bytes());
}

/// Rewrite for forwarding: MACs, TTL - 1 and the IPv4 checksum updated incrementally (RFC 1624).
/// The caller guarantees `f` parsed OK and `ttl > 1`.
pub fn rewrite(f: &mut [u8], dmac: [u8; 6], smac: [u8; 6]) {
    f[0..6].copy_from_slice(&dmac);
    f[6..12].copy_from_slice(&smac);
    let old = u16::from_be_bytes([f[IP_TTL], f[IP_TTL + 1]]);
    let new = old.wrapping_sub(0x0100);
    let hc = u16::from_be_bytes([f[IP_CSUM], f[IP_CSUM + 1]]);
    f[IP_TTL] -= 1;
    f[IP_CSUM..IP_CSUM + 2].copy_from_slice(&csum_update(hc, old, new).to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn csum(h: &[u8]) -> u16 {
        let mut s: u32 = h
            .chunks(2)
            .map(|c| u32::from(u16::from_be_bytes([c[0], c[1]])))
            .sum();
        while s >> 16 != 0 {
            s = (s & 0xffff) + (s >> 16);
        }
        !(s as u16)
    }

    fn frame(src: u32, dst: u32, ttl: u8, proto: u8, sport: u16, dport: u16, id: u16) -> Vec<u8> {
        let mut f = vec![0u8; ETH_HLEN + 20 + 8];
        f[12..14].copy_from_slice(&[0x08, 0x00]);
        f[14] = 0x45;
        f[16..18].copy_from_slice(&((20 + 8) as u16).to_be_bytes());
        f[18..20].copy_from_slice(&id.to_be_bytes());
        f[22] = ttl;
        f[23] = proto;
        f[26..30].copy_from_slice(&src.to_be_bytes());
        f[30..34].copy_from_slice(&dst.to_be_bytes());
        let c = csum(&f[14..34]);
        f[24..26].copy_from_slice(&c.to_be_bytes());
        f[34..36].copy_from_slice(&sport.to_be_bytes());
        f[36..38].copy_from_slice(&dport.to_be_bytes());
        f
    }

    proptest! {
        #[test]
        fn rewrite_keeps_checksum_valid(
            src in any::<u32>(), dst in any::<u32>(), ttl in 2u8..=255, proto in any::<u8>(), id in any::<u16>(),
            sp in any::<u16>(), dp in any::<u16>(),
        ) {
            let mut f = frame(src, dst, ttl, proto, sp, dp, id);
            prop_assert_eq!(csum(&f[14..34]), 0);
            rewrite(&mut f, [1; 6], [2; 6]);
            prop_assert_eq!(csum(&f[14..34]), 0, "checksum must verify after rewrite");
            prop_assert_eq!(f[22], ttl - 1);
            prop_assert_eq!(&f[0..6], &[1u8; 6]);
            prop_assert_eq!(&f[6..12], &[2u8; 6]);
        }

        #[test]
        fn parse_never_panics(b in proptest::collection::vec(any::<u8>(), 0..128)) {
            let _ = parse(&b);
        }
    }

    proptest! {
        #[test]
        fn set_ce_keeps_checksum_valid(tos in any::<u8>(), src in any::<u32>(), dst in any::<u32>()) {
            let mut f = frame(src, dst, 64, 6, 1, 2, 9);
            f[15] = tos;
            f[24..26].copy_from_slice(&[0, 0]);
            let c = csum(&f[14..34]);
            f[24..26].copy_from_slice(&c.to_be_bytes());
            set_ce(&mut f);
            prop_assert_eq!(csum(&f[14..34]), 0);
            prop_assert_eq!(f[15] & 3, 3);
            prop_assert_eq!(f[15] >> 2, tos >> 2);
        }
    }

    #[test]
    fn parses_udp_ports() {
        let f = frame(0x0a01_0101, 0x0a02_0201, 64, 17, 1234, 4791, 7);
        let p = parse(&f).unwrap();
        assert_eq!(
            (p.src, p.dst, p.ttl, p.proto, p.sport, p.dport),
            (0x0a01_0101, 0x0a02_0201, 64, 17, 1234, 4791)
        );
    }

    #[test]
    fn rejects_arp_and_short() {
        let mut f = frame(1, 2, 64, 6, 1, 2, 0);
        f[12..14].copy_from_slice(&[0x08, 0x06]);
        assert!(parse(&f).is_none());
        assert!(parse(&f[..20]).is_none());
    }
}
