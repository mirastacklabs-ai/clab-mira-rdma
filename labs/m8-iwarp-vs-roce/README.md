# M8: iWARP versus RoCEv2

Goal: run the same RDMA test over RoCEv2 and over iWARP, add random packet loss, and see why one collapses while the
other degrades gracefully. Then see what PFC does and does not fix, compare latency, and decide when each transport
fits.

```text
c1 (rxe eth1 10.0.1.1)  ---- Ethernet0  [leaf1]  Ethernet8  ---- (rxe eth1 10.0.3.1) c2
c1 (siw eth2 10.0.2.1)  ---- Ethernet4           Ethernet12 ---- (siw eth2 10.0.4.1) c2
                                        Ethernet16
                                            |
                                  (rxe eth1 10.0.5.1) c3
```

`c1` and `c2` are dual-NIC hosts. The first NIC (`eth1`) carries a soft-RoCE device (**rxe**: RoCEv2 over UDP/4791),
the second (`eth2`) a soft-iWARP device (**siw**: RDMA over a kernel TCP connection). Both go through the same
`leaf1`, on separate ports and subnets, so every test runs between the same two hosts and only the transport
changes. `c3` is a third RoCE host, the second sender of the incast in task 3. Open a shell on a node:

```sh
docker exec -it clab-mira-m8-iwarp-vs-roce-c1 bash   # also c2, c3, leaf1
```

Use `$(mira-dev eth1)` for the RoCE device and `$(mira-dev eth2)` for the iWARP device. Save results under
`/root/results/` on the node named in each task. Run `mira lab check` at any time and `mira lab hint` when stuck.
Run the two transports one after the other, never at the same time: both soft stacks use the same CPUs.

The checks compare runs with each other, within this lab run. Absolute rates depend on your CPU and architecture
(the simulated port is 1 Gb/s on Apple Silicon and 200 Mb/s on the emulated amd64 VM).

## Task 1: Baseline, the same test over both transports

Server on c2, client on c1, once over RoCE and once over iWARP. iWARP always needs the RDMA connection manager, so
keep `-R` for both:

```sh
# RoCE: c2, then c1
ib_write_bw -R -F -D 8 -d $(mira-dev eth1) --bind_source_ip=10.0.3.1
ib_write_bw -R -F -D 8 -d $(mira-dev eth1) --bind_source_ip=10.0.1.1 10.0.3.1 | tee /root/results/roce_0.txt
# iWARP: c2, then c1
ib_write_bw -R -F -D 8 -d $(mira-dev eth2) --bind_source_ip=10.0.4.1
ib_write_bw -R -F -D 8 -d $(mira-dev eth2) --bind_source_ip=10.0.2.1 10.0.4.1 | tee /root/results/iwarp_0.txt
```

Without loss, both fill their port. Note the `BW average` of each. Notice what you did not have to do for iWARP:
there is no GID or `-x` option to pick, because iWARP has no RoCE-style GID table: the address is the one of the
TCP connection. The same `ib_write_bw` binary, the same verbs, a different wire.

## Task 2: Loss sweep, go-back-N against TCP

Add random loss with `netem` on `eth1` and `eth2` of **both** c1 and c2. Each host drops that share of the packets it
sends, so data and acknowledgements are lost in both directions, on both transports equally (the same loss on the
same hosts, only the transport differs). Try 0.1% and then 1%, running both tests each time:

```sh
# c1 and c2
tc qdisc replace dev eth1 root netem loss 1%
tc qdisc replace dev eth2 root netem loss 1%
```

Repeat the tests of task 1, saving `roce_01.txt`/`iwarp_01.txt` (0.1%) and `roce_1.txt`/`iwarp_1.txt` (1%). Save the
evidence of the 1% run too: the rxe counters on c2 before and after the RoCE run, and the TCP retransmissions of c1
during the iWARP run (reset the history with `nstat -n` before each iWARP run):

```sh
# c2, before and after the RoCE run
rdma statistic show link $(mira-dev eth1)/1 > /root/results/stat_before.txt   # then stat_1.txt after
# c1, around each iWARP run
nstat -n
nstat -z TcpRetransSegs > /root/results/tcp_1.txt                           # tcp_0.txt for the 0% run
```

The checks require RoCE to fall far below its own baseline, iWARP to keep a good part of its own, and the ratio
iWARP / RoCE to grow by at least 1.5x from 0% to 1% loss. On c2, `out_of_seq_request` counts packets that arrived with a
gap before them and were dropped (go-back-N), and `rcvd_seq_err` and `completer_retry_err` on c1 count the
negative acknowledgements and timer retries. On the iWARP side the loss is invisible to RDMA: TCP repairs it. Its
retransmitted segments show in `TcpRetransSegs`.

Why such a difference? A classic RoCE receiver accepts packets only in order: after one loss it discards everything
until the sender notices (a NAK or a retry timer) and resends from the lost packet, so the pipe sits mostly empty
(see M1). TCP knows exactly which segments are missing (SACK), resends only those, detects loss quickly and shrinks
its window instead of stalling. Remove the loss when you are done:

```sh
# c1 and c2
tc qdisc del dev eth1 root; tc qdisc del dev eth2 root
```

## Task 3: PFC fixes congestion loss, not bit errors

First, loss from congestion. Send RoCE from c1 and c3 to c2 at the same time (2:1 incast, DSCP 26 so it uses
queue 3, 4 queue pairs each, two servers on c2). PFC is off, so queue 3 of the port toward c2 overflows:

