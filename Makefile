# clab-mira-rdma developer targets. Everything runs in containers: install nothing on the host.
# Override DOCKER for another context, e.g. `make DOCKER="docker --context colima" lint`.

DOCKER           ?= docker

GO_VERSION       ?= 1.26.11
GO_IMAGE         ?= golang:$(GO_VERSION)
COMMIT           ?= $(shell git rev-parse HEAD 2>/dev/null || echo none)
BUILD_DATE       ?= $(shell git log -1 --format=%cI 2>/dev/null || echo unknown)
GO_LICENSES      ?= github.com/google/go-licenses@v1.6.0
VERSION          ?= $(shell git describe --tags --always --dirty 2>/dev/null || echo dev)
GOLANGCI_IMAGE   ?= golangci/golangci-lint:v2.15.0
RUST_IMAGE       ?= rust:1.100.0
MDLINT_IMAGE     ?= davidanson/markdownlint-cli2:v0.24.2
HADOLINT_IMAGE   ?= hadolint/hadolint:v2.15.1
SHELLCHECK_IMAGE ?= koalaman/shellcheck:v0.11.0
# Docs image = pinned mkdocs-material (images/dev/docs/Dockerfile); also runs the wiki generator (python3).
DOCS_IMAGE       ?= mira-dev-docs:local
# goreleaser v2.20.5 (syft 1.57.2, cosign), pinned by digest. The image bundles a newer Go, so the snapshot pins
# GOTOOLCHAIN=go$(GO_VERSION) (= `go` in cli/go.mod, keep in sync); release.yml gets the same Go from setup-go.
GORELEASER_IMAGE ?= goreleaser/goreleaser:v2.20.5@sha256:f7b88afd5a1bcb05c66068df2dd64b08a217587798d5d213d0bbc19029024b80
ACTIONLINT_IMAGE ?= rhysd/actionlint:1.7.12@sha256:b1934ee5f1c509618f2508e6eb47ee0d3520686341fec936f3b79331f9315667

GO_TARGETS       := linux/amd64 linux/arm64 darwin/arm64
DOCS_PORT        ?= 8000

UID_GID          := $(shell id -u):$(shell id -g)
# Named volumes keep module/build caches between runs (/go is world-writable in the golang image).
GO_RUN           = $(DOCKER) run --rm --user $(UID_GID) -e HOME=/tmp -e GOPATH=/go -e GOCACHE=/go/cache \
                   -v mira-go:/go -v "$(CURDIR)":/w -w /w/cli
RUST_RUN         = $(DOCKER) run --rm --user $(UID_GID) -e HOME=/tmp -e CARGO_HOME=/usr/local/cargo \
                   -e RUSTUP_HOME=/usr/local/rustup -v mira-cargo:/usr/local/cargo -v mira-rustup:/usr/local/rustup \
                   -v "$(CURDIR)":/w -w /w/swd
# eBPF toolchain image (images/dev/rust-bpf): only for swd-build. Rustup stays in the image; only the cargo cache is a volume.
RUST_BPF_IMAGE   ?= mira-dev-rust-bpf:local
RUST_BPF_RUN     = $(DOCKER) run --rm --user $(UID_GID) -e HOME=/tmp -v mira-cargo-bpf:/usr/local/cargo \
                   -v "$(CURDIR)":/w -w /w/swd

.DEFAULT_GOAL := help
.PHONY: help lint lint-md lint-docker lint-sh go-test go-lint go-build go-vet-darwin release-snapshot third-party-notices lint-actions rust-test rust-lint dev-image-rust-bpf swd-build swd-dist image-mira-switch docs-serve docs-build docs-ref docs-image wiki wiki-test clean-cache _need-cli

help: ## Show this help
	@awk 'BEGIN{FS=":.*## "} /^[a-zA-Z_-]+:.*## /{printf "  \033[36m%-12s\033[0m %s\n",$$1,$$2}' $(MAKEFILE_LIST)

lint: lint-md lint-docker lint-sh ## Run all repo-wide linters (markdown, Dockerfiles, shell)

lint-md: ## Lint all Markdown (markdownlint-cli2, config .markdownlint-cli2.yaml)
	$(DOCKER) run --rm --user $(UID_GID) -v "$(CURDIR)":/w -w /w $(MDLINT_IMAGE) "**/*.md"

