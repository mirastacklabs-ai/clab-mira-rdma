# Handoff

Last updated 2026-12-04 08:10. Start here when resuming. **P2 is complete**: merged to `main`, tagged
`v0.2.0-alpha.1` (images `mira-host` and `mira-switch` published and signed). **P3 (lossless) is in progress** on branch
`p3-lossless` (rebased onto `main`; spec [specs/p3-lossless.md](specs/p3-lossless.md)).

## Task list

| # | Task | Status | Where |
|---|---|---|---|
| P0 | Foundations: lab VMs, `mira doctor`, `mira-host` image, signing | Done | `main` |
| P1 | MVP: `mira lab` engine, labs M0–M1, lab gate | Done, `v0.1.0-alpha.1` | `main` |
| P2 | Switch v1: `mira-swd` (AF_XDP, own rings), QoS (DSCP→TC, strict + DWRR, shaper, WRED/ECN), `mira-cli`, `/metrics`, `mira-switch` image, `swd-it`, lab M2 | Done, `v0.2.0-alpha.1` | `main` |
| P3 | Lossless: MMU, PFC, headroom, watchdog, scaling; M3–M4 → `v0.3.0-alpha.1` | **In progress** (2026-12-04): logic, host agent, config/CLI, switch integration done. Next: (1) finish D32 pacing (arm64 OK, amd64 62%: open decision), (2) headroom calibration (not started), then (3) M3/M4/g1/g4 prototypes, (4) gate, review, PR, tag (see "P3 resume notes") | `p3-lossless` |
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

## P3 resume notes

Spec: `docs/specs/p3-lossless.md`; decisions D28–D32 in plan §14 (D31: host PFC holds packets in a `sch_bpf`
qdisc because EDT leaked under sustained pause; D32: that qdisc also paces at `MIRA_PORT_SPEED` while PFC is on, and
the 400G profile's response time is calibrated from measurement).

**Done and pushed on `p3-lossless`:**

- `swd-qos` MMU/PFC/watchdog/scale (pure, property tests).
- Host agent `rp/pfc` (`mira-pfcd`, `mira-dcb`, `sch_bpf` qdisc): holds through 1 s / 10 s refreshed storms with 0 host
  drops on both arches; installed only while a priority is enabled. Self-contained `mira-host` build.
- `swd-config` tables + QoS counters + `mira-cli` pfc/buffer/watermark/pfcwd commands.
- Idle-sleep `mira-swd` (D30); amd64 VM 6 vCPU / 10 GiB.
- **Switch integration** (`swd/mira-swd/src/lossless.rs` + dp/control/metrics): XDP redirects 0x8808; MMU with tickets
  (gated on `buffer_configured`, P2 path unchanged otherwise); PFC TX on the ingress port, RX pauses egress queues;
  watchdog drop/forward; timers in the D30 sleep; `GetQosCounters`/`ClearWatermarks`; metrics. `swd-it` P3 checks
  (lossless incast with PFC, drops without, headroom overflow, watchdog storm/restore): 3/3 amd64, 1/1 arm64.
- Drafts of labs M3, M4 and golden g1, g4 (**not yet run**).

**Next, in order:**

1. **Finish D32 pacing** (WIP `53df1ba`, 2026-12-04). Measured as the sender's `eth1` tx over 4 s inside one
   `docker exec`, wire rate. The switch caps h3's rx, so only sender tx shows the paced rate.
   - Original `769f220` capped amd64 at ~35% of port: `busy_until = now` on each dequeue lost QEMU timer lateness.
   - `53df1ba` gives idle credit ≤ 1 burst and backlogged catch-up bounded by `CREDIT_BURSTS 4`. Unbounded catch-up
     would release > line-rate bursts after a late wake-up, which inflates headroom.
   - Results with prio 3 on: arm64 99.0% of 1000 Mb/s; amd64 only **62%** of 200 Mb/s (default burst 3076 B). Unbounded
     catch-up reached 99% on amd64. Prio off: the qdisc is `noqueue` (unpaced: arm64 186%, amd64 392% offered).
   - **Open decision:** scale burst/credit with port speed or time (QEMU lateness ≈ ms), or accept a lower amd64
     rate. Try bursts without rebuilding: `MIRA_PACING_BURST=<bytes> mira-pfcd attach eth1` (8000/16000 B runs lost).
   - Unverified with the new pacing: storm/XON, 0 host drops. Globals are per host: each netns loads its own skeleton.
   - Baseline before the change: `swd-it` 15/15 on both arches (explicit large `xoff`).
2. **Calibrate headroom:** with paced hosts, measure peak headroom use (unpaced it was ~150 KB at 1 Gb/s, 160–400 KB at
   200 Mb/s), set `response_time_ns` in `swd-qos/src/scale.rs` and the `swd-config/src/qos.rs` mirror, so the derived
   default gives 0 overflow in 2:1 and 3:1 incast; remove the explicit large `xoff` from `swd-it` if no longer needed.
3. **Prototype M3, M4, g1, g4** on both VMs (3 passes on amd64). Known draft fixes: `show priority-group watermark
   --json` is `.ports[].priority_groups[].headroom_overflow` (drafts use `.priority_groups[]`); ring-deadlock routing
   (`ip route replace`, /24 over /16) and single-switch watchdog breaking the ring are untested; iperf3 `-S` also
   marks its TCP control connection (it can stall in the paused priority).
4. Add M3/M4 to `verify` (automatic) and g1/g4 to the gate if they fit the time budget; record golden reference
   results in `validation/golden/reference/`; README/docs status lines.
5. Full `caffeinate -i make smoke-all`, review (qa-reviewer on `rp/` and `lossless.rs`), PR, CI, merge, tag
   `v0.3.0-alpha.1`, update this handoff, start P4.

**Gotchas:** `mira-host-init` skips `mira-pfcd attach` on `MIRA_RDMA=none` nodes (tests attach it explicitly);
`sch_bpf` qdisc ids are global (named per netns inode); host XDP is `xdp.frags` (lab MTU 9500); default PFC quanta
0xFFFF ≈ 33 ms at 1 Gb/s; the 256 KiB default lossy queue tail-drops rxe bursts when shaped (4 MB restores 114.8
MiB/s — expected lossy behaviour); clab `destroy --name` is a no-op; never `make -n smoke-all`.

## P2 notes and gotchas

- Native XDP on veth caps MTU near 3520: ports default to 1500 (max 3498, D26 spec); RoCE through the switch runs
  at IB MTU 2048. TSO/GRO are off on host veths once XDP attaches.
- AF_XDP copy mode: the fill ring can take fewer frames than offered (keep leftovers); TX needs a re-kick while
  descriptors are pending. Ports with more than one RX queue are refused (XSK binds queue 0).
- Strict-priority tests need offered load ≥ 1.5× the port rate; the QEMU amd64 sender tops out near 100 Mb/s, so
  `swd-it` runs that check at SPEED/4. Start the starved flow first or its TCP handshake waits behind the strict queue.
- The switch sends no ICMP Time Exceeded (TTL expiry is counted as `ttl_expired`).
- CI publishes `mira-switch` via a local registry for the dev toolchain image. The `BIN=build` stage must build
  `swd-ebpf` from its own directory: cargo reads `.cargo/config.toml` from the cwd, not `--manifest-path`.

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
