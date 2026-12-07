/* SPDX-License-Identifier: Apache-2.0 */
#include "sched.h"

#include <stdio.h>
#include <string.h>

static const char *const names[PAT__COUNT] = { "allreduce", "alltoall", "incast", "mice" };

const char *pattern_name(mt_pattern p) { return (unsigned)p < PAT__COUNT ? names[p] : "?"; }

int pattern_parse(const char *s, mt_pattern *p)
{
	for (int i = 0; i < PAT__COUNT; i++)
		if (s && strcmp(s, names[i]) == 0) { *p = (mt_pattern)i; return 0; }
	return -1;
}

int sched_validate(mt_pattern p, int n, uint64_t size, char *err, size_t errlen)
{
	if ((unsigned)p >= PAT__COUNT) { snprintf(err, errlen, "unknown pattern"); return -1; }
	if (n < 2 || n > MT_MAX_RANKS) { snprintf(err, errlen, "need 2..%d ranks, got %d", MT_MAX_RANKS, n); return -1; }
	if (p == PAT_MICE && n < 3) { snprintf(err, errlen, "mice needs >= 3 ranks (rank 0 sink, rank 1 elephant, rank 2.. mice)"); return -1; }
	if ((p == PAT_ALLREDUCE || p == PAT_ALLTOALL) && size < (uint64_t)n) {
		snprintf(err, errlen, "size %llu is smaller than the rank count %d", (unsigned long long)size, n); return -1; }
	if (p == PAT_INCAST && size == 0) { snprintf(err, errlen, "incast needs --size > 0"); return -1; }
	return 0;
}

int sched_steps(mt_pattern p, int n)
{
	if (p == PAT_ALLREDUCE) return 2 * (n - 1);
	return 1;
}

uint64_t sched_chunk(uint64_t size, int n) { return n > 0 ? size / (uint64_t)n : 0; }

int sched_sends(mt_pattern p, int n, int rank, int step, uint64_t size, struct mt_send out[MT_MAX_RANKS])
{
	int k = 0;

	if (rank < 0 || rank >= n || step < 0 || step >= sched_steps(p, n)) return 0;
	switch (p) {
	case PAT_ALLREDUCE: /* ring: every step each rank writes one chunk to its right neighbour */
		out[k++] = (struct mt_send){ (rank + 1) % n, sched_chunk(size, n), SEND_BULK };
		break;
	case PAT_ALLTOALL:
		for (int d = 1; d < n; d++)
			out[k++] = (struct mt_send){ (rank + d) % n, sched_chunk(size, n), SEND_BULK };
		break;
	case PAT_INCAST:
		if (rank != 0) out[k++] = (struct mt_send){ 0, size, SEND_BULK };
		break;
	case PAT_MICE:
		if (rank == 1) out[k++] = (struct mt_send){ 0, size, SEND_BULK };
		else if (rank >= 2) out[k++] = (struct mt_send){ 0, MT_MICE_BYTES, SEND_MICE };
		break;
	default: break;
	}
	return k;
}

mt_role sched_role(mt_pattern p, int n, int rank, int step)
{
	struct mt_send s[MT_MAX_RANKS];

	if (sched_sends(p, n, rank, step, 1u << 20, s) == 0) return ROLE_IDLE;
	return s[0].kind == SEND_MICE ? ROLE_BACKGROUND : ROLE_DRIVER;
}

uint64_t sched_max_xfer(mt_pattern p, int n, int src, int dst, uint64_t size)
{
	struct mt_send s[MT_MAX_RANKS];
	uint64_t m = 0;
	int steps = sched_steps(p, n);

	for (int st = 0; st < steps; st++) {
		int k = sched_sends(p, n, src, st, size, s);
		for (int i = 0; i < k; i++)
			if (s[i].peer == dst) {
				/* a pair is "used" even when the byte count is 0 (mice with --size 0 still needs the QP) */
				uint64_t b = s[i].bytes ? s[i].bytes : 1;
				if (b > m) m = b;
			}
	}
	return m;
}

uint64_t sched_total_bytes(mt_pattern p, int n, uint64_t size)
{
	struct mt_send s[MT_MAX_RANKS];
	uint64_t t = 0;
	int steps = sched_steps(p, n);

	for (int st = 0; st < steps; st++)
		for (int r = 0; r < n; r++) {
			int k = sched_sends(p, n, r, st, size, s);
			for (int i = 0; i < k; i++)
				if (s[i].kind == SEND_BULK) t += s[i].bytes;
		}
	return t;
}
