/* SPDX-License-Identifier: Apache-2.0 */
/* mira-traffic: AI collective traffic patterns over RDMA WRITE for clab-mira-rdma labs (plan D76). One process per rank;
 * rank 0 coordinates over TCP, all ranks fail together (never hang). Data movement only: no reduction arithmetic. */
#include <errno.h>
#include <math.h>
#include <poll.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "cli.h"
#include "ctlmsg.h"
#include "ctrl.h"
#include "fabric.h"
#include "json.h"
#include "sched.h"
#include "stats.h"

#define VERSION "0.1.1"
#define EXIT_FAIL 1
#define EXIT_FABRIC 3          /* an error completion or fatal device event killed a QP */
#define QPF_PREFIX "QP failure: "

static struct mt_opts o;
static struct fabric *fab;
static int xfd[MT_MAX_RANKS];          /* rank 0: [0] listen socket, [r] rank r. Others: [0] socket to rank 0 */
static int nranks, myrank, nsteps;

/* rank 0 bookkeeping */
static unsigned char joined[MT_MAX_RANKS], listening[MT_MAX_RANKS], ready[MT_MAX_RANKS], done[MT_MAX_RANKS],
		     fin[MT_MAX_RANKS], have_result[MT_MAX_RANKS];
static struct mt_result results[MT_MAX_RANKS];

/* per-rank measurements (timed iterations only) */
static uint64_t peer_bytes[MT_MAX_RANKS];
static double peer_secs[MT_MAX_RANKS];

static void write_failure(const struct fab_failure *fl, const char *msg, int reporter);

/* Print, tell the other side (never blocking: a stuck peer must not delay the exit), exit. */
static void die(int code, const char *msg)
{
	uint8_t t[CTL_MAX_TEXT];
	int n = text_encode(msg, t, sizeof(t));

	fprintf(stderr, "mira-traffic: rank %d: ERROR: %s\n", myrank, msg);
	fflush(stderr);
	if (myrank == 0) {
		for (int r = 1; r < nranks; r++)
			if (xfd[r] >= 0) ctrl_send_nowait(xfd[r], CM_ABORT, t, (uint32_t)n);
	} else if (xfd[0] >= 0) {
		ctrl_send_nowait(xfd[0], CM_ABORT, t, (uint32_t)n);
	}
	_exit(code);
}

static void fatal(const char *fmt, ...) __attribute__((noreturn, format(printf, 1, 2)));
static void fatal(const char *fmt, ...)
{
	char msg[400];
	va_list ap;

	va_start(ap, fmt);
	vsnprintf(msg, sizeof(msg), fmt, ap);
	va_end(ap);
	die(EXIT_FAIL, msg);
	_exit(EXIT_FAIL);
}

static void qp_failure(const struct fab_failure *fl) __attribute__((noreturn));
static void qp_failure(const struct fab_failure *fl)
{
	char msg[900];

	snprintf(msg, sizeof(msg), QPF_PREFIX "%s", fl->msg);
	write_failure(fl, fl->msg, myrank);
	die(EXIT_FABRIC, msg);
	_exit(EXIT_FABRIC);
}

static void remote_abort(int from, const uint8_t *p, uint32_t len)
{
	char t[CTL_MAX_TEXT + 1];

	text_decode(p, len, t, sizeof(t));
	if (!strncmp(t, QPF_PREFIX, strlen(QPF_PREFIX))) {   /* a QP died on another rank: same exit code, record the message */
		char msg[400];

		write_failure(NULL, t + strlen(QPF_PREFIX), from);
		snprintf(msg, sizeof(msg), "job aborted by rank %d: %s", from, t);
		die(EXIT_FABRIC, msg);
	}
	fatal("job aborted by rank %d: %s", from, t);
}

