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
DSCP 26 (`-T 104`) and see what loss does:

```sh
# leaf1
mira-cli clear counters
# h3: two servers
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18515
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18516
# h1 and h2, started together
ib_write_bw -R -F -D 8 -T 104 -d $(mira-dev) --bind_source_ip=10.0.1.1 -p 18515 10.0.3.1 | tee /root/results/t1_h1.txt
ib_write_bw -R -F -D 8 -T 104 -d $(mira-dev) --bind_source_ip=10.0.2.1 -p 18516 10.0.3.1 | tee /root/results/t1_h2.txt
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
that: `xoff = 2 x MTU + (cable delay + response time) x port rate`. Here that is `3000 B + 51 us x rate`
(6375 B extra at 1000 Mb/s, 1275 B at 200 Mb/s). Too little headroom and the "lossless" priority drops again,
counted as `headroom_overflow`.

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
formula value; the second run added no overflow. `mira-cli show priority-group watermark headroom` shows how much
of the headroom the burst used.

## Task 4: Head-of-line blocking

PFC pauses a whole priority on a port, not a flow. Let h1, h2 and h4 send an incast to h3 (3 to 1, so each gets a
third of the port). At the same time h1 runs a **victim** flow to h4, also priority 3. The victim's path is not
congested at all, yet it shares h1's pauses with the incast flow.

```sh
# 1. solo baseline (h4 server, h1 client, priority 3)
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.4.1 -p 18520                                    # h4
ib_write_bw -R -F -D 8 -T 104 -d $(mira-dev) --bind_source_ip=10.0.1.1 -p 18520 10.0.4.1 | tee /root/results/t4_solo.txt   # h1
# 2. h3: servers -p 18515, 18516, 18517 (-D 12). h4: victim server -p 18520 (-D 8) and incast client -p 18517.
#    h1 and h2 start incast clients (-D 12, -T 104), then 3 seconds later on h1:
ib_write_bw -R -F -D 8 -T 104 -d $(mira-dev) --bind_source_ip=10.0.1.1 -p 18520 10.0.4.1 | tee /root/results/t4_victim.txt
```

Check: the victim reaches under 50% of its solo bandwidth. Without head-of-line blocking it could use what the
incast leaves free on h1's uplink: about two thirds of the solo rate. PFC takes it down to about a third. Think about
what this means when one slow receiver stalls unrelated flows. Compare `mira-cli show pfc counters` and
`mira-cli show priority-group watermark` on leaf1 during the run.

## What's real vs modelled

- **Real:** the Linux RDMA stack on the hosts (rxe, `rdma_cm`, perftest) and its go-back-N reaction to loss; the PFC
  frame format and semantics on the wire (class-enable vector, quanta, XOFF/XON); DSCP-based classification.
- **Modelled:** the switch. The shared buffer, ingress priority-group accounting, dynamic thresholds, headroom, the
  pause timing and the egress scheduler run in a userspace data plane (AF_XDP) at a scaled rate (1 Gb/s sim stands
  for 400G real), with buffers and headroom scaled to keep the buffer time. The response time that headroom must
  cover belongs to this data plane, not to an ASIC. Host PFC is an eBPF agent holding packets in a qdisc, not NIC
  hardware: a real NIC pauses in hardware and counts differently.
- **Not modelled:** per-NIC buffers, VLAN-tag (PCP) based PFC, link-level pause, and the sender's reaction to ECN
  (DCQCN comes in M5).
