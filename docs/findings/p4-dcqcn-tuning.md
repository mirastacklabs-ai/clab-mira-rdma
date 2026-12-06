# P4 finding: DCQCN tuning (utilisation and fairness)

Date: 2026-12-06. Goal: DCQCN parameters that keep utilisation and converge to fair shares on both arches, against the
agreed criteria (D53; g2: h3/max(h1,h2) <= 1.25 and sw3 XOFF B <= 50% A; g3: throughput B >= 85% A and pause B <= 25% A;
M5 checks). Criteria were not changed. Inputs: [p4-calibration.md](p4-calibration.md) (S = 4 arm64, 32 amd64; XOFF
depth; R_min floor).

## Method

- Scratch copies of `validation/golden/g2-dcqcn-fairness.sh` and `g3-incast-ecn.sh` with runtime overrides only (no
  rebuild): switch `mira-cli config wred ROCE_LOSSLESS --min/--max/--prob`, ingress lossless pool size by config
  reload, host `mira-dcqcn set 3 <param> <value>`, `MIRA_PACING_BURST`, `MIRA_DCQCN_TIME_SCALE`. Extra probes: Rc of each
  sender sampled about 3 times per second in the window, `mira-dcqcn show counters` per host, per-port XOFF and marks
  per switch, and (g2) a 40 Hz in-switch sampler of queue 3 depth and PG 3 XOFF state on sw2 and sw3.
- Images: `mira-switch:dev` (built 07:00, current swd) and a throwaway `mira-host` from HEAD (rp at 3c23997).
- Arm64 `colima-mira` (1000 Mb/s, S=4); amd64 `colima-mira-amd64` (200 Mb/s, bottleneck 50 Mb/s, S=32). Some amd64 runs
  ran in parallel with arm64 runs on the same Mac (marked "par"); arm64 numbers were stable either way except where noted.
- g3 arm64 runs with `SKIP_A` reuse phase A of a full run (1.31-1.32 GB in 10 s; XOFF 67 k).

## The physics in three statements

1. **Queue noise is in bytes, and it is larger than the derived Kmax.** The sim's egress queues spike without any
   overload: host pacing bursts (8000 B, up to 4 bursts of catch-up), and above all data-plane stalls: 3 busy-polling
   switches, 6 busy-polling perftest processes and rxe on 8 vCPUs, so a switch thread loses the CPU for about a
   millisecond and then finds `stall x arrival rate` bytes at once (sampled on sw2's egress at about 40% load: mean 7-10 KB,
   above 27 KB in 7-13% of samples, peaks 160-177 KB). The derived Kmax was `max(scaled 2 MB, kmin + 2 frames)` = 6072 B.
2. **Above Kmax every packet is marked, and then DCQCN freezes.** The NP sends a CNP every K (200 us at S=4) to every
   flow; T_i (220 us) > K, so the rate-increase timer never fires between CNPs, no flow ever increases, and each cut is
   proportional: the ratios at the moment of saturation are kept (first starter wins), α climbs and the link empties.
   Seen as: g3 B at 50-65% of A, Jain 0.75-0.83; amd64 M5 late joiners pinned at R_min with α 0.3-0.37.
3. **Per-hop noise marks penalise multi-hop flows.** In g2 every switch hop adds its own spikes (and, while PFC cycles
   remain on the inter-switch links, pause-induced queues). h1 crosses three marking points, h3 one: per packet, h1 and
   h2 received 3-5x more CNPs than h3, and DCQCN's equilibrium rate falls with the CNP probability. That is the
   textbook multi-bottleneck beat-down, here created by the userspace data plane rather than by real congestion.

## Runs

### g3 (3:1 incast, one leaf), arm64

