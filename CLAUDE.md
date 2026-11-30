# clab-mira-rdma

Open-source, laptop-runnable Containerlab platform for learning RDMA (RoCEv2, PFC, ECN/DCQCN)
fabric design and troubleshooting for AI workloads. Real Linux RDMA stack on hosts, simulated switch silicon.

- Plan, architecture, phases and decisions D1–D7: [docs/plan.md](docs/plan.md). Read it before design work.
- Repo: `github.com/mirastacklabs-ai/clab-mira-rdma`. Status: planning, phase P0 (Foundations) next.

## Golden rule: the main session orchestrates

- The main session is the orchestrator: it dispatches, monitors and integrates subagents.
- Check every subagent that has run more than 10 minutes: progressing (not stuck or looping), healthy
  (no stray waiters/containers, no duplicate jobs), in scope (no over-engineering past its brief).
  Redirect it (SendMessage) or stop it when it isn't. Never leave one unchecked.
- Escalation: if Sonnet fails to fix the same bug twice, Opus takes over and fixes it.
- Preflight prerequisites before dispatch, and ask all at once. Never watch blind: waiters exit on failure
  markers (`FAIL|ERROR|level=fatal|exit [1-9]`) or job death. Infra jobs: check every 5 min. Blocked
  subagents report at once and stop.
- Open questions: ask with the question tool (AskUserQuestion), 2–4 options each, recommended option first and
  labelled "(Recommended)", one-line trade-off per option; batch up to 4. Record answers in plan §14.

## Decisions (see plan §14)

- `swd/` data plane: **Rust + AF_XDP**. `cli/`: **Go**. eBPF in `rp/`: C (libbpf).
- Switch config schema: **SONiC-like**. Show commands mimic real NOS output; no vendor trademarks.
- Default scale: **1 Gb/s sim = 400G real**, buffers/thresholds scaled to match.
- Telemetry: **VictoriaMetrics + Grafana** as lab nodes (PromQL; exporters expose `/metrics`).
- Platforms: Linux amd64/arm64 + macOS Apple Silicon via VM. **No Windows.**
- Target: **v1.0, full scope**, about 3.5–4 months; v0.x are internal milestones. Solo + subagents: work the
  current phase; ideas outside the plan go to the roadmap parking lot.

## Layout

`images/` container images · `swd/` Rust DP · `rp/` DCQCN reaction point · `cli/` Go `mira` CLI ·
`traffic/` · `gui/` · `labs/` (M0–M10) · `kernel/` DKMS rxe · `vm/` macOS VM image ·
`validation/` golden scenarios · `docs/` mkdocs-material. Full tree: plan §7.

## Containers only: install nothing on the host

Every build, test, lint and doc preview runs in a container on Colima's Docker runtime (aarch64).
Approved host exceptions (plan D11): `qemu` and `lima-additional-guestagents` via Homebrew, for the emulated x86_64 lab VM.
Pin exact image tags once `rust-toolchain.toml` / `go.mod` exist; `rust:1` / `golang:1` until then.

```sh
# Rust (swd/)
docker run --rm -v "$PWD":/w -w /w/swd -v mira-cargo:/usr/local/cargo/registry rust:1 cargo test
docker run --rm -v "$PWD":/w -w /w/swd -v mira-cargo:/usr/local/cargo/registry rust:1 \
  sh -c 'rustup component add clippy rustfmt && cargo fmt --check && cargo clippy -- -D warnings'
# Go (cli/)
docker run --rm -v "$PWD":/w -w /w/cli -v mira-gomod:/go/pkg/mod golang:1 go test ./...
docker run --rm -v "$PWD":/w -w /w/cli golangci/golangci-lint:latest golangci-lint run
# Lint Dockerfiles / shell / markdown
docker run --rm -i hadolint/hadolint < images/<name>/Dockerfile
docker run --rm -v "$PWD":/mnt -w /mnt koalaman/shellcheck:stable <script.sh>
docker run --rm -v "$PWD":/w -w /w davidanson/markdownlint-cli2 "**/*.md"
# Docs preview (needs mkdocs.yml) -> http://localhost:8000
docker run --rm -p 8000:8000 -v "$PWD":/docs squidfunk/mkdocs-material serve -a 0.0.0.0:8000
# Multi-arch image build
docker buildx build --platform linux/arm64,linux/amd64 -t ghcr.io/mirastacklabs-ai/<name>:dev images/<name>
```

eBPF (`rp/`) needs clang/libbpf: add an `images/dev/` toolchain image when `rp/` work starts; do not
install clang on the host.

## Running labs (kernel modules required)

- **Colima `default` profile: builds and lint only.** It has no RDMA modules.
- **Labs run in the Colima `mira` profile** (8 CPU, 16 GiB) or on a Linux host that passes `mira doctor`.
- **rxe needs kernel >= 7.1.** rxe netns support landed upstream in 7.1; on 6.8 and 7.0 rxe passes no data
  between containers, while siw works. See [docs/findings/p0-rdma-on-colima.md](docs/findings/p0-rdma-on-colima.md).
- `colima start/restart -p mira` flips the active docker context to `colima-mira`. Run
  `docker context use colima` afterwards, or always pass `--context`.
- Lab VM setup and checks: `vm/colima/mira-vm.sh up|status`. Build the image with
  `make DOCKER="docker --context colima-mira" image-mira-host`, then run `make smoke-p0` (rxe + siw end to end).
- Always tear down: `containerlab destroy -t <topo> --cleanup`. Never leave lab containers or veths behind;
  check `docker ps` after every lab/test run.

## Testing rules

- Unit tests (MMU, PFC state machine, WRED, ETS, DCQCN math) are pure and property-based: no network,
  no kernel modules.
- Integration/lab tests create throwaway labs with unique names and destroy them on exit, pass or fail.
- Every lab's `solution` must pass its own `mira lab check` on amd64 and arm64 (CI gate).
- Each lab ships a "what's real vs modelled" note. Never claim fidelity the sim doesn't have.

## Licensing (plan §11)

- Apache-2.0 by default. **GPL-2.0** for `rp/` eBPF programs, `kernel/`, and the ns-3 port. Put an SPDX header
  on every source file.
- Contributions under DCO: `git commit -s`.

## Secrets and git

- Secrets (GHCR tokens, cosign keys) go only in gitignored `.env.local`. Never in images, labs or CI files.
- Stage files by name. No `git add .` / `-A`. Branch off `main` for changes; confirm before pushing.

## Long-running jobs

Image builds, VM builds and lab CI get at most ONE background waiter. It must exit on failure or job death:
`until grep -qE "^(OK|FAIL)" log || ! pgrep -f <job>; do sleep 30; done`. Include this in every subagent brief.
