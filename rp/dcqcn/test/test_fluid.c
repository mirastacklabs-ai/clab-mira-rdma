// SPDX-License-Identifier: GPL-2.0
// Deterministic fluid-model test: N DCQCN flows into one bottleneck. Queue integrator + WRED marking curve; marks
// accumulate as an expected-value credit per flow (no randomness), pass through the NP interval filter, and
// reach the RP after one scaled RTT. Offline twin of golden scenario g2 (spec 4.3).
// Floating point is fine here: this is test code, the DCQCN state itself is integer.
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

#include "../dcqcn.h"
#include "testutil.h"

#define MAXF   8
#define MAXPEND 64

struct fl {
	struct dcqcn_state s;
	struct dcqcn_np_filter np;
	double credit;
	uint64_t pend[MAXPEND];
	int np_, started;
	double sent_win;
};

struct cfg {
	uint64_t mbps;
	uint32_t S;
	double kmin, kmax, pmax; /* bytes, bytes, probability */
	int    cnp_off;          /* negative control: CNPs are never delivered */
};

static double wred(const struct cfg *c, double q)
{
	if (q <= c->kmin)
		return 0;
	if (q >= c->kmax)
		return 1; /* above Kmax every packet is marked (RED) */
	return (q - c->kmin) / (c->kmax - c->kmin) * c->pmax;
}

struct res {
	double jain, util, qmax_win, qmean_win;
};

static struct res run(const struct cfg *c, int nflows, double sim_len_in_ti, double *sec_to_conv)
{
	struct dcqcn_params p;
	struct fl f[MAXF] = { 0 };
	uint64_t now = 0, dt = 0, rtt, floor_k = dcqcn_rmin_floor_kbps(1500, 268000000ULL);
	double q = 0, cap_bpns, mtu = 1500, win_out = 0, win_t = 0, qmax = 0, qsum = 0, qn = 0;
	uint64_t end, win_start;
	struct res r = { 0 };
	int i;

	dcqcn_params_scale(&p, c->mbps, c->S, floor_k);
	cap_bpns = (double)p.line_kbps / 8e6; /* bytes per ns */
	dt = p.np_k_ns / 10;
	rtt = DCQCN_REF_RTT_NS * c->S;
	end = (uint64_t)(sim_len_in_ti * (double)p.t_inc_ns);
	win_start = end - end / 10;
	(void)sec_to_conv;

	for (now = 0; now < end; now += dt) {
		double in = 0, out_cap = cap_bpns * dt, pm = wred(c, q), served;

		for (i = 0; i < nflows; i++) {
			struct fl *x = &f[i];
			double bytes;
			uint64_t start = (uint64_t)i * 10 * p.t_inc_ns; /* staggered joins */

			if (now < start)
				continue;
			if (!x->started) {
				dcqcn_init(&x->s, &p, now);
				x->started = 1;
			}
			bytes = (double)x->s.rc / 8e6 * dt;
			in += bytes;
			if (now >= win_start)
				x->sent_win += bytes;
			x->credit += pm * bytes / mtu;
			if (x->credit >= 1) {
				x->credit -= floor(x->credit);
				if (!c->cnp_off && dcqcn_np_allow(&x->np, now, p.np_k_ns) && x->np_ < MAXPEND)
					x->pend[x->np_++] = now + rtt;
			}
			for (int k = 0; k < x->np_;) {
				if (x->pend[k] <= now) {
					dcqcn_on_cnp(&x->s, &p, now);
					x->pend[k] = x->pend[--x->np_];
				} else {
					k++;
				}
			}
			dcqcn_on_bytes(&x->s, &p, (uint64_t)bytes);
			dcqcn_on_tick(&x->s, &p, now);
		}
		q += in;
		served = q < out_cap ? q : out_cap;
		q -= served;
		if (now >= win_start) {
			win_out += served;
			win_t += out_cap;
			if (q > qmax)
				qmax = q;
			qsum += q;
			qn++;
		}
	}
	{
		double s1 = 0, s2 = 0;

		for (i = 0; i < nflows; i++) {
			s1 += f[i].sent_win;
			s2 += f[i].sent_win * f[i].sent_win;
		}
		r.jain = s1 * s1 / (nflows * s2);
		r.util = win_out / win_t;
		r.qmax_win = qmax;
		r.qmean_win = qsum / qn;
	}
	return r;
}

/* The queue is an unbounded integrator, so Jain/utilisation alone would pass even if CNPs did nothing (flows all at
 * line rate are equal and keep the link busy). DCQCN must also hold the queue near the marking range. */
static int fluid_ok(const struct cfg *c, const struct res *r)
{
	return r->jain >= 0.95 && r->util >= 0.80 && r->qmean_win <= c->kmax && r->qmax_win <= 2 * c->kmax;
}

int fluid_main(void)
{
	static const uint32_t scales[] = { 25, 125 };
	int fails = 0;

	for (unsigned si = 0; si < 2; si++) {
		for (int n = 2; n <= 8; n++) {
			struct cfg c = { .mbps = 1000, .S = scales[si], .kmin = 3000, .kmax = 60000, .pmax = 0.01 };
			double len = getenv("FLUID_LEN") ? atof(getenv("FLUID_LEN")) : 1000;
			struct res r = run(&c, n, len, NULL);
			int ok = fluid_ok(&c, &r);

			printf("fluid S=%-3u N=%d  jain=%.3f util=%.3f qmean=%.0fB qmax=%.0fB %s\n", c.S, n, r.jain, r.util,
			       r.qmean_win, r.qmax_win, ok ? "ok" : "FAIL");
			fails += !ok;
		}
		{
			/* negative control: no CNPs reach the senders, the same criteria must fail */
			struct cfg c = { .mbps = 1000, .S = scales[si], .kmin = 3000, .kmax = 60000, .pmax = 0.01, .cnp_off = 1 };
			struct res r = run(&c, 4, 1000, NULL);
			int would_pass = fluid_ok(&c, &r);

			printf("fluid S=%-3u N=4  control (CNPs off): qmean=%.0fB qmax=%.0fB %s\n", c.S, r.qmean_win, r.qmax_win,
			       would_pass ? "FAIL (criteria are vacuous)" : "ok (fails as it must)");
			fails += would_pass;
		}
	}
	return fails;
}
