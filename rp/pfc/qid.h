/* SPDX-License-Identifier: GPL-2.0 */
/* Userspace helper shared by mira-pfcd and mira-dcb: the id of this netns's BPF qdisc. */
#ifndef MIRA_QID_H
#define MIRA_QID_H
#include <stdio.h>
#include <sys/stat.h>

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
#endif
