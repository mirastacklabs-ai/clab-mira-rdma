// SPDX-License-Identifier: GPL-2.0
/*
 * mira-dcb: a shim for the iproute2 `dcb` tool (plan D29). veth has no DCB support, so this accepts the same syntax
 * and drives the mira-pfcd eBPF maps instead.
 *
 *   mira-dcb [-j|--json] [-s] pfc set dev eth1 prio-pfc 3:on [4:off | all:off ...]
 *   mira-dcb [-j|--json] [-s] pfc show dev eth1          (counters are always shown, as with `dcb -s`)
 *   mira-dcb [-j|--json]      app add|del|show dev eth1 dscp-prio 26:3 [...]
 *   mira-dcb pfc storm dev eth1 prio 3 [--quanta N] [--duration S]   (debug: SEND continuous PFC frames)
 */
#include <arpa/inet.h>
#include <errno.h>
#include <linux/if_packet.h>
#include <net/if.h>
#include <net/ethernet.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>
#include <bpf/bpf.h>
#include "pfc.h"
#include "qid.h"
#include "qdisc.h"

static int json;

static void fail(const char *msg)
{
	fprintf(stderr, "mira-dcb: %s\n", msg);
	exit(1);
}

static int open_map(const char *dev, const char *name)
{
	char path[320];
	int fd;
	snprintf(path, sizeof(path), "%s/%s/%s", MIRA_PIN_ROOT, dev, name);
	fd = bpf_obj_get(path);
	if (fd < 0) {
		fprintf(stderr, "mira-dcb: cannot open %s: %s (is mira-pfcd running on %s?)\n", path, strerror(errno), dev);
		exit(1);
	}
	return fd;
}

static const char *devarg(char **argv, int argc, int *i)
{
	if (*i + 1 >= argc || strcmp(argv[*i], "dev"))
		fail("expected: dev <ifname>");
	*i += 1;
	if (mira_valid_dev(argv[*i]))
		fail("invalid or unknown device name");
	return argv[(*i)++];
}

/* Parse "<n>:<m>"; n may be "all" when allow_all. Returns n (or -1 for all). */
static int pair(const char *s, int *m, int allow_all, const char *m_on_off)
{
	const char *c = strchr(s, ':');
	char *end;
	long n;
	if (!c)
		fail("expected N:VALUE");
	if (allow_all && !strncmp(s, "all:", 4)) {
		n = -1;
	} else {
		errno = 0;
		n = strtol(s, &end, 10);
		if (end != c || end == s || errno || n < 0 || n > 63)
			fail("expected a number (priority 0-7, dscp 0-63) before ':'");
	}
	if (m_on_off) {
		if (!strcmp(c + 1, "on"))
			*m = 1;
		else if (!strcmp(c + 1, "off"))
			*m = 0;
		else
			fail("expected on|off");
	} else {
		long v;
		errno = 0;
		v = strtol(c + 1, &end, 10);
		if (end == c + 1 || *end || errno || v < 0 || v > 63)
			fail("expected a number after ':'");
		*m = (int)v;
	}
	return (int)n;
}