| Run | Kmin / Kmax (B) | Other | B tput / A | B XOFF / A | Jain | Note |
|---|---|---|---|---|---|---|
| base | 3036 / 6072 | defaults | 64.8% | 0.2% | 0.745 | frozen regime; Rc of late starters halved repeatedly |
| c1a, c1b | 3036 / 27000 | | 84.1%, 86.8% | 2.3%, 1.3% | 0.998 | Kmax at the calibrated cap |
| c2a | 10000 / 27000 | | 85.4% | 1.9% | 0.998 | Kmin barely matters |
| k20a | 3036 / 20000 | | 81.8% | 0.9% | 0.998 | 20 KB = real 2 MB x sim/real x S |
| k20b | 3036 / 20000 | | 98.1% | 73.7% | 0.680 | invalid: RP escape (below) |
| s8a, s8b (par), s8c | 3036 / 27000 | S=8 | 50.4%, 79.8%, 82.9% | 1.4-4.0% | 0.98-1.00 | larger S is worse |
| s16a (par) | 3036 / 27000 | S=16 | 37.4% | 3.2% | 0.987 | |
| ai5a, ai5b | 3036 / 27000 | R_AI 0.5% | **87.3%, 87.9%** | **1.6%, 1.4%** | **0.999, 1.000** | **chosen** |

### g3, amd64 (bottleneck 50 Mb/s, S=32)

| Run | Pool / Kmax | Other | B tput / A | B XOFF / A | Jain | Note |
|---|---|---|---|---|---|---|
| x-base (par) | 16.8 KB / 6072 | defaults | 84.6% | 206% | 0.881 | |
| x-k67-ai (par) | 16.8 KB / 6700 | R_AI 0.5% | 94.4% | 74% | 0.994 | XOFF fails: Kmax-to-XOFF margin 1.7 KB |
| x-k67-ai-pb (par) | 16.8 KB / 6700 | + pacing burst 3028 | 111% | 85% | 0.789 | |
| x-pool84 a, b, c | 83.9 KB / 27000 | R_AI 0.5% | 80.1%, **90.1%**, 77.7% | 12-16% | 0.997-0.998 | XOFF and fairness pass; tput see below |

The 50 Mb/s port delivered 47-75 Mb/s in phase A across runs (the shaper over-delivers with a deep backlog under QEMU);
B delivered 53-58 Mb/s, i.e. 106-116% of the nominal port speed. The amd64 "B >= 85% of A" check therefore compares with
an inflated A and passes or fails on shaper noise (1 of 3 here).

### g2 (parking lot, ECN on every switch queue 3)

| Run | Arch | Pool / Kmin / Kmax / Pmax | Other | A ratio, Jain | B shares h1/h2/h3 | B Jain | B ratio | XOFF B/A |
|---|---|---|---|---|---|---|---|---|
| k27-ai1a | arm64 | 84 KB / 3036 / 27000 / 1% | | 2.38, 0.823 | 21.8/25.3/52.9 | 0.851 | 2.09 | 7% |
| k27-ai5a | arm64 | same | R_AI 0.5% | 2.42, 0.812 | 23.7/27.1/49.3 | 0.896 | 1.82 | 9% |
| k10-27a (par) | arm64 | 84 KB / 10000 / 27000 / 1% | R_AI 0.5% | 2.33, 0.831 | 21.9/26.2/51.9 | 0.864 | 1.98 | 21% |
| k20-27a | arm64 | 84 KB / 20000 / 27000 / 1% | | 2.44, 0.810 | 19.9/23.8/56.3 | 0.807 | 2.36 | 4% |
| k135a | arm64 | 84 KB / 3036 / 13500 / 1% | | 2.22, 0.835 | 16.7/21.7/61.6 | 0.734 | 2.84 | 2% |
| k27-p5a | arm64 | 84 KB / 3036 / 27000 / 5% | R_AI 0.5% | 2.45, 0.820 | 20.7/21.9/57.4 | 0.793 | 2.63 | 22% (RP escape, h3) |
| p336-k27a | arm64 | 336 KB / 3036 / 27000 / 1% | | 1.78, 0.902 | 23.2/24.1/52.7 | 0.856 | 2.19 | 0.6% |
| p336-k27-pb3a | arm64 | 336 KB / 3036 / 27000 / 1% | pacing burst 3028 | 2.13, 0.850 | 24.5/25.7/49.8 | 0.891 | 1.94 | 0.6% |
| p336-k40-120a | arm64 | 336 KB / 40000 / 120000 / 1% | | 1.80, 0.896 | 24.9/27.3/47.8 | 0.913 | 1.75 | 20% |
| x-pool84-k27a (par) | amd64 | 84 KB / 3036 / 27000 / 1% | R_AI 0.5% | **0.89**, 0.981 | 31.8/32.3/35.9 | **0.997** | **1.11** | 19% |
| x-k67a, b (par) | amd64 | 16.8 KB / 3036 / 6700 / 1% | R_AI 0.5% | 0.99, 0.71 | 26/30/44; 57/20/23 | 0.95, 0.80 | | 59-86% |

