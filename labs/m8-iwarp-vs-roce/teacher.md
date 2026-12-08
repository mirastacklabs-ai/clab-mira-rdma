# Teacher notes: M8 iWARP versus RoCEv2 under loss

## Learning goals

- Contrast the two Ethernet RDMA transports: RoCEv2 (IB transport over UDP/IP, reliability in the RDMA stack) and iWARP (RDMA over TCP with MPA/DDP framing, reliability in TCP).
- Measure how each responds to random loss and explain the difference: go-back-N versus SACK, fast retransmit and a congestion window.
- Separate congestion loss, which PFC can prevent, from loss on the wire, which no pause can prevent.
- Read loss evidence on each transport: rxe counters for RoCE, TCP retransmissions for iWARP.
- Judge when each transport fits, without claiming one is "better".

## Concepts by task

- **t1 Baseline.** The same `ib_write_bw` and the same verbs, but a different wire. iWARP always uses the RDMA connection manager, and its "address" is simply the TCP connection: no RoCE GID table, no GID index. Without loss both fill their port, which proves the comparison is fair before loss is added.
- **t2 Loss sweep.** netem drops a share of packets on both hosts, both NICs, both directions. RoCE (rxe) accepts packets only in order and goes back N after each loss, so 1% loss costs most of the bandwidth. iWARP's TCP repairs loss below RDMA: SACK names the missing segments, fast retransmit resends them in about a round trip, and the window shrinks instead of the flow stalling. RDMA on top never sees the loss. The evidence lives in different places: rxe error counters for RoCE, `TcpRetransSegs` for iWARP.
- **t3 PFC fixes congestion, not errors.** A 2:1 RoCE incast overflows the queue toward c2. With PFC the switch pauses the senders and the queue drops nothing (as in M3). Then, with PFC still on, 3% random loss on the hosts collapses RoCE again while the switch queue shows zero drops. A packet lost on the wire (bit errors, bad optics, flaps) never reaches a queue, so there is nothing to pause. Lossless fabrics remove congestion loss only. Link quality still matters for RoCE.
- **t4 Latency.** Both stacks are software sharing one CPU, so their latencies are of the same order and their ordering says nothing about the protocols. On real hardware, RoCE NICs are the lowest-latency Ethernet RDMA option.

## Checks

### t1-roce

**Proves:** the RoCE baseline (c1 to c2 over eth1, no loss) produced a bandwidth result.

**Counter:** `BW average` in `roce_0.txt` on c1.

**Ask:** "Before you add any loss, why do you need a clean baseline for each transport separately?"

**Misconceptions:** Using the iWARP device for the RoCE run. Each NIC has its own device, so `mira-dev` needs the netdev name.

### t1-iwarp

**Proves:** the iWARP baseline (over eth2, no loss) produced a bandwidth result.

**Counter:** `BW average` in `iwarp_0.txt` on c1.

**Ask:** "You did not choose a GID for this run. How does the iWARP device know which address to use?"

**Misconceptions:** "iWARP needs special switch configuration." It runs over any routed IP network. Another: running both transports at the same time. They share CPUs and would distort each other.

### t1-balance

**Proves:** both transports fill their port: the slower baseline is at least 30% of the faster.

**Counter:** the two `BW average` values.

**Ask:** "If one transport were much slower with no loss at all, what would that do to the conclusions of the loss sweep?"

**Misconceptions:** Reading the clean-run ratio as "RoCE is faster than iWARP". Both are CPU-bound software here.

### t2-roce-collapse

**Proves:** at 1% loss RoCE keeps less than half of its own clean bandwidth.

**Counter:** `BW average` in `roce_1.txt` against `roce_0.txt`. A run that aborted on errors also counts as a collapse.

**Ask:** "One packet in a hundred is lost. Why does RoCE lose much more than one percent of its throughput?"

**Misconceptions:** "Loss costs in proportion to the loss rate." For go-back-N, each loss wastes a whole window and a recovery delay.

### t2-iwarp-holds