/* One service round: advances the fabric and reports which control sockets are readable (rev[r]). */
static int pump(int timeout_ms, short rev[MT_MAX_RANKS])
{
	struct pollfd p[MT_MAX_RANKS];
	int map[MT_MAX_RANKS], k = 0;
	char err[200];
	int rc;

	for (int r = 0; r < nranks; r++) {
		rev[r] = 0;
		if (xfd[r] >= 0) { p[k] = (struct pollfd){ xfd[r], POLLIN, 0 }; map[k++] = r; }
	}
	rc = fab_poll(fab, p, k, timeout_ms, err, sizeof(err));
	if (rc < 0) {
		const struct fab_failure *fl = fab_failure(fab);

		if (fl) qp_failure(fl);
		fatal("%s", err);
	}
	for (int i = 0; i < k; i++) rev[map[i]] = p[i].revents;
	return rc;
}

static void recv_from(int r, uint32_t *type, uint8_t **pl, uint32_t *len)
{
	int rc = ctrl_recv(xfd[r], type, pl, len, 5000);

	if (rc == CTRL_EOF) fatal("lost the control connection to rank %d: %s", r, ctrl_strerror(rc));
	if (rc) fatal("control connection to rank %d: %s", r, ctrl_strerror(rc));
	if (*type == CM_ABORT) remote_abort(r, *pl, *len);
}

/* rank 0: handle whatever arrives from the other ranks */
static void r0_service(int timeout_ms)
{
	short rev[MT_MAX_RANKS];

	pump(timeout_ms, rev);
	for (int r = 1; r < nranks; r++) {
		uint32_t type, len;
		uint8_t *pl;

		if (!rev[r]) continue;
		recv_from(r, &type, &pl, &len);
		switch (type) {
		case CM_LISTENING: listening[r] = 1; break;
		case CM_READY: ready[r] = 1; break;
		case CM_DONE: done[r] = 1; break;
		case CM_FIN: fin[r] = 1; break;
		case CM_RESULT:
			if (have_result[r] || result_decode(pl, len, (uint32_t)nranks, &results[r]) || results[r].rank != (uint32_t)r)
				fatal("rank %d sent a malformed result", r);
			have_result[r] = 1;
			break;
		default: fatal("protocol error: unexpected message type %u from rank %d", type, r);
		}
		free(pl);
	}
}

/* ranks > 0: wait for one message from rank 0 (while serving the fabric) */
static uint32_t rk_wait(uint8_t **pl, uint32_t *len, double deadline, const char *what)
{
	for (;;) {
		short rev[MT_MAX_RANKS];
		uint32_t type;

		pump(100, rev);
		if (rev[0]) {
			recv_from(0, &type, pl, len);
			return type;
		}
		if (now_s() > deadline) fatal("timed out waiting for %s from rank 0", what);
	}
}

static void rk_service(int timeout_ms)
{
	short rev[MT_MAX_RANKS];

	pump(timeout_ms, rev);
	if (rev[0]) {
		uint32_t type, len;
		uint8_t *pl;

		recv_from(0, &type, &pl, &len);
		fatal("protocol error: unexpected message type %u from rank 0", type);
	}
}

static void service(int timeout_ms)
{
	if (myrank == 0) r0_service(timeout_ms); else rk_service(timeout_ms);
}

static void bcast(uint32_t type, const void *p, uint32_t len, const unsigned char *only)
{
	for (int r = 1; r < nranks; r++)
		if ((!only || only[r]) && ctrl_send(xfd[r], type, p, len)) fatal("lost the control connection to rank %d", r);
}

static void list_missing(char *out, size_t n, const unsigned char *flags, const unsigned char *need)
{
	size_t o_ = 0;

	out[0] = 0;
	for (int r = 1; r < nranks && o_ + 8 < n; r++)
		if ((!need || need[r]) && !flags[r]) o_ += (size_t)snprintf(out + o_, n - o_, "%s%d", o_ ? "," : "", r);
}

/* ---- the job ---- */