Per-switch evidence (arm64, B, default pool, Kmax 27 KB): marks sw1 19 k / sw2 147 k / sw3 251 k; CNPs per packet sent
h1 4.3%, h2 4.1%, h3 1.4%. With the pool x4 PFC is gone in B (sw3 XOFF 88 in 10 s) and sw2's egress still spikes above
27 KB in 11.5% of samples at about 40% load, so the beat-down remains. On amd64 the upstream links run at 200 Mb/s
with senders offering about 20 Mb/s each, upstream marks are near zero (sw1 82, sw2 407) and B is fair, but with a pool
large enough for ECN-before-PFC phase A no longer reproduces g1 (ratio 0.89 < 1.4): QEMU senders overload the 50 Mb/s
bottleneck only slightly and the deeper buffer absorbs it.

## Chosen values and why

| Parameter | Was | Now | Reason |
|---|---|---|---|
| Kmax (derived `ROCE_LOSSLESS`) | max(2 MB x sim/real, kmin + 2 frames) = 6072 B | **the calibrated cap**: 27 000 B at 1000 Mb/s, 6 700 B at 200 Mb/s (floored at kmin + 2 frames) | Kmax must sit above the byte-sized queue noise (statement 1) and below the XOFF depth. The time-dilated real value (2 MB x sim/real x S) gives 20 KB arm64 and 32 KB amd64, the same order; the cap is the binding, measured bound. g3 arm64: 65% to 84-87% throughput, Jain 0.75 to 0.998 |
| Kmin | max(scaled, 2 frames) = 3036 B | unchanged | 10 KB and 20 KB changed nothing measurable |
| Pmax | 1% | unchanged | 5% was worse in g2 |
| R_AI | 0.1% of line | **0.5% of line** | noise adds cuts beyond the congestion signal; recovery 5x faster lifts g3 from 84-87% to 87-88% (2 runs, both pass) with Jain 1.00 |
| R_HAI | 1% | unchanged (now 2 x R_AI) | hyper increase is rarely reached (byte counter 1 MB at S=4) |
| S | idle RTT / 8 us (4, 32) | **unchanged** | S=8 gave 83% (alone) and S=16 37%: a larger S slows the additive recovery per unit time while the noise is not slower. The loaded RTT (648 us) contains the standing PFC queue that DCQCN removes, so it is not the loop delay at the operating point |
| amd64 lossless pool (DCQCN labs) | 16.8 KB (time-preserving scale) | **recommend 83.9 KB** (the arm64 byte budget) for g3 and M5 on amd64; not implemented | with 16.8 KB the XOFF depth (8.4 KB) leaves 1.7 KB above Kmax: PFC fires before ECN acts (B XOFF 74% of A). Noise is in bytes, so the byte budget, not the buffer time, must match. Breaks g2 phase A on amd64 (see options) |
| M5 QPs | `-q 2` (6 QPs at 50 Mb/s on amd64) | **recommend `-q 1`** | fair share 8.3 Mb/s is 1.4x R_min (5.95 Mb/s); a stall-aware floor (~9.6 Mb/s) would exceed it. With `-q 1`: 16.7 Mb/s, 1.7-2.8x the floor |

## Open problems (user decision)

1. **RP escape (bug, blocks reliable fairness numbers).** In 4 of 33 runs one sender's packets were 100%
   unslotted (`rp_unslotted == ect_set`: 1 184 259 of 1 184 259; 674 766; 61 187), i.e. not paced at all, while its
   flow record, keyed by a wrong remote QPN (h1's flow showed rqpn 26, h2's real one; in another run all three flows
   showed rqpn 20), was cut to R_min by every CNP (`rp_unmapped` 0-2945). Affected runs: g3-k20b, g2-k27-p5a,
   g2-k27-pb3a, g2-x-k67b. Likely the QP table lookup in `mira-rpd` (lqpn to rqpn) returning a stale or foreign entry
   (all hosts' first data QP is lqpn 20; perftest 26.04's CM retry re-creates QPs). Needs a fix before the goldens.
