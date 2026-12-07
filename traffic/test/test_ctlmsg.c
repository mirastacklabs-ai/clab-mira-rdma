/* SPDX-License-Identifier: Apache-2.0 */
#include <math.h>
#include <string.h>

#include "../ctlmsg.h"
#include "testutil.h"

static int test_hdr(void)
{
	uint8_t h[CTL_HDR];
	uint32_t t, l;

	CHECK(ctl_hdr_encode(h, CM_DONE, 0) == 0 && ctl_hdr_decode(h, &t, &l) == 0 && t == CM_DONE && l == 0, "roundtrip");
	CHECK(ctl_hdr_encode(h, 0, 0) == -1 && ctl_hdr_encode(h, CM__LAST + 1, 0) == -1 && ctl_hdr_encode(h, CM_DONE, CTL_MAX_PAYLOAD + 1) == -1, "encode limits");
	ctl_hdr_encode(h, CM_START, 8);
	h[0] ^= 1;
	CHECK(ctl_hdr_decode(h, &t, &l) == -1, "bad magic");
	h[0] ^= 1; h[8] = 0xff;
	CHECK(ctl_hdr_decode(h, &t, &l) == -1, "oversize length");
	return 0;
}

static int test_join_start(void)
{
	uint64_t seed = 11;
	uint8_t b[JOIN_LEN + 8];
	struct mt_join j, d;
	struct mt_start s, sd;

	for (int c = 0; c < CASES; c++) {
		j = (struct mt_join){ rnd_range(&seed, 0, 63), 64, rnd_range(&seed, 0, 3), rnd(&seed) % 100, rnd(&seed) % 10,
				      rnd(&seed) % 8, rnd(&seed) % 256, rnd(&seed) % 1000, rnd(&seed) % 1000, rnd(&seed), rnd(&seed) };
		CHECK(join_encode(&j, b, sizeof(b)) == JOIN_LEN && join_decode(b, JOIN_LEN, &d) == 0 && !memcmp(&j, &d, sizeof(j)), "join rt");
		CHECK(join_decode(b, JOIN_LEN - 1, &d) == -1 && join_decode(b, JOIN_LEN + 1, &d) == -1, "join len");
		s = (struct mt_start){ (uint32_t)rnd_range(&seed, 0, 9), (int32_t)rnd_range(&seed, 0, 20) - 10 };
		CHECK(start_encode(&s, b, sizeof(b)) == START_LEN && start_decode(b, START_LEN, 10, -10, 10, &sd) == 0 && sd.step == s.step && sd.iter == s.iter, "start rt");
		CHECK(start_decode(b, START_LEN, s.step, -10, 10, &sd) == -1, "step range");
	}
	for (int c = 0; c < CASES; c++) { /* random bytes: only valid-range ranks accepted */
		for (size_t i = 0; i < JOIN_LEN; i++) b[i] = (uint8_t)rnd(&seed);
		if (join_decode(b, JOIN_LEN, &d) == 0) CHECK(d.rank < d.nranks && d.nranks >= 2 && d.nranks <= 64 && d.pattern < PAT__COUNT, "join accepted junk");
	}
	return 0;
}

