// SPDX-License-Identifier: GPL-2.0
/*
 * BPF_PROG_TEST_RUN checks for dcqcn.bpf.c on crafted packets. Needs a kernel with tcx (>= 6.6) and bpffs; run as
 * root in a privileged container. Pins its maps under a private /sys/fs/bpf/dcqcn-test-<pid> and removes them on exit.
 * Exit 0 and "PASS" on success, "FAIL: ..." and exit 1 otherwise.
 */
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <errno.h>
#include <dirent.h>
#include <sys/stat.h>
#include <arpa/inet.h>
#include <bpf/libbpf.h>
#include <bpf/bpf.h>
#include "dcqcn.skel.h"
#include "dcqcn_bpf.h"
#include "../../pfc/pfc.h"
#if __has_include("../../pfc/flow.h")
#include "../../pfc/flow.h"
#else
struct mira_flow_key {
	__u32 daddr;
	__u32 dqpn;
};
#endif

#ifndef TC_ACT_SHOT
#define TC_ACT_SHOT 2
#endif
#define TC_ACT_OK (-1) /* TCX_NEXT: continue to the next program (the legacy tc classifier of mira-pfcd) */

static int fails;
#define CHECK(c, ...) do { if (!(c)) { fails++; printf("FAIL: " __VA_ARGS__); printf(" (line %d)\n", __LINE__); } } while (0)

static struct dcqcn_event last_ev;
static int n_ev;
static int on_ev(void *ctx, void *data, size_t n)
{
	(void)ctx;
	if (n == sizeof(last_ev))
		memcpy(&last_ev, data, n);
	n_ev++;
	return 0;
}

static unsigned short csum(const unsigned char *p, int n)
{
	unsigned long s = 0;
	for (int i = 0; i < n; i += 2)
		s += (p[i] << 8) | p[i + 1];
	while (s >> 16)
		s = (s & 0xffff) + (s >> 16);
	return (unsigned short)~s;
}

/* Ethernet + IPv4 (ihl words) + UDP + BTH + 16 payload bytes. Returns length. */
static int mkpkt(unsigned char *b, int ihl, unsigned char tos, int dport, unsigned char opcode, unsigned qpn, unsigned sport)
{
	int hl = ihl * 4, len;
	memset(b, 0, 256);
	memcpy(b, "\x02\x00\x00\x00\x00\x01", 6);
	memcpy(b + 6, "\x02\x00\x00\x00\x00\x02", 6);
	b[12] = 0x08;
	unsigned char *ip = b + 14;
	ip[0] = 0x40 | ihl;
	ip[1] = tos;
	len = hl + 8 + 12 + 16;
	ip[2] = len >> 8; ip[3] = len;
	ip[8] = 64; ip[9] = 17;
	memcpy(ip + 12, "\x0a\x00\x00\x01", 4); /* 10.0.0.1 */
	memcpy(ip + 16, "\x0a\x00\x00\x02", 4); /* 10.0.0.2 */
	for (int i = 20; i < hl; i++)
		ip[i] = 0x01; /* NOP options */
	unsigned short c = csum(ip, hl);
	ip[10] = c >> 8; ip[11] = c;
	unsigned char *u = ip + hl;
	u[0] = sport >> 8; u[1] = sport; u[2] = dport >> 8; u[3] = dport;
	u[4] = (8 + 12 + 16) >> 8; u[5] = 8 + 12 + 16;
	unsigned char *bth = u + 8;
	bth[0] = opcode; bth[2] = 0xff; bth[3] = 0xff;
	bth[5] = qpn >> 16; bth[6] = qpn >> 8; bth[7] = qpn;
	return 14 + len;
}

static int run(int fd, unsigned char *in, int n, unsigned char *out, int *ret)
{
	LIBBPF_OPTS(bpf_test_run_opts, o, .data_in = in, .data_size_in = n, .data_out = out, .data_size_out = 256,
		    .repeat = 1);
	int err = bpf_prog_test_run_opts(fd, &o);
	*ret = o.retval;
	return err;
}

