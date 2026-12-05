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
| P3 | Lossless: MMU, PFC, headroom, watchdog, scaling; M3–M4 → `v0.3.0-alpha.1` | **Paused** (2026-12-05 15:30): CM reject solved (D38 perftest 26.04.17), M3 t1 `-q 4`, arm64 gate PASS (`9d7914a`), g1-aarch64 ref; draft PR #6 (CI green). Open: g4 phase B criterion (user decision), amd64 gate leg, refs, merge, tag | `p3-lossless` |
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

1. **D32 pacing: done** (`6da0304`). Default burst 8000 B, catch-up bounded (`CREDIT_BURSTS 4`): paced rate 99% arm64,
   101% amd64 (3076 B gave 65% on amd64). Storm holds (0 B tx), 0 host drops, prio off = `noqueue`, both arches.
2. **Headroom (D33, decided 2026-12-04):** paced peaks 72 KB arm64 / 105 KB amd64 (ring/batch depth, not rate × RTT).
   Implement `userspace_slack_bytes` = 160 KB in the profile (`swd-qos/src/scale.rs` + `swd-config/src/qos.rs`),
   response time stays 50 µs; drop the explicit large `xoff` from `swd-it`; swd-it 1× arm64, 3× amd64.
   Also fix `mira-pfcd attach` re-attach in one netns ("old registration still present: File exists").
3. **Prototype M3, M4, g1, g4** on both VMs (3 passes on amd64). Known draft fixes: `show priority-group watermark
   --json` is `.ports[].priority_groups[].headroom_overflow` (drafts use `.priority_groups[]`); ring-deadlock routing
   (`ip route replace`, /24 over /16) and single-switch watchdog breaking the ring are untested; iperf3 `-S` also
   marks its TCP control connection (it can stall in the paused priority).
4. Add M3/M4 to `verify` (automatic) and g1/g4 to the gate if they fit the time budget; record golden reference
   results in `validation/golden/reference/`; README/docs status lines.
5. Full `caffeinate -i make smoke-all`, review (qa-reviewer on `rp/` and `lossless.rs`), PR, CI, merge, tag
   `v0.3.0-alpha.1`, update this handoff, start P4.