lint-docker: ## Lint images/**/Dockerfile with hadolint (no-op if none)
	@files="$$(find images -name 'Dockerfile*' -type f 2>/dev/null)"; \
	if [ -z "$$files" ]; then echo "lint-docker: no Dockerfiles under images/, skipping"; else \
	$(DOCKER) run --rm -v "$(CURDIR)":/w -w /w $(HADOLINT_IMAGE) hadolint $$files; fi

lint-sh: ## Lint shell scripts with shellcheck (no-op if none)
	@files="$$(git ls-files -co --exclude-standard '*.sh')"; \
	if [ -z "$$files" ]; then echo "lint-sh: no *.sh files, skipping"; else \
	$(DOCKER) run --rm -v "$(CURDIR)":/mnt -w /mnt $(SHELLCHECK_IMAGE) $$files; fi

go-test: _need-cli ## Run Go tests in cli/ and gui/
	$(GO_RUN) $(GO_IMAGE) go test ./...
	$(GO_RUN) -w /w/gui $(GO_IMAGE) go test ./...

go-lint: _need-cli ## Run golangci-lint in cli/
	$(DOCKER) run --rm --user $(UID_GID) -e HOME=/tmp -e GOPATH=/tmp/go -e GOCACHE=/tmp/gocache \
	  -e GOLANGCI_LINT_CACHE=/tmp/golangci -v "$(CURDIR)":/w -w /w/cli $(GOLANGCI_IMAGE) golangci-lint run

go-build: _need-cli ## Cross-compile mira (linux/amd64, linux/arm64, darwin/arm64) into cli/bin/
	@test -d cli/cmd/mira || { echo "go-build: cli/cmd/mira does not exist yet (main package not created)"; exit 1; }
	@for t in $(GO_TARGETS); do os=$${t%/*}; arch=$${t#*/}; echo "build mira-$$os-$$arch"; \
	  $(GO_RUN) -e CGO_ENABLED=0 -e GOOS=$$os -e GOARCH=$$arch $(GO_IMAGE) \
	  go build -trimpath -buildvcs=false -ldflags "-s -w -X main.version=$(VERSION) -X main.commit=$(COMMIT) -X main.date=$(BUILD_DATE)" -o bin/mira-$$os-$$arch ./cmd/mira || exit 1; done

third-party-notices: _need-cli ## Regenerate THIRD_PARTY_NOTICES (licenses of mira's Go dependencies, pinned go-licenses)
	$(GO_RUN) -e CGO_ENABLED=0 $(GO_IMAGE) sh -ec 'go run $(GO_LICENSES) save ./cmd/mira --save_path=/tmp/lic \
	  --ignore github.com/mirastacklabs-ai/clab-mira-rdma && cd /tmp/lic && { \
	  echo "Third-party software in mira (generated by make third-party-notices; mira itself is Apache-2.0, see LICENSE)."; \
	  find . -type f | LC_ALL=C sort | while read -r f; do echo; echo "================================================================"; \
	  echo "$${f#./}"; echo "================================================================"; cat "$$f"; done; \
	  for f in /w/cli/internal/panel/static/fonts/OFL-*.txt; do echo; echo "================================================================"; \
	  echo "fonts (panel): $$(basename "$$f")"; echo "================================================================"; cat "$$f"; done; } > /w/THIRD_PARTY_NOTICES'

release-snapshot: _need-cli ## Dry-run the mira release (goreleaser snapshot: 3 archives, checksums, SBOMs; no signing, no publishing) into dist/ (gitignored; `rm -rf dist`)
	$(DOCKER) run --rm --user $(UID_GID) -e HOME=/tmp -e GOPATH=/go -e GOCACHE=/go/cache -e GOFLAGS=-buildvcs=false \
	  -e GOTOOLCHAIN=go$(GO_VERSION) \
	  -v mira-go:/go -v "$(CURDIR)":/w -w /w $(GORELEASER_IMAGE) release --snapshot --clean --skip=sign,publish

lint-actions: ## Lint GitHub workflows with actionlint
	$(DOCKER) run --rm -v "$(CURDIR)":/w -w /w $(ACTIONLINT_IMAGE) -color

go-vet-darwin: _need-cli ## Run go vet for GOOS=darwin (compiles the !linux stubs)
	$(GO_RUN) -e CGO_ENABLED=0 -e GOOS=darwin $(GO_IMAGE) go vet ./...

rust-test: ## Run cargo test in swd/ (no-op if swd/Cargo.toml is absent)
	@if [ ! -f swd/Cargo.toml ]; then echo "rust-test: swd/Cargo.toml absent, skipping"; else \
	$(RUST_RUN) $(RUST_IMAGE) cargo test; fi

