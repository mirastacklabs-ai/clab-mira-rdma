# Handoff

Last updated 2026-11-30. Start here when resuming. `main` holds all work; the workspace is clean.

## Status

- Target: **v1.0, full scope, about 3.5–4 months** (solo + Claude Code subagents). v0.x are internal milestones.
  See [plan.md](plan.md) §8 and §14 (decisions D1–D22).
- **P0 Foundations: complete** (lab VMs `mira` arm64 and `mira-amd64` x86_64 on pinned 7.3.6; images published and
  signed to GHCR and Docker Hub; verifying needs cosign v3+).
- **P1 MVP: complete, tagged `v0.1.0-alpha.1`.** Spec: [specs/p1-mvp.md](specs/p1-mvp.md).
  - `mira lab list|start|status|check|hint|reset|solution|stop` and hidden `verify` (`cli/internal/{labspec,runner,lab}`).
    Labs are embedded from the `labs/` Go module (dirs named `m*` with a `lab.yaml`).
  - Labs **M0** `m0-rdma-basics` and **M1** `m1-lossy-roce` (router r1 = `mira-host` with `MIRA_RDMA=none`; netem
    loss, TCP contrast, tbf incast tail-drop).
  - `mira-host` gains `iperf3` and `mira-dev`; `mira-vm.sh` loads `sch_netem sch_tbf`.
  - Gate: `make smoke-all` runs the P0 smoke plus `mira lab verify --all --verbose` on both VMs; `make labs-verify`
    for one VM. Last run: all PASS on both arches (M1 about 70 s on amd64).

## Next, in order

1. **P2 Switch v1:** `mira-swd` (Rust, AF_XDP) forwarding + FIB sync, DSCP→TC, ETS, ECN, exporter, `mira-cli`; lab M2.
   Benchmark AF_XDP-on-veth throughput early (plan §12). Plan first, as Opus, and ask the open questions in one round.
2. **Kernel 7.4.y bump (D17), when stable ships.** On 2026-11-30 mainline was at 7.4-rc5. Update the pins and
   SHA-256 in `vm/colima/mira-vm.sh` for both arches, then `up` and `smoke-all`.
3. **Prebuilt `mira` binaries** (release workflow) are not published yet; learners build with `make go-build`.
4. **Close-out (plan §8): diagrams refresh** against the as-built system.

## Known limitations and gotchas

- **containerlab 0.83.0 `destroy` ignores `--name`** (silent no-op, exit 0). The engine therefore rewrites the
  extracted topology's `name:` and deploys/destroys with `-t` only, then removes any container still labelled
  `containerlab=<name>` and fails loudly.
- **Lab image:** `mira lab` uses `mira-host:<version>` for a release build, else `:edge`; the gate uses `:dev`
  (`MIRA_HOST_IMAGE`). Labs need an image with `mira-dev` (published on `main` after P1).
- **Lab state:** `~/.mira` (`MIRA_HOME`, must be absolute and under `$HOME` on macOS): `state.json`, `state.lock`, and
  `labs/<context>-<hash>/<name>/`. `mira lab stop --force` clears a damaged state.
- **Host stalls:** several long runs this phase stalled for minutes to hours on the Mac (likely sleep). Wrap long
  gates in `caffeinate -i`; `verify --verbose` shows per-phase timings. One 16-minute `verify` was never reproduced.
- **Containerlab node restarts:** `docker restart` of a lab node loses its links and rxe device. Redeploy instead.
- **Docker Hub token:** organization access token, so `DOCKERHUB_USERNAME` is `mirastack`.
- **Publish workflow:** build jobs push to GHCR only; the merge job signs, then copies to Docker Hub.
- **Mac host:** zsh doesn't word-split `$VAR` and has no `timeout`; use bash heredocs. Approved host installs:
  `qemu`, `lima-additional-guestagents`, `node`, `ffmpeg`, `poppler`, `mupdf-tools`. The Colima VMs see `$HOME`, not
  the session scratchpad under `/private/tmp`.
- **Docker context:** `colima start/restart` flips it. Restore it with `docker context use colima`.
- **Mirror outages:** if `archive.ubuntu.com` is unreachable, validate image changes through mirrors; see git history.

## Environment (verify on resume)

```sh
git pull && git status -sb                                             # main, clean
vm/colima/mira-vm.sh up && MIRA_ARCH=x86_64 vm/colima/mira-vm.sh up   # lab VMs are stopped when idle
docker context show                                                    # colima
make DOCKER="docker --context colima" lint go-test go-build docs-build
caffeinate -i make smoke-all                                           # P0 smoke + labs, both arches PASS
```

## Working rules

See CLAUDE.md: orchestrator health checks (never a plain `sleep` as a check: tail the job log and exit on failure,
success or job death), escalation, preflight, open questions as options, clean workspace, containers only, and
`git commit -s`.