**QA review (2026-12-04, qa-reviewer on `lossless.rs`, `swd-qos` MMU/PFC, `rp/pfc`):** P1, fixing now: Q01 MMU XON only
after the PG fully drains (headroom charged per ticket, XON needs headroom 0; `mmu.rs`), Q02 storm refresh gaps (host
assumes its own speed, 200 µs floor; `mira-dcb.c`), Q03 up to 1024 TX descriptors in flight (pause onset leaks, PFC
frames queue behind data; `port.rs`). Also fixing Q05 host XON latency, Q06 watchdog action visibility, Q07
`prio-pfc off` frees held packets uncounted, Q09 g1 per-client windows, Q10/Q11 input validation, Q12 one device per
netns, Q14 checked counters, Q15 pause start time. **Deferred:** Q08 export XSK ring drops (P5 telemetry), Q13
byte-based host queue limit. After the fixes: rebuild images, re-run swd-it, M3/M4 verify, g1/g4 on both arches
(D33 slack may shrink once Q03 bounds TX bursts: re-measure, don't change it blind).

**Pre-fix lab findings (2026-12-04):** M3 verify PASS 3× amd64, 2× arm64; M4 + g4 PASS arm64 (RoCE clients now start
one at a time: a late client's CM handshake was rejected behind the saturated ring). The suspected egress leak under a
PFC storm was a sampling artifact (0 tx in 6/6 runs, pfc_rx continuous). g1: arm64 shows the near flow winning (h3 ≈
60%, Jain 0.75) but **headroom_overflow 766–1141 at switch-fed ingress** (D33 slack was calibrated with host senders
only; upstream switch TX ring overshoot, see Q03); amd64 is bimodal (h1 wins 7/9) because each amd64 sender caps at
~10–11 MB/s, below the 200 Mb/s port, so the parking-lot precondition (backlogged line-rate senders) doesn't hold there.
Open decision after post-fix data: size the slack and/or TX in-flight cap for switch-fed links; g1 criteria per arch.

**Post-fix findings (2026-12-04/05):** D35: the ring "flowing" state was a dead flow (RDMA CM `REJECTED`, invalid
service id, ~1 in 5 starts; restart server + client recovers it, unexplained rxe/rdma_cm behaviour), so g4/M4 now
start clients one at a time with a bounded restart, run ring ports at SPEED/4 (2 flows overload a ring link on both
arches), watchdog restoration 200 ms: 20/20 deadlocks, g4 3/3, M4 3/3 on arm64. g1 with fair measurement shows the
parking-lot pattern on both arches (amd64 ratio 1.47–1.96, arm64 2.6–2.8: amd64 margin is thin). **RDMA CM stalls:**
lossless queue backlog was charged to the egress lossy pool without admission (pool at 8–12× size), starving queue 0
(CM MADs, control QPs) → D37 egress lossless pool; labs' `ctrl_q` queue-0 reserves are a workaround to remove.

**Findings 2026-12-05 (after D37):**

- D37 egress lossless pool (`bf45ca1`): queue 0 has 0 drops under lossless backlog; `ctrl_q` reserves removed. arm64
  gate (parallel `smoke-all`, 11 min): smoke, swd-it 14/14, M0–M3 PASS; **M4 FAIL** (ring didn't deadlock).
- M4 failure = a flow that never started (Opus, `da8244d`): a CM `REJECTED` left a half-open server QP, M4's restart
  check (QP count) never restarted the server. Fix: client counts as started only after `remote address`, server
  restarted otherwise, ping warm-up per host (cold first connect took 23–28 s), `stdbuf -oL`, polled waits, t4/phase C
  `-D 20` (M4 t4 result wait 54–90 s → 2–4 s). Start loop: **19/20** deadlocks on arm64; the miss = h4's client
  rejected 4× (error 8, invalid service id) while its server was up.
- amd64 phase C clients dying (exit 1, silent) = **RC ACK timeout**, not the switch: perftest default `-u 14` ≈ 67 ms
  < PFC/QEMU ACK stalls (50–185 ms) → go-back-N replay → rxe NAKs the next in-order W_LAST (Invalid Request 0x61) →
  status 9. 0 switch drops; happens at full ring speed too. **`-u 18` on every client** (`ab2dd75`, teaching note
  `db07803`): amd64 g4 PASS A/B/C. (Possible rxe responder bug on mid-message replay; not read in kernel source.)
- CM reject is **not** a listen race: g4 now waits for the server's `rdma res show cm_id` LISTEN (global listing:
  match own `<ip>:<port>`), yet 3/12 starts still retried (only late clients, ring already saturated). Pcap: the same
  REQ (10.0.2.1→10.0.4.1, UDP sport 55410) resent ~1 s apart, server answers each in < 1 ms; MAD types/REJ reason not
  decoded yet.

**Findings 2026-12-05 (afternoon):**

- CM reject root cause: perftest 25.x `-R` race. The server creates its data-QP listener only after its handshake
  send completes; the client sends that REQ on receiving the handshake → server CM REJ reason 8 (~1 in 6 late
  starts on a loaded ring), and 25.x's retry path segfaults. **D38**: perftest built from upstream tag 26.04.17
  (`720b610`) in `mira-host` (`8e5e8f5`): a rejected data connect retries (100 ms, up to 10×); forced-reject demo
  12/12 recovered. The first (control) connect is not retried: M4/g4 wait for the server's LISTEN (`e2909ee`).
- M3 t1 on amd64 had no drops: QEMU hosts send ~86 Mb/s each into 200 Mb/s. Fix `-q 4` per sender (offered ≈ 1.75×,
  `9d7914a`). One unreproduced `t1-drops 0` under concurrent g4 load (the check also prints 0 if the counters file
  is missing): watch it in the amd64 gate.
- **arm64 gate leg PASS** at `9d7914a` (9 min). amd64 leg: last run (13:34, pre-D38/M3 fix) all PASS except M3 t1.
- g1-aarch64 reference recorded (`0a77a5d`): ratio 1.73, Jain 0.914 (was 2.6–2.8 on 12-04, before D37/D38).
- **g4 phase B "traffic resumed > 2% over 10 s" is flaky** (1.2% arm64 at `-u 18`; 0.9% amd64 at `-u 16`). Mechanism:
  the watchdog's drop/restore cycle (detect 200 ms + restore 200 ms) keeps re-forming the deadlock, so resumed
  traffic is bursty at ~3–8%/s (storms per 24 s: `-u 14` ~59, `-u 16` 14–67, `-u 18` 22–35); a single-storm run
  flows steadily at 26–44%. Window placement isn't the cause. `-u 14` kills clients (go-back-N replay); `-u 16`
  ≈ 268 ms: no client deaths in ~23 runs, A/C 0 retries, B mean higher than `-u 18` but still one FAIL.
  `4dc3e84` = **unproven WIP** (`-u 16` in g4+M4, rxe counters printed in g4): keep only with a new B criterion.

**Resume here (P3):**

1. **Decide the g4 phase B criterion** (user; ask with options): (a, recommended) "alive" test: storms ≥ 2,
   drop_pkts > 0, sw1 q3 tx > 0 in ≥ 60% of 1 s samples over 20–30 s (a deadlock sends 0 every second); (b) median
   per-second tx > 2% over ≥ 24 s; (c) keep > 2% and make the dynamics deterministic (e.g. restoration 500 ms;
   unmeasured, changes the taught config). Also decide `-u 16` (keep with a/b) vs revert to `-u 18`; update D38
   wording, M4 t2 resume check to match. Record as D39.
2. Prove: g4 ×3 arm64, ×2 amd64; M4 verify each arch; save g4-aarch64 (replace) and g4-x86_64 references.
3. amd64 gate leg (`SMOKE_ARCHES=x86_64 caffeinate -i make DOCKER="docker --context colima" smoke-all`), plus arm64
   M4 again if M4 changed; regenerate g1-x86_64 (no `ctrl_q`).
4. README/docs status lines, PR #6 ready, merge, tag `v0.3.0-alpha.1`, verify publish, handoff.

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
