// SPDX-License-Identifier: GPL-2.0
// RDMA netlink QP table, see qptable.h.
#include "qptable.h"

#include <errno.h>
#include <linux/netlink.h>
#include <rdma/rdma_netlink.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <arpa/inet.h>
#include <unistd.h>

#ifndef AF_INET
#define AF_INET 2
#endif
#define QPT_TYPE_RC 2 /* enum ib_qp_type: IB_QPT_RC */

void qpt_init(struct qptable *t) { memset(t, 0, sizeof(*t)); }
void qpt_clear(struct qptable *t) { t->n = 0; }
void qpt_free(struct qptable *t) { free(t->e); memset(t, 0, sizeof(*t)); }

static int qpt_add(struct qptable *t, const struct qp_entry *e)
{
	if (t->n == t->cap) {
		size_t nc = t->cap ? t->cap * 2 : 64;
		struct qp_entry *ne = realloc(t->e, nc * sizeof(*ne));

		if (!ne)
			return -1;
		t->e = ne;
		t->cap = nc;
	}
	t->e[t->n++] = *e;
	return 0;
}

/* Bounds-checked netlink attribute iterator over [p, p+len). */
struct attr_it {
	const uint8_t *p;
	size_t len;
};

static const struct nlattr *attr_next(struct attr_it *it, const uint8_t **data, size_t *dlen)
{
	const struct nlattr *a;
	size_t alen, adv;

	if (it->len < NLA_HDRLEN)
		return NULL;
	a = (const struct nlattr *)it->p;
	alen = a->nla_len;
	if (alen < NLA_HDRLEN || alen > it->len)
		return NULL;
	*data = it->p + NLA_HDRLEN;
	*dlen = alen - NLA_HDRLEN;
	adv = NLA_ALIGN(alen);
	if (adv > it->len)
		adv = it->len;
	it->p += adv;
	it->len -= adv;
	return a;
}

static int get_u32(const uint8_t *d, size_t n, uint32_t *v)
{
	if (n < 4)
		return -1;
	memcpy(v, d, 4);
	return 0;
}

/* RES_SRC_ADDR / RES_DST_ADDR: struct sockaddr_storage; only AF_INET is used (IPv4 RoCEv2 labs). */
static int get_ipv4(const uint8_t *d, size_t n, uint32_t *ip)
{
	uint16_t fam;
	uint32_t a;

	if (n < 8)
		return -1;
	memcpy(&fam, d, 2);
	if (fam != AF_INET)
		return -1;
	memcpy(&a, d + 4, 4); /* sockaddr_in: family(2) port(2) addr(4, network order) */
	*ip = ntohl(a);
	return 0;
}

static int parse_entry(const uint8_t *p, size_t len, struct qp_entry *e)
{
	struct attr_it it = { p, len };
	const struct nlattr *a;
	const uint8_t *d;
	size_t dl;
	int have_l = 0, have_r = 0, have_src = 0;
	uint32_t ip;

	while ((a = attr_next(&it, &d, &dl))) {
		switch (a->nla_type & NLA_TYPE_MASK) {
		case RDMA_NLDEV_ATTR_RES_LQPN:
			have_l = !get_u32(d, dl, &e->lqpn);
			break;
		case RDMA_NLDEV_ATTR_RES_RQPN:
			have_r = !get_u32(d, dl, &e->rqpn);
			break;
		case RDMA_NLDEV_ATTR_RES_TYPE:
			if (dl >= 1)
				e->type = d[0];
			break;
		case RDMA_NLDEV_ATTR_RES_STATE:
			if (dl >= 1)
				e->state = d[0];
			break;
		case RDMA_NLDEV_ATTR_PORT_INDEX:
			get_u32(d, dl, &e->port);
			break;
		case RDMA_NLDEV_ATTR_RES_SRC_ADDR:
			if (!get_ipv4(d, dl, &ip)) {
				e->local_ip = ip;
				have_src = 1;
			}
			break;
		case RDMA_NLDEV_ATTR_RES_DST_ADDR:
			if (!get_ipv4(d, dl, &ip)) {
				e->peer_ip = ip;
				e->have_peer = 1;
			}
			break;
		}
	}
	(void)have_src;
	/* RC QPs only; an RC QP not yet connected has rqpn 0 and is skipped */
	return have_l && have_r && e->type == QPT_TYPE_RC && e->rqpn != 0 ? 0 : -1;
}

