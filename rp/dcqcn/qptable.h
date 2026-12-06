/* SPDX-License-Identifier: GPL-2.0 */
/*
 * RDMA QP table from the rdma netlink (NETLINK_RDMA), cached: (dev_index, lqpn) -> rqpn.
 * Like `rdma res show qp`: one RDMA_NLDEV_CMD_GET dump lists the devices, then one RDMA_NLDEV_CMD_RES_QP_GET dump
 * per device (the kernel requires RDMA_NLDEV_ATTR_DEV_INDEX on it). The message parsers are pure; qpt_refresh is the
 * thin socket wrapper.
 *
 * The kernel puts RES_SRC_ADDR/RES_DST_ADDR only into RES_CM_ID entries, never into QP entries, so the table has no
 * peer IP: the agent takes it from the packet (CE event saddr on the NP, CNP saddr on the RP).
 */
#ifndef MIRA_QPTABLE_H
#define MIRA_QPTABLE_H

#include <stddef.h>
#include <stdint.h>

/* IB_DEVICE_NAME_MAX (64): names are never truncated. mira-host-init makes names up to 63 chars that can differ only
 * near the end (<type>-<lab>-<node>-<hash>); a shorter buffer made two hosts' devices compare equal (M5 h2 escape). */
#define QPT_DEVNAME_MAX 64
#define QPT_MAX_DEVS    16

struct qp_entry {
	char     dev[QPT_DEVNAME_MAX];
	uint32_t dev_index;
	uint32_t port;
	uint32_t lqpn, rqpn;
	uint8_t  type;              /* IB_QPT_*: 2 = RC (only RC with a non-zero rqpn is kept) */
	uint8_t  state;
};

struct qptable {
	struct qp_entry *e;
	size_t n, cap;
};

struct qpt_dev {
	uint32_t index;
	char     name[QPT_DEVNAME_MAX];
};

void qpt_init(struct qptable *t);
void qpt_free(struct qptable *t);
void qpt_clear(struct qptable *t);

/*
 * Parse a buffer of RES_QP_GET reply messages (a whole dump); append RC QP entries. Returns the number added, or a
 * negative errno: -EPROTO for malformed input, the kernel's error for NLMSG_ERROR or an NLMSG_DONE carrying an
 * errno, -EAGAIN if a message has NLM_F_DUMP_INTR (the dump raced with a change: retry), -ENOMEM.
 * Entries added before the error stay in t.
 */
int qpt_parse(struct qptable *t, const void *buf, size_t len);

/* Parse a CMD_GET dump into devs[max]. Same error convention; returns the number of devices. */
int qpt_parse_devs(const void *buf, size_t len, struct qpt_dev *devs, size_t max);

/* Re-read the whole table for all devices. On failure returns -errno and the previous contents are kept. */
int qpt_refresh(struct qptable *t);

const struct qp_entry *qpt_by_dev_lqpn(const struct qptable *t, uint32_t dev_index, uint32_t lqpn);

/* Same, selected by RDMA device name. RDMA devices are visible in every netns and every host container has a QP with the
 * same small QPN: a NULL or empty name matches nothing (fail closed, never another host's QP). */
const struct qp_entry *qpt_by_name_lqpn(const struct qptable *t, const char *dev, uint32_t lqpn);

#endif