rust-lint: ## Run cargo fmt --check and clippy in swd/ (no-op if swd/Cargo.toml is absent)
	@if [ ! -f swd/Cargo.toml ]; then echo "rust-lint: swd/Cargo.toml absent, skipping"; else \
	$(RUST_RUN) $(RUST_IMAGE) sh -c 'rustup component add clippy rustfmt && cargo fmt --check && cargo clippy --all-targets -- -D warnings'; fi

dev-image-rust-bpf: ## Build the pinned eBPF toolchain image (mira-dev-rust-bpf:local, images/dev/rust-bpf)
	$(DOCKER) build -t $(RUST_BPF_IMAGE) images/dev/rust-bpf

swd-build: ## Build the XDP object (nightly, bpfel) and release binaries for the local arch into swd/target/ (needs dev-image-rust-bpf)
	$(RUST_BPF_RUN) $(RUST_BPF_IMAGE) sh -ec 'cd swd-ebpf && CARGO_TARGET_DIR=/w/swd/target/ebpf cargo +"$$MIRA_BPF_NIGHTLY" build --release; \
	  cp /w/swd/target/ebpf/bpfel-unknown-none/release/swd-ebpf /w/swd/target/swd-xdp.o; \
	  cd .. && SWD_EBPF_OBJ=/w/swd/target/swd-xdp.o cargo build --release'

# mira-swd release binaries per arch under swd/target/dist/<arch>/ (amd64 is cross-compiled on an arm64 host).
# The XDP object is arch-independent and embedded in the binary.
swd-dist: ## Build mira-swd for linux/arm64 and linux/amd64 into swd/target/dist/ (needs dev-image-rust-bpf)
	$(RUST_BPF_RUN) $(RUST_BPF_IMAGE) sh -ec 'cd swd-ebpf && CARGO_TARGET_DIR=/w/swd/target/ebpf cargo +"$$MIRA_BPF_NIGHTLY" build --release; \
	  cp /w/swd/target/ebpf/bpfel-unknown-none/release/swd-ebpf /w/swd/target/swd-xdp.o; cd ..; \
	  export SWD_EBPF_OBJ=/w/swd/target/swd-xdp.o; \
	  if [ "$$(uname -m)" = aarch64 ]; then \
	    cargo build --release -p mira-swd -p mira-cli && mkdir -p target/dist/arm64 && cp target/release/mira-swd target/release/mira-cli target/dist/arm64/ \
	    && cargo build --release -p mira-swd -p mira-cli --target x86_64-unknown-linux-gnu && mkdir -p target/dist/amd64 \
	    && cp target/x86_64-unknown-linux-gnu/release/mira-swd target/x86_64-unknown-linux-gnu/release/mira-cli target/dist/amd64/; \
	  else \
	    cargo build --release -p mira-swd -p mira-cli && mkdir -p target/dist/amd64 && cp target/release/mira-swd target/release/mira-cli target/dist/amd64/; \
	  fi'

# Host PFC agent (rp/, plan D28): C + libbpf, built in images/dev/bpf-c. The BPF object is built once; the userspace tools
# are built for both arches with a cross compiler (never under QEMU) and staged for the mira-host image.
BPF_C_IMAGE ?= mira-dev-bpf-c:local
BPF_C_RUN    = $(DOCKER) run --rm --user $(UID_GID) -e HOME=/tmp -v "$(CURDIR)":/w -w /w/rp/pfc $(BPF_C_IMAGE)

.PHONY: dev-image-bpf-c rp-build rp-test

dev-image-bpf-c: ## Build the pinned C/eBPF toolchain image (mira-dev-bpf-c:local, images/dev/bpf-c)
	$(DOCKER) build -t $(BPF_C_IMAGE) images/dev/bpf-c

.PHONY: rp-dist-colima host-exporter-dist
host-exporter-dist: _need-cli ## Cross-compile mira-host-exporter (static, linux/arm64+amd64) into images/mira-host/rp-dist/<arch>/ (D64)
	@for a in arm64 amd64; do mkdir -p images/mira-host/rp-dist/$$a; echo "build mira-host-exporter-$$a"; \
	  $(GO_RUN) -e CGO_ENABLED=0 -e GOOS=linux -e GOARCH=$$a $(GO_IMAGE) \
	  go build -trimpath -buildvcs=false -ldflags "-s -w" -o ../images/mira-host/rp-dist/$$a/mira-host-exporter ./cmd/mira-host-exporter || exit 1; done

