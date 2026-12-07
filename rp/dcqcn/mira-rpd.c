// SPDX-License-Identifier: GPL-2.0
/*
 * mira-rpd: the host DCQCN agent (plan D40-D44, spec docs/specs/p4-dcqcn.md): notification point (NP) and reaction
 * point (RP) in one process per host container, on the port mira-pfcd manages.
 *
 *   mira-rpd [-f] [dev]    set up, then detach into the background (-f: stay in the foreground)
 *   mira-rpd stop          SIGTERM the running agent and wait for it
 *
 *   MIRA_RDMA_NETDEV (default eth1)   MIRA_PORT_SPEED Mb/s (default 1000)
 *   MIRA_DCQCN_TIME_SCALE S (default RPD_DEFAULT_TIME_SCALE; `mira` sets it per lab VM, plan D49)
 *
 * dcqcn.bpf.c detects (CE on data -> NP event, CNP -> RP event + SHOT) and counts; this agent decides:
 *   NP_CE  -> QP table lookup (local QPN -> remote QPN) -> CNP (A17) via AF_PACKET towards the CE packet's source MAC
 *   RP_CNP -> flow (peer, remote QPN) -> slot -> DCQCN math (dcqcn.c) -> flow_rate[slot] read by the host qdisc.
 * A timerfd tick (only while flows exist) drives the alpha timer, the rate-increase timer and the byte counter.
 * Control: /run/mira/rpd.sock, one request line, one reply (OK/ERR first line); mira-dcqcn is the client.
 *
 * The tcx links are held by this process and vanish with it (no more ECT marking, CNP consumption or byte counting).
 * What a crash leaves behind is state in the shared maps: rp_enable, flow_slot, flow_rate. A heartbeat (rpd_heartbeat,
 * bpf ktime written every tick while flows exist) lets the host qdisc and classifier ignore those entries when it is
 * older than MIRA_RPD_HB_NS: slots are not assigned and a slot's rate counts as unlimited, so QPs are not paced forever.
 * Never fatal to the container: it is started by mira-host-init (MIRA_DCQCN=on) or on demand by mira-dcqcn.
 */
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <ifaddrs.h>
#include <linux/if_packet.h>
#include <net/ethernet.h>
#include <net/if.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <dirent.h>
#include <fcntl.h>
#include <poll.h>
#include <sys/epoll.h>
#include <sys/file.h>
#include <sys/ioctl.h>
#include <sys/resource.h>
#include <sys/signalfd.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/timerfd.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>
#include <bpf/bpf.h>
#include <bpf/libbpf.h>
#include "../pfc/pfc.h"
#include "../pfc/flow.h"
#include "../pfc/qid.h"
#include "../pfc/qdisc.h"
#include "dcqcn_bpf.h"
#include "dcqcn.h"
#include "cnp.h"
#include "qptable.h"
#include "dcqcn.skel.h"

/* Time scale S (spec 3, D49) used when MIRA_DCQCN_TIME_SCALE is unset. Measured in
 * docs/findings/p4-calibration.md; this is the arm64/native default (4). `mira` passes the per-arch
 * value (amd64 lab VM = 32). */
#define RPD_DEFAULT_TIME_SCALE 4
#define RPD_DEFAULT_CNP_DSCP 48
#define RPD_SOCK "/run/mira/rpd.sock"
#define RPD_PID "/run/mira/rpd.pid"
#define RPD_RDMA_DEV_FILE "/run/mira/rdma-dev" /* written by mira-host-init: the rdma device of this netns's port */
#define RPD_MAX_REQ 255
#define RPD_MAX_REPLY (1u << 20)
#define RPD_NPQ 256
#define RPD_ACK_TIMEOUT_NS 268000000ULL /* perftest -u 16 (D39), for the R_min floor */
#define RPD_MAX_STALL_MS 267 /* below the ACK timeout; MIRA_DCQCN_STALL_MS (D58) */
#define RPD_MAX_TICK_NS 100000000ULL /* heartbeat bound is 500 ms (MIRA_RPD_HB_NS) */
#define RPD_MIN_HOLD_NS 50000000ULL /* never release a slot sooner than this after the last CNP */
#define RPD_ESCAPE_NS 50000000ULL /* a slotted flow with no egress byte after this long gets its remote QPN re-resolved */
#define RPD_RELEASE_PERIODS 64           /* back at line and no CNP for this many alpha periods: release the slot */
#define RPD_QPT_MAX_AGE_NS 20000000ULL
#define RPD_QPT_MIN_GAP_NS 20000000ULL

enum { FLOW_FREE = 0, FLOW_ACTIVE = 1 };

struct flow {
	int used;
	uint32_t peer; /* network order */
	uint32_t lqpn, dqpn;
	struct dcqcn_state st;
	uint64_t last_cnp_ns, last_bytes, written, cnps, cuts;
	uint64_t created_ns;  /* when the slot was assigned or last re-keyed */
	int seen_bytes;       /* the slot counted egress bytes since then (its key matches real packets) */
};

struct npq { /* NP per-QP CNP counters */
	int used;
	uint32_t lqpn, peer, rqpn;
	uint64_t sent;
};

struct rpd {
	const char *dev;
	int ifindex;
	uint8_t mac[6];
	char rdma_dev[QPT_DEVNAME_MAX];
	uint64_t speed_mbps;
	uint32_t scale;
	uint64_t stall_ns; /* host ACK stall allowance for the R_min floor (D58) */
	uint8_t cnp_dscp;
	struct dcqcn_params pp[MIRA_NPRIO];
	struct dcqcn *skel;
	struct bpf_link *l_in, *l_eg;
	struct ring_buffer *rb;
	int fd_hb, fd_qlen, fd_slot, fd_rate, fd_rp, fd_np, fd_cfg, fd_cnt, fd_bytes, fd_dscp;
	int ep, tfd, lfd, sfd, pktfd, ncpu;
	uint64_t *pc;
	uint64_t tick_ns;
	int timer_on;
	char pindir[300];
	struct qptable qpt;
	uint64_t qpt_ns, qpt_try_ns;
	struct flow flows[MIRA_FLOW_SLOTS];
	struct npq nq[RPD_NPQ];
	unsigned nq_next;
	uint16_t ip_id;
	uint64_t rp_rekeyed, slot_assign, slot_release, min_rc_kbps, np_unmapped, rp_unmapped, cnp_sent, send_err, rp_slots_full, rate_cuts;
	volatile sig_atomic_t stop;
};

static struct rpd R;

static void logf_(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
static void logf_(const char *fmt, ...)
{
	va_list ap;
	fputs("mira-rpd: ", stderr);
	va_start(ap, fmt);
	vfprintf(stderr, fmt, ap);
	va_end(ap);
	fputc('\n', stderr);
}

static uint64_t now_ns(void)
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return (uint64_t)t.tv_sec * 1000000000ULL + (uint64_t)t.tv_nsec;
}

/* ---- growable reply buffer ---- */
struct sb {
	char *p;
	size_t n, cap;
};
static void sbf(struct sb *s, const char *fmt, ...) __attribute__((format(printf, 2, 3)));
static void sbf(struct sb *s, const char *fmt, ...)
{
	va_list ap;
	int k;
	if (s->n + 512 > s->cap) {
		size_t nc = s->cap ? s->cap * 2 : 2048;
		char *np = nc <= RPD_MAX_REPLY ? realloc(s->p, nc) : NULL;
		if (!np)
			return;
		s->p = np;
		s->cap = nc;
	}
	va_start(ap, fmt);
	k = vsnprintf(s->p + s->n, s->cap - s->n, fmt, ap);
	va_end(ap);
	if (k > 0)
		s->n += (size_t)k < s->cap - s->n ? (size_t)k : s->cap - s->n - 1;
}

