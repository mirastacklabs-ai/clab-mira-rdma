# M7: AI traffic patterns

Goal: run the traffic of AI training on the lossless fabric of M3 to M5 and see what it does to **job completion time**
(JCT), to the PFC load, and to the tail latency of small messages. Training jobs do not send one long flow: they run
**collectives** in lock step. Every step waits for the slowest transfer, so JCT is set by the worst link and the worst
queue, not by the average. You run four patterns with `mira-traffic` (RDMA WRITE, one process per rank):

| Pattern | Who sends what | Where it hurts |
|---|---|---|
| ring **allreduce** | 2(N-1) steps; in each, every rank writes size/N to its right neighbour | the slowest link of the ring, every step |
| **all-to-all** | every rank writes size/N to every other rank at once | the most loaded port; PFC head-of-line effects |
| **incast** | ranks 1..N-1 each write `size` to rank 0 | the port toward rank 0 |
| **elephant + mice** | rank 1 sends a long transfer to rank 0, ranks 2..N-1 send 4 KB writes to rank 0 | the latency of the small writes behind the big flow |

```text
h1 10.0.1.1 ---- eth1 [leaf1] eth3 ---- 10.0.3.1 h3      rank 0 = h1, rank 1 = h2, rank 2 = h3, rank 3 = h4
h2 10.0.2.1 ---- eth2        eth4 ---- 10.0.4.1 h4
```

`leaf1` is a `mira-switch` (a userspace data plane at a scaled rate: 1 Gb/s sim on arm64, 200 Mb/s on the amd64 VM).
Ports: `eth1` = `Ethernet0` (h1), `eth2` = `Ethernet4` (h2), `eth3` = `Ethernet8` (h3), `eth4` = `Ethernet12` (h4).
The lab starts in **M5's end state minus DCQCN**: priority 3 is lossless on every switch port and every host
(`mira-dcb`), the derived ECN profile `ROCE_LOSSLESS` exists but is applied to nothing, the DCQCN agent is off, and all
ports run at the full speed. Priority 3 is DSCP 26; `mira-traffic` sends ToS 106 (DSCP 26 plus ECT(0)) by default, so
its traffic is lossless, ECN-capable and mapped to queue 3 with no extra options.

```sh
docker exec -it clab-mira-m7-ai-traffic-leaf1 bash   # also h1, h2, h3, h4
```

Run `mira lab check` at any time and `mira lab hint` when stuck. Save results under `/root/results/`. Checks compare
**ratios between two runs of the same session** (setting B against setting A), never absolute rates or times, so they
hold on both lab VMs.

## Run a job

Every node has `/root/job.env` with `HOSTS` (the four RDMA addresses in rank order), the job sizes `SZ` (allreduce,
all-to-all, elephant) and `ISZ` (incast), the iteration count `ITERS`, and the two speeds `OVER` and `QUARTER` (Mb/s) used
below. They are small enough to run in seconds on this VM (arm64: 32 MB; amd64: 8 MB and 4 MB, at a fifth of the speed). One
process per rank, the same parameters on every host. Rank 0 (h1) is the coordinator and writes the job file; the others
wait for it, so the order of starting does not matter.

```sh
# h1 (rank 0), h2 (rank 1), h3 (rank 2), h4 (rank 3): the same command, only --rank changes
. /root/job.env
mira-traffic run --pattern allreduce --rank 0 --hosts $HOSTS --size $SZ --iters $ITERS --out /root/results/t1.json
```

Four terminals work; so does one script on the machine running Docker that starts ranks 1 to 3 in the background
(`docker exec -d ... sh -c '. /root/job.env; mira-traffic run ... --rank 1 ...'`) and runs rank 0 in the foreground.
The tool sets up the whole mesh of queue pairs before the clock starts, so connection setup is not part of the JCT.
Any failure on any rank (a crash, an error completion, a stall) ends the job on every rank with a message, so a failed
run never hangs.

`mt-get FILE KEY` prints one value of a result file: `mt-get /root/results/t1.json jct_p50_s`, or
`mt-get /root/results/t4_off.json mice.all.p99_us` (numbers index lists: `peers.0.bytes`). The file also has the JCT of
every iteration (`jct_s`), the time of every step (`step_s`), the bytes and rate per peer (`peers`), the total rate of
all ranks (`agg_gbps`) and, for allreduce, `bus_gbps`. JCT is **wall clock in the simulation**: compare runs with each
other, never with real hardware.

Around each run, on `leaf1`, clear the counters first and save them right after the job (the checks read them):

```sh
# leaf1
mira-cli clear counters
mira-cli show pfc counters --json   > /root/results/<run>_pfc.json
mira-cli show queue counters --json > /root/results/<run>_q.json
```

