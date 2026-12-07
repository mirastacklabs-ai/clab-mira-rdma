/* SPDX-License-Identifier: Apache-2.0 */
#include <string.h>

#include "../sched.h"
#include "testutil.h"

static int test_props(void)
{
	uint64_t seed = 1;

	for (int c = 0; c < CASES; c++) {
		mt_pattern p = (mt_pattern)rnd_range(&seed, 0, PAT__COUNT - 1);
		int n = (int)rnd_range(&seed, 2, MT_MAX_RANKS);
		uint64_t size = rnd_range(&seed, 0, 1ULL << 32);
		char err[100];
		struct mt_send s[MT_MAX_RANKS];
		int steps;
		uint64_t sent[MT_MAX_RANKS] = {0}, recv[MT_MAX_RANKS] = {0}, total = 0;

		if (sched_validate(p, n, size, err, sizeof(err))) continue;
		steps = sched_steps(p, n);
		CHECK(steps >= 1, "steps");
		for (int st = 0; st < steps; st++)
			for (int r = 0; r < n; r++) {
				int k = sched_sends(p, n, r, st, size, s);
				mt_role role = sched_role(p, n, r, st);

				CHECK(k >= 0 && k < n, "k=%d", k);
				CHECK((k == 0) == (role == ROLE_IDLE), "role/sends mismatch");
				for (int i = 0; i < k; i++) {
					CHECK(s[i].peer >= 0 && s[i].peer < n && s[i].peer != r, "bad peer %d from %d", s[i].peer, r);
					CHECK(sched_max_xfer(p, n, r, s[i].peer, size) > 0, "pair not marked used");
					if (s[i].kind == SEND_BULK) { sent[r] += s[i].bytes; recv[s[i].peer] += s[i].bytes; total += s[i].bytes; }
					for (int j = 0; j < i; j++) CHECK(s[j].peer != s[i].peer, "duplicate peer in one step");
				}
			}
		CHECK(total == sched_total_bytes(p, n, size), "total mismatch");
		if (p == PAT_ALLREDUCE) {
			uint64_t ch = size / (uint64_t)n;
			for (int r = 0; r < n; r++) {
				CHECK(sent[r] == 2 * (uint64_t)(n - 1) * ch, "allreduce rank %d sent %llu", r, (unsigned long long)sent[r]);
				CHECK(recv[r] == sent[r], "allreduce not balanced");
				CHECK(sched_max_xfer(p, n, r, (r + 1) % n, size) == ch, "ring edge");
				if (n > 2) CHECK(sched_max_xfer(p, n, r, (r + 2) % n, size) == 0, "non-neighbour used");
			}
		} else if (p == PAT_ALLTOALL) {
			for (int r = 0; r < n; r++)
				CHECK(sent[r] == (uint64_t)(n - 1) * (size / (uint64_t)n) && recv[r] == sent[r], "alltoall balance");
		} else if (p == PAT_INCAST) {
			CHECK(recv[0] == (uint64_t)(n - 1) * size && sent[0] == 0, "incast sink");
			CHECK(sched_role(p, n, 0, 0) == ROLE_IDLE, "incast sink role");
		} else {
			CHECK(sent[1] == size && recv[0] == size, "mice elephant");
			CHECK(sched_role(p, n, 1, 0) == ROLE_DRIVER && sched_role(p, n, 0, 0) == ROLE_IDLE, "mice roles");
			for (int r = 2; r < n; r++) CHECK(sched_role(p, n, r, 0) == ROLE_BACKGROUND, "mouse role");
		}
	}
	return 0;
}

static int test_fixed(void)
{
	struct mt_send s[MT_MAX_RANKS];
	char err[100];
	mt_pattern p;

	CHECK(pattern_parse("allreduce", &p) == 0 && p == PAT_ALLREDUCE, "parse");
	CHECK(pattern_parse("bogus", &p) == -1 && pattern_parse(NULL, &p) == -1, "parse bad");
	CHECK(sched_steps(PAT_ALLREDUCE, 4) == 6 && sched_steps(PAT_INCAST, 4) == 1, "steps");
	CHECK(sched_sends(PAT_ALLREDUCE, 4, 3, 0, 4096, s) == 1 && s[0].peer == 0 && s[0].bytes == 1024, "ring wrap");
	CHECK(sched_sends(PAT_ALLREDUCE, 4, 3, 6, 4096, s) == 0, "step out of range");
	CHECK(sched_sends(PAT_ALLREDUCE, 4, 4, 0, 4096, s) == 0, "rank out of range");
	CHECK(sched_validate(PAT_MICE, 2, 0, err, sizeof(err)) == -1, "mice 2 ranks");
	CHECK(sched_validate(PAT_MICE, 3, 0, err, sizeof(err)) == 0, "mice size 0 ok");
	CHECK(sched_validate(PAT_ALLREDUCE, 4, 3, err, sizeof(err)) == -1, "tiny size");
	CHECK(sched_validate(PAT_INCAST, 65, 1, err, sizeof(err)) == -1, "too many ranks");
	CHECK(sched_max_xfer(PAT_MICE, 3, 2, 0, 0) == MT_MICE_BYTES, "mouse xfer");
	CHECK(sched_max_xfer(PAT_MICE, 3, 1, 0, 0) == 1, "size 0 elephant still needs the pair");
	return 0;
}

int main(void)
{
	if (test_fixed() || test_props()) return 1;
	puts("test_sched: OK");
	return 0;
}
