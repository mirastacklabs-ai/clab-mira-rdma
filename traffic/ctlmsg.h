/* SPDX-License-Identifier: Apache-2.0 */
/* Control-socket wire format (big endian). Everything decoded here is untrusted input: every length, rank id and
 * count is validated, decoders never read past the buffer. Pure code. */
#ifndef MT_CTLMSG_H
#define MT_CTLMSG_H

#include <stddef.h>
#include <stdint.h>

#include "sched.h"

#define CTL_MAGIC 0x4d545246u /* "MTRF" */
#define CTL_HDR 12
#define CTL_MAX_PAYLOAD (1u << 20)
#define CTL_MAX_SAMPLES 100000u
#define CTL_MAX_TEXT 200

enum {
	CM_JOIN = 1, CM_JOIN_OK, CM_LISTENING, CM_CONNECT, CM_READY, CM_START, CM_DONE, CM_END, CM_FIN,
	CM_RESULT, CM_FINISH, CM_ABORT, CM_COLLECT, CM__LAST = CM_COLLECT
};

int ctl_hdr_encode(uint8_t out[CTL_HDR], uint32_t type, uint32_t len);
int ctl_hdr_decode(const uint8_t in[CTL_HDR], uint32_t *type, uint32_t *len); /* 0 ok, -1 bad magic/type/len */

struct mt_join {
	uint32_t rank, nranks, pattern, iters, warmup, qps, tos, interval_us, mice_ms;
	uint64_t size;
	uint64_t cfg_hash;   /* cfg_hash(): host list, port, step timeout, ack timeout */
};
#define JOIN_LEN (9 * 4 + 8 + 8)
int join_encode(const struct mt_join *j, uint8_t *buf, size_t cap);          /* length or -1 */
int join_decode(const uint8_t *buf, size_t len, struct mt_join *j);          /* 0 or -1 */

struct mt_start { uint32_t step; int32_t iter; };
#define START_LEN 8
int start_encode(const struct mt_start *s, uint8_t *buf, size_t cap);
int start_decode(const uint8_t *buf, size_t len, uint32_t nsteps, int32_t min_iter, int32_t max_iter,
		 struct mt_start *s);                                           /* range checked */

struct mt_peerres { uint32_t peer; uint64_t bytes; double secs; };
struct mt_result {
	uint32_t rank;
	uint32_t npeers;
	struct mt_peerres peers[MT_MAX_RANKS];
	uint32_t nsamples, dropped, skipped;   /* skipped: mice not sent because the QP window was full */
	float *samples; /* malloc'd by result_decode; microseconds */
};
/* samples may be NULL when nsamples == 0 */
int result_encode(const struct mt_result *r, uint8_t *buf, size_t cap);        /* length or -1 */
int result_decode(const uint8_t *buf, size_t len, uint32_t nranks, struct mt_result *r); /* 0 or -1; caller frees samples */
void result_free(struct mt_result *r);

/* FNV-1a over everything the ranks must agree on besides the JOIN fields: ranks compare it at join time. */
uint64_t cfg_hash(const char hosts[][16], int n, int port, int step_timeout_s, int ack_timeout);

/* ABORT payload: plain text, truncated and sanitised to printable ASCII on decode. */
int text_encode(const char *s, uint8_t *buf, size_t cap);
void text_decode(const uint8_t *buf, size_t len, char *out, size_t outlen);

#endif
