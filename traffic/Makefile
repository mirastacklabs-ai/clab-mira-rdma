# SPDX-License-Identifier: Apache-2.0
# mira-traffic (plan D76). `make test` runs the pure-logic tests with ASan/UBSan (no network, no verbs, no kernel modules);
# `make` builds the binary (needs libibverbs-dev and librdmacm-dev). Build output goes to OUT, nothing is left in the repo.
OUT    ?= /tmp/mira-traffic
CC     ?= gcc
CFLAGS ?= -O2 -g -std=gnu11 -Wall -Wextra -Werror
SAN    ?= -fsanitize=address,undefined -fno-sanitize-recover=undefined
PURE   := sched.c stats.c json.c cli.c ctlmsg.c
NET    := main.c ctrl.c fabric.c
TESTS  := test_sched test_stats_json test_cli test_ctlmsg

.PHONY: all test clean
all: $(OUT)/mira-traffic

$(OUT)/mira-traffic: $(PURE) $(NET) $(wildcard *.h)
	mkdir -p $(OUT)
	$(CC) $(CFLAGS) $(PURE) $(NET) -o $@ -lrdmacm -libverbs -lm

test: $(addprefix $(OUT)/,$(TESTS))
	@set -e; for t in $(TESTS); do $(OUT)/$$t; done

$(OUT)/test_%: test/test_%.c $(PURE) $(wildcard *.h) test/testutil.h
	mkdir -p $(OUT)
	$(CC) $(CFLAGS) $(SAN) $< $(PURE) -o $@ -lm

clean:
	rm -rf $(OUT)
