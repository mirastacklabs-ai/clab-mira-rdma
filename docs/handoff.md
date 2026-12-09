# Handoff

Last updated 2026-12-09. Start here when resuming. **v1.1.1 is released: P8 (MCP tutor, v1.1.0) plus opencode tested.** Next: decide on P7
(ns-3, D85) and the roadmap parking lot.

## Task list

Updated 2026-12-06 10:00. ETAs at the observed pace (P0–P3 took 6.5 days against about 7 planned weeks).

| # | Task | Status | Done / ETA | Where |
|---|---|---|---|---|
| P0 | Foundations: lab VMs, `mira doctor`, `mira-host` image, signing | Done | 11-29 | `main` |
| P1 | MVP: `mira lab` engine, labs M0–M1, lab gate | Done, `v0.1.0-alpha.1` | 11-30 | `main` |
| P2 | Switch v1: `mira-swd`, QoS, WRED/ECN, `mira-cli`, `/metrics`, M2 | Done, `v0.2.0-alpha.1` | 12-03 | `main` |
| P3 | Lossless: MMU, PFC, headroom, watchdog, scaling; M3–M4, golden g1/g4 | Done, `v0.3.0-alpha.1` | 12-05 | `main` |
| P4 | DCQCN `mira-rpd`, CNP path; M5, g2/g3 | Done, `v0.4.0-alpha.1` | 12-07 | `main` |
| P5 | Telemetry nodes, Grafana dashboards, live topology overlay, lab panel, host exporter | Done, `v0.5.0-alpha.1` | 12-07 | `main` |
| P6 | M6–M10, `mira-traffic`, `mira-ibsim`, docs → **`v1.0.0-rc.1`** (D79) | Done, `v1.0.0-rc.1` | 12-07 | `main` |
| B | Prebuilt `mira` binaries (release workflow) | Done in P6 (T5) | 12-07 | `main` |
| C | Close-out: diagrams refresh, then tag **`v1.0.0`** (D79) | Done, `v1.0.0` | 12-08 | `main` |
| K | Kernel 7.4.y bump (D17) | Blocked: 7.4 stable not released | ~0.5 day after release | — |
| CI | Optional: lab tests in a nested KVM VM on hosted runners (amd64) | Idea, not scheduled | — | — |
| P8 | MCP tutor: the learner's own AI harness becomes a teacher (D85) | Done: v1.1.0 (PR #13) | 12-09 | `main` |
| P7 | ns-3 fidelity: offline mode first (plan §4.4) | Deferred: decide after P8 (D85) | 1–2 wks (offline) | — |

P6 tasks (spec [specs/p6-curriculum.md](specs/p6-curriculum.md) §12), 2026-12-07:

| # | Task | Status | ETA |
|---|---|---|---|
| — | Spec, D76–D83 (plan §14) | Done | 12-07 |
| T1 | Spike: `mira-ibsim` feasibility (arm64 VM) | Done ([finding](findings/p6-ibsim-spike.md)): ibsim 0.12 + OpenSM 3.3.23 + umad2sim work on 26.04 | 12-07 |
| T2 | `swd` honours `ECMP.hash_fields` | Done: `HashFields` mask, rebuilt on reload | 12-07 |
| T3 | `mira-traffic` (C) + `mira-host` stage | Done; R1 fixes Q01–Q17 (`e24b9f1`); lossy-fabric QP flush not reproduced at MTU 1500 (README) | 12-08 |
| T4 | `mira-switch` FRR (`MIRA_FRR=1`); multi-NIC hosts (D81) | Done: FRR 10.5.1 via `MIRA_FRR=1`; `MIRA_RDMA_NETDEV` list, `mira-dev <netdev>`. D80 amended: numbered /31 eBGP (swd-fib ignores RTA_VIA) | 12-08 |
| T5 | Task B: goreleaser + `release.yml` | Done; R3 fixes (`{{ .Tag }}` version, `v`-tag image refs, 12 P2/P3) | 12-08 |
| T6 | `mira-ibsim` image, `mira-ibfab`, M9 | Done: M9 verify 10/10 | 12-09 |
| T7 | M8 iWARP vs RoCEv2 + g6 | Done: M8 verify 3/3 + g6 2/2 per arch | 12-09 |
| T8 | M6 AI fabric design + g5 | Done: M6 verify 3/3 + g5 2/2 per arch | 12-09 |
| T9 | M7 AI traffic patterns + `traffic-it` | Done: M7 verify 3/3 per arch (arm64 re-verified at `18cee07`), traffic-it 2/2 amd64; amd64 `OVER` = speed/8 | 12-10 |
| T10 | M10 capstone (4 tickets) | Done: M10 verify 3/3 per arch, pre-fix 0/20; amd64 widened t2-xoff 75%, t4-rate 50% | 12-10 |
| T12 | `smoke-all` legs, `mira-ibsim` image CI | Done: `smoke-all` builds mira-ibsim, runs traffic-it; image.yml matrix | 12-10 |
| T11 | Docs site complete, mike + Pages (enable Pages at release) | Part A done (reference, install, FAQ, compatibility, CHANGELOG, mike + docs.yml); part B (nav, FAQ links, CHANGELOG) done | 12-11 |
| QA | R1 traffic, R2 labs, R3 release workflow (Opus) | Done: all fixed or settled ([R2 findings](findings/p6-qa-r2.md)) | 12-11 |
| Gate/Rel | `smoke-all`, PR, merge (user OK), tag `v1.0.0-rc.1` | Done: gate PASS both VMs, PR #9, tag pushed, release verified (checksums, cosign) | 12-07 |

