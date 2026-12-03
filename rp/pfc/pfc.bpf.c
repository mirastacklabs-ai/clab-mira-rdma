// SPDX-License-Identifier: GPL-2.0
/*
 * mira-pfcd datapath: honour IEEE 802.1Qbb priority flow control on a host port.
 *
 * XDP (ingress): consume PFC frames (ethertype 0x8808, opcode 0x0101), update pause_until[prio], count indications.
 * tc (egress):   map DSCP -> priority; for PFC-enabled priorities that are paused, set the earliest departure time
 *                (skb->tstamp) so the fq qdisc holds the packet. The agent never drops.
 */
#include <linux/bpf.h>
#include <linux/if_ether.h>
#include <linux/ip.h>
#include <linux/ipv6.h>
#include <linux/pkt_cls.h>
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_endian.h>
#include "pfc.h"

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, 1);
	__type(key, __u32);
	__type(value, __u64);
} cfg SEC(".maps");

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, MIRA_NPRIO);
	__type(key, __u32);
	__type(value, __u64);
} pause_until SEC(".maps"); /* CLOCK_MONOTONIC ns; 0 = not paused */

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, MIRA_NPRIO);
	__type(key, __u32);
	__type(value, __u32);
} pfc_enable SEC(".maps"); /* 1 = PFC enabled on this priority */

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, 64);
	__type(key, __u32);
	__type(value, __u32);
} dscp_prio SEC(".maps"); /* priority + 1; 0 = unset (priority 0) */

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, MIRA_NPRIO);
	__type(key, __u32);
	__type(value, __u64);
} indications SEC(".maps"); /* PFC frames received that addressed the priority */

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, MIRA_NPRIO);
	__type(key, __u32);
	__type(value, __u64);
} requests SEC(".maps"); /* packets held (given a future departure time) */

struct pfc_frame {
	struct ethhdr eth;
	__be16 opcode;
	__be16 vector;
	__be16 quanta[MIRA_NPRIO];
} __attribute__((packed));

SEC("xdp.frags") /* multi-buffer capable: lets veth take XDP at the lab MTU (9500) */
int mira_pfc_rx(struct xdp_md *ctx)
{
	void *data = (void *)(long)ctx->data;
	void *end = (void *)(long)ctx->data_end;
	struct pfc_frame *f = data;
	__u32 k0 = MIRA_CFG_NSQ_MILLI;

	if ((void *)(f + 1) > end)
		return XDP_PASS; /* too short to be a PFC frame (also covers the 14-byte header check) */
	if (f->eth.h_proto != bpf_htons(MIRA_ETH_P_PAUSE) || f->opcode != bpf_htons(MIRA_PFC_OPCODE))
		return XDP_PASS;

	__u64 *nsq = bpf_map_lookup_elem(&cfg, &k0);
	__u64 now = bpf_ktime_get_ns();
	__u16 vec = bpf_ntohs(f->vector);

	for (__u32 i = 0; i < MIRA_NPRIO; i++) {
		if (!(vec & (1U << i)))
			continue;
		__u64 *pu = bpf_map_lookup_elem(&pause_until, &i);
		__u64 *ind = bpf_map_lookup_elem(&indications, &i);
		if (!pu || !ind || !nsq)
			continue;
		__u64 q = bpf_ntohs(f->quanta[i]);
		__sync_fetch_and_add(ind, 1);
		*pu = q ? now + q * *nsq / 1000 : 0;
	}
	return XDP_DROP;
}

SEC("tc")
int mira_pfc_tx(struct __sk_buff *skb)
{
	void *data = (void *)(long)skb->data;
	void *end = (void *)(long)skb->data_end;
	struct ethhdr *eth = data;
	__u32 dscp;

	if ((void *)(eth + 1) > end)
		return TC_ACT_OK;
	if (eth->h_proto == bpf_htons(ETH_P_IP)) {
		struct iphdr *ip = (void *)(eth + 1);
		if ((void *)(ip + 1) > end)
			return TC_ACT_OK;
		dscp = ip->tos >> 2;
	} else if (eth->h_proto == bpf_htons(ETH_P_IPV6)) {
		__u8 *ip6 = (void *)(eth + 1);
		if ((void *)(ip6 + 2) > end)
			return TC_ACT_OK;
		dscp = (((ip6[0] & 0x0f) << 4) | (ip6[1] >> 4)) >> 2;
	} else {
		return TC_ACT_OK;
	}

	__u32 *m = bpf_map_lookup_elem(&dscp_prio, &dscp);
	__u32 prio = (m && *m) ? (*m - 1) & (MIRA_NPRIO - 1) : 0;
	__u32 *en = bpf_map_lookup_elem(&pfc_enable, &prio);
	if (!en || !*en)
		return TC_ACT_OK;
	__u64 *pu = bpf_map_lookup_elem(&pause_until, &prio);
	if (!pu)
		return TC_ACT_OK;
	__u64 until = *pu;
	if (until > bpf_ktime_get_ns()) {
		if (skb->tstamp < until)
			skb->tstamp = until;
		__u64 *rq = bpf_map_lookup_elem(&requests, &prio);
		if (rq)
			__sync_fetch_and_add(rq, 1);
	}
	return TC_ACT_OK;
}

char LICENSE[] SEC("license") = "GPL";
