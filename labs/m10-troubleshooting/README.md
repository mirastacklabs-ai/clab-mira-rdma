# M10: Capstone troubleshooting

Goal: use everything from M0 to M9 on a fabric that someone else broke. You get **four tickets**, each written the way an
operations team writes them: a symptom, no cause. Behind every ticket sit two or three faults at different layers (QoS
maps, PFC, ECN, DCQCN, BGP, ECMP, link speed). You find them from counters and `show` commands, fix them, and prove the
symptom is gone.

```text
 h1 10.0.1.1 --- eth1 [leaf1] eth3 ---- eth1 [spine1] eth2 ---- eth3 [leaf2] eth1 --- 10.0.3.1 h3
 h2 10.0.2.1 --- eth2        eth4 ---- eth1 [spine2] eth2 ---- eth4        eth2 --- 10.0.4.1 h4
```

Four servers (`h1`, `h2` on `leaf1`; `h3`, `h4` on `leaf2`), two leaves, two spines, one link from each leaf to each
spine. The servers are `.1` of `10.0.<n>.0/24`, the leaf is `.254`. Fabric links are `/31`s in `10.255.<k>.0/31`. Every
switch runs FRR with eBGP, one AS per switch (`spine1` 65001, `spine2` 65002, `leaf1` 65011, `leaf2` 65012).
Priority 3 (DSCP 26) is the lossless class. `h1` and `h4` run the DCQCN reaction point, `h4` also the notification point.

Switch ports: `leaf1`: `eth1` = `Ethernet0` (h1), `eth2` = `Ethernet4` (h2), `eth3` = `Ethernet8` (spine1), `eth4` =
`Ethernet12` (spine2). `leaf2`: `eth1` = `Ethernet0` (h3), `eth2` = `Ethernet4` (h4), `eth3` = `Ethernet8` (spine1),
`eth4` = `Ethernet12` (spine2). The ports toward h3 and h4 are meant to run at a quarter of the port speed (250 Mb/s on
arm64, 50 Mb/s on the amd64 VM), so that two senders always overload them, as in M5. On the slow VM the lossless ingress
pool of `leaf2` has the arm64 size for the same reason (D58).

```sh
docker exec -it clab-mira-m10-troubleshooting-leaf2 bash   # also leaf1, spine1, spine2, h1, h2, h3, h4
```

Run `mira lab check` at any time and `mira lab hint` when stuck. **Work the tickets in order**: a later ticket's symptom
is only visible once the earlier one is fixed, which is also how a real change-window clean-up goes. The faults are
already in the fabric when the lab starts.

## How to work a ticket

1. **Observe.** Reproduce the symptom with the job below and read the counters before changing anything: queue counters
   (`mira-cli show queue counters`), PFC counters (`mira-cli show pfc counters`), interface counters, `mira-dcqcn show
   counters` on the hosts. Write down what is abnormal and where.
2. **Isolate.** Which node, port and layer? Follow the packet: host, leaf, spine, leaf, host. A counter that stays at 0
   where traffic should be is as telling as one that is too high.
3. **Hypothesise.** Name the cause and predict a counter that proves it. Compare the sick device with a healthy twin
   (`leaf1` against `leaf2`, `h1` against `h2`).
4. **Fix.** Change one thing, in the running config, then `mira-cli config save` (or the FRR equivalent).
5. **Verify.** Repeat the job and compare against the observation of step 1. If only part of the symptom went away, there
   is another fault behind the first. Tickets have more than one.

Results go under `/root/results/` on the node named in the check (`mira lab hint` says which file). `fabric-snap <tag>`
on a switch saves one counter snapshot (bytes, XOFF) to `/root/results/<tag>.json`; two snapshots with the job running
are a measurement window.

## The job

`m10-flow` (on every server) wraps `ib_write_bw` on `eth1` at priority 3: `m10-flow serve [qps] [secs] [port]` on the
receiver, `m10-flow send <peer-ip> [qps] [secs] [port]` on the sender. Every sender needs its own port. Stop all with
`pkill -x ib_write_bw`.

The **allreduce job** is an incast of two senders into one receiver (two queue pairs, one per sender):

