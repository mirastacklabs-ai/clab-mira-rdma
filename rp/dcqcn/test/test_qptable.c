// SPDX-License-Identifier: GPL-2.0
// QP table: parse a hand-built RDMA_NLDEV_CMD_RES_QP_GET dump (layout per kernel drivers/infiniband/core/nldev.c and
// include/uapi/rdma/rdma_netlink.h: top-level DEV_INDEX/DEV_NAME + RES_QP { RES_QP_ENTRY { ... } ... }).
#include <errno.h>
#include <linux/netlink.h>
#include <rdma/rdma_netlink.h>
#include <stdio.h>
#include <string.h>

#include "../qptable.h"
#include "testutil.h"

struct mb {
	uint8_t b[4096];
	size_t n;
};

static size_t put_attr(struct mb *m, uint16_t type, const void *d, size_t len)
{
	struct nlattr a = { .nla_len = NLA_HDRLEN + len, .nla_type = type };
	size_t at = m->n;

	memcpy(m->b + m->n, &a, sizeof(a));
	if (len)
		memcpy(m->b + m->n + NLA_HDRLEN, d, len);
	m->n += NLA_ALIGN(NLA_HDRLEN + len);
	memset(m->b + at + NLA_HDRLEN + len, 0, NLA_ALIGN(len) - len);
	return at;
}
static size_t nest_begin(struct mb *m, uint16_t type)
{
	return put_attr(m, type | NLA_F_NESTED, NULL, 0);
}
static void nest_end(struct mb *m, size_t at) { ((struct nlattr *)(m->b + at))->nla_len = m->n - at; }
static void u32(struct mb *m, uint16_t t, uint32_t v) { put_attr(m, t, &v, 4); }
static void u8(struct mb *m, uint16_t t, uint8_t v) { put_attr(m, t, &v, 1); }
/* Mirrors fill_res_qp_entry() in drivers/infiniband/core/nldev.c: PORT_INDEX, LQPN, RQPN + RQ_PSN (RC/UC), SQ_PSN,
 * PATH_MIG_STATE (RC/UC), TYPE, STATE, PID. No address attributes: those exist only in RES_CM_ID entries. */
static void entry(struct mb *m, uint32_t l, uint32_t r, uint8_t type)
{
	size_t e = nest_begin(m, RDMA_NLDEV_ATTR_RES_QP_ENTRY);

	u32(m, RDMA_NLDEV_ATTR_PORT_INDEX, 1);
	u32(m, RDMA_NLDEV_ATTR_RES_LQPN, l);
	if (type == 2 || type == 3) {
		u32(m, RDMA_NLDEV_ATTR_RES_RQPN, r);
		u32(m, RDMA_NLDEV_ATTR_RES_RQ_PSN, 77);
	}
	u32(m, RDMA_NLDEV_ATTR_RES_SQ_PSN, 88);
	if (type == 2 || type == 3)
		u8(m, RDMA_NLDEV_ATTR_RES_PATH_MIG_STATE, 0);
	u8(m, RDMA_NLDEV_ATTR_RES_TYPE, type);
	u8(m, RDMA_NLDEV_ATTR_RES_STATE, 5);
	u32(m, RDMA_NLDEV_ATTR_RES_PID, 4242);
	nest_end(m, e);
}
static size_t msg_begin(struct mb *m, uint16_t type, uint16_t flags)
{
	struct nlmsghdr h = { .nlmsg_type = type, .nlmsg_flags = flags, .nlmsg_seq = 1 };
	size_t at = m->n;

	memcpy(m->b + m->n, &h, sizeof(h));
	m->n += NLMSG_HDRLEN;
	return at;
}
static void msg_end(struct mb *m, size_t at) { ((struct nlmsghdr *)(m->b + at))->nlmsg_len = m->n - at; }

#define EXPECT(cond, ...) do { if (!(cond)) { fprintf(stderr, "FAIL %s:%d: ", __FILE__, __LINE__); \
	fprintf(stderr, __VA_ARGS__); fputc('\n', stderr); fails++; } } while (0)

static void done(struct mb *m, int32_t err, uint16_t flags)
{
	size_t h = msg_begin(m, NLMSG_DONE, NLM_F_MULTI | flags);

	memcpy(m->b + m->n, &err, 4);
	m->n += 4;
	msg_end(m, h);
}

#define EXPECT(cond, ...) do { if (!(cond)) { fprintf(stderr, "FAIL %s:%d: ", __FILE__, __LINE__); \
	fprintf(stderr, __VA_ARGS__); fputc('\n', stderr); fails++; } } while (0)

