// SPDX-License-Identifier: GPL-2.0
/*
 * mira-pfcd: load the host PFC datapath (pfc.bpf.c) on a port and exit; the programs stay attached.
 *   MIRA_RDMA_NETDEV  port (default eth1)      MIRA_PORT_SPEED  simulated port speed in Mb/s (default 1000)
 * Maps are pinned under /sys/fs/bpf/mira/<dev>/ for mira-dcb. Usage: mira-pfcd [attach|detach] [dev]
 */
#include <errno.h>
#include <net/if.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <linux/if_link.h>
#include <bpf/bpf.h>
#include <bpf/libbpf.h>
#include "pfc.h"
#include "pfc.skel.h"

static int die(const char *what, int err)
{
	fprintf(stderr, "mira-pfcd: %s failed: %s\n", what, strerror(err < 0 ? -err : err));
	return 1;
}

static void ensure_bpffs(void)
{
	mkdir("/sys/fs/bpf", 0755);
	/* EBUSY: already mounted. */
	if (mount("bpf", "/sys/fs/bpf", "bpf", 0, NULL) && errno != EBUSY)
		fprintf(stderr, "mira-pfcd: warning: mounting bpffs: %s\n", strerror(errno));
}

static int quiet_print(enum libbpf_print_level l __attribute__((unused)), const char *fmt __attribute__((unused)), va_list ap __attribute__((unused)))
{
	return 0;
}

static void do_detach(int ifindex)
{
	/* Nothing may be attached yet: keep libbpf's "no such qdisc" noise out of the log. */
	libbpf_print_fn_t old = libbpf_set_print(quiet_print);
	LIBBPF_OPTS(bpf_tc_hook, hook, .ifindex = ifindex, .attach_point = BPF_TC_EGRESS);
	bpf_xdp_detach(ifindex, 0, NULL);
	bpf_tc_hook_destroy(&hook);
	libbpf_set_print(old);
}

int main(int argc, char **argv)
{
	const char *mode = argc > 1 ? argv[1] : "attach";
	const char *dev = argc > 2 ? argv[2] : getenv("MIRA_RDMA_NETDEV");
	const char *sp = getenv("MIRA_PORT_SPEED");
	char dir[256], path[320], cmd[512];
	unsigned long speed = sp && *sp ? strtoul(sp, NULL, 10) : 1000;
	struct rlimit rl = { RLIM_INFINITY, RLIM_INFINITY };
	struct pfc *skel;
	int ifindex, err;

	if (!dev || !*dev)
		dev = "eth1";
	if (!speed) {
		fprintf(stderr, "mira-pfcd: MIRA_PORT_SPEED must be a positive number of Mb/s\n");
		return 1;
	}
	ifindex = if_nametoindex(dev);
	if (!ifindex) {
		fprintf(stderr, "mira-pfcd: no such device: %s\n", dev);
		return 1;
	}
	if (!strcmp(mode, "detach")) {
		do_detach(ifindex);
		return 0;
	}
	if (strcmp(mode, "attach")) {
		fprintf(stderr, "usage: mira-pfcd [attach|detach] [dev]\n");
		return 2;
	}

	setrlimit(RLIMIT_MEMLOCK, &rl);
	ensure_bpffs();
	snprintf(dir, sizeof(dir), "%s/%s", MIRA_PIN_ROOT, dev);
	mkdir(MIRA_PIN_ROOT, 0755);
	mkdir(dir, 0755);

	/* A restart in the same netns: drop the previous programs and pins first. */
	do_detach(ifindex);
	snprintf(cmd, sizeof(cmd), "rm -f %s/*", dir);
	if (system(cmd))
		fprintf(stderr, "mira-pfcd: warning: cleaning old pins failed\n");

	skel = pfc__open_and_load();
	if (!skel)
		return die("loading the eBPF programs", errno);

	{
		__u32 k = MIRA_CFG_NSQ_MILLI;
		__u64 v = 512ULL * 1000000ULL / speed; /* ns per quantum x 1000 */
		if (bpf_map_update_elem(bpf_map__fd(skel->maps.cfg), &k, &v, BPF_ANY))
			return die("setting the quantum", errno);
	}

#define PIN(m) do { \
		snprintf(path, sizeof(path), "%s/" #m, dir); \
		if ((err = bpf_map__pin(skel->maps.m, path))) \
			return die("pinning " #m, err); \
	} while (0)
	PIN(cfg); PIN(pause_until); PIN(pfc_enable); PIN(dscp_prio); PIN(indications); PIN(requests);

	/* fq honours skb->tstamp (EDT). Large limits and a horizon far above the 33 ms max pause: nothing is dropped. */
	snprintf(cmd, sizeof(cmd), "tc qdisc replace dev %s root fq limit 1000000 flow_limit 100000 horizon 10s", dev);
	if (system(cmd))
		return die("setting the fq qdisc (tc)", EINVAL);

	{
		LIBBPF_OPTS(bpf_tc_hook, hook, .ifindex = ifindex, .attach_point = BPF_TC_EGRESS);
		LIBBPF_OPTS(bpf_tc_opts, opts, .handle = 1, .priority = 1,
			    .prog_fd = bpf_program__fd(skel->progs.mira_pfc_tx), .flags = BPF_TC_F_REPLACE);
		err = bpf_tc_hook_create(&hook);
		if (err && err != -EEXIST)
			return die("creating the clsact qdisc", err);
		if ((err = bpf_tc_attach(&hook, &opts)))
			return die("attaching the tc egress program", err);
	}
	if ((err = bpf_xdp_attach(ifindex, bpf_program__fd(skel->progs.mira_pfc_rx), 0, NULL)))
		return die("attaching the XDP program", err);

	printf("mira-pfcd: PFC agent on %s (%lu Mb/s, %.1f ns/quantum), maps in %s\n",
	       dev, speed, 512000.0 / (double)speed, dir);
	return 0;
}