```sh
# leaf1
mira-cli clear counters
# c2: two servers
ib_write_bw -R -F -D 8 -q 4 -d $(mira-dev eth1) --bind_source_ip=10.0.3.1 -p 18515
ib_write_bw -R -F -D 8 -q 4 -d $(mira-dev eth1) --bind_source_ip=10.0.3.1 -p 18516
# c1 and c3, started together (c1 uses -p 18515 and its own IP, c3 uses -p 18516)
ib_write_bw -R -F -D 8 -q 4 -T 104 -d $(mira-dev eth1) --bind_source_ip=10.0.1.1 -p 18515 10.0.3.1 | tee /root/results/inc_lossy_c1.txt
# leaf1, afterwards
mira-cli show queue counters Ethernet8 --json > /root/results/inc_lossy_queues.json
```

Then make priority 3 lossless as in M3 (PFC on the three ports toward the senders and the receiver, and on the three
hosts), clear the counters, repeat the incast and save `inc_pfc_queues.json` and
`mira-cli show pfc counters --json > /root/results/inc_pfc_pfc.json`. The queue now drops nothing, because the
switch pauses c1 and c3 before it overflows (XOFF on `Ethernet0` and `Ethernet16`).

Second, loss that is not congestion. Keep PFC on and send one flow c1 to c2 (`-T 104`), first clean and then with
`netem loss 3%` on `eth1` of c1 and c2. Save `pfc_clean.txt`, `pfc_loss.txt`, the switch queue counters of the lossy
run (`pfc_loss_queues.json`) and the rxe counters of c2 around each run (`stat_pre_loss.txt`,
`stat_post_loss.txt`):

```sh
# c1 and c2
tc qdisc replace dev eth1 root netem loss 3%
```

RoCE collapses again, although the queue toward c2 dropped nothing and PFC is on. PFC pauses a sender when a queue
fills; a packet corrupted or lost on the wire never reaches a queue, so there is nothing to pause. Real links lose
packets to bit errors, dirty optics, flaps and faulty cables; the receiver of a classic RoCE NIC still goes back N.

## Task 4: Latency

Remove the loss. Run `ib_write_lat` over both devices (`-R -F -n 3000`), RoCE first and then iWARP, and save the client
output as `lat_roce.txt` and `lat_iwarp.txt` on c1:

```sh
# c2
ib_write_lat -R -F -n 3000 -d $(mira-dev eth1) --bind_source_ip=10.0.3.1
# c1
ib_write_lat -R -F -n 3000 -d $(mira-dev eth1) --bind_source_ip=10.0.1.1 10.0.3.1 | tee /root/results/lat_roce.txt
# the same over eth2: 10.0.4.1 and 10.0.2.1, saved as lat_iwarp.txt
```

Read `t_typical` and the 99% percentile. The check only requires both soft stacks to land in the same order of
magnitude. Do not read the order of the two numbers as a property of RoCE versus iWARP: here both are software on a
shared CPU. The ordering you see comes from how each stack is implemented, not from the wire protocols.

## When each fits

| | RoCEv2 | iWARP |
|---|---|---|
| Transport | UDP/IP, reliability in the NIC | TCP/IP (with MPA/DDP framing), reliability in TCP |
| Loss tolerance | Poor on NICs without selective retransmission: wants a (nearly) lossless fabric | Good: TCP retransmits only what is lost |
| Network needs | PFC and ECN/DCQCN tuning, careful buffer design (M3, M5) | An ordinary routed network: no PFC, no special queues |
| Congestion control | DCQCN or similar, must be provisioned | TCP's own, per connection |
| Scale and latency | The usual choice for large AI-training fabrics; hardware RoCE NICs are the lowest-latency RDMA option | Per-connection TCP state to carry in the NIC; fewer vendors and less common in large all-to-all fabrics |
| Fits | Dedicated, engineered back-end fabrics, with the operations to keep them lossless | Lossy or shared networks, WAN or campus RDMA, teams that cannot run PFC |

Neither is "better": RoCEv2 trades loss tolerance for a thin, fast stack and needs the network to make up for it;
iWARP keeps the network simple and pays with a heavier NIC.

## What's real vs modelled

- **Real:** the Linux rxe RoCEv2 stack with its go-back-N retransmission and counters; the Linux siw iWARP stack on the
  kernel's real TCP, with SACK, fast retransmit and congestion control; the `netem` loss.
- **Modelled, not real hardware:** the switch (its PFC and queue behaviour come from the mira-switch data plane of M3, a
  userspace model at a scaled rate); both devices are software. siw is a kernel iWARP implementation on top of the
  regular TCP stack, not an offload NIC, so it has no TCP offload engine and shares the CPU with the application; rxe
  is a software RoCEv2. Absolute rates and latencies (and even the order of the two latencies) are CPU-bound and
  differ between machines. Round trips and the bandwidth-delay product also differ from a real fabric: software
  hosts and a userspace switch in a VM give tens to hundreds of microseconds per round trip on far slower links, so
  only the shape of the RoCE-versus-iWARP contrast under loss transfers, not its size.
- **A caveat on RoCE:** rxe recovers from loss by go-back-N, which is how classic RoCE NICs behave without selective
  repeat. Modern RoCE NICs add selective retransmission and faster loss recovery, so they fall off far less than rxe
  under random loss. The lesson (RoCE wants a nearly lossless network, and PFC alone cannot protect it from errors on
  the wire) holds, but the size of the collapse here is rxe's, not that of every RoCE NIC.
- **Not modelled:** an iWARP NIC with TCP offload, congestion-aware RoCE variants, and real bit-error behaviour:
  `netem` drops packets at random, which is how errors are modelled here.
