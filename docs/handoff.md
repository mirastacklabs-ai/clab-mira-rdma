# Handoff

Last updated 2026-12-06 10:35. Start here when resuming. **P4 (DCQCN) is in progress** on branch `p4-dcqcn`
(pushed up to `d584851`; commits `7de78ea` D60/Q09 and `dcf77d0` T11 plus this handoff are **local, not pushed**: the
`--no-verify` WIP push needs the user's OK in this session's permissions). Resume with "Resuming P4 (new chat)" below.

## Task list

Updated 2026-12-06 10:00. ETAs at the observed pace (P0–P3 took 6.5 days against about 7 planned weeks).

| # | Task | Status | Done / ETA | Where |
|---|---|---|---|---|
| P0 | Foundations: lab VMs, `mira doctor`, `mira-host` image, signing | Done | 11-29 | `main` |
| P1 | MVP: `mira lab` engine, labs M0–M1, lab gate | Done, `v0.1.0-alpha.1` | 11-30 | `main` |
| P2 | Switch v1: `mira-swd`, QoS, WRED/ECN, `mira-cli`, `/metrics`, M2 | Done, `v0.2.0-alpha.1` | 12-03 | `main` |
| P3 | Lossless: MMU, PFC, headroom, watchdog, scaling; M3–M4, golden g1/g4 | Done, `v0.3.0-alpha.1` | 12-05 | `main` |
| P4 | DCQCN `mira-rpd`, CNP path; M5, g2/g3 → `v0.4.0-alpha.1` | **In progress** (see below) | 12-06 afternoon (~15:00–16:00) | `p4-dcqcn` |
| P5 | TopoViewer pack, Grafana, lab panel, host `/metrics` (D47) | Queued | 12-08 | — |
| P6 | M6–M10, `mira-traffic`, `mira-ibsim`, docs → **v1.0** | Queued | 12-12 | — |
| B | Prebuilt `mira` binaries (release workflow) | Queued (with P6) | 12-12 | — |
| C | Close-out: diagrams refresh | Queued (last) | 12-13; v1.0 ~12-13 (buffer 12-15) | — |
| K | Kernel 7.4.y bump (D17) | Blocked: 7.4 stable not released | ~0.5 day after release | — |
| CI | Optional: lab tests in a nested KVM VM on hosted runners (amd64) | Idea, not scheduled | — | — |
| P7/P8 | ns-3 fidelity (v1.x), MCP tutor (v2.x) | Not scheduled | — | — |

P4 tasks (spec [specs/p4-dcqcn.md](specs/p4-dcqcn.md) §8), updated 2026-12-06 10:00:

| # | Task | Status | ETA (12-06) |
|---|---|---|---|
| — | Spec, D40–D60 (plan §14), findings: [rxe](findings/p4-rxe-cnp.md), [calibration](findings/p4-calibration.md), [tuning](findings/p4-dcqcn-tuning.md) | Done | — |
| T1–T4 | DCQCN math, NP/CNP+ICRC, QP table, `sch_bpf` rate slots, tcx NP/RP/ECT | Done, QA R1/R1b fixed, both VMs | — |
| T5 | Calibration: S = 4 arm64 / 32 amd64 (D49) | Done | — |
| T6 | `mira-rpd`, `mira-dcqcn`; RP-escape fix (QP lookup only via own rdma device, slot re-key, `rp_rekeyed`); D58 stall-aware R_min floor (`MIRA_DCQCN_STALL_MS`, amd64 185 → 9.6 Mb/s) | Done (`ebb2ecb`); fix confirmed on arm64 (rp_unslotted ≤ 0.15%, 7 runs) | — |
| T7 | Switch derived `ROCE_LOSSLESS`; D55 Kmax = calibrated cap (27 KB / 6.7 KB) | Done | — |
| T8 | `rp-it` in `smoke-all` | 12-06 10:21: arm64 2/2, amd64 1/2 (still flaky after the D58 floor, see Resuming 4) | fix |
| T9 | Lab M5 (`-q 1`, amd64 84 KB pool, paced checks, `-T 104` from t2, R3 fixes incl. new `t3-xoff-less`) | amd64 at HEAD (correct 9.6 Mb/s floor): Jain 0.977–0.997, share dev 7–21%, `t3-share` fails 2/6 by ≤0.6 pt (first starter keeps more). D60: 30 s settle + measure later in t3, keep ±20% (done, `7de78ea`); reruns: h2 RP escape, see Resuming 3 | blocked |
| T10 | Golden g2/g3 (D56 relative, D59 g3 B ≥ 75% of A same run, D58 pool, RP-enforced, R3 fixes) | Q01 confirmed: true g3 window 11–12 s; arm64 B = 66–79% of configured (A 88–97%) → D59. g2 passes on arm64. All need reruns at HEAD | reruns |
| Tune2 | Opus tuning: g3 throughput, M5 amd64 fairness | Done: no ECN/DCQCN knob raises g3 B without pauses; CNP-cap hypothesis rejected; M5 skew follows start order (amd64 VM CPU-saturated in t3). Addendum in findings/p4-dcqcn-tuning.md; runners in `~/mira-tune` | — |
| R3 | QA (read-only): M5/g2/g3/rp-it criteria | Done: [findings/p4-qa-r3.md](findings/p4-qa-r3.md), 1 P1 (Q01 g3 window timing), 6 P2, 5 P3; Q01–Q12 closed (Q09: no change needed, `cnp_rx` counts only dropped CNPs); verify on VMs in the reruns | — |
| T11 | Docs: M5 real-vs-modelled (Q08 α timer, Q10 byte counter at tcx egress, restart reorder), `rp/README.md`, status lines, docs-build | Queued | 12:00 |
| Ref | References `validation/golden/reference/g{2,3}-{aarch64,x86_64}.txt` | arm64 drafts uncommitted (g3 one is a FAIL run) — redo after Tune2 | 12:30 |
| Gate | `caffeinate -i make smoke-all`, both VMs | Queued | 13:30 |
| Rel | PR, CI, merge, tag `v0.4.0-alpha.1`, publish check, handoff | Queued | 15:00–16:00 |

