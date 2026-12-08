# M1 solution

## Task 1: Routes

```sh
# h1
ip route add 10.0.0.0/16 via 10.0.1.254
# h2
ip route add 10.0.0.0/16 via 10.0.2.254
# h3
ip route add 10.0.0.0/16 via 10.0.3.254
```

`r1` is directly connected to all three /24s and has IP forwarding on, so no routes are needed there.

## Task 2: Baseline

```sh
# h2
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.2.1
# h1
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.1.1 10.0.2.1 | tee /root/results/baseline.txt
```

RoCEv2 crosses `r1` as ordinary UDP/4791 packets. In `-D` mode the peak column shows 0.00 and `BW average` is the
number to use. On Apple Silicon this is typically above 1 GiB/s per second of the run. On emulated amd64 expect
a much smaller figure, which is why the checks use ratios.

## Task 3: Loss and go-back-N

```sh
# r1
tc qdisc add dev eth2 root netem loss 3%
# rerun task 2, saving to /root/results/lossy.txt
```

With 3% loss, bandwidth drops by one to two orders of magnitude. The counters tell the story:

| Counter | Where | Meaning |
|---|---|---|
| `out_of_seq_request` | h2 (responder) | a packet arrived with a gap before it, so it was dropped |
| `rcvd_seq_err` | h1 (requester) | the sender got a NAK for a sequence error |
| `completer_retry_err` | h1 | the retry timer fired and the sender resent |
| `duplicate_request` | h2 | the resent packets that h2 had already seen |

The error counters are zero in the baseline, so the check on `out_of_seq_request` proves the loss was seen by
RDMA. After a loss the responder drops all later packets of the message until the requester resends from the missing
PSN. This is go-back-N. The drop in throughput is much bigger than the 3% of packets lost because each loss idles
the connection for a NAK or timer round trip and wastes everything in flight.

## Task 4: TCP

```sh
# h2
iperf3 -s -1
# h1 (loss active)
iperf3 -c 10.0.2.1 -t 8 -f m | tee /root/results/tcp_lossy.txt
# r1
tc qdisc del dev eth2 root
# h2, h1
iperf3 -s -1
iperf3 -c 10.0.2.1 -t 8 -f m | tee /root/results/tcp_clean.txt
```

TCP's `Retr` column shows many retransmissions, yet the connection keeps flowing at a good fraction of its clean
rate: SACK tells the sender exactly which segments are missing, loss is detected in about one round trip, and the congestion window shrinks instead of the connection restarting from the lost packet. The exact
numbers depend on your CPU and architecture. TCP degrades but keeps flowing, while RoCE (as rxe implements it)
collapses. The lab's round trips (tens to hundreds of microseconds through software hops in a VM) and its slow links
give a different bandwidth-delay product from a real fabric, so the shape of the contrast holds, not its size.

## Task 5: Tail drops

```sh
# r1
tc qdisc replace dev eth2 root tbf rate 200mbit burst 32kb limit 64kb
# h2
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.2.1 -p 18515
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.2.1 -p 18516
# h1 and h3 at the same time
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.1.1 -p 18515 10.0.2.1 | tee /root/results/incast_h1.txt
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18516 10.0.2.1 | tee /root/results/incast_h3.txt
# r1
tc -s qdisc show dev eth2 > /root/results/r1_qdisc.txt
```

`tbf` limits the egress rate toward h2 to 200 Mbit/s with a 64 KB queue. Two senders offering far more than that
overflow the queue, and `tc -s` reports the overflow as `dropped`. Each drop makes one flow go back, so both flows
get a small fraction of even the 200 Mbit/s they could share. This is incast: many senders to one receiver. It is
the traffic pattern of AI training, and the reason a lossy fabric is unusable for RoCE. PFC (M3) stops senders
before the queue overflows. ECN and DCQCN (M5) slow them down before it fills.

## Apply it all

`mira lab solution --apply` runs these steps for you.