```sh
# before: on leaf1 and leaf2: mira-cli clear counters
# h3 (receiver): one server per sender
m10-flow serve 1 60 18515 &   m10-flow serve 1 60 18516 &
# h1, wait about 6 s so its flow runs alone first, then h2 (same peer, own port)
m10-flow send 10.0.3.1 1 60 18515 &      # h1
m10-flow send 10.0.3.1 1 60 18516 &      # h2
# both flows running for ~10 s: leaf1 and leaf2: fabric-snap <tag>_w0 ; wait 15 s ; fabric-snap <tag>_w1
# then on leaf2: mira-cli show queue counters --json > /root/results/<tag>_q.json
```

Tickets 1, 2 and 4 use this job (ticket 4 into `h4`, `10.0.4.1`, ports 18517 and 18518); ticket 3 uses one flow with 32
queue pairs from `h1` to `h3`. Use the tag of the ticket (`t1`, `t2`, ...). A `config reload` disturbs running flows:
restart them afterwards.

## Ticket 1: the allreduce job lost its lossless class

> Since last night's change window the allreduce job between `h1`, `h2` and `h3` runs much slower than before. The
> NIC counters on the senders show retransmissions, and the fabric dashboard says the RoCE class carries no traffic on
> the leaf2 side. Nobody admits to touching the servers. Please find out why and make the job lossless again.

Evidence the checks read: `leaf2:/root/results/t1_q.json`, and the config of `leaf2`. Checks: the symptom (queue 3 of
`Ethernet0` on `leaf2` carries the job and drops nothing, queue 0 stays idle) and each root cause.

## Ticket 2: pause storms and an unfair share

> After ticket 1 was closed, the same job still looks wrong: `leaf1` sends PFC pauses toward `h1` and `h2` all the time,
> and the two jobs do not get the same share of the link. Congestion control should have prevented the pauses. Find out
> why it does not, and fix it so that the pauses drop clearly (to at most three quarters of the first run).

Evidence: `leaf2:/root/results/t2_q.json`, `h3:/root/results/t2_cnp.json`, `h1` and `h2:/root/results/t2_cnt.json`
(`mira-dcqcn -j show counters`), snapshots `t1_w0/t1_w1` and `t2_w0/t2_w1` on `leaf1` (XOFF and per-sender bytes).
Run the ticket 1 job once after the fix to get the `t1` pause baseline, and again for `t2`. Checks: marks, CNPs, rate cuts
on both senders, a fair split, and the pause rate relative to the `t1` run.

## Ticket 3: one uplink does all the work

> `leaf1` sends all traffic of the job toward `leaf2` over a single spine. Capacity planning says both spines should
> carry half each, and when the busy spine had its maintenance window last week the job slowed down badly because the
> other spine was never used.

Evidence: `leaf1:/root/results/t3_w0.json` and `t3_w1.json` (a window with one flow of 32 queue pairs from `h1` to `h3`).
Checks: both uplinks are in use (their tx bytes within a factor of four), and each cause is fixed. Look at the routing
table first, then at what the hash looks at.

## Ticket 4: transfers to h4 crawl and pause

> Transfers into `h4` are an order of magnitude slower than into `h3`, although both servers sit on the same leaf and
> run the same software. After a first fix they got faster, but the switch still pauses the senders and never marks
> anything.

Evidence: `leaf2:/root/results/t4_q.json`, windows `t2_w0/t2_w1` (the ticket 2 run) and `t4_w0/t4_w1` on `leaf2`. Checks:
the incast into `h4` moves at least 50% of what the incast into `h3` moved in your ticket 2 run (a relative check in one
run, never an absolute rate), the queue marks and drops nothing, and both root causes are fixed.

## What's real vs modelled

- **Real:** the Linux RDMA stack on the hosts (rxe, queue pairs, perftest), the DCQCN agent (`mira-rpd`, `mira-dcqcn`),
  PFC frames, FRR 10.5.1 with real BGP sessions and ECMP, and the switch commands you use (`mira-cli`, `vtysh`).
- **Modelled:** the switch silicon (`mira-swd`, a userspace data plane at a scaled rate: 1 Gb/s stands for 400G on arm64,
  200 Mb/s on the amd64 VM), buffers, thresholds, the ECMP hash and the speeds. The faults are configuration faults
  injected at deploy: they stand for the kinds of mistakes a change window produces, not for specific vendor defects.
- **Not in the tickets:** MTU mismatches (left out until a deterministic, diagnosable symptom is shown), optics and cable
  faults, vendor-specific counters, a real allreduce library. The "job" is plain `ib_write_bw`
  flows.
- **Honest limits:** checks are ratios and counters inside one run; absolute rates, queue depths and convergence times are
  **not** 400G numbers, and on the slow VM the senders offer only about 96 Mb/s in total.
