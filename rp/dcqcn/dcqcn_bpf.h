/* SPDX-License-Identifier: GPL-2.0 */
/* Shared between dcqcn.bpf.c and userspace (mira-rpd, test_bpf): ringbuf events, counters, config indexes. */
#ifndef MIRA_DCQCN_BPF_H
#define MIRA_DCQCN_BPF_H

#ifndef __bpf__
#include <linux/types.h>
#endif

#define MIRA_ROCEV2_PORT 4791
#define MIRA_BTH_OP_CNP 0x81
#define MIRA_ECN_MASK 0x03
#define MIRA_ECN_NOT_ECT 0x00
#define MIRA_ECN_ECT0 0x02
#define MIRA_ECN_CE 0x03

#ifndef MIRA_NPRIO
#define MIRA_NPRIO 8
#endif

/* dcqcn_cfg[] indexes (u64 values). */
#define DCQCN_CFG_K_NS 0 /* NP minimum CNP interval per QP, in ns (already scaled by S); 0 = no filtering */
#define DCQCN_CFG_N 2

/* counters[] indexes (per-CPU u64; userspace sums over CPUs). */
enum dcqcn_counter {
	DCQCN_C_CNP_RX,         /* CNPs received and consumed (RP) */
	DCQCN_C_NP_CE,          /* CE-marked RoCEv2 data packets seen (NP-enabled priority) */
	DCQCN_C_NP_CNP_REQ,     /* CNP requests pushed to userspace (passed the interval filter) */
	DCQCN_C_CNP_SUPPRESSED, /* CE packets suppressed by the per-QP interval filter */
	DCQCN_C_ECT_SET,        /* Not-ECT packets changed to ECT(0) on egress */
	DCQCN_C_RP_UNSLOTTED,   /* egress RoCEv2 packets of RP priorities whose flow has no slot */
	DCQCN_C_RINGBUF_FULL,   /* events lost because the ringbuf was full */
	DCQCN_C_MAX
};

enum dcqcn_event_type {
	DCQCN_EV_NP_CE = 1,  /* NP: CE seen on a QP and the interval filter passed: userspace should send a CNP */
	DCQCN_EV_RP_CNP = 2, /* RP: a CNP arrived */
};

/* Fields by event type (all values host order unless noted):
 *   NP_CE:  saddr = data sender (network order), daddr = this host, qpn = local (receiver) QPN = BTH DestQP of the data packet,
 *           sport = UDP source port of the data packet, smac = its Ethernet source (next hop towards the sender).
 *   RP_CNP: saddr = CNP sender = our flow's peer (network order), qpn = BTH DestQP = our local QPN,
 *           sport/smac = of the CNP.
 */
struct dcqcn_event {
	__u64 ts;    /* bpf_ktime_get_ns() (CLOCK_MONOTONIC) */
	__u32 type;  /* enum dcqcn_event_type */
	__u32 saddr; /* IPv4, network order */
	__u32 daddr; /* IPv4, network order: the packet's destination (NP: this host, the CNP's source address) */
	__u32 qpn;   /* 24 bits */
	__u16 sport; /* UDP source port */
	__u8 prio;   /* 0..7 */
	__u8 smac[6];
	__u8 pad;
};

#endif
