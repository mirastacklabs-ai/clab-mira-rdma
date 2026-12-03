# SPDX-License-Identifier: Apache-2.0
# Pinned C/eBPF build image for rp/ (host PFC agent, plan D28): clang/llvm (BPF object), libbpf, bpftool (skeleton),
# gcc plus a cross gcc and foreign-arch libbpf for the userspace binaries. Used only by `make rp-build`.
# The BPF object and skeleton are architecture independent (built once); only the userspace programs are built twice,
# with a cross compiler, so nothing is compiled under QEMU.
# ubuntu:26.04 (multi-arch index digest, same pin as mira-host so the libbpf soname matches at run time)
FROM ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db

# DL3008 ignored: versions float within the digest-pinned Ubuntu 26.04 release; the base digest is the pin.
# hadolint ignore=DL3008,DL3009
RUN set -eu; \
    native="$(dpkg --print-architecture)"; \
    if [ "$native" = arm64 ]; then foreign=amd64; cross=gcc-x86-64-linux-gnu; \
    else foreign=arm64; cross=gcc-aarch64-linux-gnu; fi; \
    dpkg --add-architecture "$foreign"; \
    codename="$(. /etc/os-release && echo "$VERSION_CODENAME")"; \
    # Pin the stock sources to the native arch and add the foreign arch from its own archive.
    sed -i "s/^Types: deb\$/Types: deb\nArchitectures: $native/" /etc/apt/sources.list.d/ubuntu.sources; \
    if [ "$foreign" = amd64 ]; then uri=http://archive.ubuntu.com/ubuntu/; else uri=http://ports.ubuntu.com/ubuntu-ports/; fi; \
    printf 'Types: deb\nURIs: %s\nSuites: %s %s-updates\nComponents: main universe\nArchitectures: %s\nSigned-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n' \
      "$uri" "$codename" "$codename" "$foreign" > /etc/apt/sources.list.d/foreign.sources; \
    apt-get update; \
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      clang llvm make gcc libc6-dev libbpf-dev bpftool "$cross" "libc6-dev-$foreign-cross" \
      "libbpf-dev:$foreign" "libelf-dev:$foreign" "zlib1g-dev:$foreign" "libzstd-dev:$foreign"; \
    apt-get clean; \
    find /var/lib/apt/lists -type f -delete

WORKDIR /w
