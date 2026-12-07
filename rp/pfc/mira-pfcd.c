// SPDX-License-Identifier: GPL-2.0
/*
 * mira-pfcd: load the host PFC datapath (pfc.bpf.c) on a port and exit; the programs stay attached.
 *   MIRA_RDMA_NETDEV  port (default eth1)      MIRA_PORT_SPEED  simulated port speed in Mb/s (default 1000)
 *   MIRA_PACING_BURST  pacing bucket in bytes (default 8000, D32: the smallest
 *   value that paces QEMU amd64 at >=97% of 200 Mb/s; arm64 is 99% from 3076)
 * Maps (incl. flow_slot, flow_rate, rp_enable) are pinned under /sys/fs/bpf/mira/<dev>/ for mira-dcb. Usage: mira-pfcd [attach|detach] [dev]
 */
#include <dirent.h>
#include <errno.h>
#include <net/if.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/vfs.h>
#include <linux/magic.h>
#include <unistd.h>
#include <linux/if_link.h>
#include <bpf/bpf.h>
#include <bpf/libbpf.h>
#include "pfc.h"
#include "qid.h"
#include "qdisc.h"
#include "flow.h"
#include "pfc.skel.h"

static int die(const char *what, int err)
{
	fprintf(stderr, "mira-pfcd: %s failed: %s\n", what, strerror(err < 0 ? -err : err));
	return 1;
}

static void ensure_bpffs(void)
{
	struct statfs sfs;
	mkdir("/sys/fs/bpf", 0755);
	/* Mount only once: mount(2) happily stacks a second, empty bpffs over the first, which hides the pins of a
	 * previous attach. `rm -f` then cannot release the old struct_ops link and re-registering fails with EEXIST. */
	if (!statfs("/sys/fs/bpf", &sfs) && sfs.f_type == BPF_FS_MAGIC)
		return;
	if (mount("bpf", "/sys/fs/bpf", "bpf", 0, NULL) && errno != EBUSY)
		fprintf(stderr, "mira-pfcd: warning: mounting bpffs: %s\n", strerror(errno));
}

static int quiet_print(enum libbpf_print_level l __attribute__((unused)), const char *fmt __attribute__((unused)), va_list ap __attribute__((unused)))
{
	return 0;
}

static void do_detach(int ifindex, const char *dev)
{
	/* Nothing may be attached yet: keep libbpf's "no such qdisc" noise out of the log. */
	libbpf_print_fn_t old = libbpf_set_print(quiet_print);
	LIBBPF_OPTS(bpf_tc_hook, hook, .ifindex = ifindex, .attach_point = BPF_TC_EGRESS);
	char cmd[128];
	bpf_xdp_detach(ifindex, 0, NULL);
	bpf_tc_hook_destroy(&hook);
	/* Removing the root qdisc releases the struct_ops qdisc; its link pin must go too. */
	snprintf(cmd, sizeof(cmd), "tc qdisc del dev %s root 2>/dev/null", dev);
	if (system(cmd)) { /* nothing to delete */ }
	libbpf_set_print(old);
}

