/* SPDX-License-Identifier: Apache-2.0 */
#include <math.h>
#include <string.h>

#include "../json.h"
#include "../stats.h"
#include "testutil.h"

static int test_stats(void)
{
	uint64_t seed = 7;
	struct mt_stats st;
	double v[100];

	for (int i = 0; i < 100; i++) v[99 - i] = i + 1; /* unsorted 1..100 */
	CHECK(stats_summarize(v, 100, &st) == 0, "summarize");
	CHECK(st.n == 100 && st.min == 1 && st.max == 100 && st.p50 == 50 && st.p99 == 99 && fabs(st.mean - 50.5) < 1e-9,
	      "1..100: p50=%g p99=%g", st.p50, st.p99);
	CHECK(stats_summarize(v, 0, &st) == 0 && st.n == 0 && st.max == 0, "empty");
	for (int c = 0; c < CASES; c++) {
		size_t n = rnd_range(&seed, 1, 300);
		double a[300], mx = -1, mn = 1e300;
		size_t below50 = 0, below99 = 0;

		for (size_t i = 0; i < n; i++) {
			a[i] = (double)rnd_range(&seed, 0, 1000000) / 7.0;
			if (a[i] > mx) mx = a[i];
			if (a[i] < mn) mn = a[i];
		}
		CHECK(stats_summarize(a, n, &st) == 0, "summarize");
		CHECK(st.min == mn && st.max == mx && st.min <= st.p50 && st.p50 <= st.p99 && st.p99 <= st.max, "ordering");
		for (size_t i = 0; i < n; i++) { below50 += a[i] <= st.p50; below99 += a[i] <= st.p99; }
		CHECK(below50 >= (n + 1) / 2 && below99 >= (size_t)ceil(0.99 * (double)n), "nearest-rank coverage n=%zu", n);
	}
	return 0;
}

static int test_json(void)
{
	struct mt_json j;

	json_init(&j);
	json_obj_begin(&j, NULL);
	json_str(&j, "s", "a\"b\\c\n\x01");
	json_u64(&j, "u", 18446744073709551615ULL);
	json_num(&j, "nan", NAN);
	json_num(&j, "x", 1.5);
	json_bool(&j, "b", 1);
	json_arr_begin(&j, "a");
	json_i64(&j, NULL, -3);
	json_obj_begin(&j, NULL);
	json_str(&j, "k", "v");
	json_obj_end(&j);
	json_arr_begin(&j, NULL);
	json_arr_end(&j);
	json_arr_end(&j);
	json_obj_end(&j);
	CHECK(!j.err, "err");
	CHECK(strcmp(j.buf, "{\"s\":\"a\\\"b\\\\c\\n\\u0001\",\"u\":18446744073709551615,\"nan\":null,\"x\":1.5,\"b\":true,"
			    "\"a\":[-3,{\"k\":\"v\"},[]]}\n") == 0, "got: %s", j.buf);
	json_free(&j);

	json_init(&j); /* nesting beyond the limit sets the sticky error, never overruns */
	for (int i = 0; i < MT_JSON_DEPTH + 5; i++) json_arr_begin(&j, NULL);
	CHECK(j.err, "depth error expected");
	json_free(&j);

	json_init(&j); /* large output grows the buffer */
	json_arr_begin(&j, NULL);
	for (int i = 0; i < 20000; i++) json_u64(&j, NULL, (uint64_t)i);
	json_arr_end(&j);
	CHECK(!j.err && j.len > 100000 && j.buf[j.len - 2] == ']', "big");
	json_free(&j);
	return 0;
}

int main(void)
{
	if (test_stats() || test_json()) return 1;
	puts("test_stats_json: OK");
	return 0;
}
