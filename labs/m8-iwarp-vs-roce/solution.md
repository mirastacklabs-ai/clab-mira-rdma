# M8 solution

Use `$(mira-dev eth1)` for the RoCE device and `$(mira-dev eth2)` for the iWARP device on c1 and c2.

## Task 1: Baseline

```sh
# c2
ib_write_bw -R -F -D 8 -d $(mira-dev eth1) --bind_source_ip=10.0.3.1
# c1
ib_write_bw -R -F -D 8 -d $(mira-dev eth1) --bind_source_ip=10.0.1.1 10.0.3.1 | tee /root/results/roce_0.txt
# c2, c1 again over iWARP (siw)
ib_write_bw -R -F -D 8 -d $(mira-dev eth2) --bind_source_ip=10.0.4.1
ib_write_bw -R -F -D 8 -d $(mira-dev eth2) --bind_source_ip=10.0.2.1 10.0.4.1 | tee /root/results/iwarp_0.txt
```

On Apple Silicon (1 Gb/s port) both reach about 100 to 110 MiB/s; on the emulated amd64 VM (200 Mb/s port) about 15
to 20 MiB/s. The ratio iWARP / RoCE is close to 1 in both cases (measured 0.9 and 0.8). Run `nstat -n` on c1 before
the iWARP run, and save `nstat -az TcpRetransSegs > /root/results/tcp_0.txt` after it: that is the 0% reference for the
retransmission check.

## Task 2: Loss sweep

```sh
# c1 and c2
tc qdisc replace dev eth1 root netem loss 0.1%; tc qdisc replace dev eth2 root netem loss 0.1%
# repeat both tests: roce_01.txt, iwarp_01.txt
tc qdisc replace dev eth1 root netem loss 1%; tc qdisc replace dev eth2 root netem loss 1%
# c2: rdma statistic show link $(mira-dev eth1)/1 > /root/results/stat_before.txt
# repeat the RoCE test: roce_1.txt
# c2: rdma statistic show link $(mira-dev eth1)/1 > /root/results/stat_1.txt
# c1: nstat -n; repeat the iWARP test: iwarp_1.txt; nstat -az TcpRetransSegs > /root/results/tcp_1.txt
tc qdisc del dev eth1 root; tc qdisc del dev eth2 root
```

Measured on both architectures (one run, MiB/s; your numbers will differ, the shape will not):

| Loss | arm64 RoCE | arm64 iWARP | amd64 RoCE | amd64 iWARP |
|---|---|---|---|---|
| 0% | 110.7 | 102.1 | 20.0 | 15.8 |
| 0.1% | 75.7 | 110.8 | 18.6 | 16.8 |
| 1% | 5.1 | 104.0 | 3.5 | 10.7 |
| 3% | 0.7 | 39.5 | 0.6 | 2.6 |

RoCE keeps only a few percent of its bandwidth at 1% loss (arm64) or under a fifth (amd64), and the counters show why:
`out_of_seq_request` on c2 and `rcvd_seq_err` and `completer_retry_err` on c1 climb. iWARP keeps most of its
bandwidth at 1%, and `TcpRetransSegs` jumps from a few segments to hundreds or thousands: TCP repaired the loss, RDMA
never saw it.

## Task 3: PFC

Incast without PFC, then with PFC:

```sh
# leaf1
mira-cli clear counters
# c2: two servers on -p 18515 and -p 18516, with -q 4; c1 and c3 clients with -q 4 -T 104, started together
# leaf1
mira-cli show queue counters Ethernet8 --json > /root/results/inc_lossy_queues.json
# PFC on
for p in Ethernet0 Ethernet8 Ethernet16; do mira-cli config interface pfc priority $p 3 on; done
# c1, c2, c3
mira-dcb pfc set dev eth1 prio-pfc 3:on && mira-dcb app add dev eth1 dscp-prio 26:3
# repeat the incast: queue counters to inc_pfc_queues.json, pfc counters to inc_pfc_pfc.json
```

Without PFC queue 3 tail-drops (tens of thousands of packets on both architectures); with PFC the drops are 0 and
`pfc_tx_xoff` counts on the sender ports `Ethernet0` and `Ethernet16`.

Then, with PFC still on, a single flow c1 to c2 (`-T 104`), clean and with 3% loss:

```sh
# c1 and c2
tc qdisc replace dev eth1 root netem loss 3%
# leaf1: mira-cli clear counters before; after: mira-cli show queue counters Ethernet8 --json > /root/results/pfc_loss_queues.json
# c2: rdma statistic show link $(mira-dev eth1)/1 before and after (stat_pre_loss.txt, stat_post_loss.txt)
```

RoCE falls to a few percent of its clean PFC-on bandwidth while the switch queue shows zero drops and c2 counts
`out_of_seq_request` again. The loss happened on the wire, before any queue: PFC cannot help. Only congestion loss is
something the network can avoid by pausing senders.

## Task 4: Latency

```sh
# c2, then c1 (RoCE)
ib_write_lat -R -F -n 3000 -d $(mira-dev eth1) --bind_source_ip=10.0.3.1
ib_write_lat -R -F -n 3000 -d $(mira-dev eth1) --bind_source_ip=10.0.1.1 10.0.3.1 | tee /root/results/lat_roce.txt
# c2, then c1 (iWARP)
ib_write_lat -R -F -n 3000 -d $(mira-dev eth2) --bind_source_ip=10.0.4.1
ib_write_lat -R -F -n 3000 -d $(mira-dev eth2) --bind_source_ip=10.0.2.1 10.0.4.1 | tee /root/results/lat_iwarp.txt
```

Measured `t_typical`: about 12 us (rxe) and 4 us (siw) on arm64; about 100 us and 65 us on amd64 (emulated). Both are
software paths on one CPU, and here siw is the faster of the two. That is a property of these two Linux
implementations (two different software code paths on one CPU), not of the protocols:
real RoCE NICs are the lowest-latency RDMA option. Read it as a reminder that latency in this lab is CPU-bound.

## Apply it all

`mira lab solution --apply` runs these steps for you.
