# SPDX-License-Identifier: GPL-2.0
# Builds the rp/pfc programs inside images/dev/bpf-c (see `make rp-build`). The BPF object and skeleton are built
# once; the userspace tools are built per arch with ARCH=arm64|amd64 (cross compiler for the foreign one).
ARCH     ?= $(if $(filter aarch64 arm64,$(shell uname -m)),arm64,amd64)
OUT      ?= build
HOSTARCH := $(shell uname -m)
CROSS    := $(if $(filter arm64,$(ARCH)),aarch64-linux-gnu,x86_64-linux-gnu)
CC       := $(if $(filter $(HOSTARCH),$(if $(filter arm64,$(ARCH)),aarch64,x86_64)),gcc,$(CROSS)-gcc)
LIBDIR   := $(if $(filter arm64,$(ARCH)),aarch64-linux-gnu,x86_64-linux-gnu)
CFLAGS   ?= -O2 -s -Wall -Wextra -I$(OUT)
MULTIARCH := $(HOSTARCH)-linux-gnu

.PHONY: bpf user
bpf: $(OUT)/pfc.bpf.o $(OUT)/pfc.skel.h

$(OUT)/pfc.bpf.o: pfc.bpf.c pfc.h flow.h
	mkdir -p $(OUT)
	clang -target bpf -O2 -g -Wall -I/usr/include/$(MULTIARCH) -c $< -o $@

$(OUT)/pfc.skel.h: $(OUT)/pfc.bpf.o
	bpftool gen skeleton $< name pfc > $@

user: bpf
	mkdir -p $(OUT)/$(ARCH)
	$(CC) $(CFLAGS) mira-pfcd.c -o $(OUT)/$(ARCH)/mira-pfcd -lbpf -lelf -lz
	$(CC) $(CFLAGS) mira-dcb.c -o $(OUT)/$(ARCH)/mira-dcb -lbpf -lelf -lz
	cp $(OUT)/pfc.bpf.o $(OUT)/$(ARCH)/
