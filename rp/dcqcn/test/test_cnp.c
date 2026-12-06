// SPDX-License-Identifier: GPL-2.0
// CNP builder and RoCEv2 ICRC tests.
//
// Test vectors: generated independently with Scapy 2.8.0 (scapy.contrib.roce.BTH.compute_icrc, a separate
// implementation of IBTA Annex A17.4: 8 x 0xFF prefix, IPv4 ToS/TTL/checksum, UDP checksum and the BTH
// FECN/BECN/reserved byte masked to ones, zlib CRC32, stored little-endian):
//   python:3-slim, `pip install scapy`; Ether/IP/UDP(chksum=0)/BTH(...)/payload, bytes(pkt), pkt[BTH].icrc.
// Vector 1 is the full CNP built by cnp_build (Scapy produced the identical 74 bytes); vector 2 is an RC SEND_ONLY
// with ECT(0)/DSCP 26, TTL 63 and a payload, to cover a non-CNP packet with non-zero masked fields.
#include <stdio.h>
#include <string.h>

#include "../cnp.h"
#include "testutil.h"

static const struct cnp_params ref = {
	.dst_mac = { 0x02, 0, 0, 0, 0, 0x02 }, .src_mac = { 0x02, 0, 0, 0, 0, 0x01 },
	.saddr = 0x0a000001, .daddr = 0x0a000002, .dscp = 48, .ttl = 64, .ip_id = 0x1234, .sport = 49152,
	.dest_qp = 0x000123,
};

static const uint8_t cnp_golden[CNP_FRAME_LEN] = {
	0x02, 0x00, 0x00, 0x00, 0x00, 0x02, 0x02, 0x00, 0x00, 0x00, 0x00, 0x01, 0x08, 0x00, 0x45, 0xc0,
	0x00, 0x3c, 0x12, 0x34, 0x40, 0x00, 0x40, 0x11, 0x13, 0xbb, 0x0a, 0x00, 0x00, 0x01, 0x0a, 0x00,
	0x00, 0x02, 0xc0, 0x00, 0x12, 0xb7, 0x00, 0x28, 0x00, 0x00, 0x81, 0x00, 0xff, 0xff, 0x40, 0x00,
	0x01, 0x23, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
	0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x5c, 0x58, 0xe1, 0x50,
};

/* Ethernet frame, ICRC bytes on the wire 3c 24 ba 33 (Scapy field value 0x3c24ba33; as a CRC value 0x33ba243c) */
static const uint8_t send_golden[] = {
	0x02, 0x00, 0x00, 0x00, 0x00, 0x02, 0x02, 0x00, 0x00, 0x00, 0x00, 0x01, 0x08, 0x00, 0x45, 0x6a,
	0x00, 0x34, 0x42, 0x42, 0x40, 0x00, 0x3f, 0x11, 0x69, 0xb9, 0xc0, 0xa8, 0x07, 0x01, 0xc0, 0xa8,
	0x07, 0x02, 0xc8, 0x22, 0x12, 0xb7, 0x00, 0x20, 0x00, 0x00, 0x04, 0x00, 0xff, 0xff, 0x00, 0x00,
	0x00, 0x11, 0x00, 0x00, 0x00, 0x05, 0x61, 0x62, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x3c, 0x24,
	0xba, 0x33,
};

#define EXPECT(cond, ...) do { if (!(cond)) { fprintf(stderr, "FAIL %s:%d: ", __FILE__, __LINE__); \
	fprintf(stderr, __VA_ARGS__); fputc('\n', stderr); fails++; } } while (0)

