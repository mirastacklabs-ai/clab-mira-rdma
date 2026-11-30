# clab-mira-rdma developer targets. Everything runs in containers: install nothing on the host.
# Override DOCKER for another context, e.g. `make DOCKER="docker --context colima" lint`.

DOCKER           ?= docker

GO_IMAGE         ?= golang:1.26.11
VERSION          ?= $(shell git describe --tags --always --dirty 2>/dev/null || echo dev)
GOLANGCI_IMAGE   ?= golangci/golangci-lint:v2.15.0
RUST_IMAGE       ?= rust:1.100.0
MDLINT_IMAGE     ?= davidanson/markdownlint-cli2:v0.24.2
HADOLINT_IMAGE   ?= hadolint/hadolint:v2.15.1
SHELLCHECK_IMAGE ?= koalaman/shellcheck:v0.11.0
MKDOCS_IMAGE     ?= squidfunk/mkdocs-material:9.7.7

GO_TARGETS       := linux/amd64 linux/arm64 darwin/arm64
DOCS_PORT        ?= 8000

UID_GID          := $(shell id -u):$(shell id -g)
# Named volumes keep module/build caches between runs (/go is world-writable in the golang image).
GO_RUN           = $(DOCKER) run --rm --user $(UID_GID) -e HOME=/tmp -e GOPATH=/go -e GOCACHE=/go/cache \
                   -v mira-go:/go -v "$(CURDIR)":/w -w /w/cli
RUST_RUN         = $(DOCKER) run --rm --user $(UID_GID) -e HOME=/tmp -e CARGO_HOME=/usr/local/cargo \
                   -e RUSTUP_HOME=/usr/local/rustup -v mira-cargo:/usr/local/cargo -v mira-rustup:/usr/local/rustup \
                   -v "$(CURDIR)":/w -w /w/swd

.DEFAULT_GOAL := help
.PHONY: help lint lint-md lint-docker lint-sh go-test go-lint go-build go-vet-darwin rust-test rust-lint docs-serve docs-build clean-cache _need-cli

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

go-test: _need-cli ## Run Go tests in cli/
	$(GO_RUN) $(GO_IMAGE) go test ./...

go-lint: _need-cli ## Run golangci-lint in cli/
	$(DOCKER) run --rm --user $(UID_GID) -e HOME=/tmp -e GOPATH=/tmp/go -e GOCACHE=/tmp/gocache \
	  -e GOLANGCI_LINT_CACHE=/tmp/golangci -v "$(CURDIR)":/w -w /w/cli $(GOLANGCI_IMAGE) golangci-lint run

go-build: _need-cli ## Cross-compile mira (linux/amd64, linux/arm64, darwin/arm64) into cli/bin/
	@test -d cli/cmd/mira || { echo "go-build: cli/cmd/mira does not exist yet (main package not created)"; exit 1; }
	@for t in $(GO_TARGETS); do os=$${t%/*}; arch=$${t#*/}; echo "build mira-$$os-$$arch"; \
	  $(GO_RUN) -e CGO_ENABLED=0 -e GOOS=$$os -e GOARCH=$$arch $(GO_IMAGE) \
	  go build -trimpath -buildvcs=false -ldflags "-s -w -X main.version=$(VERSION)" -o bin/mira-$$os-$$arch ./cmd/mira || exit 1; done

go-vet-darwin: _need-cli ## Run go vet for GOOS=darwin (compiles the !linux stubs)
	$(GO_RUN) -e CGO_ENABLED=0 -e GOOS=darwin $(GO_IMAGE) go vet ./...

rust-test: ## Run cargo test in swd/ (no-op if swd/Cargo.toml is absent)
	@if [ ! -f swd/Cargo.toml ]; then echo "rust-test: swd/Cargo.toml absent, skipping"; else \
	$(RUST_RUN) $(RUST_IMAGE) cargo test; fi

rust-lint: ## Run cargo fmt --check and clippy in swd/ (no-op if swd/Cargo.toml is absent)
	@if [ ! -f swd/Cargo.toml ]; then echo "rust-lint: swd/Cargo.toml absent, skipping"; else \
	$(RUST_RUN) $(RUST_IMAGE) sh -c 'rustup component add clippy rustfmt && cargo fmt --check && cargo clippy -- -D warnings'; fi

docs-serve: ## Preview docs at http://localhost:8000
	$(DOCKER) run --rm --user $(UID_GID) -p $(DOCS_PORT):8000 -v "$(CURDIR)":/docs $(MKDOCS_IMAGE) serve -a 0.0.0.0:8000

docs-build: ## Build docs into site/ with --strict
	$(DOCKER) run --rm --user $(UID_GID) -v "$(CURDIR)":/docs $(MKDOCS_IMAGE) build --strict

clean-cache: ## Remove the named cache volumes (mira-go, mira-cargo, mira-rustup)
	-$(DOCKER) volume rm mira-go mira-cargo mira-rustup

_need-cli:
	@test -f cli/go.mod || { echo "cli/go.mod not found: the Go CLI has not been created yet"; exit 1; }

MIRA_HOST_IMAGE ?= ghcr.io/mirastacklabs-ai/mira-host:dev

.PHONY: image-mira-host smoke-p0

image-mira-host: ## Build the mira-host image for the local arch (use DOCKER="docker --context colima-mira")
	$(DOCKER) build -t $(MIRA_HOST_IMAGE) images/mira-host

smoke-p0: ## Run the P0 smoke lab (rxe and siw) in the mira VM
	labs/p0-smoke/smoke.sh
