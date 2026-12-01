# M1: RoCEv2 on a lossy fabric

Goal: run RoCEv2 across a routed hop, then break the network and measure what packet loss does to RDMA compared
with TCP. This is the problem that PFC and ECN/DCQCN exist to solve.

```text
h1 10.0.1.1 ---- eth1 [r1] eth2 ---- 10.0.2.1 h2
                      eth3
                       |
                 10.0.3.1 h3
```

Every host sits on its own /24 behind the Linux router `r1`, which is `.254` on each subnet (`10.0.N.254`). The
hosts are addressed, but have **no routes**. `r1` forwards IPv4 and has no RDMA device. Open a shell on the nodes
you need:

```sh
docker exec -it clab-mira-m1-lossy-roce-h1 bash   # also h2, h3, r1
```

Run `mira lab check` at any time and `mira lab hint` when stuck. Save results under `/root/results/` on the node
named in each task. Use `$(mira-dev)` for the node's own RDMA device.

## Task 1: Route between the subnets

Add a route on every host to the other subnets via its own gateway, for example on h1:
`ip route add 10.0.0.0/16 via 10.0.1.254`. Check with `ping`. The checks need h1 to ping h2 and h3 to ping h2,
so h2 needs the return route as well.

## Task 2: Baseline bandwidth across the router

RoCEv2 is plain UDP/4791 over IP, so the router forwards it like any other traffic. `-D 8` runs the test for 8
seconds. Server on h2, client on h1:

```sh
# h2
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.2.1
# h1
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.1.1 10.0.2.1 | tee /root/results/baseline.txt
```

Result file: `/root/results/baseline.txt` on h1. Note the `BW average` figure. Absolute numbers depend on your CPU and
architecture, so the checks compare runs with each other, never with fixed numbers.

## Task 3: Add random loss and watch go-back-N

Drop 3% of packets on the router interface that faces h2 and run the same test again:

```sh
# r1
tc qdisc add dev eth2 root netem loss 3%
# h2 server, h1 client as in task 2, saving to:
tee /root/results/lossy.txt
```

The check requires the lossy bandwidth to be below 50% of the baseline (it is typically far lower). If perftest gives up with retry errors, that counts as a collapse too. Then look at the
counters on both ends:

```sh
rdma statistic show link $(mira-dev)/1
```

Expect `out_of_seq_request` on h2 (the receiver saw a gap) and `rcvd_seq_err`, `completer_retry_err` and
`duplicate_request` moving as well. These are the signs of **go-back-N** recovery.

Why is the damage so large? The receiver of a classic RoCE connection (and rxe, which follows that model) only accepts packets in order. After one lost
packet it discards everything that follows until the sender notices and retransmits, starting from the lost packet.
The sender learns about the loss from a NAK or a retry timer, so the pipe sits mostly empty. Classic RoCE NICs are built
assuming a network that (nearly) never drops packets.

## Task 4: Contrast with TCP under the same loss

With the 3% loss still in place, run an `iperf3` TCP test from h1 to h2, then remove the loss and repeat:

```sh
# h2
iperf3 -s -1
# h1, with loss active
iperf3 -c 10.0.2.1 -t 8 -f m | tee /root/results/tcp_lossy.txt
# r1: remove the loss
tc qdisc del dev eth2 root
# h2 and h1 again, now clean
iperf3 -s -1
iperf3 -c 10.0.2.1 -t 8 -f m | tee /root/results/tcp_clean.txt
```

Compare the two. TCP loses some bandwidth but keeps going. It retransmits only the lost segments (selective
acknowledgements, SACK), detects loss within about a round trip, and shrinks its congestion window instead of
stalling. Classic RoCE, as implemented by rxe, has none of that: it resends from the first lost packet and has no TCP-style congestion window. The
checks only require both results to exist.

## Task 5 (stretch): Tail drops from a congested queue

Random loss is artificial. Real fabrics lose packets because a queue overflows. Replace netem by a small
rate-limited queue on the port toward h2, then send from h1 and h3 to h2 at the same time (2:1 incast):

```sh
# r1
tc qdisc replace dev eth2 root tbf rate 200mbit burst 32kb limit 64kb
# h2: two servers on different ports
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.2.1 -p 18515
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.2.1 -p 18516
# h1 and h3, started together (-p 18515 from h1, -p 18516 from h3), saving
tee /root/results/incast_h1.txt   # on h1
tee /root/results/incast_h3.txt   # on h3
# r1, afterwards
tc -s qdisc show dev eth2 > /root/results/r1_qdisc.txt
```

The check needs `dropped` above 0 in `r1_qdisc.txt` and both incast results. Both flows crawl: the queue overflows
and every drop triggers go-back-N.

This is the whole motivation for the next modules: **congestion loss is what PFC (M3) removes** by pausing the
sender before the queue overflows, **and what ECN with DCQCN (M5) avoids** by slowing senders down early.

## What's real vs modelled

- **Real:** the rxe RoCEv2 stack including go-back-N retransmission and its counters, kernel IP routing on `r1`,
  and the Linux `netem` and `tbf` queueing disciplines doing the dropping.
- **Modelled:** link speed and CPU-bound packet processing (rxe is software, so absolute rates and the effect of
  loss differ between machines). A Linux `tbf` queue stands in for the buffer of a switch port: real switch ASICs
  have shared buffers, many queues and different drop behaviour. `netem` loss is random, which is not how real
  congestion looks.
- **Not modelled:** PFC, ECN and DCQCN. Nothing here prevents the loss. That comes in later modules.
