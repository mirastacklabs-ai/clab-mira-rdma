/* SPDX-License-Identifier: Apache-2.0 */
#define _GNU_SOURCE
#include "ctrl.h"

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

#include "ctlmsg.h"

double now_s(void)
{
	struct timespec ts;

	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (double)ts.tv_sec + (double)ts.tv_nsec * 1e-9;
}

static int fill(struct sockaddr_in *sa, const char *ip, int port)
{
	memset(sa, 0, sizeof(*sa));
	sa->sin_family = AF_INET;
	sa->sin_port = htons((uint16_t)port);
	return inet_pton(AF_INET, ip, &sa->sin_addr) == 1 ? 0 : -1;
}

static void tune(int fd)
{
	int one = 1;
	struct timeval tv = { 10, 0 };

	setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &one, sizeof(one));
	setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
	setsockopt(fd, SOL_SOCKET, SO_KEEPALIVE, &one, sizeof(one));
}

int ctrl_listen(const char *ip, int port, char *err, int errlen)
{
	struct sockaddr_in sa;
	int one = 1, fd;

	if (fill(&sa, ip, port)) { snprintf(err, (size_t)errlen, "bad address %s", ip); return -1; }
	fd = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0);   /* poll() can report a connection that is gone by accept() */
	if (fd < 0) { snprintf(err, (size_t)errlen, "socket: %s", strerror(errno)); return -1; }
	setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
	if (bind(fd, (struct sockaddr *)&sa, sizeof(sa)) || listen(fd, 128)) {
		snprintf(err, (size_t)errlen, "control listen on %s:%d: %s", ip, port, strerror(errno));
		close(fd);
		return -1;
	}
	return fd;
}

int ctrl_accept(int lfd, char *err, int errlen)
{
	int fd = accept4(lfd, NULL, NULL, SOCK_CLOEXEC);

	if (fd < 0) { snprintf(err, (size_t)errlen, "accept: %s", strerror(errno)); return -1; }
	tune(fd);
	return fd;
}

int ctrl_peer_ip(int fd, char out[16])
{
	struct sockaddr_in sa;
	socklen_t l = sizeof(sa);

	if (getpeername(fd, (struct sockaddr *)&sa, &l) || sa.sin_family != AF_INET) return -1;
	return inet_ntop(AF_INET, &sa.sin_addr, out, 16) ? 0 : -1;
}

int ctrl_connect(const char *src_ip, const char *dst_ip, int port, int timeout_ms, char *err, int errlen)
{
	double end = now_s() + timeout_ms / 1000.0;
	struct sockaddr_in src, dst;
	int last = 0;

	if (fill(&src, src_ip, 0) || fill(&dst, dst_ip, port)) { snprintf(err, (size_t)errlen, "bad address"); return -1; }
	for (;;) {
		int fd = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);

		if (fd < 0) { snprintf(err, (size_t)errlen, "socket: %s", strerror(errno)); return -1; }
		if (bind(fd, (struct sockaddr *)&src, sizeof(src)) == 0) {
			struct pollfd p = { fd, POLLOUT, 0 };
			int fl = fcntl(fd, F_GETFL);
			int rc;

			fcntl(fd, F_SETFL, fl | O_NONBLOCK);
			rc = connect(fd, (struct sockaddr *)&dst, sizeof(dst));
			if (rc != 0 && errno == EINPROGRESS) {
				int ms = (int)((end - now_s()) * 1000);
				if (ms > 2000) ms = 2000;
				if (ms < 0) ms = 0;
				if (poll(&p, 1, ms) == 1) {
					socklen_t l = sizeof(last);
					getsockopt(fd, SOL_SOCKET, SO_ERROR, &last, &l);
					rc = last ? -1 : 0;
				} else { rc = -1; last = ETIMEDOUT; }
			} else if (rc) last = errno;
			if (rc == 0) { fcntl(fd, F_SETFL, fl); tune(fd); return fd; }
		} else last = errno;
		close(fd);
		if (now_s() >= end) {
			snprintf(err, (size_t)errlen, "cannot reach the coordinator (rank 0) at %s:%d within %d s: %s",
				 dst_ip, port, timeout_ms / 1000, strerror(last));
			return -1;
		}
		usleep(200000);
	}
}

static int send_flags(int fd, uint32_t type, const void *payload, uint32_t len, int flags)
{
	uint8_t hdr[CTL_HDR];
	const uint8_t *p;
	size_t left;

	if (ctl_hdr_encode(hdr, type, len)) return CTRL_IOERR;
	/* one buffer, one send: small messages go out atomically */
	{
		uint8_t *m = malloc(CTL_HDR + (size_t)len);

		if (!m) return CTRL_IOERR;
		memcpy(m, hdr, CTL_HDR);
		if (len) memcpy(m + CTL_HDR, payload, len);
		p = m; left = CTL_HDR + (size_t)len;
		while (left) {
			ssize_t n = send(fd, p, left, MSG_NOSIGNAL | flags);
			if (n < 0 && errno == EINTR) continue;
			if (n <= 0) { free(m); return CTRL_IOERR; }
			p += n; left -= (size_t)n;
		}
		free(m);
	}
	return CTRL_OK;
}

int ctrl_send(int fd, uint32_t type, const void *payload, uint32_t len) { return send_flags(fd, type, payload, len, 0); }

/* Best effort, never blocks: used on the way out of a failed job, when a stuck peer must not delay the exit. */
int ctrl_send_nowait(int fd, uint32_t type, const void *payload, uint32_t len) { return send_flags(fd, type, payload, len, MSG_DONTWAIT); }

static int read_full(int fd, uint8_t *buf, size_t n, double end, int first)
{
	size_t got = 0;

	while (got < n) {
		struct pollfd p = { fd, POLLIN, 0 };
		int ms = (int)((end - now_s()) * 1000) + 1;
		ssize_t r;

		if (ms < 0) ms = 0;
		r = poll(&p, 1, ms);
		if (r < 0 && errno == EINTR) continue;
		if (r < 0) return CTRL_IOERR;
		if (r == 0) return CTRL_TIMEOUT;
		r = recv(fd, buf + got, n - got, 0);
		if (r < 0 && (errno == EINTR || errno == EAGAIN)) continue;
		if (r < 0) return CTRL_EOF; /* reset: the peer is gone */
		if (r == 0) return CTRL_EOF;
		got += (size_t)r;
		(void)first;
	}
	return CTRL_OK;
}

int ctrl_recv(int fd, uint32_t *type, uint8_t **payload, uint32_t *len, int timeout_ms)
{
	uint8_t hdr[CTL_HDR];
	double end = now_s() + timeout_ms / 1000.0;
	int rc;

	*payload = NULL; *len = 0;
	rc = read_full(fd, hdr, CTL_HDR, end, 1);
	if (rc) return rc;
	if (ctl_hdr_decode(hdr, type, len)) return CTRL_PROTO;
	if (*len) {
		*payload = malloc(*len);
		if (!*payload) return CTRL_IOERR;
		/* the rest of a started message gets at least 5 s whatever the caller's deadline */
		if (end < now_s() + 5) end = now_s() + 5;
		rc = read_full(fd, *payload, *len, end, 0);
		if (rc) { free(*payload); *payload = NULL; return rc; }
	}
	return CTRL_OK;
}

const char *ctrl_strerror(int rc)
{
	switch (rc) {
	case CTRL_OK: return "ok";
	case CTRL_EOF: return "connection closed (peer exited or crashed)";
	case CTRL_TIMEOUT: return "timed out";
	case CTRL_PROTO: return "protocol error (bad header)";
	default: return "i/o error";
	}
}