2. **g2 on arm64 is not reachable by parameters.** Best B: Jain 0.913, ratio 1.75 (gate 0.95, 1.25) across Kmax
   13.5-120 KB, Kmin 3-40 KB, Pmax 1-5%, R_AI 0.1-0.5%, pacing burst 3 KB, pool x1-x4. Cause: statement 3. Options:
   (a) swd marks on a short moving average or on sojourn time instead of the instantaneous queue, so millisecond stall
   spikes don't mark (modelled; must stay short against T_i); (b) reduce CPU contention (perftest busy-polls; `-e`
   with `-R` does not start); (c) accept DCQCN's multi-hop beat-down in the sim and change g2's criteria (D53) for it;
   (d) mark only at the bottleneck egress in g2 (scenario change, unrealistic).
3. **g2 on amd64:** B passes with the 84 KB pool, but phase A then fails its g1 precondition; with the default pool
   PFC fires before ECN (XOFF B/A 59-86%). Options: per-phase pool (confounds A/B), or drop the A precondition on amd64.
4. **g3 on amd64 throughput criterion** compares with a phase A that the 50 Mb/s shaper over-delivers by 0-50%
   (47-75 Mb/s); B sits at 106-116% of nominal. Options: fix the shaper's catch-up on QEMU, or compare with the nominal
   port speed.
5. g3's fairness (Jain 0.998) is partly PFC's: a symmetric single-switch incast is fair under round robin too; g2 is the
   test that DCQCN, not PFC, sets the shares.

## What is modelled (not real)

- Kmax at the calibrated cap instead of the scaled real 2 MB; R_AI 5x the paper's fraction. Both compensate for the
  userspace data plane's queue noise (bursts, batches, CPU stalls), which a switch ASIC does not have.
- The `lib-dcqcn.sh` reader `hc h4 cnp_sent` returns the last QP's count, not the total: the sed match is greedy and
  `np_qps` repeats the key (g3 printed 17219 for a total of 45 445). Information only; no criterion uses it.

## Changes made

- `swd/swd-config/src/qos.rs`: derived Kmax = `kmax_cap.max(kmin + 2 * frame)` (signature drops `real_kmax`); tests in
  `swd-config/src/tests.rs` and `swd-qos/src/scale.rs`.
- `rp/dcqcn/dcqcn.c`: `rai_kbps = line / 200`; `test/test_dcqcn.c` scaling numbers; `rp/dcqcn/PARAMS.md`.
- `labs/m5-ecn-dcqcn/README.md`, `solution.md`: parameter table and Kmax text.
- Not changed (decisions above): amd64 pool for DCQCN labs, M5 `-q 1`, R_min floor per arch, g2 criteria or marking model.

## Addendum (2026-12-06 09:00-10:00): g3 arm64 margin and M5 amd64 fairness

Scratch harness kept in `~/mira-tune` (VMs see `$HOME`): copies of `lib-dcqcn.sh`, `g3-incast-ecn.sh`,
`g2-dcqcn-fairness.sh` and topologies; `tune.sh` (WMIN/WMAX/WPROB via `mira-cli config wred`, `DQ="param=value ..."`
via `mira-dcqcn set 3`, Rc/queue sampler `[TS]`, `txbt`); `run.sh <tag> <script> [ENV=...]` (images
`mira-host:tune`/`mira-switch:tune`, removed at the end: rebuild from HEAD `rp-dist`/`swd` dist before reuse). M5 runner:
`/private/tmp/claude-501/s/851551215996/scratchpad/tune2/m5run.sh` + `m5loop.sh <tag> <n>` (`mira lab start m5`,
`solution --apply`, `check`, dump; `DQ=` applied with `mira-dcqcn set` after `lab start`). Logs: same `tune2/` folder.

