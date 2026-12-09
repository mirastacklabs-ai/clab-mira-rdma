# clab-mira-rdma

Open-source, laptop-runnable Containerlab platform for learning RDMA (RoCEv2, PFC, ECN/DCQCN)
fabric design and troubleshooting for AI workloads. Real Linux RDMA stack on hosts, simulated switch silicon.

- Plan, architecture, phases and decisions D1–D27: [docs/plan.md](docs/plan.md). Read it before design work.
- Repo: `github.com/mirastacklabs-ai/clab-mira-rdma`. **Status: v1.1.1 released (2026-12-09), P8 MCP tutor (v1.1.0) plus opencode tested; P7 (ns-3) is next to decide (D85).**
  Resume from [docs/handoff.md](docs/handoff.md).

## Golden rule: the main session orchestrates

- The main session is the orchestrator: it dispatches, monitors and integrates subagents.
- Check every subagent that has run more than 10 minutes: progressing (not stuck or looping), healthy
  (no stray waiters/containers, no duplicate jobs), in scope (no over-engineering past its brief).
  Redirect it (SendMessage) or stop it when it isn't. Never leave one unchecked.
- Escalation: if Sonnet fails to fix the same bug twice, Opus takes over and fixes it.
- Preflight prerequisites before dispatch, and ask all at once. Never watch blind: ONE waiter per job, which
  exits on failure markers (`FAIL|ERROR|level=fatal|exit [1-9]`), success or job death. Infra jobs: check
  every 5 min. Blocked subagents report at once and stop. Repeat these rules in every subagent brief.
- Open questions: ask with the question tool (AskUserQuestion), 2–4 options each, recommended option first and
  labelled "(Recommended)", one-line trade-off per option; batch up to 4. Record answers in plan §14.

## Golden rule: clean workspace

When no work is in progress locally, the workspace is clean:

- everything is committed and pushed, with no stray branches or worktrees;
- no build outputs (`cli/bin/`, `site/`, `dist/`, `wiki/`) or scratch files;
- no waiters, lab containers or session leftovers in Docker;
- lab VMs are stopped (`mira-vm.sh down`), and the docker context is `colima`.

Clean up at the end of every task, and before the user goes offline.

## Decisions (see plan §14)

- `swd/` data plane: **Rust + AF_XDP**. `cli/`: **Go**. eBPF in `rp/`: C (libbpf).
- Switch config schema: **SONiC-like**. Show commands mimic real NOS output; no vendor trademarks.
- Default scale: **1 Gb/s sim = 400G real**, buffers/thresholds scaled to match.
- Telemetry: **VictoriaMetrics + Grafana** as lab nodes (PromQL; exporters expose `/metrics`).
- Platforms: Linux amd64/arm64 + macOS Apple Silicon via Colima VMs. **No Windows.**
- Target: **v1.0, full scope**, about 3.5–4 months; v0.x are internal milestones. Solo + subagents: work the
  current phase; ideas outside the plan go to the roadmap parking lot.

## Layout

`images/` container images · `swd/` Rust DP · `rp/` DCQCN reaction point · `cli/` Go `mira` CLI ·
`traffic/` · `gui/` · `labs/` (M0–M10) · `vm/colima/` lab VM setup · `validation/` golden scenarios ·
`docs/` mkdocs-material (strict check) and the wiki source (`tools/wiki`, `make wiki`; published to the GitHub wiki, D84). Full tree: plan §7.

## Containers only: install nothing on the host

- Every build, test, lint and doc preview runs in a container on Colima's Docker runtime, via `make` (`make help`).
  On this Mac: `make DOCKER="docker --context colima" lint go-test go-build docs-build`.
- Approved host exceptions (Homebrew only): `qemu`, `lima-additional-guestagents` (x86_64 lab VM, plan D11);
  `node`, `ffmpeg`, `poppler`, `mupdf-tools` (PlatformCosmo diagrams: `pcosmo`, plan D13).
- eBPF (`rp/`) needs clang/libbpf: add an `images/dev/` toolchain image when `rp/` work starts.

## Running labs (kernel modules required)

- **Colima `default` profile: builds and lint only. Never modify it.**
- **Lab VMs:** `mira` (arm64, native) and `mira-amd64` (x86_64, QEMU), both on pinned mainline 7.3.6.
  Set up or check them with `vm/colima/mira-vm.sh up|status|down`, using `MIRA_ARCH=x86_64` for amd64.
- **rxe needs kernel >= 7.1** (netns support). siw works on 6.8+. See
  [docs/findings/p0-rdma-on-colima.md](docs/findings/p0-rdma-on-colima.md).
- `colima start/restart` flips the docker context. Run `docker context use colima` afterwards, or pass `--context`.
- **Gate:** `make smoke-all` runs the smoke lab on both VMs. The pre-push hook (`make hooks`) runs it on
  lab-affecting pushes. GitHub runners can't run labs: their kernels are below 7.1.
- Always tear down labs (`containerlab destroy --cleanup`); check `docker ps` after every lab/test run.

## Testing rules

- Unit tests (MMU, PFC state machine, WRED, ETS, DCQCN math) are pure and property-based: no network,
  no kernel modules.
- Integration/lab tests create throwaway labs with unique names and destroy them on exit, pass or fail.
- Every lab's `solution` must pass its own `mira lab check` on amd64 and arm64 (local `smoke-all` gate).
- Each lab ships a "what's real vs modelled" note. Never claim fidelity the sim doesn't have.

## Licensing (plan §11)

- Apache-2.0 by default. **GPL-2.0** for `rp/` eBPF programs, `kernel/`, and the ns-3 port. Put an SPDX header
  on every source file.
- Contributions under DCO: `git commit -s`.

## Secrets and git

- Secrets (GHCR tokens, cosign keys) go only in gitignored `.env.local`. Never in images, labs or CI files.
- Stage files by name. No `git add .` / `-A`. Branch off `main` for changes; confirm before pushing.
- Base-image bumps (e.g. Dependabot) must pass `make smoke-all` locally before merging: CI doesn't build images
  or run labs.
