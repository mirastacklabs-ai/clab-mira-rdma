// SPDX-License-Identifier: GPL-2.0
/*
 * mira-pfcd datapath: honour IEEE 802.1Qbb priority flow control on a host port (plan D28/D31).
 *
 * XDP (ingress): consume PFC frames (ethertype 0x8808, opcode 0x0101), update pause_until[prio], count indications.
 * tc (egress):   classify DSCP -> priority (dcb app map) into skb->priority.
 * qdisc (root):  BPF struct_ops qdisc with one FIFO per priority. Dequeue skips PFC-enabled priorities that are
 *                paused now and arms the qdisc watchdog, so a paused priority is held for as long as the pause
 *                is refreshed and released as soon as it clears. Packets are dropped only when a queue hits its
 *                (large) limit, and every such drop is counted in `drops`.
 */
#include <linux/bpf.h>
#include <linux/if_ether.h>
#include <linux/ip.h>
#include <linux/ipv6.h>
#include <linux/pkt_cls.h>
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_endian.h>
#include <bpf/bpf_tracing.h>
#include <bpf/bpf_core_read.h>
#include "pfc.h"

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, 4);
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

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, MIRA_NPRIO);
	__type(key, __u32);
	__type(value, __u64);
} drops SEC(".maps"); /* packets dropped because a priority queue hit its limit */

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
	skb->priority = (m && *m) ? (*m - 1) & (MIRA_NPRIO - 1) : 0;
	return TC_ACT_OK;
}

/* ---- BPF qdisc (struct_ops). Minimal kernel type definitions, relocated by name against the running kernel's BTF. */
#pragma clang attribute push(__attribute__((preserve_access_index)), apply_to = record)
struct sk_buff {
	__u32 len;
	__u32 priority;
};
struct qdisc_skb_head {
	__u32 qlen;
};
struct gnet_stats_queue {
	__u32 drops;
};
struct Qdisc {
	__u32 limit;
	struct qdisc_skb_head q;
	struct gnet_stats_queue qstats;
};
struct bpf_sk_buff_ptr {
	struct sk_buff *skb;
};
struct nlattr;
struct netlink_ext_ack;
struct Qdisc_ops {
	char id[16];
	int (*enqueue)(struct sk_buff *, struct Qdisc *, struct bpf_sk_buff_ptr *);
	struct sk_buff *(*dequeue)(struct Qdisc *);
	int (*init)(struct Qdisc *, struct nlattr *, struct netlink_ext_ack *);
	void (*reset)(struct Qdisc *);
	void (*destroy)(struct Qdisc *);
};
#pragma clang attribute pop

#define __kptr __attribute__((btf_type_tag("kptr")))
#define __contains(name, node) __attribute__((btf_decl_tag("contains:" #name ":" #node)))
#define private(name) SEC(".data." #name) __hidden __attribute__((aligned(8)))
#define NET_XMIT_SUCCESS 0
#define NET_XMIT_DROP 1
#define PRIO_LIMIT 1000000 /* packets per priority queue: effectively unbounded for a lab */
#define CREDIT_BURSTS 4    /* pacing credit while backlogged: at most this many bursts of lateness are caught up */
#define POLL_NS 50000      /* while a paused priority has packets: re-check at least every 50 us (early XON). XDP cannot
                            * kick a dequeue from outside the qdisc, so XON is noticed by this poll; the CPU cost (about
                            * 20k timer wake-ups/s) is only paid while a PFC priority is paused with packets held. */

extern void bpf_qdisc_skb_drop(struct sk_buff *skb, struct bpf_sk_buff_ptr *to_free) __ksym;
extern void bpf_qdisc_watchdog_schedule(struct Qdisc *sch, __u64 expire, __u64 delta_ns) __weak __ksym;
extern void bpf_qdisc_bstats_update(struct Qdisc *sch, const struct sk_buff *skb) __weak __ksym;
extern void bpf_kfree_skb(struct sk_buff *skb) __weak __ksym;
extern void *bpf_obj_new(__u64 local_type_id__k) __weak __ksym;
extern void bpf_obj_drop(void *p__alloc) __weak __ksym;
extern int bpf_list_push_back(struct bpf_list_head *head, struct bpf_list_node *node) __weak __ksym;
extern struct bpf_list_node *bpf_list_pop_front(struct bpf_list_head *head) __weak __ksym;
#define new_node(type) ((type *)bpf_obj_new(bpf_core_type_id_local(type)))

