// SPDX-License-Identifier: GPL-2.0
// CNP builder and RoCEv2 ICRC, see cnp.h.
#include "cnp.h"

#include <string.h>

uint32_t cnp_crc32(uint32_t crc, const uint8_t *buf, size_t len)
{
	size_t i;
	int b;

	crc = ~crc;
	for (i = 0; i < len; i++) {
		crc ^= buf[i];
		for (b = 0; b < 8; b++)
			crc = (crc >> 1) ^ (0xEDB88320u & -(crc & 1));
	}
	return ~crc;
}

int roce_icrc(const uint8_t *ip, size_t len, uint32_t *out)
{
	uint8_t ones[8], hdr[20 + 8 + 12];
	uint32_t crc;

	if (len < sizeof(hdr) || ip[0] != 0x45)
		return -1;
	memset(ones, 0xFF, sizeof(ones));
	memcpy(hdr, ip, sizeof(hdr));
	hdr[1] = 0xFF;                 /* IPv4 ToS: DSCP + ECN */
	hdr[8] = 0xFF;                 /* TTL */
	hdr[10] = hdr[11] = 0xFF;      /* IPv4 header checksum */
	hdr[20 + 6] = hdr[20 + 7] = 0xFF; /* UDP checksum */
	hdr[28 + 4] = 0xFF;            /* BTH resv8a (FECN/BECN) */
	crc = cnp_crc32(0, ones, sizeof(ones));
	crc = cnp_crc32(crc, hdr, sizeof(hdr));
	*out = cnp_crc32(crc, ip + sizeof(hdr), len - sizeof(hdr));
	return 0;
}

static void put16(uint8_t *b, uint16_t v) { b[0] = v >> 8; b[1] = v; }
static void put32(uint8_t *b, uint32_t v) { put16(b, v >> 16); put16(b + 2, v); }

size_t cnp_build(uint8_t *buf, size_t cap, const struct cnp_params *p)
{
	uint8_t *ip = buf + 14, *udp = ip + 20, *bth = udp + 8;
	uint32_t sum = 0, icrc;
	int i;

	if (cap < CNP_FRAME_LEN)
		return 0;
	memset(buf, 0, CNP_FRAME_LEN);
	memcpy(buf, p->dst_mac, 6);
	memcpy(buf + 6, p->src_mac, 6);
	put16(buf + 12, 0x0800);

	ip[0] = 0x45;
	ip[1] = (uint8_t)(p->dscp << 2); /* ECN = Not-ECT */
	put16(ip + 2, CNP_FRAME_LEN - 14);
	put16(ip + 4, p->ip_id);
	put16(ip + 6, 0x4000);           /* DF */
	ip[8] = p->ttl;
	ip[9] = 17;                      /* UDP */
	put32(ip + 12, p->saddr);
	put32(ip + 16, p->daddr);
	for (i = 0; i < 20; i += 2)
		sum += (ip[i] << 8) | ip[i + 1];
	while (sum >> 16)
		sum = (sum & 0xFFFF) + (sum >> 16);
	put16(ip + 10, (uint16_t)~sum);

	put16(udp, p->sport);
	put16(udp + 2, ROCEV2_UDP_PORT);
	put16(udp + 4, CNP_FRAME_LEN - 14 - 20);
	/* UDP checksum 0 */

	bth[0] = CNP_OPCODE;
	put16(bth + 2, CNP_PKEY);
	bth[4] = 0x40;                   /* BECN */
	bth[5] = p->dest_qp >> 16;
	bth[6] = p->dest_qp >> 8;
	bth[7] = p->dest_qp;
	/* PSN 0 and the 16 reserved bytes are already zero */

	if (roce_icrc(ip, CNP_FRAME_LEN - 14 - 4, &icrc))
		return 0;
	buf[CNP_FRAME_LEN - 4] = icrc;
	buf[CNP_FRAME_LEN - 3] = icrc >> 8;
	buf[CNP_FRAME_LEN - 2] = icrc >> 16;
	buf[CNP_FRAME_LEN - 1] = icrc >> 24;
	return CNP_FRAME_LEN;
}
