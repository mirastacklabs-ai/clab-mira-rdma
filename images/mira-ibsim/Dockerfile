# SPDX-License-Identifier: Apache-2.0
# mira-ibsim: simulated InfiniBand fabric (ibsim) with a real OpenSM and infiniband-diags on top, for clab-mira-rdma
# labs (M9). One image, three roles (MIRA_IBSIM_ROLE=fabric|sm|admin). Build context: repo root.
#   CI / native:   docker build -f images/mira-ibsim/Dockerfile .                                (BIN=build: compiles mira-ibfab)
#   local / gate:  make image-mira-ibsim                                                         (BIN=prebuilt: images/mira-ibsim/dist/<arch>/)

ARG BIN=build
# ubuntu:26.04 (multi-arch index digest), same pin as mira-host and mira-switch
ARG UBUNTU_IMAGE=ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db
ARG GO_IMAGE=golang:1.26.11@sha256:dd1390438221f8eeb6ac8d2c298a22a55a7212a09d2e66bee100f6103e036d62

# mira-ibfab (Go, static): only used by BIN=build (CI); local builds use `make ibfab-dist`.
# hadolint ignore=DL3006
FROM ${GO_IMAGE} AS bin-build
COPY cli/ /src/cli/
# cli/go.mod replaces ../gui and ../labs; mira-ibfab imports neither, labs only needs its go.mod to resolve.
COPY gui/ /src/gui/
COPY labs/go.mod /src/labs/go.mod
WORKDIR /src/cli
RUN CGO_ENABLED=0 go build -trimpath -buildvcs=false -ldflags "-s -w" -o /out/mira-ibfab ./cmd/mira-ibfab

# Prebuilt binary from `make ibfab-dist`, selected by the builder's architecture.
FROM scratch AS bin-prebuilt
ARG TARGETARCH
COPY images/mira-ibsim/dist/${TARGETARCH}/mira-ibfab /out/

# hadolint ignore=DL3006
FROM bin-${BIN} AS bins

# hadolint ignore=DL3006
FROM ${UBUNTU_IMAGE}

LABEL org.opencontainers.image.source="https://github.com/mirastacklabs-ai/clab-mira-rdma" \
      org.opencontainers.image.licenses="Apache-2.0 AND GPL-2.0-only" \
      org.opencontainers.image.description="mira-ibsim: ibsim fabric simulator, OpenSM and infiniband-diags for clab-mira-rdma labs"

# The four InfiniBand packages are pinned to the 26.04 release pocket (identical on amd64 and arm64,
# docs/findings/p6-ibsim-spike.md). DL3008 ignored for the helper packages: they float within the digest-pinned release.
# hadolint ignore=DL3008
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        ibsim-utils=0.12-1build1 libumad2sim0=0.12-1build1 opensm=3.3.23-3.1build1 infiniband-diags=61.0-2ubuntu3 \
        jq procps iputils-ping nano \
    && rm -rf /var/lib/apt/lists/*

# The preload library lives in an arch-specific dir: link it to one fixed path. The packaged ibsim-run is broken
# (hard-coded aarch64 path, typo): never use it.
RUN ln -s "$(ls /usr/lib/*/umad2sim/libumad2sim.so)" /usr/local/lib/libumad2sim.so && rm -f /usr/bin/ibsim-run

COPY --from=bins /out/mira-ibfab /usr/local/bin/mira-ibfab
COPY images/mira-ibsim/mira-ibsim-init images/mira-ibsim/mira-ibwrap images/mira-ibsim/mira-ibsim-node \
     images/mira-ibsim/mira-ibsim-ctl images/mira-ibsim/mira-sm images/mira-ibsim/mira-sm-supervisor /usr/local/sbin/
COPY images/mira-ibsim/opensm.conf images/mira-ibsim/partitions.conf /etc/opensm/
SHELL ["/bin/bash", "-o", "pipefail", "-c"]
# Every infiniband-diags tool runs through mira-ibwrap (it loads the simulator environment), so the tools work as typed.
RUN chmod 0755 /usr/local/sbin/mira-ibsim-init /usr/local/sbin/mira-ibwrap /usr/local/sbin/mira-ibsim-node \
        /usr/local/sbin/mira-ibsim-ctl /usr/local/sbin/mira-sm /usr/local/sbin/mira-sm-supervisor /usr/local/bin/mira-ibfab \
    && ln -s /usr/local/sbin/mira-ibsim-node /usr/local/bin/mira-ibsim-node \
    && ln -s /usr/local/sbin/mira-ibsim-ctl /usr/local/bin/mira-ibsim-ctl \
    && ln -s /usr/local/sbin/mira-sm /usr/local/bin/mira-sm \
    && for f in $(dpkg -L infiniband-diags | grep -E '^/usr/s?bin/[^/]+$'); do ln -sf /usr/local/sbin/mira-ibwrap "/usr/local/bin/${f##*/}"; done \
    && mkdir -p /etc/ibsim && : > /etc/opensm/root_guids

ENTRYPOINT ["/usr/local/sbin/mira-ibsim-init"]
CMD ["sleep","infinity"]
