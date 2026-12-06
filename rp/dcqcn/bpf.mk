# SPDX-License-Identifier: GPL-2.0
# Builds the DCQCN eBPF object and skeleton inside images/dev/bpf-c:
#   docker --context colima run --rm --user $(id -u):$(id -g) -e HOME=/tmp -v "$PWD":/w -w /w/rp/dcqcn \
#     mira-dev-bpf-c:local make -f bpf.mk          # -> build/dcqcn.bpf.o build/dcqcn.skel.h
#   ... make -f bpf.mk test_bpf                   # -> build/test_bpf (needs a kernel to run, see test_bpf/test_bpf.c)
OUT       ?= build
HOSTARCH  := $(shell uname -m)
MULTIARCH := $(HOSTARCH)-linux-gnu

.PHONY: bpf test_bpf bpf-clean
bpf: $(OUT)/dcqcn.bpf.o $(OUT)/dcqcn.skel.h

$(OUT)/dcqcn.bpf.o: dcqcn.bpf.c dcqcn_bpf.h ../pfc/pfc.h $(wildcard ../pfc/flow.h)
	mkdir -p $(OUT)
	clang -target bpf -O2 -g -Wall -Werror -I/usr/include/$(MULTIARCH) -c $< -o $@

$(OUT)/dcqcn.skel.h: $(OUT)/dcqcn.bpf.o
	bpftool gen skeleton $< name dcqcn > $@

test_bpf: $(OUT)/test_bpf
$(OUT)/test_bpf: test_bpf/test_bpf.c $(OUT)/dcqcn.skel.h dcqcn_bpf.h
	gcc -O2 -Wall -Wextra -I$(OUT) -I. $< -o $@ -lbpf -lelf -lz

bpf-clean:
	rm -rf $(OUT)
