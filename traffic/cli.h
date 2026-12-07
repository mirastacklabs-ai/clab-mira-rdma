/* SPDX-License-Identifier: Apache-2.0 */
/* Command line parsing and validation. Pure code. */
#ifndef MT_CLI_H
#define MT_CLI_H

#include <stddef.h>
#include <stdint.h>

#include "sched.h"

struct mt_opts {
	int help, version;
	mt_pattern pattern;
	int rank;
	int nhosts;
	char hosts[MT_MAX_RANKS][16]; /* dotted IPv4 */
	uint64_t size;
	int iters, warmup, qps, tos, port;
	char dev[64];
	int timeout_s;      /* join + connection setup */
	int step_timeout_s; /* per step, and the idle wait between steps */
	char out[256];
	int interval_us;    /* mice: gap between 4 KB writes */
	int mice_ms;        /* mice with --size 0: how long the step lasts */
	int ack_timeout;    /* RC ACK timeout exponent: 4.096 us * 2^N per retry (D39) */
};

int parse_size(const char *s, uint64_t *out);  /* "64M", "4k", "1G", "123"; binary multiples; 0 ok, -1 bad */
int parse_hosts(const char *s, struct mt_opts *o, char *err, size_t errlen);
/* argv[0] is the program. Returns 0 (o->help / o->version may be set), -1 with a message in err. */
int cli_parse(int argc, char **argv, struct mt_opts *o, char *err, size_t errlen);
const char *cli_usage(void);

#endif