## Task 1: Ring allreduce and bus bandwidth

Run an allreduce (`--pattern allreduce`, `--out /root/results/t1.json`). In the ring every rank sends 2(N-1)/N times
the job size over its link, so the useful figure is not the size divided by the JCT but the **bus bandwidth**,

```text
bus bandwidth = 2 (N-1) / N x size x 8 / JCT          (N = 4 ranks, JCT = the median over the iterations)
```

the data each link carried per second. It is comparable with the port speed: an ideal ring reaches the line rate, and the
gap is what the fabric, the hosts and the barrier between steps cost. Compute it from `jct_p50_s` and `size_bytes`,
write it in Gb/s to `/root/results/t1_busbw.txt`, and compare with `bus_gbps` in the file.

Checks: the job ran with 4 ranks and sent exactly the ring schedule (`peers.0.bytes` equals iterations x 2(N-1) x size / N),
your bus bandwidth agrees with the tool within 5%, and it is a share of the line rate (above 0, at most 100%). Absolute
JCT is not checked: it depends on the VM. Note that the simulated hosts (soft-RoCE in a VM, tens of microseconds per
packet) are the first limit, not the switch.

## Task 2: All-to-all on an oversubscribed link

All-to-all is the pattern of expert parallelism: every rank sends to every other rank at once. On a fabric without a
bottleneck the JCT is set by the hosts. First run it as it is (`--pattern alltoall`, `--out /root/results/t2_base.json`,
`t2_base_pfc.json`, `t2_base_q.json`).

Now **oversubscribe a link**: the port toward h1 drains at `$OVER` Mb/s (a quarter of the speed on arm64, an eighth on the
slow amd64 VM, whose hosts send at only about a quarter of the port speed), as a leaf uplink shared by more traffic than
it can carry would. In the switch's running config:

```sh
# leaf1
. /root/job.env
mira-cli config save
jq --arg s "$OVER" '.PORT.Ethernet0.speed = $s' /etc/mira/config_db.json > /tmp/over.json
mira-cli config reload /tmp/over.json
for p in Ethernet0 Ethernet4 Ethernet8 Ethernet12; do mira-cli config interface pfc priority $p 3 on; done
mira-cli show interfaces status
```

The reload resets the PFC settings of the ports; the last line puts them back. Save the status with `mira-cli show interfaces status --json > /root/results/t2_over_if.json`
(the check reads the speed from it), then run the all-to-all again with the same
size (`t2_over.json`, `t2_over_pfc.json`, `t2_over_q.json`). Three senders now push into a port that drains a quarter
as fast; the lossless queue fills, and `leaf1` pauses them with PFC: the other flows of those senders (which do not go to
h1) wait too, because PFC pauses a whole priority, not a flow.

Checks: the port is slowed, the all-to-all JCT with the slow link is a clear multiple of the baseline (ratio of the two
runs), leaf1 sent XOFF to the senders during the slowed run, and queue 3 dropped nothing. The PFC counts are **not**
a measure of the damage: this fabric also pauses in the baseline (three senders share every egress queue, and the
simulated hosts send in bursts), so compare the JCT and look at the XOFF as the mechanism.

## Task 3: Incast, PFC alone and with DCQCN

Incast (`--pattern incast`) is the pattern of gradient aggregation to one rank and of a parameter server: ranks 1 to 3
write `size` each to rank 0, onto the slowed port toward h1. Run it as the fabric is (no ECN profile applied,
DCQCN off): `t3_off.json`, with `t3_off_pfc.json` and `t3_off_q.json`. PFC alone carries the load: nothing is lost, but
the senders are paused again and again.

DCQCN needs a fair share per flow above its rate floor (M5), so first set the port to **a quarter of the speed**
(`$QUARTER`, the rule of M4 and M5; on arm64 it is the speed already set in task 2) by the same four steps as in task 2 with
`.PORT.Ethernet0.speed = $QUARTER`, and run the incast with `--size $ISZ` (`t3_off`) before changing anything else.
Now close the loop as in M5, one setting changed for the second run:

```sh
# leaf1
mira-cli config queue 'Ethernet0|3' --wred-profile ROCE_LOSSLESS
# h1 (the receiver, notification point)
mira-dcqcn np enable 3
# h2, h3, h4 (the senders, reaction points)
mira-dcqcn rp enable 3
```

Run the same incast (`t3_on.json`, `t3_on_pfc.json`, `t3_on_q.json`) and save the counters of h1 with
`mira-dcqcn -j show counters > /root/results/t3_cnp.json`. The senders now slow down on CNPs, the queue is shorter, and the
senders need fewer pauses. Compare **JCT and XOFF count** of the two runs: DCQCN lowers the PFC load, but the job is not
faster, it is somewhat slower. The loop keeps the port a little below full (the sim's queue noise adds marks beyond the
real congestion, see M5 and the findings), a trade-off that real NICs tune with timers and thresholds.

