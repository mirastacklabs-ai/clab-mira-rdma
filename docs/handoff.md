# Handoff

Last updated 2026-12-02 20:41. Start here when resuming. **P2 is built and gated but NOT merged yet**: PR #5
(`p2-switch-v1`) is open; GitHub Actions had a partial outage, so CI never ran. P3 decisions D28–D30 are on branch
`p3-lossless` (plan §14 only; the P3 spec is not written yet).

**Resume in this order:**

1. PR #5: check CI ran (`gh pr checks 5`; if no runs, close + reopen the PR). When green: rebase-merge, tag
   `v0.2.0-alpha.1`, confirm the image workflow publishes `mira-host` and `mira-switch` (first real run of the
   `mira-switch` CI path).
2. Rebase `p3-lossless` onto `main`, write `docs/specs/p3-lossless.md` (scope below), then build P3.

## Task list

| # | Task | Status | Where |
|---|---|---|---|
| P0 | Foundations: lab VMs, `mira doctor`, `mira-host` image, signing | Done | `main` |
| P1 | MVP: `mira lab` engine, labs M0–M1, lab gate | Done, `v0.1.0-alpha.1` | `main` |
| P2 | Switch v1: `mira-swd` (AF_XDP, own rings), QoS (DSCP→TC, strict + DWRR, shaper, WRED/ECN), `mira-cli`, `/metrics`, `mira-switch` image, `swd-it`, lab M2 | Built, local gate PASS both arches (2026-12-02); **PR #5 waiting on CI**, then merge + tag `v0.2.0-alpha.1` | `p2-switch-v1` |
| P3 | Lossless: MMU, PFC, headroom, watchdog, scaling; M3–M4 → `v0.3.0-alpha.1` | **Next**: D28–D30 decided; spec to write | `p3-lossless` |
| P4 | DCQCN `mira-rp`, CNP path; M5 → `v0.4.0-alpha.1` | Queued | — |
| P5 | TopoViewer pack, Grafana, lab panel (alongside P3–P4) | Queued | — |
| P6 | M6–M10, `mira-traffic`, `mira-ibsim`, docs → **v1.0** | Queued | — |
| K | Kernel 7.4.y bump (D17) | Blocked: 7.4 stable not released | — |
| B | Prebuilt `mira` binaries (release workflow) | Queued (with P6) | — |
| CI | Optional: run lab tests in CI in a nested KVM VM on hosted runners (amd64) | Idea, not scheduled | — |
| C | Close-out: diagrams refresh | Queued (last) | — |
| P7/P8 | ns-3 fidelity (v1.x), MCP tutor (v2.x) | Not scheduled | — |

Phase cadence (D23): plan → build → gate → merge → tag, then report and continue. WIP pushes on a phase branch skip
the hook (`--no-verify`, approved 2026-12-01); `caffeinate -i make smoke-all` must pass before a phase merges.
Never `make -n smoke-all` (recipes must stay free of `$(MAKE)` so a dry run stays dry).

## Status

- Target: **v1.0, full scope** (solo + Claude Code subagents). See [plan.md](plan.md) §8 and §14 (decisions D1–D27).
- **P0/P1:** lab VMs `mira` (arm64) and `mira-amd64` (x86_64, QEMU) on pinned 7.3.6; `mira-host` image; `mira lab`
  engine with embedded labs; M0, M1. Specs: [specs/p1-mvp.md](specs/p1-mvp.md).
- **P2:** spec [specs/p2-switch-v1.md](specs/p2-switch-v1.md).
  - `swd/` Rust workspace: `swd-ebpf` (XDP redirect, GPL), `swd-fib` (netlink over libc, LPM, ECMP), `swd-qos`,
    `swd-config` (CONFIG_DB schema, control protocol), `mira-swd` (own AF_XDP rings, D27), `mira-cli`.
  - `mira-switch` image (FRR off by default, `jq`, `mira-cli`); `mira-switch-init` supervises `mira-swd` and forces
    one RX queue per port. Config `/etc/mira/config_db.json`, control socket `/run/mira/swd.sock`, `/metrics` :9101.
  - D26: default port speed 1000 Mb/s (= 400G) on arm64/native, **200 Mb/s on the QEMU amd64 VM** (`mira` sets
    `MIRA_PORT_SPEED` from the context).
  - Gate: `smoke-all` = P0 smoke + `swd-it` (component tests) + `mira lab verify --all` (M0–M2) per VM. Last run
    2026-12-02: all PASS on both arches (ETS 70.0%/69.9%, strict q0 0 B, ECN marks, tail drops).

## Next, in order

1. **P3 lossless** (plan §4.2, §8): shared-buffer MMU with dynamic thresholds, ingress PG accounting, headroom, PFC
   frame generation and honouring (802.1Qbb) on the switch and the hosts, PFC watchdog, scaling profiles; labs M3–M4;
   golden scenarios 1 and 4 (plan §9). Decided (plan §14): **D28** host PFC via an eBPF EDT pause agent in `rp/`
   (XDP reads 802.1Qbb frames; tc-egress holds paused priorities in `fq`; caveat: XON can't release packets early,
   so keep PFC quanta short and refresh often; raise fq `limit`/`flow_limit`), **D29** `mira-dcb` shim with `dcb`
   syntax, **D30** idle-sleep `mira-swd` (poll + need-wakeup, timer-driven) and amd64 VM 6 vCPU / 10 GiB.
   Spec outline: SONiC-like BUFFER_POOL/BUFFER_PROFILE/BUFFER_PG/BUFFER_QUEUE/PFC_WD tables; DSCP-based PFC (untagged
   links); XDP redirects ethertype 0x8808 to the XSK; quanta in sim bit-times; buffer-time-preserving scale profile
   (generic 400G-class pool); watermarks; M3 (incast lossy vs lossless, headroom, HOL blocking), M4 (4-switch
   deadlock ring + watchdog, pause storm); dev image `images/dev/` for clang/libbpf.
2. **Kernel 7.4.y bump (D17)** when stable ships: pins + SHA-256 in `vm/colima/mira-vm.sh`, `up`, `smoke-all`.
3. P4 → P6 (P5 alongside) → prebuilt binaries → close-out diagrams → v1.0.

## P2 notes and gotchas

- Native XDP on veth caps MTU near 3520: ports default to 1500 (max 3498, D26 spec); RoCE through the switch runs
  at IB MTU 2048. TSO/GRO are off on host veths once XDP attaches.
- AF_XDP copy mode: the fill ring can take fewer frames than offered (keep leftovers); TX needs a re-kick while
  descriptors are pending. Ports with more than one RX queue are refused (XSK binds queue 0).
- Strict-priority tests need offered load ≥ 1.5× the port rate; the QEMU amd64 sender tops out near 100 Mb/s, so
  `swd-it` runs that check at SPEED/4. Start the starved flow first or its TCP handshake waits behind the strict queue.
- The switch sends no ICMP Time Exceeded (TTL expiry is counted as `ttl_expired`).
- CI publishes `mira-switch` via a local registry for the dev toolchain image (first real run is the P2 merge).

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