int main(void)
{
	static struct mb m, dm;
	const uint16_t qpget = RDMA_NL_GET_TYPE(RDMA_NL_NLDEV, RDMA_NLDEV_CMD_RES_QP_GET);
	struct qptable t;
	const struct qp_entry *e;
	struct qpt_dev devs[4];
	size_t h, q;
	uint64_t r = 99;
	int fails = 0, n;

	/* message 1: rxe0 with an RC QP, a second RC QP, a UD QP, an unconnected RC QP (rqpn 0) */
	h = msg_begin(&m, qpget, NLM_F_MULTI);
	u32(&m, RDMA_NLDEV_ATTR_DEV_INDEX, 0);
	put_attr(&m, RDMA_NLDEV_ATTR_DEV_NAME, "rxe0", 5);
	q = nest_begin(&m, RDMA_NLDEV_ATTR_RES_QP);
	entry(&m, 0x11, 0x22, 2);
	entry(&m, 0x12, 0x23, 2);
	entry(&m, 0x13, 0, 4); /* UD */
	entry(&m, 0x14, 0, 2);
	nest_end(&m, q);
	msg_end(&m, h);
	/* message 2: another device, same lqpn as one on rxe0 */
	h = msg_begin(&m, qpget, NLM_F_MULTI);
	u32(&m, RDMA_NLDEV_ATTR_DEV_INDEX, 1);
	put_attr(&m, RDMA_NLDEV_ATTR_DEV_NAME, "rxe1", 5);
	q = nest_begin(&m, RDMA_NLDEV_ATTR_RES_QP);
	entry(&m, 0x11, 0x31, 2);
	nest_end(&m, q);
	msg_end(&m, h);
	done(&m, 0, 0);

	qpt_init(&t);
	n = qpt_parse(&t, m.b, m.n);
	EXPECT(n == 3 && t.n == 3, "parsed %d entries, table %zu (want 3: UD and unconnected RC are skipped)", n, t.n);
	e = qpt_by_dev_lqpn(&t, 0, 0x11);
	EXPECT(e && e->rqpn == 0x22 && !strcmp(e->dev, "rxe0") && e->port == 1 && e->type == 2, "rxe0 entry 0x11");
	e = qpt_by_dev_lqpn(&t, 1, 0x11);
	EXPECT(e && e->rqpn == 0x31 && !strcmp(e->dev, "rxe1"), "same lqpn on the second device is distinct");
	e = qpt_by_name_lqpn(&t, "rxe1", 0x11);
	EXPECT(e && e->rqpn == 0x31, "selection by device name picks that device's QP");
	e = qpt_by_name_lqpn(&t, "rxe0", 0x11);
	EXPECT(e && e->rqpn == 0x22, "same lqpn, other device name: its own QP");
	EXPECT(!qpt_by_name_lqpn(&t, NULL, 0x11) && !qpt_by_name_lqpn(&t, "", 0x11) && !qpt_by_name_lqpn(&t, "rxe9", 0x11),
	       "no / empty / unknown device name matches nothing (fail closed)");
	EXPECT(!qpt_by_dev_lqpn(&t, 0, 0x13) && !qpt_by_dev_lqpn(&t, 0, 0x14) && !qpt_by_dev_lqpn(&t, 1, 0x12),
	       "UD / unconnected / other-device QPs not found");

	/* split at a message boundary: same table */
	qpt_clear(&t);
	{
		size_t first = ((struct nlmsghdr *)m.b)->nlmsg_len;

		n = qpt_parse(&t, m.b, first);
		n += qpt_parse(&t, m.b + first, m.n - first);
		EXPECT(n == 3 && t.n == 3, "split parse %d", n);
	}

	/* kernel errors are returned, not swallowed (a dump without DEV_INDEX ends in DONE with -EINVAL) */
	{
		struct mb em = { .n = 0 };

		done(&em, -EINVAL, 0);
		EXPECT(qpt_parse(&t, em.b, em.n) == -EINVAL, "NLMSG_DONE carrying -EINVAL");
		em.n = 0;
		h = msg_begin(&em, NLMSG_ERROR, 0);
		{
			int32_t err = -EPERM;

			memcpy(em.b + em.n, &err, 4);
			em.n += 20;
		}
		msg_end(&em, h);
		EXPECT(qpt_parse(&t, em.b, em.n) == -EPERM, "NLMSG_ERROR -EPERM");
		em.n = 0;
		done(&em, 0, NLM_F_DUMP_INTR);
		EXPECT(qpt_parse(&t, em.b, em.n) == -EAGAIN, "NLM_F_DUMP_INTR -> retry");
		EXPECT(qpt_parse(&t, m.b, 10) == 0, "fragment shorter than a header is ignored");
	}
	{
		struct mb tm = m; /* a message claiming more bytes than the buffer holds */

		((struct nlmsghdr *)tm.b)->nlmsg_len = m.n + 8;
		EXPECT(qpt_parse(&t, tm.b, tm.n) == -EPROTO, "overlong nlmsg_len");
	}

	/* Real names (mira-host-init: up to 63 chars, IB_DEVICE_NAME_MAX 64) can share a long prefix: the M5 verify lab gave
	 * h1 and h2 devices equal in their first 34 chars. A shorter name buffer truncated both to the same string, so a
	 * host's agent took the other host's QP with the same lqpn (rxe numbers QPs per device from 17 on each). */
	{
		static struct mb lm;
		const char *n1 = "rxe-mira-verify-m5-ecn-dcqcn-cc462f-h1-10fd00", *n2 = "rxe-mira-verify-m5-ecn-dcqcn-cc462f-h2-7a1919";
		const char *n63 = "rxe-a-very-long-lab-name-that-fills-all-of-ib-name-max-h1-abc12";

		h = msg_begin(&lm, qpget, NLM_F_MULTI);
		u32(&lm, RDMA_NLDEV_ATTR_DEV_INDEX, 4);
		put_attr(&lm, RDMA_NLDEV_ATTR_DEV_NAME, n2, strlen(n2) + 1);
		q = nest_begin(&lm, RDMA_NLDEV_ATTR_RES_QP);
		entry(&lm, 20, 24, 2);
		nest_end(&lm, q);
		msg_end(&lm, h);
		h = msg_begin(&lm, qpget, NLM_F_MULTI);
		u32(&lm, RDMA_NLDEV_ATTR_DEV_INDEX, 5);
		put_attr(&lm, RDMA_NLDEV_ATTR_DEV_NAME, n1, strlen(n1) + 1);
		q = nest_begin(&lm, RDMA_NLDEV_ATTR_RES_QP);
		entry(&lm, 20, 22, 2);
		nest_end(&lm, q);
		msg_end(&lm, h);
		h = msg_begin(&lm, qpget, NLM_F_MULTI);
		u32(&lm, RDMA_NLDEV_ATTR_DEV_INDEX, 6);
		put_attr(&lm, RDMA_NLDEV_ATTR_DEV_NAME, n63, strlen(n63) + 1);
		q = nest_begin(&lm, RDMA_NLDEV_ATTR_RES_QP);
		entry(&lm, 20, 26, 2);
		nest_end(&lm, q);
		msg_end(&lm, h);
		done(&lm, 0, 0);
		qpt_clear(&t);
		EXPECT(qpt_parse(&t, lm.b, lm.n) == 3, "long-name dump");
		e = qpt_by_name_lqpn(&t, n1, 20);
		EXPECT(e && e->rqpn == 22 && e->dev_index == 5, "long names with a shared prefix: h1 gets its own QP (rqpn %u)",
		       e ? e->rqpn : 0);
		e = qpt_by_name_lqpn(&t, n2, 20);
		EXPECT(e && e->rqpn == 24 && e->dev_index == 4, "long names with a shared prefix: h2 gets its own QP");
		e = qpt_by_name_lqpn(&t, n63, 20);
		EXPECT(e && e->rqpn == 26 && strlen(n63) == 63, "a 63-char name (the kernel maximum) is kept whole");
		qpt_clear(&t);
	}

	/* device list (CMD_GET dump) */
	h = msg_begin(&dm,RDMA_NL_GET_TYPE(RDMA_NL_NLDEV, RDMA_NLDEV_CMD_GET), NLM_F_MULTI);
	u32(&dm, RDMA_NLDEV_ATTR_DEV_INDEX, 0);
	put_attr(&dm, RDMA_NLDEV_ATTR_DEV_NAME, "rxe0", 5);
	u32(&dm, RDMA_NLDEV_ATTR_PORT_INDEX, 1);
	msg_end(&dm, h);
	h = msg_begin(&dm, RDMA_NL_GET_TYPE(RDMA_NL_NLDEV, RDMA_NLDEV_CMD_GET), NLM_F_MULTI);
	u32(&dm, RDMA_NLDEV_ATTR_DEV_INDEX, 3);
	put_attr(&dm, RDMA_NLDEV_ATTR_DEV_NAME, "rxe1", 5);
	msg_end(&dm, h);
	done(&dm, 0, 0);
	n = qpt_parse_devs(dm.b, dm.n, devs, 4);
	EXPECT(n == 2 && devs[0].index == 0 && !strcmp(devs[0].name, "rxe0") && devs[1].index == 3 &&
	       !strcmp(devs[1].name, "rxe1"), "device list n=%d", n);
	EXPECT(qpt_parse_devs(dm.b, dm.n, devs, 1) == -ENOSPC, "device list overflow");

	/* every truncation, and 10k random corruptions: no crash, no out-of-bounds (ASan/UBSan) */
	for (size_t cut = 0; cut < m.n; cut++) {
		qpt_clear(&t);
		qpt_parse(&t, m.b, cut);
	}
	for (int i = 0; i < CASES; i++) {
		static struct mb c;
		int k = 1 + rnd(&r) % 4;

		c = m;
		while (k--)
			c.b[rnd(&r) % m.n] = rnd(&r);
		qpt_clear(&t);
		qpt_parse(&t, c.b, c.n);
		c = dm;
		k = 1 + rnd(&r) % 4;
		while (k--)
			c.b[rnd(&r) % dm.n] = rnd(&r);
		qpt_parse_devs(c.b, c.n, devs, 4);
	}
	qpt_free(&t);
	printf(fails ? "FAIL qptable (%d)\n" : "OK qptable tests\n", fails);
	return fails != 0;
}