int main(void)
{
	uint8_t b[CNP_FRAME_LEN + 8], m[sizeof(send_golden)];
	int fails = 0;
	size_t n = cnp_build(b, sizeof(b), &ref);
	uint32_t icrc;

	if (getenv("MIRA_DUMP"))
		for (size_t i = 0; i < n; i++)
			printf("%02x%c", b[i], i % 16 == 15 || i == n - 1 ? '\n' : ' ');

	EXPECT(n == CNP_FRAME_LEN, "cnp_build returned %zu", n);
	EXPECT(memcmp(b, cnp_golden, CNP_FRAME_LEN) == 0, "CNP frame differs from the Scapy golden bytes");
	EXPECT(cnp_build(b, CNP_FRAME_LEN - 1, &ref) == 0, "short buffer must fail");

	/* CRC32 check value (zlib): crc32("123456789") = 0xCBF43926 */
	EXPECT(cnp_crc32(0, (const uint8_t *)"123456789", 9) == 0xCBF43926u, "crc32 check value");

	/* ICRC of the non-CNP packet */
	EXPECT(roce_icrc(send_golden + 14, sizeof(send_golden) - 14 - 4, &icrc) == 0, "icrc status");
	EXPECT(icrc == 0x33ba243cu, "SEND_ONLY icrc 0x%08x, want 0x33ba243c", icrc);

	/* Masking: ToS, TTL, IPv4 checksum, UDP checksum and BTH byte 4 (FECN/BECN) must not change the ICRC;
	 * addresses, ports, QPN, PSN, opcode and payload must. */
	memcpy(m, send_golden, sizeof(m));
	m[14 + 1] ^= 0xFF;
	m[14 + 8] ^= 0xFF;
	m[14 + 10] ^= 0x5A;
	m[14 + 11] ^= 0xA5;
	m[34 + 6] ^= 0x33;
	m[34 + 7] ^= 0xCC;
	m[42 + 4] ^= 0xC0;
	{
		uint32_t v = 0;

		EXPECT(roce_icrc(m + 14, sizeof(m) - 18, &v) == 0 && v == icrc, "masked fields changed the ICRC");
	}
	{
		static const size_t unmasked[] = { 14 + 12, 14 + 19, 34, 35, 36, 37, 42, 42 + 1, 42 + 2, 42 + 5, 42 + 7,
						   42 + 8, 42 + 11, 42 + 12 };

		for (size_t i = 0; i < sizeof(unmasked) / sizeof(unmasked[0]); i++) {
			memcpy(m, send_golden, sizeof(m));
			m[unmasked[i]] ^= 0x01;
			uint32_t v = icrc;

			EXPECT(roce_icrc(m + 14, sizeof(m) - 18, &v) == 0 && v != icrc,
			       "byte %zu is covered by the ICRC but did not change it", unmasked[i]);
		}
	}

	/* errors are reported, not folded into the CRC value */
	{
		uint32_t v;

		memcpy(m, send_golden, sizeof(m));
		m[14] = 0x46; /* IPv4 with options */
		EXPECT(roce_icrc(m + 14, sizeof(m) - 18, &v) == -1, "IHL != 5 must fail");
		m[14] = 0x65; /* version 6 */
		EXPECT(roce_icrc(m + 14, sizeof(m) - 18, &v) == -1, "version != 4 must fail");
		EXPECT(roce_icrc(send_golden + 14, 39, &v) == -1, "short packet must fail");
	}

	/* CNP field values (Annex A17) */
	EXPECT(b[14 + 1] == 0xC0 && (b[14 + 1] & 3) == 0, "DSCP 48 Not-ECT");
	EXPECT(b[42] == 0x81 && b[44] == 0xFF && b[45] == 0xFF && (b[46] & 0x40) && !(b[46] & 0x80), "opcode/pkey/BECN");
	EXPECT(b[47] == 0x00 && b[48] == 0x01 && b[49] == 0x23, "DestQP");
	{
		/* ICRC of the built CNP verifies when recomputed, for random QPNs and DSCPs */
		uint64_t r = 7;

		for (int i = 0; i < CASES; i++) {
			struct cnp_params p = ref;
			uint32_t v;

			p.dest_qp = rnd(&r) & 0xFFFFFF;
			p.dscp = rnd(&r) & 0x3F;
			p.ttl = rnd(&r);
			p.sport = rnd(&r);
			p.saddr = rnd(&r);
			p.daddr = rnd(&r);
			cnp_build(b, sizeof(b), &p);
			roce_icrc(b + 14, CNP_FRAME_LEN - 18, &v);
			if (memcmp(&b[CNP_FRAME_LEN - 4], &(uint8_t[4]){ v, v >> 8, v >> 16, v >> 24 }, 4)) {
				fprintf(stderr, "FAIL random CNP %d: ICRC mismatch\n", i);
				fails++;
				break;
			}
			if (b[47] != (p.dest_qp >> 16) || b[48] != ((p.dest_qp >> 8) & 0xFF) || b[49] != (p.dest_qp & 0xFF) || b[14 + 1] != (uint8_t)(p.dscp << 2)) {
				fprintf(stderr, "FAIL random CNP %d: field mismatch\n", i);
				fails++;
				break;
			}
		}
	}
	printf(fails ? "FAIL cnp (%d)\n" : "OK cnp tests\n", fails);
	return fails != 0;
}
