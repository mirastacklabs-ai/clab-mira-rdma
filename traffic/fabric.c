/* SPDX-License-Identifier: Apache-2.0 */
#include "fabric.h"

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <infiniband/verbs.h>
#include <netinet/in.h>
#include <rdma/rdma_cma.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>

#include "ctrl.h"

enum { MODE_NONE = 0, MODE_BULK, MODE_MICE };

struct conn {
	struct rdma_cm_id *id;
	int idx, peer, qpi, out, established, mode;
	uint64_t raddr, rlen;
	uint32_t rkey;
	uint64_t off, end;
	int inflight, active;
	double t_done;
	double t_post[MT_WINDOW + 1];   /* mice: post time of each outstanding WRITE, FIFO */
	int ring_head, ring_n;
};

struct fabric {
	struct fab_cfg cfg;
	struct rdma_event_channel *ec;
	struct rdma_cm_id *listen;
	struct ibv_context *ctx;
	struct ibv_pd *pd;
	struct ibv_comp_channel *cc;
	struct ibv_cq *cq;
	struct ibv_mr *mr;
	void *buf;
	struct conn **conns;
	int nconns, capconns;
	int want, established;
	int in_seen[MT_MAX_RANKS];
	struct conn *out[MT_MAX_RANKS][8];
	int finishing, failed, record;
	char err[200];
	float *samples;
	uint32_t nsamples, dropped;
};

static void fail(struct fabric *f, const char *fmt, ...) __attribute__((format(printf, 2, 3)));
static void fail(struct fabric *f, const char *fmt, ...)
{
	va_list ap;

	if (f->failed) return;
	f->failed = 1;
	va_start(ap, fmt);
	vsnprintf(f->err, sizeof(f->err), fmt, ap);
	va_end(ap);
}

static void put64(uint8_t *p, uint64_t v) { for (int i = 0; i < 8; i++) p[i] = (uint8_t)(v >> (56 - 8 * i)); }
static void put32(uint8_t *p, uint32_t v) { for (int i = 0; i < 4; i++) p[i] = (uint8_t)(v >> (24 - 8 * i)); }
static uint64_t get64(const uint8_t *p) { uint64_t v = 0; for (int i = 0; i < 8; i++) v = v << 8 | p[i]; return v; }
static uint32_t get32(const uint8_t *p) { uint32_t v = 0; for (int i = 0; i < 4; i++) v = v << 8 | p[i]; return v; }

static struct conn *conn_new(struct fabric *f, int peer, int qpi, int out)
{
	struct conn *c = calloc(1, sizeof(*c));

	if (!c) { fail(f, "out of memory"); return NULL; }
	if (f->nconns == f->capconns) {
		int nc = f->capconns ? f->capconns * 2 : 32;
		struct conn **n = realloc(f->conns, (size_t)nc * sizeof(*n));
		if (!n) { free(c); fail(f, "out of memory"); return NULL; }
		f->conns = n; f->capconns = nc;
	}
	c->idx = f->nconns; c->peer = peer; c->qpi = qpi; c->out = out;
	f->conns[f->nconns++] = c;
	return c;
}

static int set_tos(struct rdma_cm_id *id, int tos)
{
	uint8_t t = (uint8_t)tos;

	return rdma_set_option(id, RDMA_OPTION_ID, RDMA_OPTION_ID_TOS, &t, sizeof(t));
}

static int make_qp(struct fabric *f, struct rdma_cm_id *id)
{
	struct ibv_qp_init_attr a;

	memset(&a, 0, sizeof(a));
	a.qp_type = IBV_QPT_RC;
	a.send_cq = f->cq; a.recv_cq = f->cq;
	a.cap.max_send_wr = MT_WINDOW + 8; a.cap.max_recv_wr = 1; a.cap.max_send_sge = 1; a.cap.max_recv_sge = 1;
	return rdma_create_qp(id, f->pd, &a);
}

static void sa_for(struct sockaddr_in *sa, const char *ip, int port)
{
	memset(sa, 0, sizeof(*sa));
	sa->sin_family = AF_INET;
	sa->sin_port = htons((uint16_t)port);
	inet_pton(AF_INET, ip, &sa->sin_addr);
}

