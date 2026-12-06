// SPDX-License-Identifier: GPL-2.0
/*
 * mira-rpd datapath (P4, plan D40-D44): DCQCN notification and reaction point detection and enforcement hooks.
 *
 * tcx ingress: NP: RoCEv2 data with ECN = CE on an NP-enabled priority -> per-QP interval filter -> ringbuf event
 *                  (userspace builds the CNP). The packet always passes.
 *              RP: BTH opcode 0x81 (CNP) -> count, ringbuf event, TC_ACT_SHOT (rxe never sees it). Only while RP is
 *                  enabled on some priority; otherwise CNPs pass as before.
 * tcx egress:  RP-enabled priorities: Not-ECT RoCEv2 -> ECT(0) with an incremental IPv4 checksum fix (the ICRC masks
 *              ToS, so it stays valid); bytes counted per flow slot (daddr, BTH DestQP). Never drops.
 * Independent of pfc.bpf.c's tc program: nothing here reads or writes skb->priority.
 */
#include <linux/bpf.h>
#include <linux/if_ether.h>
#include <linux/ip.h>
#include <linux/udp.h>
#include <linux/pkt_cls.h>
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_endian.h>
#include "../pfc/pfc.h"

/* tcx: TC_ACT_OK (0) is TCX_PASS and ENDS the chain, skipping the legacy tc classifier of mira-pfcd (which sets the
 * priority and the flow slot). Pass-through must be TCX_NEXT (-1 = TC_ACT_UNSPEC). Found on the arm64 VM: with PASS
 * no flow was ever slotted and the rate limiter never applied. */
#define TCX_NEXT TC_ACT_UNSPEC

#define IPPROTO_UDP 17
#define IP_MF 0x2000
#define IP_OFFSET 0x1fff
#if __has_include("../pfc/flow.h")
#include "../pfc/flow.h"
#else
#define MIRA_FLOW_SLOTS 64
struct mira_flow_key {
	__u32 daddr; /* IPv4, network order */
	__u32 dqpn;  /* BTH DestQP, host order, 24 bits */
};
#endif
#include "dcqcn_bpf.h"

/* ---- maps shared with mira-pfcd (created there, reused by name; identical definitions) ---- */
struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, 64);
	__type(key, __u32);
	__type(value, __u32);
	__uint(pinning, LIBBPF_PIN_BY_NAME);
} dscp_prio SEC(".maps"); /* priority + 1; 0 = unset (priority 0) */

struct {
	__uint(type, BPF_MAP_TYPE_HASH);
	__uint(max_entries, MIRA_FLOW_SLOTS);
	__type(key, struct mira_flow_key);
	__type(value, __u32);
	__uint(pinning, LIBBPF_PIN_BY_NAME);
} flow_slot SEC(".maps");

/* ---- own maps ---- */
struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, MIRA_NPRIO);
	__type(key, __u32);
	__type(value, __u32);
} np_enable SEC(".maps"); /* 1 = NP enabled on this priority */

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, MIRA_NPRIO);
	__type(key, __u32);
	__type(value, __u32);
	__uint(pinning, LIBBPF_PIN_BY_NAME);
} rp_enable SEC(".maps"); /* shared with rp/pfc (same definition): 1 = RP enabled on this priority */

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, DCQCN_CFG_N);
	__type(key, __u32);
	__type(value, __u64);
} dcqcn_cfg SEC(".maps");

struct {
	__uint(type, BPF_MAP_TYPE_LRU_HASH);
	__uint(max_entries, 4096);
	__type(key, struct mira_flow_key); /* (saddr, local QPN) */
	__type(value, __u64);              /* ktime of the last CNP request */
} last_cnp SEC(".maps");

struct {
	__uint(type, BPF_MAP_TYPE_PERCPU_ARRAY);
	__uint(max_entries, DCQCN_C_MAX);
	__type(key, __u32);
	__type(value, __u64);
} counters SEC(".maps");

struct {
	__uint(type, BPF_MAP_TYPE_PERCPU_ARRAY);
	__uint(max_entries, MIRA_FLOW_SLOTS);
	__type(key, __u32);
	__type(value, __u64);
	__uint(pinning, LIBBPF_PIN_BY_NAME);
} flow_bytes SEC(".maps"); /* wire-ish bytes (skb->len) per slotted flow; userspace sums over CPUs */