static void drive(int step, int it, const struct mt_send *s, int k, double deadline)
{
	double t0 = now_s(), td[MT_MAX_RANKS] = {0}, hold = 0;
	char err[200];

	for (int i = 0; i < k; i++) {
		if (s[i].kind != SEND_BULK) continue;
		if (s[i].bytes == 0) hold = o.mice_ms / 1000.0; /* mice without an elephant: just let the mice run */
		else if (fab_begin_bulk(fab, s[i].peer, s[i].bytes, err, sizeof(err))) fatal("%s", err);
	}
	for (;;) {
		int pending = 0;

		for (int i = 0; i < k; i++)
			if (s[i].kind == SEND_BULK && s[i].bytes && !fab_bulk_done(fab, s[i].peer, &td[i])) pending = 1;
		if (!pending && now_s() >= t0 + hold) break;
		if (now_s() > deadline) fatal("step %d timed out after %d s: a peer is stalled or the fabric is dropping traffic", step, o.step_timeout_s);
		service(pending ? 50 : 5);
	}
	if (it >= 0)
		for (int i = 0; i < k; i++)
			if (s[i].kind == SEND_BULK && s[i].bytes) { peer_bytes[s[i].peer] += s[i].bytes; peer_secs[s[i].peer] += td[i] - t0; }
}

static void background(int step, const struct mt_send *s, double deadline)
{
	double next = now_s(), interval = o.interval_us / 1e6;

	(void)step;
	for (;;) {
		short rev[MT_MAX_RANKS];
		double w = next - now_s();

		pump(w > 0 ? (int)(w * 1000) : 0, rev);
		if (rev[0]) {
			uint32_t type, len;
			uint8_t *pl;

			recv_from(0, &type, &pl, &len);
			free(pl);
			if (type == CM_END) break;
			fatal("protocol error: unexpected message type %u from rank 0 during a step", type);
		}
		if (now_s() >= next) {
			fab_mice_send(fab, s[0].peer);
			next += interval;
			if (next < now_s()) next = now_s() + interval;
		}
		if (now_s() > deadline) fatal("mice step timed out: rank 0 never ended the step");
	}
	deadline = now_s() + 10;
	while (!fab_quiet(fab)) {
		service(20);
		if (now_s() > deadline) fatal("mice writes did not drain");
	}
}

static void run_step(int it, int step, double *step_time)
{
	static int recording;
	struct mt_send s[MT_MAX_RANKS];
	unsigned char drivers[MT_MAX_RANKS] = {0}, bgs[MT_MAX_RANKS] = {0};
	int k = sched_sends(o.pattern, nranks, myrank, step, o.size, s);
	mt_role role = sched_role(o.pattern, nranks, myrank, step);
	double t0 = now_s(), deadline = t0 + o.step_timeout_s;
	char miss[160];

	if ((it >= 0) != recording) { recording = it >= 0; fab_record(fab, recording); }
	if (myrank == 0) {
		struct mt_start st = { (uint32_t)step, it };
		uint8_t b[START_LEN];
		int nbg = 0;

		memset(done, 0, sizeof(done)); memset(fin, 0, sizeof(fin));
		for (int r = 1; r < nranks; r++) {
			mt_role rr = sched_role(o.pattern, nranks, r, step);
			drivers[r] = rr == ROLE_DRIVER; bgs[r] = rr == ROLE_BACKGROUND; nbg += bgs[r];
		}
		start_encode(&st, b, sizeof(b));
		t0 = now_s();
		bcast(CM_START, b, START_LEN, NULL);
		if (role == ROLE_DRIVER) drive(step, it, s, k, deadline);
		for (;;) {
			int all = 1;

			for (int r = 1; r < nranks; r++) if (drivers[r] && !done[r]) all = 0;
			if (all) break;
			if (now_s() > deadline) {
				list_missing(miss, sizeof(miss), done, drivers);
				fatal("step %d timed out after %d s waiting for rank(s) %s", step, o.step_timeout_s, miss);
			}
			r0_service(100);
		}
		*step_time = now_s() - t0;
		if (nbg) {
			bcast(CM_END, NULL, 0, bgs);
			for (;;) {
				int all = 1;

				for (int r = 1; r < nranks; r++) if (bgs[r] && !fin[r]) all = 0;
				if (all) break;
				if (now_s() > deadline + 10) {
					list_missing(miss, sizeof(miss), fin, bgs);
					fatal("step %d: rank(s) %s did not stop their mice", step, miss);
				}
				r0_service(100);
			}
		}
	} else {
		if (role == ROLE_DRIVER) {
			drive(step, it, s, k, deadline);
			if (ctrl_send(xfd[0], CM_DONE, NULL, 0)) fatal("lost the control connection to rank 0");
		} else if (role == ROLE_BACKGROUND) {
			background(step, s, deadline);
			if (ctrl_send(xfd[0], CM_FIN, NULL, 0)) fatal("lost the control connection to rank 0");
		}
	}
}