struct fabric *fab_open(const struct fab_cfg *cfg, char *err, size_t errlen)
{
	struct fabric *f = calloc(1, sizeof(*f));
	struct sockaddr_in sa;
	struct ibv_device_attr da;
	int cqe, fl;

	if (!f) { snprintf(err, errlen, "out of memory"); return NULL; }
	f->cfg = *cfg;
	f->ec = rdma_create_event_channel();
	if (!f->ec) { snprintf(err, errlen, "rdma_create_event_channel: %s (is /dev/infiniband/rdma_cm available?)", strerror(errno)); goto bad; }
	fl = fcntl(f->ec->fd, F_GETFL);
	fcntl(f->ec->fd, F_SETFL, fl | O_NONBLOCK);
	if (rdma_create_id(f->ec, &f->listen, f, RDMA_PS_TCP)) { snprintf(err, errlen, "rdma_create_id: %s", strerror(errno)); goto bad; }
	if (set_tos(f->listen, cfg->tos)) { snprintf(err, errlen, "rdma_set_option(TOS %d): %s", cfg->tos, strerror(errno)); goto bad; }
	sa_for(&sa, cfg->self_ip, cfg->cm_port);
	if (rdma_bind_addr(f->listen, (struct sockaddr *)&sa)) {
		snprintf(err, errlen, "rdma_bind_addr %s: %s (is the address configured on an RDMA-capable interface?)", cfg->self_ip, strerror(errno));
		goto bad;
	}
	f->ctx = f->listen->verbs;
	if (f->ctx) fcntl(f->ctx->async_fd, F_SETFL, fcntl(f->ctx->async_fd, F_GETFL) | O_NONBLOCK);
	if (!f->ctx) { snprintf(err, errlen, "address %s is not on an RDMA device", cfg->self_ip); goto bad; }
	if (cfg->dev[0] && strcmp(cfg->dev, ibv_get_device_name(f->ctx->device))) {
		snprintf(err, errlen, "address %s is on RDMA device %s, not %s", cfg->self_ip, ibv_get_device_name(f->ctx->device), cfg->dev);
		goto bad;
	}
	if (ibv_query_device(f->ctx, &da)) { snprintf(err, errlen, "ibv_query_device: %s", strerror(errno)); goto bad; }
	f->pd = ibv_alloc_pd(f->ctx);
	f->cc = ibv_create_comp_channel(f->ctx);
	if (!f->pd || !f->cc) { snprintf(err, errlen, "pd/comp channel: %s", strerror(errno)); goto bad; }
	fl = fcntl(f->cc->fd, F_GETFL);
	fcntl(f->cc->fd, F_SETFL, fl | O_NONBLOCK);
	cqe = cfg->n * cfg->qps * (MT_WINDOW + 4);
	if (cqe < 256) cqe = 256;
	if (cqe > da.max_cqe) cqe = da.max_cqe;
	f->cq = ibv_create_cq(f->ctx, cqe, NULL, f->cc, 0);
	if (!f->cq || ibv_req_notify_cq(f->cq, 0)) { snprintf(err, errlen, "ibv_create_cq(%d): %s", cqe, strerror(errno)); goto bad; }
	if (cfg->buflen < 4096) f->cfg.buflen = 4096;
	f->buf = mmap(NULL, f->cfg.buflen, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	if (f->buf == MAP_FAILED) { f->buf = NULL; snprintf(err, errlen, "cannot allocate %llu bytes", (unsigned long long)f->cfg.buflen); goto bad; }
	memset(f->buf, 0xA5, f->cfg.buflen);
	f->mr = ibv_reg_mr(f->pd, f->buf, f->cfg.buflen, IBV_ACCESS_LOCAL_WRITE | IBV_ACCESS_REMOTE_WRITE);
	if (!f->mr) { snprintf(err, errlen, "ibv_reg_mr(%llu): %s", (unsigned long long)f->cfg.buflen, strerror(errno)); goto bad; }
	if (rdma_listen(f->listen, 64)) { snprintf(err, errlen, "rdma_listen: %s", strerror(errno)); goto bad; }
	for (int i = 0; i < cfg->n; i++) {
		if (cfg->out_to[i]) f->want += cfg->qps;
		if (cfg->in_from[i]) f->want += cfg->qps;
	}
	if (cfg->sample_cap) {
		f->samples = malloc((size_t)cfg->sample_cap * sizeof(float));
		if (!f->samples) { snprintf(err, errlen, "out of memory"); goto bad; }
	}
	return f;
bad:
	fab_close(f);
	return NULL;
}

int fab_start_connects(struct fabric *f, char *err, size_t errlen)
{
	for (int p = 0; p < f->cfg.n; p++) {
		if (!f->cfg.out_to[p]) continue;
		for (int q = 0; q < f->cfg.qps; q++) {
			struct conn *c = conn_new(f, p, q, 1);
			struct sockaddr_in src, dst;

			if (!c) { snprintf(err, errlen, "%s", f->err); return -1; }
			f->out[p][q] = c;
			if (rdma_create_id(f->ec, &c->id, c, RDMA_PS_TCP)) { snprintf(err, errlen, "rdma_create_id: %s", strerror(errno)); return -1; }
			if (set_tos(c->id, f->cfg.tos)) { snprintf(err, errlen, "rdma_set_option(TOS): %s", strerror(errno)); return -1; }
			sa_for(&src, f->cfg.self_ip, 0);
			sa_for(&dst, f->cfg.hosts[p], f->cfg.cm_port);
			if (rdma_resolve_addr(c->id, (struct sockaddr *)&src, (struct sockaddr *)&dst, 3000)) {
				snprintf(err, errlen, "rdma_resolve_addr to rank %d (%s): %s", p, f->cfg.hosts[p], strerror(errno));
				return -1;
			}
		}
	}
	return 0;
}

int fab_ready(struct fabric *f) { return !f->failed && f->established == f->want; }

static void on_connect_request(struct fabric *f, struct rdma_cm_event *ev)
{
	struct rdma_cm_id *id = ev->id;
	const uint8_t *pd = ev->param.conn.private_data;
	int len = ev->param.conn.private_data_len;
	uint32_t src, qpi;
	struct conn *c;
	struct rdma_conn_param cp;
	uint8_t reply[20];

	/* private data is peer supplied: validate it before it indexes anything */
	if (!pd || len < 8) goto reject;
	src = get32(pd); qpi = get32(pd + 4);
	if (src >= (uint32_t)f->cfg.n || qpi >= (uint32_t)f->cfg.qps || !f->cfg.in_from[src] || f->in_seen[src] & (1 << qpi)) goto reject;
	if (f->finishing || f->failed) goto reject;
	f->in_seen[src] |= 1 << qpi;
	c = conn_new(f, (int)src, (int)qpi, 0);
	if (!c) return;
	c->id = id;
	id->context = c;
	if (set_tos(id, f->cfg.tos)) { fail(f, "rdma_set_option(TOS) on accepted id: %s", strerror(errno)); return; }
	if (make_qp(f, id)) { fail(f, "rdma_create_qp (accept): %s", strerror(errno)); return; }
	put64(reply, (uint64_t)(uintptr_t)f->buf); put32(reply + 8, f->mr->rkey); put64(reply + 12, f->cfg.buflen);
	memset(&cp, 0, sizeof(cp));
	cp.private_data = reply; cp.private_data_len = sizeof(reply);
	cp.responder_resources = 4; cp.initiator_depth = 4; cp.rnr_retry_count = 7;
	if (rdma_accept(id, &cp)) fail(f, "rdma_accept: %s", strerror(errno));
	return;
reject:
	fprintf(stderr, "mira-traffic: rank %d: rejected an unexpected connection request\n", f->cfg.self);
	rdma_reject(id, NULL, 0);
	rdma_destroy_id(id);
}

static void handle_event(struct fabric *f, struct rdma_cm_event *ev)
{
	struct conn *c = ev->event == RDMA_CM_EVENT_CONNECT_REQUEST ? NULL : ev->id->context;

	switch (ev->event) {
	case RDMA_CM_EVENT_CONNECT_REQUEST:
		on_connect_request(f, ev);
		break;
	case RDMA_CM_EVENT_ADDR_RESOLVED:
		if (rdma_resolve_route(ev->id, 3000)) fail(f, "rdma_resolve_route to rank %d: %s", c->peer, strerror(errno));
		break;
	case RDMA_CM_EVENT_ROUTE_RESOLVED: {
		struct rdma_conn_param cp;
		uint8_t pd[8];

		if (ev->id->verbs != f->ctx) { fail(f, "route to rank %d leaves via a different RDMA device", c->peer); break; }
		if (make_qp(f, ev->id)) { fail(f, "rdma_create_qp to rank %d: %s", c->peer, strerror(errno)); break; }
		put32(pd, (uint32_t)f->cfg.self); put32(pd + 4, (uint32_t)c->qpi);
		memset(&cp, 0, sizeof(cp));
		cp.private_data = pd; cp.private_data_len = sizeof(pd);
		cp.responder_resources = 4; cp.initiator_depth = 4; cp.retry_count = 7; cp.rnr_retry_count = 7;
		if (rdma_connect(ev->id, &cp)) fail(f, "rdma_connect to rank %d: %s", c->peer, strerror(errno));
		break;
	}
	case RDMA_CM_EVENT_ESTABLISHED:
		if (c->out) {
			const uint8_t *pd = ev->param.conn.private_data;

			if (!pd || ev->param.conn.private_data_len < 20) { fail(f, "rank %d sent no buffer description", c->peer); break; }
			c->raddr = get64(pd); c->rkey = get32(pd + 8); c->rlen = get64(pd + 12);
		}
		c->established = 1;
		f->established++;
		break;
	case RDMA_CM_EVENT_DISCONNECTED:
		if (!f->finishing) fail(f, "RDMA connection to rank %d (qp %d) was lost", c ? c->peer : -1, c ? c->qpi : -1);
		break;
	case RDMA_CM_EVENT_TIMEWAIT_EXIT:
		break;
	case RDMA_CM_EVENT_REJECTED:
		fail(f, "rank %d rejected the RDMA connection (status %d)", c ? c->peer : -1, ev->status);
		break;
	default:
		if (!f->finishing)
			fail(f, "RDMA cm event %s (status %d) on the connection with rank %d", rdma_event_str(ev->event), ev->status, c ? c->peer : -1);
	}
}

static int post_write(struct fabric *f, struct conn *c, uint64_t len, uint64_t remote_off)
{
	struct ibv_sge sge = { (uint64_t)(uintptr_t)f->buf, (uint32_t)len, f->mr->lkey };
	struct ibv_send_wr wr, *bad;

	memset(&wr, 0, sizeof(wr));
	wr.wr_id = (uint64_t)c->idx;
	wr.sg_list = &sge; wr.num_sge = 1;
	wr.opcode = IBV_WR_RDMA_WRITE;
	wr.send_flags = IBV_SEND_SIGNALED;
	wr.wr.rdma.remote_addr = c->raddr + remote_off;
	wr.wr.rdma.rkey = c->rkey;
	if (ibv_post_send(c->id->qp, &wr, &bad)) {
		fail(f, "ibv_post_send to rank %d: %s", c->peer, strerror(errno));
		return -1;
	}
	c->inflight++;
	return 0;
}

static void pump_bulk(struct fabric *f, struct conn *c)
{
	while (c->active && c->off < c->end && c->inflight < MT_WINDOW) {
		uint64_t len = c->end - c->off;

		if (len > MT_MSG_BYTES) len = MT_MSG_BYTES;
		if (post_write(f, c, len, c->off)) return;
		c->off += len;
	}
}

static void cm_events(struct fabric *f)
{
	struct rdma_cm_event *ev;

	/* connection events first: a peer's disconnect flushes our QPs, and the disconnect is the real cause */
	while (!f->failed && rdma_get_cm_event(f->ec, &ev) == 0) {
		struct rdma_cm_event copy = *ev;

		rdma_ack_cm_event(ev);
		if (getenv("MT_DEBUG")) fprintf(stderr, "rank %d: cm event %s status %d\n", f->cfg.self, rdma_event_str(copy.event), copy.status);
		handle_event(f, &copy);
	}
}

static void drain_cq(struct fabric *f)
{
	struct ibv_wc wc[16];
	int n;

	while (!f->failed && (n = ibv_poll_cq(f->cq, 16, wc)) > 0) {
		double t = now_s();

		for (int i = 0; i < n; i++) {
			struct conn *c;

			if (wc[i].wr_id >= (uint64_t)f->nconns) { fail(f, "completion for an unknown work request"); return; }
			c = f->conns[wc[i].wr_id];
			if (wc[i].status != IBV_WC_SUCCESS) {
				cm_events(f);
				if (f->failed) return;
				if (getenv("MT_DEBUG"))
					for (int j = 0; j < n; j++)
						fprintf(stderr, "wc[%d] conn=%llu peer=%d qp=%d status=%s vendor=0x%x inflight=%d\n", j,
							(unsigned long long)wc[j].wr_id, f->conns[wc[j].wr_id]->peer, f->conns[wc[j].wr_id]->qpi,
							ibv_wc_status_str(wc[j].status), wc[j].vendor_err, f->conns[wc[j].wr_id]->inflight);
				fail(f, "RDMA WRITE to rank %d (qp %d) failed: %s%s", c->peer, c->qpi, ibv_wc_status_str(wc[i].status),
				     wc[i].status == IBV_WC_RETRY_EXC_ERR || wc[i].status == IBV_WC_WR_FLUSH_ERR
				     ? " (the QP went to error: peer unreachable, or packets dropped; lossy fabrics need PFC/ECN for these patterns)" : "");
				return;
			}
			c->inflight--;
			if (c->mode == MODE_MICE) {
				if (c->ring_n > 0) {
					double us = (t - c->t_post[c->ring_head]) * 1e6;
					c->ring_head = (c->ring_head + 1) % (MT_WINDOW + 1);
					c->ring_n--;
					if (f->record) {
						if (f->nsamples < f->cfg.sample_cap) f->samples[f->nsamples++] = (float)us;
						else f->dropped++;
					}
				}
			} else if (c->mode == MODE_BULK) {
				pump_bulk(f, c);
				if (c->active && c->off == c->end && c->inflight == 0) { c->active = 0; c->t_done = t; }
			}
		}
	}
	if (n < 0 && !f->failed) fail(f, "ibv_poll_cq: %s", strerror(errno));
}

int fab_poll(struct fabric *f, struct pollfd *extra, int nextra, int timeout_ms, char *err, size_t errlen)
{
	struct pollfd p[3 + MT_MAX_RANKS + 1];
	int rc, ready = 0;

	if (nextra > MT_MAX_RANKS + 1) nextra = MT_MAX_RANKS + 1;
	cm_events(f);
	drain_cq(f);
	if (f->failed) goto out_fail;
	p[0] = (struct pollfd){ f->ec->fd, POLLIN, 0 };
	p[1] = (struct pollfd){ f->cc->fd, POLLIN, 0 };
	p[2] = (struct pollfd){ f->ctx->async_fd, POLLIN, 0 };
	for (int i = 0; i < nextra; i++) p[3 + i] = extra[i];
	rc = poll(p, (nfds_t)(3 + nextra), timeout_ms);
	if (rc < 0 && errno != EINTR) { fail(f, "poll: %s", strerror(errno)); goto out_fail; }
	for (int i = 0; i < nextra; i++) { extra[i].revents = rc > 0 ? p[3 + i].revents : 0; if (extra[i].revents) ready++; }
	if (rc > 0 && (p[1].revents & POLLIN)) {
		struct ibv_cq *cq;
		void *ctx;

		while (ibv_get_cq_event(f->cc, &cq, &ctx) == 0) ibv_ack_cq_events(cq, 1);
		ibv_req_notify_cq(f->cq, 0);
	}
	if (rc > 0 && (p[2].revents & POLLIN)) {
		struct ibv_async_event ae;

		while (ibv_get_async_event(f->ctx, &ae) == 0) {
			enum ibv_event_type t = ae.event_type;

			ibv_ack_async_event(&ae);
			if (getenv("MT_DEBUG")) fprintf(stderr, "rank %d: async event %s\n", f->cfg.self, ibv_event_type_str(t));
			if (!f->finishing && t != IBV_EVENT_COMM_EST && t != IBV_EVENT_SQ_DRAINED)
				fail(f, "RDMA device event %s (the QP or CQ went to error)", ibv_event_type_str(t));
		}
	}
	cm_events(f);
	drain_cq(f);
	if (f->failed) goto out_fail;
	return ready;
out_fail:
	snprintf(err, errlen, "%s", f->err);
	return -1;
}

int fab_begin_bulk(struct fabric *f, int peer, uint64_t bytes, char *err, size_t errlen)
{
	for (int q = 0; q < f->cfg.qps; q++) {
		struct conn *c = f->out[peer][q];
		uint64_t lo = bytes / (uint64_t)f->cfg.qps * (uint64_t)q, hi = (q == f->cfg.qps - 1) ? bytes : bytes / (uint64_t)f->cfg.qps * (uint64_t)(q + 1);

		if (!c || !c->established) { snprintf(err, errlen, "no QP to rank %d", peer); return -1; }
		if (hi > c->rlen) { snprintf(err, errlen, "rank %d's buffer (%llu) is smaller than the %llu bytes to write", peer,
					     (unsigned long long)c->rlen, (unsigned long long)hi); return -1; }
		c->mode = MODE_BULK;
		c->off = lo; c->end = hi;
		c->active = hi > lo;
		c->t_done = 0;
		pump_bulk(f, c);
		if (f->failed) { snprintf(err, errlen, "%s", f->err); return -1; }
	}
	return 0;
}

int fab_bulk_done(struct fabric *f, int peer, double *t_done)
{
	double t = 0;

	for (int q = 0; q < f->cfg.qps; q++) {
		struct conn *c = f->out[peer][q];

		if (!c || c->active) return 0;
		if (c->t_done > t) t = c->t_done;
	}
	*t_done = t > 0 ? t : now_s();
	return 1;
}

int fab_mice_send(struct fabric *f, int peer)
{
	struct conn *c = f->out[peer][0];
	int slot;

	if (!c || !c->established || c->inflight >= MT_WINDOW) return 0;
	c->mode = MODE_MICE;
	slot = (c->ring_head + c->ring_n) % (MT_WINDOW + 1);
	c->t_post[slot] = now_s();
	if (post_write(f, c, MT_MICE_BYTES, 0)) return 0;
	c->ring_n++;
	return 1;
}

int fab_quiet(struct fabric *f)
{
	for (int i = 0; i < f->nconns; i++)
		if (f->conns[i]->inflight) return 0;
	return 1;
}

void fab_record(struct fabric *f, int on)
{
	f->record = on;
	if (on) { f->nsamples = 0; f->dropped = 0; }
}

const float *fab_samples(const struct fabric *f, uint32_t *n, uint32_t *dropped)
{
	*n = f->nsamples; *dropped = f->dropped;
	return f->samples;
}

void fab_finishing(struct fabric *f) { f->finishing = 1; }

void fab_close(struct fabric *f)
{
	if (!f) return;
	for (int i = 0; i < f->nconns; i++) {
		struct conn *c = f->conns[i];

		if (c->id) {
			if (c->established && !f->failed) rdma_disconnect(c->id);
			if (c->id->qp) rdma_destroy_qp(c->id);
			rdma_destroy_id(c->id);
		}
		free(c);
	}
	free(f->conns);
	if (f->mr) ibv_dereg_mr(f->mr);
	if (f->cq) ibv_destroy_cq(f->cq);
	if (f->cc) ibv_destroy_comp_channel(f->cc);
	if (f->pd) ibv_dealloc_pd(f->pd);
	if (f->listen) rdma_destroy_id(f->listen);
	if (f->ec) rdma_destroy_event_channel(f->ec);
	if (f->buf) munmap(f->buf, f->cfg.buflen);
	free(f->samples);
	free(f);
}