Checks: the XOFF count with DCQCN is below the PFC-only count (same run, same size), the queue marked packets only in
the DCQCN run, h1 sent CNPs, and the DCQCN JCT is no more than a small multiple of the PFC-only JCT (the job still
finishes in reasonable time).

## Task 4: Elephant and mice

`--pattern mice`: rank 1 (h2) sends a long transfer (the elephant) to rank 0, ranks 2 and 3 send a 4 KB RDMA WRITE
every millisecond to rank 0 and record how long each takes (post to ACK). Mice are the control messages, the
all-reduce of a few bytes, the heartbeat: they should not wait behind a gradient. Three runs, the same port and queue
(h1, priority 3): first the idle baseline, with no elephant (`--size 0 --mice-ms 2000 --iters 3`, `t4_idle.json`); then
the elephant with **no ECN profile** on the queue (`t4_off.json`): the elephant fills the queue, the mice wait behind it,
and every mouse sees the queue and the pauses; last the elephant with ECN and DCQCN
(`mira-cli config queue 'Ethernet0|3' --wred-profile ROCE_LOSSLESS`, NP and RP still enabled from task 3; `t4_on.json`):
the senders are slowed before the queue builds up, and the latency of the mice falls.

```sh
# leaf1, before the second run
mira-cli config queue 'Ethernet0|3' --wred-profile none
```

`mice.all` has the p50, p99 and max of the latency over all mice (and the number of samples), `mice.per_rank` the same per rank.
Save `show pfc counters` after the two elephant runs as `t4_off_pfc.json` and `t4_on_pfc.json` (counters cleared before each), and
`mira-cli show scheduler --json` (it lists the ECN profile of every queue) before each as `t4_off_sched.json` and `t4_on_sched.json`.

Checks (one setting against another, one session): the elephant on the shared queue raises the median mouse latency
above the idle value; the two runs had the settings you think they had (the profile of `Ethernet0|3` in the saved scheduler), with ECN and DCQCN the mice are **not worse** (p99 and p50 within 50% and 30% of the run without, a wide band on purpose: the latency of single writes is noisy in a simulation),
and the shared queue is kept below the pause point, so the XOFF count falls to a fraction. What you see in the numbers
depends on the VM: on arm64 the median falls to a fifth and the p99 to about 70% of the run without ECN, and the idle
median is 10 times lower than with the elephant. On the amd64 VM (QEMU) the host itself needs about 25 ms for a 4 KB write, so
the elephant only adds about 60% and ECN does not change the latency much, but the pauses disappear (XOFF down to
about 1%). Why this is a lesson and not a defect: the latency of a small message has two parts, the wait in the network and
the cost of the host; the network part is what ECN and DCQCN improve. Why not a separate queue? The mice here share the
traffic class of the elephant by design: `mira-traffic` gives one job one ToS. Separating them by class (DSCP and a
scheduler, as in M2) is the other fix for a real fabric.

## What's real vs modelled

- **Real:** the Linux RDMA stack on the hosts (rxe reliable connections, `rdma_cm`, RDMA WRITE with RC acknowledgements and
  go-back-N retransmission), the PFC frames, the ECN bits and the CNP packets of M3 to M5, and the data movement of the
  patterns (who sends how much to whom, in which steps, with a barrier between steps).
- **Modelled:** the switch (a userspace data plane at a scaled rate: 1 Gb/s stands for 400G, buffers keep the buffer
  time) and the DCQCN agent (a host eBPF program plus a daemon, not NIC firmware, see M5). **No reduction arithmetic**: the
  allreduce moves the bytes of a ring allreduce but adds nothing, there is no GPU and no NCCL protocol. **JCT is wall
  clock in a simulation** (soft-RoCE hosts in a VM, a userspace switch): compare one setting with another, never with real
  hardware, and never across the two lab VMs (the amd64 VM runs at a fifth of the speed under QEMU). Step times include
  the TCP barrier between steps. The slowed port stands in for an oversubscribed uplink: the lab has one leaf, no spine.
- **Quirks of the simulation worth knowing:** the baseline fabric pauses a lot (the simulated hosts send in bursts that
  fill a lossless queue even without a bottleneck), so PFC counts alone say little: read them together with the JCT. DCQCN
  here costs throughput (M5, D59); do not read the size of that cost as a property of real NICs. The sizes in
  `/root/job.env` are small so a run takes seconds.
- **So:** the trends are the lesson (a slow link multiplies the JCT, DCQCN trades time for fewer pauses, ECN protects the
  mice from the elephant), not the figures.
