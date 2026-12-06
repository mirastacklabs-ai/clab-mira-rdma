// SPDX-License-Identifier: GPL-2.0
// Pure DCQCN math, see dcqcn.h.
#include "dcqcn.h"

static uint64_t min_u64(uint64_t a, uint64_t b) { return a < b ? a : b; }
static uint64_t max_u64(uint64_t a, uint64_t b) { return a > b ? a : b; }

static void clamp(struct dcqcn_state *s, const struct dcqcn_params *p)
{
	if (s->rt > p->line_kbps)
		s->rt = p->line_kbps;
	if (s->rc > s->rt)
		s->rc = s->rt;
	if (s->rc < p->rmin_kbps)
		s->rc = p->rmin_kbps;
	if (s->rt < s->rc)
		s->rt = s->rc;
}

/* One increase event (timer or byte stage), paper Fig. 7; stages count the events done before this one, so there are
 * exactly F fast-recovery events after a cut. Rc is rounded up so fast recovery reaches Rt. */
static void increase(struct dcqcn_state *s, const struct dcqcn_params *p)
{
	uint32_t mx = s->t_stage > s->bc_stage ? s->t_stage : s->bc_stage;
	uint32_t mn = s->t_stage < s->bc_stage ? s->t_stage : s->bc_stage;

	if (mx < p->f_stages) {
		/* fast recovery: Rt unchanged */
	} else if (mn > p->f_stages) {
		s->rt = min_u64(p->line_kbps, s->rt + (uint64_t)(mn - p->f_stages) * p->rhai_kbps);
	} else {
		s->rt = min_u64(p->line_kbps, s->rt + p->rai_kbps);
	}
	s->rc = (s->rt + s->rc + 1) >> 1;
	clamp(s, p);
}

void dcqcn_init(struct dcqcn_state *s, const struct dcqcn_params *p, uint64_t now_ns)
{
	s->rc = s->rt = p->line_kbps;
	s->alpha = DCQCN_ONE;
	s->byte_acc = 0;
	s->next_alpha_ns = now_ns + p->t_alpha_ns;
	s->next_inc_ns = now_ns + p->t_inc_ns;
	s->last_cut_ns = 0;
	s->t_stage = s->bc_stage = 0;
	s->cnp_in_period = false;
	s->cut_seen = false;
}

bool dcqcn_on_cnp(struct dcqcn_state *s, const struct dcqcn_params *p, uint64_t now_ns)
{
	/* settle the timers that expired before this CNP, so they don't see (and are not reset by) it */
	dcqcn_on_tick(s, p, now_ns);
	s->cnp_in_period = true;
	if (p->reduce_gap_ns && s->cut_seen && now_ns - s->last_cut_ns < p->reduce_gap_ns)
		return false;
	s->rt = s->rc;
	/* Rc <- max(Rmin, Rc * (1 - alpha/2)); rc <= 2^40 kb/s, alpha <= 2^20: product < 2^61 */
	s->rc -= (s->rc * s->alpha) >> (DCQCN_ALPHA_BITS + 1);
	/* alpha <- (1 - g) alpha + g */
	s->alpha = s->alpha - (s->alpha >> p->g_shift) + (DCQCN_ONE >> p->g_shift);
	if (s->alpha > DCQCN_ONE)
		s->alpha = DCQCN_ONE;
	s->t_stage = s->bc_stage = 0;
	s->byte_acc = 0;
	s->next_inc_ns = now_ns + p->t_inc_ns;
	s->last_cut_ns = now_ns;
	s->cut_seen = true;
	clamp(s, p);
	return true;
}

/*
 * At most DCQCN_MAX_CATCHUP expired periods of each timer are replayed per call; if the caller was away longer
 * (clock jump, stalled agent) the remaining periods are skipped and the deadline resynchronises to now + period.
 * With 64 periods at alpha g = 2^-8 that is already a 22% alpha decay, and 64 increase events are far beyond
 * fast recovery, so the skipped periods change the state by little.
 */
void dcqcn_on_tick(struct dcqcn_state *s, const struct dcqcn_params *p, uint64_t now_ns)
{
	int n;

	for (n = 0; n < DCQCN_MAX_CATCHUP && now_ns >= s->next_alpha_ns; n++) {
		if (!s->cnp_in_period)
			s->alpha -= s->alpha >> p->g_shift;
		s->cnp_in_period = false;
		s->next_alpha_ns += p->t_alpha_ns;
	}
	if (now_ns >= s->next_alpha_ns) /* clock jump: resynchronise */
		s->next_alpha_ns = now_ns + p->t_alpha_ns;

	for (n = 0; n < DCQCN_MAX_CATCHUP && now_ns >= s->next_inc_ns; n++) {
		increase(s, p);
		if (s->t_stage < UINT32_MAX)
			s->t_stage++;
		s->next_inc_ns += p->t_inc_ns;
	}
	if (now_ns >= s->next_inc_ns)
		s->next_inc_ns = now_ns + p->t_inc_ns;
}

