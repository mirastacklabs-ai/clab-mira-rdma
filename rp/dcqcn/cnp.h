/* SPDX-License-Identifier: GPL-2.0 */
/*
 * RoCEv2 Congestion Notification Packet (IB spec Annex A17) builder and ICRC. Pure: no I/O.
 * Frame: Ethernet(14) IPv4(20) UDP(8) BTH(12) reserved(16) ICRC(4) = 74 bytes.
 */
#ifndef MIRA_CNP_H
#define MIRA_CNP_H

#include <stddef.h>
#include <stdint.h>

#define CNP_FRAME_LEN  74
#define CNP_OPCODE     0x81
#define CNP_PKEY       0xFFFF
#define ROCEV2_UDP_PORT 4791

struct cnp_params {
	uint8_t  dst_mac[6], src_mac[6];
	uint32_t saddr, daddr; /* host byte order */
	uint8_t  dscp;         /* ECN bits are always Not-ECT (0) */
	uint8_t  ttl;
	uint16_t ip_id;
	uint16_t sport;        /* host byte order */
	uint32_t dest_qp;      /* 24 bit: the data sender's QPN */
};

/*
 * RoCEv2 ICRC over an IPv4 packet starting at the IP header (no IP options): `len` bytes up to but excluding the
 * 4 ICRC bytes (IPv4 + UDP + BTH + payload + pad). Masking per IBA Annex A17.4 (as rxe does): 64 bits of ones
 * replace the LRH; IPv4 ToS (DSCP+ECN), TTL and header checksum, the UDP checksum and the BTH reserved byte
 * resv8a (holds FECN/BECN) are taken as all ones. CRC32 (Ethernet polynomial, init and final xor 0xFFFFFFFF);
 * on the wire the value is stored little-endian. Returns 0 and stores the CRC in *out, or -1 if len is too short
 * or the first byte is not IPv4 with a 20-byte header (0 is a valid CRC, so it can't signal errors).
 */
int roce_icrc(const uint8_t *ip_pkt, size_t len, uint32_t *out);

/* Plain CRC32 (zlib semantics, pass 0 to start), exposed for the tests. */
uint32_t cnp_crc32(uint32_t crc, const uint8_t *buf, size_t len);

/* Build the CNP into buf. Returns CNP_FRAME_LEN, or 0 if cap is too small. UDP checksum is 0 (valid for RoCEv2). */
size_t cnp_build(uint8_t *buf, size_t cap, const struct cnp_params *p);

#endif
