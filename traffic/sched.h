/* SPDX-License-Identifier: Apache-2.0 */
/* Pattern schedules: who sends how many bytes to whom in which step. Pure code: no sockets, no verbs. */
#ifndef MT_SCHED_H
#define MT_SCHED_H

#include <stddef.h>
#include <stdint.h>

#define MT_MAX_RANKS 64
#define MT_MICE_BYTES 4096

typedef enum { PAT_ALLREDUCE = 0, PAT_ALLTOALL, PAT_INCAST, PAT_MICE, PAT__COUNT } mt_pattern;
/* DRIVER: its completion ends the step. BACKGROUND: runs until the coordinator ends the step. IDLE: receives only. */
typedef enum { ROLE_IDLE = 0, ROLE_DRIVER, ROLE_BACKGROUND } mt_role;
typedef enum { SEND_BULK = 0, SEND_MICE } mt_sendkind;

struct mt_send {
	int peer;
	uint64_t bytes;     /* BULK: bytes for the whole step; MICE: bytes per message, repeated */
	mt_sendkind kind;
};

const char *pattern_name(mt_pattern p);
int pattern_parse(const char *s, mt_pattern *p);                  /* 0 ok, -1 unknown */
int sched_validate(mt_pattern p, int n, uint64_t size, char *err, size_t errlen); /* 0 ok, -1 + message */
int sched_steps(mt_pattern p, int n);                             /* steps per iteration */
int sched_sends(mt_pattern p, int n, int rank, int step, uint64_t size, struct mt_send out[MT_MAX_RANKS]);
mt_role sched_role(mt_pattern p, int n, int rank, int step);
uint64_t sched_max_xfer(mt_pattern p, int n, int src, int dst, uint64_t size); /* 0: the pair is never used */
uint64_t sched_total_bytes(mt_pattern p, int n, uint64_t size);   /* bulk bytes moved per iteration, all ranks */
uint64_t sched_chunk(uint64_t size, int n);                       /* allreduce / alltoall piece size */

#endif
