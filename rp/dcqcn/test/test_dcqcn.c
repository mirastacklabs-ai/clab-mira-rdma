// SPDX-License-Identifier: GPL-2.0
// DCQCN property tests (spec 4.3): seeded random event sequences, CASES cases per property, failing seed printed.
#include <string.h>

#include "../dcqcn.h"
#include "testutil.h"

static uint64_t seed_of(int prop, int c) { return 0xD0C0ULL * 1000003ULL + (uint64_t)prop * 7919ULL + (uint64_t)c; }

#define SEEDFMT "property %d case %d seed 0x%llx"
#define SEEDARGS prop, c, (unsigned long long)seed_of(prop, c)

static void rand_params(struct dcqcn_params *p, uint64_t *r)
{
	p->line_kbps = rnd_range(r, 10000, 400000000);
	p->rmin_kbps = rnd_range(r, p->line_kbps / 2000 + 1, p->line_kbps / 20 + 1);
	p->rai_kbps = rnd_range(r, p->line_kbps / 10000 + 1, p->line_kbps / 100 + 1);
	p->rhai_kbps = rnd_range(r, p->rai_kbps, p->rai_kbps * 20);
	p->byte_thresh = rnd(r) % 3 ? rnd_range(r, 1000, 100000000) : 0;
	p->t_alpha_ns = rnd_range(r, 1000, 10000000);
	p->t_inc_ns = rnd_range(r, 1000, 10000000);
	p->np_k_ns = rnd_range(r, 1000, 10000000);
	p->reduce_gap_ns = rnd(r) % 2 ? 0 : rnd_range(r, 1000, 10000000);
	p->g_shift = rnd_range(r, 2, 10);
	p->f_stages = rnd_range(r, 1, 8);
}

enum { EV_CNP, EV_TICK, EV_BYTES };

static int step(struct dcqcn_state *s, const struct dcqcn_params *p, uint64_t *now, uint64_t *r)
{
	switch (rnd(r) % 3) {
	case EV_CNP:
		*now += rnd(r) % (2 * p->t_inc_ns);
		return dcqcn_on_cnp(s, p, *now) ? 1 : 0;
	case EV_TICK:
		*now += rnd(r) % (3 * p->t_inc_ns);
		dcqcn_on_tick(s, p, *now);
		return 2;
	default:
		dcqcn_on_bytes(s, p, rnd(r) % (3 * (p->byte_thresh + 1000)));
		return 3;
	}
}

static int same(const struct dcqcn_state *a, const struct dcqcn_state *b)
{
	return a->rc == b->rc && a->rt == b->rt && a->alpha == b->alpha && a->byte_acc == b->byte_acc &&
	       a->next_alpha_ns == b->next_alpha_ns && a->next_inc_ns == b->next_inc_ns &&
	       a->last_cut_ns == b->last_cut_ns && a->t_stage == b->t_stage && a->bc_stage == b->bc_stage &&
	       a->cnp_in_period == b->cnp_in_period && a->cut_seen == b->cut_seen;
}

/* P1: Rmin <= Rc <= Rt <= line always; alpha in [0, 1] */
static int prop_bounds(int prop)
{
	for (int c = 0; c < CASES; c++) {
		uint64_t r = seed_of(prop, c), now = 0;
		struct dcqcn_params p;
		struct dcqcn_state s;

		rand_params(&p, &r);
		dcqcn_init(&s, &p, now);
		for (int i = 0; i < 200; i++) {
			step(&s, &p, &now, &r);
			CHECK(p.rmin_kbps <= s.rc && s.rc <= s.rt && s.rt <= p.line_kbps && s.alpha <= DCQCN_ONE,
			      SEEDFMT " step %d rc=%llu rt=%llu a=%llu", SEEDARGS, i, (unsigned long long)s.rc,
			      (unsigned long long)s.rt, (unsigned long long)s.alpha);
		}
	}
	return 0;
}

/* P2: a CNP never raises Rc and always raises alpha (unless already 1); Rt becomes the old Rc when it cuts.
 * on_cnp first settles expired timers (which may legitimately raise Rc), so the baseline is taken after that. */
