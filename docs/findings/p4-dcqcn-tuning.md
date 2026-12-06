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