static void pfc_show(const char *dev)
{
	int en = open_map(dev, "pfc_enable"), ind = open_map(dev, "indications"), req = open_map(dev, "requests"), drp = open_map(dev, "drops");
	__u32 e[MIRA_NPRIO] = {0};
	__u64 i[MIRA_NPRIO] = {0}, r[MIRA_NPRIO] = {0}, dr[MIRA_NPRIO] = {0};
	for (__u32 k = 0; k < MIRA_NPRIO; k++) {
		bpf_map_lookup_elem(en, &k, &e[k]);
		bpf_map_lookup_elem(ind, &k, &i[k]);
		bpf_map_lookup_elem(req, &k, &r[k]);
		bpf_map_lookup_elem(drp, &k, &dr[k]);
	}
	__u64 speed = 0, leftover = 0;
	{
		int cf = open_map(dev, "cfg");
		__u32 ks = MIRA_CFG_SPEED_MBPS;
		bpf_map_lookup_elem(cf, &ks, &speed);
		ks = MIRA_CFG_LEFTOVER;
		bpf_map_lookup_elem(cf, &ks, &leftover);
		close(cf);
	}
	if (json) {
		printf("{\"pfc\":{\"dev\":\"%s\",\"pfc-cap\":8,\"pacing-mbps\":%llu,\"undrained-on-off\":%llu,\"prio-pfc\":{", dev, (unsigned long long)speed, (unsigned long long)leftover);
		for (int k = 0; k < MIRA_NPRIO; k++)
			printf("%s\"%d\":\"%s\"", k ? "," : "", k, e[k] ? "on" : "off");
		printf("},\"requests\":{");
		for (int k = 0; k < MIRA_NPRIO; k++)
			printf("%s\"%d\":%llu", k ? "," : "", k, (unsigned long long)r[k]);
		printf("},\"indications\":{");
		for (int k = 0; k < MIRA_NPRIO; k++)
			printf("%s\"%d\":%llu", k ? "," : "", k, (unsigned long long)i[k]);
		printf("},\"drops\":{");
		for (int k = 0; k < MIRA_NPRIO; k++)
			printf("%s\"%d\":%llu", k ? "," : "", k, (unsigned long long)dr[k]);
		printf("}}}\n");
		return;
	}
	printf("pfc-cap 8 macsec-bypass off delay 0\npacing-rate %lluMbit\nundrained-on-off %llu\nprio-pfc", (unsigned long long)speed, (unsigned long long)leftover);
	for (int k = 0; k < MIRA_NPRIO; k++)
		printf(" %d:%s", k, e[k] ? "on" : "off");
	printf("\nrequests");
	for (int k = 0; k < MIRA_NPRIO; k++)
		printf(" %d:%llu", k, (unsigned long long)r[k]);
	printf("\nindications");
	for (int k = 0; k < MIRA_NPRIO; k++)
		printf(" %d:%llu", k, (unsigned long long)i[k]);
	printf("\ndrops");
	for (int k = 0; k < MIRA_NPRIO; k++)
		printf(" %d:%llu", k, (unsigned long long)dr[k]);
	printf("\n");
}

static void pfc_set(const char *dev, char **argv, int argc, int i)
{
	int en = open_map(dev, "pfc_enable");
	if (i >= argc || strcmp(argv[i], "prio-pfc"))
		fail("expected: prio-pfc <prio>:on|off ...");
	for (i++; i < argc; i++) {
		int v, p = pair(argv[i], &v, 1, "on/off");
		__u32 val = v;
		if (p < -1 || p >= MIRA_NPRIO)
			fail("priority must be 0-7 or all");
		for (__u32 k = 0; k < MIRA_NPRIO; k++)
			if (p == -1 || (int)k == p)
				bpf_map_update_elem(en, &k, &val, BPF_ANY);
	}
	{
		const char *err = mira_sync_qdisc("mira-dcb", dev);
		if (err)
			fail(err);
	}
}

static void app_cmd(const char *op, const char *dev, char **argv, int argc, int i)
{
	int m = open_map(dev, "dscp_prio");
	if (!strcmp(op, "show")) {
		int first = 1;
		if (json)
			printf("{\"dscp-prio\":[");
		else
			printf("dscp-prio");
		for (__u32 k = 0; k < 64; k++) {
			__u32 v = 0;
			bpf_map_lookup_elem(m, &k, &v);
			if (!v)
				continue;
			if (json)
				printf("%s{\"dscp\":%u,\"prio\":%u}", first ? "" : ",", k, v - 1);
			else
				printf(" %u:%u", k, v - 1);
			first = 0;
		}
		printf(json ? "]}\n" : "\n");
		return;
	}
	if (i >= argc || strcmp(argv[i], "dscp-prio"))
		fail("expected: dscp-prio <dscp>:<prio> ...");
	for (i++; i < argc; i++) {
		int prio, dscp = pair(argv[i], &prio, 0, NULL);
		__u32 k = dscp, v = !strcmp(op, "add") ? prio + 1 : 0;
		if (dscp < 0 || dscp > 63 || prio < 0 || prio >= MIRA_NPRIO)
			fail("dscp must be 0-63 and priority 0-7");
		if (v == 0 && strcmp(op, "del"))
			fail("unknown app operation");
		bpf_map_update_elem(m, &k, &v, BPF_ANY);
	}
}

static void sleep_ns(long ns)
{
	struct timespec t = { ns / 1000000000L, ns % 1000000000L };
	nanosleep(&t, NULL);
}