/* ---- results ---- */

static void build_local_result(struct mt_result *r)
{
	const float *sm;
	uint32_t n, dropped;

	memset(r, 0, sizeof(*r));
	r->rank = (uint32_t)myrank;
	for (int p = 0; p < nranks; p++)
		if (peer_bytes[p]) r->peers[r->npeers++] = (struct mt_peerres){ (uint32_t)p, peer_bytes[p], peer_secs[p] };
	sm = fab_samples(fab, &n, &dropped);
	r->nsamples = n; r->dropped = dropped; r->skipped = fab_skipped(fab);
	r->samples = (float *)sm;
}

static void json_peers(struct mt_json *j, const struct mt_result *r)
{
	json_arr_begin(j, "peers");
	for (uint32_t i = 0; i < r->npeers; i++) {
		json_obj_begin(j, NULL);
		json_u64(j, "src", r->rank);
		json_u64(j, "dst", r->peers[i].peer);
		json_u64(j, "bytes", r->peers[i].bytes);
		json_num(j, "seconds", r->peers[i].secs);
		json_num(j, "gbps", r->peers[i].secs > 0 ? (double)r->peers[i].bytes * 8 / r->peers[i].secs / 1e9 : 0);
		json_obj_end(j);
	}
	json_arr_end(j);
}

static void json_lat(struct mt_json *j, const char *key, const float *v, uint32_t n, uint32_t dropped, uint64_t skipped)
{
	double *d = n ? malloc(n * sizeof(*d)) : NULL;
	struct mt_stats st;

	if (n && !d) fatal("out of memory");
	for (uint32_t i = 0; i < n; i++) d[i] = v[i];
	if (stats_summarize(d, n, &st)) fatal("out of memory");
	free(d);
	json_obj_begin(j, key);
	json_u64(j, "samples", n);
	json_u64(j, "dropped", dropped);
	json_u64(j, "skipped", skipped);   /* mice not sent because the QP's write window was full */
	json_num(j, "p50_us", n ? st.p50 : NAN);   /* no samples: null, not a fake 0 */
	json_num(j, "p99_us", n ? st.p99 : NAN);
	json_num(j, "max_us", n ? st.max : NAN);
	json_obj_end(j);
}

/* Writes to a temporary file in the same directory and renames it: readers never see a half-written result. */
static int write_file(const char *path, const char *text)
{
	char tmp[320];
	FILE *fp;

	if (!path[0]) { fputs(text, stdout); fflush(stdout); return 0; }
	snprintf(tmp, sizeof(tmp), "%s.tmp%d", path, (int)getpid());
	fp = fopen(tmp, "w");
	if (!fp || fputs(text, fp) == EOF || fclose(fp) || rename(tmp, path)) {
		fprintf(stderr, "mira-traffic: rank %d: ERROR: cannot write %s: %s\n", myrank, path, strerror(errno));
		unlink(tmp);
		return -1;
	}
	return 0;
}

static void write_out(const char *path, struct mt_json *j)
{
	if (j->err) fatal("out of memory building the JSON result");
	if (write_file(path, j->buf)) _exit(EXIT_FAIL);
}

/* Failure record: rank 0 writes the job file, other ranks FILE.rankN.json. fl is NULL when the failure was learned from
 * another rank's ABORT (then only the message is known here; that rank's own file has the details). */
