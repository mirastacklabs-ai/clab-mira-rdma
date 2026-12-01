# M2: Traffic classes, ETS and ECN marking

Goal: classify RoCE traffic on a switch, share a congested port between two traffic classes with a scheduler,
and see the switch mark packets with ECN before its queue overflows. This is the toolbox PFC (M3) and DCQCN (M5)
build on.

```text
h1 10.0.1.1 ---- eth1 [leaf1] eth3 ---- 10.0.3.1 h3
h2 10.0.2.1 ---- eth2    (mira-switch)
```

`leaf1` is a `mira-switch`: a userspace data plane that forwards at a scaled-down rate (default 1 Gb/s sim on
arm64, 200 Mb/s on the amd64 VM). It is `.254` on every subnet. The hosts have addresses and routes already.
Switch ports have SONiC-style names: `eth1` = `Ethernet0` (h1), `eth2` = `Ethernet4` (h2), `eth3` = `Ethernet8`
(h3). Everything in this lab congests the port toward h3, **Ethernet8**.

```sh
docker exec -it clab-mira-m2-traffic-classes-leaf1 bash   # also h1, h2, h3
```

Run `mira lab check` at any time and `mira lab hint` when stuck. Absolute rates depend on your machine, so the
checks compare queues with each other. Save results under `/root/results/` on the node named in each task.
Use `$(mira-dev)` for a host's own RDMA device. Quote queue targets such as `'Ethernet8|3'` in the shell.

## Task 1: Inspect the switch defaults

On leaf1:

```sh
mira-cli show qos map dscp-tc
mira-cli show scheduler
mira-cli show queue counters Ethernet8
```

Which queue does DSCP 26 land in? DSCP 0? How are the queues scheduled by default (type and weight)? No check.

## Task 2: Mark RoCE traffic with DSCP 26

The switch picks the queue from the DSCP field of the IPv4 header. RoCE traffic is not marked unless the sender
does it. With `rdma_cm` perftest takes the ToS byte with `-T` (`--tos`): DSCP is the upper six bits, so DSCP 26
is ToS 26 << 2 = 104. Run h1 to h3 and capture queue counters of the port toward h3:

```sh
# leaf1
mira-cli clear counters
# h3
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.3.1
# h1
ib_write_bw -R -F -D 8 -T 104 -d $(mira-dev) --bind_source_ip=10.0.1.1 10.0.3.1 | tee /root/results/t2_roce.txt
# leaf1
mira-cli show queue counters Ethernet8
mira-cli show queue counters Ethernet8 --json > /root/results/t2_queues.json
```

Checks (on leaf1): queue 3 carried the packets, and queue 0 almost nothing.

## Task 3: Share the port 70/30 with ETS

Now two classes compete for Ethernet8: RoCE from h1 (DSCP 26, queue 3) and plain TCP from h2 (DSCP 0, queue 0).
Both queues use deficit round robin (DWRR). Give queue 3 weight 70 and queue 0 weight 30:

```sh
# leaf1
mira-cli config scheduler 'Ethernet8|3' --type DWRR --weight 70
mira-cli config scheduler 'Ethernet8|0' --type DWRR --weight 30
mira-cli show scheduler
mira-cli clear counters
# h3
ib_write_bw -R -F -D 10 -d $(mira-dev) --bind_source_ip=10.0.3.1
iperf3 -s -1
# h1 and h2, started together
ib_write_bw -R -F -D 10 -T 104 -d $(mira-dev) --bind_source_ip=10.0.1.1 10.0.3.1 | tee /root/results/t3_roce.txt   # h1
iperf3 -c 10.0.3.1 -t 10 -f m | tee /root/results/t3_tcp.txt                                                  # h2
# leaf1, after both finish
mira-cli show queue counters Ethernet8
mira-cli show queue counters Ethernet8 --json > /root/results/t3_queues.json
```

The scheduler only enforces the split while both queues have a backlog, so both flows must overlap. The check
computes queue 3's share of the bytes sent on Ethernet8 and accepts 60 to 80%.

## Task 4: ECN preview

A switch can signal congestion instead of dropping. Attach a WRED/ECN profile to queue 3: above `min` bytes of
queue depth it marks ECN-capable packets with probability rising to `prob` percent at `max`. Then send an incast,
h1 and h2 to h3, both with DSCP 26. The packets must also be ECN-capable (ECT(0)), so use ToS 106 (DSCP 26 plus
ECN bits `10`) instead of 104:

```sh
# leaf1
mira-cli config wred ROCE --min 20000 --max 100000 --prob 20 --ecn on --wred off
mira-cli config queue 'Ethernet8|3' --wred-profile ROCE
mira-cli show wred
mira-cli clear counters
# h3: two servers
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18515
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18516
# h1 and h2, started together
ib_write_bw -R -F -D 8 -T 106 -d $(mira-dev) --bind_source_ip=10.0.1.1 -p 18515 10.0.3.1 | tee /root/results/t4_h1.txt
ib_write_bw -R -F -D 8 -T 106 -d $(mira-dev) --bind_source_ip=10.0.2.1 -p 18516 10.0.3.1 | tee /root/results/t4_h2.txt
# leaf1
mira-cli show queue counters Ethernet8
mira-cli show queue counters Ethernet8 --json > /root/results/t4_queues.json
```

Check: the ECN-marked counter of queue 3 is above 0. Note that the senders do **not** slow down: the Linux
software RoCE stack (rxe) ignores the marks, so the queue still fills. Reacting to marks is DCQCN, which arrives in
M5. Here you only see the switch half of the loop.

## What's real vs modelled

- **Real:** the Linux RDMA stack on the hosts (rxe, `rdma_cm`, perftest), DSCP/ECN marking of the packets, and
  kernel IP routing and ARP on the switch's control plane.
- **Modelled:** the switch. Queues, the DWRR scheduler and ECN marking run in a userspace data plane (AF_XDP) at a
  scaled rate (1 Gb/s sim stands for 400G real; 200 Mb/s on the amd64 VM), with queue thresholds in scaled bytes.
  Absolute rates and queue sizes are not those of a real ASIC.
- **Not modelled:** PFC, a shared packet buffer, and the sender's reaction to ECN (CNP and rate reduction). rxe on
  the 7.3.6 lab kernel does not react to CE marks.
