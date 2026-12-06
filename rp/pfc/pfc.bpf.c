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
 *                Packets tagged with a flow slot (flow.h, D42) go to a per-slot FIFO instead, paced at the slot's
 *                current flow_rate; they are never dropped for rate limiting.
 */
#include <linux/bpf.h>
#include <linux/if_ether.h>
#include <linux/ip.h>
#include <linux/ipv6.h>
#include <linux/in.h>
#include <linux/pkt_cls.h>
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_endian.h>
#include <bpf/bpf_tracing.h>
#include <bpf/bpf_core_read.h>
#include "pfc.h"
#define MIRA_FLOW_DEFINE_MAPS
#include "flow.h"
#include <linux/udp.h>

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
	__uint(pinning, LIBBPF_PIN_BY_NAME);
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

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, MIRA_NPRIO);
	__type(key, __u32);
	__type(value, __u32);
	__uint(pinning, LIBBPF_PIN_BY_NAME);
} rp_enable SEC(".maps"); /* 1 = DCQCN reaction point enabled on this priority (written by mira-dcqcn; keeps the qdisc installed) */

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, MIRA_FLOW_SLOTS);
	__type(key, __u32);
	__type(value, __u32);
	__uint(pinning, LIBBPF_PIN_BY_NAME);
} slot_qlen SEC(".maps"); /* packets queued per slot (written by the qdisc; mira-rpd releases a slot only at 0, flow.h) */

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
	void *data, *end;
	struct ethhdr *eth;
	struct mira_flow_key key = {};
	__u32 dscp, p, want = skb->len < 94 ? skb->len : 94; /* eth + max IPv4 header + UDP + BTH */
	int rdma = 0;

	if ((long)skb->data_end - (long)skb->data < want)
		bpf_skb_pull_data(skb, want); /* headers in a fragment: make them linear (invalidates pointers) */
	data = (void *)(long)skb->data;
	end = (void *)(long)skb->data_end;
	eth = data;

	/* Bits 8..15 carry the flow slot: never inherit them from SO_PRIORITY. */
	if ((void *)(eth + 1) > end) {
		skb->priority &= ~0xff00U;
		return TC_ACT_OK;
	}
	if (eth->h_proto == bpf_htons(ETH_P_IP)) {
		struct iphdr *ip = (void *)(eth + 1);
		if ((void *)(ip + 1) > end) {
			skb->priority &= ~0xff00U;
			return TC_ACT_OK;
		}
		dscp = ip->tos >> 2;
		if (ip->protocol == IPPROTO_UDP && ip->ihl >= 5 && !(ip->frag_off & bpf_htons(0x1fff))) {
			struct udphdr *udp = (void *)ip + ip->ihl * 4;
			__u8 *bth = (void *)(udp + 1);
			/* Never slot a CNP (opcode 0x81, sent by mira-rpd with the key of this host's own flow). */
			if ((void *)(bth + 8) <= end && udp->dest == bpf_htons(4791) && bth[0] != 0x81) {
				key.daddr = ip->daddr;
				key.dqpn = ((__u32)bth[5] << 16) | ((__u32)bth[6] << 8) | bth[7];
				rdma = 1;
			}
		}
	} else if (eth->h_proto == bpf_htons(ETH_P_IPV6)) {
		__u8 *ip6 = (void *)(eth + 1);
		if ((void *)(ip6 + 2) > end) {
			skb->priority &= ~0xff00U;
			return TC_ACT_OK;
		}
		dscp = (((ip6[0] & 0x0f) << 4) | (ip6[1] >> 4)) >> 2;
	} else {
		skb->priority &= ~0xff00U;
		return TC_ACT_OK;
	}

	__u32 *m = bpf_map_lookup_elem(&dscp_prio, &dscp);
	p = (m && *m) ? (*m - 1) & (MIRA_NPRIO - 1) : 0;
	skb->priority = p;
	/* Slot only on priorities where the reaction point is enabled. */
	if (rdma) {
		__u32 *rp = bpf_map_lookup_elem(&rp_enable, &p), z = 0;
		__u64 *hb = bpf_map_lookup_elem(&rpd_heartbeat, &z);
		if (rp && *rp && hb && bpf_ktime_get_ns() - *hb < MIRA_RPD_HB_NS) { /* a dead agent slots nothing */
			__u32 *sl = bpf_map_lookup_elem(&flow_slot, &key);
			if (sl && *sl < MIRA_FLOW_SLOTS)
				skb->priority = MIRA_PRIO_WITH_SLOT(p, *sl + 1);
		}
	}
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

