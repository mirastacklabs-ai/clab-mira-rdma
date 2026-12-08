# M5: ECN and DCQCN

Goal: close the congestion-control loop on the lossless fabric of M3. PFC alone keeps RoCE lossless, but it does so by
pausing whole priorities. DCQCN lets the **switch mark** packets (ECN), the **receiver** report the marks to the sender
(CNP), and the **sender** slow down just the flows that cause the queue. You watch marks that nobody reacts to, close the
loop, check that three senders converge to a fair share, and then fix an ECN profile whose thresholds sit above the point
where PFC pauses the sender (PFC before ECN).

```text
h1 10.0.1.1 ---- eth1 [leaf1] eth3 ---- 10.0.3.1 h3   (receiver, notification point)
h2 10.0.2.1 ---- eth2        eth4 ---- 10.0.4.1 h4   (third sender, task 3)
```

`leaf1` is a `mira-switch` (a userspace data plane at a scaled rate: 1 Gb/s sim on arm64, 200 Mb/s on the amd64 VM).
Ports: `eth1` = `Ethernet0` (h1), `eth2` = `Ethernet4` (h2), `eth3` = `Ethernet8` (h3), `eth4` = `Ethernet12` (h4).
The lab starts in **M3's end state**: PFC for priority 3 is on for every switch port and every host
(`mira-dcb pfc set dev eth1 prio-pfc 3:on`, `mira-dcb app add dev eth1 dscp-prio 26:3`). Priority 3 is DSCP 26
(ToS 104); with the ECT(0) bit it is ToS 106, which task 1 uses (from task 2 on the reaction point sets ECT itself, see below).

```sh
docker exec -it clab-mira-m5-ecn-dcqcn-leaf1 bash   # also h1, h2, h3, h4
```

Run `mira lab check` at any time and `mira lab hint` when stuck. Save results under `/root/results/` on the node named
in each task. Checks compare counters and **ratios**, never absolute rates, so they hold at any simulated speed.

The loop you close, as built: the switch (simulated) marks CE, the receiver host's agent sends a CNP, and the sender
host's agent cuts the flow rate in a software pacer. The hosts run the real Linux RDMA stack, but soft-RoCE has no
ECN or CNP support, so the notification and reaction points are eBPF programs plus `mira-rpd`, and the rate limiter is a
qdisc, not NIC hardware.

<picture><source media="(prefers-color-scheme: dark)" srcset="../../docs/diagrams/dcqcn-loop.dark.svg"><img alt="Isometric diagram of the DCQCN loop: the sender host paces RoCEv2 through sch_bpf rate slots, the switch WRED marks CE, the receiver host's tcx program and mira-rpd send a CNP back, the sender's tcx program consumes it and mira-rpd cuts the flow rate, with PFC pause as the backstop." src="../../docs/diagrams/dcqcn-loop.svg"></picture>

## The bottleneck: a quarter of the port speed

The port toward h3 (`Ethernet8`) is set to **a quarter of the port speed** when the lab starts (250 Mb/s on arm64, 50
Mb/s on the amd64 VM), as the ring ports in M4. The reason is the slow VM: its simulated senders offer only about
96 Mb/s in total, so at full speed they would never overload the port. With the quarter rule, two or three senders
overload the bottleneck on every machine. All other ports run at the full speed.

On the amd64 VM the lossless ingress pool of `leaf1` is also set to the **arm64 size (83886 B)** when the lab starts.
The queue noise of the simulated switch is in bytes, not in time, so ECN (`Kmax` 6.7 KB at 200 Mb/s) can only act before
PFC (XOFF at half the pool) if the pool has the byte budget of the fast machine. With the pool scaled to the slow
port speed (16.8 KB) PFC would pause before ECN could mark. This is a lab setting, not a real-fabric rule.

## Run the incast

Every task uses the same procedure. Start the clients **one at a time**: start a client, wait until its flow moves
data at the switch (its ingress port counter grows), then start the next. A client that starts while earlier flows
saturate the link can see its RDMA CM handshake delayed behind full buffers, and flows that start at different times
would give shares measured over different intervals.

```sh
# h3: one server per sender, ports 18515 (h1), 18516 (h2), 18517 (h4)
for p in 18515 18516 18517; do ib_write_bw -R -F -D 90 -q 1 -u 16 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p $p & done
# h1 (then h2 on 18516 with 10.0.2.1, then h4 on 18517 with 10.0.4.1): priority 3, one queue pair
ib_write_bw -R -F -D 90 -q 1 -u 16 -T 106 -d $(mira-dev) --bind_source_ip=10.0.1.1 -p 18515 10.0.3.1 > /root/results/t1_h1.txt &   # t2 onward: -T 104
# leaf1: has h1's flow started? rx_bytes of Ethernet0 must grow (Ethernet4 for h2, Ethernet12 for h4)
mira-cli show interfaces counters
```