int main(int argc, char **argv)
{
	const char *mode = argc > 1 ? argv[1] : "attach";
	char devbuf[IFNAMSIZ + 1];
	const char *dev = argc > 2 ? argv[2] : mira_env_dev(devbuf, sizeof(devbuf));
	const char *sp = getenv("MIRA_PORT_SPEED");
	char dir[256], path[320], cmd[512], qid[16];
	unsigned long speed = sp && *sp ? strtoul(sp, NULL, 10) : 1000;
	struct rlimit rl = { RLIM_INFINITY, RLIM_INFINITY };
	struct pfc *skel;
	int ifindex, err;

	if (!speed) {
		fprintf(stderr, "mira-pfcd: MIRA_PORT_SPEED must be a positive number of Mb/s\n");
		return 1;
	}
	if (mira_valid_dev(dev)) {
		fprintf(stderr, "mira-pfcd: invalid or unknown device: %s\n", dev);
		return 1;
	}
	ifindex = if_nametoindex(dev);
	if (!strcmp(mode, "detach")) {
		/* mira-rpd holds the shared pins and its own links: stop it before they are removed */
		if (system("mira-rpd stop >/dev/null 2>&1")) { /* not running */ }
		do_detach(ifindex, dev);
		snprintf(cmd, sizeof(cmd), "rm -f %s/%s/*", MIRA_PIN_ROOT, dev);
		if (system(cmd)) { /* nothing pinned */ }
		return 0;
	}
	if (strcmp(mode, "attach")) {
		fprintf(stderr, "usage: mira-pfcd [attach|detach] [dev]\n");
		return 2;
	}

	setrlimit(RLIMIT_MEMLOCK, &rl);
	ensure_bpffs();
	/* The qdisc state (queue counts, pacing clock) is per loaded object, one per netns (its id carries the netns
	 * inode): a second device here would share it. Refuse while another device holds the qdisc link. */
	{
		DIR *d = opendir(MIRA_PIN_ROOT);
		struct dirent *de;
		while (d && (de = readdir(d))) {
			if (de->d_name[0] == '.' || !strcmp(de->d_name, dev))
				continue;
			snprintf(path, sizeof(path), "%s/%s/qdisc_link", MIRA_PIN_ROOT, de->d_name);
			if (!access(path, F_OK)) {
				fprintf(stderr, "mira-pfcd: %s already runs the PFC agent in this netns; one device per netns is supported "
					"(run `mira-pfcd detach %s` first)\n", de->d_name, de->d_name);
				closedir(d);
				return 1;
			}
		}
		if (d)
			closedir(d);
	}
	snprintf(dir, sizeof(dir), "%s/%s", MIRA_PIN_ROOT, dev);
	mkdir(MIRA_PIN_ROOT, 0755);
	mkdir(dir, 0755);

	/* A restart in the same netns: drop the previous programs and pins first. */
	do_detach(ifindex, dev);
	/* Only this agent's own pins go: the maps shared with mira-rpd (dscp_prio, flow_slot, flow_rate, rp_enable,
	 * slot_qlen) are reused by libbpf at load, so a running mira-rpd keeps writing the live maps. */
	{
		static const char *own[] = { "qdisc_link", "cfg", "pause_until", "pfc_enable", "indications", "requests", "drops" };
		for (unsigned i = 0; i < sizeof(own) / sizeof(own[0]); i++) {
			snprintf(path, sizeof(path), "%s/%s", dir, own[i]);
			unlink(path);
		}
	}

	if (mira_qid(qid, sizeof(qid)))
		return die("reading the netns id", errno);
	/* The BPF qdisc (D31): register the struct_ops and pin its link so it outlives this process. It is NOT made the
	 * root qdisc here: `mira-dcb pfc set` installs it while a priority is enabled and removes it when none is, so
	 * a host that never uses PFC pays nothing on its datapath. A previous registration (restart in the same
	 * container) is released asynchronously, and a failed attempt cannot be retried on the same loaded object, so
	 * on EEXIST reopen and reload the whole object (up to ~20 s; slow emulated VMs need it). */
	struct bpf_link *link = NULL;
	for (int t = 0; t < 200 && !link; t++) {
		skel = pfc__open();
		if (!skel)
			return die("opening the eBPF object", errno);
		{
			size_t sz = 0;
			char *ops = bpf_map__initial_value(skel->maps.mira_pfc, &sz); /* local layout: id[16] is first */
			if (!ops || sz < 16)
				return die("reading the qdisc ops", EINVAL);
			snprintf(ops, 16, "%s", qid);
		}
		/* The flow maps are pinned by name (flow.h): point libbpf's auto-pin at the per-device dir. */
		snprintf(path, sizeof(path), "%s/flow_slot", dir);
		bpf_map__set_pin_path(skel->maps.flow_slot, path);
		snprintf(path, sizeof(path), "%s/flow_rate", dir);
		bpf_map__set_pin_path(skel->maps.flow_rate, path);
		snprintf(path, sizeof(path), "%s/slot_qlen", dir);
		bpf_map__set_pin_path(skel->maps.slot_qlen, path);
		snprintf(path, sizeof(path), "%s/rpd_heartbeat", dir);
		bpf_map__set_pin_path(skel->maps.rpd_heartbeat, path);
		snprintf(path, sizeof(path), "%s/dscp_prio", dir);
		bpf_map__set_pin_path(skel->maps.dscp_prio, path);
		snprintf(path, sizeof(path), "%s/rp_enable", dir);
		bpf_map__set_pin_path(skel->maps.rp_enable, path);
		if (pfc__load(skel))
			return die("loading the eBPF programs", errno);
		link = bpf_map__attach_struct_ops(skel->maps.mira_pfc);
		if (link)
			break;
		if (errno != EEXIST)
			return die("registering the BPF qdisc (kernel needs CONFIG_NET_SCH_BPF)", errno);
		pfc__destroy(skel);
		usleep(100000);
	}
	if (!link)
		return die("registering the BPF qdisc (old registration still present)", EEXIST);
	snprintf(path, sizeof(path), "%s/qdisc_link", dir);
	if ((err = bpf_link__pin(link, path)))
		return die("pinning the qdisc link", err);

	{
		__u32 k = MIRA_CFG_NSQ_MILLI;
		__u64 v = 512ULL * 1000000ULL / speed; /* ns per quantum x 1000 */
		__u32 ks = MIRA_CFG_SPEED_MBPS, kb = MIRA_CFG_BURST_BYTES;
		const char *bs = getenv("MIRA_PACING_BURST"); /* bytes; default 8000 (D32 sweep) */
		__u64 vs = speed, vb = bs && *bs ? strtoull(bs, NULL, 10) : 8000;
		int cfd = bpf_map__fd(skel->maps.cfg);
		if (bpf_map_update_elem(cfd, &k, &v, BPF_ANY) || bpf_map_update_elem(cfd, &ks, &vs, BPF_ANY) ||
		    bpf_map_update_elem(cfd, &kb, &vb, BPF_ANY))
			return die("setting the port speed", errno);
	}

#define PIN(m) do { \
		snprintf(path, sizeof(path), "%s/" #m, dir); \
		if ((err = bpf_map__pin(skel->maps.m, path))) \
			return die("pinning " #m, err); \
	} while (0)
	PIN(cfg); PIN(pause_until); PIN(pfc_enable); PIN(indications); PIN(requests); PIN(drops);
	/* dscp_prio, rp_enable, flow_slot, flow_rate and slot_qlen are pinned by name by libbpf at load (reused if present) */

	{
		LIBBPF_OPTS(bpf_tc_hook, hook, .ifindex = ifindex, .attach_point = BPF_TC_EGRESS);
		LIBBPF_OPTS(bpf_tc_opts, opts, .handle = 1, .priority = 1,
			    .prog_fd = bpf_program__fd(skel->progs.mira_pfc_tx), .flags = BPF_TC_F_REPLACE);
		libbpf_print_fn_t old = libbpf_set_print(quiet_print);
		err = bpf_tc_hook_create(&hook);
		libbpf_set_print(old);
		if (err && err != -EEXIST)
			return die("creating the clsact qdisc", err);
		if ((err = bpf_tc_attach(&hook, &opts)))
			return die("attaching the tc egress program", err);
	}
	if ((err = bpf_xdp_attach(ifindex, bpf_program__fd(skel->progs.mira_pfc_rx), 0, NULL)))
		return die("attaching the XDP program", err);

	{
		/* The new qdisc starts empty: no slot holds a packet. */
		int qf = bpf_map__fd(skel->maps.slot_qlen);
		for (__u32 k = 0; k < MIRA_FLOW_SLOTS; k++) {
			__u32 z = 0;
			bpf_map_update_elem(qf, &k, &z, BPF_ANY);
		}
	}
	/* A restart removed the root qdisc: put it back when a reaction-point priority was left enabled. */
	{
		const char *e = mira_sync_qdisc("mira-pfcd", dev);
		if (e)
			fprintf(stderr, "mira-pfcd: warning: %s\n", e);
	}
	printf("mira-pfcd: PFC agent on %s (%lu Mb/s, %.1f ns/quantum), maps in %s\n",
	       dev, speed, 512000.0 / (double)speed, dir);
	return 0;
}