struct {
	__uint(type, BPF_MAP_TYPE_RINGBUF);
	__uint(max_entries, 256 * 1024);
} events SEC(".maps");

struct bth {
	__u8 opcode;
	__u8 flags;
	__be16 pkey;
	__u8 resv;
	__u8 dqpn[3];
	__u8 psn_a;
	__u8 psn[3];
};

struct roce {
	struct iphdr *ip;
	struct bth *bth;
	__u32 qpn;
	__u16 sport;
	__u8 prio;
	__u8 tos;
	__u8 smac[6];
	int ip_off; /* offset of the IP header from skb->data */
};

static __always_inline void bump(__u32 idx, __u64 n)
{
	__u64 *c = bpf_map_lookup_elem(&counters, &idx);
	if (c)
		*c += n; /* per-CPU slot: no atomics needed */
}

/* Parse Ethernet -> IPv4 (any IHL) -> UDP dport 4791 -> BTH. Returns 0 on a RoCEv2 packet. */
static __always_inline int parse_roce(struct __sk_buff *skb, struct roce *r)
{
	void *data = (void *)(long)skb->data;
	void *end = (void *)(long)skb->data_end;
	struct ethhdr *eth;
	struct iphdr *ip;
	struct udphdr *udp;
	struct bth *bth;
	__u32 ihl, dscp, *m;

	/* Eth + max IPv4 + UDP + BTH = 94 bytes. A non-linear skb may keep part of them in frags: pull them in (the
	 * pulled length never exceeds skb->len), then reload the packet pointers. */
	if (end - data < 94) {
		__u32 want = skb->len < 94 ? skb->len : 94;
		if (bpf_skb_pull_data(skb, want))
			return -1;
		data = (void *)(long)skb->data;
		end = (void *)(long)skb->data_end;
	}
	eth = data;
	if ((void *)(eth + 1) > end || eth->h_proto != bpf_htons(ETH_P_IP))
		return -1;
	ip = (void *)(eth + 1);
	if ((void *)(ip + 1) > end || ip->version != 4 || ip->protocol != IPPROTO_UDP)
		return -1;
	if (ip->frag_off & bpf_htons(IP_OFFSET | IP_MF))
		return -1;
	ihl = ip->ihl * 4;
	if (ihl < sizeof(*ip))
		return -1;
	udp = (void *)ip + ihl;
	if ((void *)(udp + 1) > end || udp->dest != bpf_htons(MIRA_ROCEV2_PORT))
		return -1;
	bth = (void *)(udp + 1);
	if ((void *)(bth + 1) > end)
		return -1;
	dscp = ip->tos >> 2;
	m = bpf_map_lookup_elem(&dscp_prio, &dscp);
	r->prio = (m && *m) ? (*m - 1) & (MIRA_NPRIO - 1) : 0;
	r->ip = ip;
	r->bth = bth;
	r->qpn = ((__u32)bth->dqpn[0] << 16) | ((__u32)bth->dqpn[1] << 8) | bth->dqpn[2];
	r->sport = bpf_ntohs(udp->source);
	r->tos = ip->tos;
	__builtin_memcpy(r->smac, eth->h_source, 6);
	r->ip_off = sizeof(*eth);
	return 0;
}

static __always_inline int emit(struct roce *r, __u32 type)
{
	struct dcqcn_event *e = bpf_ringbuf_reserve(&events, sizeof(*e), 0);

	if (!e) {
		bump(DCQCN_C_RINGBUF_FULL, 1);
		return -1;
	}
	e->ts = bpf_ktime_get_ns();
	e->type = type;
	e->saddr = r->ip->saddr;
	e->daddr = r->ip->daddr;
	e->qpn = r->qpn;
	e->sport = r->sport;
	e->prio = r->prio;
	e->pad = 0;
	__builtin_memcpy(e->smac, r->smac, 6);
	bpf_ringbuf_submit(e, 0);
	return 0;
}