/* ---- parameters ---- */

static int params_defaults(struct rpd *r)
{
	uint64_t floor = dcqcn_rmin_floor_stall_kbps(1500, RPD_ACK_TIMEOUT_NS, r->stall_ns);
	for (int i = 0; i < MIRA_NPRIO; i++)
		if (dcqcn_params_scale(&r->pp[i], r->speed_mbps, r->scale, floor))
			return -1;
	return 0;
}

static int map_get(int fd, uint32_t k)
{
	uint32_t v = 0;
	if (fd >= 0)
		bpf_map_lookup_elem(fd, &k, &v);
	return v != 0;
}

/* RP parameters apply to every flow (the flow's priority is not known on the CNP path): the lowest RP-enabled
 * priority's set, else priority 0's. Same for the NP interval, which BPF holds in one global slot. */
static const struct dcqcn_params *eff_params(struct rpd *r, int fd)
{
	for (int i = 0; i < MIRA_NPRIO; i++)
		if (map_get(fd, i))
			return &r->pp[i];
	return &r->pp[0];
}

static void apply_np_cfg(struct rpd *r)
{
	uint32_t k = DCQCN_CFG_K_NS;
	uint64_t v = eff_params(r, r->fd_np)->np_k_ns;
	bpf_map_update_elem(r->fd_cfg, &k, &v, BPF_ANY);
}

static int any_rp(struct rpd *r)
{
	for (int i = 0; i < MIRA_NPRIO; i++)
		if (map_get(r->fd_rp, i))
			return 1;
	return 0;
}

/* ---- device info ---- */

/* The RDMA device of this container's port is named by mira-host-init in /run/mira/rdma-dev, after it created the device
 * (the agent may start before that, so the file is re-read on every table refresh). There is deliberately NO sysfs
 * fallback: RDMA devices of all hosts are visible in every netns and share the netdev name eth1, so "the only device on
 * eth1" can be another host's device (seen in 4 of 33 multi-host runs: the flow got the other host's remote QPN and was
 * never matched, so that sender ran unpaced). Without the file lookups fail closed. */
static void find_rdma_dev(struct rpd *r)
{
	char name[QPT_DEVNAME_MAX] = "";
	FILE *f = fopen(RPD_RDMA_DEV_FILE, "r");
	if (f) {
		if (fgets(name, sizeof(name), f))
			name[strcspn(name, "\r\n")] = 0;
		fclose(f);
	}
	for (const char *c = name; *c; c++)
		if (!((*c >= 'a' && *c <= 'z') || (*c >= 'A' && *c <= 'Z') || (*c >= '0' && *c <= '9') || *c == '_' || *c == '-' || *c == '.')) {
			name[0] = 0;
			break;
		}
	snprintf(r->rdma_dev, sizeof(r->rdma_dev), "%s", name);
}

/* ---- QP table ---- */

static int qp_find(struct rpd *r, uint32_t lqpn, struct qp_entry *out)
{
	const struct qp_entry *e = qpt_by_name_lqpn(&r->qpt, r->rdma_dev, lqpn); /* no device known: fail closed */
	if (!e)
		return 0;
	*out = *e;
	return 1;
}

/* Cached copy of the table, at most RPD_QPT_MAX_AGE_NS old (20 ms: perftest's CM retry re-creates QPs, so a QPN can map
 * to a new remote QPN at any time) and re-read at most once per 20 ms. `force` ignores the age (not the rate limit).
 * Returns a copy: the table may be rebuilt. */
static int qp_lookup_ex(struct rpd *r, uint32_t lqpn, struct qp_entry *out, int force)
{
	uint64_t t = now_ns();
	int hit = qp_find(r, lqpn, out);
	if (hit && !force && t - r->qpt_ns < RPD_QPT_MAX_AGE_NS)
		return 1;
	if (t - r->qpt_try_ns < RPD_QPT_MIN_GAP_NS)
		return hit;
	r->qpt_try_ns = t;
	find_rdma_dev(r);
	if (qpt_refresh(&r->qpt) < 0)
		return hit;
	r->qpt_ns = t;
	return qp_find(r, lqpn, out);
}

static int qp_lookup(struct rpd *r, uint32_t lqpn, struct qp_entry *out)
{
	return qp_lookup_ex(r, lqpn, out, 0);
}

/* ---- RP ---- */

static uint64_t slot_bytes(struct rpd *r, uint32_t slot)
{
	uint64_t s = 0;
	if (bpf_map_lookup_elem(r->fd_bytes, &slot, r->pc))
		return 0;
	for (int i = 0; i < r->ncpu; i++)
		s += r->pc[i];
	return s;
}

/* The qdisc exposes slot_qlen (packets queued per slot): a slot is released only when empty. An older qdisc without
 * the map counts as idle. */
static int slot_idle(struct rpd *r, uint32_t slot)
{
	uint32_t q = 0;
	if (r->fd_qlen < 0)
		return 1;
	if (bpf_map_lookup_elem(r->fd_qlen, &slot, &q))
		return 1;
	return q == 0;
}

static void write_rate(struct rpd *r, struct flow *f, uint32_t slot, const struct dcqcn_params *p)
{
	uint64_t v = f->st.rc >= p->line_kbps ? 0 : f->st.rc;
	if (v && (!r->min_rc_kbps || v < r->min_rc_kbps))
		r->min_rc_kbps = v;
	if (v == f->written)
		return;
	if (!bpf_map_update_elem(r->fd_rate, &slot, &v, BPF_ANY))
		f->written = v;
}

/* Release a slot. A slot key must never be deleted while the slot still queues packets: later packets of the QP
 * would then take the unslotted path and overtake the queued ones (reorder -> go-back-N). So a normal release needs
 * slot_qlen == 0 before AND after the key is deleted (a packet may have been enqueued in between: then the key goes
 * back and the release is retried on a later tick). `force` (RP switched off, agent stopping) deletes at once; the qdisc
 * drains the slot unpaced. Returns 1 if the slot was released. */
static int flow_release(struct rpd *r, uint32_t slot, int force)
{
	struct flow *f = &r->flows[slot];
	struct mira_flow_key k = { .daddr = f->peer, .dqpn = f->dqpn };
	uint64_t z = 0;

	if (!force && !slot_idle(r, slot))
		return 0;
	bpf_map_delete_elem(r->fd_slot, &k);
	if (!force && !slot_idle(r, slot)) {
		bpf_map_update_elem(r->fd_slot, &k, &slot, BPF_ANY);
		return 0;
	}
	bpf_map_update_elem(r->fd_rate, &slot, &z, BPF_ANY);
	memset(f, 0, sizeof(*f));
	r->slot_release++;
	return 1;
}

/* Heartbeat for the qdisc and classifier (flow.h): they stop pacing and slotting when it is stale. */
static void heartbeat(struct rpd *r)
{
	uint32_t k = 0;
	uint64_t v = now_ns();
	if (r->fd_hb >= 0)
		bpf_map_update_elem(r->fd_hb, &k, &v, BPF_ANY);
}

static void timer_set(struct rpd *r, int on)
{
	struct itimerspec it = { 0 };
	if (on) {
		it.it_interval.tv_sec = it.it_value.tv_sec = (time_t)(r->tick_ns / 1000000000ULL);
		it.it_interval.tv_nsec = it.it_value.tv_nsec = (long)(r->tick_ns % 1000000000ULL);
	}
	timerfd_settime(r->tfd, 0, &it, NULL);
	r->timer_on = on;
}

