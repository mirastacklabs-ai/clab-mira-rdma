# SPDX-License-Identifier: Apache-2.0
# mira-host: Linux RDMA host (soft-RoCE rxe / soft-iWARP siw) for clab-mira-rdma labs. Build context: repo root.
#   CI / native:   docker build -f images/mira-host/Dockerfile .                       (BIN=build: compiles rp/pfc in the dev image)
#   local / gate:  make rp-build && docker build -f images/mira-host/Dockerfile --build-arg BIN=prebuilt .
#                  (uses images/mira-host/rp-dist/<arch>/, cross-compiled; nothing is compiled under QEMU)

ARG BIN=build
ARG DEV_IMAGE=mira-dev-bpf-c:local
# ubuntu:26.04 (multi-arch index digest), shared by the perftest build stage and the final image
ARG UBUNTU_IMAGE=ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db
ARG GO_IMAGE=golang:1.26.11@sha256:dd1390438221f8eeb6ac8d2c298a22a55a7212a09d2e66bee100f6103e036d62
ARG PERFTEST_TAG=26.04.17
ARG PERFTEST_SHA=720b61082454e189b1f21835ec175536a944afc3

# mira-host-exporter (Go, static): only used by BIN=build (CI); local builds use `make host-exporter-dist`.
# hadolint ignore=DL3006
FROM ${GO_IMAGE} AS exporter-build
COPY cli/ /src/cli/
# cli/go.mod replaces ../gui and ../labs; the exporter imports neither, labs only needs its go.mod to resolve.
COPY gui/ /src/gui/
COPY labs/go.mod /src/labs/go.mod
WORKDIR /src/cli
RUN CGO_ENABLED=0 go build -trimpath -buildvcs=false -ldflags "-s -w" -o /out/mira-host-exporter ./cmd/mira-host-exporter

# Source build: runs only on a native builder (CI); needs the dev image (make dev-image-bpf-c).
# hadolint ignore=DL3006
FROM ${DEV_IMAGE} AS bin-build
COPY rp/pfc/ /src/rp/pfc/
COPY rp/dcqcn/ /src/rp/dcqcn/
WORKDIR /src/rp/pfc
RUN make bpf && make user ARCH="$(dpkg --print-architecture)" \
 && mkdir -p /out && cp "build/$(dpkg --print-architecture)/mira-pfcd" "build/$(dpkg --print-architecture)/mira-dcb" /out/
WORKDIR /src/rp/dcqcn
RUN make -f bpf.mk bpf && make -f bpf.mk user ARCH="$(dpkg --print-architecture)" \
 && cp "build/$(dpkg --print-architecture)/mira-rpd" "build/$(dpkg --print-architecture)/mira-dcqcn" /out/

COPY --from=exporter-build /out/mira-host-exporter /out/

# Prebuilt binaries from `make rp-build`, selected by the builder's architecture.
FROM scratch AS bin-prebuilt
ARG TARGETARCH
COPY images/mira-host/rp-dist/${TARGETARCH}/mira-pfcd images/mira-host/rp-dist/${TARGETARCH}/mira-dcb \
     images/mira-host/rp-dist/${TARGETARCH}/mira-rpd images/mira-host/rp-dist/${TARGETARCH}/mira-dcqcn images/mira-host/rp-dist/${TARGETARCH}/mira-host-exporter /out/

# hadolint ignore=DL3006
FROM bin-${BIN} AS bins

# perftest from upstream (GPL-2.0 / BSD dual licence), pinned tag + commit (plan D38). The distro 25.x package races in
# `-R` (rdma_cm) mode and crashes in its connect-retry path; 26.04.17 retries a rejected client after 100 ms.
# Build deps stay in this stage; only the installed files reach the final image.
# hadolint ignore=DL3006
FROM ${UBUNTU_IMAGE} AS perftest-build
ARG PERFTEST_TAG
ARG PERFTEST_SHA
# DL3008 ignored: versions float within the digest-pinned Ubuntu 26.04 release.
# hadolint ignore=DL3008
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        ca-certificates git build-essential autoconf automake libtool pkg-config libibverbs-dev librdmacm-dev libibumad-dev libpci-dev \
    && rm -rf /var/lib/apt/lists/*
RUN git clone --depth 1 --branch "${PERFTEST_TAG}" https://github.com/linux-rdma/perftest /src/perftest \
    && test "$(git -C /src/perftest rev-parse HEAD)" = "${PERFTEST_SHA}"
WORKDIR /src/perftest
RUN ./autogen.sh && ./configure --prefix=/usr/local && make -j"$(nproc)" && make install DESTDIR=/out

# mira-traffic (traffic/, Apache-2.0): plain C against libibverbs + librdmacm. Compiled here for both BIN paths (a few
# seconds even under QEMU), so `make rp-build` has nothing to stage for it.
# hadolint ignore=DL3006
FROM ${UBUNTU_IMAGE} AS traffic-build
# hadolint ignore=DL3008
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends build-essential libibverbs-dev librdmacm-dev \
    && rm -rf /var/lib/apt/lists/*
COPY traffic/ /src/traffic/
WORKDIR /src/traffic
RUN make OUT=/build CFLAGS="-O2 -g -std=gnu11 -Wall -Wextra -Werror" /build/mira-traffic \
    && mkdir -p /out/usr/local/bin && install -m 0755 /build/mira-traffic /out/usr/local/bin/mira-traffic

# hadolint ignore=DL3006
FROM ${UBUNTU_IMAGE}

LABEL org.opencontainers.image.source="https://github.com/mirastacklabs-ai/clab-mira-rdma" \
      org.opencontainers.image.licenses="Apache-2.0 AND GPL-2.0-only" \
      org.opencontainers.image.description="mira-host: Linux RDMA host (rxe/siw, perftest, rdma-core, MPI/UCX) for clab-mira-rdma labs"

# DL3008 ignored: versions float within the digest-pinned Ubuntu 26.04 release; the base digest is the pin.
# hadolint ignore=DL3008
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        rdma-core ibverbs-utils ibverbs-providers rdmacm-utils libibumad3 libpci3 \
        iproute2 iputils-ping ethtool tcpdump iperf3 openmpi-bin ucx-utils libbpf1 \
    && rm -rf /var/lib/apt/lists/*

# perftest 26.04.17 from the build stage (/usr/local/bin precedes /usr/bin on PATH).
COPY --from=perftest-build /out/usr/local/bin/ /usr/local/bin/
COPY --from=traffic-build /out/usr/local/bin/mira-traffic /usr/local/bin/mira-traffic

# Host PFC and DCQCN agents (rp/pfc, rp/dcqcn, GPL-2.0).
COPY --from=bins /out/ /usr/local/sbin/
COPY images/mira-host/mira-host-init /usr/local/sbin/mira-host-init
COPY images/mira-host/mira-dev /usr/local/bin/mira-dev
RUN chmod 0755 /usr/local/sbin/mira-host-init /usr/local/sbin/mira-pfcd /usr/local/sbin/mira-dcb /usr/local/sbin/mira-rpd /usr/local/sbin/mira-dcqcn /usr/local/sbin/mira-host-exporter /usr/local/bin/mira-dev

ENTRYPOINT ["/usr/local/sbin/mira-host-init"]
CMD ["sleep","infinity"]
