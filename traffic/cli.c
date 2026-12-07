/* SPDX-License-Identifier: Apache-2.0 */
#include "cli.h"

#include <arpa/inet.h>
#include <ctype.h>
#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define MAX_SIZE (4ULL << 30)

const char *cli_usage(void)
{
	return
	"usage: mira-traffic run --pattern P --rank N --hosts IP0,IP1,... [options]\n"
	"       mira-traffic --help | --version\n"
	"\n"
	"One process per rank, started on every host. Rank 0 coordinates over TCP (control port --port),\n"
	"the ranks then set up persistent RC QPs with rdma-cm (port --port+1) and move data with RDMA WRITE.\n"
	"\n"
	"  --pattern P       allreduce | alltoall | incast | mice\n"
	"  --rank N          this process' rank (index into --hosts; rank 0 is the coordinator)\n"
	"  --hosts LIST      comma separated IPv4 address per rank, on the RDMA interface (2..64 ranks)\n"
	"  --size S          job size, K/M/G suffix (default 64M). allreduce, alltoall: whole buffer, S/N per piece;\n"
	"                    incast: per sender; mice: the elephant's bytes per iteration (0 = no elephant, see --mice-ms)\n"
	"  --iters N         timed iterations (default 5, max 100)\n"
	"  --warmup N        untimed warm-up iterations (default 1)\n"
	"  --qps N           RC QPs per used peer pair (default 1, max 8)\n"
	"  --tos N           IP TOS applied through rdma-cm, as perftest -T (default 106 = DSCP 26 + ECT(0))\n"
	"  --port P          control TCP port; rdma-cm uses P+1 (default 18700)\n"
	"  --dev NAME        require this RDMA device (default: whichever owns the rank's address)\n"
	"  --timeout S       join and connection setup timeout (default 120)\n"
	"  --step-timeout S  per step timeout (default 60)\n"
	"  --interval-us U   mice: gap between 4 KB writes per mouse rank (default 1000)\n"
	"  --mice-ms M       mice with --size 0: step length in ms (default 500)\n"
	"  --ack-timeout N   RC transport ACK timeout exponent, 4.096 us * 2^N (default 16 = 268 ms; 0..31)\n"
	"  --out FILE        rank 0 writes the job JSON here (stdout if absent); rank N writes FILE.rankN.json\n"
	"\n"
	"Exit status: 0 ok, 1 job failed (any peer failure ends all ranks), 2 usage error,\n"
	"3 fabric/QP failure (error completion or fatal device event; a failure record is written to --out).\n"
	"JCT is wall clock of the simulated fabric: compare settings with each other, never with real hardware.\n";
}

int parse_size(const char *s, uint64_t *out)
{
	char *end;
	unsigned long long v;
	uint64_t mul = 1;

	if (!s || !isdigit((unsigned char)*s)) return -1;
	errno = 0;
	v = strtoull(s, &end, 10);
	if (errno) return -1;
	if (*end) {
		if (end[1]) return -1;
		switch (*end) {
		case 'k': case 'K': mul = 1ULL << 10; break;
		case 'm': case 'M': mul = 1ULL << 20; break;
		case 'g': case 'G': mul = 1ULL << 30; break;
		default: return -1;
		}
	}
	if (v > UINT64_MAX / mul) return -1;
	*out = v * mul;
	return 0;
}

int parse_hosts(const char *s, struct mt_opts *o, char *err, size_t errlen)
{
	const char *p = s;

	o->nhosts = 0;
	while (1) {
		const char *e = strchr(p, ',');
		size_t l = e ? (size_t)(e - p) : strlen(p);
		char tmp[16];
		struct in_addr a;

		if (l == 0 || l >= sizeof(tmp)) { snprintf(err, errlen, "--hosts: bad address near '%.20s'", p); return -1; }
		if (o->nhosts >= MT_MAX_RANKS) { snprintf(err, errlen, "--hosts: more than %d hosts", MT_MAX_RANKS); return -1; }
		memcpy(tmp, p, l);
		tmp[l] = 0;
		if (inet_pton(AF_INET, tmp, &a) != 1) { snprintf(err, errlen, "--hosts: '%s' is not an IPv4 address", tmp); return -1; }
		for (int i = 0; i < o->nhosts; i++)
			if (strcmp(o->hosts[i], tmp) == 0) { snprintf(err, errlen, "--hosts: duplicate address %s", tmp); return -1; }
		memcpy(o->hosts[o->nhosts++], tmp, l + 1);
		if (!e) break;
		p = e + 1;
	}
	return 0;
}

static int parse_int(const char *name, const char *s, int lo, int hi, int *out, char *err, size_t errlen)
{
	char *end;
	long v;

	errno = 0;
	if (!s || !*s) { snprintf(err, errlen, "%s needs a value", name); return -1; }
	v = strtol(s, &end, 10);
	if (errno || *end || v < lo || v > hi) {
		snprintf(err, errlen, "%s: '%s' is not an integer in %d..%d", name, s, lo, hi);
		return -1;
	}
	*out = (int)v;
	return 0;
}

static int name_ok(const char *s, size_t max)
{
	size_t l = strlen(s);

	if (l == 0 || l >= max) return 0;
	for (; *s; s++)
		if (!isalnum((unsigned char)*s) && *s != '_' && *s != '-' && *s != '.') return 0;
	return 1;
}

