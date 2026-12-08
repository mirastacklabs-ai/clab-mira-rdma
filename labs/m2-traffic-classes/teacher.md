# Teacher notes: M2 Traffic classes, ETS and ECN marking

## Learning goals

- Explain how a switch classifies an IP packet into a traffic class: DSCP in the IP header, through a DSCP-to-TC map, to an egress queue.
- Work out the ToS byte from a DSCP and ECN value (`ToS = DSCP << 2 | ECN`), and know that the sender must mark the traffic.
- Explain ETS/DWRR: weights divide a port's bandwidth only between queues that have a backlog.
- Explain ECN marking (WRED profile with `min`, `max`, `prob`): the switch sets CE instead of dropping, but only on ECN-capable (ECT) packets.
- See that marking alone changes nothing unless the sender reacts (DCQCN, M5).

## Concepts by task

- **t1 Switch defaults.** By default DSCP 26 maps to TC 3, DSCP 48 to TC 6, and everything else to TC 0. Queues are DWRR with weight 1, except queue 6, which is strict priority. TC 3 for RoCE is a common convention, not a law; what matters is that the whole fabric agrees. There is no check for this task.
- **t2 Mark RoCE with DSCP 26.** The DSCP field is the upper 6 bits of the ToS byte, and the lower 2 bits are ECN. DSCP 26 with ECN 00 is ToS 104. perftest sets the ToS through rdma-cm (`-T`, which needs `-R`). Unmarked traffic lands in queue 0. Classification happens at ingress, but the queue counters that show it are on the egress port toward h3.
- **t3 ETS 70/30.** DWRR serves each queue a byte quantum in proportion to its weight, but only while both queues hold packets. A queue with nothing to send gives its share away (work conserving). So the 70/30 split appears only when RoCE and TCP overlap and both saturate. It applies at the congested egress port, `Ethernet8`.
- **t4 ECN preview.** WRED/ECN watches the queue depth. Below `min` nothing happens; between `min` and `max` the marking probability rises linearly to `prob`. `--wred off` means "never drop early, only mark". A packet must carry ECT(0) or ECT(1) to be marked: ToS 106 is DSCP 26 plus ECT(0). The switch sets CE, the receiver could tell the sender with a CNP, and the sender could slow down. rxe does none of that, so the queue still fills. This is only the switch half of the loop.

## Checks

### t2-q3

**Proves:** RoCE from h1 with DSCP 26 was classified into TC 3 and left `Ethernet8` from queue 3 (more than 1000 packets).

**Counter:** queue 3 `tx_packets` in `mira-cli show queue counters Ethernet8` (`t2_queues.json`).

**Ask:** "The switch decides the queue from one field of the packet. Who writes that field, and what is its value if nobody sets it?"

**Misconceptions:** Confusing DSCP and ToS (passing 26 where the tool wants the whole ToS byte). Looking at the ingress port's counters instead of the egress port toward h3.

### t2-q0

**Proves:** almost nothing (under 5% of queue 3's packets) went to queue 0 in that run, so the marking worked for the whole flow.

**Counter:** queue 0 vs queue 3 `tx_packets` in the same snapshot.

**Ask:** "If both queue 0 and queue 3 counted lots of packets, what two explanations would you test first?"

**Misconceptions:** "A few packets in queue 0 means it failed." Some unmarked control traffic (ARP, for example) is normal. A large share means the data was unmarked, or the counters were not cleared before the run.

### t3-share

**Proves:** with weights 70/30 and both queues backlogged, queue 3 got 70% (plus or minus 10 points) of the bytes on `Ethernet8`.

**Counter:** queue 3 and queue 0 `tx_bytes` in `t3_queues.json`. `mira-cli show scheduler` shows the weights.

**Ask:** "If the TCP flow stopped halfway through, what share would RoCE get for the rest of the run, and why?"

**Misconceptions:** "ETS is a rate limit." It is a share under contention. An idle class's bandwidth goes to the others. Another common slip: setting the weights on the ingress ports instead of the congested egress port.

### t4-ecn

**Proves:** once queue 3 grew past the profile's `min`, the switch marked ECN-capable RoCE packets CE instead of dropping them.

**Counter:** queue 3 `ecn_marked` in `mira-cli show queue counters Ethernet8` (`t4_queues.json`). `mira-cli show wred` shows the profile.

**Ask:** "The profile is attached and the queue is deep, but a packet with ToS 104 is never marked. What is the switch missing in that packet?"

**Misconceptions:** "ECN marking slows the senders." Marking is only a signal: nothing reacts here, which is the point of M5. Another trap is "ToS 104 is enough". A non-ECT packet is never marked: with `--wred off` it is simply queued (and tail-dropped if the queue is full), and with WRED on it would be dropped early instead. Using a single sender usually does not build enough queue either.

## Sim pitfalls

- **Modelled switch.** leaf1 is a userspace AF_XDP data plane running at 1 Gb/s (arm64) or 200 Mb/s (amd64 VM), standing for 400G. Queue thresholds such as the WRED `min` and `max` are scaled bytes, not ASIC values. Absolute rates mean nothing, which is why checks compare queues with each other.
- **Real:** rxe, rdma-cm and perftest on the hosts; the DSCP/ECN bits in the packets; kernel routing and ARP on the switch's control plane.
- **Not modelled here:** PFC, a shared packet buffer, and any sender reaction to ECN. rxe on the lab kernel neither sets ECT by itself nor reacts to CE or CNPs (P4 finding). ECT appears only because the application sets ToS 106.
- **Weak senders.** A simulated host may not fill a port. With small offered loads, queues stay shallow and the DWRR split or ECN marks do not show. The fix is overlapping, longer runs, not different weights.
- The default map and scheduler are this simulator's SONiC-like defaults. Real NOS defaults differ by vendor and platform.

## If stuck

- **Classification.** Have the learner read the DSCP-to-TC map and convert their ToS value back to a DSCP out loud. Most failures are bits-versus-field confusion.
- **Counters look wrong.** Ask whether they cleared the counters right before the run, and whether the snapshot was taken after the run on `Ethernet8`.
- **t3 far from 70%.** The wrong model is "weights are rate limits". Ask whether both flows ran for the whole interval (same durations, started together) and whether TCP actually filled its queue. Look at the client outputs on h1 and h2.
- **t4 shows 0 marks.** Check, in order: the profile exists with ECN on, it is attached to queue 3 of `Ethernet8`, the senders set the ECT bits, and two senders really overlapped.
- If the learner wants to see it done, offer to demonstrate the one task and say first what will change on the switch.