static int prop_cnp(int prop)
{
	for (int c = 0; c < CASES; c++) {
		uint64_t r = seed_of(prop, c), now = 0;
		struct dcqcn_params p;
		struct dcqcn_state s;

		rand_params(&p, &r);
		dcqcn_init(&s, &p, now);
		for (int i = 0; i < 100; i++) {
			struct dcqcn_state b;
			int ev;

			step(&s, &p, &now, &r);
			now += rnd(&r) % p.t_inc_ns;
			dcqcn_on_tick(&s, &p, now);
			b = s;
			ev = dcqcn_on_cnp(&s, &p, now);
			CHECK(s.rc <= b.rc, SEEDFMT " Rc rose %llu -> %llu", SEEDARGS, (unsigned long long)b.rc,
			      (unsigned long long)s.rc);
			if (ev) {
				CHECK(b.alpha == DCQCN_ONE ? s.alpha == DCQCN_ONE : s.alpha > b.alpha,
				      SEEDFMT " alpha %llu -> %llu", SEEDARGS, (unsigned long long)b.alpha,
				      (unsigned long long)s.alpha);
				CHECK(s.rt == b.rc, SEEDFMT " Rt=%llu, want old Rc %llu", SEEDARGS, (unsigned long long)s.rt,
				      (unsigned long long)b.rc);
			} else {
				CHECK(s.rc == b.rc && s.alpha == b.alpha && s.rt == b.rt, SEEDFMT " hold-off changed state",
				      SEEDARGS);
			}
		}
	}
	return 0;
}

/* P3: without CNPs alpha decays monotonically and Rc reaches line within a computed number of timer events */
static int prop_recovery(int prop)
{
	for (int c = 0; c < CASES; c++) {
		uint64_t r = seed_of(prop, c), now = 0;
		struct dcqcn_params p;
		struct dcqcn_state s;
		uint64_t bound, ev = 0;

		rand_params(&p, &r);
		p.byte_thresh = 0; /* timer-driven only: additive phase, one R_AI per event */
		dcqcn_init(&s, &p, now);
		for (int i = 0; i < 1 + (int)(rnd(&r) % 5); i++) { /* push down first */
			now += rnd(&r) % p.t_inc_ns;
			dcqcn_on_cnp(&s, &p, now);
		}
		/* F fast events + ceil(line / R_AI) additive events to lift Rt, +2 x 64 for the halving convergence */
		bound = p.f_stages + (p.line_kbps + p.rai_kbps - 1) / p.rai_kbps + 2 * 64;
		while (!dcqcn_at_line(&s, &p) && ev < bound) {
			uint64_t a = s.alpha;

			now += p.t_inc_ns > p.t_alpha_ns ? p.t_inc_ns : p.t_alpha_ns;
			dcqcn_on_tick(&s, &p, now);
			CHECK(s.alpha <= a, SEEDFMT " alpha rose without CNP", SEEDARGS);
			ev++;
		}
		CHECK(dcqcn_at_line(&s, &p), SEEDFMT " not at line after %llu events (bound %llu) rc=%llu rt=%llu",
		      SEEDARGS, (unsigned long long)ev, (unsigned long long)bound, (unsigned long long)s.rc,
		      (unsigned long long)s.rt);
	}
	return 0;
}

/* P4: during fast recovery Rt is unchanged, Rc never exceeds Rt and never decreases */
static int prop_fast(int prop)
{
	for (int c = 0; c < CASES; c++) {
		uint64_t r = seed_of(prop, c), now = 0;
		struct dcqcn_params p;
		struct dcqcn_state s;

		rand_params(&p, &r);
		p.byte_thresh = 0;
		dcqcn_init(&s, &p, now);
		now += 1;
		dcqcn_on_cnp(&s, &p, now);
		for (uint32_t i = 0; i < p.f_stages; i++) {
			uint64_t rt = s.rt, rc = s.rc;

			now += p.t_inc_ns;
			dcqcn_on_tick(&s, &p, now);
			CHECK(s.rt == rt && s.rc <= s.rt && s.rc >= rc, SEEDFMT " fast event %u rt %llu->%llu rc %llu->%llu",
			      SEEDARGS, i, (unsigned long long)rt, (unsigned long long)s.rt, (unsigned long long)rc,
			      (unsigned long long)s.rc);
		}
	}
	return 0;
}

