# M3: Lossless RoCE with PFC

Goal: see why RoCE wants a lossless fabric, make one traffic class lossless with Priority Flow Control (PFC), size the
buffer headroom that makes it safe, and meet the side effect that gives PFC its bad name: head-of-line blocking.

```text
h1 10.0.1.1 ---- eth1 [leaf1] eth3 ---- 10.0.3.1 h3
h2 10.0.2.1 ---- eth2        eth4 ---- 10.0.4.1 h4
```

`leaf1` is a `mira-switch` (a userspace data plane at a scaled rate: 1 Gb/s sim on arm64, 200 Mb/s on the amd64 VM).
Ports: `eth1` = `Ethernet0` (h1), `eth2` = `Ethernet4` (h2), `eth3` = `Ethernet8` (h3), `eth4` = `Ethernet12` (h4).
Hosts and routes are set up. DSCP 26 maps to traffic class 3, which is the RoCE priority used throughout.

```sh
docker exec -it clab-mira-m3-pfc-lossless-leaf1 bash   # also h1, h2, h3, h4
```

Run `mira lab check` at any time and `mira lab hint` when stuck. Absolute rates depend on your machine, so checks
compare counters with each other. Save results under `/root/results/` on the node named in each task. Use
`$(mira-dev)` for a host's own RDMA device and quote targets such as `'Ethernet0,Ethernet4|3'`.

How PFC works here: when the buffer share of a priority on an **ingress** port fills up, the switch sends a PFC
frame (`XOFF`) out of that port. The neighbour stops sending that priority until the pause times out or an `XON`
arrives. The switch keeps accepting packets that were already in flight into a reserved region, the **headroom**.
The host side is a small eBPF agent (`mira-pfcd`) that holds priority 3 in its own queue while paused. Drive it with
`mira-dcb`, which takes the same arguments as the iproute2 `dcb` tool.

## Task 1: Lossy baseline

With PFC off, two senders into one receiver overload the port toward h3. Send RoCE from h1 and h2 to h3 at once with
DSCP 26 (`-T 104`) and see what loss does. `-q 4` uses four queue pairs per host (on both ends): one simulated
host cannot always fill its link, and four together reliably offer more than the port toward h3 can carry.

```sh
# leaf1
mira-cli clear counters
# h3: two servers
ib_write_bw -R -F -D 8 -q 4 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18515
ib_write_bw -R -F -D 8 -q 4 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18516
# h1 and h2, started together
ib_write_bw -R -F -D 8 -q 4 -T 104 -d $(mira-dev) --bind_source_ip=10.0.1.1 -p 18515 10.0.3.1 | tee /root/results/t1_h1.txt
ib_write_bw -R -F -D 8 -q 4 -T 104 -d $(mira-dev) --bind_source_ip=10.0.2.1 -p 18516 10.0.3.1 | tee /root/results/t1_h2.txt
# leaf1
mira-cli show queue counters Ethernet8
mira-cli show queue counters Ethernet8 --json > /root/results/t1_queues.json
# h3
rdma statistic show link $(mira-dev)/1
```

Checks: queue 3 of `Ethernet8` dropped packets, and h3's `out_of_seq_request` counter moved (go-back-N: after a
loss the receiver discards everything until the missing packet is resent). The transfers may end with a retry error.
That is the lesson.

## Task 2: Make priority 3 lossless

Enable PFC for priority 3 on every switch port, tell each host to mark and hold priority 3, and repeat the incast.

```sh
# leaf1
for p in Ethernet0 Ethernet4 Ethernet8 Ethernet12; do mira-cli config interface pfc priority $p 3 on; done
mira-cli show buffer information     # PG 3 is now lossless, with a derived xoff (headroom) on each port
# every host: honour PFC on priority 3 and map DSCP 26 to it
mira-dcb pfc set dev eth1 prio-pfc 3:on
mira-dcb app add dev eth1 dscp-prio 26:3
mira-dcb pfc show dev eth1
```

Note the derived `xoff` of PG 3 for task 3. Then repeat the task 1 commands with the files named `t2_*`, after
`mira-cli clear counters`, and save two files on leaf1:

```sh
mira-cli show queue counters Ethernet8 --json > /root/results/t2_queues.json
mira-cli show pfc counters --json > /root/results/t2_pfc.json
mira-dcb pfc show dev eth1          # on h1 and h2: indications = PFC frames seen, requests = packets held
```

Checks: no drops in queue 3 of `Ethernet8`; leaf1 sent `pfc_tx_xoff` on `Ethernet0` and `Ethernet4` (the ingress
ports of the senders, not the congested egress); h1 and h2 counted `indications` for priority 3. The congestion did
not go away: it moved from the switch queue into the senders' queues, which wait.

## Task 3: Size the headroom

