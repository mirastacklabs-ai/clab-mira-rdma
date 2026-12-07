/* SPDX-License-Identifier: GPL-2.0 */
/* Userspace helper shared by mira-pfcd and mira-dcb: the id of this netns's BPF qdisc. */
#ifndef MIRA_QID_H
#define MIRA_QID_H
#include <stdio.h>
#include <sys/stat.h>
#include <net/if.h>
#include <string.h>
#include <stdlib.h>

/* Qdisc ids are global to the kernel, but every lab container (own netns) registers its own copy: the id carries the
 * netns inode, so containers neither collide nor lose the qdisc when another one exits. Fits Qdisc_ops.id[16]. */
static inline int mira_qid(char *buf, size_t n)
{
	struct stat st;
	if (stat("/proc/self/ns/net", &st))
		return -1;
	snprintf(buf, n, "mira%lx", (unsigned long)st.st_ino & 0xfffffffUL);
	return 0;
}

/* A device name goes into shell commands and pin paths: allow only [A-Za-z0-9._@-], shorter than IFNAMSIZ, and an
 * existing interface. Returns 0 if valid. */
static inline int mira_valid_dev(const char *dev)
{
	size_t n = dev ? strlen(dev) : 0;
	if (!n || n >= IFNAMSIZ || !strcmp(dev, ".") || !strcmp(dev, ".."))
		return -1;
	for (size_t i = 0; i < n; i++) {
		char c = dev[i];
		if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '.' || c == '_' ||
		      c == '@' || c == '-'))
			return -1;
	}
	return if_nametoindex(dev) ? 0 : -1;
}

/* The device an rp/ tool acts on by default: the FIRST entry of $MIRA_RDMA_NETDEV (a space/comma-separated list on
 * multi-NIC hosts, D81), or eth1. Writes it into buf (NUL-terminated, truncated to n-1) and returns buf. */
static inline char *mira_env_dev(char *buf, size_t n)
{
	const char *v = getenv("MIRA_RDMA_NETDEV");
	size_t k = 0;
	while (v && (*v == ' ' || *v == ',' || *v == '\t'))
		v++;
	while (v && v[k] && v[k] != ' ' && v[k] != ',' && v[k] != '\t' && v[k] != '\n' && k + 1 < n)
		k++;
	if (!k) {
		snprintf(buf, n, "eth1");
	} else {
		memcpy(buf, v, k);
		buf[k] = 0;
	}
	return buf;
}
#endif
