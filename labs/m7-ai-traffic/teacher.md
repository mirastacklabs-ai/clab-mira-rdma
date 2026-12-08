# Teacher notes: M7 AI traffic patterns

## Learning goals

- Explain why AI training traffic is judged by job completion time (JCT): collectives run in lock step, so every step waits for the slowest transfer.
- Describe the traffic of ring allreduce, all-to-all, incast, and elephant-plus-mice, and where each one hurts the fabric.
- Compute bus bandwidth for a ring allreduce, `2(N-1)/N x size x 8 / JCT`, and say why it is comparable with the port speed.
- See that one oversubscribed port multiplies the JCT of an all-to-all, because PFC pauses whole priorities, not flows.
- Weigh DCQCN's trade on incast (fewer pauses, slightly longer JCT here) and its benefit for small messages behind an elephant.

## Concepts by task

- **t1 Ring allreduce.** N ranks in a ring and 2(N-1) steps (reduce-scatter, then all-gather). In each step every rank writes size/N to its right neighbour, so each link carries `2(N-1)/N x size` in total. Bus bandwidth normalises the JCT by that volume, so an ideal ring would reach line rate. The gap is the hosts, the barrier between steps and the switch hop. Here the soft-RoCE hosts are the first limit. The tool moves the bytes but does no arithmetic.
- **t2 All-to-all on a slow link.** Every rank writes size/N to every other rank at once (expert parallelism). Slowing the port toward h1 makes three senders push into a quarter-speed (or slower) drain. The lossless queue fills, leaf1 pauses the senders, and their *other* flows, to h3 or h4, stop too. The whole collective is held back by one port. PFC counts are the mechanism, not the measure: the baseline pauses too, because simulated hosts send in bursts. The JCT ratio is the measure.
- **t3 Incast with and without DCQCN.** Ranks 1-3 write to rank 0 (gradient aggregation, parameter server). PFC alone is lossless but pauses again and again. With ECN marking on the queue toward h1, the NP on h1 and RPs on the senders (as in M5), the queue stays shorter and the pauses fall. In this sim the job gets a little *slower*, because the loop keeps the port below full. Fewer pauses means less head-of-line blocking for everyone else on the fabric, which is the real-world motive.
- **t4 Elephant and mice.** One long transfer and frequent 4 KB writes share one queue. A mouse's latency is host cost plus the time it waits behind the elephant's queued bytes (and pauses). ECN/DCQCN slows the elephant before the queue builds, so the network part of mouse latency falls. Another real fix is putting the mice in a different traffic class (M2). This job uses one ToS on purpose.

## Checks

### t1-job

**Proves:** the allreduce ran on 4 ranks with an exact ring schedule (bytes per link = iterations x 2(N-1) x size / N) and finished.

**Counter:** `ranks`, `size_bytes`, `iters` and `peers.0.bytes` in `t1.json`, read with `mt-get`.

**Ask:** "In a ring of 4, how many times does each rank send, and how big is each piece? Multiply it out before you look."

**Misconceptions:** "Allreduce sends the whole buffer to everyone." The ring sends 1/N pieces, 2(N-1) times. Starting ranks with different parameters also fails the job.

### t1-busbw

**Proves:** the learner computed bus bandwidth from the median JCT and it matches the tool within 5%.

**Counter:** `jct_p50_s` and `size_bytes` from `t1.json`; the learner's `t1_busbw.txt` against `bus_gbps`.

**Ask:** "If you divided the size by the JCT instead, would the result compare fairly with the port speed for N = 2 and N = 64?"

**Misconceptions:** Using algorithm bandwidth (size/JCT), forgetting the factor 8, or using the mean or first iteration instead of the median.

### t1-below-line

**Proves:** the bus bandwidth is a plausible share of the line rate (above 0, at most 100%).

**Counter:** the learner's value against the port speed.

**Ask:** "Your ring reached some fraction of line rate. List three things that cost the rest here, and which would still exist on real hardware."