`-q 1` is one queue pair per sender, so a sender is one DCQCN flow and the fair share of the bottleneck is
one third (on the slow VM 16.7 Mb/s, only 1.7 times its rate floor `R_min` of about 9.6 Mb/s; with more queue pairs
per host the floor would dominate). `-T 106` is DSCP 26 plus ECT(0) and is used in task 1, where nothing sets ECT; from task 2 on the clients use
`-T 104` (DSCP 26 only): the reaction point sets ECT itself on the priorities it controls, as a NIC with ECN enabled
does (`ect_set` counts those packets). `-u 16` is the RC ACK
timeout (about 268 ms), long enough for pauses and queueing (see M4). Clients run until you stop them
(`pkill -x ib_write_bw` on every host), so you can measure after the flows settled.

**A window.** Shares come from the switch, not from the clients: two snapshots of the ingress counters, a fixed time
apart, in one file each. Every task saves them in the same format (`<tag>` is `t1`, `t3`, ...):

```sh
# leaf1
snap() { mira-cli show interfaces counters --json | jq --arg t "$(cut -d' ' -f1 /proc/uptime)" \
  '{t: ($t | tonumber), ports: [.ports[] | {port, rx_bytes, tx_bytes}]}'; }
snap > /root/results/<tag>_w0.json; sleep 8; snap > /root/results/<tag>_w1.json
```

`Ethernet0`, `Ethernet4`, `Ethernet12` count what h1, h2, h4 sent (bytes admitted by the switch); `Ethernet8` `tx_bytes`
is what left toward h3. Use the same counters-and-ratios method for every comparison.

## Task 1: Marks without reaction

The switch has a derived ECN profile for lossless queues, `ROCE_LOSSLESS`, but applies it to nothing until you do:

```sh
# leaf1
mira-cli show wred                                           # ROCE_LOSSLESS: Source "derived", min about 3 KB, max 27 KB (6.7 KB on amd64), 1%
mira-cli config queue 'Ethernet8|3' --wred-profile ROCE_LOSSLESS
mira-cli clear counters
```

Run the incast with h1 and h2 (priority 3 with ECT, as above), let it run about 3 s, then take a 6 s window (`t1_w0.json`,
`t1_w1.json`) and save, still on `leaf1` and while the clients run:

```sh
mira-cli show queue counters Ethernet8 --json > /root/results/t1_q8.json
mira-cli show queue counters --json > /root/results/t1_qall.json
mira-cli show pfc counters --json > /root/results/t1_pfc.json
mira-cli show priority-group watermark --json > /root/results/t1_pg.json
# h3 (the DCQCN agent is not running: save a zero)
mira-dcqcn -j show counters > /root/results/t1_cnp.json 2>/dev/null || echo '{"cnp_sent": 0}' > /root/results/t1_cnp.json
```

Then stop the clients and servers. Checks: queue 3 of `Ethernet8` ECN-marked packets (`ecn_marked`), nobody reacted
(h3 sent no CNP, and queue 6, the traffic class of CNPs, sent nothing toward h1 and h2), the queue dropped nothing, and
**PFC carried the load**: `leaf1` sent XOFF for priority 3 (`pfc_tx_xoff` on `Ethernet0` and `Ethernet4`). The marks are
there, but nothing slows the senders down except pauses.

## Task 2: Close the loop

DCQCN is off in the hosts until you ask for it (`mira-dcqcn`, the same style as `mira-dcb`). The **notification point**
(NP) on the receiver turns a CE mark into a **congestion notification packet** (CNP, RoCEv2 opcode 0x81, DSCP 48, so it
travels in the strict-priority class 6 and never waits behind the congested queue). The **reaction point** (RP) on each
sender consumes the CNPs and cuts the rate of the queue pair that was marked.

```sh
# h3
mira-dcqcn np enable 3
# h1, h2
mira-dcqcn rp enable 3
mira-dcqcn show config
```

Repeat the incast with the same procedure and length as task 1 (`mira-cli clear counters` first; files with the `t2_`
prefix). While it runs, look at what happens on the senders:

```sh
mira-dcqcn show flows            # per queue pair: Rc (current rate), Rt (target), alpha, stage, CNPs received, cuts
mira-dcqcn show counters
```