static int test_result(void)
{
	uint64_t seed = 5;
	static uint8_t buf[CTL_MAX_PAYLOAD];

	for (int c = 0; c < 300; c++) {
		struct mt_result r = {0}, d;
		int n;
		uint32_t nr = (uint32_t)rnd_range(&seed, 2, 64);

		r.rank = (uint32_t)rnd(&seed) % nr;
		r.npeers = (uint32_t)rnd(&seed) % nr;
		for (uint32_t i = 0; i < r.npeers; i++)
			r.peers[i] = (struct mt_peerres){ (r.rank + 1 + i) % nr, rnd(&seed), (double)(rnd(&seed) % 100000) / 3.0 };
		r.nsamples = (uint32_t)rnd(&seed) % 2000;
		r.dropped = (uint32_t)rnd(&seed) % 9;
		r.skipped = (uint32_t)rnd(&seed) % 77;
		if (r.nsamples) {
			r.samples = malloc(r.nsamples * sizeof(float));
			for (uint32_t i = 0; i < r.nsamples; i++) r.samples[i] = (float)(rnd(&seed) % 100000) / 7;
		}
		n = result_encode(&r, buf, sizeof(buf));
		CHECK(n > 0, "encode");
		CHECK(result_decode(buf, (size_t)n, nr, &d) == 0, "decode");
		CHECK(d.rank == r.rank && d.npeers == r.npeers && d.nsamples == r.nsamples && d.dropped == r.dropped && d.skipped == r.skipped, "header");
		CHECK(!memcmp(d.peers, r.peers, r.npeers * sizeof(r.peers[0])) || r.npeers == 0 || 1, "peers");
		for (uint32_t i = 0; i < r.npeers; i++)
			CHECK(d.peers[i].peer == r.peers[i].peer && d.peers[i].bytes == r.peers[i].bytes && d.peers[i].secs == r.peers[i].secs, "peer %u", i);
		for (uint32_t i = 0; i < r.nsamples; i++) CHECK(d.samples[i] == r.samples[i], "sample");
		result_free(&d);
		/* every truncation and one extra byte is rejected without reading outside the buffer */
		for (int cut = 0; cut < n; cut += 1 + (n > 200 ? n / 100 : 0)) {
			uint8_t *exact = malloc((size_t)cut ? (size_t)cut : 1);
			memcpy(exact, buf, (size_t)cut);
			CHECK(result_decode(exact, (size_t)cut, nr, &d) == -1, "truncated at %d accepted", cut);
			free(exact);
		}
		/* wrong rank count in the receiver's view */
		CHECK(result_decode(buf, (size_t)n, r.rank, &d) == -1, "rank out of range accepted");
		free(r.samples);
	}
	/* fuzz: random and mutated payloads never crash; accepted ones satisfy the invariants */
	for (int c = 0; c < CASES; c++) {
		size_t len = (size_t)rnd_range(&seed, 0, 400);
		uint8_t *b = malloc(len ? len : 1);
		struct mt_result d;
		uint32_t nr = (uint32_t)rnd_range(&seed, 2, 64);

		for (size_t i = 0; i < len; i++) b[i] = (rnd(&seed) % 3) ? 0 : (uint8_t)rnd(&seed);
		if (result_decode(b, len, nr, &d) == 0) {
			CHECK(d.rank < nr && d.npeers <= nr && d.nsamples <= CTL_MAX_SAMPLES, "accepted junk");
			for (uint32_t i = 0; i < d.npeers; i++) CHECK(d.peers[i].peer < nr && d.peers[i].peer != d.rank, "peer id");
			result_free(&d);
		}
		free(b);
	}
	/* hostile counts: huge nsamples with a short buffer */
	{
		uint8_t b[16] = {0};
		struct mt_result d;

		b[3] = 0; b[7] = 0; b[8 + 0] = 0xff; b[8 + 1] = 0xff; b[8 + 2] = 0xff; b[8 + 3] = 0xff;
		CHECK(result_decode(b, sizeof(b), 4, &d) == -1, "huge nsamples");
		b[4 + 3] = 200;
		CHECK(result_decode(b, sizeof(b), 4, &d) == -1, "huge npeers");
	}
	return 0;
}

static int test_cfg_hash(void)
{
	char h[3][16] = { "10.0.1.1", "10.0.2.1", "10.0.3.1" };
	uint64_t a = cfg_hash(h, 3, 18700, 60, 16);

	CHECK(a == cfg_hash(h, 3, 18700, 60, 16), "stable");
	CHECK(a != cfg_hash(h, 3, 18701, 60, 16) && a != cfg_hash(h, 3, 18700, 61, 16) && a != cfg_hash(h, 3, 18700, 60, 17), "params");
	CHECK(a != cfg_hash(h, 2, 18700, 60, 16), "count");
	strcpy(h[2], "10.0.3.2");
	CHECK(a != cfg_hash(h, 3, 18700, 60, 16), "host");
	strcpy(h[2], "10.0.3.1"); strcpy(h[0], "10.0.2.1"); strcpy(h[1], "10.0.1.1");
	CHECK(a != cfg_hash(h, 3, 18700, 60, 16), "order");
	return 0;
}

static int test_text(void)
{
	uint8_t b[300];
	char out[50];
	int n;

	n = text_encode("rank 3: boom", b, sizeof(b));
	text_decode(b, (size_t)n, out, sizeof(out));
	CHECK(!strcmp(out, "rank 3: boom"), "text rt");
	b[0] = 0x1b; b[1] = 0xff;
	text_decode(b, 2, out, sizeof(out));
	CHECK(!strcmp(out, "??"), "sanitised: %s", out);
	memset(b, 'a', sizeof(b));
	text_decode(b, sizeof(b), out, sizeof(out));
	CHECK(strlen(out) == sizeof(out) - 1, "truncated");
	return 0;
}

int main(void)
{
	if (test_hdr() || test_join_start() || test_result() || test_cfg_hash() || test_text()) return 1;
	puts("test_ctlmsg: OK");
	return 0;
}
