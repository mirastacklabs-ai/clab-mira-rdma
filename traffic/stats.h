/* SPDX-License-Identifier: Apache-2.0 */
/* Summary statistics (nearest-rank percentiles). Pure code. */
#ifndef MT_STATS_H
#define MT_STATS_H

#include <stddef.h>

struct mt_stats {
	size_t n;
	double min, mean, p50, p99, max;
};

/* p in (0,100]; v must be sorted ascending. Nearest rank: v[ceil(p/100*n)-1]. n == 0 gives 0. */
double stats_percentile_sorted(const double *v, size_t n, double p);
/* Copies and sorts; n == 0 gives all zeros. Returns 0, or -1 when out of memory. */
int stats_summarize(const double *v, size_t n, struct mt_stats *out);

#endif