int cli_parse(int argc, char **argv, struct mt_opts *o, char *err, size_t errlen)
{
	int have_pat = 0, have_rank = 0, have_hosts = 0;

	memset(o, 0, sizeof(*o));
	o->rank = -1;
	o->size = 64ULL << 20;
	o->iters = 5; o->warmup = 1; o->qps = 1; o->tos = 106; o->port = 18700;
	o->timeout_s = 120; o->step_timeout_s = 60; o->interval_us = 1000; o->mice_ms = 500; o->ack_timeout = 16;

	if (argc < 2) { snprintf(err, errlen, "missing command (try --help)"); return -1; }
	if (!strcmp(argv[1], "--help") || !strcmp(argv[1], "-h") || !strcmp(argv[1], "help")) { o->help = 1; return 0; }
	if (!strcmp(argv[1], "--version")) { o->version = 1; return 0; }
	if (strcmp(argv[1], "run")) { snprintf(err, errlen, "unknown command '%.32s' (only 'run')", argv[1]); return -1; }

	for (int i = 2; i < argc; i++) {
		const char *a = argv[i], *v = NULL;

		if (!strcmp(a, "--help") || !strcmp(a, "-h")) { o->help = 1; return 0; }
		if (i + 1 >= argc) { snprintf(err, errlen, "%.40s needs a value", a); return -1; }
		v = argv[++i];
		if (!strcmp(a, "--pattern")) {
			if (pattern_parse(v, &o->pattern)) { snprintf(err, errlen, "--pattern: '%.32s' is not allreduce|alltoall|incast|mice", v); return -1; }
			have_pat = 1;
		} else if (!strcmp(a, "--rank")) {
			if (parse_int(a, v, 0, MT_MAX_RANKS - 1, &o->rank, err, errlen)) return -1;
			have_rank = 1;
		} else if (!strcmp(a, "--hosts")) {
			if (parse_hosts(v, o, err, errlen)) return -1;
			have_hosts = 1;
		} else if (!strcmp(a, "--size")) {
			if (parse_size(v, &o->size) || o->size > MAX_SIZE) { snprintf(err, errlen, "--size: '%.32s' is not a size up to 4G (e.g. 64M)", v); return -1; }
		} else if (!strcmp(a, "--iters")) { if (parse_int(a, v, 1, 100, &o->iters, err, errlen)) return -1; }
		else if (!strcmp(a, "--warmup")) { if (parse_int(a, v, 0, 10, &o->warmup, err, errlen)) return -1; }
		else if (!strcmp(a, "--qps")) { if (parse_int(a, v, 1, 8, &o->qps, err, errlen)) return -1; }
		else if (!strcmp(a, "--tos")) { if (parse_int(a, v, 0, 255, &o->tos, err, errlen)) return -1; }
		else if (!strcmp(a, "--port")) { if (parse_int(a, v, 1, 65534, &o->port, err, errlen)) return -1; }
		else if (!strcmp(a, "--timeout")) { if (parse_int(a, v, 1, 3600, &o->timeout_s, err, errlen)) return -1; }
		else if (!strcmp(a, "--step-timeout")) { if (parse_int(a, v, 1, 3600, &o->step_timeout_s, err, errlen)) return -1; }
		else if (!strcmp(a, "--interval-us")) { if (parse_int(a, v, 50, 1000000, &o->interval_us, err, errlen)) return -1; }
		else if (!strcmp(a, "--mice-ms")) { if (parse_int(a, v, 1, 600000, &o->mice_ms, err, errlen)) return -1; }
		else if (!strcmp(a, "--ack-timeout")) { if (parse_int(a, v, 0, 31, &o->ack_timeout, err, errlen)) return -1; }
		else if (!strcmp(a, "--dev")) {
			if (!name_ok(v, sizeof(o->dev))) { snprintf(err, errlen, "--dev: bad device name"); return -1; }
			snprintf(o->dev, sizeof(o->dev), "%s", v);
		} else if (!strcmp(a, "--out")) {
			if (!*v || strlen(v) >= sizeof(o->out) - 16) { snprintf(err, errlen, "--out: bad path"); return -1; }
			snprintf(o->out, sizeof(o->out), "%s", v);
		} else { snprintf(err, errlen, "unknown option '%.40s'", a); return -1; }
	}
	if (!have_pat) { snprintf(err, errlen, "--pattern is required"); return -1; }
	if (!have_rank) { snprintf(err, errlen, "--rank is required"); return -1; }
	if (!have_hosts) { snprintf(err, errlen, "--hosts is required"); return -1; }
	if (o->rank >= o->nhosts) { snprintf(err, errlen, "--rank %d is outside --hosts (%d entries)", o->rank, o->nhosts); return -1; }
	if (o->pattern == PAT_MICE && o->size == 0 && (int64_t)o->mice_ms >= (int64_t)o->step_timeout_s * 1000) {
		snprintf(err, errlen, "--mice-ms %d must be shorter than --step-timeout %d s (the step would time out): raise --step-timeout", o->mice_ms, o->step_timeout_s);
		return -1;
	}
	return sched_validate(o->pattern, o->nhosts, o->size, err, errlen);
}