/* Flow slots (D42): one FIFO per slot, in a map value so the slot index needs no 64-way switch. */
struct slot_q {
	struct bpf_spin_lock lock;
	struct bpf_list_head head __contains(skb_node, node);
};
struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, MIRA_FLOW_SLOTS);
	__type(key, __u32);
	__type(value, struct slot_q);
} slotq SEC(".maps");

static __u32 slot_cnt[MIRA_FLOW_SLOTS];  /* packets queued per slot */
static __u32 slot_prio[MIRA_FLOW_SLOTS]; /* priority of the slot's flow (PFC skip) */
static __u64 slot_next[MIRA_FLOW_SLOTS]; /* earliest departure of the slot's next packet, monotonic ns */
static __u64 slot_gate[MIRA_FLOW_SLOTS]; /* the slot's packets wait until deq_seq[prio] reaches this (order on assignment) */
static __u32 pslot[MIRA_NPRIO];          /* slotted packets queued per priority */
static __u64 enq_seq[MIRA_NPRIO];        /* unslotted packets ever enqueued / dequeued per priority */
static __u64 deq_seq[MIRA_NPRIO];
static __u32 slot_total;                 /* packets queued in all slots */
static __u32 flip;                       /* alternates slotted / unslotted preference */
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

static int push_slot(struct slot_q *q, struct skb_node *n)
{
	int r;
	bpf_spin_lock(&q->lock);
	r = bpf_list_push_back(&q->head, &n->node);
	bpf_spin_unlock(&q->lock);
	return r;
}

static struct sk_buff *pop_slot(__u32 s)
{
	struct bpf_list_node *node;
	struct skb_node *n;
	struct sk_buff *skb;
	struct slot_q *q;

	s &= MIRA_FLOW_SLOTS - 1;
	q = bpf_map_lookup_elem(&slotq, &s);
	if (!q)
		return NULL;
	bpf_spin_lock(&q->lock);
	node = bpf_list_pop_front(&q->head);
	bpf_spin_unlock(&q->lock);
	if (!node)
		return NULL;
	n = container_of(node, struct skb_node, node);
	skb = bpf_kptr_xchg(&n->skb, NULL);
	bpf_obj_drop(n);
	return skb;
}