/* P5: determinism, and two flows in lockstep stay equal */
static int prop_determinism(int prop)
{
	for (int c = 0; c < CASES; c++) {
		uint64_t r = seed_of(prop, c), r2, r3, now2 = 0, now3 = 0, now = 0;
		struct dcqcn_params p;
		struct dcqcn_state a, b, d;

		rand_params(&p, &r);
		memset(&a, 0xAA, sizeof(a));
		memset(&b, 0x55, sizeof(b));
		memset(&d, 0, sizeof(d));
		dcqcn_init(&a, &p, 0);
		dcqcn_init(&b, &p, 0);
		dcqcn_init(&d, &p, 0);
		r2 = r3 = r ^ 0x1234;
		(void)now;
		for (int i = 0; i < 200; i++) {
			step(&a, &p, &now2, &r2);
			step(&b, &p, &now3, &r3);
			CHECK(same(&a, &b), SEEDFMT " step %d diverged", SEEDARGS, i);
		}
		/* replay the same stream from scratch */
		{
			uint64_t r4 = r ^ 0x1234, now4 = 0;

			for (int i = 0; i < 200; i++)
				step(&d, &p, &now4, &r4);
			CHECK(same(&a, &d), SEEDFMT " replay differs", SEEDARGS);
		}
	}
	return 0;
}

/* P6: parameter scaling preserves fractions (within 1 kb/s), timers x S, floor and bounds hold; bad input is refused */
static int prop_scaling(int prop)
{
	for (int c = 0; c < CASES; c++) {
		uint64_t r = seed_of(prop, c);
		uint64_t mbps = rnd_range(&r, 100, 100000), floor_k = rnd(&r) % 4 ? 0 : rnd_range(&r, 1, 50000);
		uint32_t s = rnd_range(&r, 1, 500);
		struct dcqcn_params re, o;
		uint64_t sim = mbps * 1000;
		int rc;

		dcqcn_params_real(&re);
		rc = dcqcn_params_scale(&o, mbps, s, floor_k);
		CHECK((rc == 0) == (floor_k <= sim), SEEDFMT " rc=%d floor=%llu sim=%llu", SEEDARGS, rc,
		      (unsigned long long)floor_k, (unsigned long long)sim);
		if (rc)
			continue;
		CHECK(dcqcn_params_valid(&o), SEEDFMT " scaled params invalid", SEEDARGS);
		CHECK(o.line_kbps == sim, SEEDFMT " line", SEEDARGS);
		/* |scaled - real*sim/real_line| < 1 kb/s */
		CHECK(o.rai_kbps * re.line_kbps <= re.rai_kbps * sim &&
		      o.rai_kbps * re.line_kbps + re.line_kbps > re.rai_kbps * sim, SEEDFMT " rai %llu", SEEDARGS,
		      (unsigned long long)o.rai_kbps);
		CHECK(o.t_alpha_ns == re.t_alpha_ns * s && o.t_inc_ns == re.t_inc_ns * s && o.np_k_ns == re.np_k_ns * s,
		      SEEDFMT " timers", SEEDARGS);
		CHECK(o.byte_thresh == re.byte_thresh * sim / re.line_kbps * s, SEEDFMT " B", SEEDARGS);
		CHECK(o.rmin_kbps >= floor_k, SEEDFMT " rmin floor", SEEDARGS);
		CHECK(o.g_shift == re.g_shift && o.f_stages == re.f_stages, SEEDFMT " g/F unscaled", SEEDARGS);
	}
	return 0;
}

/* P7: NP filter emits at most ceil(window / K) + 1 CNPs per QP, and none closer than K */
static int prop_np(int prop)
{
	for (int c = 0; c < CASES; c++) {
		uint64_t r = seed_of(prop, c), now = rnd(&r) % 1000, t0 = now, k = rnd_range(&r, 1000, 1000000), last = 0;
		struct dcqcn_np_filter f = { 0 };
		uint64_t n = 0, w;
		int i, first = 1;

		for (i = 0; i < 500; i++) {
			now += rnd(&r) % (k / 2 + 1);
			if (dcqcn_np_allow(&f, now, k)) {
				CHECK(first || now - last >= k, SEEDFMT " CNPs %llu ns apart (K=%llu)", SEEDARGS,
				      (unsigned long long)(now - last), (unsigned long long)k);
				first = 0;
				last = now;
				n++;
			}
		}
		w = now - t0;
		CHECK(n <= (w + k - 1) / k + 1, SEEDFMT " %llu CNPs in %llu ns, K=%llu", SEEDARGS, (unsigned long long)n,
		      (unsigned long long)w, (unsigned long long)k);
	}
	return 0;
}

/* ---- reference model: double precision, applied to one event at a time from the integer state (no accumulation) ---- */

struct refst {
	double rc, rt, alpha;
};

