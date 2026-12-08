# Teacher notes: M1 RoCEv2 on a lossy fabric

## Learning goals

- Show that RoCEv2 is routable: plain UDP/4791 over IP, forwarded by an ordinary router.
- Measure what a few percent of loss does to RoCE (as rxe implements it) and explain the collapse with go-back-N.
- Read the RDMA error counters on both ends and say which side counts what.
- Contrast RoCE with TCP under the same loss (SACK, fast loss detection, congestion window) and say why TCP degrades instead of collapsing.
- See that real fabrics lose packets through queue overflow under incast, which is the problem PFC (M3) and ECN/DCQCN (M5) solve.

## Concepts by task

- **t1 Route between the subnets.** Each host is on its own /24 behind r1. Routing is symmetric work: a ping needs a forward *and* a return path. r1 is directly connected to all three subnets and forwards IPv4; it has no RDMA device.
- **t2 Baseline.** RoCEv2 crosses r1 as UDP datagrams. The router never needs to know it is RDMA. In `-D` (duration) mode `BW average` is the number that counts. Absolute numbers depend on the CPU, so only ratios between runs mean anything.
- **t3 Loss and go-back-N.** RC transport delivers in order by PSN. When a packet is lost, the responder sees a gap (`out_of_seq_request`), sends a NAK and drops everything after the gap. The requester learns of the loss through that NAK (`rcvd_seq_err`) or a retry timeout (`completer_retry_err`) and resends from the missing PSN; packets the responder already had come back as `duplicate_request`. Each loss idles the pipe for a round trip and wastes everything in flight, so 3% packet loss costs one to two orders of magnitude in bandwidth. The perftest run may even abort on exhausted retries.
- **t4 TCP under the same loss.** TCP has SACK (it resends only the missing segments), detects loss in about one round trip, and shrinks its congestion window (Linux's default CUBIC backs off to about 0.7x) instead of restarting the stream. It loses some throughput and keeps going. Classic RoCE NICs were built for a network that (nearly) never drops packets.
- **t5 Tail drops from congestion (stretch).** Random loss is artificial. Real loss comes from a full egress queue when several senders converge on one port (incast, the pattern of AI collectives). A small rate-limited queue on r1 stands in for a switch port buffer. Two RoCE senders overflow it, both go back N repeatedly, and both crawl.

## Checks

### t1-h1-h2

**Proves:** h1 and h2 have working forward and return routes through r1.

**Counter:** `ip route` on both hosts, and ICMP replies.

**Ask:** "Your echo request can reach h2. What does h2 need so the reply can come back?"

**Misconceptions:** "One route on the sender is enough." The reply needs a route on h2 too. Adding routes on r1 is not needed either, because it is directly connected to every subnet.

### t1-h3-h2

**Proves:** h3 reaches h2 through r1, which t5 depends on.

**Counter:** `ip route` on h3 and h2, and ICMP replies.

**Ask:** "Could you pick a single prefix on each host that covers every other lab subnet?"

**Misconceptions:** Adding a route for 10.0.2.0/24 on h3 only, then wondering why h2 cannot answer. h2's return route must cover 10.0.3.0/24 too.

### t2-baseline

**Proves:** RDMA WRITE runs across a routed hop, and there is a clean reference for t3.

**Counter:** `BW average` in the client output (`baseline.txt` on h1).

**Ask:** "What does the router see when it forwards one of these packets, and what does it not need to understand?"

**Misconceptions:** "RDMA needs a special network to cross a router." RoCEv2 is IP/UDP; only RoCE v1 (raw Ethernet) is limited to one L2 domain. Another trap is taking the number as an RDMA benchmark: it measures the CPU.

### t3-ratio

**Proves:** with 3% random loss toward h2, RDMA bandwidth fell below 50% of the baseline. A run that aborts on retry errors counts as 0.

**Counter:** `BW average` of `lossy.txt` versus `baseline.txt` on h1. An aborted run shows a completion error or retry message instead.

**Ask:** "Only 3 packets in 100 were lost. Why might the bandwidth fall by far more than 3%?"

**Misconceptions:** "Loss costs bandwidth in proportion." With go-back-N each loss throws away the whole window behind it and idles the connection for a NAK or timeout. Putting netem on the wrong interface (toward h1) also loses mainly ACKs, which looks different.

### t3-counter

**Proves:** the receiver (h2) saw packets after a sequence gap: go-back-N evidence from the RDMA stack itself.

**Counter:** `out_of_seq_request` in `rdma statistic show link` on h2. On h1: `rcvd_seq_err`, `completer_retry_err`. On h2: `duplicate_request`.

**Ask:** "Which counter would move on the receiver, and which on the sender, if the sender had to resend packets the receiver already had?"

**Misconceptions:** Looking for loss counters on the sender only. Sender and receiver count different halves of the story. Note also that these counters are cumulative since the device came up, not per run.

### t4-tcp-lossy

**Proves:** TCP produced a result under the same 3% loss.

**Counter:** the sender line of iperf3 (`tcp_lossy.txt` on h1), in Mbit/s. The `Retr` column shows the retransmissions.

**Ask:** "TCP retransmitted many segments and still kept a good share of its rate. What does it know about a loss that go-back-N does not use?"

**Misconceptions:** "TCP is better than RDMA." TCP tolerates loss better. RDMA's advantages (kernel bypass, zero copy, low CPU) assume a fabric that does not drop, which is why the next modules build one.

### t4-tcp-clean

**Proves:** a TCP reference with the loss removed, so the learner can compare TCP's drop with RoCE's.

**Counter:** the sender line of iperf3 (`tcp_clean.txt` on h1).

**Ask:** "Put the four numbers side by side: RoCE clean, RoCE lossy, TCP clean, TCP lossy. What fraction did each keep?"

**Misconceptions:** Leaving netem in place for the clean run (it must be removed first). Comparing RoCE and TCP absolute rates, which here only reflect CPU cost.

### t5-drops

**Proves:** the rate-limited queue on r1 overflowed under the 2:1 incast and tail-dropped packets.

**Counter:** `dropped` in `tc -s qdisc show dev eth2` on r1 (`r1_qdisc.txt`).

**Ask:** "Nobody configured a loss rate this time. Where did the drops come from?"

**Misconceptions:** "Congestion loss is rare in data centers." Incast is the normal pattern of collective operations. Also: forgetting to *replace* the netem qdisc, which leaves two sources of loss mixed together.

### t5-incast-h1

**Proves:** h1's incast flow ran (or was starved to a retry abort) while sharing the queue with h3.

**Counter:** the result row or the error line of `incast_h1.txt` on h1.

**Ask:** "Two flows share 200 Mbit/s. Did each get about 100? If not, what took the rest?"

**Misconceptions:** "An aborted run means the lab failed." Starvation to a retry abort is a valid outcome here: it is the collapse the module is about.

### t5-incast-h3

**Proves:** h3's flow ran at the same time against the second server on h2.

**Counter:** the result row or the error line of `incast_h3.txt` on h3.

**Ask:** "If you ran only one of the two flows through the same queue, would you expect drops? Why or why not?"

**Misconceptions:** Running the two clients one after the other: that is not incast, and the queue may never overflow. Both servers on h2 must use different ports.

## Sim pitfalls

- **Real:** the rxe RoCEv2 stack, including go-back-N and its counters; kernel IP routing on r1; netem and tbf doing the dropping.
- **Modelled:** link speed and packet processing are CPU-bound software. Absolute rates, and how hard a given loss rate hits, differ between arm64 and the emulated amd64 VM. That is why checks use ratios.
- A Linux `tbf` queue stands in for a switch port buffer. Real ASICs have shared buffers, many queues per port and different drop behaviour. netem loss is uniformly random, while real congestion loss comes in bursts.
- **"RoCE collapses" means RoCE as rxe implements it.** Some modern RDMA NICs add selective repeat or other loss recovery, so do not claim every RoCE NIC behaves exactly like this. The classic RoCE design, and the reason for lossless fabrics, is what this lab shows.
- **RTT and bandwidth-delay product differ from a real fabric.** Software hops in a VM give round trips of tens to hundreds of microseconds (P4 calibration measured about 35 us on arm64 and 257 us on amd64 through one switch hop, against about 8 us on a real fabric), on links hundreds of times slower. Loss recovery for both TCP and go-back-N depends on RTT and the data in flight, so only the shape of the RoCE-versus-TCP contrast transfers, not its magnitude.
- **Not modelled:** PFC, ECN and DCQCN. Nothing here prevents the loss.

## If stuck

- **Ping fails.** Ask the learner to trace one packet both ways and name, at each hop, which route table entry is used. The wrong model is usually "routing is one-way configuration".
- **t3-ratio does not drop below 50%.** Check where the netem qdisc sits (`tc qdisc show` on r1): it must be on the interface toward the receiver of the data. Also check that the lossy run actually happened after adding it and was saved to the right file. Then compare the error counters with the baseline.
- **t3-counter is 0.** Ask which host is the responder. The counter lives on the data receiver, and loss must have hit the data direction.
- **iperf3 refuses.** The server's `-1` makes it serve one test and exit. It must be restarted for the second run.
- **t5 has no drops.** The two flows must overlap in time and go through the rate-limited queue; check that the qdisc is a tbf (not netem) and that each client targets its own server port.
- If the learner wants to see it done, offer to demonstrate the one task, say first what will change on r1 or the hosts, and remind them that it is recorded as assisted.