rp-dist-colima: override DOCKER = docker --context colima
rp-dist-colima: dev-image-bpf-c rp-build

rp-build: host-exporter-dist ## Build mira-pfcd + mira-dcb + pfc.bpf.o + mira-rpd + mira-dcqcn + dcqcn.bpf.o for arm64 and amd64 into rp/pfc/build/<arch>/ and images/mira-host/rp-dist/<arch>/ (needs dev-image-bpf-c)
	$(BPF_C_RUN) sh -ec 'rm -rf build; make bpf; make user ARCH=arm64; make user ARCH=amd64; \
	  for a in arm64 amd64; do mkdir -p /w/images/mira-host/rp-dist/$$a; done; \
	  cd /w/rp/dcqcn; rm -rf build; make -f bpf.mk bpf; make -f bpf.mk user ARCH=arm64; make -f bpf.mk user ARCH=amd64; \
	  for a in arm64 amd64; do cp /w/rp/pfc/build/$$a/* /w/rp/dcqcn/build/$$a/* /w/images/mira-host/rp-dist/$$a/; done'

rp-test: ## Unit + property tests of rp/dcqcn (DCQCN math, fluid model, CNP + ICRC, QP table parser) in the bpf-c image; builds into /tmp, leaves nothing behind
	$(BPF_C_RUN) sh -c 'cd /w/rp/dcqcn && make test'

.PHONY: traffic-test
traffic-test: ## Pure-logic tests of traffic/ (schedules, statistics, JSON, CLI, control wire format; ASan + UBSan) in the bpf-c image; leaves nothing behind
	$(BPF_C_RUN) sh -c 'cd /w/traffic && make test'

MIRA_SWITCH_IMAGE ?= ghcr.io/mirastacklabs-ai/mira-switch:dev

image-mira-switch: ## Build mira-switch from prebuilt binaries (run swd-dist first; DOCKER="docker --context colima-mira[-amd64]")
	$(DOCKER) build -f images/mira-switch/Dockerfile --build-arg BIN=prebuilt -t $(MIRA_SWITCH_IMAGE) .

docs-image: ## Build the docs image (mkdocs-material)
	$(DOCKER) build -q -t $(DOCS_IMAGE) images/dev/docs >/dev/null

docs-serve: docs-image ## Preview docs at http://localhost:8000
	$(DOCKER) run --rm --user $(UID_GID) -p $(DOCS_PORT):8000 -v "$(CURDIR)":/docs $(DOCS_IMAGE) serve -a 0.0.0.0:8000

docs-build: docs-image ## Build docs into site/ with --strict
	$(DOCKER) run --rm --user $(UID_GID) -v "$(CURDIR)":/docs $(DOCS_IMAGE) build --strict

WIKI_RUN = $(DOCKER) run --rm --user $(UID_GID) -e HOME=/tmp -v "$(CURDIR)":/docs -w /docs --entrypoint python3 $(DOCS_IMAGE)

wiki-test: docs-image ## Unit tests of the wiki generator (tools/wiki)
	$(WIKI_RUN) -B -m unittest discover -s tools/wiki -t tools/wiki -v

wiki: docs-image ## Generate the GitHub wiki pages from docs/ into wiki/ (fails on a broken link, anchor, include or image)
	$(WIKI_RUN) -B tools/wiki/build_wiki.py --out wiki --ref "$(VERSION)" --commit "$(shell git rev-parse --short HEAD 2>/dev/null)"

docs-ref: _need-cli ## Regenerate docs/reference/cli.md from the cobra command tree (commit the result)
	$(GO_RUN) $(GO_IMAGE) go run ./cmd/mira gen-docs /w/docs/reference

clean-cache: ## Remove the named cache volumes (mira-go, mira-cargo, mira-rustup, mira-cargo-bpf)
	-$(DOCKER) volume rm mira-go mira-cargo mira-rustup mira-cargo-bpf

_need-cli:
	@test -f cli/go.mod || { echo "cli/go.mod not found: the Go CLI has not been created yet"; exit 1; }

MIRA_HOST_IMAGE ?= ghcr.io/mirastacklabs-ai/mira-host:dev

.PHONY: image-mira-host image-push smoke-p0 smoke-all hooks
.PHONY: ibfab-dist ibfab-dist-colima image-mira-ibsim