static void ref_increase(struct refst *x, const struct dcqcn_params *p, uint32_t t, uint32_t bc)
{
	uint32_t mx = t > bc ? t : bc, mn = t < bc ? t : bc;

	if (mx < p->f_stages) {
	} else if (mn > p->f_stages) {
		x->rt += (double)(mn - p->f_stages) * (double)p->rhai_kbps;
	} else {
		x->rt += (double)p->rai_kbps;
	}
	if (x->rt > (double)p->line_kbps)
		x->rt = (double)p->line_kbps;
	x->rc = (x->rt + x->rc) / 2;
	if (x->rc > x->rt)
		x->rc = x->rt;
	if (x->rc < (double)p->rmin_kbps)
		x->rc = (double)p->rmin_kbps;
}

static struct refst ref_of(const struct dcqcn_state *s)
{
	struct refst x = { (double)s->rc, (double)s->rt, (double)s->alpha / (double)DCQCN_ONE };

	return x;
}

#define NEAR(a, b, tol) ((a) - (b) <= (tol) && (b) - (a) <= (tol))

/* P8: each event matches the double-precision model: Rt exactly, Rc within 1 kb/s, alpha within 2 Q20 ulp */
static int prop_reference(int prop)
{
	for (int c = 0; c < CASES; c++) {
		uint64_t r = seed_of(prop, c), now = 0;
		struct dcqcn_params p;
		struct dcqcn_state s;
		double g, ulp = 2.0 / (double)DCQCN_ONE;

		rand_params(&p, &r);
		p.reduce_gap_ns = 0;
		g = 1.0 / (double)(1ULL << p.g_shift);
		dcqcn_init(&s, &p, now);
		for (int i = 0; i < 150; i++) {
			struct refst x = ref_of(&s);
			int kind = rnd(&r) % 4;

			if (kind == 0) { /* CNP strictly inside the current periods */
				uint64_t lim = s.next_alpha_ns < s.next_inc_ns ? s.next_alpha_ns : s.next_inc_ns;

				if (lim <= now + 1)
					continue;
				now += rnd(&r) % (lim - now);
				dcqcn_on_cnp(&s, &p, now);
				x.rt = x.rc;
				x.rc = x.rc * (1.0 - x.alpha / 2);
				if (x.rc < (double)p.rmin_kbps)
					x.rc = (double)p.rmin_kbps;
				x.alpha = (1 - g) * x.alpha + g;
				if (x.alpha > 1)
					x.alpha = 1;
			} else if (kind == 1) { /* exactly the alpha timer */
				if (s.next_alpha_ns >= s.next_inc_ns)
					continue;
				now = s.next_alpha_ns;
				if (!s.cnp_in_period)
					x.alpha = (1 - g) * x.alpha;
				dcqcn_on_tick(&s, &p, now);
			} else if (kind == 2) { /* exactly the increase timer */
				if (s.next_inc_ns >= s.next_alpha_ns)
					continue;
				now = s.next_inc_ns;
				ref_increase(&x, &p, s.t_stage, s.bc_stage);
				dcqcn_on_tick(&s, &p, now);
			} else { /* exactly one byte stage */
				if (!p.byte_thresh)
					continue;
				ref_increase(&x, &p, s.t_stage, s.bc_stage);
				dcqcn_on_bytes(&s, &p, p.byte_thresh - s.byte_acc);
			}
			CHECK(NEAR(x.rt, (double)s.rt, 0.0), SEEDFMT " kind %d step %d: Rt %llu, model %.1f", SEEDARGS,
			      kind, i, (unsigned long long)s.rt, x.rt);
			CHECK(NEAR(x.rc, (double)s.rc, 1.0), SEEDFMT " kind %d step %d: Rc %llu, model %.1f", SEEDARGS, kind, i,
			      (unsigned long long)s.rc, x.rc);
			CHECK(NEAR(x.alpha, (double)s.alpha / (double)DCQCN_ONE, ulp), SEEDFMT " kind %d step %d: alpha", SEEDARGS,
			      kind, i);
		}
	}
	return 0;
}

static struct dcqcn_params tp(void)
{
	struct dcqcn_params p = { .line_kbps = 100000000, .rmin_kbps = 1000, .rai_kbps = 10, .rhai_kbps = 100,
				  .byte_thresh = 1000, .t_alpha_ns = 100, .t_inc_ns = 1000, .np_k_ns = 50,
				  .g_shift = 4, .f_stages = 3 };

	return p;
}