**Proves:** at 1% loss iWARP keeps more than a quarter of its own clean bandwidth.

**Counter:** `BW average` in `iwarp_1.txt` against `iwarp_0.txt`.

**Ask:** "iWARP lost the same share of packets on the same hosts. Which layer dealt with those losses, and did RDMA ever notice?"

**Misconceptions:** "iWARP has no retransmissions." It has many. TCP does them, below RDMA.

### t2-ratio

**Proves:** the iWARP/RoCE throughput ratio grew at least 1.5 times from 0% to 1% loss. Loss hits the two transports very differently.

**Counter:** the four bandwidth results from t1 and t2.

**Ask:** "Why compare ratios of ratios here instead of simply saying which number is bigger at 1%?"

**Misconceptions:** Comparing absolute rates across machines. Only shapes and ratios transfer.

### t2-roce-counters

**Proves:** c2's rxe counted new out-of-sequence requests during the 1% RoCE run: go-back-N evidence.

**Counter:** `out_of_seq_request` in `stat_1.txt` minus `stat_before.txt` on c2. On c1, `rcvd_seq_err` and `completer_retry_err`.

**Ask:** "Which host sees the gap in the sequence, and which host learns about it from a NAK or a timeout?"

**Misconceptions:** Saving a single counter read: the counters are cumulative, so the run's effect is the difference.

### t2-tcp-retrans

**Proves:** siw's TCP retransmitted many more segments under 1% loss than with none.

**Counter:** `TcpRetransSegs` in `tcp_1.txt` against `tcp_0.txt` (from `nstat` on c1).

**Ask:** "Where would you look on an iWARP host to see the loss that RDMA never reported?"

**Misconceptions:** Looking for loss in the RDMA counters of the iWARP device. siw has no go-back-N counters, because the loss is handled by TCP.

### t3-lossy-drops

**Proves:** without PFC, the 2:1 RoCE incast tail-dropped packets in queue 3 toward c2.

**Counter:** queue 3 drops in `mira-cli show queue counters Ethernet8` (`inc_lossy_queues.json`).

**Ask:** "This time no one configured a loss rate. Where did these drops come from?"

**Misconceptions:** Running the senders one after another (no incast), or without DSCP 26, which puts the traffic in a different queue.

### t3-pfc-nodrop

**Proves:** with PFC on priority 3 (switch and hosts), the same incast dropped nothing while carrying traffic.

**Counter:** queue 3 drops and `tx_packets` in `inc_pfc_queues.json`.

**Ask:** "What did the switch do instead of dropping when the queue toward c2 filled?"

**Misconceptions:** Enabling PFC on the switch only. The hosts must honour pause and map DSCP 26 to priority 3 (M3).

### t3-xoff

**Proves:** leaf1 sent XOFF for priority 3 toward the senders c1 and c3.

**Counter:** `pfc_tx_xoff` on `Ethernet0` and `Ethernet16` in `inc_pfc_pfc.json`.

**Ask:** "Out of which ports did the pause frames leave, and why those and not the port toward c2?"

