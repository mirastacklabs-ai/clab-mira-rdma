// SPDX-License-Identifier: GPL-2.0
// mira_hb_stale (rp/pfc/flow.h): a heartbeat at or ahead of `now` is fresh (regression for the unsigned wrap).
#include <stdio.h>

#include "../../pfc/flow.h"
#include "testutil.h"

int main(void)
{
	uint64_t r = 7, now;

	CHECK(!mira_hb_stale(1000, 1000), "equal is fresh");
	CHECK(!mira_hb_stale(1000, 1001), "hb 1 ns ahead is fresh");
	CHECK(!mira_hb_stale(1000, ~0ULL), "hb far ahead is fresh");
	CHECK(!mira_hb_stale(0, 0), "zero");
	CHECK(!mira_hb_stale(MIRA_RPD_HB_NS + 5, 6), "age HB-1 is fresh");
	CHECK(mira_hb_stale(MIRA_RPD_HB_NS + 5, 5), "age == HB is stale");
	CHECK(mira_hb_stale(MIRA_RPD_HB_NS * 4, 0), "old is stale");
	for (int i = 0; i < CASES; i++) {
		uint64_t hb = rnd(&r) >> 2, d = rnd_range(&r, 0, 2 * MIRA_RPD_HB_NS);

		now = hb + d;
		CHECK(mira_hb_stale(now, hb) == (d >= MIRA_RPD_HB_NS), "behind: hb=%llu d=%llu", (unsigned long long)hb,
		      (unsigned long long)d);
		now = hb - (d < hb ? d : hb);
		CHECK(!mira_hb_stale(now, hb), "ahead: hb=%llu now=%llu", (unsigned long long)hb, (unsigned long long)now);
	}
	printf("OK hb tests\n");
	return 0;
}