static unsigned long long counter(struct dcqcn *s, int idx)
{
	int ncpu = libbpf_num_possible_cpus();
	unsigned long long v[ncpu], t = 0;
	__u32 k = idx;
	if (bpf_map_lookup_elem(bpf_map__fd(s->maps.counters), &k, v))
		return 0;
	for (int i = 0; i < ncpu; i++)
		t += v[i];
	return t;
}

static unsigned long long fbytes(struct dcqcn *s, __u32 slot)
{
	int ncpu = libbpf_num_possible_cpus();
	unsigned long long v[ncpu], t = 0;
	if (bpf_map_lookup_elem(bpf_map__fd(s->maps.flow_bytes), &slot, v))
		return 0;
	for (int i = 0; i < ncpu; i++)
		t += v[i];
	return t;
}

static void rmtree(const char *d)
{
	char p[300];
	DIR *dir = opendir(d);
	struct dirent *e;
	while (dir && (e = readdir(dir))) {
		if (e->d_name[0] == '.')
			continue;
		snprintf(p, sizeof p, "%s/%s", d, e->d_name);
		unlink(p);
	}
	if (dir)
		closedir(dir);
	rmdir(d);
}

int main(void)
{
	char root[64];
	unsigned char in[256], out[256];
	int ret, n;
	snprintf(root, sizeof root, "/sys/fs/bpf/dcqcn-test-%d", getpid());
	if (mkdir(root, 0700)) {
		perror("mkdir pin root (is bpffs mounted?)");
		return 2;
	}
	LIBBPF_OPTS(bpf_object_open_opts, oo, .pin_root_path = root);
	struct dcqcn *s = dcqcn__open_opts(&oo);
	if (!s || dcqcn__load(s)) {
		printf("FAIL: open/load (verifier?): %s\n", strerror(errno));
		rmtree(root);
		return 1;
	}
	int in_fd = bpf_program__fd(s->progs.dcqcn_ingress), eg_fd = bpf_program__fd(s->progs.dcqcn_egress);
	struct ring_buffer *rb = ring_buffer__new(bpf_map__fd(s->maps.events), on_ev, NULL, NULL);

	/* config: DSCP 26 -> prio 3 (+1 encoding), NP and RP on prio 3, K = 1 s (so the second CE is suppressed) */
	__u32 dscp = 26, pv = 3 + 1, k0 = DCQCN_CFG_K_NS, p3 = 3, one = 1;
	__u64 kns = 1000000000ULL;
	bpf_map_update_elem(bpf_map__fd(s->maps.dscp_prio), &dscp, &pv, BPF_ANY);
	bpf_map_update_elem(bpf_map__fd(s->maps.dcqcn_cfg), &k0, &kns, BPF_ANY);
	bpf_map_update_elem(bpf_map__fd(s->maps.np_enable), &p3, &one, BPF_ANY);

	/* 1. CE data (DSCP 26, ECN 11) on NP prio: event + OK; second one within K: suppressed, no event */
	n = mkpkt(in, 5, (26 << 2) | 3, 4791, 0x04, 0x000123, 49152);
	CHECK(!run(in_fd, in, n, out, &ret) && ret == TC_ACT_OK, "CE data not passed");
	ring_buffer__poll(rb, 0);
	CHECK(n_ev == 1 && last_ev.type == DCQCN_EV_NP_CE, "no NP_CE event (%d)", n_ev);
	CHECK(last_ev.qpn == 0x123 && last_ev.sport == 49152 && last_ev.prio == 3 && last_ev.saddr == htonl(0x0a000001) &&
		      !memcmp(last_ev.smac, "\x02\x00\x00\x00\x00\x02", 6),
	      "NP_CE fields wrong (qpn %x sport %u prio %u)", last_ev.qpn, last_ev.sport, last_ev.prio);
	run(in_fd, in, n, out, &ret);
	ring_buffer__poll(rb, 0);
	CHECK(n_ev == 1 && counter(s, DCQCN_C_CNP_SUPPRESSED) == 1, "interval filter did not suppress");
	CHECK(counter(s, DCQCN_C_NP_CE) == 2 && counter(s, DCQCN_C_NP_CNP_REQ) == 1, "NP counters wrong");
	/* other QP is independent; IHL 6 (options) parses too */
	n = mkpkt(in, 6, (26 << 2) | 3, 4791, 0x04, 0x000124, 49153);
	run(in_fd, in, n, out, &ret);
	ring_buffer__poll(rb, 0);
	CHECK(ret == TC_ACT_OK && n_ev == 2 && last_ev.qpn == 0x124, "IHL=6 / second QP not handled");
	/* NP priority disabled (DSCP 0 -> prio 0) and non-CE: no event */
	n = mkpkt(in, 5, 3, 4791, 0x04, 0x000125, 1);
	run(in_fd, in, n, out, &ret);
	n = mkpkt(in, 5, (26 << 2) | 2, 4791, 0x04, 0x000126, 1);
	run(in_fd, in, n, out, &ret);
	ring_buffer__poll(rb, 0);
	CHECK(n_ev == 2, "event for a disabled priority or ECT(0)");
	/* non-RoCE (dport 80) CE: untouched */
	n = mkpkt(in, 5, (26 << 2) | 3, 80, 0x04, 0x000127, 1);
	CHECK(!run(in_fd, in, n, out, &ret) && ret == TC_ACT_OK, "non-RoCE not passed");
	ring_buffer__poll(rb, 0);
	CHECK(n_ev == 2, "event for non-RoCE");

	/* 2. CNP with RP disabled: passes; enabled: SHOT + event */
	n = mkpkt(in, 5, 48 << 2, 4791, MIRA_BTH_OP_CNP, 0x000200, 49152);
	run(in_fd, in, n, out, &ret);
	CHECK(ret == TC_ACT_OK && counter(s, DCQCN_C_CNP_RX) == 0, "CNP not passed while RP disabled");
	bpf_map_update_elem(bpf_map__fd(s->maps.rp_enable), &p3, &one, BPF_ANY);
	run(in_fd, in, n, out, &ret);
	ring_buffer__poll(rb, 0);
	CHECK(ret == TC_ACT_SHOT && counter(s, DCQCN_C_CNP_RX) == 1 && last_ev.type == DCQCN_EV_RP_CNP &&
		      last_ev.qpn == 0x200 && n_ev == 3,
	      "CNP not consumed (ret %d)", ret);

	/* 3. egress: Not-ECT on prio 3 -> ECT(0), checksum valid, ECT(0)/CE kept, other prio untouched, bytes counted */
	struct mira_flow_key fk = { .daddr = htonl(0x0a000002), .dqpn = 0x300 };
	__u32 slot = 5;
	bpf_map_update_elem(bpf_map__fd(s->maps.flow_slot), &fk, &slot, BPF_ANY);
	n = mkpkt(in, 5, 26 << 2, 4791, 0x04, 0x000300, 49152);
	CHECK(!run(eg_fd, in, n, out, &ret) && ret == TC_ACT_OK, "egress did not return OK");
	CHECK((out[15] & 3) == MIRA_ECN_ECT0 && (out[15] >> 2) == 26, "ECT(0) not set (tos %02x)", out[15]);
	CHECK(csum(out + 14, 20) == 0, "IPv4 checksum invalid after ECT");
	CHECK(counter(s, DCQCN_C_ECT_SET) == 1 && fbytes(s, 5) == (unsigned)n, "ect_set / flow_bytes wrong (%llu vs %d)", fbytes(s, 5), n);
	n = mkpkt(in, 6, (26 << 2) | 3, 4791, 0x04, 0x000300, 49152); /* CE + IHL 6: untouched */
	run(eg_fd, in, n, out, &ret);
	CHECK(out[15] == in[15] && !memcmp(in, out, n) && counter(s, DCQCN_C_ECT_SET) == 1, "CE/ECT packet modified");
	n = mkpkt(in, 5, 0, 4791, 0x04, 0x000300, 49152); /* DSCP 0 = prio 0: RP off */
	run(eg_fd, in, n, out, &ret);
	CHECK(!memcmp(in, out, n), "non-RP priority modified");
	n = mkpkt(in, 5, 26 << 2, 80, 0x04, 0x000300, 49152); /* non-RoCE */
	run(eg_fd, in, n, out, &ret);
	CHECK(!memcmp(in, out, n) && ret == TC_ACT_OK, "non-RoCE modified on egress");
	n = mkpkt(in, 5, 26 << 2, 4791, 0x04, 0x000999, 49152); /* unslotted flow */
	run(eg_fd, in, n, out, &ret);
	CHECK(counter(s, DCQCN_C_RP_UNSLOTTED) == 1 && fbytes(s, 5) < 2 * (unsigned)n + 100, "unslotted not counted");
	n = 20; /* truncated frame */
	memset(in, 0, n); in[12] = 8;
	{
		int e = run(eg_fd, in, n, out, &ret); /* the kernel may refuse so short a frame itself (-EINVAL): then nothing to check */
		CHECK(e == -EINVAL || (!e && ret == TC_ACT_OK), "truncated frame not passed (err %d ret %d)", e, ret);
	}


	/* Q11 extras */
	/* CE on an ACK opcode (0x11) produces an NP event (ACKs carry the QP's traffic class) */
	{
		int before = n_ev;
		n = mkpkt(in, 5, (26 << 2) | 3, 4791, 0x11, 0x000130, 49160);
		run(in_fd, in, n, out, &ret);
		ring_buffer__poll(rb, 0);
		CHECK(ret == TC_ACT_OK && n_ev == before + 1 && last_ev.type == DCQCN_EV_NP_CE && last_ev.qpn == 0x130,
		      "CE on ACK opcode: no NP event");
		/* CNP with IHL 6 is detected and shot */
		before = n_ev;
		n = mkpkt(in, 6, 48 << 2, 4791, MIRA_BTH_OP_CNP, 0x000201, 49152);
		run(in_fd, in, n, out, &ret);
		ring_buffer__poll(rb, 0);
		CHECK(ret == TC_ACT_SHOT && n_ev == before + 1 && last_ev.type == DCQCN_EV_RP_CNP && last_ev.qpn == 0x201,
		      "IHL 6 CNP not consumed (ret %d)", ret);
		/* truncated ingress frame passes */
		memset(in, 0, 20);
		in[12] = 8;
		int e = run(in_fd, in, 20, out, &ret);
		CHECK(e == -EINVAL || (!e && ret == TC_ACT_OK && n_ev == before + 1), "truncated ingress frame not passed");
		/* egress: CNP (prio 3 even) skips ECT and byte counting */
		unsigned long long b5 = fbytes(s, 5), ect = counter(s, DCQCN_C_ECT_SET), uns = counter(s, DCQCN_C_RP_UNSLOTTED);
		n = mkpkt(in, 5, 26 << 2, 4791, MIRA_BTH_OP_CNP, 0x000300, 49152);
		run(eg_fd, in, n, out, &ret);
		CHECK(ret == TC_ACT_OK && !memcmp(in, out, n) && fbytes(s, 5) == b5 && counter(s, DCQCN_C_ECT_SET) == ect &&
			      counter(s, DCQCN_C_RP_UNSLOTTED) == uns,
		      "egress CNP touched or counted");
		/* egress: Not-ECT -> ECT(0) with IHL 6: valid checksum over 24 bytes */
		n = mkpkt(in, 6, 26 << 2, 4791, 0x04, 0x000300, 49152);
		run(eg_fd, in, n, out, &ret);
		CHECK((out[15] & 3) == MIRA_ECN_ECT0 && csum(out + 14, 24) == 0, "IHL 6 ECT(0)/checksum wrong (tos %02x)", out[15]);
	}

	ring_buffer__free(rb);
	dcqcn__destroy(s);
	rmtree(root);
	printf(fails ? "FAIL: %d check(s)\n" : "PASS\n", fails);
	return fails ? 1 : 0;
}
