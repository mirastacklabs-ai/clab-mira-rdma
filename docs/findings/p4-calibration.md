# P4 finding: scale calibration (base RTT, XOFF depth) for DCQCN

Date: 2026-12-06. Task T5 of [the P4 spec](../specs/p4-dcqcn.md) (§3, §8). Measurement only: no repo code changed.
Script: [`validation/p4-dcqcn/calibrate.sh`](https://github.com/mirastacklabs-ai/clab-mira-rdma/blob/main/validation/p4-dcqcn/calibrate.sh)
(throwaway lab, destroyed on exit).

## Method

- **Lab:** M3 shape: h1, h2 (senders), h4 (latency probe), h3 (receiver) behind one `mira-switch` (leaf1; h3 on
  Ethernet8, h4 on Ethernet12). MTU 1500, priority 3 lossless end state of M3 (`pfc_enable 3` on all ports,
  `mira-dcb pfc set ... prio-pfc 3:on`, `app add dscp-prio 26:3`). Images `mira-host:dev`, `mira-switch:dev` as the gate
  uses them; kernel 7.3.6 on both VMs; no ECN/WRED configured (P2 defaults).
- **VMs:** arm64 `colima-mira`, port speed 1000 Mb/s; amd64 `colima-mira-amd64` (QEMU), port speed 200 Mb/s (D26).
  3 runs each. The two VMs ran in parallel on the same Mac for the 3-run sets (see caveats); an extra amd64 set of 2
  runs ran alone with the receiver port at 100 Mb/s (`BOTTLE=100`, like M4/D35).
- **Base RTT:** `ib_write_lat` and `ib_send_lat`, `-R` (RDMA CM), `-T 104` (DSCP 26 = prio 3), 2 B, h4 to h3, one
  switch hop each way. Idle: 3000 iterations. Loaded: 2000 iterations while h1 and h2 run `ib_write_bw -R -F -q 4 -T 104`
  into h3 (4 QPs each, clients started one at a time, 3 s apart; probe starts 6 s after the second). perftest reports
  **half a round trip**; the tables show RTT = 2 x the reported values (p99 doubled as an approximation). ICMP:
  `ping -Q 104 -c 200 -i 0.02` h4 to h3, reference only (kernel stack, not the RDMA path).
- **Queue 3 depth at first XOFF:** a sampler in leaf1 polls `/metrics` (`mira_queue_depth_bytes{Ethernet8,3}`,
  `mira_pg_xoff`, `mira_pg_shared_bytes`, `mira_pg_headroom_bytes` of PG 3 on Ethernet0/4) from before the first client.
  "At XOFF" = the first sample with `mira_pg_xoff == 1` on Ethernet0 or Ethernet4 (the ingress PGs of the senders).
  Cross-check with the MMU formula (P3 spec §2): ingress lossless pool P, `dynamic_th 0` (alpha = 1): a PG XOFFs at
  shared use u with u = alpha x (P - used). One PG alone: u = P/2. Two equal PGs: u = P/3 each, queue 3 = 2P/3.
  Sampling rate: about 45 Hz on arm64 (22 ms), about 7 Hz on amd64 (130 ms, QEMU), so the amd64 first-XOFF depth is
  coarse; there the MMU values are authoritative. The sampler also records the maximum depth with PFC on, and
  `show queue watermark` gives the peak.

## Raw: arm64 (1000 Mb/s, P = 83886 B, PG XOFF headroom 339711 B)

Half-RTT as reported by perftest (us): median / p99.

| Run | idle write_lat | idle send_lat | ICMP idle RTT avg | loaded write_lat | loaded send_lat | ICMP loaded avg |
|---|---|---|---|---|---|---|
| 1 | 16.03 / 43.2 | 21.14 / 71.1 | 117 us | 323.8 / 1640.7 | 313.7 / 1393.3 | 599 us |
| 2 | 14.94 / 48.6 | 14.34 / 37.3 | 97 us | 312.8 / 1398.7 | 313.6 / 1463.2 | 579 us |
| 3 | 19.45 / 80.6 | 22.17 / 91.6 | 124 us | 370.9 / 1570.8 | 417.2 / 2267.1 | 644 us |

Queue 3 toward h3 (30 s incast, both senders at about 449 Mb/s each, so the port is saturated):

| Run | depth at first XOFF | depth while XOFF (median / p10 / p90) | max sampled | `show queue watermark` peak | max PG3 shared (E0/E4) | XOFF frames (E0+E4) | headroom_overflow (E0/E4) | q3 drops |
|---|---|---|---|---|---|---|---|---|
| 1 | 32460 B | 64936 / 46526 / 75772 | 692780 | 734994 | 42214 / 36820 | 257100 | 469 / 331 | 0 |
| 2 | 38952 B | 63870 / 53018 / 74674 | 125684 | 734994 | 42198 / 41132 | 238731 | 38 / 0 | 0 |
| 3 | 34624 B | 66034 / 51936 / 79018 | 484864 | 735920 | 42214 / 38968 | 211630 | 337 / 272 | 0 |

(The earlier dataset: `ib_write_lat` loaded medians 325-384 us half-RTT, same shape.)

## Raw: amd64 (200 Mb/s, P = 16777 B, PG XOFF headroom 334611 B)

Set A: 3 runs, receiver port 200 Mb/s, run in parallel with the arm64 set.

| Run | idle write_lat | idle send_lat | ICMP idle avg | loaded write_lat | loaded send_lat | ICMP loaded avg |
|---|---|---|---|---|---|---|
| 1 | 306.2 / 597.0 | 320.3 / 1023.3 | 746 us | 2234.8 / 7559.4 | 1461.6 / 4487.5 | 796 us |
| 2 | 126.1 / 436.3 | 134.6 / 568.9 | 717 us | 2765.2 / 9892.7 | 1232.0 / 4045.7 | 746 us |
| 3 | 131.6 / 461.9 | 133.6 / 477.4 | 666 us | 2651.6 / 9534.5 | 1060.8 / 3746.4 | 745 us |

Set B: 2 runs, VM alone, receiver port Ethernet8 slowed to 100 Mb/s (BOTTLE=100).

| Run | idle write_lat | idle send_lat | ICMP idle avg | loaded write_lat | loaded send_lat | ICMP loaded avg |
|---|---|---|---|---|---|---|
| 1 | 108.1 / 326.8 | 108.6 / 288.7 | 500 us | 2647.6 / 6687.7 | 1773.9 / 4386.4 | 1005 us |
| 2 | 106.6 / 275.7 | 111.1 / 390.8 | 576 us | 2411.9 / 6623.7 | 1296.5 / 3226.5 | 1346 us |

Queue 3 (30 s incast). In set A the two QEMU senders offer only about 96 Mb/s in total (5.7-5.9 MiB/s each), under the
200 Mb/s port: no sustained overload, but their bursts still drive the PGs to XOFF (13-19 k XOFF frames per run).

| Run | depth at first XOFF (coarse) | depth while XOFF (median / p10 / p90) | max sampled | watermark peak | max PG3 shared (E0/E4) | XOFF frames | headroom_overflow (E0/E4) | q3 drops |
|---|---|---|---|---|---|---|---|---|
| A1 | 24886 B | 41116 / 140 / 79126 | 288016 | 479422 | 8672 / 8672 | 18719 | 0 / 20 | 0 |
| A2 | 0 (missed) | 45460 / 6492 / 82388 | 387420 | 666640 | 8672 / 8672 | 13421 | 108 / 62 | 0 |
| A3 | 0 (missed) | 38952 / 2304 / 68338 | 170046 | 666640 | 8672 / 8672 | 13718 | 0 / 0 | 0 |
| B1 | 15148 B | 40174 / 4328 / 69388 | 173198 | 512980 | 8672 / 6492 | 10383 | 0 / 0 | 0 |
| B2 | 0 (missed) | 40050 / 3386 / 70470 | 102962 | 512980 | 8672 / 6492 | 9321 | 0 / 0 | 0 |

## Reading the numbers

- **Idle RTT** through one switch hop: arm64 about 30-45 us (RDMA ops; ICMP about 100-125 us includes two kernel
  stacks); amd64 about 215-270 us (ICMP 0.5-0.75 ms).
- **Loaded RTT** with PFC on a saturated port: arm64 about 0.63-0.83 ms (median 647 us write); amd64 about 4.5-5.5 ms.
  This is mostly queue 3 sitting at its XOFF depth (arm64: 65 KB at 1 Gb/s = 0.52 ms) plus PFC pause/resume cycles
  (about 10^5 XOFF frames per 30 s on arm64). It is the RTT the loop sees when ECN does not act, not a base RTT.
- **Queue depth at XOFF:** the first PG to reach XOFF does so at shared use P/2 (observed max `pg_shared` 42214 B vs
  P/2 = 41943 B on arm64; 8672 B vs 8388 B on amd64). Queue 3 at the first XOFF sample is 32-39 KB on arm64 (the
  sample follows the flip by up to 22 ms, hence a little below P/2); with both PGs XOFF-cycling the median depth is
  64-66 KB (about 2P/3 = 55.9 KB plus frames in flight). On amd64 the formula gives 8.4 KB (one PG) to 11.2 KB (two).
- **Max depth with PFC on:** the queue watermark peaks at 735 KB (arm64) and 480-667 KB (amd64, 513 KB at 100 Mb/s):
  the PG shared part plus up to two full headrooms (about 339 KB each) that sit in the egress queue after XOFF.
  Queue 3 never dropped (`q3_drops` 0).

## Derived values

Frame = 1514 B (MTU 1500 + Ethernet header), the unit the switch accounts. D_xoff = depth at the first XOFF: arm64
measured median 34.6 KB (formula P/2 = 41.9 KB, the measured value is the conservative one); amd64 P/2 = 8.4 KB (coarse
samples are unusable at 7 Hz).

| Quantity | arm64 (1000 Mb/s) | amd64 (200 Mb/s) | Basis |
|---|---|---|---|
| Idle RTT, pooled median (RDMA write + send) | 35.5 us | 257 us (216 us VM alone) | 2 x median half-RTT, all idle runs |
| Loaded RTT median (write_lat) | 648 us | 4.8-5.3 ms | 2 x median, for comparison |
| **S (idle, D49), recommended** | **4.4 (use 4)** | **32 (27 if VM alone; use 32)** | idle RTT / 8 us |
| S (loaded), comparison only | 81 | 600-660 | loaded RTT / 8 us |
| Kmin real-scaled (50 KB at 400G) | 125 B | 25 B | 50000 x sim/real (1/400, 1/2000) |
| **Kmin** = max(scaled, 2 x 1514) | **3028 B** | **3028 B** | floor binds on both |
| D_xoff (queue 3 at first XOFF, 2:1) | 34.6 KB measured (41.9 KB formula) | 8.4 KB (formula) | above |
| **Kmax** <= 0.8 x D_xoff | **27.7 KB (use 27 000 B)** | **6.7 KB (use 6 700 B)** | |
| Kmax / Kmin | 8.9 | 2.2 | margin |
| **Pmax** | **1%** | **1%** | unscaled (D46) |
| R_min floor 2 x 64 x 1558 x 8 / 268 ms | 5.95 Mb/s, use 6 (0.60% of line) | 5.95 Mb/s, use 6 (3.0% of line) | MTU + 58 per frame, `-u 16` ACK timeout |
| R_min at 0.1% of line | 1.0 Mb/s | 0.2 Mb/s | floor binds on both: R_min = 6 Mb/s |

Recommendation on S: use the **idle** RTT (D49). The loaded RTT contains the standing queue the loop is meant to
remove: with Kmax as above the standing queue stays below about 0.22 ms (arm64) and 0.27 ms (amd64) of queueing, so timers of
S x 55 us (about 0.24 ms arm64, 1.8 ms amd64) cover idle RTT plus that queueing at the ECN operating point. Loaded-based S (81 and
about 600) would make the loop 20x slower than the delay it controls.

**Feasibility:** Kmin < Kmax holds on both. arm64 has ample margin (8.9x). amd64 is feasible but tight (2.2x: the
ECN ramp from Kmin to Kmax spans 3.7 KB, about 2.4 frames, so Pmax 1% is effectively a step). If the M5 convergence
on amd64 needs a wider ramp, enlarge the amd64 lab buffer profile (spec §9 risk): Kmax scales with P/2, so doubling
the pool gives Kmax 13.4 KB and a 4.4x margin. Alternatively `dynamic_th` 1 (alpha 2) moves the single-PG XOFF to 2P/3.

## Caveats

- **Concurrency:** the 3-run sets on both VMs ran at the same time on one Mac; arm64 numbers were stable between
  that set and an earlier dataset (loaded 313-417 us half-RTT), the amd64 set A run 1 idle (306 us) is a warm-up/contention
  outlier. Set B (VM alone) idle half-RTT is 107-111 us vs 126-135 us in set A runs 2-3: S on amd64 lies between 27 and
  33. The pooled median keeps the outlier out of the result (median of 10 values).
- **perftest half-RTT:** RTT = 2 x the reported value assumes the usual ping-pong half-round-trip definition; ICMP
  RTT agrees in order of magnitude. The p99 values are doubled for RTT and are approximate.
- **Latency probe shares the queue:** the loaded probe (h4 to h3) goes through the same egress queue 3 as the
  incast but through its own PG (Ethernet12), so it is not paused by the senders' XOFF.
- **amd64 load:** at 200 Mb/s the QEMU senders reach only 96 Mb/s in total, so the receiver port is not sustainedly
  overloaded (M4/D35 reduces it to SPEED/2 for this reason; set B did that at 100 Mb/s and shows the same
  PG/queue behaviour). The amd64 XOFF depth comes from the MMU formula plus the observed `pg_shared` maximum.
- **Sampler resolution:** 22 ms (arm64) and 130 ms (amd64) between samples; a saturated 1 Gb/s port moves about 2.7 KB per ms,
  so the queue changes by tens of KB between samples, so the first-XOFF depth is accurate to about +-10 KB there.
- **Observation outside T5:** with PFC on, `headroom_overflow` was non-zero in 3 of 3 arm64 runs (38-469 frames per
  PG of about 4.8 M, so about 0.01%) and in 2 of 3 amd64 set A runs (20-108): PG headroom (about 339 KB) filled up
  during the 30 s incast although the XOFF formula is the M3 one. The queue counters show 0 drops because the
  overflow drops are counted at the PG. DCQCN's ECN-before-PFC goal should reduce this; M5 task 1 (PFC carrying the
  load) must not assert zero PG drops without checking it first.
- Kmin real-scaled uses the task's 5 KB x 10 at 400G; spec §3's 600 KB real example gives 1.5 KB (arm64) and 300 B
  (amd64): below 2 x MTU either way, so the floor decides.
