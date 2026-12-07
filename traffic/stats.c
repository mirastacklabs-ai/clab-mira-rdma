/* SPDX-License-Identifier: Apache-2.0 */
#include "stats.h"

#include <math.h>
#include <stdlib.h>
#include <string.h>

static int cmp(const void *a, const void *b)
{
	double x = *(const double *)a, y = *(const double *)b;
	return (x > y) - (x < y);
}

double stats_percentile_sorted(const double *v, size_t n, double p)
{
	size_t idx;

	if (n == 0) return 0;
	idx = (size_t)ceil(p / 100.0 * (double)n);
	if (idx < 1) idx = 1;
	if (idx > n) idx = n;
	return v[idx - 1];
}

int stats_summarize(const double *v, size_t n, struct mt_stats *out)
{
	double *c, sum = 0;

	memset(out, 0, sizeof(*out));
	if (n == 0) return 0;
	c = malloc(n * sizeof(*c));
	if (!c) return -1;
	memcpy(c, v, n * sizeof(*c));
	qsort(c, n, sizeof(*c), cmp);
	for (size_t i = 0; i < n; i++) sum += c[i];
	out->n = n;
	out->min = c[0];
	out->max = c[n - 1];
	out->mean = sum / (double)n;
	out->p50 = stats_percentile_sorted(c, n, 50);
	out->p99 = stats_percentile_sorted(c, n, 99);
	free(c);
	return 0;
}