static void storm(const char *dev, char **argv, int argc, int i)
{
	int prio = -1;
	long quanta = 0xffff;
	double dur = 1.0;
	for (; i < argc; i++) {
		if (!strcmp(argv[i], "prio") && i + 1 < argc)
			prio = atoi(argv[++i]);
		else if (!strcmp(argv[i], "--quanta") && i + 1 < argc)
			quanta = atol(argv[++i]);
		else if (!strcmp(argv[i], "--duration") && i + 1 < argc)
			dur = atof(argv[++i]);
		else
			fail("usage: pfc storm dev <if> prio <p> [--quanta N] [--duration S]");
	}
	if (prio < 0 || prio >= MIRA_NPRIO || quanta < 0 || quanta > 0xffff || dur < 0)
		fail("invalid storm arguments");

	int s = socket(AF_PACKET, SOCK_RAW, 0);
	struct ifreq ifr = {0};
	if (s < 0)
		fail("socket(AF_PACKET) failed (need root/CAP_NET_RAW)");
	snprintf(ifr.ifr_name, IFNAMSIZ, "%s", dev);
	if (ioctl(s, SIOCGIFINDEX, &ifr))
		fail("no such device");
	int ifindex = ifr.ifr_ifindex;
	if (ioctl(s, SIOCGIFHWADDR, &ifr))
		fail("cannot read the MAC address");

	unsigned char f[60] = {0x01, 0x80, 0xc2, 0x00, 0x00, 0x01};
	memcpy(f + 6, ifr.ifr_hwaddr.sa_data, 6);
	f[12] = 0x88; f[13] = 0x08; f[14] = 0x01; f[15] = 0x01;
	f[17] = (unsigned char)(1u << prio);
	f[18 + 2 * prio] = (unsigned char)(quanta >> 8);
	f[19 + 2 * prio] = (unsigned char)quanta;

	struct sockaddr_ll sa = { .sll_family = AF_PACKET, .sll_ifindex = ifindex, .sll_halen = 6 };
	memcpy(sa.sll_addr, f, 6);
	/* Refresh at a fixed interval, independent of the port speeds (the switch times the pause at ITS speed, which
	 * this host does not know). The shortest pause is at the fastest port speed, 1000 Mb/s: quanta x 512 ns. Refresh every 1 ms, or every
	 * quarter of that pause for tiny quanta (never below 50 us); the default 0xffff pauses 33.5 ms at 1 Gb/s. */
	long every = 1000000;
	if (quanta * 512 / 4 < every)
		every = quanta * 128 < 50000 ? 50000 : quanta * 128;
	struct timespec t0, t;
	long sent = 0;
	clock_gettime(CLOCK_MONOTONIC, &t0);
	do {
		if (sendto(s, f, sizeof(f), 0, (struct sockaddr *)&sa, sizeof(sa)) < 0)
			fail("sendto failed");
		sent++;
		sleep_ns(every);
		clock_gettime(CLOCK_MONOTONIC, &t);
	} while ((t.tv_sec - t0.tv_sec) + (t.tv_nsec - t0.tv_nsec) / 1e9 < dur);
	printf("mira-dcb: sent %ld PFC frames (prio %d, quanta %ld) on %s over %.2fs\n", sent, prio, quanta, dev, dur);
}

int main(int argc, char **argv)
{
	int i = 1;
	for (; i < argc && argv[i][0] == '-'; i++) {
		if (!strcmp(argv[i], "-j") || !strcmp(argv[i], "--json"))
			json = 1;
		else if (strcmp(argv[i], "-s") && strcmp(argv[i], "--statistics"))
			fail("unknown option");
	}
	if (i + 1 >= argc)
		fail("usage: mira-dcb [-j] [-s] pfc set|show|storm ... | app add|del|show ...");
	const char *obj = argv[i++], *op = argv[i++];
	if (!strcmp(obj, "pfc")) {
		const char *dev = devarg(argv, argc, &i);
		if (!strcmp(op, "show"))
			pfc_show(dev);
		else if (!strcmp(op, "set"))
			pfc_set(dev, argv, argc, i);
		else if (!strcmp(op, "storm"))
			storm(dev, argv, argc, i);
		else
			fail("unknown pfc operation");
	} else if (!strcmp(obj, "app")) {
		/* devarg() advances i: sequence it before use (C leaves argument evaluation order unspecified). */
		const char *dev = devarg(argv, argc, &i);
		app_cmd(op, dev, argv, argc, i);
	} else {
		fail("unknown object (pfc|app)");
	}
	return 0;
}