/* targeted: alpha decays only in CNP-free periods */
static int test_alpha_periods(void)
{
	struct dcqcn_params p = tp();
	struct dcqcn_state s;
	uint64_t a1, a2;

	dcqcn_init(&s, &p, 0);
	dcqcn_on_tick(&s, &p, 50 * 100); /* 50 periods of silence: alpha decays */
	a1 = s.alpha;
	CHECK(a1 < DCQCN_ONE, "alpha did not decay");
	dcqcn_on_cnp(&s, &p, 50 * 100 + 40); /* mid-period CNP */
	a2 = s.alpha;
	CHECK(a2 > a1, "CNP did not raise alpha");
	dcqcn_on_tick(&s, &p, 51 * 100); /* the period containing the CNP: no decay */
	CHECK(s.alpha == a2, "alpha decayed in a period that had a CNP");
	dcqcn_on_tick(&s, &p, 52 * 100); /* next, CNP-free period: decay by exactly alpha >> g */
	CHECK(s.alpha == a2 - (a2 >> p.g_shift), "alpha %llu, want %llu", (unsigned long long)s.alpha,
	      (unsigned long long)(a2 - (a2 >> p.g_shift)));
	return 0;
}

/* targeted: event F+1 is additive, hyper step = (min(T,BC)-F) * R_HAI with a non-zero byte threshold */
static int test_increase_phases(void)
{
	struct dcqcn_params p = tp();
	struct dcqcn_state s;
	uint64_t now = 1, rt0;
	uint32_t F = p.f_stages;

	dcqcn_init(&s, &p, 0);
	dcqcn_on_cnp(&s, &p, now);
	dcqcn_on_cnp(&s, &p, now + 1); /* two cuts so that Rt is well below line */
	dcqcn_on_cnp(&s, &p, now + 2);
	now += 2;
	rt0 = s.rt;
	CHECK(rt0 < p.line_kbps / 2, "setup: Rt %llu", (unsigned long long)rt0);
	for (uint32_t i = 0; i < F; i++) { /* F fast recovery events: Rt untouched */
		now += p.t_inc_ns;
		dcqcn_on_tick(&s, &p, now);
		CHECK(s.rt == rt0 && s.t_stage == i + 1, "fast recovery event %u moved Rt", i);
	}
	now += p.t_inc_ns;
	dcqcn_on_tick(&s, &p, now); /* event F+1: additive */
	CHECK(s.rt == rt0 + p.rai_kbps, "event F+1 not additive: rt %llu, want %llu", (unsigned long long)s.rt,
	      (unsigned long long)(rt0 + p.rai_kbps));
	/* advance both counters past F: byte stages until bc = F + 3, timers until t = F + 3 */
	while (s.bc_stage < F + 3)
		dcqcn_on_bytes(&s, &p, p.byte_thresh);
	while (s.t_stage < F + 2) {
		now += p.t_inc_ns;
		dcqcn_on_tick(&s, &p, now);
	}
	rt0 = s.rt;
	now += p.t_inc_ns;
	dcqcn_on_tick(&s, &p, now); /* t_stage F+2 -> min(T,BC) = F+2 before this event: hyper, (F+2-F) = 2 steps */
	CHECK(s.rt == rt0 + 2 * p.rhai_kbps, "hyper step: rt %llu, want %llu", (unsigned long long)s.rt,
	      (unsigned long long)(rt0 + 2 * p.rhai_kbps));
	rt0 = s.rt;
	dcqcn_on_bytes(&s, &p, p.byte_thresh); /* bc = F+3, t = F+3: 3 steps */
	CHECK(s.rt == rt0 + 3 * p.rhai_kbps, "hyper step (byte event): rt %llu, want %llu", (unsigned long long)s.rt,
	      (unsigned long long)(rt0 + 3 * p.rhai_kbps));
	return 0;
}