static __always_inline void set_qlen(__u32 s)
{
	__u32 k = s & (MIRA_FLOW_SLOTS - 1), *q = bpf_map_lookup_elem(&slot_qlen, &k);
	__u64 i = k;
	barrier_var(i); /* the lookup spilled k: re-derive the bound for the verifier */
	i &= MIRA_FLOW_SLOTS - 1;
	if (q)
		*q = slot_cnt[i];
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
	__u32 s1 = MIRA_PRIO_SLOT(skb->priority), s = (s1 - 1) & (MIRA_FLOW_SLOTS - 1);
	struct slot_q *sq = NULL;
	struct skb_node *n;
	__u64 until, now = bpf_ktime_get_ns();
	__u32 k1 = MIRA_CFG_SPEED_MBPS, k2 = MIRA_CFG_BURST_BYTES;
	__u64 *speed = bpf_map_lookup_elem(&cfg, &k1), *burst = bpf_map_lookup_elem(&cfg, &k2);

	/* Token bucket: an idle qdisc earns at most one burst of credit; while backlogged, time lost to a late
	 * timer wake-up is caught up, bounded in dequeue (lateness is not lost), so the average rate holds on slow, jittery VMs. */
	if (!sch->q.qlen && speed && *speed && burst && busy_until + *burst * 8000 / *speed < now)
		busy_until = now - *burst * 8000 / *speed;
	if (s1 && s1 <= MIRA_FLOW_SLOTS) {
		sq = bpf_map_lookup_elem(&slotq, &s);
		if (!sq)
			goto drop;
		if (!slot_cnt[s]) {
			/* The slot's priority is fixed while it holds packets, so one FIFO never mixes priorities (PFC). Its
			 * packets wait for everything already queued in the priority FIFO: a flow that was unslotted until
			 * now must not be reordered. An idle flow earns at most one burst of credit. */
			slot_prio[s] = p;
			slot_gate[s] = enq_seq[p];
			if (speed && *speed && burst && slot_next[s] + *burst * 8000 / *speed < now)
				slot_next[s] = now - *burst * 8000 / *speed;
		} else if (slot_prio[s] != p) {
			sq = NULL; /* another priority on this flow: queue it unslotted */
		}
		if (sq && slot_cnt[s] >= PRIO_LIMIT)
			goto drop;
	}
	if (!sq && qcount[p] >= PRIO_LIMIT)
		goto drop;
	n = new_node(struct skb_node);
	if (!n)
		goto drop;
	skb = bpf_kptr_xchg(&n->skb, skb);
	if (skb)
		bpf_qdisc_skb_drop(skb, to_free);
	if (sq ? push_slot(sq, n) : push(p, n))
		goto drop_counted; /* the node (and its skb) was released by the failed push */
	if (sq) {
		slot_cnt[s]++;
		pslot[p]++;
		slot_total++;
		set_qlen(s);
	} else {
		qcount[p]++;
		enq_seq[p]++;
	}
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

struct scan {
	__u64 now, burst_ns, wake, sw, bn;
	__u32 pmask, best;
};

static long pause_cb(__u32 p, void *c)
{
	struct scan *sc = c;
	__u64 until;
	p &= MIRA_NPRIO - 1;
	if (paused(p, sc->now, &until)) {
		sc->pmask |= 1U << p;
		if ((qcount[p] || pslot[p]) && (!sc->wake || until < sc->wake))
			sc->wake = until;
	}
	return 0;
}

static long slot_cb(__u32 s, void *c)
{
	struct scan *sc = c;
	__u64 nx;
	s &= MIRA_FLOW_SLOTS - 1;
	nx = slot_next[s];
	if (!slot_cnt[s])
		return 0;
	if (sc->pmask & (1U << (slot_prio[s] & (MIRA_NPRIO - 1)))) {
		if (sc->burst_ns && nx + sc->burst_ns < sc->now)
			slot_next[s] = sc->now - sc->burst_ns;
		return 0;
	}
	if (deq_seq[slot_prio[s] & (MIRA_NPRIO - 1)] < slot_gate[s]) {
		/* Ordering gate: earlier packets of the priority FIFO go first; look again soon. */
		if (!sc->sw || sc->now + POLL_NS < sc->sw)
			sc->sw = sc->now + POLL_NS;
		return 0;
	}
	if (nx <= sc->now) {
		if (nx < sc->bn) {
			sc->bn = nx;
			sc->best = s;
		}
	} else if (!sc->sw || nx < sc->sw) {
		sc->sw = nx;
	}
	return 0;
}

SEC("struct_ops/mira_dequeue")
struct sk_buff *BPF_PROG(mira_dequeue, struct Qdisc *sch)
{
	__u64 now = bpf_ktime_get_ns(), wake = 0, sw = 0;
	struct scan sc = {};
	__u32 start = rr++, k1 = MIRA_CFG_SPEED_MBPS, k2 = MIRA_CFG_BURST_BYTES;
	__u64 *speed = bpf_map_lookup_elem(&cfg, &k1), *burst = bpf_map_lookup_elem(&cfg, &k2);
	__u64 burst_ns = 0;
	__u32 pmask, best;
	__u64 us = MIRA_NPRIO; /* 64-bit: survives the pop() call with its bound */
	struct sk_buff *skb = NULL;

	/* Pace at the port speed like a NIC at line rate (D32): a released pause must not burst faster than the link. */
	if (speed && *speed && burst) {
		burst_ns = *burst * 8000 / *speed;
		if (busy_until + CREDIT_BURSTS * burst_ns < now)
			busy_until = now - CREDIT_BURSTS * burst_ns; /* a late timer is caught up, but bounded */
		if (busy_until > now) {
			if (sch->q.qlen)
				bpf_qdisc_watchdog_schedule(sch, busy_until, 0);
			return NULL;
		}
	}

	/* PFC: which priorities are held now (applies to slotted flows too). The scans run as bpf_loop callbacks so the
	 * verifier checks each body once instead of unrolling every path of every iteration. */
	sc.now = now;
	sc.burst_ns = burst_ns;
	sc.bn = ~0ULL;
	sc.best = MIRA_FLOW_SLOTS;
	bpf_loop(MIRA_NPRIO, pause_cb, &sc, 0);
	/* Slotted flows: the eligible flow with the earliest next_tx. Held time earns no credit beyond one burst. */
	if (slot_total)
		bpf_loop(MIRA_FLOW_SLOTS, slot_cb, &sc, 0);
	pmask = sc.pmask;
	wake = sc.wake;
	sw = sc.sw;
	best = sc.best;
	/* Unslotted priorities: round-robin, exactly as before. */
	for (__u32 i = 0; i < MIRA_NPRIO; i++) {
		__u32 p = (start + i) & (MIRA_NPRIO - 1);
		if (!qcount[p] || (pmask & (1U << p)))
			continue;
		us = p;
		break;
	}

	flip ^= 1;
	if (best < MIRA_FLOW_SLOTS && (us >= MIRA_NPRIO || flip)) {
		__u32 s32 = best & (MIRA_FLOW_SLOTS - 1);
		__u64 s = s32; /* 64-bit: a 32-bit spill across the call would lose the bound */
		__u64 *rate = bpf_map_lookup_elem(&flow_rate, &s32);
		{ /* stale agent heartbeat: every slot drains unpaced (rate 0) */
			__u32 z = 0;
			__u64 *hb = bpf_map_lookup_elem(&rpd_heartbeat, &z);
			if (!hb || now - *hb >= MIRA_RPD_HB_NS)
				rate = NULL;
		}
		skb = pop_slot(s32);
		if (!skb) {
			__u32 c = slot_cnt[s], pr = slot_prio[s] & (MIRA_NPRIO - 1);
			sch->q.qlen = sch->q.qlen >= c ? sch->q.qlen - c : 0;
			slot_total = slot_total >= c ? slot_total - c : 0;
			pslot[pr] = pslot[pr] >= c ? pslot[pr] - c : 0;
			slot_cnt[s] = 0;
			set_qlen(s);
			if (sch->q.qlen)
				bpf_qdisc_watchdog_schedule(sch, now, 0); /* counters were out of step: look again at once */
			return NULL;
		}
		slot_cnt[s]--;
		slot_total--;
		if (pslot[slot_prio[s] & (MIRA_NPRIO - 1)])
			pslot[slot_prio[s] & (MIRA_NPRIO - 1)]--;
		set_qlen(s);
		if (rate && *rate) {
			/* The slot's current rate (kb/s): this packet's serialisation time at that rate. A late timer is
			 * caught up, but bounded as for the port (D32). */
			__u64 bf = burst ? *burst * 8000000 / *rate : 0, nx = slot_next[s];
			if (nx + CREDIT_BURSTS * bf < now)
				nx = now - CREDIT_BURSTS * bf;
			__u64 dt = (__u64)(skb->len + MIRA_WIRE_OVERHEAD) * 8000000 / *rate, ns = nx + dt;
			if (ns > now + dt)
				ns = now + dt; /* a rate increase applies at once, not after a stale far-future stamp */
			slot_next[s] = ns;
		} else {
			slot_next[s] = now; /* rate 0: unlimited (a slot that is draining after its flow ended) */
		}
	} else if (us < MIRA_NPRIO) {
		skb = pop(us);
		if (!skb) {
			qcount[us] = 0;
			deq_seq[us] = enq_seq[us];
			if (sch->q.qlen)
				bpf_qdisc_watchdog_schedule(sch, now, 0); /* counters were out of step: look again at once */
			return NULL;
		}
		qcount[us]--;
		deq_seq[us]++;
	}
	if (skb) {
		sch->q.qlen--;
		if (speed && *speed)
			busy_until += (__u64)(skb->len + MIRA_WIRE_OVERHEAD) * 8000 / *speed;
		bpf_qdisc_bstats_update(sch, skb);
		return skb;
	}
	if (wake) {
		/* Everything eligible is paused: the pause time earns no pacing credit beyond one burst. */
		if (burst_ns && busy_until + burst_ns < now)
			busy_until = now - burst_ns;
		/* Packets are held: wake up when the pause expires, or sooner to notice a quanta-0 (XON) frame. */
		if (wake > now + POLL_NS)
			wake = now + POLL_NS;
	}
	if (sw && (!wake || sw < wake))
		wake = sw;
	if (wake)
		bpf_qdisc_watchdog_schedule(sch, wake, 0);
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

static long drain_slot_one(__u32 idx, void *ctx)
{
	struct sk_buff *skb = pop_slot(*(__u32 *)ctx);
	if (!skb)
		return 1;
	bpf_kfree_skb(skb);
	return 0;
}

static void drain(struct Qdisc *sch)
{
	for (__u32 s = 0; s < MIRA_FLOW_SLOTS; s++) {
		__u32 ss = s;
		bpf_loop(PRIO_LIMIT, drain_slot_one, &ss, 0);
		slot_cnt[s] = 0;
		slot_next[s] = 0;
		slot_gate[s] = 0;
		set_qlen(s);
	}
	slot_total = 0;
	for (__u32 p = 0; p < MIRA_NPRIO; p++) {
		pslot[p] = 0;
		enq_seq[p] = deq_seq[p] = 0;
	}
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
