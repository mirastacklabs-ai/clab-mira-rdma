/* SPDX-License-Identifier: Apache-2.0 */
/* TCP control channel: framed messages (ctlmsg.h) with deadlines, plus connect/listen helpers. */
#ifndef MT_CTRL_H
#define MT_CTRL_H

#include <stdint.h>

#define CTRL_OK 0
#define CTRL_EOF (-1)
#define CTRL_TIMEOUT (-2)
#define CTRL_PROTO (-3)
#define CTRL_IOERR (-4)

double now_s(void); /* CLOCK_MONOTONIC seconds */

int ctrl_listen(const char *ip, int port, char *err, int errlen);   /* fd or -1 */
int ctrl_accept(int lfd, char *err, int errlen);                    /* fd or -1 */
/* Retries until timeout_ms (the coordinator may not be up yet). fd or -1. */
int ctrl_connect(const char *src_ip, const char *dst_ip, int port, int timeout_ms, char *err, int errlen);
int ctrl_send(int fd, uint32_t type, const void *payload, uint32_t len);   /* CTRL_OK or CTRL_IOERR */
int ctrl_send_nowait(int fd, uint32_t type, const void *payload, uint32_t len);   /* MSG_DONTWAIT: may send nothing */
int ctrl_peer_ip(int fd, char out[16]);                              /* dotted IPv4 of the remote end; 0 or -1 */
/* Reads one whole message. *payload is malloc'd (NULL when len == 0); caller frees. */
int ctrl_recv(int fd, uint32_t *type, uint8_t **payload, uint32_t *len, int timeout_ms);
const char *ctrl_strerror(int rc);

#endif