void dcqcn_on_bytes(struct dcqcn_state *s, const struct dcqcn_params *p, uint64_t bytes)
{
	int n;

	if (!p->byte_thresh)
		return;
	s->byte_acc += bytes;
	for (n = 0; n < DCQCN_MAX_CATCHUP && s->byte_acc >= p->byte_thresh; n++) {
		s->byte_acc -= p->byte_thresh;
		increase(s, p);
		if (s->bc_stage < UINT32_MAX)
			s->bc_stage++;
	}
	if (s->byte_acc >= p->byte_thresh) /* more than MAX_CATCHUP stages at once: drop the remainder */
		s->byte_acc = 0;
}

bool dcqcn_at_line(const struct dcqcn_state *s, const struct dcqcn_params *p)
{
	return s->rc >= p->line_kbps && s->rt >= p->line_kbps;
}

bool dcqcn_np_allow(struct dcqcn_np_filter *f, uint64_t now_ns, uint64_t k_ns)
{
	if (f->seen && now_ns - f->last_ns < k_ns)
		return false;
	f->seen = true;
	f->last_ns = now_ns;
	return true;
}

/* ---- userspace-only helpers ---- */

void dcqcn_params_real(struct dcqcn_params *p)
{
	uint64_t line = DCQCN_REAL_LINE_KBPS;

	p->line_kbps = line;
	p->rmin_kbps = line / 1000;        /* chosen: 0.1% */
	p->rai_kbps = line / 200;          /* chosen: 0.5% (paper 0.1% at 40G); sim tuning, docs/findings/p4-dcqcn-tuning.md */
	p->rhai_kbps = line / 100;         /* chosen: 1% (2 x R_AI); not specified by the paper */
	p->byte_thresh = 100000000ULL;     /* paper 10 MB at 40G -> 100 MB at 400G (chosen) */
	p->t_alpha_ns = 55000;             /* paper */
	p->t_inc_ns = 55000;               /* paper */
	p->np_k_ns = 50000;                /* paper */
	p->reduce_gap_ns = 0;              /* chosen: off by default (every CNP cuts, as in the paper) */
	p->g_shift = 8;                    /* paper 1/256 */
	p->f_stages = 5;                   /* paper */
}

int dcqcn_params_valid(const struct dcqcn_params *p)
{
	return p->line_kbps > 0 && p->rmin_kbps > 0 && p->rmin_kbps <= p->line_kbps && p->rai_kbps > 0 &&
	       p->rai_kbps <= p->line_kbps && p->rhai_kbps >= p->rai_kbps && p->rhai_kbps <= p->line_kbps &&
	       p->t_alpha_ns > 0 && p->t_inc_ns > 0 && p->np_k_ns > 0 && p->g_shift >= 1 && p->g_shift <= 20 &&
	       p->f_stages >= 1 && p->f_stages <= 1000 ? 1 : 0;
}

int dcqcn_params_scale(struct dcqcn_params *out, uint64_t sim_mbps, uint32_t time_scale, uint64_t rmin_floor_kbps)
{
	struct dcqcn_params r;
	uint64_t sim = sim_mbps * 1000ULL; /* kb/s */
	uint64_t s = time_scale;

	if (!sim_mbps || sim_mbps > 100000000ULL || !s || s > 1000000ULL)
		return -1;
	dcqcn_params_real(&r);
	*out = r;
	out->line_kbps = sim;
	out->rai_kbps = r.rai_kbps * sim / r.line_kbps;
	out->rhai_kbps = r.rhai_kbps * sim / r.line_kbps;
	out->rmin_kbps = max_u64(r.rmin_kbps * sim / r.line_kbps, rmin_floor_kbps);
	out->byte_thresh = r.byte_thresh * sim / r.line_kbps * s;
	out->t_alpha_ns = r.t_alpha_ns * s;
	out->t_inc_ns = r.t_inc_ns * s;
	out->np_k_ns = r.np_k_ns * s;
	out->reduce_gap_ns = r.reduce_gap_ns * s;
	return dcqcn_params_valid(out) ? 0 : -1; /* e.g. R_AI rounds to 0 on a very slow port, or the floor exceeds line */
}

uint64_t dcqcn_rmin_floor_kbps(uint32_t mtu, uint64_t ack_timeout_ns)
{
	uint64_t bits = 2ULL * 64 * (mtu + 58) * 8;

	if (!ack_timeout_ns)
		return 0;
	return bits * 1000000ULL / ack_timeout_ns; /* bits/ns = Gb/s; x 1e6 = kb/s */
}

uint64_t dcqcn_rmin_floor_stall_kbps(uint32_t mtu, uint64_t ack_timeout_ns, uint64_t stall_ns)
{
	uint64_t base = dcqcn_rmin_floor_kbps(mtu, ack_timeout_ns), bits = 64ULL * (mtu + 58) * 8, w;

	if (!stall_ns)
		return base;
	if (stall_ns >= ack_timeout_ns)
		return UINT64_MAX;
	w = bits * 1000000ULL / (ack_timeout_ns - stall_ns);
	return w > base ? w : base;
}