/* One message: top-level DEV_INDEX/DEV_NAME + RES_QP { RES_QP_ENTRY { ... } ... } */
static int parse_msg(struct qptable *t, const uint8_t *p, size_t len)
{
	struct attr_it it = { p, len };
	const struct nlattr *a;
	const uint8_t *d;
	size_t dl;
	struct qp_entry base;
	int added = 0;

	memset(&base, 0, sizeof(base));
	/* device attributes precede RES_QP in the kernel's reply, but don't rely on it: two passes */
	while ((a = attr_next(&it, &d, &dl))) {
		switch (a->nla_type & NLA_TYPE_MASK) {
		case RDMA_NLDEV_ATTR_DEV_INDEX:
			get_u32(d, dl, &base.dev_index);
			break;
		case RDMA_NLDEV_ATTR_DEV_NAME: {
			size_t n = strnlen((const char *)d, dl);

			if (n >= QPT_DEVNAME_MAX)
				n = QPT_DEVNAME_MAX - 1;
			memcpy(base.dev, d, n);
			base.dev[n] = 0;
			break;
		}
		}
	}
	it.p = p;
	it.len = len;
	while ((a = attr_next(&it, &d, &dl))) {
		struct attr_it qi = { d, dl };
		const struct nlattr *b;
		const uint8_t *bd;
		size_t bl;

		if ((a->nla_type & NLA_TYPE_MASK) != RDMA_NLDEV_ATTR_RES_QP)
			continue;
		while ((b = attr_next(&qi, &bd, &bl))) {
			struct qp_entry e = base;

			if ((b->nla_type & NLA_TYPE_MASK) != RDMA_NLDEV_ATTR_RES_QP_ENTRY)
				continue;
			if (parse_entry(bd, bl, &e))
				continue;
			if (qpt_add(t, &e))
				return -1;
			added++;
		}
	}
	return added;
}

int qpt_parse(struct qptable *t, const void *buf, size_t len)
{
	const uint8_t *p = buf;
	int added = 0;

	while (len >= NLMSG_HDRLEN) {
		const struct nlmsghdr *h = (const struct nlmsghdr *)p;
		size_t mlen = h->nlmsg_len, adv;
		int r;

		if (mlen < NLMSG_HDRLEN || mlen > len)
			return -1;
		if (h->nlmsg_type == NLMSG_DONE)
			break;
		if (h->nlmsg_type == NLMSG_ERROR)
			return -1;
		if (h->nlmsg_type == RDMA_NL_GET_TYPE(RDMA_NL_NLDEV, RDMA_NLDEV_CMD_RES_QP_GET)) {
			r = parse_msg(t, p + NLMSG_HDRLEN, mlen - NLMSG_HDRLEN);
			if (r < 0)
				return -1;
			added += r;
		}
		adv = NLMSG_ALIGN(mlen);
		if (adv > len)
			adv = len;
		p += adv;
		len -= adv;
	}
	return added;
}

int qpt_refresh(struct qptable *t)
{
	struct {
		struct nlmsghdr h;
	} req;
	struct sockaddr_nl sa = { .nl_family = AF_NETLINK };
	static uint8_t buf[65536];
	int fd, rc = 0, done = 0;

	fd = socket(AF_NETLINK, SOCK_RAW | SOCK_CLOEXEC, NETLINK_RDMA);
	if (fd < 0)
		return -errno;
	memset(&req, 0, sizeof(req));
	req.h.nlmsg_len = NLMSG_HDRLEN;
	req.h.nlmsg_type = RDMA_NL_GET_TYPE(RDMA_NL_NLDEV, RDMA_NLDEV_CMD_RES_QP_GET);
	req.h.nlmsg_flags = NLM_F_REQUEST | NLM_F_DUMP;
	req.h.nlmsg_seq = 1;
	qpt_clear(t);
	if (sendto(fd, &req, req.h.nlmsg_len, 0, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
		rc = -errno;
		goto out;
	}
	while (!done) {
		ssize_t n = recv(fd, buf, sizeof(buf), 0);
		const struct nlmsghdr *h;
		size_t left;

		if (n < 0) {
			if (errno == EINTR)
				continue;
			rc = -errno;
			break;
		}
		if (qpt_parse(t, buf, (size_t)n) < 0) {
			rc = -EPROTO;
			break;
		}
		/* the dump ends with NLMSG_DONE, possibly after data messages in the same buffer */
		for (h = (const struct nlmsghdr *)buf, left = (size_t)n; NLMSG_OK(h, left); h = NLMSG_NEXT(h, left))
			if (h->nlmsg_type == NLMSG_DONE)
				done = 1;
	}
out:
	close(fd);
	return rc;
}

const struct qp_entry *qpt_by_lqpn(const struct qptable *t, uint32_t lqpn)
{
	size_t i;

	for (i = 0; i < t->n; i++)
		if (t->e[i].lqpn == lqpn)
			return &t->e[i];
	return NULL;
}

const struct qp_entry *qpt_by_peer(const struct qptable *t, uint32_t peer_ip, uint32_t rqpn)
{
	size_t i;

	for (i = 0; i < t->n; i++)
		if (t->e[i].have_peer && t->e[i].peer_ip == peer_ip && t->e[i].rqpn == rqpn)
			return &t->e[i];
	return NULL;
}
