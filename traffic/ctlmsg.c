/* SPDX-License-Identifier: Apache-2.0 */
#include "ctlmsg.h"

#include <math.h>
#include <stdlib.h>
#include <string.h>

static void p32(uint8_t *p, uint32_t v) { p[0] = v >> 24; p[1] = v >> 16; p[2] = v >> 8; p[3] = v; }
static void p64(uint8_t *p, uint64_t v) { p32(p, (uint32_t)(v >> 32)); p32(p + 4, (uint32_t)v); }
static uint32_t g32(const uint8_t *p) { return (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 8 | p[3]; }
static uint64_t g64(const uint8_t *p) { return (uint64_t)g32(p) << 32 | g32(p + 4); }
static void pdbl(uint8_t *p, double d) { uint64_t u; memcpy(&u, &d, 8); p64(p, u); }
static double gdbl(const uint8_t *p) { uint64_t u = g64(p); double d; memcpy(&d, &u, 8); return d; }
static void pflt(uint8_t *p, float f) { uint32_t u; memcpy(&u, &f, 4); p32(p, u); }
static float gflt(const uint8_t *p) { uint32_t u = g32(p); float f; memcpy(&f, &u, 4); return f; }

int ctl_hdr_encode(uint8_t out[CTL_HDR], uint32_t type, uint32_t len)
{
	if (type < 1 || type > CM__LAST || len > CTL_MAX_PAYLOAD) return -1;
	p32(out, CTL_MAGIC); p32(out + 4, type); p32(out + 8, len);
	return 0;
}

int ctl_hdr_decode(const uint8_t in[CTL_HDR], uint32_t *type, uint32_t *len)
{
	uint32_t t = g32(in + 4), l = g32(in + 8);

	if (g32(in) != CTL_MAGIC || t < 1 || t > CM__LAST || l > CTL_MAX_PAYLOAD) return -1;
	*type = t; *len = l;
	return 0;
}

int join_encode(const struct mt_join *j, uint8_t *buf, size_t cap)
{
	if (cap < JOIN_LEN) return -1;
	p32(buf, j->rank); p32(buf + 4, j->nranks); p32(buf + 8, j->pattern); p32(buf + 12, j->iters);
	p32(buf + 16, j->warmup); p32(buf + 20, j->qps); p32(buf + 24, j->tos); p32(buf + 28, j->interval_us);
	p32(buf + 32, j->mice_ms); p64(buf + 36, j->size); p64(buf + 44, j->cfg_hash);
	return JOIN_LEN;
}

int join_decode(const uint8_t *buf, size_t len, struct mt_join *j)
{
	if (len != JOIN_LEN) return -1;
	j->rank = g32(buf); j->nranks = g32(buf + 4); j->pattern = g32(buf + 8); j->iters = g32(buf + 12);
	j->warmup = g32(buf + 16); j->qps = g32(buf + 20); j->tos = g32(buf + 24); j->interval_us = g32(buf + 28);
	j->mice_ms = g32(buf + 32); j->size = g64(buf + 36); j->cfg_hash = g64(buf + 44);
	if (j->nranks < 2 || j->nranks > MT_MAX_RANKS || j->rank >= j->nranks || j->pattern >= PAT__COUNT) return -1;
	return 0;
}

int start_encode(const struct mt_start *s, uint8_t *buf, size_t cap)
{
	if (cap < START_LEN) return -1;
	p32(buf, s->step); p32(buf + 4, (uint32_t)s->iter);
	return START_LEN;
}

int start_decode(const uint8_t *buf, size_t len, uint32_t nsteps, int32_t min_iter, int32_t max_iter, struct mt_start *s)
{
	if (len != START_LEN) return -1;
	s->step = g32(buf); s->iter = (int32_t)g32(buf + 4);
	if (s->step >= nsteps || s->iter < min_iter || s->iter > max_iter) return -1;
	return 0;
}

/* result layout: rank u32, npeers u32, npeers * (peer u32, bytes u64, secs f64), nsamples u32, dropped u32, skipped u32, nsamples * f32 */
#define PEER_LEN 20

int result_encode(const struct mt_result *r, uint8_t *buf, size_t cap)
{
	size_t need, o = 0;

	if (r->npeers > MT_MAX_RANKS || r->nsamples > CTL_MAX_SAMPLES || (r->nsamples && !r->samples)) return -1;
	need = 8 + (size_t)r->npeers * PEER_LEN + 12 + (size_t)r->nsamples * 4;
	if (need > cap || need > CTL_MAX_PAYLOAD) return -1;
	p32(buf, r->rank); p32(buf + 4, r->npeers); o = 8;
	for (uint32_t i = 0; i < r->npeers; i++, o += PEER_LEN) {
		p32(buf + o, r->peers[i].peer); p64(buf + o + 4, r->peers[i].bytes); pdbl(buf + o + 12, r->peers[i].secs);
	}
	p32(buf + o, r->nsamples); p32(buf + o + 4, r->dropped); p32(buf + o + 8, r->skipped); o += 12;
	for (uint32_t i = 0; i < r->nsamples; i++, o += 4) pflt(buf + o, r->samples[i]);
	return (int)o;
}

int result_decode(const uint8_t *buf, size_t len, uint32_t nranks, struct mt_result *r)
{
	size_t o;

	memset(r, 0, sizeof(*r));
	if (len < 20 || len > CTL_MAX_PAYLOAD) return -1;
	r->rank = g32(buf); r->npeers = g32(buf + 4);
	if (r->rank >= nranks || r->npeers > MT_MAX_RANKS || r->npeers > nranks) return -1;
	if (len < 8 + (size_t)r->npeers * PEER_LEN + 12) return -1;
	o = 8;
	for (uint32_t i = 0; i < r->npeers; i++, o += PEER_LEN) {
		r->peers[i].peer = g32(buf + o); r->peers[i].bytes = g64(buf + o + 4); r->peers[i].secs = gdbl(buf + o + 12);
		if (r->peers[i].peer >= nranks || r->peers[i].peer == r->rank) return -1;
		if (!isfinite(r->peers[i].secs) || r->peers[i].secs < 0) return -1;
	}
	r->nsamples = g32(buf + o); r->dropped = g32(buf + o + 4); r->skipped = g32(buf + o + 8); o += 12;
	if (r->nsamples > CTL_MAX_SAMPLES || len - o != (size_t)r->nsamples * 4) return -1;
	if (r->nsamples) {
		r->samples = malloc((size_t)r->nsamples * sizeof(float));
		if (!r->samples) return -1;
		for (uint32_t i = 0; i < r->nsamples; i++, o += 4) {
			r->samples[i] = gflt(buf + o);
			if (!isfinite(r->samples[i]) || r->samples[i] < 0) { result_free(r); return -1; }
		}
	}
	return 0;
}

void result_free(struct mt_result *r) { free(r->samples); r->samples = NULL; r->nsamples = 0; }

uint64_t cfg_hash(const char hosts[][16], int n, int port, int step_timeout_s, int ack_timeout)
{
	uint64_t h = 1469598103934665603ULL;
	uint8_t w[16];

	for (int i = 0; i < n; i++) {
		for (const char *p = hosts[i]; *p; p++) h = (h ^ (uint8_t)*p) * 1099511628211ULL;
		h = (h ^ 0xff) * 1099511628211ULL;
	}
	p32(w, (uint32_t)n); p32(w + 4, (uint32_t)port); p32(w + 8, (uint32_t)step_timeout_s); p32(w + 12, (uint32_t)ack_timeout);
	for (int i = 0; i < 16; i++) h = (h ^ w[i]) * 1099511628211ULL;
	return h;
}

int text_encode(const char *s, uint8_t *buf, size_t cap)
{
	size_t l = strlen(s);

	if (l > CTL_MAX_TEXT) l = CTL_MAX_TEXT;
	if (l > cap) l = cap;
	memcpy(buf, s, l);
	return (int)l;
}

void text_decode(const uint8_t *buf, size_t len, char *out, size_t outlen)
{
	size_t n = len < CTL_MAX_TEXT ? len : CTL_MAX_TEXT;

	if (outlen == 0) return;
	if (n > outlen - 1) n = outlen - 1;
	for (size_t i = 0; i < n; i++) out[i] = (buf[i] >= 0x20 && buf[i] < 0x7f) ? (char)buf[i] : '?';
	out[n] = 0;
}