**Misconceptions:** Expecting XOFF on the congested egress port (M3's classic confusion).

### t3-loss-hurts

**Proves:** with PFC on and 3% random loss, RoCE keeps less than half of its PFC-on clean bandwidth.

**Counter:** `BW average` in `pfc_loss.txt` against `pfc_clean.txt`.

**Ask:** "PFC is on and working. Why didn't it protect this flow?"

**Misconceptions:** "Lossless fabric means RoCE never sees loss." PFC only prevents loss in switch queues.

### t3-loss-not-congestion

**Proves:** during the lossy PFC run the switch queue toward c2 dropped nothing, so the loss was not congestion.

**Counter:** queue 3 drops in `pfc_loss_queues.json`.

**Ask:** "If you were troubleshooting a real fabric and saw RoCE retries with zero switch drops, where would you look next?"

**Misconceptions:** Assuming all loss shows up in switch counters. Wire loss shows up in interface error counters (FCS/CRC) on real gear, and in the RDMA retry counters on the hosts.

### t3-loss-counters

**Proves:** c2 still counted out-of-sequence requests during the lossy PFC run. Go-back-N happened with PFC on.

**Counter:** `out_of_seq_request` in `stat_post_loss.txt` minus `stat_pre_loss.txt` on c2.

**Ask:** "What does this counter tell you that the switch counters cannot?"

**Misconceptions:** As in t2-roce-counters.

### t4-lat-roce

**Proves:** a RoCE `ib_write_lat` result was saved.

**Counter:** `t_typical` (and the 99th percentile) in `lat_roce.txt` on c1.

**Ask:** "Why look at a typical value and a high percentile rather than the average?"

**Misconceptions:** Comparing this number with hardware RDMA latency.

### t4-lat-iwarp

**Proves:** an iWARP `ib_write_lat` result was saved.

**Counter:** `t_typical` in `lat_iwarp.txt` on c1.

**Ask:** "The two numbers you got come from two pieces of kernel software on the same CPU. What can, and cannot, you conclude from their order?"

**Misconceptions:** "siw is faster here, so iWARP has lower latency than RoCE." Here siw happens to be the faster software path; on real NICs RoCE is usually the lowest-latency option.

### t4-lat-order

**Proves:** both soft stacks show the same order of magnitude (the lower latency at least 10% of the higher).

**Counter:** the two `t_typical` values.

**Ask:** "What would have to be different about this lab for a latency comparison between the two protocols to be meaningful?"

**Misconceptions:** As in t4-lat-iwarp.

## Sim pitfalls

- **Both devices are software.** siw is kernel iWARP on the regular TCP stack, with no offload engine, sharing the CPU with the application. rxe is software RoCEv2. Absolute rates and latencies, and even which latency is lower, are CPU-bound and differ between machines.
- **RTT and bandwidth-delay product differ from a real fabric.** Software hosts and a userspace switch in a VM give round trips of tens to hundreds of microseconds (P4 calibration: about 35 us on arm64, 257 us on amd64 through one mira-switch hop, against about 8 us on a real fabric), on links hundreds of times slower. Loss recovery for both go-back-N and TCP depends on RTT and the data in flight, so only the shape of the RoCE-versus-iWARP contrast transfers, not its magnitude.
- **rxe is classic go-back-N.** Modern RoCE NICs with selective retransmission fall off far less under random loss. The lesson holds (RoCE wants a nearly lossless network, and PFC cannot protect it from wire errors), but the size of the collapse is rxe's.
- **netem loss is random,** standing in for bit errors. Real error loss can be bursty or link-specific. netem runs on host egress, not on the switch's ports, which bypass qdiscs (the switch data plane is AF_XDP; see docs/findings/p6-qa-r2.md, Q24).
- **The switch is modelled** (mira-switch from M3), including its PFC and queues.
- **Not modelled:** an iWARP NIC with TCP offload, congestion-aware RoCE variants, real bit-error behaviour.

## If stuck

- **Bandwidth results are missing or zero.** Ask which device and which addresses the run used. Most mistakes are mixing eth1 (RoCE, 10.0.1/3) with eth2 (iWARP, 10.0.2/4), or starting the client before the server.
- **RoCE doesn't collapse at 1%.** Check where netem is (`tc qdisc show` on both hosts, both NICs) and that the lossy run was saved under the right name *after* adding the loss.
- **Counter checks fail.** Counters are cumulative. Ask the learner to point to the "before" and "after" files and confirm the run happened between them. For TCP retransmissions, confirm the 0% reference was taken the same way as the 1% one.
- **t3 incast has no drops without PFC.** The two senders must overlap and use DSCP 26 with several queue pairs, and PFC must still be off from the start. If PFC was enabled earlier, the "lossy" run is not lossy.
- **The mental model to probe in t3:** "Where along the path can a packet be lost, and which of those places can send a pause frame?"
- If the learner wants to see it done, offer to demonstrate one task. Say first that it changes netem or PFC settings on the hosts and switch, and that it is recorded as assisted.