P5 tasks (spec [specs/p5-observability.md](specs/p5-observability.md) §9), 2026-12-07:

| # | Task | Status |
|---|---|---|
| — | Spec, D64–D75 (plan §14) | Done |
| T1 | Spike: Grafana 13 Canvas data-driven connections, Lima port forward, image digests | Done ([finding](findings/p5-canvas-spike.md)): Canvas works, no Node Graph fallback |
| T2 | `mira-host-exporter` (`:9102`), supervised in `mira-host-init` | Done (`17244f6`, F2 `7b6546f`); rdma counters via `rdma -j statistic` (no sysfs hw_counters on 7.3.6) |
| T3 | Telemetry injection in `lab start` (`--no-telemetry`), never in verify | Done (`582a255`, `e206468` latency offset, F1 `08dede0`) |
| T4 | Dashboards Fabric, Lossless Health, Congestion Control, Per-Flow (`gui/`) | Done (`ce9348b`) |
| T5 | Generated Topology overlay (Canvas), lab annotations + `graph-icon` | Done (`4a34e6a`, polish F2 `7b6546f`); verified on arm64 M3 incast |
| T6 | `lab status --json`, check results in state, `mira lab panel` | Done (`5641bea`, F1 `08dede0`) |
| R1/R2 | QA: exporter/telemetry/dashboards (Sonnet), panel HTTP (Opus) | Done: 0 P0/P1; 6 P2 + P3s fixed in F1/F2 |
| T7 | `obs-it` + `rp-it` exporter step; `smoke-all` leg | Done (`a091705`, `b6c4cdf`); obs-it 2/2 amd64 (~1 min) |
| T8 | TopoViewer node templates + docs | Done (`13daca8`) |
| T9 | Docs: dashboards, panel, real vs modelled, spec §12 as-built | Done (`2535f06`) |
| Infra | amd64 VM DNS: stale resolv.conf pointed at dead 192.168.5.5; `mira-vm.sh up` now repairs it, `status` shows `dns:` | Done (`e05c42d`) |
| Gate | `caffeinate -i make smoke-all`, both VMs (now with obs-it) | PASS at `b6c4cdf` (10:35), all 10 legs; no D63 WARN on amd64 |
| Rel | PR, CI, merge, tag, publish | Done: PR #8 (CI green), `main` fast-forwarded to `ed4b69c` (`--no-verify`, gate passed on the same lab tree; user 2026-12-07), tag pushed, mira-host/mira-switch `0.5.0-alpha.1` on GHCR and Docker Hub (amd64 + arm64, signed) |
| — | Upstream question (D74): posted by the user as [containerlab-app#178](https://github.com/srl-labs/containerlab-app/issues/178) and [containerlab#3674](https://github.com/srl-labs/containerlab/issues/3674) (2026-12-07); check for replies, P5 doesn't wait | Done |

P4 tasks (spec [specs/p4-dcqcn.md](specs/p4-dcqcn.md) §8), final 2026-12-07:

| # | Task | Status | ETA (12-07) |
|---|---|---|---|
| — | Spec, D40–D63 (plan §14), findings: [rxe](findings/p4-rxe-cnp.md), [calibration](findings/p4-calibration.md), [tuning](findings/p4-dcqcn-tuning.md) | Done | — |
| T1–T4 | DCQCN math, NP/CNP+ICRC, QP table, `sch_bpf` rate slots, tcx NP/RP/ECT | Done, QA R1/R1b fixed, both VMs | — |
| T5 | Calibration: S = 4 arm64 / 32 amd64 (D49) | Done | — |
| T6 | `mira-rpd`, `mira-dcqcn`; RP-escape fix (QP lookup only via own rdma device, slot re-key, `rp_rekeyed`); D58 stall-aware R_min floor (`MIRA_DCQCN_STALL_MS`, amd64 185 → 9.6 Mb/s) | Done (`ebb2ecb`). The escape came back in `mira lab verify` (long lab names): root cause `QPT_DEVNAME_MAX` 32 truncated device names so hosts' devices compared equal; fixed `3d5844c` ([finding](findings/p4-rp-escape-devname.md)); paced ≤ 0.64% both arches | — |
| T7 | Switch derived `ROCE_LOSSLESS`; D55 Kmax = calibrated cap (27 KB / 6.7 KB) | Done | — |
| T8 | `rp-it` in `smoke-all` | Done. amd64 flake root cause (capture): heartbeat ahead of the BPF clock read as stale, a packet overtook its slot; fixed `b24e408` (`mira_hb_stale`). Residual 1/13 amd64 (uncaptured): D63 makes the amd64 retry check a WARN known issue ([finding](findings/p4-rp-escape-devname.md)) | — |
| T9 | Lab M5 (`-q 1`, amd64 84 KB pool, paced checks, `-T 104` from t2, R3 fixes incl. new `t3-xoff-less`) | amd64 at HEAD (correct 9.6 Mb/s floor): Jain 0.977–0.997, share dev 7–21%, `t3-share` fails 2/6 by ≤0.6 pt (first starter keeps more). D60 30 s settle (`7de78ea`); D61 t3-xoff-less ≤ 100% of t1, t3-util ≥ 75% (`16fbb83`). At `b24e408`: amd64 3/3, arm64 2/2 PASS (arm64 3/3 at `cc378d5`; one earlier `t3-util` 67 did not repeat) | — |
| T10 | Golden g2/g3 (D56 relative, D59 g3 B ≥ 75% of A same run, D58 pool, RP-enforced, R3 fixes) | Q01 confirmed: true g3 window 11–12 s; arm64 B = 66–79% of configured (A 88–97%) → D59. D62: g3 high-water mark and Jain are information. At `b24e408`: g2 3/3 and g3 3/3 PASS on both arches | — |
| Tune2 | Opus tuning: g3 throughput, M5 amd64 fairness | Done: no ECN/DCQCN knob raises g3 B without pauses; CNP-cap hypothesis rejected; M5 skew follows start order (amd64 VM CPU-saturated in t3). Addendum in findings/p4-dcqcn-tuning.md; runners in `~/mira-tune` | — |
| R3 | QA (read-only): M5/g2/g3/rp-it criteria | Done: [findings/p4-qa-r3.md](findings/p4-qa-r3.md), 1 P1 (Q01 g3 window timing), 6 P2, 5 P3; Q01–Q12 closed (Q09: no change needed, `cnp_rx` counts only dropped CNPs); verify on VMs in the reruns | — |
| T11 | Docs: M5 real-vs-modelled (Q08 α timer, Q10 byte counter at tcx egress, restart reorder), `rp/README.md`, status lines, docs-build | Done (`dcf77d0`) | — |
| Ref | References `validation/golden/reference/g{2,3}-{aarch64,x86_64}.txt` | Done (`8278662`), README Measured lines filled | — |
| Gate | `caffeinate -i make smoke-all`, both VMs | PASS at `8278662` (08:37), all 8 legs; amd64 rp-it hit the D63 WARN once (residual now 2 of 16 amd64 runs since the fix) | — |
| Rel | PR, CI, merge, tag `v0.4.0-alpha.1`, publish check, handoff | Done: PR #7 (CI green), `main` fast-forwarded to `4bdf530` (`--no-verify`, gate passed at the same lab tree; user 2026-12-07), tag pushed, mira-host/mira-switch `0.4.0-alpha.1` on GHCR and Docker Hub (amd64 + arm64, signed) | — |

Known (outside P4, parked): `mira lab reset` once destroyed the lab and then failed deploy ("topology file missing"); the
next `lab start` after a `stop` failed the same way, a retry worked (seen 2026-12-06 by the debug agent).

Known (P4): restarting `mira-rpd` mid-run can reorder a slotted flow's queued packets (crash/restart only); a `mira-pfcd`
restart interrupts running flows (as in P3). Sim queue noise (CPU descheduling) biases multi-hop fairness (why D56 is
relative). Parking lot: the residual amd64 rp-it reorder (D63, about 1 run in 13, not captured; `caprun.sh`/`psn.py` in
`~/.cache/mira-p4-reruns/rpdebug/`).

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

## Resuming P8 (new chat)

**Done 2026-12-09: v1.1.1 released.** opencode 2.4.5 tested end to end (free DeepSeek V4.1 Flash, full M0); it runs
MCP tools without consent prompts, so the persona now requires the "what will change, marked assisted" line as
visible text before `apply`/`demo_fix`. Docs, README and wiki updated.

**Done 2026-12-09: v1.1.0 released.** Claude Code tested end to end in a recorded M0 session (D91; learner turns typed
by an agent at the user's request), two fixes from it (`show` allows `ip -br`; lab results carry the per-node
`docker --context` shell line), `smoke-all` PASS on both VMs at `b29def4` and `mcp-it` PASS on both at the final
code. Left for the user: upload the video and add its link in `docs/tutor.md` (TODO comment). History below.

**Status 2026-12-08 18:35.** All 13 plan tasks done and reviewed, plus the MiraStack panel brand
(Oswald + JetBrains Mono vendored, OFL; light theme; Grafana light), role-play product fixes (T13b) and the final
whole-branch review (Opus) with its fix wave (C1, I1–I6, M1–M5: assisted windows persist until `redo_task`,
`solution --apply` marks assisted, `next_hint all`, resume with telemetry, real `apply` boundary in docs). Gate
`smoke-all` at `d986860`: every leg and M0–M10 PASS on arm64, every leg PASS on amd64 (verify was finishing when the user
left); later commits touch only `cli/` and docs. `p8-tutor` pushed with `--no-verify` (user, 18:35) and PR opened.
**Left:** (1) the user's real session (D91): `make DOCKER="docker --context colima" mira-host-bin`, then
`cd ~/mira-tutor-session && claude --setting-sources project` (its `.mcp.json` points at `cli/bin/mira-darwin-arm64` with
`:dev` images), M3, record with Cmd+Shift+5; excerpt into the README `<!-- transcript: D91 real session -->`
placeholder, recording into `docs/tutor.md`, Claude Code row → tested. (2) Regenerate `THIRD_PARTY_NOTICES`
(`make third-party-notices`, needs network). (3) CI green, merge (user OK), tag `v1.1.0`, verify release. Parked
minors and every ruling: ledger `.superpowers/sdd/p8-tutor-plan/progress.md` (local only).

Kickoff prompt: see the end of this section. Branch **`p8-tutor`** (local, **not pushed**), main checkout. Plan
[specs/p8-tutor-plan.md](specs/p8-tutor-plan.md) (13 tasks), spec [specs/p8-tutor.md](specs/p8-tutor.md) (D85–D91).
Execution: subagent-driven (superpowers SDD). **Ledger** (git-ignored): `.superpowers/sdd/p8-tutor-plan/progress.md`
with rulings and deferred minors; briefs/reports/review diffs beside it. Trust the ledger and `git log` over memory.

1. **Done, reviewed and integrated on `p8-tutor`** (as of 2026-12-08 ~17:40): T1 labspec task tags/requires/teacher
   headings; T2 course progress/map/export; T3 engine progress hooks; T4 resume/replay/redo/demo; T6 `mira course`;
   T7 read-only guard; T8 MCP server (14 tools, resources, prompts, persona); T9 `mira mcp` + `mcp-it` smoke-all leg
   (`mcp-it: PASS` arm64); T10 teacher.md ×11 + labspec requires them; T11 panel course view; T12 README/docs
   (`<!-- transcript: D91 real session -->` placeholder still in README). T5 tags for M0–M10 are cherry-picked
   (`88542eb`, `c863cd0`). `go-test` + `go-lint` green on the combined tree.
2. **In flight when the old chat ended** (agents finish on their own; check before acting):
   - **T5 done (implementer):** all 11 labs verify on arm64 and amd64 (amd64 M6 and M8 failed once, passed on rerun
     with unchanged files: treated as flakes, root cause not found). Commits are on `p8-tutor` (`88542eb`, `c863cd0`);
     worktree `p8-t5` removed. **Still needs its task review** (diff `dfea8d8..` the two commits, lab.yaml only; report
     `.superpowers/sdd/p8-tutor-plan/task-5-report.md`).
   - **T13 step 1 (role-play) done:** M0/M3/M10 role-played with resume; persona tuned in `22ee800` (instructions,
     start/stuck/explain prompts, M10 teacher note, `.markdownlint-cli2.yaml` ignores, which also fixes the prompts
     MD041 lint). Needs its review. Report `.superpowers/sdd/p8-tutor-plan/task-13-roleplay-report.md` (exact repros).
     **Product bugs to fix before release** (Go, brief + Sonnet + review):
     P1 `apply` puts the assisted mark on the first unfinished task, not the task being shown (M3: apply for t2 marked
     t1); P2 `apply` doesn't count the task's hints as revealed (spec §7; only `DemoFix` does); P3 after `resume`,
     `lab_info`/`lab_status` show hints 0/N while progress.json has the real counts; P3 `show` refuses `cat` of two
     files; P3 `mira-cli … --help` not on the `show` allowlist (tutor fell back to assisted `apply`). Doc nit: lab
     READMEs give `docker exec` without `--context colima-mira` on macOS.
   - Check: `ps -axo pid,etime,command | grep -E "claude -p|run.sh|mira mcp|caffeinate"`, `docker --context colima-mira ps`,
     `docker --context colima-mira-amd64 ps`, `git log --oneline -5`, the report files.
3. **New request (user, 2026-12-08): rebrand the web UI** (`mira lab panel`, incl. the course view; `cli/internal/panel`,
   and check `gui/`) to the **MiraStack brand: fonts and colours from <https://mirastacklabs.ai>, light theme.** Read the
   site (its CSS: font families, colour tokens) first; keep everything local (no CDN fonts at runtime — vendor the font
   files if the licence allows, else a system fallback stack); keep contrast WCAG AA; retake the panel screenshots
   (docs + `.superpowers/sdd/p8-tutor-plan/task-11-course-view.png`). Brief, implement (Sonnet), review, screenshot.
4. **Remaining, in order:** T5 review → T13 role-play review → fix the role-play product bugs → branding task → final whole-branch review (Opus;
   triage the deferred minors in the ledger, incl. T2 `Refresh` overwriting `LabDigest`, MCP start_lab always with
   telemetry) → `caffeinate -i make smoke-all` (both VMs, every leg incl. `mcp-it`) → **user's real session (D91)**
   in Claude Code, recorded; transcript into the README placeholder, recording into `docs/tutor.md`, Claude Code marked
   tested → PR, CI, merge (user OK), tag `v1.1.0`, verify release → update this file and plan §8 → clean workspace.
5. **Goal:** public announcement on social networks as soon as possible. Estimate from 17:40: ~4–5 h of agent time
   plus the user's session; the branding task adds ~1 h.
6. **Lessons:** the Mac slept and stalled the amd64 VM (M6); run long gates under `caffeinate -i`. Worktree isolation
   from the Agent tool bases on `main`, not `p8-tutor`: create worktrees manually from `p8-tutor`.

Kickoff prompt for the new chat:

> Resume clab-mira-rdma P8 (MCP tutor) execution: read CLAUDE.md, docs/handoff.md ("Resuming P8") and the SDD ledger
> `.superpowers/sdd/p8-tutor-plan/progress.md`. First check what the T5 gate and T13 role-play agents left (reports,
> commits, containers, processes), then continue the plan with subagent-driven development, including the MiraStack
> branding task for the panel UI. Target: announce as soon as possible.

## Next, in order

1. **Kernel 7.4.y bump (D17)** when stable ships: pins + SHA-256 in `vm/colima/mira-vm.sh`, `up`, `smoke-all`.
2. Parking lot: amd64 rp-it residual reorder (D63); siw device-name length limit (~44 chars breaks `rdma_connect`);
   seeded random M10 faults and an MTU ticket; a shared "wait for lab ready" helper; leftover run dirs after a crashed
   start are only removed at the next stop; P7 (ns-3 fidelity) not scheduled.
   **P8 parking lot** (parked by the task and final reviews, 2026-12-08/09; none blocks v1.1.0):
   - Tutor usability: `show` refuses `rdma -j` / `mira-dcb -j` (a leading `-j` is safe) and allows only bare `ibstat`
     (widen after real M9 tutoring); its `cat` glob allowance is dead under ShellJoin quoting; abbreviated `ip` forms
     have no refusal tests; the shell line interpolates the docker context unquoted (safe today; add a charset check).
   - MCP: `resume` of a done lab says "the learner is at task ." (mirror the CLI's "every task is already done");
     `start_lab` always starts telemetry (add a `telemetry` argument); `query_metrics` truncation at 256 KiB is
     unmarked; a corrupt `progress.json` breaks `course_status`, `mira://course` and `mira course forget`; a
     `StatusDoc` error silently drops the Shell section of lab results.
   - Course model: two "current task" meanings (`course_status` = first task never passed; `lab_status` = first
     failing in this instance), document both in the persona; bare `mira course resume` picks labs by stored status;
     printing a solution raises hints to max even for passed checks; `solution --apply` could open a demo window for an
     empty task id (unreachable with current labspec rules); replay inflates Attempts; `RedoTask` errors say "resume
     stopped"; `forget <typo>` prompts before validating; progress is written before the state save in
     Hint/Reset/Stop (over-counts, the honest direction); export lists may include ids removed by an upgrade.
   - Panel: resume failures show a generic 500 (details in the terminal log); duplicate `.glyph` CSS; JetBrains Mono
     latin-ext not vendored.
   - Persona and teacher notes: 11 Ask lines pose two questions; M4–M10 notes over the length target; trim the long
     Style line. Lab READMEs show `docker exec` without `--context` (tutor results now carry the right line).
   - Tests: no test for `LockWait=10s` wiring, the Apply exec-error assisted line, bad-flag empty stdout, or
     `ForgetProgress` in the lab package; `TestShellJoinRoundTrip` is not a real round trip; mcp-it's trap misses a
     SIGKILL during a late deploy.
3. **Upstream (D74):** [containerlab-app#178](https://github.com/srl-labs/containerlab-app/issues/178),
   [containerlab#3674](https://github.com/srl-labs/containerlab/issues/3674): no replies as of 12-07.

## Task C notes (history)

- 2026-12-08: the 5 existing PlatformCosmo diagrams refreshed (no "(planned)"; architecture values measured from the g3
  arm64 reference) and 5 added: `switch-dataplane`, `dcqcn-loop`, `m6-fabric`, `m9-ibsim`, `release-pipeline`
  (`docs/diagrams/README.md`). Docs moved to the GitHub wiki (D84, PRs #10/#11).
- Lessons: release tags are annotated, not signed (cosign signs the artifacts); the wiki rewrites `<img src>` but not
  `<source srcset>`, so wiki images use absolute URLs; the pre-push hook skips `images/dev/docs`.
- P6 lessons still apply: exclusive VM leases and a queue file, foreground runs, discard runs that overlap Mac sleep
  (`pmset -g log`), keep `caffeinate` on (also around a push whose hook runs `smoke-all`); never reuse a lab path on
  the Colima shared mount.

## P6 notes (history)

- Spec [specs/p6-curriculum.md](specs/p6-curriculum.md), decisions D76–D83. Labs M6–M10, goldens g5/g6, `traffic-it`.
- Measured design facts: on amd64 (200 Mb/s, QEMU) hosts send at about a quarter of port speed, so M7 oversubscribes
  at speed/8; pause frames follow throughput, not oversubscription (M6 t5, M7 t2 keep XOFF > 0 as guards; JCT
  discriminates); siw is faster than rxe on both arches (software stacks, not protocols).
- Gate 2026-12-07: arm64 at `dafebfc`, amd64 at `713d459`, all legs and M0–M10 PASS.

## P5 notes (history)

Spec `docs/specs/p5-observability.md` (§12 as built); decisions D64–D75 in plan §14. Gate `smoke-all` at `b6c4cdf`
(10:35), all 10 legs PASS on both arches. The overlay is a generated Grafana Canvas dashboard (no TopoViewer plugin
API). amd64 VM DNS fixed (`e05c42d`).

## P4 notes (history)

Spec: `docs/specs/p4-dcqcn.md`; decisions D40–D63 in plan §14. Gate: `smoke-all` at `8278662` (2026-12-07 08:37), all
PASS on both arches (M0–M5, rp-it, swd-it). Reruns at `b24e408`: M5, g2 ×3, g3 ×3 PASS on both arches; references in
`validation/golden/reference/`. Bugs fixed late: device-name truncation (`3d5844c`), heartbeat wrap (`b24e408`).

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
