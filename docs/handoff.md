# Handoff

Last updated 2026-12-01 13:30. Start here when resuming. **P2 is in progress on branch `p2-switch-v1`** (pushed;
not merged). `main` is clean at `v0.1.0-alpha.1`.

## Task list

| # | Task | Status | Where |
|---|---|---|---|
| P0 | Foundations: lab VMs, `mira doctor`, `mira-host` image, signing | Done | `main` |
| P1 | MVP: `mira lab` engine, labs M0–M1, lab gate | Done, tagged `v0.1.0-alpha.1` | `main` |
| P2.1 | Rust workspace skeleton, eBPF build image (`images/dev/rust-bpf`), Rust CI job | Done | `p2-switch-v1` |
| P2.2 | Forwarding spike: XDP + AF_XDP (xdpilone), FIB sync, `mira-switch` image, benchmark both VMs | **Spike done on both arches** (benchmarked); D26, D27 decided | `p2-switch-v1` |
| P2.3 | `swd-qos`: classifier, WRED/ECN, shaper, strict + DWRR, egress port (18 tests) | Done | `p2-switch-v1` |
| P2.4 | `swd-config` schema + control protocol, `mira-cli` (31 tests; MTU 1500, max 3498) | Done | `p2-switch-v1` |
| P2.5a | D27: own AF_XDP rings replace xdpilone; re-benchmark both arches | Done (within 7% of before) | `p2-switch-v1` |
| P2.5b | Lab engine `MIRA_SWITCH_IMAGE` + `MIRA_PORT_SPEED` (D26); `smoke-all` builds `mira-switch:dev`; CI publishes `mira-switch` | Done (CI mira-switch path untested on runners) | `p2-switch-v1` |
| P2.5c | Wire QoS, config, control socket, `/metrics`, FRR, `MIRA_PORT_SPEED` into `mira-swd`; component tests | **In progress**: data path works end to end; `swd-it` component tests 8/8 arm64, 7/8 amd64 (strict-priority flake); fixing review findings (P1 Q01 rx-queue binding, P2 Q02–Q08) | `p2-switch-v1` |
| P2.6 | Lab M2 (**done**: `verify` 4/4 arm64, 3/3 amd64; ETS share 70.2%, ECN marks > 0), gate (`smoke-all`), review, merge, tag `v0.2.0-alpha.1` | Gate pending (after P2.5c) | `p2-switch-v1` |
| P3 | Lossless: MMU, PFC, headroom, watchdog, scaling; M3–M4 → `v0.3.0-alpha.1` | Queued | — |
| P4 | DCQCN `mira-rp`, CNP path; M5 → `v0.4.0-alpha.1` | Queued | — |
| P5 | TopoViewer pack, Grafana, lab panel (alongside P3–P4) | Queued | — |
| P6 | M6–M10, `mira-traffic`, `mira-ibsim`, docs → **v1.0** | Queued | — |
| K | Kernel 7.4.y bump (D17) | Blocked: 7.4 stable not released | — |
| B | Prebuilt `mira` binaries (release workflow) | Queued (with P6) | — |
| C | Close-out: diagrams refresh | Queued (last) | — |
| P7/P8 | ns-3 fidelity (v1.x), MCP tutor (v2.x) | Not scheduled | — |

Phase cadence (D23): plan → build → gate → merge → tag, then report and continue. Spec for P2:
[specs/p2-switch-v1.md](specs/p2-switch-v1.md). The WIP branch was pushed with `--no-verify` (approved 2026-12-01 to
go offline on time); WIP pushes on this branch skip the hook (approved 2026-12-01); **run `caffeinate -i make smoke-all`
before merging P2**. Never `make -n smoke-all`: it used to run the real gate via `$(MAKE)` (now removed).

## Status

- Target: **v1.0, full scope, about 3.5–4 months** (solo + Claude Code subagents). v0.x are internal milestones.
  See [plan.md](plan.md) §8 and §14 (decisions D1–D27).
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

1. **Finish P2** on `p2-switch-v1` (see "P2 resume notes"): complete the spike + benchmark, then P2.5 and P2.6.
2. **Kernel 7.4.y bump (D17), when stable ships.** On 2026-11-30 mainline was at 7.4-rc5. Update the pins and
   SHA-256 in `vm/colima/mira-vm.sh` for both arches, then `up` and `smoke-all`.
