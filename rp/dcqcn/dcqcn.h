/* SPDX-License-Identifier: GPL-2.0 */
/*
 * Pure DCQCN math (Zhu et al., SIGCOMM 2015) in integer fixed point, plus the NP per-QP CNP interval filter.
 * No I/O, no globals, no floats, time is an argument. Rates are kb/s (u64), alpha is Q20 (DCQCN_ONE = 1.0), g is
 * a right shift. Event functions use only add/sub/mul/shift/compare (no division by variables); the parameter
 * scaling helpers at the bottom divide and are userspace-only (set up once per priority, never per packet).
 * Loops are bounded (DCQCN_MAX_CATCHUP) so the event functions stay verifier-friendly if moved to BPF later.
 * Design: docs/specs/p4-dcqcn.md section 4; parameter sources: rp/dcqcn/PARAMS.md.
 */
#ifndef MIRA_DCQCN_H
#define MIRA_DCQCN_H

#include <stdbool.h>
#include <stdint.h>

#define DCQCN_ALPHA_BITS 20
#define DCQCN_ONE        (1ULL << DCQCN_ALPHA_BITS)
#define DCQCN_MAX_CATCHUP 64 /* max timer/byte events handled per call; the rest is skipped (clock jump) */

struct dcqcn_params {
	uint64_t line_kbps;      /* link rate */
	uint64_t rmin_kbps;      /* minimum rate */
	uint64_t rai_kbps;       /* additive increase step */
	uint64_t rhai_kbps;      /* hyper increase step (times min(T,BC)-F) */
	uint64_t byte_thresh;    /* B: bytes per byte-counter stage (0 = byte counter off) */
	uint64_t t_alpha_ns;     /* alpha update period (paper K) */
	uint64_t t_inc_ns;       /* rate-increase timer (paper T) */
	uint64_t np_k_ns;        /* NP: min interval between CNPs per QP (paper N) */
	uint64_t reduce_gap_ns;  /* RP: at most one rate cut per this period (0 = every CNP cuts) */
	uint32_t g_shift;        /* g = 1 / 2^g_shift */
	uint32_t f_stages;       /* F, fast recovery stages */
};

struct dcqcn_state {
	uint64_t rc, rt;         /* current / target rate, kb/s */
	uint64_t alpha;          /* Q20 */
	uint64_t byte_acc;       /* bytes since the last byte stage */
	uint64_t next_alpha_ns;  /* deadline of the alpha timer */
	uint64_t next_inc_ns;    /* deadline of the rate-increase timer */
	uint64_t last_cut_ns;
	uint32_t t_stage, bc_stage;
	bool     cnp_in_period;  /* a CNP arrived since the last alpha tick */
	bool     cut_seen;       /* last_cut_ns is valid */
};

/* Start at line rate, alpha = 1 (paper section 3.2: no slow start). */
void dcqcn_init(struct dcqcn_state *s, const struct dcqcn_params *p, uint64_t now_ns);
/* CNP received. Returns true if the rate was cut (false: inside the reduce hold-off). */
bool dcqcn_on_cnp(struct dcqcn_state *s, const struct dcqcn_params *p, uint64_t now_ns);
/* Run the alpha and rate-increase timers that are due at now_ns. */
void dcqcn_on_tick(struct dcqcn_state *s, const struct dcqcn_params *p, uint64_t now_ns);
/* Account `bytes` sent; every B bytes is one byte-counter stage (an increase event). */
void dcqcn_on_bytes(struct dcqcn_state *s, const struct dcqcn_params *p, uint64_t bytes);
/* True when the flow is back at line rate (Rc = Rt = line): its rate-limiter slot can be released. */
bool dcqcn_at_line(const struct dcqcn_state *s, const struct dcqcn_params *p);

/* NP side: per-QP minimum CNP interval. Zero-initialise before first use. */
struct dcqcn_np_filter {
	uint64_t last_ns;
	bool     seen;
};
/* True (and records now_ns) if a CNP may be sent for this QP now. */
bool dcqcn_np_allow(struct dcqcn_np_filter *f, uint64_t now_ns, uint64_t k_ns);

/* ---- userspace-only parameter helpers (use division) ---- */

#define DCQCN_REAL_LINE_KBPS 400000000ULL /* real reference speed: 400G */
#define DCQCN_REF_RTT_NS     8000ULL      /* real reference RTT (spec 3) */

/* Paper defaults as real 400G-class values (extrapolated where the paper is 40G, see PARAMS.md). */
void dcqcn_params_real(struct dcqcn_params *p);
/*
 * Scale the real defaults to a sim port of sim_mbps and time scale S (spec 3): rates keep their fraction of line,
 * timers and NP interval x S, byte counter x (sim/real) x S. rmin_kbps = max(scaled, rmin_floor_kbps).
 * Returns 0, or -1 (out undefined) if the input is out of range (sim_mbps or S zero/huge) or the result is not
 * dcqcn_params_valid (nothing is silently clamped).
 */
int dcqcn_params_scale(struct dcqcn_params *out, uint64_t sim_mbps, uint32_t time_scale, uint64_t rmin_floor_kbps);
/* 1 if the parameters are usable: line, rmin <= line, rai <= rhai <= line > 0, timers > 0, 1 <= g_shift <= 20, F >= 1. */
int dcqcn_params_valid(const struct dcqcn_params *p);

/* R_min floor: 2 x 64 skbs x (mtu + 58) x 8 bits per RC ACK timeout (spec 3), kb/s. */
uint64_t dcqcn_rmin_floor_kbps(uint32_t mtu, uint64_t ack_timeout_ns);
/*
 * Same with an allowance for stalls of the host (D58, QEMU amd64: the RC ACK can be delayed by up to stall_ns):
 * max(the 2x formula above, 64 x (mtu + 58) x 8 / (ack_timeout - stall)). stall_ns 0 gives the plain floor. Returns
 * UINT64_MAX if stall_ns >= ack_timeout_ns (no rate is safe: the caller rejects the configuration).
 */
uint64_t dcqcn_rmin_floor_stall_kbps(uint32_t mtu, uint64_t ack_timeout_ns, uint64_t stall_ns);

#endif
