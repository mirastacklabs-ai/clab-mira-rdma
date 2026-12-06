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

/* P2: a CNP never raises Rc and always raises alpha (unless already 1); Rt becomes the old Rc when it cuts */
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
			b = s;
			now += rnd(&r) % p.t_inc_ns;
			ev = dcqcn_on_cnp(&s, &p, now);
			CHECK(s.rc <= b.rc, SEEDFMT " Rc rose %llu -> %llu", SEEDARGS, (unsigned long long)b.rc,
			      (unsigned long long)s.rc);
			if (ev) {
				CHECK(b.alpha == DCQCN_ONE ? s.alpha == DCQCN_ONE : s.alpha > b.alpha,
				      SEEDFMT " alpha %llu -> %llu", SEEDARGS, (unsigned long long)b.alpha,
				      (unsigned long long)s.alpha);
				CHECK(s.rt == (b.rc > p.rmin_kbps ? b.rc : p.rmin_kbps) || s.rt == b.rc ||
				      s.rt == p.rmin_kbps, SEEDFMT " Rt=%llu", SEEDARGS, (unsigned long long)s.rt);
			} else {
				CHECK(s.rc == b.rc && s.alpha == b.alpha, SEEDFMT " hold-off changed state", SEEDARGS);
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

/* P6: parameter scaling preserves fractions (within 1 kb/s), timers x S, floor and bounds hold */
static int prop_scaling(int prop)
{
	for (int c = 0; c < CASES; c++) {
		uint64_t r = seed_of(prop, c);
		uint64_t mbps = rnd_range(&r, 100, 100000), floor_k = rnd(&r) % 4 ? 0 : rnd_range(&r, 1, 50000);
		uint32_t s = rnd_range(&r, 1, 500);
		struct dcqcn_params re, o;
		uint64_t sim = mbps * 1000;

		dcqcn_params_real(&re);
		dcqcn_params_scale(&o, mbps, s, floor_k);
		CHECK(o.line_kbps == sim, SEEDFMT " line", SEEDARGS);
		/* exact fractions (rai = line/1000 real) : |scaled - real*sim/real_line| < 1 kb/s */
		CHECK(o.rai_kbps * re.line_kbps <= re.rai_kbps * sim + re.line_kbps * 1 &&
		      o.rai_kbps * re.line_kbps + re.line_kbps >= re.rai_kbps * sim, SEEDFMT " rai %llu", SEEDARGS,
		      (unsigned long long)o.rai_kbps);
		CHECK(o.t_alpha_ns == re.t_alpha_ns * s && o.t_inc_ns == re.t_inc_ns * s && o.np_k_ns == re.np_k_ns * s,
		      SEEDFMT " timers", SEEDARGS);
		CHECK(o.byte_thresh == re.byte_thresh * sim / re.line_kbps * s, SEEDFMT " B", SEEDARGS);
		CHECK(o.rmin_kbps >= floor_k || o.rmin_kbps == sim, SEEDFMT " rmin floor", SEEDARGS);
		CHECK(o.rmin_kbps <= sim && o.rai_kbps >= 1 && o.rhai_kbps >= o.rai_kbps, SEEDFMT " ordering", SEEDARGS);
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

int fluid_main(void);

int main(void)
{
	int (*props[])(int) = { prop_bounds, prop_cnp, prop_recovery, prop_fast, prop_determinism, prop_scaling, prop_np };
	const char *names[] = { "bounds", "cnp", "recovery", "fast-recovery", "determinism", "scaling", "np-filter" };
	int fails = 0;

	for (unsigned i = 0; i < sizeof(props) / sizeof(props[0]); i++) {
		int f = props[i](i + 1);

		printf("%-14s %d cases %s\n", names[i], CASES, f ? "FAIL" : "ok");
		fails += f;
	}
	fails += fluid_main();
	printf(fails ? "FAIL (%d)\n" : "OK dcqcn tests\n", fails);
	return fails != 0;
}