struct skb_node {
	struct sk_buff __kptr *skb;
	struct bpf_list_node node;
};

private(Q) struct bpf_spin_lock qlock;
private(Q) struct bpf_list_head q0 __contains(skb_node, node);
private(Q) struct bpf_list_head q1 __contains(skb_node, node);
private(Q) struct bpf_list_head q2 __contains(skb_node, node);
private(Q) struct bpf_list_head q3 __contains(skb_node, node);
private(Q) struct bpf_list_head q4 __contains(skb_node, node);
private(Q) struct bpf_list_head q5 __contains(skb_node, node);
private(Q) struct bpf_list_head q6 __contains(skb_node, node);
private(Q) struct bpf_list_head q7 __contains(skb_node, node);

static __u32 qcount[MIRA_NPRIO]; /* packets queued per priority (the qdisc runs under the root lock) */
static __u64 busy_until;         /* pacing: monotonic ns until which the (virtual) wire is busy */
static __u32 rr;                 /* round-robin start, so a busy priority cannot starve the others */

static int push(__u32 p, struct skb_node *n)
{
	int r = 1;
	bpf_spin_lock(&qlock);
	switch (p) {
	case 0: r = bpf_list_push_back(&q0, &n->node); break;
	case 1: r = bpf_list_push_back(&q1, &n->node); break;
	case 2: r = bpf_list_push_back(&q2, &n->node); break;
	case 3: r = bpf_list_push_back(&q3, &n->node); break;
	case 4: r = bpf_list_push_back(&q4, &n->node); break;
	case 5: r = bpf_list_push_back(&q5, &n->node); break;
	case 6: r = bpf_list_push_back(&q6, &n->node); break;
	default: r = bpf_list_push_back(&q7, &n->node); break;
	}
	bpf_spin_unlock(&qlock);
	return r;
}

static struct sk_buff *pop(__u32 p)
{
	struct bpf_list_node *node;
	struct skb_node *n;
	struct sk_buff *skb;

	bpf_spin_lock(&qlock);
	switch (p) {
	case 0: node = bpf_list_pop_front(&q0); break;
	case 1: node = bpf_list_pop_front(&q1); break;
	case 2: node = bpf_list_pop_front(&q2); break;
	case 3: node = bpf_list_pop_front(&q3); break;
	case 4: node = bpf_list_pop_front(&q4); break;
	case 5: node = bpf_list_pop_front(&q5); break;
	case 6: node = bpf_list_pop_front(&q6); break;
	default: node = bpf_list_pop_front(&q7); break;
	}
	bpf_spin_unlock(&qlock);
	if (!node)
		return NULL;
	n = container_of(node, struct skb_node, node);
	skb = bpf_kptr_xchg(&n->skb, NULL);
	bpf_obj_drop(n);
	return skb;
}

static __always_inline void count(void *map, __u32 p)
{
	__u64 *c = bpf_map_lookup_elem(map, &p);
	if (c)
		__sync_fetch_and_add(c, 1);
}

static __always_inline int paused(__u32 p, __u64 now, __u64 *until)
{
	__u32 *en = bpf_map_lookup_elem(&pfc_enable, &p);
	__u64 *pu = bpf_map_lookup_elem(&pause_until, &p);
	if (!en || !*en || !pu || *pu <= now)
		return 0;
	*until = *pu;
	return 1;
}

SEC("struct_ops/mira_enqueue")
int BPF_PROG(mira_enqueue, struct sk_buff *skb, struct Qdisc *sch, struct bpf_sk_buff_ptr *to_free)
{
	__u32 p = skb->priority & (MIRA_NPRIO - 1);
	struct skb_node *n;
	__u64 until, now = bpf_ktime_get_ns();
	__u32 k1 = MIRA_CFG_SPEED_MBPS, k2 = MIRA_CFG_BURST_BYTES;
	__u64 *speed = bpf_map_lookup_elem(&cfg, &k1), *burst = bpf_map_lookup_elem(&cfg, &k2);

	/* Token bucket: an idle qdisc earns at most one burst of credit; while backlogged, time lost to a late
	 * timer wake-up is caught up, bounded in dequeue (lateness is not lost), so the average rate holds on slow, jittery VMs. */
	if (!sch->q.qlen && speed && *speed && burst && busy_until + *burst * 8000 / *speed < now)
		busy_until = now - *burst * 8000 / *speed;
	if (qcount[p] >= PRIO_LIMIT)
		goto drop;
	n = new_node(struct skb_node);
	if (!n)
		goto drop;
	skb = bpf_kptr_xchg(&n->skb, skb);
	if (skb)
		bpf_qdisc_skb_drop(skb, to_free);
	if (push(p, n))
		goto drop_counted; /* the node (and its skb) was released by the failed push */
	qcount[p]++;
	sch->q.qlen++;
	if (paused(p, now, &until))
		count(&requests, p);
	return NET_XMIT_SUCCESS;
drop:
	bpf_qdisc_skb_drop(skb, to_free);
drop_counted:
	count(&drops, p);
	sch->qstats.drops++;
	return NET_XMIT_DROP;
}