Known (P4): restarting `mira-rpd` mid-run can reorder a slotted flow's queued packets (crash/restart only); a `mira-pfcd`
restart interrupts running flows (as in P3). Sim queue noise (CPU descheduling) biases multi-hop fairness (why D56 is
relative). Open inconsistency: D56 says D53 applies to g3, but g3 has no fairness check (amd64 g3 Jain 0.90, arm64 1.00):
decide after Tune2 whether g3 gets a D53 check or D56's wording is corrected.

Phase cadence (D23): plan → build → gate → merge → tag, then report and continue. WIP pushes on a phase branch skip
the hook (`--no-verify`, approved 2026-12-01); `caffeinate -i make smoke-all` must pass before a phase merges.
Never `make -n smoke-all` (recipes must stay free of `$(MAKE)` so a dry run stays dry).

## Status

- Target: **v1.0, full scope** (solo + Claude Code subagents). See [plan.md](plan.md) §8 and §14 (decisions D1–D39).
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

- **P3:** spec [specs/p3-lossless.md](specs/p3-lossless.md); decisions D28–D39.
  - `swd-qos` MMU (pools incl. D37 `egress_lossless_pool`, PG/queue accounting, headroom D34), PFC TX/RX + watchdog in
    `mira-swd` (TX in-flight cap 128), `mira-cli` pfc/buffer/watermark/pfcwd; host PFC `rp/pfc` (`mira-pfcd`,
    `sch_bpf` qdisc with pacing D32, `mira-dcb`); perftest 26.04.17 from upstream in `mira-host` (D38).
  - Labs M3 (incast, headroom, HOL; t1 `-q 4`), M4 (ring deadlock, watchdog liveness D39, storm, routing fix;
    clients `-u 16`, wait for server LISTEN). Golden g1/g4 with references for both arches.
  - Gate: `smoke-all` runs both VMs in parallel (logs in `.smoke/`), M0–M4. Last run 2026-12-05 16:44 and again in
    the pre-push hook at `7e62db8`: all PASS on both arches (11 min). amd64 VM is 10 vCPU.

## Next, in order

1. **Finish P4** (below), then tag `v0.4.0-alpha.1`.
2. **Kernel 7.4.y bump (D17)** when stable ships: pins + SHA-256 in `vm/colima/mira-vm.sh`, `up`, `smoke-all`.
3. P5 → P6 → prebuilt binaries → close-out diagrams → v1.0.

## Resuming P4 (new chat)

Kickoff prompt: "Resume clab-mira-rdma P4: read CLAUDE.md and docs/handoff.md (top, 'Resuming P4'), then continue."

1. **State check:** `git status` on `p4-dcqcn` (clean, 3 commits ahead of origin; push them first, `--no-verify` is
   the approved WIP path). `docker ps` on both lab contexts must be empty. Leftovers to delete when allowed:
   `~/mira-tune/` (Tune2 scratch, its ideas are in the tuning finding), `~/.cache/mira-p4-drafts/` (old arm64 drafts,
   delete once the new references exist). Rerun logs of 2026-12-06 10:21–10:30: `~/.cache/mira-p4-reruns/`.
2. **Done 10:00–10:35:** D60 in M5 t3 (30 s settle, `7de78ea`); R3 Q09 closed without a C change (`cnp_rx` is bumped
   only on the `TC_ACT_SHOT` path); T11 docs (`dcf77d0`: M5 real-vs-modelled, `rp/README.md` dcqcn section, g2/g3
   README notes with `Measured: (pending reruns at HEAD)` placeholders, status lines).