After XOFF leaves the switch, packets are still in flight, and the sender needs time to react. Headroom must absorb
that: `xoff = 2 x MTU + (cable delay + response time) x port rate + userspace slack`. Here the first terms are
`3000 B + 51 us x rate` (6375 B at 1000 Mb/s, 1275 B at 200 Mb/s). The userspace data plane adds an in-flight term:
frames the upstream sender already handed to its NIC or ring (up to 128 per port, 2112 B each = 270336 B) cannot be
recalled when XOFF goes out, so they all arrive in headroom, plus a 60000 B margin (a real ASIC has no such ring). The
total is 339711 B at 1000 Mb/s and 334611 B at 200 Mb/s. Too little headroom and the "lossless" priority drops
again, counted as `headroom_overflow`. Read the derived value for an unassigned port in `mira-cli show buffer
information` (for example `Ethernet8`, PG 3) and check it against the formula.

```sh
# leaf1: a profile with a too-small xoff on the two sender ports
mira-cli config buffer profile add lossless_hr --pool ingress_lossless_pool --size 0 --dynamic-th 0 --xoff 1600 --xon-offset 3000
mira-cli config buffer pg 'Ethernet0,Ethernet4|3' --profile lossless_hr
mira-cli show buffer information
mira-cli clear counters
# repeat the incast of task 1 (files t3_*), then on leaf1
mira-cli show priority-group watermark --json > /root/results/t3_small_pg.json
# fix with the formula, clear counters, repeat the incast (files t3_*b)
mira-cli config buffer profile set lossless_hr --xoff <bytes>
mira-cli show priority-group watermark --json > /root/results/t3_fixed_pg.json
```

Checks: PG 3 of `Ethernet0` or `Ethernet4` counted headroom overflow with `xoff 1600`; `xoff` is back at the
formula value (with the slack); the second run added no overflow. `mira-cli show priority-group watermark headroom`
shows how much of the headroom the burst used.

## Task 4: Head-of-line blocking

PFC pauses a whole priority on a port, not a flow. Make h3 a receiver that cannot drain: the debug command
`mira-dcb pfc storm` on h3 sends continuous PFC frames to the switch, like a NIC with a stuck receive queue. The
switch holds priority 3 toward h3, its buffer fills, and it pauses the senders of that priority. h1 sends an incast
flow to h3, so h1 is paused. At the same time h1 runs a **victim** flow to h4, also priority 3. The victim's path is
healthy, yet it shares h1's pause with the flow that caused it.

```sh
# 1. solo baseline: h4 server (-D 12, -p 18520), h1 client (-T 104), and while it runs on leaf1, 3 seconds apart:
mira-cli show queue counters Ethernet12 --json > /root/results/t4_s0.json
sleep 3; mira-cli show queue counters Ethernet12 --json > /root/results/t4_s1.json
# 2. h3: server -p 18515 (-D 30). h1: incast client to it (-D 30, -T 104). h4: victim server -p 18520 again (-D 12).
#    h3: stuck receiver
mira-dcb pfc storm dev eth1 prio 3 --duration 20
#    leaf1: wait until the XOFF counter of Ethernet0 priority 3 climbs (mira-cli show pfc counters), then on h1:
ib_write_bw -R -F -D 12 -T 104 -d $(mira-dev) --bind_source_ip=10.0.1.1 -p 18520 10.0.4.1 | tee /root/results/t4_victim.txt
#    leaf1, while the victim is blocked: the same pair of snapshots 3 seconds apart as t4_h0.json and t4_h1.json
```

Checks: the solo victim moved more than 1000 packets through `Ethernet12` queue 3 in 3 s; during the pause it moved
less than 10% of that, although `Ethernet12` was idle; the victim finished once the pause ended (PFC delays, it does
not drop). Think about what this means when one stuck receiver stalls unrelated flows, and how the PFC watchdog in M4
limits it.

## What's real vs modelled

- **Real:** the Linux RDMA stack on the hosts (rxe, `rdma_cm`, perftest) and its go-back-N reaction to loss; the PFC
  frame format and semantics on the wire (class-enable vector, quanta, XOFF/XON); DSCP-based classification.
- **Modelled:** the switch. The shared buffer, ingress priority-group accounting, dynamic thresholds, headroom, the
  pause timing and the egress scheduler run in a userspace data plane (AF_XDP) at a scaled rate (1 Gb/s sim stands
  for 400G real), with buffers and headroom scaled to keep the buffer time. The response time that headroom must
  cover belongs to this data plane, not to an ASIC, and the headroom includes an in-flight term (128 TX frames per port + 60 KB margin)
  for its ring and batch depth. Host PFC is an eBPF agent holding packets in a qdisc, not NIC hardware: a real NIC pauses
  in hardware and counts differently. The host qdisc paces at the simulated port speed with an 8000 B burst
  while PFC is on.
- **Not modelled:** per-NIC buffers, VLAN-tag (PCP) based PFC, link-level pause, and the sender's reaction to ECN
  (DCQCN comes in M5).
