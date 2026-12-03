# SPDX-License-Identifier: Apache-2.0
# mira-host: Linux RDMA host (soft-RoCE rxe / soft-iWARP siw) for clab-mira-rdma labs.

# ubuntu:26.04 (multi-arch index digest)
FROM ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db

LABEL org.opencontainers.image.source="https://github.com/mirastacklabs-ai/clab-mira-rdma" \
      org.opencontainers.image.licenses="Apache-2.0" \
      org.opencontainers.image.description="mira-host: Linux RDMA host (rxe/siw, perftest, rdma-core, MPI/UCX) for clab-mira-rdma labs"

# DL3008 ignored: versions float within the digest-pinned Ubuntu 26.04 release; the base digest is the pin.
# hadolint ignore=DL3008
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        rdma-core ibverbs-utils ibverbs-providers rdmacm-utils perftest \
        iproute2 iputils-ping ethtool tcpdump iperf3 openmpi-bin ucx-utils libbpf1 \
    && rm -rf /var/lib/apt/lists/*

# Host PFC agent (rp/, GPL-2.0): `make rp-build` stages the per-arch binaries into rp-dist/ (not committed).
ARG TARGETARCH
COPY rp-dist/${TARGETARCH}/mira-pfcd rp-dist/${TARGETARCH}/mira-dcb /usr/local/sbin/
COPY mira-host-init /usr/local/sbin/mira-host-init
COPY mira-dev /usr/local/bin/mira-dev
RUN chmod 0755 /usr/local/sbin/mira-host-init /usr/local/sbin/mira-pfcd /usr/local/sbin/mira-dcb /usr/local/bin/mira-dev

ENTRYPOINT ["/usr/local/sbin/mira-host-init"]
CMD ["sleep","infinity"]
