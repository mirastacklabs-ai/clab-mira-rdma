/* SPDX-License-Identifier: GPL-2.0 */
/*
 * Per-flow rate limiting contract between the host qdisc (pfc.bpf.c) and the DCQCN reaction point (rp/dcqcn, plan D42).
 *
 * A "flow" is one QP as seen on egress: key = (IPv4 daddr, BTH DestQP). Userspace (mira-rpd) assigns up to
 * MIRA_FLOW_SLOTS flows a slot in `flow_slot` and writes the slot's rate in kb/s into `flow_rate`.
 *
 * Tagging: the tc egress classifier (pfc.bpf.c) sets skb->priority to
 *     priority (bits 0..7, only bits 0..2 are used: the qdisc keeps using `priority & (MIRA_NPRIO-1)`)
 *   | (slot + 1) << 8   (bits 8..15; 0 = not slotted)
 * for IPv4 UDP dport 4791 packets whose (daddr, DestQP) is in `flow_slot`. The qdisc keeps one FIFO per slot and
 * reads flow_rate[slot] (kb/s, 0 = unlimited) on every dequeue, so a new rate applies from the next packet.
 *
 * Rules (enforced by the classifier and qdisc, relied on by mira-rpd):
 *  - CNPs (BTH opcode 0x81) are never slotted: they travel in their own priority queue.
 *  - A packet is slotted only if rp_enable[its priority] != 0 (pinned map, written by mira-dcqcn).
 *  - A slot holds one priority at a time (fixed when its FIFO goes from empty to non-empty); a packet of another
 *    priority on the same flow is queued unslotted.
 *  - Order: when a slot's FIFO becomes non-empty, its packets wait until the priority FIFO has dequeued everything
 *    that was enqueued before them, so assigning a slot mid-flow cannot reorder the QP.
 *  - Release: `slot_qlen` (pinned ARRAY[64] of u32, written by the qdisc) is the number of packets queued in each slot.
 *    mira-rpd must release a slot (delete its flow_slot entry, write flow_rate 0) only when slot_qlen[slot] == 0,
 *    otherwise packets queued before the release would be overtaken by the flow's unslotted ones.
 *  - Start order: mira-pfcd first, mira-rpd after. A mira-pfcd restart keeps the pins of dscp_prio, rp_enable, flow_slot,
 *    flow_rate and slot_qlen (same maps, no new ones) and re-installs the qdisc if rp_enable still has a priority on.
 *
 * Both maps are pinned by name under the per-device dir (/sys/fs/bpf/mira/<dev>/) by mira-pfcd. A second BPF object
 * (dcqcn.bpf.c) may declare the same maps (define MIRA_FLOW_DEFINE_MAPS) and reuse the pins with
 * bpf_map__set_pin_path() before load.
 */
#ifndef MIRA_FLOW_H
#define MIRA_FLOW_H
#include <linux/types.h>

#define MIRA_FLOW_SLOTS 64
/* Crash protection (QA R2): mira-rpd writes bpf_ktime_get_ns() into `rpd_heartbeat`[0] every tick while it has flows.
 * If it is older than this (mira_hb_stale), the classifier assigns no slot and the qdisc treats every slot's rate as unlimited (0), so
 * a dead agent cannot leave QPs paced at their last (possibly minimum) rate. */
#define MIRA_RPD_HB_NS 500000000ULL

/* Stale iff the heartbeat is older than MIRA_RPD_HB_NS. A heartbeat at or ahead of `now` is fresh: the agent can write
 * between a reader's ktime call and its map load (or CPUs can skew), and unsigned `now - hb` would wrap to a huge age. */
static inline int mira_hb_stale(__u64 now, __u64 hb)
{
	return hb < now && now - hb >= MIRA_RPD_HB_NS;
}

struct mira_flow_key {
	__u32 daddr; /* IPv4, network order */
	__u32 dqpn;  /* BTH DestQP, host order, 24 bits */
};

/* skb->priority helpers: MIRA_PRIO_SLOT(prio) is slot + 1 (0 = no slot); MIRA_PRIO_WITH_SLOT tags a priority. */
#define MIRA_PRIO_SLOT(prio) (((prio) >> 8) & 0xff)
#define MIRA_PRIO_WITH_SLOT(prio, slot1) (((prio) & 0xff) | ((__u32)(slot1) << 8))

#ifdef MIRA_FLOW_DEFINE_MAPS /* BPF side only; needs <bpf/bpf_helpers.h> first */
struct {
	__uint(type, BPF_MAP_TYPE_HASH);
	__uint(max_entries, MIRA_FLOW_SLOTS);
	__type(key, struct mira_flow_key);
	__type(value, __u32);
	__uint(pinning, LIBBPF_PIN_BY_NAME);
} flow_slot SEC(".maps"); /* (daddr, dqpn) -> slot 0..63 */

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, MIRA_FLOW_SLOTS);
	__type(key, __u32);
	__type(value, __u64);
	__uint(pinning, LIBBPF_PIN_BY_NAME);
} flow_rate SEC(".maps"); /* slot -> kb/s; 0 = free / unlimited */

struct {
	__uint(type, BPF_MAP_TYPE_ARRAY);
	__uint(max_entries, 1);
	__type(key, __u32);
	__type(value, __u64);
	__uint(pinning, LIBBPF_PIN_BY_NAME);
} rpd_heartbeat SEC(".maps"); /* CLOCK_MONOTONIC ns of the agent's last tick; see MIRA_RPD_HB_NS */
#endif
#endif