static void write_failure(const struct fab_failure *fl, const char *msg, int reporter)
{
	struct mt_json j;
	char path[300];

	json_init(&j);
	json_obj_begin(&j, NULL);
	json_str(&j, "tool", "mira-traffic");
	json_str(&j, "version", VERSION);
	json_str(&j, "status", "failed");
	json_str(&j, "kind", "qp_failure");
	json_str(&j, "pattern", pattern_name(o.pattern));
	json_u64(&j, "rank", (uint64_t)myrank);
	json_u64(&j, "reported_by", (uint64_t)reporter);
	if (fl) {
		json_i64(&j, "peer", fl->peer);
		json_i64(&j, "qp", fl->qpi);
		json_u64(&j, "qp_num", fl->qpn);
		json_i64(&j, "wc_status", fl->status);
		json_str(&j, "wc_status_str", fl->status_str);
		json_u64(&j, "vendor_err", fl->vendor_err);
		json_str(&j, "async_events", fl->events);
		json_obj_begin(&j, "counters");
		for (int i = 0; i < fl->nctr; i++) json_u64(&j, fl->ctr_name[i], fl->ctr_val[i]);
		json_obj_end(&j);
	}
	json_str(&j, "message", msg);
	json_obj_end(&j);
	if (!j.err) {
		if (myrank == 0) write_file(o.out, j.buf);
		else if (o.out[0]) { snprintf(path, sizeof(path), "%s.rank%d.json", o.out, myrank); write_file(path, j.buf); }
	}
	json_free(&j);
}

static void write_rank_json(const struct mt_result *me)
{
	struct mt_json j;
	char path[300];

	json_init(&j);
	json_obj_begin(&j, NULL);
	json_str(&j, "tool", "mira-traffic");
	json_u64(&j, "rank", (uint64_t)myrank);
	json_str(&j, "pattern", pattern_name(o.pattern));
	json_peers(&j, me);
	if (o.pattern == PAT_MICE && myrank >= 2) json_lat(&j, "mice", me->samples, me->nsamples, me->dropped, me->skipped);
	json_obj_end(&j);
	if (o.out[0]) {
		snprintf(path, sizeof(path), "%s.rank%d.json", o.out, myrank);
		write_out(path, &j);
	}
	json_free(&j);
}

static void write_job_json(const double *jct, const double *steps)
{
	struct mt_json j;
	struct mt_stats js;
	uint64_t total = sched_total_bytes(o.pattern, nranks, o.size);
	double gb = (double)total * 8 / 1e9;

	stats_summarize(jct, (size_t)o.iters, &js);
	json_init(&j);
	json_obj_begin(&j, NULL);
	json_str(&j, "tool", "mira-traffic");
	json_str(&j, "version", VERSION);
	json_str(&j, "pattern", pattern_name(o.pattern));
	json_u64(&j, "ranks", (uint64_t)nranks);
	json_arr_begin(&j, "hosts");
	for (int r = 0; r < nranks; r++) json_str(&j, NULL, o.hosts[r]);
	json_arr_end(&j);
	json_u64(&j, "size_bytes", o.size);
	json_u64(&j, "iters", (uint64_t)o.iters);
	json_u64(&j, "warmup", (uint64_t)o.warmup);
	json_u64(&j, "qps", (uint64_t)o.qps);
	json_u64(&j, "tos", (uint64_t)o.tos);
	json_u64(&j, "steps_per_iter", (uint64_t)nsteps);
	json_u64(&j, "bytes_per_iter", total);
	json_arr_begin(&j, "jct_s");
	for (int i = 0; i < o.iters; i++) json_num(&j, NULL, jct[i]);
	json_arr_end(&j);
	json_num(&j, "jct_min_s", js.min);
	json_num(&j, "jct_p50_s", js.p50);
	json_num(&j, "jct_max_s", js.max);
	json_arr_begin(&j, "step_s"); /* [iteration][step] */
	for (int i = 0; i < o.iters; i++) {
		json_arr_begin(&j, NULL);
		for (int s = 0; s < nsteps; s++) json_num(&j, NULL, steps[i * nsteps + s]);
		json_arr_end(&j);
	}
	json_arr_end(&j);
	json_num(&j, "agg_gbps", js.p50 > 0 ? gb / js.p50 : 0); /* all bulk bytes of all ranks per second, at median JCT */
	if (o.pattern == PAT_ALLREDUCE)  /* NCCL-style bus bandwidth: per-rank wire rate, comparable with the port speed */
		json_num(&j, "bus_gbps", js.p50 > 0 ? 2.0 * (nranks - 1) / nranks * (double)o.size * 8 / 1e9 / js.p50 : 0);
	json_arr_begin(&j, "peers");
	for (int r = 0; r < nranks; r++)
		for (uint32_t i = 0; i < results[r].npeers; i++) {
			const struct mt_peerres *p = &results[r].peers[i];

			json_obj_begin(&j, NULL);
			json_u64(&j, "src", (uint64_t)r);
			json_u64(&j, "dst", p->peer);
			json_u64(&j, "bytes", p->bytes);
			json_num(&j, "seconds", p->secs);
			json_num(&j, "gbps", p->secs > 0 ? (double)p->bytes * 8 / p->secs / 1e9 : 0);
			json_obj_end(&j);
		}
	json_arr_end(&j);
	if (o.pattern == PAT_MICE) {
		size_t tot = 0, at = 0;
		float *all;
		uint64_t dropped = 0, skipped = 0;

		for (int r = 2; r < nranks; r++) { tot += results[r].nsamples; dropped += results[r].dropped; skipped += results[r].skipped; }
		all = malloc((tot ? tot : 1) * sizeof(float));
		if (!all) fatal("out of memory");
		for (int r = 2; r < nranks; r++) { if (results[r].nsamples) memcpy(all + at, results[r].samples, results[r].nsamples * sizeof(float)); at += results[r].nsamples; }
		json_obj_begin(&j, "mice");
		json_u64(&j, "interval_us", (uint64_t)o.interval_us);
		json_u64(&j, "bytes", MT_MICE_BYTES);
		json_u64(&j, "elephant_bytes", o.size);
		json_lat(&j, "all", all, (uint32_t)tot, (uint32_t)dropped, skipped);
		json_arr_begin(&j, "per_rank");
		for (int r = 2; r < nranks; r++) {
			json_obj_begin(&j, NULL);
			json_u64(&j, "rank", (uint64_t)r);
			json_lat(&j, "latency", results[r].samples, results[r].nsamples, results[r].dropped, results[r].skipped);
			json_obj_end(&j);
		}
		json_arr_end(&j);
		json_obj_end(&j);
		free(all);
	}
	json_obj_end(&j);
	write_out(o.out, &j);
	json_free(&j);
}