/* targeted: scaling against fixed numbers (1000 Mb/s, S = 25) */
static int test_scaling_numbers(void)
{
	struct dcqcn_params o;

	CHECK(dcqcn_params_scale(&o, 1000, 25, 0) == 0, "scale failed");
	CHECK(o.line_kbps == 1000000 && o.rai_kbps == 5000 && o.rhai_kbps == 10000 && o.rmin_kbps == 1000,
	      "rates %llu %llu %llu %llu", (unsigned long long)o.line_kbps, (unsigned long long)o.rai_kbps,
	      (unsigned long long)o.rhai_kbps, (unsigned long long)o.rmin_kbps);
	CHECK(o.byte_thresh == 6250000, "B = %llu", (unsigned long long)o.byte_thresh);
	CHECK(o.t_alpha_ns == 1375000 && o.t_inc_ns == 1375000 && o.np_k_ns == 1250000, "timers");
	CHECK(o.g_shift == 8 && o.f_stages == 5 && o.reduce_gap_ns == 0, "g/F/reduce");
	CHECK(dcqcn_params_scale(&o, 200, 125, dcqcn_rmin_floor_kbps(1500, 268000000ULL)) == 0, "scale 200");
	CHECK(o.rai_kbps == 1000 && o.rmin_kbps == 5952 && o.byte_thresh == 6250000,
	      "200 Mb/s, S=125: rai %llu rmin %llu B %llu", (unsigned long long)o.rai_kbps,
	      (unsigned long long)o.rmin_kbps, (unsigned long long)o.byte_thresh);
	CHECK(dcqcn_rmin_floor_kbps(1500, 268000000ULL) == 5952, "floor %llu",
	      (unsigned long long)dcqcn_rmin_floor_kbps(1500, 268000000ULL));
	/* D58: stall allowance. arm64 (stall 0): the 2x floor; amd64 (185 ms of 268 ms): 64 x 1558 x 8 / 83 ms = 9610 kb/s */
	CHECK(dcqcn_rmin_floor_stall_kbps(1500, 268000000ULL, 0) == 5952, "stall 0 floor");
	CHECK(dcqcn_rmin_floor_stall_kbps(1500, 268000000ULL, 185000000ULL) == 9610, "amd64 floor %llu",
	      (unsigned long long)dcqcn_rmin_floor_stall_kbps(1500, 268000000ULL, 185000000ULL));
	CHECK(dcqcn_rmin_floor_stall_kbps(1500, 268000000ULL, 100000000ULL) == 5952,
	      "a small stall keeps the larger 2x floor (64 x 1558 x 8 / 168 ms = 4748 < 5952)");
	CHECK(dcqcn_rmin_floor_stall_kbps(1500, 268000000ULL, 268000000ULL) == UINT64_MAX &&
	      dcqcn_rmin_floor_stall_kbps(1500, 268000000ULL, 300000000ULL) == UINT64_MAX, "stall >= timeout refused");
	/* bad input is refused, not fixed up */
	CHECK(dcqcn_params_scale(&o, 0, 25, 0) < 0 && dcqcn_params_scale(&o, 1000, 0, 0) < 0 &&
	      dcqcn_params_scale(&o, 5, 1, 1000000) < 0, "bad input accepted");
	{
		struct dcqcn_params v;

		dcqcn_params_real(&v);
		CHECK(dcqcn_params_valid(&v), "real params invalid");
		v.g_shift = 21;
		CHECK(!dcqcn_params_valid(&v), "g_shift 21");
		dcqcn_params_real(&v);
		v.t_inc_ns = 0;
		CHECK(!dcqcn_params_valid(&v), "zero timer");
		dcqcn_params_real(&v);
		v.rmin_kbps = v.line_kbps + 1;
		CHECK(!dcqcn_params_valid(&v), "rmin > line");
		dcqcn_params_real(&v);
		v.line_kbps = 0;
		CHECK(!dcqcn_params_valid(&v), "line 0");
	}
	return 0;
}

int fluid_main(void);

int main(void)
{
	int (*props[])(int) = { prop_bounds, prop_cnp, prop_recovery, prop_fast, prop_determinism, prop_scaling, prop_np,
				 prop_reference };
	const char *names[] = { "bounds", "cnp", "recovery", "fast-recovery", "determinism", "scaling", "np-filter", "reference" };
	int fails = 0;

	for (unsigned i = 0; i < sizeof(props) / sizeof(props[0]); i++) {
		int f = props[i](i + 1);

		printf("%-14s %d cases %s\n", names[i], CASES, f ? "FAIL" : "ok");
		fails += f;
	}
	{
		int (*targeted[])(void) = { test_alpha_periods, test_increase_phases, test_scaling_numbers };
		const char *tn[] = { "alpha-periods", "increase-phases", "scaling-numbers" };

		for (unsigned i = 0; i < 3; i++) {
			int f = targeted[i]();

			printf("%-14s %s\n", tn[i], f ? "FAIL" : "ok");
			fails += f;
		}
	}
	fails += fluid_main();
	printf(fails ? "FAIL (%d)\n" : "OK dcqcn tests\n", fails);
	return fails != 0;
}