# Context is the repo root (rp/ is reachable for BIN=build). Local builds use the prebuilt, cross-compiled rp/pfc binaries.
HOST_BUILD = -f images/mira-host/Dockerfile --build-arg BIN=prebuilt -t $(MIRA_HOST_IMAGE) .

image-mira-host: ## Build the mira-host image for the local arch from `make rp-build` output (DOCKER="docker --context colima-mira")
	$(DOCKER) build $(HOST_BUILD)

# mira-ibsim (P6, D77): the simulated InfiniBand fabric image. mira-ibfab is cross-compiled once on the `colima` context
# (static Go, no QEMU) into images/mira-ibsim/dist/<arch>/; every VM then builds the image from it (BIN=prebuilt).
MIRA_IBSIM_IMAGE ?= ghcr.io/mirastacklabs-ai/mira-ibsim:dev
IBSIM_BUILD = -f images/mira-ibsim/Dockerfile --build-arg BIN=prebuilt -t $(MIRA_IBSIM_IMAGE) .

ibfab-dist: _need-cli ## Cross-compile mira-ibfab (static, linux/arm64+amd64) into images/mira-ibsim/dist/<arch>/
	@for a in arm64 amd64; do mkdir -p images/mira-ibsim/dist/$$a; echo "build mira-ibfab-$$a"; \
	  $(GO_RUN) -e CGO_ENABLED=0 -e GOOS=linux -e GOARCH=$$a $(GO_IMAGE) \
	  go build -trimpath -buildvcs=false -ldflags "-s -w" -o ../images/mira-ibsim/dist/$$a/mira-ibfab ./cmd/mira-ibfab || exit 1; done

ibfab-dist-colima: override DOCKER = docker --context colima
ibfab-dist-colima: ibfab-dist

image-mira-ibsim: ibfab-dist-colima ## Build the mira-ibsim image for the local arch (DOCKER="docker --context colima-mira[-amd64]")
	$(DOCKER) build $(IBSIM_BUILD)

IMAGE_REPOS ?= ghcr.io/mirastacklabs-ai/mira-host docker.io/mirastack/mira-host
BUILDER     ?= mira-multiarch

image-push: dev-image-bpf-c rp-build ## Multi-arch push of mira-host to GHCR and Docker Hub (TAG=0.1.0-dev1, never edge/latest; needs docker login)
	@case "$(TAG)" in \
	  "") echo "image-push: TAG is required, e.g. make image-push TAG=0.1.0-dev1 (CI publishes edge, latest and releases)"; exit 1;; \
	  edge|latest) echo "image-push: TAG=$(TAG) is reserved for CI; pick another tag"; exit 1;; \
	esac
	@$(DOCKER) buildx inspect $(BUILDER) >/dev/null 2>&1 || $(DOCKER) buildx create --name $(BUILDER) --driver docker-container >/dev/null
	@# QEMU binfmt is installed inside the Docker VM (privileged container), not on the host; no-op if present.
	$(DOCKER) run --rm --privileged tonistiigi/binfmt:latest --install arm64,amd64 >/dev/null
	$(DOCKER) buildx build --builder $(BUILDER) --platform linux/amd64,linux/arm64 \
	  $(foreach r,$(IMAGE_REPOS),-t $(r):$(TAG)) --provenance=mode=max --sbom=true --push --build-arg BIN=prebuilt -f images/mira-host/Dockerfile .

smoke-p0: ## Run the P0 smoke lab (rxe and siw) in the mira VM
	labs/p0-smoke/smoke.sh

SMOKE_ARCHES ?= aarch64 x86_64
MIRA_ARCH    ?= aarch64
HOST_OS      := $(shell uname -s | tr '[:upper:]' '[:lower:]')
HOST_ARCH    := $(shell uname -m | sed -e 's/^aarch64$$/arm64/' -e 's/^x86_64$$/amd64/')
MIRA_BIN     := cli/bin/mira-$(HOST_OS)-$(HOST_ARCH)

.PHONY: mira-host-bin mira-mcp-it-bin labs-verify mcp-it

# D21: swd binaries for both arches are cross-compiled once in the arm64 dev image on the `colima` context (no Rust
# under QEMU); each VM then builds mira-switch from them (BIN=prebuilt).
# A prerequisite (not a recursive make call) keeps `make -n` dry.
.PHONY: swd-dist-colima swd-it rp-it obs-it traffic-it
swd-dist-colima: override DOCKER = docker --context colima
swd-dist-colima: dev-image-rust-bpf swd-dist

