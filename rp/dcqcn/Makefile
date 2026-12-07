# SPDX-License-Identifier: GPL-2.0
# Pure unit and property tests for rp/dcqcn (math, CNP builder + ICRC, QP table parser). Run inside images/dev/bpf-c
# via `make rp-test`; no network, no kernel modules. Build output goes to OUT (default /tmp, nothing left in the repo).
OUT    ?= /tmp/dcqcn-test
CC     ?= gcc
CFLAGS ?= -O1 -g -std=gnu11 -Wall -Wextra -Werror -fsanitize=address,undefined -fno-sanitize-recover=undefined
SRCS   := dcqcn.c cnp.c qptable.c

.PHONY: test clean
test: $(OUT)/test_dcqcn $(OUT)/test_cnp $(OUT)/test_qptable $(OUT)/test_hb
	$(OUT)/test_dcqcn
	$(OUT)/test_cnp
	$(OUT)/test_qptable
	$(OUT)/test_hb

$(OUT)/test_dcqcn: test/test_dcqcn.c test/test_fluid.c dcqcn.c dcqcn.h test/testutil.h
	mkdir -p $(OUT)
	$(CC) $(CFLAGS) test/test_dcqcn.c test/test_fluid.c dcqcn.c -o $@ -lm

$(OUT)/test_cnp: test/test_cnp.c cnp.c cnp.h
	mkdir -p $(OUT)
	$(CC) $(CFLAGS) test/test_cnp.c cnp.c -o $@

$(OUT)/test_qptable: test/test_qptable.c qptable.c qptable.h
	mkdir -p $(OUT)
	$(CC) $(CFLAGS) test/test_qptable.c qptable.c -o $@

$(OUT)/test_hb: test/test_hb.c ../pfc/flow.h test/testutil.h
	mkdir -p $(OUT)
	$(CC) $(CFLAGS) test/test_hb.c -o $@

clean:
	rm -rf $(OUT)