### Q01 confirmed: g3's D57 number overstates utilisation by 15-20%

The scratch g3 now reads `/proc/uptime` and `tx_bytes` in one exec on leaf1 at T0 and T1 (`[U]` lines). The real window
is 11.2-12.6 s, not 10 s (`sleep 10` plus about 15 docker execs). True utilisation of the configured 1000 Mb/s:

| Arm64 g3, full runs, Mac loaded by amd64 M5 | Phase A (PFC only) | Phase B (DCQCN) | B XOFF (A 56-67 k) |
|---|---|---|---|
| Defaults, 5 consecutive (def1-5) | 87.9 96.6 87.7 95.2 91.2 | **78.9 73.6 73.3 66.6 74.9** | 4.5-6.2 k |
| Defaults, paired (pd1-4) | 91.4 95.1 95.3 94.3 | 72.5 73.2 69.0 71.2 | 4.4-5.9 k |
| K = 400 us (2x), paired (pk1-4) | 95.9 95.0 93.8 92.9 | 87.2 78.5 88.0 88.3 | 9.6-11.1 k |
| K = 400 us, 5 consecutive (k4f1-5) | 96.4 91.8 92.2 90.4 90.9 | 69.5 74.8 66.1 73.8 74.3 | 11.9-14.6 k |
| F = 1 (fast recovery off, 2 runs) | 80.9 79.7 | 53.0 55.9 | 9.4-12.2 k |

Nominal (current gate) readings of the same default runs: 82-89%. So with the Q01 fix the default g3 B is **66-79% of
configured (mean 73%)** and fails D57 at 85%; PFC-only A itself reaches only 88-97% on a loaded Mac. ≥ 90% with margin
is **not reachable** in this sim; it sits above what phase A delivers in some runs.

Knobs (B only, `SKIP_A`, true util; A XOFF reference 67 k, criterion B <= 25% of A = 16.7 k):

| Setting | B true util | B XOFF | Verdict |
|---|---|---|---|
| K = 300 / 400 / 600 us (nominal readings 71-104%) | same spread as defaults | 9-23 k | K=400 looked +15 pts in 4 paired runs, then 66-75% in 5 consecutive runs: noise, not a gain |
| Kmin 13.5 / 20 KB | nominal 77-80% | | no gain |
| Kmax 54 KB | 82.2 75.9 86.2 | 21-28 k | util +8 pts but pause B 32-42% of A: fails the pause criterion |
| Kmin 13.5 + Kmax 54 KB | 85.1 71.1 80.1 | 20-27 k | fails the pause criterion |
| Kmax 40 KB | 79.2 67.3 75.5 | 9.9-14.2 k | passes pause, util no better than defaults |
| F = 1 | 53-56% | 9-12 k | worse: without fast recovery the cut is never undone |

Model: the bottleneck idles after cuts (queue below Kmin 30-60% of samples while aggregate Rc stays near line rate,
sampled Rc means 250-310 Mb/s per sender). Each cut is driven by queue spikes from host and data-plane CPU stalls
(statement 1), not by the fluid queue. Anything that marks less (larger Kmax, larger K) hands the queue back to PFC:
utilisation and pause trade one for the other, and no single setting met both 85% (true) and pause <= 25% in this
window. Sender `ib_write_bw` runs at ~100% CPU (busy poll), so the hosts are part of the noise.

**Options (user decision):** (a) keep the defaults and set the D57 threshold from the true distribution, e.g. B >= 65%
of configured, or B >= 75% of A measured in the same run (ratios cancel host load); (b) fix Q01 and keep 85%: g3 then
fails on arm64 under load; (c) model change: mark on a short moving average or sojourn time in swd (open problem 2a), which
targets the noise directly and is the only candidate seen that could lift B without moving work to PFC.

### M5 on amd64 (t3 fairness, D53: Jain >= 0.95, every sender within 20% of fair share)

Images from HEAD (rp with the escape fix, D58 stall floor). Note: the `mira` CLI embeds the labs; a CLI built before
8f93f1d does not pass `MIRA_DCQCN_STALL_MS`, so R_min stays 5.95 Mb/s (runs "head", "head2"). `make go-build`
fixes it; check `mira-dcqcn show config` shows `r_min 9610kbps`.

