# SPDX-License-Identifier: Apache-2.0
# mira-host: Linux RDMA host (soft-RoCE rxe / soft-iWARP siw) for clab-mira-rdma labs.

# ubuntu:24.04 (multi-arch index digest)
FROM ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b

LABEL org.opencontainers.image.source="https://github.com/mirastacklabs-ai/clab-mira-rdma" \
      org.opencontainers.image.licenses="Apache-2.0" \
      org.opencontainers.image.description="mira-host: Linux RDMA host (rxe/siw, perftest, rdma-core, MPI/UCX) for clab-mira-rdma labs"

# DL3008 ignored: versions float within the digest-pinned Ubuntu 24.04 release; the base digest is the pin.
# hadolint ignore=DL3008
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        rdma-core ibverbs-utils ibverbs-providers rdmacm-utils perftest \
        iproute2 iputils-ping ethtool tcpdump openmpi-bin ucx-utils \
    && rm -rf /var/lib/apt/lists/*

COPY mira-host-init /usr/local/sbin/mira-host-init
RUN chmod 0755 /usr/local/sbin/mira-host-init

ENTRYPOINT ["/usr/local/sbin/mira-host-init"]
CMD ["sleep","infinity"]
