/* SPDX-License-Identifier: GPL-2.0 */
/* Userspace helper shared by mira-dcb and mira-dcqcn: install the host BPF qdisc while any PFC or RP priority is on. */
#ifndef MIRA_QDISC_H
#define MIRA_QDISC_H
#include <errno.h>
#include <fcntl.h>
#include <sys/file.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <bpf/bpf.h>
#include "pfc.h"
#include "qid.h"

/* Install the BPF qdisc as root while any priority has PFC (pfc_enable) or the reaction point (rp_enable) enabled;
 * remove it, after it released what it held, when none has. Returns NULL on success or an error message.
 * Both pinned maps are read here, so callers only write their own map first and then call this. `who` names the caller
 * in messages ("mira-dcb", "mira-dcqcn"). The read-then-act sequence runs under flock(<pin dir>/.qdisc.lock), so two
 * callers cannot race (one removing the qdisc while the other enables a priority). */
static inline const char *mira_sync_qdisc_locked(const char *who, const char *dev)
{
	char qid[16], cmd[160], line[256], path[320];
	int any = 0, have = 0, en, rp, pause_map;
	__u32 v;
	FILE *f;

#define MIRA_OPEN(fd, name) do { \
		snprintf(path, sizeof(path), "%s/%s/%s", MIRA_PIN_ROOT, dev, name); \
		fd = bpf_obj_get(path); \
		if (fd < 0) { \
			fprintf(stderr, "%s: cannot open %s: %s (is mira-pfcd running on %s?)\n", who, path, strerror(errno), dev); \
			exit(1); \
		} \
	} while (0)
	MIRA_OPEN(en, "pfc_enable");
	MIRA_OPEN(rp, "rp_enable");
	MIRA_OPEN(pause_map, "pause_until");
	for (__u32 k = 0; k < MIRA_NPRIO; k++) {
		v = 0;
		bpf_map_lookup_elem(en, &k, &v);
		any |= v != 0;
		v = 0;
		bpf_map_lookup_elem(rp, &k, &v);
		any |= v != 0;
	}
	close(en);
	close(rp);
	if (mira_qid(qid, sizeof(qid))) {
		close(pause_map);
		return "cannot read the netns id";
	}
	snprintf(cmd, sizeof(cmd), "tc qdisc show dev %s root 2>/dev/null", dev);
	if ((f = popen(cmd, "r"))) {
		if (fgets(line, sizeof(line), f) && strstr(line, qid))
			have = 1;
		pclose(f);
	}
	if (any && !have) {
		snprintf(cmd, sizeof(cmd), "tc qdisc replace dev %s root %s", dev, qid);
		if (system(cmd)) {
			close(pause_map);
			return "cannot install the BPF qdisc (is mira-pfcd running, and the kernel built with CONFIG_NET_SCH_BPF?)";
		}
	} else if (!any && have) {
		/* Every priority is disabled in pfc_enable (callers write first), so the qdisc no longer skips any
		 * priority, whatever XDP does to pause_until. Clear the pauses too, then wait for the qdisc to dequeue
		 * what it held: removing it earlier would free the packets uncounted. */
		long left = -1;
		for (__u32 k = 0; k < MIRA_NPRIO; k++) {
			__u64 z = 0;
			bpf_map_update_elem(pause_map, &k, &z, BPF_ANY);
		}
		snprintf(cmd, sizeof(cmd), "tc -s qdisc show dev %s root 2>/dev/null", dev);
		for (int t = 0; t < 2000; t++) { /* 2 s, 1 ms steps */
			left = -1;
			if ((f = popen(cmd, "r"))) {
				while (fgets(line, sizeof(line), f)) {
					char *b = strstr(line, "backlog ");
					long bytes, pk;
					if (b && sscanf(b, "backlog %ldb %ldp", &bytes, &pk) == 2)
						left = pk;
				}
				pclose(f);
			}
			if (left == 0)
				break;
			usleep(1000);
		}
		if (left != 0) {
			__u32 kl = MIRA_CFG_LEFTOVER;
			__u64 n = 0;
			int cf;
			MIRA_OPEN(cf, "cfg");
			bpf_map_lookup_elem(cf, &kl, &n);
			n += left > 0 ? left : 1; /* unreadable backlog counts as at least one */
			bpf_map_update_elem(cf, &kl, &n, BPF_ANY);
			close(cf);
			fprintf(stderr, "%s: warning: removing the qdisc on %s with %ld packet(s) still queued (not drained within 2 s)\n", who, dev, left);
		}
		snprintf(cmd, sizeof(cmd), "tc qdisc del dev %s root", dev);
		if (system(cmd)) {
			close(pause_map);
			return "cannot remove the BPF qdisc";
		}
	}
	close(pause_map);
	return NULL;
#undef MIRA_OPEN
}

static inline const char *mira_sync_qdisc(const char *who, const char *dev)
{
	char path[320];
	const char *err;
	int lk;
	snprintf(path, sizeof(path), "%s/%s/.qdisc.lock", MIRA_PIN_ROOT, dev);
	lk = open(path, O_RDWR | O_CREAT | O_CLOEXEC, 0600);
	if (lk >= 0)
		flock(lk, LOCK_EX);
	err = mira_sync_qdisc_locked(who, dev);
	if (lk >= 0)
		close(lk); /* releases the lock */
	return err;
}
#endif
