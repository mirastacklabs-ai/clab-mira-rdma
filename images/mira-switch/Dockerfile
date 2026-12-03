# SPDX-License-Identifier: Apache-2.0
# mira-switch: Linux switch node for clab-mira-rdma labs (mira-swd forwards over AF_XDP). Build context: repo root.
#   CI / native:   docker build -f images/mira-switch/Dockerfile .                        (BIN=build: compiles in the dev image)
#   local (fast):  make swd-dist && docker build -f images/mira-switch/Dockerfile --build-arg BIN=prebuilt .
#                  (uses swd/target/dist/<arch>/, cross-compiled on arm64; no Rust under QEMU)

ARG BIN=build
ARG DEV_IMAGE=mira-dev-rust-bpf:local

# Source build: runs only on a native builder (CI); needs the dev image (make dev-image-rust-bpf).
# hadolint ignore=DL3006
FROM ${DEV_IMAGE} AS bin-build
WORKDIR /src/swd
COPY swd/ /src/swd/
# cargo reads .cargo/config.toml from the CWD, not --manifest-path: build the eBPF crate from inside swd-ebpf/ (as `make swd-dist` does).
WORKDIR /src/swd/swd-ebpf
RUN CARGO_TARGET_DIR=/src/ebpf-target cargo +"${MIRA_BPF_NIGHTLY}" build --release
WORKDIR /src/swd
RUN SWD_EBPF_OBJ=/src/ebpf-target/bpfel-unknown-none/release/swd-ebpf cargo build --release -p mira-swd -p mira-cli \
 && mkdir -p /out && cp target/release/mira-swd target/release/mira-cli /out/

# Prebuilt binaries from `make swd-dist`, selected by the builder's architecture.
FROM scratch AS bin-prebuilt
ARG TARGETARCH
COPY swd/target/dist/${TARGETARCH}/ /out/

# hadolint ignore=DL3006
FROM bin-${BIN} AS bins

# ubuntu:26.04 (multi-arch index digest, same pin as mira-host)
FROM ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db

LABEL org.opencontainers.image.source="https://github.com/mirastacklabs-ai/clab-mira-rdma" \
      org.opencontainers.image.licenses="Apache-2.0 AND GPL-2.0-only" \
      org.opencontainers.image.description="mira-switch: userspace AF_XDP switch (mira-swd) on Linux for clab-mira-rdma labs"

# DL3008 ignored: versions float within the digest-pinned Ubuntu 26.04 release; the base digest is the pin.
# hadolint ignore=DL3008
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        iproute2 iputils-ping ethtool tcpdump curl iperf3 procps jq frr \
    && rm -rf /var/lib/apt/lists/*

COPY --from=bins /out/ /usr/local/bin/
COPY images/mira-switch/mira-switch-init /usr/local/sbin/mira-switch-init
RUN chmod 0755 /usr/local/sbin/mira-switch-init

ENTRYPOINT ["/usr/local/sbin/mira-switch-init"]
CMD ["sleep","infinity"]