SWITCH_BUILD = -f images/mira-switch/Dockerfile --build-arg BIN=prebuilt -t $(MIRA_SWITCH_IMAGE) .

mira-host-bin: _need-cli ## Build only the mira binary for this host (cli/bin/mira-<os>-<arch>), used by the labs gate
	@test -d cli/cmd/mira || { echo "mira-host-bin: cli/cmd/mira does not exist yet"; exit 1; }
	@echo "build mira-$(HOST_OS)-$(HOST_ARCH)"
	$(GO_RUN) -e CGO_ENABLED=0 -e GOOS=$(HOST_OS) -e GOARCH=$(HOST_ARCH) $(GO_IMAGE) \
	  go build -trimpath -buildvcs=false -ldflags "-s -w -X main.version=$(VERSION)" -o bin/mira-$(HOST_OS)-$(HOST_ARCH) ./cmd/mira

mira-mcp-it-bin: _need-cli ## Build the dev-only MCP gate client for this host (cli/bin/mira-mcp-it-<os>-<arch>); never released
	$(GO_RUN) -e CGO_ENABLED=0 -e GOOS=$(HOST_OS) -e GOARCH=$(HOST_ARCH) $(GO_IMAGE) \
	  go build -trimpath -buildvcs=false -o bin/mira-mcp-it-$(HOST_OS)-$(HOST_ARCH) ./cmd/mira-mcp-it

labs-verify: mira-host-bin swd-dist-colima rp-dist-colima ibfab-dist-colima ## Build mira-host, mira-switch and mira-ibsim in one lab VM (MIRA_ARCH=aarch64|x86_64) and run `mira lab verify --all` there
	@command -v colima >/dev/null || { echo "labs-verify: colima not found on PATH"; exit 1; }; \
	case "$(MIRA_ARCH)" in aarch64) p=mira;; x86_64) p=mira-amd64;; *) echo "labs-verify: unknown MIRA_ARCH $(MIRA_ARCH)"; exit 2;; esac; \
	echo "=== labs-verify: $(MIRA_ARCH) (profile $$p) ==="; \
	env -u MIRA_PROFILE MIRA_ARCH=$(MIRA_ARCH) vm/colima/mira-vm.sh up \
	  && docker --context colima-$$p build $(HOST_BUILD) \
	  && docker --context colima-$$p build $(SWITCH_BUILD) \
	  && docker --context colima-$$p build $(IBSIM_BUILD) \
	  && MIRA_HOST_IMAGE=$(MIRA_HOST_IMAGE) MIRA_SWITCH_IMAGE=$(MIRA_SWITCH_IMAGE) MIRA_IBSIM_IMAGE=$(MIRA_IBSIM_IMAGE) $(MIRA_BIN) lab verify --all --verbose --context colima-$$p

swd-it: swd-dist-colima rp-dist-colima ## swd component tests (ETS, strict, ECN, tail drops) in one lab VM (MIRA_ARCH=aarch64|x86_64)
	@case "$(MIRA_ARCH)" in aarch64) p=mira;; x86_64) p=mira-amd64;; *) echo "swd-it: unknown MIRA_ARCH $(MIRA_ARCH)"; exit 2;; esac; \
	env -u MIRA_PROFILE MIRA_ARCH=$(MIRA_ARCH) vm/colima/mira-vm.sh up \
	  && docker --context colima-$$p build $(HOST_BUILD) \
	  && docker --context colima-$$p build $(SWITCH_BUILD) \
	  && env -u MIRA_PROFILE MIRA_ARCH=$(MIRA_ARCH) DOCKER="docker --context colima-$$p" validation/p2-switch/swd-it.sh

rp-it: swd-dist-colima rp-dist-colima ## rp component tests (CE -> CNP, interval filter, rate cut and recovery, ECT) in one lab VM (MIRA_ARCH=aarch64|x86_64)
	@case "$(MIRA_ARCH)" in aarch64) p=mira;; x86_64) p=mira-amd64;; *) echo "rp-it: unknown MIRA_ARCH $(MIRA_ARCH)"; exit 2;; esac; \
	env -u MIRA_PROFILE MIRA_ARCH=$(MIRA_ARCH) vm/colima/mira-vm.sh up \
	  && docker --context colima-$$p build $(HOST_BUILD) \
	  && docker --context colima-$$p build $(SWITCH_BUILD) \
	  && env -u MIRA_PROFILE MIRA_ARCH=$(MIRA_ARCH) DOCKER="docker --context colima-$$p" validation/p4-dcqcn/rp-it.sh

