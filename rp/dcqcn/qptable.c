// SPDX-License-Identifier: GPL-2.0
// RDMA netlink QP table, see qptable.h.
#include "qptable.h"

#include <errno.h>
#include <linux/netlink.h>
#include <rdma/rdma_netlink.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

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
			return -ENOMEM;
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

static void get_name(const uint8_t *d, size_t dl, char *out)
{
	size_t n = strnlen((const char *)d, dl);

	if (n >= QPT_DEVNAME_MAX)
		n = QPT_DEVNAME_MAX - 1;
	memcpy(out, d, n);
	out[n] = 0;
}

static int parse_entry(const uint8_t *p, size_t len, struct qp_entry *e)
{
	struct attr_it it = { p, len };
	const struct nlattr *a;
	const uint8_t *d;
	size_t dl;
	int have_l = 0, have_r = 0;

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
		}
	}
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
	while ((a = attr_next(&it, &d, &dl))) { /* pass 1: device attributes (don't rely on their order) */
		switch (a->nla_type & NLA_TYPE_MASK) {
		case RDMA_NLDEV_ATTR_DEV_INDEX:
			get_u32(d, dl, &base.dev_index);
			break;
		case RDMA_NLDEV_ATTR_DEV_NAME:
			get_name(d, dl, base.dev);
			break;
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
			int r;

			if ((b->nla_type & NLA_TYPE_MASK) != RDMA_NLDEV_ATTR_RES_QP_ENTRY)
				continue;
			if (parse_entry(bd, bl, &e))
				continue;
			r = qpt_add(t, &e);
			if (r)
				return r;
			added++;
		}
	}
	return added;
}

/* Common message walk. Calls cb for each message of type `want`. */
static int walk(const void *buf, size_t len, uint16_t want, int (*cb)(void *, const uint8_t *, size_t), void *ctx)
{
	const uint8_t *p = buf;
	int total = 0;

	while (len >= NLMSG_HDRLEN) {
		struct nlmsghdr h;
		size_t adv;
		int r;

		memcpy(&h, p, sizeof(h));
		if (h.nlmsg_len < NLMSG_HDRLEN || h.nlmsg_len > len)
			return -EPROTO;
		if (h.nlmsg_flags & NLM_F_DUMP_INTR)
			return -EAGAIN;
		if (h.nlmsg_type == NLMSG_DONE) {
			int32_t err = 0;

			if (h.nlmsg_len >= NLMSG_HDRLEN + 4)
				memcpy(&err, p + NLMSG_HDRLEN, 4);
			return err < 0 ? err : total;
		}
		if (h.nlmsg_type == NLMSG_ERROR) {
			int32_t err = -EPROTO;

			if (h.nlmsg_len >= NLMSG_HDRLEN + 4)
				memcpy(&err, p + NLMSG_HDRLEN, 4);
			return err < 0 ? err : (err == 0 ? total : -EPROTO);
		}
		if (h.nlmsg_type == want) {
			r = cb(ctx, p + NLMSG_HDRLEN, h.nlmsg_len - NLMSG_HDRLEN);
			if (r < 0)
				return r;
			total += r;
		}
		adv = NLMSG_ALIGN(h.nlmsg_len);
		if (adv > len)
			adv = len;
		p += adv;
		len -= adv;
	}
	return total;
}

static int cb_qp(void *ctx, const uint8_t *p, size_t len) { return parse_msg(ctx, p, len); }

int qpt_parse(struct qptable *t, const void *buf, size_t len)
{
	return walk(buf, len, RDMA_NL_GET_TYPE(RDMA_NL_NLDEV, RDMA_NLDEV_CMD_RES_QP_GET), cb_qp, t);
}

struct devs_ctx {
	struct qpt_dev *d;
	size_t max, n;
};

static int cb_dev(void *ctx, const uint8_t *p, size_t len)
{
	struct devs_ctx *c = ctx;
	struct attr_it it = { p, len };
	const struct nlattr *a;
	const uint8_t *d;
	size_t dl;
	struct qpt_dev dev;
	int have = 0;

	memset(&dev, 0, sizeof(dev));
	while ((a = attr_next(&it, &d, &dl))) {
		switch (a->nla_type & NLA_TYPE_MASK) {
		case RDMA_NLDEV_ATTR_DEV_INDEX:
			have = !get_u32(d, dl, &dev.index);
			break;
		case RDMA_NLDEV_ATTR_DEV_NAME:
			get_name(d, dl, dev.name);
			break;
		}
	}
	if (!have)
		return 0;
	if (c->n >= c->max)
		return -ENOSPC;
	c->d[c->n++] = dev;
	return 1;
}

int qpt_parse_devs(const void *buf, size_t len, struct qpt_dev *devs, size_t max)
{
	struct devs_ctx c = { devs, max, 0 };
	int r = walk(buf, len, RDMA_NL_GET_TYPE(RDMA_NL_NLDEV, RDMA_NLDEV_CMD_GET), cb_dev, &c);

	return r < 0 ? r : (int)c.n;
}

/* ---- socket part ---- */

struct rbuf {
	uint8_t *p;
	size_t n, cap;
};

