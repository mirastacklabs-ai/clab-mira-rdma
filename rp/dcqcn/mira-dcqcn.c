// SPDX-License-Identifier: GPL-2.0
/*
 * mira-dcqcn: CLI for the host DCQCN agent mira-rpd (plan D51; generic DCQCN-paper parameter names).
 *
 *   mira-dcqcn [-j] np|rp enable|disable <prio>
 *   mira-dcqcn [-j] set <prio> <param> <value>
 *   mira-dcqcn [-j] show [config|counters|flows]        (default: config)
 *
 * Talks to mira-rpd over /run/mira/rpd.sock. A command that changes state starts mira-rpd first when it is not
 * running (MIRA_DCQCN=off containers stay untouched until a lab enables DCQCN). `rp enable|disable` then installs or
 * removes the host BPF qdisc (shared helper with mira-dcb). -j prints JSON (stable keys, parsed by lab checks).
 */
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>
#include <bpf/bpf.h>
#include "../pfc/pfc.h"
#include "../pfc/qid.h"
#include "../pfc/qdisc.h"

#define SOCK "/run/mira/rpd.sock"
#define MAX_REPLY (1 << 20)
#define REQ_MAX 230 /* 255 - " config" - " json" - newline, with margin */

static void usage(int code)
{
	fprintf(code ? stderr : stdout,
		"usage: mira-dcqcn [-j] np|rp enable|disable <prio 0-7>\n"
		"       mira-dcqcn [-j] set <prio> <param> <value>\n"
		"       mira-dcqcn [-j] show [config|counters|flows]\n"
		"params (value units): k            NP minimum CNP interval per QP, us\n"
		"                      t_alpha      alpha update period, us\n"
		"                      t_i          rate-increase timer, us\n"
		"                      b            byte counter threshold, bytes (0 = off)\n"
		"                      f            fast-recovery stages\n"
		"                      g            inverse alpha gain, power of two (256 = g 1/256)\n"
		"                      r_ai, r_hai, r_min   additive / hyper increase step and minimum rate, kb/s\n"
		"                      reduce_gap   at most one rate cut per this period, us (0 = every CNP cuts)\n"
		"                      cnp_dscp     DSCP of generated CNPs, 0-63 (default 48)\n"
		"Values shown are the scaled sim values (time x S, rates in kb/s). RP parameters apply to all flows (the lowest\n"
		"RP-enabled priority's set), NP's k likewise.\n");
	exit(code);
}

static int connect_sock(void)
{
	struct sockaddr_un a = { .sun_family = AF_UNIX };
	int s = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	snprintf(a.sun_path, sizeof(a.sun_path), "%s", SOCK);
	if (s < 0)
		return -1;
	if (connect(s, (struct sockaddr *)&a, sizeof(a))) {
		close(s);
		return -1;
	}
	return s;
}

int main(int argc, char **argv)
{
	char req[256], *buf; /* the agent's limit is 255 bytes; every append below is bounded by REQ_MAX */
	size_t n = 0, off = 0;
	int i = 1, json = 0, s, change, rp_cmd = 0;

	/* -j / --json may appear anywhere (`show flows -j` as well as `-j show flows`) */
	for (int a = 1, w = 1; a < argc; a++) {
		if (!strcmp(argv[a], "-j") || !strcmp(argv[a], "--json"))
			json = 1;
		else if (!strcmp(argv[a], "-h") || !strcmp(argv[a], "--help"))
			usage(0);
		else if (argv[a][0] == '-' && w == 1)
			usage(2);
		else
			argv[w++] = argv[a];
		if (a == argc - 1)
			argc = w;
	}
	if (i >= argc)
		usage(2);
	change = strcmp(argv[i], "show") != 0;
	rp_cmd = !strcmp(argv[i], "rp");
	for (int j = i; j < argc; j++) {
		size_t l = strlen(argv[j]);
		if (off + (j > i) + l > REQ_MAX) {
			fprintf(stderr, "mira-dcqcn: arguments too long\n");
			return 2;
		}
		if (j > i)
			req[off++] = ' ';
		memcpy(req + off, argv[j], l);
		off += l;
	}
	if (!change && i + 1 >= argc) {
		memcpy(req + off, " config", 7); /* REQ_MAX leaves room for this, " json" and the newline */
		off += 7;
	}
	if (json) {
		memcpy(req + off, " json", 5);
		off += 5;
	}
	req[off++] = '\n';
	req[off] = 0;

	s = connect_sock();
	if (s < 0 && change) {
		char devbuf[IFNAMSIZ + 1];
		const char *dev = mira_env_dev(devbuf, sizeof(devbuf));
		char cmd[128];
		if (mira_valid_dev(dev)) {
			fprintf(stderr, "mira-dcqcn: invalid or unknown device %s\n", dev);
			return 1;
		}
		snprintf(cmd, sizeof(cmd), "mira-rpd %s", dev);
		if (system(cmd)) {
			fprintf(stderr, "mira-dcqcn: cannot start mira-rpd (is mira-pfcd running? see its log)\n");
			return 1;
		}
		for (int t = 0; t < 50 && s < 0; t++) {
			s = connect_sock();
			if (s < 0)
				usleep(100000);
		}
	}
	if (s < 0) {
		fprintf(stderr, "mira-dcqcn: mira-rpd is not running (enable NP or RP first: mira-dcqcn np enable <prio>)\n");
		return 1;
	}
	if (write(s, req, strlen(req)) < 0) {
		fprintf(stderr, "mira-dcqcn: write: %s\n", strerror(errno));
		return 1;
	}
	buf = malloc(MAX_REPLY + 1);
	while (buf && n < MAX_REPLY) {
		ssize_t k = read(s, buf + n, MAX_REPLY - n);
		if (k <= 0)
			break;
		n += (size_t)k;
	}
	close(s);
	if (!buf || !n) {
		fprintf(stderr, "mira-dcqcn: no reply from mira-rpd\n");
		return 1;
	}
	buf[n] = 0;
	if (!strncmp(buf, "ERR ", 4)) {
		fprintf(stderr, "mira-dcqcn: %s", buf + 4);
		return 1;
	}
	if (strncmp(buf, "OK\n", 3)) {
		fprintf(stderr, "mira-dcqcn: malformed reply\n");
		return 1;
	}
	if (rp_cmd) {
		/* body = device name; the agent has already updated rp_enable */
		char *dev = buf + 3;
		dev[strcspn(dev, "\n")] = 0;
		if (*dev && !mira_valid_dev(dev)) {
			const char *err = mira_sync_qdisc("mira-dcqcn", dev);
			if (err) {
				fprintf(stderr, "mira-dcqcn: %s\n", err);
				if (!strncmp(argv[i + 1], "enable", 6) && i + 2 < argc && strlen(argv[i + 2]) < 3) {
					/* roll back: no qdisc, so no priority may stay enabled */
					char rb[32];
					int fd = connect_sock();
					snprintf(rb, sizeof(rb), "rp disable %s\n", argv[i + 2]);
					if (fd >= 0) {
						if (write(fd, rb, strlen(rb)) < 0) { /* best effort */ }
						close(fd);
					}
				}
				return 1;
			}
		}
		return 0;
	}
	fputs(buf + 3, stdout);
	return 0;
}