| Runs | R_min | K | Jain | max share dev % | t3 ingress h1/h2/h4 Mb/s | bottleneck tx |
|---|---|---|---|---|---|---|
| head1-2, head2-1..3 (old CLI) | 5.95 | 1.6 ms | 0.973-0.977 | 20.5 19.5 19.8 20.8 20.2 (3/5 fail) | 14.3-15.2 / 11.8-12.6 / 9.8-10.0 | 36-38 Mb/s |
| F = 1 image, old CLI (3) | 5.95 | 1.6 ms | 0.967-0.981 | 22.9 18.7 17.5 | 14.3-16.1 / 12.4-13.1 / 10.1-10.5 | 37-39 |
| HEAD (hs1-6) | 9.61 | 1.6 ms | 0.977 0.993 0.985 0.977 0.997 0.979 | 20.3 10.5 15.9 20.6 7.4 19.1 (**4/6 pass**) | 13.6-15.5 / 12.2-13.1 / 10.6-11.8 | 37.9-40.0 |
| K = 3.52 ms = 2 T_i (hk1-6) | 9.61 | 3.52 ms | 0.988 0.979 0.966 0.987 0.982 0.973 | 14.1 18.8 23.6 14.3 16.9 21.4 (**4/6 pass**) | 15.0-16.8 / 12.7-13.8 / 10.6-11.8 | 38.5-41.5 |

The earlier 0.84-0.88 Jain (fdaaa2e images) is gone at HEAD: what is left is a stable order h1 > h2 > h4 (the start
order) with share deviation at the 20% edge. Hypothesis checks:

- **CNP cap equalises cuts:** not what the counters show. In t3 h4 (slowest) gets fewer CNPs than h1/h2 (e.g. 4.7 k vs
  6.4-6.8 k), as expected when a flow's CNP odds scale with its packets per K; α is similar (0.31-0.41). The window-end
  snapshot shows all three Rc at the floor in hs-1 (stage `cut`), i.e. marking is frequent but not continuous.
- **K < T_i freezes increase:** raising K above T_i (3.52 ms, 6 runs interleaved with HEAD) changes nothing: same
  4/6 pass rate and the same h1 > h2 > h4 order. Not the cause.
- **Settle time:** the solution settles 12 s (375 ms real at S=32); not varied in this window.
- **Sender CPU (QEMU):** during t3 h1/h2/h4 containers run at 130-180% CPU, receiver h3 at 250-430%, leaf1 ~95%: the
  8-vCPU VM is saturated, so the senders' achieved rate is CPU-shared, and the start-order bias may be partly CPU
  placement rather than DCQCN state (unverified).
- Fair share is 12.3-12.7 Mb/s of a 37-38 Mb/s real bottleneck (the 50 Mb/s shaper delivers ~76% under this load),
  only 1.3x the 9.61 Mb/s stall floor (Q07): the floor alone allows h4 no lower than -22%.

**Status:** Jain passes in every run since the escape fix; t3-share fails 2 of 6 at HEAD (20.3, 20.6 vs 20).
No parameter tried (F=1, K=2 T_i) improves it. Best candidate: HEAD as is (4/6). D53 >= 3/3 is not met.
The skew looks structural (start order or host placement, see next experiments), not parametric: in every run h1 is 7-24% above fair share and h4 7-22% below; the
failures are h1 over the edge, not h4 at the floor (h4 10.6-11.8 Mb/s > 9.61).

**Next experiments:** (1) rotate the start order (h4 first) to separate start-order state from host placement;
(2) longer settle (30 s) at HEAD; (3) M5 with the bottleneck at its real deliverable rate (shaper) so the floor-to-share
ratio is >= 1.7 as designed; (4) per-sender `[TS]` Rc sampling in t3 to see whether h1's Rc or only its achieved rate is
higher (CPU placement vs DCQCN state).

Side effects of this session: `cli/bin/mira-darwin-arm64` rebuilt from HEAD (embeds the D58 M5 env);
`images/mira-host/rp-dist/` rebuilt from unmodified HEAD source after a temporary F=1 build (source reverted, no diff).