static int rbuf_add(struct rbuf *b, const void *d, size_t n)
{
	if (b->n + n > b->cap) {
		size_t nc = b->cap ? b->cap * 2 : 65536;
		uint8_t *np;

		while (nc < b->n + n)
			nc *= 2;
		np = realloc(b->p, nc);
		if (!np)
			return -ENOMEM;
		b->p = np;
		b->cap = nc;
	}
	memcpy(b->p + b->n, d, n);
	b->n += n;
	return 0;
}

/* One dump: send the request (+ optional DEV_INDEX), collect every reply into b until NLMSG_DONE/ERROR. */
static int nl_dump(int fd, uint16_t cmd, int has_idx, uint32_t idx, struct rbuf *b)
{
	struct {
		struct nlmsghdr h;
		struct nlattr a;
		uint32_t v;
	} req;
	struct sockaddr_nl sa = { .nl_family = AF_NETLINK };
	uint8_t *rx = malloc(65536); /* malloc: aligned, off the stack */
	int rc = 0, done = 0;
	static uint32_t seq;

	if (!rx)
		return -ENOMEM;
	memset(&req, 0, sizeof(req));
	req.h.nlmsg_len = NLMSG_HDRLEN + (has_idx ? sizeof(req.a) + sizeof(req.v) : 0);
	req.h.nlmsg_type = RDMA_NL_GET_TYPE(RDMA_NL_NLDEV, cmd);
	req.h.nlmsg_flags = NLM_F_REQUEST | NLM_F_DUMP;
	req.h.nlmsg_seq = ++seq;
	req.a.nla_len = sizeof(req.a) + sizeof(req.v);
	req.a.nla_type = RDMA_NLDEV_ATTR_DEV_INDEX;
	req.v = idx;
	b->n = 0;
	if (sendto(fd, &req, req.h.nlmsg_len, 0, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
		rc = -errno;
		goto out;
	}
	while (!done) {
		ssize_t n = recv(fd, rx, 65536, 0);
		size_t left, off = 0;

		if (n < 0) {
			if (errno == EINTR)
				continue;
			rc = -errno;
			break;
		}
		rc = rbuf_add(b, rx, (size_t)n);
		if (rc)
			break;
		left = (size_t)n;
		while (left >= NLMSG_HDRLEN) {
			struct nlmsghdr h;

			memcpy(&h, rx + off, sizeof(h));
			if (h.nlmsg_len < NLMSG_HDRLEN || h.nlmsg_len > left)
				break;
			if (h.nlmsg_type == NLMSG_DONE || h.nlmsg_type == NLMSG_ERROR)
				done = 1;
			off += NLMSG_ALIGN(h.nlmsg_len) < left ? NLMSG_ALIGN(h.nlmsg_len) : left;
			left -= NLMSG_ALIGN(h.nlmsg_len) < left ? NLMSG_ALIGN(h.nlmsg_len) : left;
		}
	}
out:
	free(rx);
	return rc;
}

static int refresh_once(int fd, struct qptable *tmp, struct rbuf *b)
{
	struct qpt_dev devs[QPT_MAX_DEVS];
	int nd, r, i;

	r = nl_dump(fd, RDMA_NLDEV_CMD_GET, 0, 0, b);
	if (r)
		return r;
	nd = qpt_parse_devs(b->p, b->n, devs, QPT_MAX_DEVS);
	if (nd < 0)
		return nd;
	for (i = 0; i < nd; i++) {
		r = nl_dump(fd, RDMA_NLDEV_CMD_RES_QP_GET, 1, devs[i].index, b);
		if (r)
			return r;
		r = qpt_parse(tmp, b->p, b->n);
		if (r < 0)
			return r;
	}
	return 0;
}

int qpt_refresh(struct qptable *t)
{
	struct qptable tmp;
	struct rbuf b = { 0 };
	int fd, rc = -EAGAIN, tries;

	fd = socket(AF_NETLINK, SOCK_RAW | SOCK_CLOEXEC, NETLINK_RDMA);
	if (fd < 0)
		return -errno;
	qpt_init(&tmp);
	for (tries = 0; tries < 3 && rc == -EAGAIN; tries++) { /* -EAGAIN: NLM_F_DUMP_INTR, redo from scratch */
		qpt_clear(&tmp);
		rc = refresh_once(fd, &tmp, &b);
	}
	if (rc == 0) { /* swap: the old cache stays on any failure */
		struct qptable old = *t;

		*t = tmp;
		tmp = old;
	}
	qpt_free(&tmp);
	free(b.p);
	close(fd);
	return rc;
}

const struct qp_entry *qpt_by_dev_lqpn(const struct qptable *t, uint32_t dev_index, uint32_t lqpn)
{
	size_t i;

	for (i = 0; i < t->n; i++)
		if (t->e[i].dev_index == dev_index && t->e[i].lqpn == lqpn)
			return &t->e[i];
	return NULL;
}

const struct qp_entry *qpt_by_name_lqpn(const struct qptable *t, const char *dev, uint32_t lqpn)
{
	size_t i;

	if (!dev || !dev[0])
		return NULL;
	for (i = 0; i < t->n; i++)
		if (t->e[i].lqpn == lqpn && !strcmp(t->e[i].dev, dev))
			return &t->e[i];
	return NULL;
}
