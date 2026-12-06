/* SPDX-License-Identifier: GPL-2.0 */
/*
 * RDMA QP table from the rdma netlink (NETLINK_RDMA, RDMA_NLDEV_CMD_RES_QP_GET dump), cached.
 * lqpn -> (rqpn, peer IPv4) and (peer IPv4, rqpn) -> lqpn. The message parser is pure (qpt_parse);
 * qpt_refresh is the thin socket wrapper.
 *
 * Note: the kernel reports RES_SRC_ADDR/RES_DST_ADDR only for QPs owned by an rdma_cm id. QPs set up with plain
 * verbs (e.g. perftest without -R) have lqpn/rqpn but no address: have_peer = 0. Callers learn the peer from
 * the data path (egress packet daddr + BTH DestQP = rqpn).
 */
#ifndef MIRA_QPTABLE_H
#define MIRA_QPTABLE_H

#include <stddef.h>
#include <stdint.h>

#define QPT_DEVNAME_MAX 32

struct qp_entry {
	char     dev[QPT_DEVNAME_MAX];
	uint32_t dev_index;
	uint32_t port;
	uint32_t lqpn, rqpn;
	uint32_t local_ip, peer_ip; /* host byte order, valid if have_peer */
	uint8_t  type;              /* IB_QPT_*: 2 = RC */
	uint8_t  state;
	uint8_t  have_peer;
};

struct qptable {
	struct qp_entry *e;
	size_t n, cap;
};

void qpt_init(struct qptable *t);
void qpt_free(struct qptable *t);
void qpt_clear(struct qptable *t);

/* Parse a buffer of netlink messages (a recv() of a dump); append RC QP entries. Returns number added or -1 on
 * malformed input (entries added before the error stay). Stops at NLMSG_DONE; NLMSG_ERROR gives -1. */
int qpt_parse(struct qptable *t, const void *buf, size_t len);

/* Re-read the whole table for all devices (clears it first). Returns 0, or -errno. */
int qpt_refresh(struct qptable *t);

const struct qp_entry *qpt_by_lqpn(const struct qptable *t, uint32_t lqpn);
const struct qp_entry *qpt_by_peer(const struct qptable *t, uint32_t peer_ip, uint32_t rqpn);

#endif