obs-it: mira-host-bin swd-dist-colima rp-dist-colima ## P5 telemetry gate: M3 with VictoriaMetrics + Grafana, assertions through Grafana and the lab panel, in one lab VM (MIRA_ARCH=aarch64|x86_64)
	@case "$(MIRA_ARCH)" in aarch64) p=mira;; x86_64) p=mira-amd64;; *) echo "obs-it: unknown MIRA_ARCH $(MIRA_ARCH)"; exit 2;; esac; \
	env -u MIRA_PROFILE MIRA_ARCH=$(MIRA_ARCH) vm/colima/mira-vm.sh up \
	  && docker --context colima-$$p build $(HOST_BUILD) \
	  && docker --context colima-$$p build $(SWITCH_BUILD) \
	  && env -u MIRA_PROFILE MIRA_ARCH=$(MIRA_ARCH) MIRA_BIN=$(CURDIR)/$(MIRA_BIN) DOCKER="docker --context colima-$$p" validation/p5-obs/obs-it.sh

traffic-it: swd-dist-colima rp-dist-colima ## P6 traffic gate: every mira-traffic pattern once on a 4-host lossless fabric (JSON sanity, no hang on a missing rank) in one lab VM (MIRA_ARCH=aarch64|x86_64)
	@case "$(MIRA_ARCH)" in aarch64) p=mira;; x86_64) p=mira-amd64;; *) echo "traffic-it: unknown MIRA_ARCH $(MIRA_ARCH)"; exit 2;; esac; \
	env -u MIRA_PROFILE MIRA_ARCH=$(MIRA_ARCH) vm/colima/mira-vm.sh up \
	  && docker --context colima-$$p build $(HOST_BUILD) \
	  && docker --context colima-$$p build $(SWITCH_BUILD) \
	  && env -u MIRA_PROFILE MIRA_ARCH=$(MIRA_ARCH) DOCKER="docker --context colima-$$p" validation/p6-traffic/traffic-it.sh

mcp-it: mira-host-bin mira-mcp-it-bin ## P8 tutor gate: `mira mcp` drives m0 through the tutor tools (start, check, hint, show, demo, redo, stop, resume) in one lab VM (MIRA_ARCH=aarch64|x86_64)
	@case "$(MIRA_ARCH)" in aarch64) p=mira;; x86_64) p=mira-amd64;; *) echo "mcp-it: unknown MIRA_ARCH $(MIRA_ARCH)"; exit 2;; esac; \
	env -u MIRA_PROFILE MIRA_ARCH=$(MIRA_ARCH) vm/colima/mira-vm.sh up \
	  && docker --context colima-$$p build $(HOST_BUILD) \
	  && env -u MIRA_PROFILE MIRA_ARCH=$(MIRA_ARCH) MIRA_BIN=$(CURDIR)/$(MIRA_BIN) MIRA_MCP_IT_BIN=$(CURDIR)/cli/bin/mira-mcp-it-$(HOST_OS)-$(HOST_ARCH) DOCKER="docker --context colima-$$p" validation/p8-tutor/mcp-it.sh