3. **BLOCKER, fix first: M5 RP escape on h2 (regression, both arches, 3/3 runs).** Fresh images at `7de78ea`:
   `mira lab verify m5-ecn-dcqcn` fails `t2-paced-h2` = 100 and `t3-paced-h2` = 99–100 (`rp_unslotted` %: h2's flow
   never gets a rate slot), while h1 and h4 are paced. Knock-on failures: t2-xoff-less, t3-jain (0.41 arm64 / 0.79 amd64),
   t3-share, t3-xoff-less, t4-xoff. This is the T6 escape (QP lookup only via own rdma device, slot re-key) coming back,
   or a regression since `ebb2ecb` (T6 was confirmed on arm64, ≤ 0.15% in 7 runs). rp-it (one sender) does not catch it.
   Start: `git log ebb2ecb..HEAD -- rp/ labs/m5-ecn-dcqcn/` and h2's `mira-dcqcn show flows` / `rdma res show qp` in a
   live `mira lab start m5-ecn-dcqcn`. Systematic debugging; Opus if Sonnet fails twice.
4. **rp-it amd64 flake (D58 floor did NOT fix it):** 1/2 again (arm64 2/2). Failing run: all checks pass except
   "no rxe retries at the R_min floor": `out_of_seq_request` h2 +6, `rcvd_seq_err` h1 +6, `duplicate_request` h2 +6,
   `completer_retry_err` h1 +1, 0 qdisc drops, end-of-CE rate 15 Mb/s (above the 9.6 floor). A PSN gap reached the
   responder first, so suspect loss/reorder in the RP path (slot release at recovery, re-key, unslotted packets
   overtaking queued ones) rather than an ACK stall. Next: instrumented rp-it sampling rxe counters + `show
   counters/flows` + switch queue drops each second to find WHEN the gap occurs. Possibly the same root cause as 3.
5. **Then reruns at HEAD, both arches** (fresh images): `rp-it` ×2, M5 verify ×3 amd64 / ×2 arm64, g2/g3 ×3 each;
   verify R3 Q01–Q07, Q10–Q12 in them; record `validation/golden/reference/g{2,3}-{aarch64,x86_64}.txt` (header format
   as g1) and fill the `Measured:` lines in `validation/golden/README.md`; decide g3 D53 fairness check from g3 Jain.
6. `caffeinate -i make smoke-all` on both VMs, PR, CI, merge (push to `main` with output redirected to a file), tag
   `v0.4.0-alpha.1`, verify the image publish, update this handoff, clean the workspace; leave the VMs up.

## P3 notes (history)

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

**Closed 2026-12-05:** D39 (phase B liveness; storms ≥ 1 amended the same day; `-u 16`); g4 refs: arm64 8 of 9
passing since D39 (one unreproduced phase-C flake: h1 flow without result), amd64 6 of 6; g1 refs: arm64 ratio 1.73,
amd64 2.46. Merged by fast-forward, tagged `v0.3.0-alpha.1`.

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
- **rxe QP death after drops (status 9):** a go-back-N replay landing mid-message makes rxe's responder NAK "invalid
  request" and the QP dies (seen after watchdog drops in g4 phase B / M4 t2: 1 of 6 arm64, 3 of 6 amd64 runs). Real
  NICs recover; labs check ring liveness, not single flows. Possible upstream rxe bug, not reported yet.
- **Deferred QA findings:** Q08 (export XSK ring drops, P5 telemetry), Q13 (byte-based host queue limit).
- **Pushing from a backgrounded command:** the pre-push hook runs `smoke-all` (~11 min); if the tool backgrounds the
  push, `git push` can die of SIGPIPE after the hook passes (exit 141, nothing pushed). Redirect push output to a file.
- **Docker context:** `colima start/restart` flips it. Restore it with `docker context use colima`.
- **Mirror outages:** if `archive.ubuntu.com` is unreachable, validate image changes through mirrors; see git history.

## Environment (verify on resume)

```sh
git pull && git status -sb                                             # main, clean
vm/colima/mira-vm.sh up && MIRA_ARCH=x86_64 vm/colima/mira-vm.sh up   # no-op if already running
docker context show                                                    # colima
make DOCKER="docker --context colima" lint go-test go-build docs-build
caffeinate -i make smoke-all                                           # P0 smoke + labs, both arches PASS
```

## Working rules

See CLAUDE.md: orchestrator health checks (never a plain `sleep` as a check: tail the job log and exit on failure,
success or job death), escalation, preflight, open questions as options, clean workspace, containers only, and
`git commit -s`.