Save on `leaf1` the same files with prefix `t2_`, on `h3` `mira-dcqcn -j show counters > /root/results/t2_cnp.json`, and on `h1`
and `h2` `mira-dcqcn -j show counters > /root/results/t2_cnt.json`. Checks: h3 sent CNPs, h1 and h2 received CNPs and cut their
rate, every packet of h1 and h2 went through the rate limiter (`rp_unslotted` at most 5% of `ect_set`), the queue dropped nothing (PFC is still the safety net), and the PFC load fell to **at most half** of task 1 (XOFF on `Ethernet0`
plus `Ethernet4`, counted over the same-length runs).

## Task 3: Convergence and fairness

Add h4 as a third sender (`mira-dcqcn rp enable 3` on h4) and start the flows one after the other: h1, then h2, then h4,
each only after the previous one moves data. Wait 30 s after h4 joined, then take the 8 s window `t3_w0.json`, `t3_w1.json`,
and the queue counters of `Ethernet8` as `t3_q8.json`. Look at `mira-dcqcn show flows` on the three senders at that
moment: the sum of the rates of one host's queue pairs should sit near a third of the bottleneck. This is not checked.

Checks, all from the leaf1 snapshots (per-sender ingress bytes over one common window): the **Jain index** of the three
senders is at least 0.95, h1, h2 and h4 each stayed rate limited (`rp_unslotted` at most 5% of `ect_set`), **each sender is within 20%** of its fair share (a third of the total), the bottleneck stayed busy
(its rate in the window is at least 75% of task 1's), the PFC load stayed at or below task 1's although three
senders share the port instead of two (XOFF per second in the window), and queue 3 dropped nothing.

## Task 4: ECN before PFC

ECN must act **before** PFC. A priority group sends XOFF when its shared use reaches half of the ingress lossless pool
`P` (one PG, alpha 1, plus the frames already on the way), so the marking thresholds must lie below the queue depth at
that point: about 42 KB here on both VMs (the amd64 VM uses the arm64-size pool in this lab, D58; measured: about 35 KB
on arm64, see the calibration finding).
Someone gave you this profile:

```sh
# leaf1
mira-cli config wred ROCE_BAD --min 100000 --max 300000 --prob 1 --ecn on --wred off
mira-cli config queue 'Ethernet8|3' --wred-profile ROCE_BAD
mira-cli show wred
```

Run the incast with h1 and h2 (NP and RP stay on; counters cleared; the same procedure and length as task 2) and save
the files with prefix `t4a_`. The switch pauses the senders long before it marks, so almost no CNP exists: PFC does all
the work. Now **fix the profile** (new `Kmin`/`Kmax` below the XOFF depth, or the derived `ROCE_LOSSLESS` again), repeat
the run and save the files with prefix `t4b_`. Look at the CNP counters on h3 in both runs.

Checks: the profile on queue 3 of `Ethernet8` has ECN on and `Kmax` below half the ingress lossless pool (look at
`mira-cli show buffer information`), the switch marked more after the fix than before, queue 3 dropped nothing in
both runs, and the PFC load after the fix is **at most half** of the load with the given profile.

Why the thresholds are so low: the real values would be scaled by the 1:400 speed ratio to sub-packet sizes (one
1500 B packet is larger than 600 KB / 400), so the profile floors `Kmin` at 2 frames and sets `Kmax` from the calibrated queue depth at the first XOFF (27 KB,
6.7 KB at 200 Mb/s; D55). `Pmax` is
not scaled (1%). Optional: raise `Pmax` (try 20%) and compare the bottleneck rate in a window with the 1% run, to see how
the marking probability trades throughput against queue length. This is not checked.

## DCQCN parameters (what the agent runs)

| Parameter | Real (400G class) | In this lab | Source |
|---|---|---|---|
| NP CNP interval `K` | 50 us | 50 us x S | paper |
| alpha timer `T_alpha`, increase timer `T_i` | 55 us | 55 us x S | paper |
| `g` | 1/256 | 1/256 | paper |
| fast recovery stages `F` | 5 | 5 | paper |
| `R_AI` | 0.5% of line | same fraction | chosen: 5x the paper's 0.1% at 40G (sim tuning) |
| `R_HAI` | 1% of line | same fraction | chosen |
| byte counter `B` | 100 MB | x (sim/real) x S | paper at 40G, x10 chosen |
| `R_min` | 0.1% of line | max(fraction, about 6 Mb/s; about 9.6 Mb/s on amd64, allowing for QEMU ACK stalls) | chosen, floored (modelled) |
| `Kmin / Kmax / Pmax` | 50 KB / 2 MB / 1% | about 3 KB / 27 KB (6.7 KB amd64) / 1% | Kmin floored at 2 frames; Kmax = 0.8 x the queue depth at the first XOFF (calibrated) |

`S` is the **time scale** (4 on arm64, 32 on the amd64 VM, set by `mira` per machine; see
[PARAMS.md](https://github.com/mirastacklabs-ai/clab-mira-rdma/blob/main/rp/dcqcn/PARAMS.md)). It stretches the DCQCN
timers by about the ratio of this sim's round-trip time (35 us on arm64, 257 us on the amd64 VM, userspace switch and
veth rings) to a real fabric's (8 us): without it the 55 us timers would fire many times per round trip and the loop
would oscillate. `mira-dcqcn show config` prints the dilated values.

## What's real vs modelled

- **Real:** the Linux RDMA stack (rxe reliable-connection queue pairs with go-back-N retransmission, `rdma_cm`, perftest);
  the ECN bits on the wire (ECT(0), CE marks) and the PFC frames; the CNP packet format (IB spec Annex A17: BTH opcode
  0x81, DSCP 48, BECN, queue-pair numbers, ICRC; Wireshark decodes it as a CNP); the DCQCN algorithm itself (the
  per-flow alpha, `Rc`/`Rt` and the timer and byte-counter stages of the 2015 paper).
- **Modelled:** the switch (a userspace data plane at a scaled rate: 1 Gb/s stands for 400G, buffers keep the buffer
  time); the **NP and RP are a host agent**, an eBPF program plus a userspace daemon (`mira-rpd`), not NIC silicon:
  the CNP is built by software (tens of microseconds, not sub-microsecond) and the per-queue-pair rate limit is a BPF
  qdisc. rxe has no ECN or DCQCN of its own and ignores CE marks, so the agent plays the NIC. The marking thresholds are
  **floored at packet sizes** (a scaled real `Kmin` would be smaller than one packet), `R_min` is floored at about 6 Mb/s
  (about 9.6 Mb/s on amd64, which allows for QEMU ACK stalls; a slower queue pair would hold its in-flight packets past the ACK timeout and rxe would retransmit), and the DCQCN timers are dilated by
  `S`. The bottleneck runs at a quarter of the port speed so that two or three slow senders overload it, and the amd64 VM uses
  the arm64-size lossless pool (see above). Each sender is **one queue pair** (`-q 1`), so one sender is one DCQCN flow:
  with several queue pairs per host on the slow VM the rate floor `R_min` (modelled, about 9.6 Mb/s there) would exceed
  the fair share of a flow and the floor, not DCQCN, would set the shares.
- **Alpha timer (differs from a real NIC):** the agent updates alpha on a fixed period grid (`T_alpha` x S), so after the
  last CNP alpha starts to decay one or two periods later. The paper's text restarts the alpha timer on every CNP. The
  decay and the cuts are the paper's formulas; only the timer phase differs.
- **Byte counter at tcx egress, not at the wire:** the byte counter `B` counts bytes where rxe hands the packet to the
  host stack (tcx egress), before the rate-limiting qdisc. While a paced flow's queue is not empty, the counter runs
  ahead of what has left the port, so byte-counter increase stages come slightly early at low rates. A NIC counts at the
  wire.
- **Restarting the agent mid-run is not clean:** `mira-rpd` holds the tcx programs and the flow slots. If you stop or
  restart it while a flow is slotted, the slot is released at once and its queued packets drain unpaced; later packets of
  that queue pair can overtake them. rxe treats reordering as loss (go-back-N), so a flow can stall or die. Start the
  agent before the clients and leave it running; NIC firmware does not restart under a flow.
- **Implementation:** DCQCN runs as eBPF programs plus a userspace agent (`mira-rpd`) in each host, not in NIC
  firmware. Timing, CNP generation latency and rate-limiter precision are those of software.
- **Scale:** 1 Gb/s of simulated port speed stands for 400G on arm64; the amd64 VM (QEMU) runs at 200 Mb/s. Task 3 waits
  30 s after the last sender joined before its window (D60), so the loop can settle on the slow VM.
- **Throughput cost (D59):** with DCQCN the bottleneck runs at about 66-79% of its configured rate on arm64 (golden g3,
  phase B against phase A of the same run; PFC alone reaches 88-97%). The sim's queue noise adds marks beyond the real
  congestion signal, and no ECN or DCQCN setting we tried raised the throughput without bringing pauses back (see the
  tuning finding). Do not read this number as DCQCN's cost on real hardware.
- **So:** absolute convergence times, queue depths and rates are **not** 400G numbers. The trends are: marks come before
  pauses, the PFC load drops, the senders converge to a fair share, and thresholds above the PFC point make ECN useless.
- **Not modelled:** NIC rate-limiter precision, per-flow CNP generation in hardware, HPCC/TIMELY/Swift, IPv6, iWARP
  (no CNP there).