smoke-all: mira-host-bin mira-mcp-it-bin swd-dist-colima rp-dist-colima ibfab-dist-colima ## Per existing lab VM, legs in parallel: build mira-host, mira-switch and mira-ibsim, P0 smoke, swd-it, rp-it, obs-it, traffic-it, mcp-it, `mira lab verify --all` (SMOKE_ARCHES, SMOKE_ALLOW_EMPTY=1; logs in .smoke/)
	@command -v colima >/dev/null || { echo "smoke-all: colima not found on PATH"; exit 1; }; \
	rc=0; ran=0; summary=""; legs=""; mkdir -p .smoke; \
	leg() { a=$$1; p=$$2; r=.smoke/$$a.res; printf "" > $$r; \
	  if env -u MIRA_PROFILE MIRA_ARCH=$$a vm/colima/mira-vm.sh up \
	     && docker --context colima-$$p build $(HOST_BUILD) \
	     && docker --context colima-$$p build $(SWITCH_BUILD) \
	     && docker --context colima-$$p build $(IBSIM_BUILD) \
	     && env -u MIRA_PROFILE DOCKER="docker --context colima-$$p" labs/p0-smoke/smoke.sh; \
	  then echo "$$a smoke: PASS" >> $$r; \
	    if env -u MIRA_PROFILE MIRA_ARCH=$$a DOCKER="docker --context colima-$$p" validation/p2-switch/swd-it.sh; \
	    then echo "$$a swd-it: PASS" >> $$r; else echo "$$a swd-it: FAIL" >> $$r; fi; \
	    if env -u MIRA_PROFILE MIRA_ARCH=$$a DOCKER="docker --context colima-$$p" validation/p4-dcqcn/rp-it.sh; \
	    then echo "$$a rp-it: PASS" >> $$r; else echo "$$a rp-it: FAIL" >> $$r; fi; \
	    if env -u MIRA_PROFILE MIRA_ARCH=$$a MIRA_BIN=$(CURDIR)/$(MIRA_BIN) DOCKER="docker --context colima-$$p" validation/p5-obs/obs-it.sh; \
	    then echo "$$a obs-it: PASS" >> $$r; else echo "$$a obs-it: FAIL" >> $$r; fi; \
	    if env -u MIRA_PROFILE MIRA_ARCH=$$a DOCKER="docker --context colima-$$p" validation/p6-traffic/traffic-it.sh; \
	    then echo "$$a traffic-it: PASS" >> $$r; else echo "$$a traffic-it: FAIL" >> $$r; fi; \
	    if env -u MIRA_PROFILE MIRA_ARCH=$$a MIRA_BIN=$(CURDIR)/$(MIRA_BIN) MIRA_MCP_IT_BIN=$(CURDIR)/cli/bin/mira-mcp-it-$(HOST_OS)-$(HOST_ARCH) DOCKER="docker --context colima-$$p" validation/p8-tutor/mcp-it.sh; \
	    then echo "$$a mcp-it: PASS" >> $$r; else echo "$$a mcp-it: FAIL" >> $$r; fi; \
	    if MIRA_HOST_IMAGE=$(MIRA_HOST_IMAGE) MIRA_SWITCH_IMAGE=$(MIRA_SWITCH_IMAGE) MIRA_IBSIM_IMAGE=$(MIRA_IBSIM_IMAGE) $(MIRA_BIN) lab verify --all --verbose --context colima-$$p; \
	    then echo "$$a labs:  PASS" >> $$r; else echo "$$a labs:  FAIL" >> $$r; fi; \
	  else echo "$$a smoke: FAIL" >> $$r; echo "$$a labs:  NOT RUN (smoke failed)" >> $$r; fi; }; \
	for a in $(SMOKE_ARCHES); do \
	  case $$a in aarch64) p=mira;; x86_64) p=mira-amd64;; *) echo "unknown arch $$a"; exit 2;; esac; \
	  st=$$(colima list 2>/dev/null | awk -v p="$$p" '$$1==p{print $$2}'); \
	  if [ -z "$$st" ]; then \
	    echo "WARN: $$a VM '$$p' not found; skipping (create it with MIRA_ARCH=$$a vm/colima/mira-vm.sh up)"; \
	    summary="$$summary$$a: SKIPPED (VM '$$p' not found)\n"; continue; fi; \
	  [ "$$st" = Running ] || echo "INFO: starting $$p ($$st); it stays running afterwards"; \
	  echo "=== smoke-all: $$a (profile $$p) started; full log .smoke/$$a.log ==="; ran=$$((ran + 1)); legs="$$legs $$a"; \
	  ( leg $$a $$p 2>&1 | tee .smoke/$$a.log | sed -u "s/^/[$$a] /" ) & \
	done; \
	wait; \
	for a in $$legs; do \
	  [ -s .smoke/$$a.res ] || { summary="$$summary$$a: FAIL (no result; see .smoke/$$a.log)\n"; rc=1; continue; }; \
	  while IFS= read -r l; do summary="$$summary$$l\n"; case $$l in *FAIL*) rc=1;; esac; done < .smoke/$$a.res; \
	done; \
	echo; echo "=== smoke-all summary === (logs: .smoke/<arch>.log)"; printf "$$summary"; \
	if [ "$$ran" -eq 0 ]; then \
	  if [ "$${SMOKE_ALLOW_EMPTY:-}" = 1 ]; then echo "WARN: no lab VM ran (SMOKE_ALLOW_EMPTY=1): nothing was tested"; \
	  else echo "ERROR: no lab VM ran: nothing was tested (set SMOKE_ALLOW_EMPTY=1 to allow)"; rc=1; fi; fi; \
	exit $$rc

hooks: ## Enable the repo git hooks (.githooks/pre-push runs smoke-all, incl. lab verify, on lab-affecting pushes)
	git config core.hooksPath .githooks