**Misconceptions:** Above 100% means numbers from different runs or units were mixed. Reading the fraction as a property of real NICs is the other error.

### t2-jct

**Proves:** with one slowed port, the all-to-all JCT is at least 1.4 times the baseline of the same session.

**Counter:** JCT in `t2_over.json` against `t2_base.json`.

**Ask:** "Only the port toward h1 got slower. Why do transfers between h2, h3 and h4 also take longer?"

**Misconceptions:** "Only traffic to h1 is affected." PFC pauses the senders' whole priority, and the collective waits for its slowest part.

### t2-slowed

**Proves:** the slowed run really had the slow port (Ethernet0 at most half of Ethernet4, read from the status saved with the run).

**Counter:** `speed_mbps` in `t2_over_if.json`.

**Ask:** "How would you prove, after the fact, that the run you are comparing actually had the setting you think it had?"

**Misconceptions:** Saving the status after restoring the speed. A config reload also resets PFC, which must be turned on again.

### t2-pfc

**Proves:** (guard) leaf1 sent XOFF to the senders during the slowed run.

**Counter:** `pfc_tx_xoff` for priority 3 on Ethernet4/8/12 in `t2_over_pfc.json`.

**Ask:** "The baseline also paused. So what does this counter tell you, and what does it not?"

**Misconceptions:** "More XOFF frames means more damage." XOFF frames follow bursts and throughput, not time lost. The JCT is the measure.

### t2-lossless

**Proves:** the slowed run dropped nothing in any queue while carrying real traffic.

**Counter:** queue drops in `t2_over_q.json`.

**Ask:** "Nothing was lost, yet the job got much slower. Where did the cost of the slow link go?"

**Misconceptions:** Forgetting to turn PFC back on after the reload. Then the run is lossy and this check catches it.

### t3-xoff

**Proves:** with DCQCN the same incast needed at most 90% of the XOFF frames of PFC alone.

**Counter:** `pfc_tx_xoff` in `t3_on_pfc.json` against `t3_off_pfc.json`.

**Ask:** "Both runs are lossless. What does a lower pause count buy other traffic on a real fabric?"

**Misconceptions:** Changing two things between runs (size, port speed). Only the ECN/DCQCN setting should differ.

### t3-marks

**Proves:** queue 3 toward h1 marked packets in the DCQCN run, and none in the PFC-only run.

**Counter:** `ecn_marked` of `Ethernet0` queue 3 in `t3_on_q.json` and `t3_off_q.json`.

**Ask:** "Why must the PFC-only run show zero marks for the comparison to mean anything?"

**Misconceptions:** Leaving the profile attached from an earlier attempt during the "off" run.

### t3-cnp

**Proves:** h1, as notification point, sent CNPs for the marked packets.

**Counter:** `cnp_sent` in `mira-dcqcn -j show counters` on h1 (`t3_cnp.json`).

**Ask:** "Which host is the receiver in an incast, and so which one must run the NP?"

**Misconceptions:** Enabling the NP on the senders and the RP on the receiver (the roles reversed).

### t3-jct

**Proves:** with DCQCN the job still finishes in reasonable time, at most twice the PFC-only JCT.

**Counter:** JCT in `t3_on.json` against `t3_off.json`.

**Ask:** "DCQCN made this job slower. Why might an operator still turn it on?"

**Misconceptions:** "DCQCN makes jobs faster." On a single bottleneck PFC already keeps the link busy. DCQCN's value is in fewer pauses and less collateral blocking. The size of the slowdown here is a sim artefact (M5).

### t4-queue

**Proves:** an elephant on the same queue raised the median mouse latency to at least 1.3 times idle.

**Counter:** `mice.all.p50_us` in `t4_off.json` against `t4_idle.json`.

**Ask:** "A 4 KB write takes some time on an idle fabric. What is it waiting for when the elephant is running?"

**Misconceptions:** Running the idle baseline with an elephant, or with a different size. On the amd64 VM the host cost dominates, so the effect is smaller there but still present.

### t4-p99

**Proves:** with ECN/DCQCN the mice's p99 is not worse (at most 150% of the run without).

