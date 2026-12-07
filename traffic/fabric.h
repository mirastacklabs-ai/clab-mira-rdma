/* SPDX-License-Identifier: Apache-2.0 */
/* Verbs / rdma-cm side: one device, one PD, one CQ with a completion channel, a persistent mesh of RC QPs (one
 * connection per directed pair and QP index; the sender is the active side) and RDMA WRITE posting. Single threaded:
 * everything advances inside fab_poll(). */
#ifndef MT_FABRIC_H
#define MT_FABRIC_H

#include <poll.h>
#include <stddef.h>
#include <stdint.h>

#include "sched.h"

#define MT_WINDOW 16               /* outstanding WRITEs per QP */
#define MT_MSG_BYTES (1u << 20)    /* one WRITE work request */

struct fab_cfg {
	int self, n, qps, tos, cm_port;
	char self_ip[16];
	char hosts[MT_MAX_RANKS][16];
	char dev[64];
	uint64_t buflen;               /* send source and write sink: the largest transfer in or out of this rank */
	unsigned char out_to[MT_MAX_RANKS];   /* this rank writes to rank i */
	unsigned char in_from[MT_MAX_RANKS];  /* rank i writes to this rank */
	uint32_t sample_cap;
};

struct fabric;

struct fabric *fab_open(const struct fab_cfg *cfg, char *err, size_t errlen);
int fab_start_connects(struct fabric *f, char *err, size_t errlen);     /* begins all active connections */
int fab_ready(struct fabric *f);                                        /* every expected QP is established */
/* Advances cm events and completions, waiting up to timeout_ms on the fabric and on `extra` (control sockets; their
 * revents are filled in). Returns the number of ready extra fds, or -1 with the reason in err (peer lost, WC error...). */
int fab_poll(struct fabric *f, struct pollfd *extra, int nextra, int timeout_ms, char *err, size_t errlen);

int fab_begin_bulk(struct fabric *f, int peer, uint64_t bytes, char *err, size_t errlen);
int fab_bulk_done(struct fabric *f, int peer, double *t_done);        /* 1 when every QP finished; time of the last completion */
int fab_mice_send(struct fabric *f, int peer);                        /* one 4 KB WRITE; 0 when the window is full */
int fab_quiet(struct fabric *f);                                      /* nothing in flight */

void fab_record(struct fabric *f, int on);                            /* mice samples are kept only while on */
const float *fab_samples(const struct fabric *f, uint32_t *n, uint32_t *dropped);
void fab_finishing(struct fabric *f);                                 /* disconnects are expected from now on */
void fab_close(struct fabric *f);

#endif
