# P4 spec: congestion control (DCQCN reaction and notification points, CNP path), M5

Status: **agreed 2026-12-06**; decisions D40–D54 in
[plan §14](../plan.md#14-decisions-decided-2026-11-29) (§10, §11). Exit criterion (plan §8): flows converge to fair share; lab M5
passes `verify` on arm64 (1000 Mb/s) and on the QEMU amd64 VM (200 Mb/s, D26). Release: tag `v0.4.0-alpha.1`.

**Dependency:** what rxe does with ECN and CNPs on 7.3.6 is being measured on both VMs
([findings/p4-rxe-cnp.md](../findings/p4-rxe-cnp.md), pending). This spec assumes the outcome read from the rxe
source (master, 2026-12): rxe copies the QP's traffic class into the IPv4 ToS, so ECN bits are whatever the app set
(`-T 104` = Not-ECT, `-T 106` = ECT(0)); it never generates CNPs (no CE inspection anywhere in `rxe_recv.c`); it has
no `rxe_opcode[]` entry for opcode 0x81 and drops it unseen ("Reject unknown opcodes before ICRC processing",
v7.1-rc, Cc stable). The design is valid either way: the host agent consumes CNPs before rxe (§3.2), so an rxe that
did react would never see one. If the findings show rxe *does* set ECT or emit CNPs, D44/D41 switch off the agent's
duplicate function per priority; nothing else changes.

## 1. Scope

| In | Out (later) |
|---|---|
| Notification point (NP) on the receiver host: CE detection, per-QP CNP rate limit, CNP generation | NP/RP inside rxe (upstream proposal, plan §12, after v1.0) |
| Reaction point (RP) on the sender host: CNP detection, per-QP DCQCN rate machine, per-QP rate limiting | HPCC, TIMELY, Swift, INT |
| DCQCN math as a pure, property-tested module; parameters scaled to the sim (rate and time) | ns-3 cross-check (P7) |
| Switch: scaled default ECN profile for lossless queues, shown by `mira-cli` | New switch features (P2 WRED/ECN marking is reused as is) |
| Host CLI `mira-dcqcn` (config + show, JSON for checks); metric names defined | Host `/metrics` endpoint, Grafana (P5, with the PFC counters, D47) |
| Lab M5; golden scenarios 2 (DCQCN fair share) and 3 (incast with/without ECN); component test `rp-it` | M6+; siw (iWARP has no CNP) |

## 2. Architecture

```text
 sender host (RP)                                switch (CP)                 receiver host (NP)
 rxe QP ──► tcx egress: classify QP, set ECT ──► mira-swd: queue depth ──CE──► tcx ingress: CE on RoCEv2?
            count bytes per flow                 > Kmin → mark (P2 WRED)       per-QP interval K passed?
        ──► host qdisc (sch_bpf, rp/pfc):                                      └─ ringbuf ─► mira-rpd: build CNP
            PFC skip (D31) + port pacing (D32)                                   (A17 format, DSCP 48)
            + per-flow rate limiter (D42) ◄─ rate ─ mira-rpd: DCQCN RP           AF_PACKET send on eth1
 tcx ingress: CNP (opcode 0x81)? count, ─ringbuf─►  α, Rc, Rt, timers   ◄────── CNP via TC6 (strict) ──┘
              TC_ACT_SHOT (never reaches rxe)
```

One agent per host, **`mira-rpd`** (C + libbpf, GPL-2.0), plays both roles like a NIC (D40). eBPF detects and enforces
on the fast path; userspace decides (plan §4.1: algorithm in userspace). rxe and the kernel are untouched.

### 2.1 Notification point (receiver)

- **Detect** (tcx ingress, `dcqcn.bpf.c`): IPv4, UDP dport 4791, ECN = CE (11), BTH opcode not CNP, priority (from the
  shared `dscp_prio` map, D29) NP-enabled. Key = (src IPv4, BTH DestQP = local QPN). If `now − last_cnp[key] ≥ K`
  (the NP's minimum CNP interval, scaled, §3), set `last_cnp[key] = now` and push `{saddr, lqpn, ts}` to a ringbuf;
  else count `cnp_suppressed`. The CE packet itself continues to rxe unchanged (TC_ACT_OK).
- **Generate** (`mira-rpd`): map local QPN → remote QPN (the sender's QP) from the rdma netlink QP table
  (`RDMA_NLDEV_CMD_RES_QP_GET`, raw netlink over libc, cached, re-read on a miss; a miss after re-read is counted
  `np_unmapped`). Build a RoCEv2 CNP (IB spec Annex A17): Ethernet to the sender's next hop (neighbour table),
  IPv4 DSCP `cnp_dscp` (default 48 → TC6 strict on the switch, P2 default map) Not-ECT, UDP sport = the flow's sport,
  dport 4791, BTH opcode 0x81, P_Key 0xFFFF, BECN = 1, DestQP = sender QPN, PSN 0, 16 reserved bytes, ICRC (computed;
  Wireshark decodes it as a CNP). Send on the port with `AF_PACKET` (through the host qdisc, priority 6). Count
  `cnp_sent` per QP. Field values are checked against Annex A17 and a pcap in task T2.
- Why userspace and not eBPF-only: tc can't emit a new packet while passing the original without rewriting a clone
  (`bpf_clone_redirect` + truncate + ICRC in BPF); ringbuf + AF_PACKET is simpler and debuggable. Its latency
  (tens of µs) is small next to the scaled K (ms, §3).

### 2.2 Reaction point (sender)

- **Detect** (tcx ingress): UDP dport 4791 + BTH opcode 0x81 → `cnp_rx` per QP, ringbuf `{saddr, dest_qp, ts}`,
  `TC_ACT_SHOT`. CNPs never reach rxe (safe even on a kernel without the unknown-opcode fix).
- **Flow = QP** (D43): CNP DestQP is the sender's local QPN; egress packets carry the *remote* QPN. The agent maps
  lqpn → (peer IPv4, rqpn) from the same QP table; egress key = (daddr, BTH DestQP). Up to 64 rate-limited flows per
  host (slots); beyond that a flow is unlimited and `rp_slots_full` counts it.
- **Rate machine** (userspace, `mira-rpd`): per flow, DCQCN (§4) driven by CNP events, a `timerfd` tick (alpha and
  rate-increase timers) and the byte counter (bytes per flow counted by tcx egress, read on each tick). New rate →
  `flow_rate[slot]` (kb/s). A flow with no CNP for long enough returns to line rate and its slot is released.
- **Enforce** (D42, amends plan §4.1 "fq + EDT", same reasoning as D31): the existing host qdisc (`rp/pfc`, `sch_bpf`)
  gains per-flow FIFOs for slotted flows, each with `next_tx`; dequeue reads the flow's *current* rate, so a rate cut
  or increase takes effect on the next packet, not after packets already stamped (rxe keeps up to 64 skbs per QP in
  flight, `RXE_INFLIGHT_SKBS_PER_QP_HIGH`: EDT stamps would replay a stale rate for up to 64 packets: 77 ms at
  10 Mb/s). Order: PFC skip per priority (unchanged), then the earliest eligible flow/priority, then port pacing
  (D32). Paused time earns no flow credit (bounded catch-up as D32). Never drops; rxe's in-flight cap is the
  backpressure (a held QP stops posting until fewer than 16 skbs are out). **Fallback** if the verifier rejects the
  slot scan: tcx egress stamps `skb->tstamp` per flow with lookahead clamped to 4 packets, and the qdisc orders each
  priority by `(tstamp, seq)` in a `bpf_rbtree`; documented as modelled.
- **Qdisc lifetime:** installed while any PFC priority **or** any RP priority is enabled (today: PFC only, D32);
  one helper in `rp/pfc` used by `mira-dcb` and `mira-dcqcn`.
- **ECT** (D44): on RP-enabled priorities tcx egress sets ECT(0) on Not-ECT RoCEv2 packets (like a NIC with ECN
  enabled); ICRC masks the ToS byte, so the packet stays valid; IPv4 checksum fixed incrementally. ECT set by the
  app (`-T 106`) is kept.

### 2.3 Interaction with PFC (D28, P3) and switch ECN (P2)

- DCQCN runs on top of lossless priority 3: ECN must fire **before** PFC. Queue 3's WRED/ECN `Kmax` sits below the
  egress depth at which the ingress PGs reach XOFF under a 2:1 incast (dynamic threshold, §6 of the P3 spec). M5 t4
  teaches the inverse misconfiguration (PFC before ECN). PFC stays as the safety net: zero drops is still asserted.
- Marking stays on enqueue on instantaneous depth (P2); CNPs travel in TC6 (strict), never behind the congested queue.
- RC ACKs carry the QP's traffic class (DSCP 26 + ECT): a CE-marked ACK also triggers a CNP (as on NICs).

## 3. Scale

The P3 profile preserves buffer time (`sim_bytes = real_bytes × sim/real`, time unscaled). That does not carry a
control loop: the sim's base RTT through one userspace switch is far above a real fabric's (P3: 72–258 KB in flight at
the hosts and switches; RTT to be measured, expected ≈ 0.1–1 ms arm64, ms on amd64) vs ~5–10 µs real. DCQCN's timers
(50–55 µs) would fire many times per RTT and the loop would oscillate.

- **Time scale S** (D49): DCQCN timers and the NP interval are multiplied by S = sim base RTT / reference
  real RTT (8 µs), calibrated per arch by measurement (T6), passed as `MIRA_DCQCN_TIME_SCALE` by `mira` from the
  context (as `MIRA_PORT_SPEED`, D26). Rates keep their fraction of line rate; the byte counter keeps its fraction of
  "line rate × timer": `B_sim = B_real × (sim_speed / real_speed) × S`.
- **ECN thresholds:** scaled real values are sub-MTU (≈ 1.5 KB at 1000 Mb/s, 300 B at 200 Mb/s for a 600 KB real
  Kmin), while packets don't scale. Defaults = `max(scaled real, floor)` with floors calibrated by measurement:
  `Kmin ≥ 2 × MTU`, `Kmax ≤ 0.8 × (queue depth at XOFF under 2:1 incast)`, `Pmax` unscaled (D46). Stored in the scale
  profile, printed by `mira-cli show wred` as the derived `ROCE_LOSSLESS` profile. P2 defaults (no WRED) are unchanged;
  labs apply the profile explicitly.
- **Minimum rate floor:** the RP must not hold a QP's 64 in-flight skbs longer than the RC ACK timeout (labs use
  `-u 16` ≈ 268 ms, D39), or rxe retransmits. `R_min ≥ 2 × 64 × (MTU + 58) × 8 / T_ack` ≈ 6 Mb/s at MTU 1500: 0.6%
  of 1000 Mb/s, 3% of 200 Mb/s. `R_min = max(scaled real R_min, floor)`; documented as modelled.

## 4. DCQCN math (`rp/dcqcn/dcqcn.c`, pure)

### 4.1 Algorithm (Zhu et al., SIGCOMM 2015; per flow)

State: current rate `Rc`, target rate `Rt`, `α`, timer stage `T`, byte stage `BC`, byte accumulator. Start
`Rc = Rt = line`, `α = 1`.

- **CNP received:** `Rt ← Rc`; `Rc ← max(R_min, Rc × (1 − α/2))`; `α ← (1 − g)·α + g`; `T = BC = 0`; restart the
  rate-increase timer, clear the byte accumulator. Optional: at most one cut per `rate_reduce_period` (default = K).
- **Alpha timer** (period `T_α`): if no CNP arrived in the last period, `α ← (1 − g)·α`.
- **Increase events:** the rate timer (period `T_i`) fires → `T += 1`; every `B` bytes sent → `BC += 1`. On each event:
  - fast recovery, `max(T, BC) < F`: `Rc ← (Rt + Rc)/2`;
  - hyper increase, `min(T, BC) > F`: `Rt ← min(line, Rt + i·R_HAI)`, `i = min(T, BC) − F`, then `Rc ← (Rt + Rc)/2`;
  - additive increase otherwise: `Rt ← min(line, Rt + R_AI)`, then `Rc ← (Rt + Rc)/2`.
- Clamp `R_min ≤ Rc ≤ Rt ≤ line`.

Integer fixed point (rates in kb/s `u64`, `α` in Q20 (Q10 with g = 1/256 sticks at α = 0.25), `g` as a shift): the same code compiles for
userspace and, if needed later, BPF. Pure functions over a state struct and an event; time is an argument.

### 4.2 Parameters (defaults; `mira-dcqcn` sets each per priority)

| Param | Meaning | Real (400G-class) default | Sim |
|---|---|---|---|
| `K` (NP) | min CNP interval per QP | 50 µs | × S |
| `T_α` | alpha update period | 55 µs | × S |
| `T_i` | rate-increase timer | 55 µs | × S |
| `B` | byte counter | 10 MB at 40G (paper) → 100 MB at 400G | × sim/real × S |
| `F` | fast-recovery stages | 5 | same |
| `g` | α gain | 1/256 | same |
| `R_AI` / `R_HAI` | additive / hyper increase | 0.1% / 1% of line | same fraction |
| `R_min` | minimum rate | 0.1% of line | max(fraction, §3 floor) |
| `Kmin / Kmax / Pmax` (switch) | ECN profile | 5 KB / 200 KB / 1% at 40G (paper) → ×10 at 400G | §3 floors |

Paper values are re-checked against the paper in T1 before they're committed; anything we pick (R_HAI, 400G
extrapolation) is labelled "chosen" in the parameter table of the M5 README.

### 4.3 Pure and property-tested (CLAUDE.md testing rules; no network, no kernel)

Run by `make rp-test` in `images/dev/bpf-c` (seeded random event sequences, 10k cases per property, failing seed
printed; C, D52). Properties: `R_min ≤ Rc ≤ Rt ≤ line` always; a CNP never raises `Rc` and always raises `α`
(unless already 1); without CNPs `α` decays monotonically and `Rc` reaches line in a bounded number of events (computed
from F, R_AI, R_HAI); fast recovery never overshoots `Rt`; identical event streams give identical state (determinism);
two flows with the same state and events stay equal; parameter scaling preserves fractions exactly (round-trip within
1 kb/s); the NP interval filter emits at most `⌈window/K⌉ + 1` CNPs per QP. **Fluid model test:** N ∈ 2..8 flows into
one bottleneck with a WRED marking curve on a queue integrator (pure, deterministic) converge to Jain ≥ 0.95 and
utilisation ≥ 80% within a bounded simulated time, for both S values. This is the offline twin of g2.

## 5. Components and layout

```text
rp/
  pfc/            (P3) qdisc gains flow slots + `flow_rate` map (§2.2); shared qdisc-install helper; README fixed
                  (still describes the pre-D31 fq/EDT design)
  dcqcn/          GPL-2.0, SPDX on every file
    dcqcn.h dcqcn.c     pure DCQCN math + NP interval filter (§4)
    dcqcn.bpf.c         tcx ingress (NP CE detect, RP CNP consume), tcx egress (classify QP, ECT, byte count)
    cnp.c cnp.h         CNP build + ICRC (pure, unit-tested against a captured CNP)
    qptable.c           rdma netlink QP table (lqpn ↔ rqpn, peer)
    mira-rpd.c          agent: load/attach (pins under /sys/fs/bpf/mira/<dev>/dcqcn/), ringbufs, timerfd, rates
    mira-dcqcn.c        CLI shim (D51) talking to mira-rpd over /run/mira/rpd.sock
    test/               property tests, fluid model, CNP golden bytes
    Makefile
```

- Maps shared between the two BPF objects (`dscp_prio`, `flow_rate`, `flow_slot`) are pinned by name
  (`LIBBPF_PIN_BY_NAME`) under the device's pin root; `mira-pfcd` creates them, `mira-rpd` reuses them.
- **Image:** `make rp-build` builds `rp/dcqcn` with `rp/pfc` (both arches, cross-compiled, D16); `mira-host`
  installs `mira-rpd` and `mira-dcqcn`. `mira-host-init` starts `mira-rpd` when `MIRA_DCQCN=on|off` says so (default
  per D50), after `mira-pfcd`; never fatal (same rule as PFC). Env: `MIRA_DCQCN_TIME_SCALE`, `MIRA_PORT_SPEED`.
- **CLI** (D51): `mira-dcqcn rp|np enable|disable <prio>`, `mira-dcqcn set <prio> <param> <value>` (§4.2
  names), `mira-dcqcn show [config|counters|flows] [-j]`. `flows` prints per QP: peer, lqpn/rqpn, `Rc`, `Rt`, `α`,
  stage, CNPs rx, cuts. Counters: `cnp_sent`, `cnp_suppressed`, `np_unmapped`, `cnp_rx`, `rate_cuts`,
  `rp_slots_full`, `ect_set`.
- **Switch:** `swd-qos` scale profile gains the ECN fields (§3) and `swd-config` derives `ROCE_LOSSLESS`;
  `mira-cli show wred` shows it; `config wred ROCE_LOSSLESS ...` overrides. No data-plane change.
- **Metric names** (endpoint in P5, D47): `mira_host_cnp_{sent,rx,suppressed}_total{dev,prio}`,
  `mira_host_rp_rate_bps{dev,qpn,peer}`, `mira_host_rp_alpha{...}`, `mira_host_rp_rate_cuts_total`.

## 6. Lab M5 `m5-ecn-dcqcn`

Topology: the M3 shape (h1, h2, h4 senders → leaf1 → h3 receiver), lossless priority 3 already configured at startup
(M3's end state: switch `pfc_enable 3`, hosts `mira-dcb`), PFC on, `-u 16`, clients started one at a time with the
D38/M4 start discipline. On amd64 the bottleneck port toward h3 runs at SPEED unless measurement shows the senders
can't overload it (then SPEED/2, as M4/D35). Measurement: per-sender bytes from leaf1 ingress-port counters over one
common window (D48, as g1); never absolute rates.

1. **Marks without reaction:** apply `ROCE_LOSSLESS` to queue 3 toward h3; h1 + h2 incast with `-T 106` (ECT, as in
   M2), NP/RP off. Checks: `ecn_marked > 0`; `cnp_sent == 0` on h3; leaf1 sent PFC XOFF (> 0): PFC carries the load.
2. **Close the loop:** enable NP on h3 and RP on h1/h2 (priority 3); repeat. Checks: h3 `cnp_sent > 0`, h1 and h2
   `cnp_rx > 0` and `rate_cuts > 0`; queue 3 drops 0; PFC XOFF on Ethernet0/4 ≤ 50% of task 1's (saved files).
3. **Convergence and fairness:** h1 alone, then h2, then h4 join (staggered by the solution). Over the window after
   the last join + settle: Jain ≥ J and every sender within ±X% of fair share (D53: J = 0.95, X = 20), utilisation of the bottleneck
   ≥ 80% of task 1's; `mira-dcqcn show flows` shows `Rc` near fair share (information).
4. **Tuning: ECN before PFC:** a given profile with `Kmin/Kmax` above the XOFF point → many XOFF, few CNPs; learner
   fixes `Kmin/Kmax` (and sees `Pmax` too high → under-utilisation). Checks: configured `Kmax` < the measured queue 3
   depth at first XOFF (from `show queue watermark` of task 1); PFC XOFF after the fix ≤ 50% of before.

`solution` steps as in M3/M4 (`lab.yaml` `solution:` with waits by polling, no blind sleeps); `solution.md` explains.
**What's real vs modelled:** real: Linux RDMA stack (rxe RC QPs, go-back-N), ECN bits and CE marks on the wire, CNP
packet format (Annex A17, Wireshark-decodable), PFC frames. Modelled: NP and RP live in an eBPF + userspace host agent,
not NIC silicon (CNP latency tens of µs, not sub-µs); per-QP rate limiting in a BPF qdisc; DCQCN timers dilated by S
and thresholds floored at packet sizes (§3), so absolute convergence times and queue depths are not 400G numbers; the
trends (marks before pauses, fewer pauses, fair shares, α and rate shapes) are.

## 7. Golden scenarios (plan §9) and gate

- **g2 `g2-dcqcn-fairness.sh`:** g1's parking-lot topology (`g1-parking-lot.clab.yml`) with `ROCE_LOSSLESS` on every
  switch queue 3 and NP/RP on. Criteria (same on both arches, as D36): all flows progress; 0 drops and 0 headroom
  overflow; CNPs received by all three senders; Jain ≥ J (g1 PFC-only: 0.84–0.93) and h3 / max(h1, h2) ≤ 1.25 (g1:
  ≥ 1.4); sw3 PFC XOFF ≤ 50% of a g1 run in the same script (phase A = g1 config, phase B = DCQCN: the "repair").
- **g3 `g3-incast-ecn.sh`** (D54): 3:1 incast on one leaf, PFC on. Phase A PFC only, phase B + DCQCN.
  Criteria: 0 drops both; B's pause duration on the senders' ingress ports ≤ 25% of A's; B's bottleneck throughput
  ≥ 85% of A's; B's queue 3 peak watermark < A's.
- References in `validation/golden/reference/g{2,3}-{aarch64,x86_64}.txt` (output, date, commit, images).
- **Gate:** M5 joins `mira lab verify --all` automatically (embedded `m*` dir). New component test `rp-it`
  (`validation/p4-dcqcn/rp-it.sh`, like `swd-it`: CE → CNP within K per QP, interval filter holds, CNP consumed before
  rxe (rxe counters unchanged, QPs alive), RP rate drops and recovers to ≥ 95% of line, ECT set, 0 host drops) runs
  in `smoke-all` after `swd-it`. Golden scenarios stay manual (as g1/g4). Budget: M5 verify ≤ 5 min, `rp-it` ≤ 2 min
  per arch; `smoke-all` ≤ 16 min (was 11).

## 8. Work breakdown (Sonnet unless noted; every brief repeats the CLAUDE.md waiter/cleanup rules)

| # | Task | Depends | Verify |
|---|---|---|---|
| T1 | DCQCN math + NP filter + property tests + fluid model (`rp/dcqcn/dcqcn.[ch]`, `test/`), `make rp-test` | — | `make DOCKER="docker --context colima" rp-test` |
| T2 | CNP builder + ICRC (pure, golden bytes from a pcap) and QP-table reader | — | `rp-test`; on a VM: `rdma res show qp` vs `mira-dcqcn show flows` |
| T3 | Qdisc flow slots + `flow_rate` (rp/pfc), qdisc-install helper, README fix; fallback EDT only if the verifier refuses (Opus if stuck twice) | — | `rp-build`; on a VM: one slotted flow at 10% / 50% of line ±5%, PFC storm still holds 0 B, `mira-dcb` M3 unchanged |
| T4 | `dcqcn.bpf.c` (tcx ingress/egress) | — | `rp-build`; VM: CE-marked replay (scapy in a test container) → ringbuf event; CNP → SHOT |
| T5 | Calibration (base RTT per arch, idle and loaded; XOFF depth under 2:1 incast) → S, ECN floors, R_min: `docs/findings/p4-calibration.md` | — (existing images) | numbers on both VMs, 3 runs each |
| T6 | `mira-rpd` + `mira-dcqcn` (+ host-init, Dockerfile, `rp-build`) | T1–T4 | `rp-it` draft passes on arm64 |
| T7 | Switch `ROCE_LOSSLESS` derived profile + `show wred` | T5 | `make ... lint go-test` + `cargo test -p swd-qos -p swd-config` in the rust dev image |
| T8 | `rp-it` component test + `smoke-all` wiring | T6 | `rp-it` 3× amd64, 1× arm64 |
| T9 | Lab M5 (drafts may start after T5) | T6, T7 | `mira lab verify m5-ecn-dcqcn` 3× amd64, 2× arm64 |
| T10 | g2, g3 + references | T6, T7 | 3 runs per arch, references recorded |
| T11 | Docs: lab pages, `rp/README.md`, plan §14 (D40+), handoff, status lines | T9, T10 | `make ... docs-build lint` |

Parallel: wave 1 = T1, T2, T3, T4, T5 (independent files; T5 uses VMs, the others containers only); wave 2 = T6, T7;
wave 3 = T8, then T9 ∥ T10; T11 last. At most one VM job per VM at a time.
**QA (qa-reviewer, read-only, P0–P3):** R1 after wave 1 on `dcqcn.[ch]` + tests (math vs paper, fixed-point
overflow, property strength) and on the qdisc change (no drop path, verifier-safe bounds, catch-up); R2 after T6 on
`dcqcn.bpf.c` + `mira-rpd` (packet parsing bounds, CNP format, socket/netlink input validation, races between ringbuf
and timers); R3 before merge on M5/g2/g3 criteria (non-vacuous, ratios only). Then full `caffeinate -i make smoke-all`,
PR, merge, tag `v0.4.0-alpha.1`.

## 9. Risks (plan §12 additions)

| Risk | Mitigation |
|---|---|
| rxe reacts/does not react differently than read (findings pending) | Agent consumes CNPs first; per-priority switches for ECT/NP duplication (Dependency note, top) |
| Userspace loop jitter (QEMU amd64) makes DCQCN oscillate or converge slowly | S calibrated per arch; fluid-model property test; criteria on windowed shares, not instantaneous rates |
| Qdisc flow-slot code exceeds the verifier or costs too much CPU on amd64 | EDT + rbtree fallback (§2.2); slot count 64; measure CPU in T3 |
| Low rates hold QPs past the ACK timeout → go-back-N, QP death (status 9) | `R_min` floor from in-flight × ACK timeout (§3); `rp-it` asserts no retries at R_min |
| Thresholds: ECN can't fire before PFC at 200 Mb/s (small pools) | Calibrated floors (T5); if impossible, M5 uses a larger lab buffer profile and says so |
| QP-table polling misses short-lived QPs | Re-read on a miss; counted `np_unmapped`; perftest QPs live for the run |
| Smoke-all time grows past budget | M5 tasks share one incast setup; golden stays manual |

**Not claimed:** NIC-silicon CNP latency or rate-limiter precision; absolute convergence time, queue depth or
throughput at 400G; DCQCN on siw/iWARP; IPv6 (D17); interoperability of our CNPs with a real NIC beyond format.

## 10. Proposed decisions (recorded unless the user objects)

| # | Decision |
|---|---|
| D40 | One host agent `mira-rpd` does NP and RP (like a NIC); eBPF detects/enforces, userspace decides; rxe untouched |
| D41 | CNP path: NP detects CE in tcx ingress with a per-QP interval filter in BPF, `mira-rpd` builds a standard A17 CNP (DSCP 48, BECN, sender QPN from the rdma netlink QP table, ICRC) and sends it with AF_PACKET; RP consumes CNPs in tcx ingress (SHOT) so rxe never sees one |
| D42 | Per-QP rate limiting in the existing `sch_bpf` host qdisc with the rate read at dequeue (amends plan §4.1 "fq + EDT", as D31 did for PFC); installed while PFC or RP is enabled; EDT + rbtree as the documented fallback |
| D43 | Flow = QP, egress key (daddr, BTH DestQP); ≤ 64 slots per host, overflow counted |
| D44 | RP-enabled priorities get ECT(0) set by tcx egress; app-set ECT kept |
| D45 | DCQCN math in integer fixed point, pure module; parameters given as real 400G values plus the §3 scaling rule |
| D46 | Switch ECN defaults: derived `ROCE_LOSSLESS` profile = max(scaled real, calibrated floor), Kmax below the XOFF depth; applied by labs only |
| D47 | Host `/metrics` lands in P5 with the PFC counters; P4 fixes the names and `mira-dcqcn show -j` |
| D48 | Fairness is measured from switch ingress-port counters over one common window with staggered client starts (g1 method, D36) |

## 11. Decisions on the open questions (2026-12-06)

D40–D48 above are accepted. Answers, recorded in [plan §14](../plan.md#14-decisions-decided-2026-11-29):

- **D49** timer scaling: per-arch time scale S = measured sim RTT / 8 µs, set by `mira` from the context.
- **D50** DCQCN off by default in `mira-host`; M5+ labs enable NP/RP explicitly.
- **D51** config surface: `mira-dcqcn` shim with generic DCQCN-paper parameter names.
- **D52** C + libbpf in `rp/dcqcn`; math property-tested with a seeded C harness.
- **D53** fair share: Jain ≥ 0.95 and every flow within ±20% of fair share, both arches.
- **D54** goldens g2 and g3, manual with per-arch references (not in `smoke-all`).