**Counter:** `mice.all.p99_us` in `t4_on.json` against `t4_off.json`.

**Ask:** "Why look at p99 at all, when the median already tells you about typical latency?"

**Misconceptions:** Reading a single noisy p99 as a precise number. The band is wide because single-write latency in a simulation is noisy.

### t4-p50

**Proves:** with ECN/DCQCN the mice's median is not worse (at most 130% of the run without).

**Counter:** `mice.all.p50_us` in `t4_on.json` against `t4_off.json`.

**Ask:** "Mouse latency has a host part and a network part. Which part can ECN change?"

**Misconceptions:** "ECN didn't help on amd64, so it doesn't work." There the host part (about 25 ms per write under QEMU) swamps the network part, and the XOFF count shows the effect instead.

### t4-xoff

**Proves:** with ECN/DCQCN the shared queue stayed below the pause point: XOFF at most 60% of the run without.

**Counter:** `pfc_tx_xoff` in `t4_on_pfc.json` against `t4_off_pfc.json`.

**Ask:** "When the elephant's sender is paused, what happens to mice queued on the same priority?"

**Misconceptions:** Not clearing counters between the two elephant runs.

### t4-profile

**Proves:** the two elephant runs used the intended settings: no profile on `Ethernet0|3` in `t4_off`, `ROCE_LOSSLESS` in `t4_on`.

**Counter:** the queue's ECN profile in `t4_off_sched.json` and `t4_on_sched.json` (`mira-cli show scheduler`).

**Ask:** "What evidence would convince a colleague that your A/B comparison changed exactly one thing?"

**Misconceptions:** Assuming the profile from task 3 was removed. It stays on until it is taken off.

## Sim pitfalls

- **JCT is simulation wall-clock time.** Soft-RoCE hosts in a VM and a userspace switch decide it. Compare settings within one session, never with real hardware, and never across VMs (amd64 runs at a fifth of the speed under QEMU).
- **No reduction arithmetic, no GPU, no NCCL.** The patterns move the right bytes in the right steps with a TCP barrier between steps (included in step times). That is all.
- **One leaf, no spine.** The slowed port stands in for an oversubscribed uplink.
- **The baseline pauses a lot** because simulated hosts send in bursts. XOFF counts say little alone; read them with the JCT.
- **DCQCN costs throughput here** (M5's finding). Do not teach the size of t3's JCT penalty as a property of real NICs.
- On amd64 the host itself takes about 25 ms per 4 KB write, so mouse latency barely changes with ECN while pauses almost vanish. On arm64 the median falls several-fold. Both are honest: they show which part of latency the network owns.
- `mira-cli config reload` resets the ports' PFC settings; they must be turned on again after slowing a port.
- **Real:** rxe RC (RDMA WRITE, ACKs, go-back-N), PFC frames, ECN bits and CNPs, and the data movement of the patterns. **Modelled:** the switch and the DCQCN agent (see M5).

## If stuck

- **Job fails or hangs.** All four ranks must use identical parameters (pattern, size, iterations, hosts). Any failed rank ends the job everywhere with a message. Ask the learner to read that message on every rank.
- **A ratio check fails.** Ask which two files it compares and whether exactly one setting changed between them. Most failures are A/B hygiene: counters not cleared, a profile left on, the port speed or PFC changed by a reload.
- **Bus bandwidth is off.** Have the learner write the formula with units and check each input (`jct_p50_s` in seconds, `size_bytes` in bytes, output in Gb/s).
- **t2 shows no JCT growth.** Check that the slow speed actually applied (read back the interface status), that PFC was turned on again after the reload, and that the same size was used.
- **t3/t4 show no effect.** Walk the loop: profile on the queue toward h1, NP on h1, RP on the three senders. Then look at marks, then CNPs, in that order.
- If the learner wants to see it done, offer to demonstrate one task. Say first that it reconfigures leaf1 (possibly with a reload) and runs jobs on all four hosts, and that it is recorded as assisted.
