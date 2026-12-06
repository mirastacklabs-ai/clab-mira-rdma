// SPDX-License-Identifier: GPL-2.0
// QP table: parse a hand-built RDMA_NLDEV_CMD_RES_QP_GET dump (layout per kernel drivers/infiniband/core/nldev.c and
// include/uapi/rdma/rdma_netlink.h: top-level DEV_INDEX/DEV_NAME + RES_QP { RES_QP_ENTRY { ... } ... }).
#include <arpa/inet.h>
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
static void addr(struct mb *m, uint16_t t, const char *ip)
{
	uint8_t ss[128] = { 0 };
	uint16_t fam = AF_INET;

	memcpy(ss, &fam, 2);
	inet_pton(AF_INET, ip, ss + 4);
	put_attr(m, t, ss, sizeof(ss));
}
static void entry(struct mb *m, uint32_t l, uint32_t r, uint8_t type, const char *src, const char *dst)
{
	size_t e = nest_begin(m, RDMA_NLDEV_ATTR_RES_QP_ENTRY);

	u32(m, RDMA_NLDEV_ATTR_PORT_INDEX, 1);
	u32(m, RDMA_NLDEV_ATTR_RES_LQPN, l);
	if (r)
		u32(m, RDMA_NLDEV_ATTR_RES_RQPN, r);
	u8(m, RDMA_NLDEV_ATTR_RES_TYPE, type);
	u8(m, RDMA_NLDEV_ATTR_RES_STATE, 5);
	if (src)
		addr(m, RDMA_NLDEV_ATTR_RES_SRC_ADDR, src);
	if (dst)
		addr(m, RDMA_NLDEV_ATTR_RES_DST_ADDR, dst);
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

int main(void)
{
	static struct mb m;
	const uint16_t qpget = RDMA_NL_GET_TYPE(RDMA_NL_NLDEV, RDMA_NLDEV_CMD_RES_QP_GET);
	struct qptable t;
	const struct qp_entry *e;
	size_t h, q;
	uint64_t r = 99;
	int fails = 0, n;

	/* message 1: rxe0 with a cm QP (addresses), a verbs QP (none), a UD QP, an unconnected RC QP */
	h = msg_begin(&m, qpget, NLM_F_MULTI);
	u32(&m, RDMA_NLDEV_ATTR_DEV_INDEX, 0);
	put_attr(&m, RDMA_NLDEV_ATTR_DEV_NAME, "rxe0", 5);
	q = nest_begin(&m, RDMA_NLDEV_ATTR_RES_QP);
	entry(&m, 0x11, 0x22, 2, "10.0.0.1", "10.0.0.2");
	entry(&m, 0x12, 0x23, 2, NULL, NULL);
	entry(&m, 0x13, 0x24, 4, "10.0.0.1", "10.0.0.2");
	entry(&m, 0x14, 0, 2, NULL, NULL);
	nest_end(&m, q);
	msg_end(&m, h);
	/* message 2: another device */
	h = msg_begin(&m, qpget, NLM_F_MULTI);
	u32(&m, RDMA_NLDEV_ATTR_DEV_INDEX, 1);
	put_attr(&m, RDMA_NLDEV_ATTR_DEV_NAME, "rxe1", 5);
	q = nest_begin(&m, RDMA_NLDEV_ATTR_RES_QP);
	entry(&m, 0x21, 0x31, 2, "10.0.1.1", "10.0.1.2");
	nest_end(&m, q);
	msg_end(&m, h);
	h = msg_begin(&m, NLMSG_DONE, NLM_F_MULTI);
	msg_end(&m, h);

	qpt_init(&t);
	n = qpt_parse(&t, m.b, m.n);
	EXPECT(n == 3 && t.n == 3, "parsed %d entries, table %zu (want 3: UD and unconnected RC are skipped)", n, t.n);
	e = qpt_by_lqpn(&t, 0x11);
	EXPECT(e && e->rqpn == 0x22 && e->have_peer && e->peer_ip == 0x0a000002 && e->local_ip == 0x0a000001 &&
	       !strcmp(e->dev, "rxe0") && e->port == 1 && e->dev_index == 0, "entry 0x11");
	e = qpt_by_lqpn(&t, 0x12);
	EXPECT(e && e->rqpn == 0x23 && !e->have_peer, "verbs QP has no peer address");
	EXPECT(!qpt_by_lqpn(&t, 0x13) && !qpt_by_lqpn(&t, 0x14), "UD / unconnected QPs not in the table");
	e = qpt_by_lqpn(&t, 0x21);
	EXPECT(e && !strcmp(e->dev, "rxe1") && e->dev_index == 1, "second device");
	e = qpt_by_peer(&t, 0x0a000002, 0x22);
	EXPECT(e && e->lqpn == 0x11, "reverse lookup (peer, rqpn)");
	EXPECT(!qpt_by_peer(&t, 0x0a000002, 0x99) && !qpt_by_peer(&t, 0x0a000009, 0x22), "reverse lookup misses");
	EXPECT(!qpt_by_peer(&t, 0, 0x23), "peer lookup ignores entries without an address");

	/* buffer split mid-stream: two parse calls give the same table when cut at a message boundary */
	qpt_clear(&t);
	{
		size_t first = ((struct nlmsghdr *)m.b)->nlmsg_len;

		n = qpt_parse(&t, m.b, first);
		n += qpt_parse(&t, m.b + first, m.n - first);
		EXPECT(n == 3 && t.n == 3, "split parse %d", n);
	}

	/* every truncation, and 10k random corruptions: no crash, no out-of-bounds (run under sanitizers in CI) */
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
	}
	/* NLMSG_ERROR is reported */
	{
		struct mb em = { .n = 0 };
		size_t eh = msg_begin(&em, NLMSG_ERROR, 0);

		em.n += 20;
		msg_end(&em, eh);
		EXPECT(qpt_parse(&t, em.b, em.n) == -1, "NLMSG_ERROR");
	}
	qpt_free(&t);
	printf(fails ? "FAIL qptable (%d)\n" : "OK qptable tests\n", fails);
	return fails != 0;
}