SEC("struct_ops/mira_dequeue")
struct sk_buff *BPF_PROG(mira_dequeue, struct Qdisc *sch)
{
	__u64 now = bpf_ktime_get_ns(), until, wake = 0;
	__u32 start = rr++, k1 = MIRA_CFG_SPEED_MBPS, k2 = MIRA_CFG_BURST_BYTES;
	__u64 *speed = bpf_map_lookup_elem(&cfg, &k1), *burst = bpf_map_lookup_elem(&cfg, &k2);
	__u64 burst_ns = 0, total = 0;

	/* Pace at the port speed like a NIC at line rate (D32): a released pause must not burst faster than the link. */
	if (speed && *speed && burst) {
		burst_ns = *burst * 8000 / *speed;
		if (busy_until + CREDIT_BURSTS * burst_ns < now)
			busy_until = now - CREDIT_BURSTS * burst_ns; /* a late timer is caught up, but bounded */
		if (busy_until > now) {
			for (__u32 i = 0; i < MIRA_NPRIO; i++)
				total += qcount[i & (MIRA_NPRIO - 1)];
			if (total)
				bpf_qdisc_watchdog_schedule(sch, busy_until, 0);
			return NULL;
		}
	}

	for (__u32 i = 0; i < MIRA_NPRIO; i++) {
		__u32 p = (start + i) & (MIRA_NPRIO - 1);
		struct sk_buff *skb;

		if (!qcount[p])
			continue;
		if (paused(p, now, &until)) {
			if (!wake || until < wake)
				wake = until;
			continue;
		}
		skb = pop(p);
		if (!skb) {
			qcount[p] = 0;
			continue;
		}
		qcount[p]--;
		sch->q.qlen--;
		if (speed && *speed) {
			busy_until += (__u64)(skb->len + MIRA_WIRE_OVERHEAD) * 8000 / *speed;
		}
		bpf_qdisc_bstats_update(sch, skb);
		return skb;
	}
	if (wake) {
		/* Everything queued is paused: the pause time earns no pacing credit beyond one burst. */
		if (burst_ns && busy_until + burst_ns < now)
			busy_until = now - burst_ns;
		/* Packets are held: wake up when the pause expires, or sooner to notice a quanta-0 (XON) frame. */
		if (wake > now + POLL_NS)
			wake = now + POLL_NS;
		bpf_qdisc_watchdog_schedule(sch, wake, 0);
	}
	return NULL;
}

SEC("struct_ops/mira_init")
int BPF_PROG(mira_init, struct Qdisc *sch, struct nlattr *opt, struct netlink_ext_ack *extack)
{
	sch->limit = PRIO_LIMIT;
	busy_until = 0;
	return 0;
}

static long drain_one(__u32 idx, void *ctx)
{
	struct sk_buff *skb = pop(*(__u32 *)ctx);
	if (!skb)
		return 1;
	bpf_kfree_skb(skb);
	return 0;
}

static void drain(struct Qdisc *sch)
{
	for (__u32 p = 0; p < MIRA_NPRIO; p++) {
		__u32 pp = p;
		bpf_loop(PRIO_LIMIT, drain_one, &pp, 0);
		qcount[p] = 0;
	}
	sch->q.qlen = 0;
}

SEC("struct_ops/mira_reset")
void BPF_PROG(mira_reset, struct Qdisc *sch)
{
	drain(sch);
}

SEC("struct_ops/mira_destroy")
void BPF_PROG(mira_destroy, struct Qdisc *sch)
{
	drain(sch);
}

SEC(".struct_ops.link")
struct Qdisc_ops mira_pfc = {
	.enqueue = (void *)mira_enqueue,
	.dequeue = (void *)mira_dequeue,
	.init = (void *)mira_init,
	.reset = (void *)mira_reset,
	.destroy = (void *)mira_destroy,
	.id = "mira_pfc",
};

char LICENSE[] SEC("license") = "GPL";