static void retick(struct rpd *r)
{
	const struct dcqcn_params *p = eff_params(r, r->fd_rp);
	uint64_t t = p->t_alpha_ns < p->t_inc_ns ? p->t_alpha_ns : p->t_inc_ns;
	r->tick_ns = t < 1000000ULL ? 1000000ULL : t; /* >= 1 ms granularity */
	if (r->tick_ns > RPD_MAX_TICK_NS)
		r->tick_ns = RPD_MAX_TICK_NS; /* the heartbeat rides on the tick */
	if (r->timer_on)
		timer_set(r, 1);
}

/* The flow's remote QPN changed: add the slot under the new key first, then drop the old one (both name the same slot,
 * so no packet is ever unslotted in between and nothing can overtake what the slot queues). */
static void flow_rekey(struct rpd *r, uint32_t slot, uint32_t new_dqpn)
{
	struct flow *f = &r->flows[slot];
	struct mira_flow_key nk = { .daddr = f->peer, .dqpn = new_dqpn }, ok = { .daddr = f->peer, .dqpn = f->dqpn };

	if (bpf_map_update_elem(r->fd_slot, &nk, &slot, BPF_ANY)) {
		logf_("rekey: flow_slot update failed: %s", strerror(errno));
		return;
	}
	bpf_map_delete_elem(r->fd_slot, &ok);
	f->dqpn = new_dqpn;
	f->created_ns = now_ns();
	f->seen_bytes = 0;
	f->last_bytes = slot_bytes(r, slot);
	r->rp_rekeyed++;
}

static void on_rp_cnp(struct rpd *r, const struct dcqcn_event *ev)
{
	const struct dcqcn_params *p = eff_params(r, r->fd_rp);
	struct qp_entry e;
	struct flow *f = NULL;
	uint64_t t = now_ns();
	uint32_t slot;

	if (!qp_lookup(r, ev->qpn, &e)) {
		r->rp_unmapped++;
		return;
	}
	/* A flow is a local QP on a peer. Its remote QPN can change (perftest's CM retry re-creates the QP): then the slot
	 * moves to the new key instead of a second slot being taken while the old key matches nothing. */
	for (slot = 0; slot < MIRA_FLOW_SLOTS; slot++)
		if (r->flows[slot].used && r->flows[slot].peer == ev->saddr && r->flows[slot].lqpn == ev->qpn) {
			f = &r->flows[slot];
			break; /* keep `slot`: it is the index write_rate() below uses */
		}
	if (f && f->dqpn != e.rqpn)
		flow_rekey(r, slot, e.rqpn);
	if (!f) {
		struct mira_flow_key k = { .daddr = ev->saddr, .dqpn = e.rqpn };
		for (slot = 0; slot < MIRA_FLOW_SLOTS && r->flows[slot].used != FLOW_FREE; slot++)
			;
		if (slot == MIRA_FLOW_SLOTS) {
			r->rp_slots_full++;
			return;
		}
		f = &r->flows[slot];
		memset(f, 0, sizeof(*f));
		f->used = FLOW_ACTIVE;
		r->slot_assign++;
		f->peer = ev->saddr;
		f->lqpn = ev->qpn;
		f->dqpn = e.rqpn;
		f->created_ns = t;
		dcqcn_init(&f->st, p, t);
		f->last_bytes = slot_bytes(r, slot);
		{ /* rate first, then the slot key: the qdisc never sees a slotted flow with a stale rate */
			uint64_t z = 0;
			bpf_map_update_elem(r->fd_rate, &slot, &z, BPF_ANY);
		}
		if (bpf_map_update_elem(r->fd_slot, &k, &slot, BPF_ANY)) {
			logf_("flow_slot update failed: %s", strerror(errno));
			memset(f, 0, sizeof(*f));
			return;
		}
		if (!r->timer_on)
			timer_set(r, 1);
	}
	heartbeat(r); /* before the first rate takes effect */
	f->cnps++;
	f->last_cnp_ns = t;
	if (dcqcn_on_cnp(&f->st, p, t)) {
		f->cuts++;
		r->rate_cuts++;
	}
	write_rate(r, f, slot, p);
}

static void on_tick(struct rpd *r)
{
	const struct dcqcn_params *p = eff_params(r, r->fd_rp);
	uint64_t t = now_ns(), hold = (p->t_alpha_ns > p->t_inc_ns ? p->t_alpha_ns : p->t_inc_ns) * RPD_RELEASE_PERIODS;
	int active = 0, rp = any_rp(r);

	if (hold < RPD_MIN_HOLD_NS)
		hold = RPD_MIN_HOLD_NS;
	heartbeat(r);
	for (uint32_t s = 0; s < MIRA_FLOW_SLOTS; s++) {
		struct flow *f = &r->flows[s];
		uint64_t b;
		if (!f->used)
			continue;
		if (!rp) { /* RP switched off: the qdisc drains the slot unpaced */
			flow_release(r, s, 1);
			continue;
		}
		b = slot_bytes(r, s);
		if (b > f->last_bytes)
			f->seen_bytes = 1;
		/* Escape detector: CNPs arrive for this flow but its slot never counted a byte, so the key matches nothing
		 * (stale or wrong remote QPN). Re-read the QP table now and re-key. */
		if (!f->seen_bytes && t - f->created_ns >= RPD_ESCAPE_NS) {
			struct qp_entry e;
			f->created_ns = t;
			if (qp_lookup_ex(r, f->lqpn, &e, 1) && e.rqpn != f->dqpn)
				flow_rekey(r, s, e.rqpn);
		}
		if (b >= f->last_bytes)
			dcqcn_on_bytes(&f->st, p, b - f->last_bytes);
		f->last_bytes = b;
		dcqcn_on_tick(&f->st, p, t);
		write_rate(r, f, s, p);
		/* idle: back at line rate, no CNP for a long hold, nothing queued in the slot */
		if (dcqcn_at_line(&f->st, p) && t - f->last_cnp_ns >= hold && flow_release(r, s, 0))
			continue;
		active++;
	}
	if (!active && r->timer_on)
		timer_set(r, 0);
}

/* ---- NP ---- */