static __always_inline int rp_on(__u32 i)
{
	__u32 *v = bpf_map_lookup_elem(&rp_enable, &i);
	return v && *v;
}

/* Hand-unrolled: a loop with an early return trips the verifier's loop detection on some kernels. */
static __always_inline int any_rp(void)
{
	return rp_on(0) || rp_on(1) || rp_on(2) || rp_on(3) || rp_on(4) || rp_on(5) || rp_on(6) || rp_on(7);
}

SEC("tcx/ingress")
int dcqcn_ingress(struct __sk_buff *skb)
{
	struct roce r;
	__u32 p;

	if (parse_roce(skb, &r))
		return TCX_NEXT;

	if (r.bth->opcode == MIRA_BTH_OP_CNP) {
		if (!any_rp())
			return TCX_NEXT;
		bump(DCQCN_C_CNP_RX, 1);
		emit(&r, DCQCN_EV_RP_CNP);
		return TC_ACT_SHOT;
	}

	if ((r.tos & MIRA_ECN_MASK) != MIRA_ECN_CE)
		return TCX_NEXT;
	p = r.prio;
	{
		__u32 *en = bpf_map_lookup_elem(&np_enable, &p);
		if (!en || !*en)
			return TCX_NEXT;
	}
	bump(DCQCN_C_NP_CE, 1);
	{
		struct mira_flow_key k = { .daddr = r.ip->saddr, .dqpn = r.qpn };
		__u32 c0 = DCQCN_CFG_K_NS;
		__u64 *kns = bpf_map_lookup_elem(&dcqcn_cfg, &c0);
		__u64 now = bpf_ktime_get_ns(), *last = bpf_map_lookup_elem(&last_cnp, &k);

		if (last && kns && *kns && now - *last < *kns) {
			bump(DCQCN_C_CNP_SUPPRESSED, 1);
			return TCX_NEXT;
		}
		/* Racing CPUs may both pass: at worst one extra CNP; harmless. */
		if (!emit(&r, DCQCN_EV_NP_CE)) {
			bpf_map_update_elem(&last_cnp, &k, &now, BPF_ANY);
			bump(DCQCN_C_NP_CNP_REQ, 1);
		}
	}
	return TCX_NEXT;
}

SEC("tcx/egress")
int dcqcn_egress(struct __sk_buff *skb)
{
	struct roce r;
	__u32 p, len = skb->len;
	struct mira_flow_key k;
	__u32 *slot;

	if (parse_roce(skb, &r))
		return TCX_NEXT;
	p = r.prio;
	{
		__u32 *en = bpf_map_lookup_elem(&rp_enable, &p);
		if (!en || !*en)
			return TCX_NEXT;
	}
	if (r.bth->opcode == MIRA_BTH_OP_CNP)
		return TCX_NEXT; /* our own CNPs: no ECT, not rate limited */

	k.daddr = r.ip->daddr;
	k.dqpn = r.qpn;
	slot = bpf_map_lookup_elem(&flow_slot, &k);
	if (slot) {
		__u32 s = *slot;
		__u64 *b = bpf_map_lookup_elem(&flow_bytes, &s);
		if (b)
			*b += len;
	} else {
		bump(DCQCN_C_RP_UNSLOTTED, 1);
	}

	if ((r.tos & MIRA_ECN_MASK) == MIRA_ECN_NOT_ECT) {
		/* ver/IHL + ToS form one 16-bit checksum word; write the new ToS, then fix the checksum incrementally. */
		__u8 vihl = *(__u8 *)r.ip, ntos = r.tos | MIRA_ECN_ECT0;
		__be16 old = bpf_htons(((__u16)vihl << 8) | r.tos), nw = bpf_htons(((__u16)vihl << 8) | ntos);
		int off = r.ip_off; /* pointers are invalid after the helpers below */

		if (bpf_skb_store_bytes(skb, off + 1, &ntos, 1, 0))
			return TCX_NEXT;
		if (bpf_l3_csum_replace(skb, off + 10, old, nw, 2))
			return TCX_NEXT;
		bump(DCQCN_C_ECT_SET, 1);
	}
	return TCX_NEXT;
}

char LICENSE[] SEC("license") = "GPL";
