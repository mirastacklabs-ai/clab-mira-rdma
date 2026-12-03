# SPDX-License-Identifier: Apache-2.0
# mira-host: Linux RDMA host (soft-RoCE rxe / soft-iWARP siw) for clab-mira-rdma labs. Build context: repo root.
#   CI / native:   docker build -f images/mira-host/Dockerfile .                       (BIN=build: compiles rp/pfc in the dev image)
#   local / gate:  make rp-build && docker build -f images/mira-host/Dockerfile --build-arg BIN=prebuilt .
#                  (uses images/mira-host/rp-dist/<arch>/, cross-compiled; nothing is compiled under QEMU)

ARG BIN=build
ARG DEV_IMAGE=mira-dev-bpf-c:local

# Source build: runs only on a native builder (CI); needs the dev image (make dev-image-bpf-c).
# hadolint ignore=DL3006
FROM ${DEV_IMAGE} AS bin-build
WORKDIR /src/rp/pfc
COPY rp/pfc/ /src/rp/pfc/
RUN make bpf && make user ARCH="$(dpkg --print-architecture)" \
 && mkdir -p /out && cp "build/$(dpkg --print-architecture)/mira-pfcd" "build/$(dpkg --print-architecture)/mira-dcb" /out/

# Prebuilt binaries from `make rp-build`, selected by the builder's architecture.
FROM scratch AS bin-prebuilt
ARG TARGETARCH
COPY images/mira-host/rp-dist/${TARGETARCH}/mira-pfcd images/mira-host/rp-dist/${TARGETARCH}/mira-dcb /out/

# hadolint ignore=DL3006
FROM bin-${BIN} AS bins

# ubuntu:26.04 (multi-arch index digest)
FROM ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db

LABEL org.opencontainers.image.source="https://github.com/mirastacklabs-ai/clab-mira-rdma" \
      org.opencontainers.image.licenses="Apache-2.0 AND GPL-2.0-only" \
      org.opencontainers.image.description="mira-host: Linux RDMA host (rxe/siw, perftest, rdma-core, MPI/UCX) for clab-mira-rdma labs"

# DL3008 ignored: versions float within the digest-pinned Ubuntu 26.04 release; the base digest is the pin.
# hadolint ignore=DL3008
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        rdma-core ibverbs-utils ibverbs-providers rdmacm-utils perftest \
        iproute2 iputils-ping ethtool tcpdump iperf3 openmpi-bin ucx-utils libbpf1 \
    && rm -rf /var/lib/apt/lists/*

# Host PFC agent (rp/pfc, GPL-2.0).
COPY --from=bins /out/ /usr/local/sbin/
COPY images/mira-host/mira-host-init /usr/local/sbin/mira-host-init
COPY images/mira-host/mira-dev /usr/local/bin/mira-dev
RUN chmod 0755 /usr/local/sbin/mira-host-init /usr/local/sbin/mira-pfcd /usr/local/sbin/mira-dcb /usr/local/bin/mira-dev

ENTRYPOINT ["/usr/local/sbin/mira-host-init"]
CMD ["sleep","infinity"]