static void on_np_ce(struct rpd *r, const struct dcqcn_event *ev)
{
	struct qp_entry e;
	struct cnp_params cp;
	uint8_t buf[CNP_FRAME_LEN + 8];
	struct sockaddr_ll sa;
	struct npq *q = NULL;
	size_t n;

	if (!qp_lookup(r, ev->qpn, &e)) {
		r->np_unmapped++;
		return;
	}
	if (!ev->daddr) { /* the CE packet's destination is this host's address: the CNP's source */
		r->send_err++;
		return;
	}
	memset(&cp, 0, sizeof(cp));
	memcpy(cp.dst_mac, ev->smac, 6);
	memcpy(cp.src_mac, r->mac, 6);
	cp.saddr = ntohl(ev->daddr);
	cp.daddr = ntohl(ev->saddr);
	cp.dscp = r->cnp_dscp;
	cp.ttl = 64;
	cp.ip_id = r->ip_id++;
	cp.sport = ev->sport;
	cp.dest_qp = e.rqpn;
	n = cnp_build(buf, sizeof(buf), &cp);
	if (!n)
		return;
	memset(&sa, 0, sizeof(sa));
	sa.sll_family = AF_PACKET;
	sa.sll_ifindex = r->ifindex;
	sa.sll_halen = 6;
	memcpy(sa.sll_addr, ev->smac, 6);
	if (sendto(r->pktfd, buf, n, MSG_DONTWAIT, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
		r->send_err++;
		return;
	}
	r->cnp_sent++;
	for (int i = 0; i < RPD_NPQ; i++)
		if (r->nq[i].used && r->nq[i].lqpn == ev->qpn && r->nq[i].peer == ev->saddr)
			q = &r->nq[i];
	if (!q) {
		q = &r->nq[r->nq_next++ % RPD_NPQ];
		memset(q, 0, sizeof(*q));
		q->used = 1;
		q->lqpn = ev->qpn;
		q->peer = ev->saddr;
	}
	q->rqpn = e.rqpn;
	q->sent++;
}

static int on_event(void *ctx, void *data, size_t n)
{
	struct rpd *r = ctx;
	const struct dcqcn_event *ev = data;
	if (n < sizeof(*ev))
		return 0;
	if (ev->type == DCQCN_EV_NP_CE)
		on_np_ce(r, ev);
	else if (ev->type == DCQCN_EV_RP_CNP)
		on_rp_cnp(r, ev);
	return 0;
}

/* ---- control socket ---- */

static uint64_t counter(struct rpd *r, enum dcqcn_counter c)
{
	uint32_t k = c;
	uint64_t s = 0;
	if (bpf_map_lookup_elem(r->fd_cnt, &k, r->pc))
		return 0;
	for (int i = 0; i < r->ncpu; i++)
		s += r->pc[i];
	return s;
}

static int parse_u64(const char *s, uint64_t *v)
{
	char *end;
	if (!s || !*s || *s == '-')
		return -1;
	errno = 0;
	*v = strtoull(s, &end, 10);
	return (errno || *end) ? -1 : 0;
}

static const char *stage_name(const struct dcqcn_state *s, const struct dcqcn_params *p)
{
	uint32_t hi = s->t_stage > s->bc_stage ? s->t_stage : s->bc_stage, lo = s->t_stage < s->bc_stage ? s->t_stage : s->bc_stage;
	if (!hi)
		return "cut";
	if (hi < p->f_stages)
		return "fast_recovery";
	return lo > p->f_stages ? "hyper_increase" : "additive_increase";
}

static void ip_str(uint32_t nbo, char *b, size_t n)
{
	inet_ntop(AF_INET, &nbo, b, (socklen_t)n);
}

static void show_params(struct sb *o, int json, const struct dcqcn_params *p, const char *indent)
{
	if (json) {
		sbf(o, "{\"k_us\":%llu,\"t_alpha_us\":%llu,\"t_i_us\":%llu,\"b_bytes\":%llu,\"f\":%u,\"g\":%u,\"r_ai_kbps\":%llu,"
		    "\"r_hai_kbps\":%llu,\"r_min_kbps\":%llu,\"reduce_gap_us\":%llu,\"line_kbps\":%llu}",
		    (unsigned long long)(p->np_k_ns / 1000), (unsigned long long)(p->t_alpha_ns / 1000),
		    (unsigned long long)(p->t_inc_ns / 1000), (unsigned long long)p->byte_thresh, p->f_stages, 1u << p->g_shift,
		    (unsigned long long)p->rai_kbps, (unsigned long long)p->rhai_kbps, (unsigned long long)p->rmin_kbps,
		    (unsigned long long)(p->reduce_gap_ns / 1000), (unsigned long long)p->line_kbps);
		return;
	}
	sbf(o, "%sk %lluus  t_alpha %lluus  t_i %lluus  b %llu  f %u  g 1/%u\n", indent, (unsigned long long)(p->np_k_ns / 1000),
	    (unsigned long long)(p->t_alpha_ns / 1000), (unsigned long long)(p->t_inc_ns / 1000), (unsigned long long)p->byte_thresh,
	    p->f_stages, 1u << p->g_shift);
	sbf(o, "%sr_ai %llukbps  r_hai %llukbps  r_min %llukbps  reduce_gap %lluus  line %llukbps\n", indent,
	    (unsigned long long)p->rai_kbps, (unsigned long long)p->rhai_kbps, (unsigned long long)p->rmin_kbps,
	    (unsigned long long)(p->reduce_gap_ns / 1000), (unsigned long long)p->line_kbps);
}

static void show_config(struct rpd *r, struct sb *o, int json)
{
	int shown = 0;
	if (json) {
		sbf(o, "{\"dev\":\"%s\",\"rdma_dev\":\"%s\",\"speed_mbps\":%llu,\"time_scale\":%u,\"cnp_dscp\":%u,\"prio\":[", r->dev,
		    r->rdma_dev, (unsigned long long)r->speed_mbps, r->scale, r->cnp_dscp);
		for (int i = 0; i < MIRA_NPRIO; i++) {
			sbf(o, "%s{\"prio\":%d,\"np\":\"%s\",\"rp\":\"%s\",\"params\":", i ? "," : "", i, map_get(r->fd_np, i) ? "on" : "off",
			    map_get(r->fd_rp, i) ? "on" : "off");
			show_params(o, 1, &r->pp[i], "");
			sbf(o, "}");
		}
		sbf(o, "]}\n");
		return;
	}
	sbf(o, "dev %s  speed %lluMbit  time-scale %u  cnp-dscp %u\n", r->dev, (unsigned long long)r->speed_mbps, r->scale, r->cnp_dscp);
	sbf(o, "np");
	for (int i = 0; i < MIRA_NPRIO; i++)
		sbf(o, " %d:%s", i, map_get(r->fd_np, i) ? "on" : "off");
	sbf(o, "\nrp");
	for (int i = 0; i < MIRA_NPRIO; i++)
		sbf(o, " %d:%s", i, map_get(r->fd_rp, i) ? "on" : "off");
	sbf(o, "\n");
	for (int i = 0; i < MIRA_NPRIO; i++)
		if (map_get(r->fd_np, i) || map_get(r->fd_rp, i)) {
			sbf(o, "prio %d\n", i);
			show_params(o, 0, &r->pp[i], "  ");
			shown = 1;
		}
	if (!shown) {
		sbf(o, "prio 0 (defaults; NP and RP are off)\n");
		show_params(o, 0, &r->pp[0], "  ");
	}
}

static void show_counters(struct rpd *r, struct sb *o, int json)
{
	struct { const char *n; uint64_t v; } c[] = {
		{ "cnp_sent", r->cnp_sent }, { "cnp_suppressed", counter(r, DCQCN_C_CNP_SUPPRESSED) },
		{ "np_unmapped", r->np_unmapped }, { "np_ce", counter(r, DCQCN_C_NP_CE) },
		{ "np_cnp_requests", counter(r, DCQCN_C_NP_CNP_REQ) }, { "cnp_send_errors", r->send_err },
		{ "cnp_rx", counter(r, DCQCN_C_CNP_RX) }, { "rate_cuts", r->rate_cuts }, { "rp_slots_full", r->rp_slots_full },
		{ "rp_unmapped", r->rp_unmapped }, { "slot_assign", r->slot_assign }, { "rp_rekeyed", r->rp_rekeyed }, { "slot_release", r->slot_release },
		{ "min_rc_kbps", r->min_rc_kbps }, { "rp_unslotted", counter(r, DCQCN_C_RP_UNSLOTTED) },
		{ "ect_set", counter(r, DCQCN_C_ECT_SET) }, { "ringbuf_full", counter(r, DCQCN_C_RINGBUF_FULL) },
	};
	int first = 1;
	if (json)
		sbf(o, "{");
	for (size_t i = 0; i < sizeof(c) / sizeof(c[0]); i++) {
		if (json)
			sbf(o, "%s\"%s\":%llu", i ? "," : "", c[i].n, (unsigned long long)c[i].v);
		else
			sbf(o, "%s %llu\n", c[i].n, (unsigned long long)c[i].v);
	}
	if (json)
		sbf(o, ",\"np_qps\":[");
	else
		sbf(o, "np_qps (peer lqpn rqpn cnp_sent)\n");
	for (int i = 0; i < RPD_NPQ; i++) {
		char ip[INET_ADDRSTRLEN];
		if (!r->nq[i].used)
			continue;
		ip_str(r->nq[i].peer, ip, sizeof(ip));
		if (json)
			sbf(o, "%s{\"peer\":\"%s\",\"lqpn\":%u,\"rqpn\":%u,\"cnp_sent\":%llu}", first ? "" : ",", ip, r->nq[i].lqpn,
			    r->nq[i].rqpn, (unsigned long long)r->nq[i].sent);
		else
			sbf(o, "  %s %u %u %llu\n", ip, r->nq[i].lqpn, r->nq[i].rqpn, (unsigned long long)r->nq[i].sent);
		first = 0;
	}
	if (json)
		sbf(o, "]}\n");
}

static void show_flows(struct rpd *r, struct sb *o, int json)
{
	const struct dcqcn_params *p = eff_params(r, r->fd_rp);
	int first = 1;
	if (json)
		sbf(o, "{\"flows\":[");
	else
		sbf(o, "%-15s %8s %8s %4s %10s %10s %8s %-17s %7s %5s\n", "peer", "lqpn", "rqpn", "slot", "rc_mbps", "rt_mbps", "alpha",
		    "stage", "cnp_rx", "cuts");
	for (uint32_t s = 0; s < MIRA_FLOW_SLOTS; s++) {
		struct flow *f = &r->flows[s];
		char ip[INET_ADDRSTRLEN];
		double alpha;
		if (f->used != FLOW_ACTIVE)
			continue;
		ip_str(f->peer, ip, sizeof(ip));
		alpha = (double)f->st.alpha / (double)DCQCN_ONE;
		if (json)
			sbf(o, "%s{\"peer\":\"%s\",\"lqpn\":%u,\"rqpn\":%u,\"slot\":%u,\"rc_kbps\":%llu,\"rt_kbps\":%llu,\"alpha\":%.6f,"
			    "\"stage\":\"%s\",\"t_stage\":%u,\"bc_stage\":%u,\"cnp_rx\":%llu,\"cuts\":%llu}",
			    first ? "" : ",", ip, f->lqpn, f->dqpn, s, (unsigned long long)f->st.rc, (unsigned long long)f->st.rt, alpha,
			    stage_name(&f->st, p), f->st.t_stage, f->st.bc_stage, (unsigned long long)f->cnps, (unsigned long long)f->cuts);
		else
			sbf(o, "%-15s %8u %8u %4u %10.3f %10.3f %8.4f %-17s %7llu %5llu\n", ip, f->lqpn, f->dqpn, s, (double)f->st.rc / 1000.0,
			    (double)f->st.rt / 1000.0, alpha, stage_name(&f->st, p), (unsigned long long)f->cnps, (unsigned long long)f->cuts);
		first = 0;
	}
	if (json)
		sbf(o, "]}\n");
}

/* The CNP leaves in priority 6 (strict on the switch): map its DSCP on the host unless the user did (stored prio + 1). */
static void map_cnp_dscp(struct rpd *r)
{
	uint32_t d = r->cnp_dscp, cur = 0, six = 7;
	bpf_map_lookup_elem(r->fd_dscp, &d, &cur);
	if (!cur)
		bpf_map_update_elem(r->fd_dscp, &d, &six, BPF_ANY);
}

static int set_param(struct rpd *r, int prio, const char *name, const char *val, const char **err)
{
	struct dcqcn_params cand = r->pp[prio], *p = &cand;
	uint64_t v;
	if (parse_u64(val, &v)) {
		*err = "value must be a non-negative integer";
		return -1;
	}
	if (!strcmp(name, "cnp_dscp")) {
		if (v > 63) {
			*err = "cnp_dscp must be 0-63";
			return -1;
		}
		r->cnp_dscp = (uint8_t)v;
		map_cnp_dscp(r);
		return 0;
	}
#define US(field) do { if (v > 1000000000ULL) { *err = "time values must be 0-1000000000 us"; return -1; } p->field = v * 1000; } while (0)
#define KBPS(field, lo) do { if (v < (lo) || v > p->line_kbps) { *err = "rates must be within 1..line rate (kb/s)"; return -1; } p->field = v; } while (0)
	if (!strcmp(name, "k"))
		US(np_k_ns);
	else if (!strcmp(name, "t_alpha")) {
		if (!v || v > 1000000000ULL) {
			*err = "t_alpha must be 1-1000000000 us";
			return -1;
		}
		p->t_alpha_ns = v * 1000;
	} else if (!strcmp(name, "t_i")) {
		if (!v || v > 1000000000ULL) {
			*err = "t_i must be 1-1000000000 us";
			return -1;
		}
		p->t_inc_ns = v * 1000;
	} else if (!strcmp(name, "reduce_gap"))
		US(reduce_gap_ns);
	else if (!strcmp(name, "b")) {
		if (v > (1ULL << 40)) {
			*err = "b must be 0 (off) .. 2^40 bytes";
			return -1;
		}
		p->byte_thresh = v;
	} else if (!strcmp(name, "f")) {
		if (v < 1 || v > 255) {
			*err = "f must be 1-255";
			return -1;
		}
		p->f_stages = (uint32_t)v;
	} else if (!strcmp(name, "g")) {
		uint32_t sh = 0;
		while (sh < 17 && (1ULL << sh) < v)
			sh++;
		if (v < 2 || v > 65536 || (1ULL << sh) != v) {
			*err = "g is the inverse gain, a power of two 2..65536 (256 = g 1/256)";
			return -1;
		}
		p->g_shift = sh;
	} else if (!strcmp(name, "r_ai"))
		KBPS(rai_kbps, 1);
	else if (!strcmp(name, "r_hai"))
		KBPS(rhai_kbps, 1);
	else if (!strcmp(name, "r_min")) {
		uint64_t floor = dcqcn_rmin_floor_stall_kbps(1500, RPD_ACK_TIMEOUT_NS, r->stall_ns);
		if (v < floor) {
			*err = "r_min is below the floor that keeps a QP's in-flight packets inside the RC ACK timeout (see show config)";
			return -1;
		}
		KBPS(rmin_kbps, 1);
	}
	else {
		*err = "unknown parameter (k t_alpha t_i b f g r_ai r_hai r_min reduce_gap cnp_dscp)";
		return -1;
	}
#undef US
#undef KBPS
	if (!dcqcn_params_valid(p)) {
		*err = "value rejected: the resulting parameter set is invalid (e.g. r_ai <= r_hai <= line, r_min <= line, timers > 0)";
		return -1;
	}
	r->pp[prio] = cand;
	return 0;
}

/* RP switched off or the agent stops: delete the keys and clear every rate at once. The qdisc then drains whatever a
 * slot still holds at the unlimited rate (rate 0), so nothing is paced any more. */
static void release_all(struct rpd *r)
{
	for (uint32_t s = 0; s < MIRA_FLOW_SLOTS; s++)
		if (r->flows[s].used)
			flow_release(r, s, 1);
	if (r->timer_on)
		timer_set(r, 0);
}

static int set_enable(struct rpd *r, int rp, int prio, int on, struct sb *o, const char **err)
{
	uint32_t k = (uint32_t)prio, v = on;
	int fd = rp ? r->fd_rp : r->fd_np;
	if (bpf_map_update_elem(fd, &k, &v, BPF_ANY)) {
		*err = "cannot update the enable map";
		return -1;
	}
	if (rp && !on && !any_rp(r))
		release_all(r);
	if (!rp && on)
		map_cnp_dscp(r);
	apply_np_cfg(r);
	retick(r);
	if (rp)
		sbf(o, "%s\n", r->dev); /* mira-dcqcn installs or removes the qdisc for this device */
	return 0;
}

/* One request line -> reply: "OK\n<body>" or "ERR <message>\n". */
static void handle_line(struct rpd *r, char *line, struct sb *o)
{
	char *tok[6];
	int n = 0, json = 0;
	const char *err = NULL;
	char *save = NULL, *t;

	for (t = strtok_r(line, " \t\r\n", &save); t; t = strtok_r(NULL, " \t\r\n", &save)) {
		if (n == 6) {
			sbf(o, "ERR too many arguments\n");
			return;
		}
		tok[n++] = t;
	}
	if (n && !strcmp(tok[n - 1], "json")) {
		json = 1;
		n--;
	}
	if (!n) {
		sbf(o, "ERR empty request\n");
	} else if (!strcmp(tok[0], "ping")) {
		sbf(o, "OK\n");
	} else if ((!strcmp(tok[0], "np") || !strcmp(tok[0], "rp")) && n == 3) {
		uint64_t p;
		int on = !strcmp(tok[1], "enable");
		if ((!on && strcmp(tok[1], "disable")) || parse_u64(tok[2], &p) || p >= MIRA_NPRIO) {
			sbf(o, "ERR usage: %s enable|disable <prio 0-7>\n", tok[0]);
			return;
		}
		sbf(o, "OK\n");
		if (set_enable(r, !strcmp(tok[0], "rp"), (int)p, on, o, &err)) {
			o->n = 0;
			sbf(o, "ERR %s\n", err);
		}
	} else if (!strcmp(tok[0], "set") && n == 4) {
		uint64_t p;
		if (parse_u64(tok[1], &p) || p >= MIRA_NPRIO) {
			sbf(o, "ERR priority must be 0-7\n");
			return;
		}
		if (set_param(r, (int)p, tok[2], tok[3], &err)) {
			sbf(o, "ERR %s\n", err);
			return;
		}
		apply_np_cfg(r);
		retick(r);
		sbf(o, "OK\n");
	} else if (!strcmp(tok[0], "show") && n == 2) {
		sbf(o, "OK\n");
		if (!strcmp(tok[1], "config"))
			show_config(r, o, json);
		else if (!strcmp(tok[1], "counters"))
			show_counters(r, o, json);
		else if (!strcmp(tok[1], "flows"))
			show_flows(r, o, json);
		else {
			o->n = 0;
			sbf(o, "ERR show config|counters|flows\n");
		}
	} else {
		sbf(o, "ERR unknown command (np|rp enable|disable <prio>, set <prio> <param> <value>, show config|counters|flows [json])\n");
	}
}

static void serve(struct rpd *r)
{
	char line[RPD_MAX_REQ + 2];
	struct timeval tv = { 0, 200000 };
	struct sb o = { 0 };
	size_t got = 0;
	uint64_t deadline = now_ns() + 200000000ULL; /* one budget for the whole request, however slowly it arrives */
	int c = accept4(r->lfd, NULL, NULL, SOCK_CLOEXEC | SOCK_NONBLOCK);
	if (c < 0)
		return;
	setsockopt(c, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
	while (got < RPD_MAX_REQ) {
		struct pollfd pfd = { .fd = c, .events = POLLIN };
		uint64_t t = now_ns();
		ssize_t k;
		if (t >= deadline || poll(&pfd, 1, (int)((deadline - t) / 1000000ULL) + 1) <= 0)
			break;
		k = read(c, line + got, RPD_MAX_REQ - got);
		if (k == 0 || (k < 0 && errno != EAGAIN && errno != EINTR))
			break;
		if (k > 0)
			got += (size_t)k;
		if (memchr(line, '\n', got))
			break;
	}
	line[got] = 0;
	if (!got || (!memchr(line, '\n', got) && got >= RPD_MAX_REQ))
		sbf(&o, "ERR request too long or empty\n");
	else
		handle_line(r, line, &o);
	for (size_t off = 0; off < o.n;) {
		ssize_t k = write(c, o.p + off, o.n - off);
		if (k < 0 && errno == EAGAIN) {
			struct pollfd pfd = { .fd = c, .events = POLLOUT };
			if (poll(&pfd, 1, 200) <= 0)
				break;
			continue;
		}
		if (k <= 0)
			break;
		off += (size_t)k;
	}
	free(o.p);
	close(c);
}

/* ---- setup and teardown ---- */

static void unpin_own(struct rpd *r)
{
	DIR *d = opendir(r->pindir);
	struct dirent *de;
	char p[400];
	while (d && (de = readdir(d))) {
		if (de->d_name[0] == '.')
			continue;
		snprintf(p, sizeof(p), "%s/%.60s", r->pindir, de->d_name);
		unlink(p);
	}
	if (d)
		closedir(d);
	rmdir(r->pindir);
}

static void cleanup(struct rpd *r)
{
	if (r->fd_slot >= 0 && r->fd_rate >= 0)
		release_all(r);
	if (r->fd_rp >= 0)
		for (uint32_t i = 0; i < MIRA_NPRIO; i++) {
			uint32_t z = 0;
			bpf_map_update_elem(r->fd_rp, &i, &z, BPF_ANY);
		}
	if (r->fd_rp >= 0 && r->dev) /* rp_enable is zero now: remove the qdisc if PFC does not need it either */
		mira_sync_qdisc("mira-rpd", r->dev);
	bpf_link__destroy(r->l_in);
	bpf_link__destroy(r->l_eg);
	ring_buffer__free(r->rb);
	if (r->pindir[0])
		unpin_own(r);
	dcqcn__destroy(r->skel);
	unlink(RPD_SOCK);
	unlink(RPD_PID);
}

static int open_pin(const char *dev, const char *name)
{
	char p[400];
	snprintf(p, sizeof(p), "%s/%s/%s", MIRA_PIN_ROOT, dev, name);
	return bpf_obj_get(p);
}

static int sock_alive(void)
{
	struct sockaddr_un a = { .sun_family = AF_UNIX };
	int s = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0), ok;
	snprintf(a.sun_path, sizeof(a.sun_path), "%s", RPD_SOCK);
	ok = s >= 0 && !connect(s, (struct sockaddr *)&a, sizeof(a));
	if (s >= 0)
		close(s);
	return ok;
}

/* Alive and not a zombie (the container's PID 1 is `sleep`, which never reaps its orphans). */
static int pid_alive(long pid)
{
	char p[64], st[256];
	FILE *f;
	char *c;
	int alive = 0;
	if (kill((pid_t)pid, 0))
		return 0;
	snprintf(p, sizeof(p), "/proc/%ld/stat", pid);
	if ((f = fopen(p, "r"))) {
		if (fgets(st, sizeof(st), f) && (c = strrchr(st, ')')) && c[1] == ' ')
			alive = c[2] != 'Z';
		fclose(f);
	}
	return alive;
}

static int cmd_stop(void)
{
	FILE *f = fopen(RPD_PID, "r");
	long pid = 0;
	if (f) {
		if (fscanf(f, "%ld", &pid) != 1)
			pid = 0;
		fclose(f);
	}
	if (pid > 1) { /* the pid file may be stale: only signal a process that is really mira-rpd */
		char p[64], comm[32] = "";
		FILE *c;
		snprintf(p, sizeof(p), "/proc/%ld/comm", pid);
		if ((c = fopen(p, "r"))) {
			if (fgets(comm, sizeof(comm), c))
				comm[strcspn(comm, "\n")] = 0;
			fclose(c);
		}
		if (strcmp(comm, "mira-rpd"))
			pid = 0;
	}
	if (pid <= 1 || kill((pid_t)pid, SIGTERM)) {
		fprintf(stderr, "mira-rpd: not running\n");
		return 0;
	}
	for (int i = 0; i < 100 && pid_alive(pid); i++)
		usleep(50000);
	return pid_alive(pid) ? 1 : 0;
}

static void make_dir(const char *p)
{
	mkdir(p, 0755);
}

static int setup(struct rpd *r, const char *dev)
{
	struct rlimit rl = { RLIM_INFINITY, RLIM_INFINITY };
	const char *sp = getenv("MIRA_PORT_SPEED"), *ts = getenv("MIRA_DCQCN_TIME_SCALE"), *st = getenv("MIRA_DCQCN_STALL_MS");
	char path[400];
	struct ifreq ifr;
	struct sockaddr_un ua = { .sun_family = AF_UNIX };
	int s, err;

	r->fd_hb = r->fd_qlen = r->fd_slot = r->fd_rate = r->fd_rp = r->fd_np = r->fd_cfg = r->fd_cnt = r->fd_bytes = r->fd_dscp = -1;
	r->ep = r->tfd = r->lfd = r->sfd = r->pktfd = -1;
	r->dev = dev;
	{
		uint64_t v;
		r->speed_mbps = 1000;
		r->scale = RPD_DEFAULT_TIME_SCALE;
		if (sp && *sp && (parse_u64(sp, &r->speed_mbps) || r->speed_mbps > 1000000)) {
			logf_("MIRA_PORT_SPEED must be a positive integer (Mb/s), got '%s'", sp);
			return -1;
		}
		if (st && *st) { /* empty = 0 */
			if (parse_u64(st, &v) || v > RPD_MAX_STALL_MS) {
				logf_("MIRA_DCQCN_STALL_MS must be an integer 0-%d, got '%s'", RPD_MAX_STALL_MS, st);
				return -1;
			}
			r->stall_ns = v * 1000000ULL;
		}
		if (ts && *ts) {
			if (parse_u64(ts, &v) || v > 100000) {
				logf_("MIRA_DCQCN_TIME_SCALE must be a positive integer, got '%s'", ts);
				return -1;
			}
			r->scale = (uint32_t)v;
		}
	}
	r->cnp_dscp = RPD_DEFAULT_CNP_DSCP;
	if (!r->speed_mbps || !r->scale || r->speed_mbps > 1000000) {
		logf_("MIRA_PORT_SPEED and MIRA_DCQCN_TIME_SCALE must be positive integers");
		return -1;
	}
	if (mira_valid_dev(dev)) {
		logf_("invalid or unknown device: %s", dev);
		return -1;
	}
	r->ifindex = (int)if_nametoindex(dev);
	if (params_defaults(r)) {
		logf_("MIRA_PORT_SPEED=%llu / MIRA_DCQCN_TIME_SCALE=%u give invalid DCQCN parameters", (unsigned long long)r->speed_mbps, r->scale);
		return -1;
	}
	qpt_init(&r->qpt);
	find_rdma_dev(r);
	setrlimit(RLIMIT_MEMLOCK, &rl);

	for (int t = 0;; t++) { /* mira-pfcd is started first but may still be pinning: retry briefly, then give up */
		int ok = 1;
		for (const char *m = "dscp_prio"; m; m = !strcmp(m, "dscp_prio") ? "flow_slot" : !strcmp(m, "flow_slot") ? "rp_enable" : NULL) {
			snprintf(path, sizeof(path), "%s/%s/%s", MIRA_PIN_ROOT, dev, m);
			if (access(path, F_OK)) {
				ok = 0;
				if (t >= 50)
					logf_("%s is missing: mira-pfcd is not running on %s", path, dev);
			}
		}
		if (ok)
			break;
		if (t >= 50)
			return -1;
		usleep(200000);
	}
	snprintf(r->pindir, sizeof(r->pindir), "%s/%s/dcqcn", MIRA_PIN_ROOT, dev);
	make_dir(r->pindir);
	unpin_own(r); /* stale pins of a crashed agent */
	make_dir(r->pindir);

	r->skel = dcqcn__open();
	if (!r->skel) {
		logf_("opening the eBPF object failed: %s", strerror(errno));
		return -1;
	}
#define REUSE(m) do { \
		snprintf(path, sizeof(path), "%s/%s/" #m, MIRA_PIN_ROOT, dev); \
		bpf_map__set_pin_path(r->skel->maps.m, path); \
	} while (0)
	REUSE(dscp_prio); REUSE(flow_slot); REUSE(rp_enable);
#undef REUSE
	snprintf(path, sizeof(path), "%s/flow_bytes", r->pindir);
	bpf_map__set_pin_path(r->skel->maps.flow_bytes, path);
	if (dcqcn__load(r->skel)) {
		logf_("loading the eBPF programs failed: %s", strerror(errno));
		return -1;
	}
#define PIN(m) do { \
		snprintf(path, sizeof(path), "%s/" #m, r->pindir); \
		if ((err = bpf_map__pin(r->skel->maps.m, path))) { logf_("pinning " #m " failed: %s", strerror(-err)); return -1; } \
	} while (0)
	PIN(np_enable); PIN(dcqcn_cfg); PIN(counters);
#undef PIN
	r->fd_slot = bpf_map__fd(r->skel->maps.flow_slot);
	r->fd_rp = bpf_map__fd(r->skel->maps.rp_enable);
	r->fd_dscp = bpf_map__fd(r->skel->maps.dscp_prio);
	r->fd_np = bpf_map__fd(r->skel->maps.np_enable);
	r->fd_cfg = bpf_map__fd(r->skel->maps.dcqcn_cfg);
	r->fd_cnt = bpf_map__fd(r->skel->maps.counters);
	r->fd_bytes = bpf_map__fd(r->skel->maps.flow_bytes);
	r->fd_qlen = open_pin(dev, "slot_qlen"); /* optional */
	r->fd_hb = open_pin(dev, "rpd_heartbeat"); /* optional (older mira-pfcd): no crash protection then */
	r->fd_rate = open_pin(dev, "flow_rate");
	if (r->fd_rate < 0) {
		logf_("cannot open the pinned flow_rate: %s", strerror(errno));
		return -1;
	}
	r->ncpu = libbpf_num_possible_cpus();
	if (r->ncpu < 1 || !(r->pc = calloc((size_t)r->ncpu, sizeof(uint64_t)))) {
		logf_("cannot size the per-CPU buffer");
		return -1;
	}
	/* Stale state from a previous agent in this netns: no flow is slotted, no rate applies. */
	for (uint32_t i = 0; i < MIRA_FLOW_SLOTS; i++) {
		uint64_t z = 0;
		bpf_map_update_elem(r->fd_rate, &i, &z, BPF_ANY);
	}
	{
		struct mira_flow_key k, nk;
		int have = bpf_map_get_next_key(r->fd_slot, NULL, &k) == 0;
		while (have) {
			have = bpf_map_get_next_key(r->fd_slot, &k, &nk) == 0;
			bpf_map_delete_elem(r->fd_slot, &k);
			k = nk;
		}
	}
	apply_np_cfg(r);
	retick(r);

	LIBBPF_OPTS(bpf_tcx_opts, to);
	r->l_in = bpf_program__attach_tcx(r->skel->progs.dcqcn_ingress, r->ifindex, &to);
	if (!r->l_in) {
		logf_("attaching tcx ingress failed: %s (kernel >= 6.6 needed)", strerror(errno));
		return -1;
	}
	r->l_eg = bpf_program__attach_tcx(r->skel->progs.dcqcn_egress, r->ifindex, &to);
	if (!r->l_eg) {
		logf_("attaching tcx egress failed: %s", strerror(errno));
		return -1;
	}
	r->rb = ring_buffer__new(bpf_map__fd(r->skel->maps.events), on_event, r, NULL);
	if (!r->rb) {
		logf_("ring buffer failed: %s", strerror(errno));
		return -1;
	}

	s = socket(AF_INET, SOCK_DGRAM | SOCK_CLOEXEC, 0);
	memset(&ifr, 0, sizeof(ifr));
	snprintf(ifr.ifr_name, IFNAMSIZ, "%s", dev);
	if (s < 0 || ioctl(s, SIOCGIFHWADDR, &ifr)) {
		logf_("cannot read the MAC of %s", dev);
		return -1;
	}
	memcpy(r->mac, ifr.ifr_hwaddr.sa_data, 6);
	close(s);
	r->pktfd = socket(AF_PACKET, SOCK_RAW | SOCK_CLOEXEC, 0);
	if (r->pktfd < 0) {
		logf_("socket(AF_PACKET) failed: %s", strerror(errno));
		return -1;
	}
	{
		int prio = 6; /* the CNP's priority (also set on the host by the DSCP map when NP is enabled) */
		setsockopt(r->pktfd, SOL_SOCKET, SO_PRIORITY, &prio, sizeof(prio));
	}

	make_dir("/run/mira");
	unlink(RPD_SOCK);
	snprintf(ua.sun_path, sizeof(ua.sun_path), "%s", RPD_SOCK);
	r->lfd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0);
	umask(0177); /* root only */
	if (r->lfd < 0 || bind(r->lfd, (struct sockaddr *)&ua, sizeof(ua)) || chmod(RPD_SOCK, 0600) || listen(r->lfd, 8)) {
		logf_("control socket %s failed: %s", RPD_SOCK, strerror(errno));
		return -1;
	}
	r->tfd = timerfd_create(CLOCK_MONOTONIC, TFD_CLOEXEC | TFD_NONBLOCK);
	{
		sigset_t m;
		sigemptyset(&m);
		sigaddset(&m, SIGTERM);
		sigaddset(&m, SIGINT);
		sigprocmask(SIG_BLOCK, &m, NULL);
		r->sfd = signalfd(-1, &m, SFD_CLOEXEC | SFD_NONBLOCK);
		signal(SIGPIPE, SIG_IGN);
	}
	r->ep = epoll_create1(EPOLL_CLOEXEC);
	if (r->tfd < 0 || r->sfd < 0 || r->ep < 0) {
		logf_("epoll setup failed: %s", strerror(errno));
		return -1;
	}
	{
		int fds[4] = { ring_buffer__epoll_fd(r->rb), r->tfd, r->lfd, r->sfd };
		for (int i = 0; i < 4; i++) {
			struct epoll_event ev = { .events = EPOLLIN, .data.fd = fds[i] };
			if (epoll_ctl(r->ep, EPOLL_CTL_ADD, fds[i], &ev)) {
				logf_("epoll_ctl failed: %s", strerror(errno));
				return -1;
			}
		}
	}
	return 0;
}

static void loop(struct rpd *r)
{
	int rbfd = ring_buffer__epoll_fd(r->rb);
	while (!r->stop) {
		struct epoll_event ev[8];
		int n = epoll_wait(r->ep, ev, 8, -1);
		for (int i = 0; i < n; i++) {
			int fd = ev[i].data.fd;
			if (fd == rbfd) {
				ring_buffer__consume(r->rb);
			} else if (fd == r->tfd) {
				uint64_t x;
				if (read(r->tfd, &x, sizeof(x)) > 0)
					on_tick(r);
			} else if (fd == r->lfd) {
				serve(r);
			} else if (fd == r->sfd) {
				r->stop = 1;
			}
		}
		/* A burst of events can starve nothing: the ring buffer is drained after every wakeup. */
		ring_buffer__consume(r->rb);
	}
}

int main(int argc, char **argv)
{
	int fg = 0, i = 1;
	const char *dev;
	char devbuf[IFNAMSIZ + 1];
	FILE *pf;

	if (i < argc && !strcmp(argv[i], "stop"))
		return cmd_stop();
	if (i < argc && !strcmp(argv[i], "-f")) {
		fg = 1;
		i++;
	}
	if (i < argc && argv[i][0] == '-') {
		fprintf(stderr, "usage: mira-rpd [-f] [dev] | mira-rpd stop\n");
		return 2;
	}
	dev = i < argc ? argv[i] : mira_env_dev(devbuf, sizeof(devbuf));
	{ /* single instance: the lock is held across fork() by the daemon child and dies with it */
		int lk;
		mkdir("/run/mira", 0755);
		lk = open("/run/mira/rpd.lock", O_RDWR | O_CREAT | O_CLOEXEC, 0600);
		if (lk < 0 || flock(lk, LOCK_EX | LOCK_NB)) {
			if (lk >= 0 && errno == EWOULDBLOCK) {
				fprintf(stderr, "mira-rpd: already running (or starting)\n");
				return 0;
			}
			fprintf(stderr, "mira-rpd: cannot take /run/mira/rpd.lock: %s\n", strerror(errno));
			return 1;
		}
	}
	if (sock_alive()) {
		fprintf(stderr, "mira-rpd: already running\n");
		return 0;
	}
	if (setup(&R, dev)) {
		cleanup(&R);
		return 1;
	}
	if (!fg) {
		pid_t p = fork();
		if (p < 0) {
			logf_("fork failed: %s", strerror(errno));
			cleanup(&R);
			return 1;
		}
		if (p > 0)
			_exit(0); /* the child owns the links and maps; exiting here must not detach them */
		setsid();
		{ /* log into the container's stderr (PID 1) so `docker logs` shows it; else a file */
			int fd = open("/proc/1/fd/2", O_WRONLY | O_APPEND);
			if (fd < 0)
				fd = open("/run/mira/rpd.log", O_WRONLY | O_CREAT | O_APPEND, 0600);
			if (fd >= 0) {
				dup2(fd, 2);
				close(fd);
			}
			fd = open("/dev/null", O_RDWR);
			if (fd >= 0) {
				dup2(fd, 0);
				dup2(fd, 1);
				close(fd);
			}
		}
	}
	{ /* A signalfd wakes up through the sighand of the process that created it: after fork() the child's one never
	   * fires (SIGTERM stayed pending and `mira-rpd stop` hung). Make a new one in the process that runs the loop. */
		sigset_t m;
		struct epoll_event ev = { .events = EPOLLIN };
		sigemptyset(&m);
		sigaddset(&m, SIGTERM);
		sigaddset(&m, SIGINT);
		epoll_ctl(R.ep, EPOLL_CTL_DEL, R.sfd, NULL);
		close(R.sfd);
		R.sfd = signalfd(-1, &m, SFD_CLOEXEC | SFD_NONBLOCK);
		ev.data.fd = R.sfd;
		if (R.sfd < 0 || epoll_ctl(R.ep, EPOLL_CTL_ADD, R.sfd, &ev)) {
			logf_("signalfd setup failed: %s", strerror(errno));
			cleanup(&R);
			return 1;
		}
	}
	if ((pf = fopen(RPD_PID, "w"))) {
		fprintf(pf, "%d\n", (int)getpid());
		fclose(pf);
	}
	logf_("DCQCN agent on %s (%llu Mb/s, time scale %u, rdma device '%s')", dev, (unsigned long long)R.speed_mbps, R.scale,
	      R.rdma_dev);
	loop(&R);
	logf_("stopping");
	cleanup(&R);
	return 0;
}