int main(int argc, char **argv)
{
	char err[300];
	struct fab_cfg cfg;
	uint64_t in_max = 0, out_max = 0, buflen;
	double deadline, *jct = NULL, *steps = NULL;
	struct mt_join mj;
	uint8_t jb[JOIN_LEN];

	signal(SIGPIPE, SIG_IGN);
	if (cli_parse(argc, argv, &o, err, sizeof(err))) {
		fprintf(stderr, "mira-traffic: %s\n", err);
		return 2;
	}
	if (o.help) { fputs(cli_usage(), stdout); return 0; }
	if (o.version) { puts("mira-traffic " VERSION); return 0; }

	nranks = o.nhosts; myrank = o.rank; nsteps = sched_steps(o.pattern, nranks);
	for (int r = 0; r < MT_MAX_RANKS; r++) xfd[r] = -1;
	memset(&cfg, 0, sizeof(cfg));
	cfg.self = myrank; cfg.n = nranks; cfg.qps = o.qps; cfg.tos = o.tos; cfg.cm_port = o.port + 1; cfg.ack_timeout = o.ack_timeout;
	snprintf(cfg.self_ip, sizeof(cfg.self_ip), "%s", o.hosts[myrank]);
	snprintf(cfg.dev, sizeof(cfg.dev), "%s", o.dev);
	for (int r = 0; r < nranks; r++) {
		uint64_t a = sched_max_xfer(o.pattern, nranks, myrank, r, o.size), b = sched_max_xfer(o.pattern, nranks, r, myrank, o.size);

		memcpy(cfg.hosts[r], o.hosts[r], sizeof(cfg.hosts[r]));
		cfg.out_to[r] = a > 0; cfg.in_from[r] = b > 0;
		if (a > out_max) out_max = a;
		if (b > in_max) in_max = b;
	}
	/* one buffer is both the write sink (largest inbound transfer) and the send source (a WRITE is at most one message) */
	buflen = in_max;
	if (out_max < MT_MSG_BYTES ? out_max > buflen : MT_MSG_BYTES > buflen) buflen = out_max < MT_MSG_BYTES ? out_max : MT_MSG_BYTES;
	if (buflen < 4096) buflen = 4096;
	cfg.buflen = buflen;
	cfg.sample_cap = o.pattern == PAT_MICE && myrank >= 2 ? CTL_MAX_SAMPLES : 0;

	fab = fab_open(&cfg, err, sizeof(err));
	if (!fab) fatal("%s", err);
	deadline = now_s() + o.timeout_s;

	/* join */
	memset(&mj, 0, sizeof(mj));
	mj = (struct mt_join){ (uint32_t)myrank, (uint32_t)nranks, (uint32_t)o.pattern, (uint32_t)o.iters, (uint32_t)o.warmup,
			       (uint32_t)o.qps, (uint32_t)o.tos, (uint32_t)o.interval_us, (uint32_t)o.mice_ms, o.size,
			       cfg_hash(o.hosts, nranks, o.port, o.step_timeout_s, o.ack_timeout) };
	if (myrank == 0) {
		int n = 0;
		char miss[160];

		xfd[0] = ctrl_listen(o.hosts[0], o.port, err, sizeof(err));
		if (xfd[0] < 0) fatal("%s", err);
		while (n < nranks - 1) {
			short rev[MT_MAX_RANKS];

			pump(100, rev);
			if (rev[0]) {
				int fd = ctrl_accept(xfd[0], err, sizeof(err));
				uint32_t type, len;
				uint8_t *pl;
				struct mt_join g;
				int rc;

				if (fd < 0) continue;
				rc = ctrl_recv(fd, &type, &pl, &len, 5000);
				if (rc || type != CM_JOIN || join_decode(pl, len, &g)) {
					fprintf(stderr, "mira-traffic: rank 0: warning: ignoring a bad connection on the control port\n");
					free(pl); close(fd); continue;
				}
				free(pl);
				if (g.rank == 0 || g.rank >= (uint32_t)nranks || joined[g.rank]) {
					ctrl_send_nowait(fd, CM_ABORT, "bad or duplicate rank", 21);
					fatal("rank %u joined with a bad or duplicate rank id", g.rank);
				}
				{
					char peer[16] = "?";

					if (ctrl_peer_ip(fd, peer) || strcmp(peer, o.hosts[g.rank])) {
						ctrl_send_nowait(fd, CM_ABORT, "your address is not hosts[rank]", 31);
						fatal("rank %u joined from %s, but --hosts says %s: wrong rank id or host list", g.rank, peer, o.hosts[g.rank]);
					}
				}
				if (g.nranks != mj.nranks || g.pattern != mj.pattern || g.iters != mj.iters || g.warmup != mj.warmup ||
				    g.qps != mj.qps || g.tos != mj.tos || g.interval_us != mj.interval_us || g.mice_ms != mj.mice_ms || g.size != mj.size ||
				    g.cfg_hash != mj.cfg_hash) {
					ctrl_send_nowait(fd, CM_ABORT, "job parameters differ from rank 0", 33);
					fatal("rank %u runs with different job parameters (pattern, ranks, size, iters, qps, tos, hosts, port, timeouts...)", g.rank);
				}
				joined[g.rank] = 1; xfd[g.rank] = fd; n++;
			}
			if (now_s() > deadline) {
				list_missing(miss, sizeof(miss), joined, NULL);
				fatal("join timed out after %d s: rank(s) %s did not join", o.timeout_s, miss);
			}
		}
		close(xfd[0]); xfd[0] = -1;
		bcast(CM_JOIN_OK, NULL, 0, NULL);
	} else {
		uint8_t *pl;
		uint32_t len, type;

		xfd[0] = ctrl_connect(o.hosts[myrank], o.hosts[0], o.port, o.timeout_s * 1000, err, sizeof(err));
		if (xfd[0] < 0) fatal("%s", err);
		join_encode(&mj, jb, sizeof(jb));
		if (ctrl_send(xfd[0], CM_JOIN, jb, JOIN_LEN)) fatal("lost the control connection to rank 0");
		type = rk_wait(&pl, &len, deadline, "join acknowledgement");
		free(pl);
		if (type != CM_JOIN_OK) fatal("protocol error: expected JOIN_OK, got %u", type);
	}

	/* every rank is listening for rdma-cm (fab_open); then connect the mesh */
	if (myrank == 0) {
		char miss[160];

		bcast(CM_CONNECT, NULL, 0, NULL); /* listeners are up: fab_open ran before JOIN_OK on every rank */
		if (fab_start_connects(fab, err, sizeof(err))) fatal("%s", err);
		for (;;) {
			int all = 1;

			for (int r = 1; r < nranks; r++) if (!ready[r]) all = 0;
			if (all && fab_ready(fab)) break;
			if (now_s() > deadline) {
				list_missing(miss, sizeof(miss), ready, NULL);
				fatal("connection setup timed out after %d s (rank 0 has %s of its QPs; not ready: %s)", o.timeout_s,
				      fab_ready(fab) ? "all" : "not all", miss[0] ? miss : "none");
			}
			r0_service(100);
		}
	} else {
		uint8_t *pl;
		uint32_t len, type = rk_wait(&pl, &len, deadline, "CONNECT");

		free(pl);
		if (type != CM_CONNECT) fatal("protocol error: expected CONNECT, got %u", type);
		if (fab_start_connects(fab, err, sizeof(err))) fatal("%s", err);
		while (!fab_ready(fab)) {
			rk_service(100);
			if (now_s() > deadline) fatal("connection setup timed out after %d s: not all QPs established (peer unreachable?)", o.timeout_s);
		}
		if (ctrl_send(xfd[0], CM_READY, NULL, 0)) fatal("lost the control connection to rank 0");
	}

	/* run */
	jct = calloc((size_t)o.iters, sizeof(*jct));
	steps = calloc((size_t)o.iters * (size_t)nsteps, sizeof(*steps));
	if (!jct || !steps) fatal("out of memory");
	if (myrank == 0) {
		for (int it = -o.warmup; it < o.iters; it++) {
			double t0 = now_s(), st;

			for (int s = 0; s < nsteps; s++) {
				run_step(it, s, &st);
				if (it >= 0) steps[it * nsteps + s] = st;
			}
			if (it >= 0) jct[it] = now_s() - t0;
		}
	} else {
		for (;;) {
			uint8_t *pl;
			uint32_t len, type = rk_wait(&pl, &len, now_s() + o.step_timeout_s + 15, "the next step");
			struct mt_start st;

			if (type == CM_COLLECT) { free(pl); break; }
			if (type != CM_START || start_decode(pl, len, (uint32_t)nsteps, -o.warmup, o.iters - 1, &st))
				fatal("protocol error: bad message (type %u) from rank 0", type);
			free(pl);
			{
				double dummy;
				run_step(st.iter, (int)st.step, &dummy);
			}
		}
	}

	/* results */
	if (myrank != 0) {
		struct mt_result me;
		static uint8_t buf[CTL_MAX_PAYLOAD];
		int n;

		build_local_result(&me);
		n = result_encode(&me, buf, sizeof(buf));
		if (n < 0) fatal("result too large to send");
		fab_finishing(fab);
		if (ctrl_send(xfd[0], CM_RESULT, buf, (uint32_t)n)) fatal("lost the control connection to rank 0");
		write_rank_json(&me);
		{
			uint8_t *pl;
			uint32_t len, type = rk_wait(&pl, &len, now_s() + o.step_timeout_s, "FINISH");

			free(pl);
			if (type != CM_FINISH) fatal("protocol error: expected FINISH, got %u", type);
		}
	} else {
		char miss[160];
		double gd = now_s() + 30;

		bcast(CM_COLLECT, NULL, 0, NULL);

		for (;;) {
			int all = 1;

			for (int r = 1; r < nranks; r++) if (!have_result[r]) all = 0;
			if (all) break;
			if (now_s() > gd) { list_missing(miss, sizeof(miss), have_result, NULL); fatal("results missing from rank(s) %s", miss); }
			r0_service(100);
		}
		fab_finishing(fab);
		build_local_result(&results[0]);
		write_job_json(jct, steps);
		bcast(CM_FINISH, NULL, 0, NULL);
	}
	fab_close(fab);
	for (int r = 0; r < nranks; r++) if (xfd[r] >= 0) close(xfd[r]);
	free(jct); free(steps);
	return 0;
}