3. P3 → P4 (with P5 alongside) → P6 → prebuilt binaries → close-out diagrams → v1.0.

## P2 resume notes

**Decided 2026-12-01 (plan §14); D27 is implemented:**

- **D26:** per-arch default sim speed: 1000 Mb/s (= 400G) on arm64/native; the QEMU amd64 VM defaults to 200 Mb/s
  with buffers scaled the same (its hosts push only ~395 Mbit/s each).
- **D27:** replace `xdpilone` (EUPL-1.2) with our own AF_XDP ring code over libc; aya stays for the XDP program.

Spike state (forwarding works end to end on arm64; `make rust-lint rust-test lint` pass):

- `swd-ebpf` XDP: transit IPv4 → XSK (`XSKS` keyed by ingress ifindex); local (`LOCAL4` map), TTL ≤ 1, options,
  multicast, non-IPv4 → `XDP_PASS`. Verifier OK on 7.3.6 both arches.
- `swd-fib`: LPM, neighbours, seeded ECMP; hand-rolled netlink over libc (no `rtnetlink`). 11 tests.
- `mira-swd run [--ports] [--shaper-mbps] [--ecmp-seed] [--stats-secs]`: native XDP on veth (generic fallback),
  copy-mode AF_XDP, one UMEM per port, single busy-poll thread, FIFO per egress port + token-bucket shaper.
  Neighbour miss → drop + `NTF_USE` (100 ms rate limit). Not yet using `swd-qos` / `swd-config` (that's P2.5).
- `images/mira-switch` (`BIN=build|prebuilt`; amd64 is cross-compiled on the arm64 dev image: `make swd-dist`,
  then `make image-mira-switch`), `labs/p2-spike/` (`p2-spike.clab.yml`, `bench.sh`), root `.dockerignore`.

Benchmark (MTU 3500, 10 s; busy = share of data-plane loop iterations doing work, the real load since the thread spins):

| Arch | Shaper | TCP iperf3 | 64 B UDP | rxe `ib_write_bw` | busy TCP/UDP/RDMA | Drops |
|---|---|---|---|---|---|---|
| arm64 | off | 10.2 Gbit/s | 1.338 Mpps | 1267 MiB/s | 37/72/9% | TCP 71, UDP 5056 |
| arm64 | 1000M | 976 Mbit/s | 991 kpps | 114.8 MiB/s | ~100% | UDP 2.5 M (shaper FIFO overflow) |
| amd64 | off | 395 Mbit/s | 64.5 kpps | 30.65 MiB/s | 0/29/2% | 0 |
| amd64 | 1000M | 394 Mbit/s | 64.9 kpps | 31.41 MiB/s | 1/33/2% | 0 |

M1's plain Linux router: arm64 rxe ~1350 MiB/s, amd64 ~65 MiB/s (at MTU 9500 / IB MTU 4096, so not like for like).
On amd64 the VM, not the switch, is the limit. Shaped TCP retransmits (arm64) are not investigated.

Next steps, in order:

1. D27: replace xdpilone with own AF_XDP rings (UMEM, fill/completion/RX/TX rings over libc mmap + `setsockopt`
   XDP_*); keep the `Port::refill` leftover handling and the TX re-kick; re-run `labs/p2-spike/bench.sh` on both arches.
2. D26: per-arch default speed (detect amd64-under-QEMU or take it from the lab VM / `mira` context) in
   `swd-config` defaults, `mira-switch-init` and the spec; update spec §3/§4.
3. P2.5: wire `swd-qos` + `swd-config` + control socket (`/run/mira/swd.sock`) + `/metrics` into `mira-swd`; FRR in the
   image; component tests (ETS ±10%, ECN-marked > 0, tail drops); `mira-switch` in the image CI workflow;
   `MIRA_SWITCH_IMAGE` in the lab engine. Then P2.6 (M2 lab, `smoke-all`, merge, tag `v0.2.0-alpha.1`).

Spike gotchas: xdpilone `fill()` can reserve fewer slots than asked (keep leftovers: `Port::refill` /
`pending_fill`); copy-mode TX sends ~32 frames per `sendto`, so kick again while descriptors are pending; native XDP
on veth caps MTU near 3520 (containerlab's default 9500 is rejected; switch init defaults to 1500 via
`MIRA_PORT_MTU`), so RoCE runs at IB MTU 2048 through the switch; TSO/GRO are off on host veths once XDP attaches.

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
