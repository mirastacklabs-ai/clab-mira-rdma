/* SPDX-License-Identifier: Apache-2.0 */
#include <string.h>

#include "../cli.h"
#include "testutil.h"

static int parse(const char *line, struct mt_opts *o, char *err, size_t el)
{
	static char buf[1024];
	char *argv[40];
	int argc = 1;

	snprintf(buf, sizeof(buf), "%s", line);
	argv[0] = "mira-traffic";
	for (char *t = strtok(buf, " "); t && argc < 39; t = strtok(NULL, " ")) argv[argc++] = t;
	argv[argc] = NULL;
	return cli_parse(argc, argv, o, err, el);
}

static int test_fixed(void)
{
	struct mt_opts o;
	char err[200] = "";
	uint64_t v;

	CHECK(parse_size("64M", &v) == 0 && v == (64ULL << 20), "64M");
	CHECK(parse_size("4k", &v) == 0 && v == 4096 && parse_size("1G", &v) == 0 && v == (1ULL << 30), "k, G");
	CHECK(parse_size("123", &v) == 0 && v == 123, "plain");
	CHECK(parse_size("", &v) && parse_size("-1", &v) && parse_size("1x", &v) && parse_size("1MB", &v) &&
	      parse_size("99999999999999999999", &v) && parse_size("17179869184G", &v), "bad sizes");

	CHECK(parse("run --pattern allreduce --rank 1 --hosts 10.0.1.1,10.0.2.1,10.0.3.1,10.0.4.1", &o, err, sizeof(err)) == 0,
	      "valid: %s", err);
	CHECK(o.rank == 1 && o.nhosts == 4 && o.size == (64ULL << 20) && o.iters == 5 && o.qps == 1 && o.tos == 106 &&
	      o.port == 18700 && o.ack_timeout == 16 && !strcmp(o.hosts[3], "10.0.4.1"), "defaults");
	CHECK(parse("run --pattern incast --rank 0 --hosts 1.1.1.1,2.2.2.2 --ack-timeout 18", &o, err, sizeof(err)) == 0 && o.ack_timeout == 18, "ack timeout");
	CHECK(parse("run --pattern mice --rank 0 --hosts 1.1.1.1,2.2.2.2,3.3.3.3 --size 0 --qps 2 --tos 0 --dev rxe0 --out /tmp/x.json "
		    "--iters 100 --warmup 0 --timeout 5 --step-timeout 9 --interval-us 50 --mice-ms 10 --port 1000", &o, err, sizeof(err)) == 0,
	      "valid 2: %s", err);
	CHECK(o.size == 0 && o.qps == 2 && !strcmp(o.dev, "rxe0") && o.mice_ms == 10, "values");
	CHECK(parse("--help", &o, err, sizeof(err)) == 0 && o.help, "help");
	CHECK(parse("run --help", &o, err, sizeof(err)) == 0 && o.help, "run help");

	const char *bad[] = {
		"", "walk", "run", "run --pattern allreduce --rank 0",
		"run --pattern nope --rank 0 --hosts 1.1.1.1,2.2.2.2",
		"run --pattern incast --rank 2 --hosts 1.1.1.1,2.2.2.2",
		"run --pattern incast --rank 0 --hosts 1.1.1.1",
		"run --pattern incast --rank 0 --hosts 1.1.1.1,1.1.1.1",
		"run --pattern incast --rank 0 --hosts 1.1.1.1,,2.2.2.2",
		"run --pattern incast --rank 0 --hosts 1.1.1.1,example.com",
		"run --pattern incast --rank 0 --hosts 1.1.1.1,2.2.2.2 --qps 9",
		"run --pattern incast --rank 0 --hosts 1.1.1.1,2.2.2.2 --iters 0",
		"run --pattern incast --rank 0 --hosts 1.1.1.1,2.2.2.2 --tos 256",
		"run --pattern incast --rank 0 --hosts 1.1.1.1,2.2.2.2 --size 0",
		"run --pattern incast --rank 0 --hosts 1.1.1.1,2.2.2.2 --size 5G",
		"run --pattern incast --rank 0 --hosts 1.1.1.1,2.2.2.2 --dev a/b",
		"run --pattern incast --rank 0 --hosts 1.1.1.1,2.2.2.2 --bogus 1",
		"run --pattern incast --rank 0 --hosts 1.1.1.1,2.2.2.2 --qps",
		"run --pattern mice --rank 0 --hosts 1.1.1.1,2.2.2.2",
		"run --pattern incast --rank 0 --hosts 1.1.1.1,2.2.2.2 --ack-timeout 32",
		"run --pattern mice --rank 0 --hosts 1.1.1.1,2.2.2.2,3.3.3.3 --size 0 --mice-ms 9000 --step-timeout 9",
		"run --pattern allreduce --rank 0 --hosts 1.1.1.1,2.2.2.2 --size 1",
	};
	for (size_t i = 0; i < sizeof(bad) / sizeof(bad[0]); i++)
		CHECK(parse(bad[i], &o, err, sizeof(err)) == -1 && err[0], "should reject '%s'", bad[i]);
	return 0;
}

static int test_fuzz(void)
{
	uint64_t seed = 3;
	static const char *toks[] = { "run", "--pattern", "allreduce", "mice", "--rank", "--hosts", "1.2.3.4,5.6.7.8,9.9.9.9", "--size",
		"1M", "99999999999999999999", "--qps", "0", "-1", "--tos", "--out", "--dev", "x", "--iters", "--timeout", "7", "", "," };
	struct mt_opts o;
	char err[200];

	for (int c = 0; c < CASES; c++) {
		char *argv[12];
		int argc = (int)rnd_range(&seed, 1, 11);

		argv[0] = "mira-traffic";
		for (int i = 1; i < argc; i++) argv[i] = (char *)toks[rnd(&seed) % (sizeof(toks) / sizeof(toks[0]))];
		if (cli_parse(argc, argv, &o, err, sizeof(err)) == 0 && !o.help && !o.version)
			CHECK(o.rank >= 0 && o.rank < o.nhosts && o.nhosts >= 2 && o.qps >= 1 && o.iters >= 1, "accepted junk");
	}
	/* long values are bounded */
	{
		char big[600];
		char *argv[] = { "mira-traffic", "run", "--out", big, NULL };

		memset(big, 'a', sizeof(big) - 1); big[sizeof(big) - 1] = 0;
		CHECK(cli_parse(4, argv, &o, err, sizeof(err)) == -1, "long out");
		argv[2] = "--hosts";
		CHECK(cli_parse(4, argv, &o, err, sizeof(err)) == -1, "long hosts");
	}
	return 0;
}

int main(void)
{
	if (test_fixed() || test_fuzz()) return 1;
	puts("test_cli: OK");
	return 0;
}
