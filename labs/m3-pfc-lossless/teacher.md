# Teacher notes: M3 Lossless RoCE with PFC

## Learning goals

- Explain why RoCEv2 on a lossy fabric collapses under incast: one drop on a reliable connection (RC) makes a go-back-N receiver throw away everything behind the gap.
- Make one priority lossless end to end: the same DSCP-to-priority mapping everywhere, PFC on the switch's priority group, and senders that honour the pause.
- Say where XOFF is sent (out of the ingress port, toward the sender) and where the congestion goes (into the senders' queues).
- Derive PFC headroom from its terms, and read `headroom_overflow` as a drop in the "lossless" class.
- Explain head-of-line blocking: PFC pauses a (port, priority) pair, never a single flow.

## Concepts by task

- **t1 Lossy baseline.** Incast: two senders at line rate into one egress port means 2:1 oversubscription. Queue 3 of `Ethernet8` passes its threshold and tail-drops. RC transport numbers packets with PSNs. rxe has no selective repeat: after a gap the responder NAKs once and drops everything until the missing PSN arrives again, and the requester resends from the gap. Goodput collapses and transfers can end in a retry error. The failure is the lesson.
- **t2 Make priority 3 lossless.** PFC (802.1Qbb) is a per-priority pause. A frame carries an 8-bit class-enable vector and a pause time per priority, in quanta of 512 bit times; XON is a pause time of 0. Three things must agree: classification (DSCP 26 maps to priority 3 on the hosts and to TC 3 on the switch), switch PG 3 marked lossless, and hosts that hold priority 3 while paused. The switch tracks buffer use per *ingress* priority group, so XOFF goes out of `Ethernet0` and `Ethernet4` toward the senders. The congestion does not go away. It moves from the switch queue into the senders, which wait.
- **t3 Size the headroom.** XOFF is not instant. After the PG crosses its threshold, bytes keep arriving: the frame already being sent at each end (2 x MTU), the wire delay and the time the sender needs to react (51 us x rate here), and, in this simulator, the frames the sender already queued in its ring (128 x 2112 B) plus a 60 KB margin. In the SONiC-like schema `xoff` is that headroom in bytes. If it is too small, the in-flight bytes overflow and the lossless PG drops.
- **t4 Head-of-line blocking.** A stuck receiver (h3, emulated by a PFC storm) stops queue 3 toward h3. PG 3 on `Ethernet0` fills, and leaf1 pauses h1's priority 3. h1's victim flow to h4 uses the same priority on the same link and host queue, so it stops too, although `Ethernet12` is idle. PFC delays the victim but does not drop it. This is the base for pause spreading, deadlock and the PFC watchdog in M4.

## Checks

### t1-drops

**Proves:** without PFC the 2:1 incast overflowed queue 3 toward h3 and the switch discarded RoCE packets.

**Counter:** `drops.tail` + `drops.wred` of queue 3 in `mira-cli show queue counters Ethernet8` (saved as `t1_queues.json`).

**Ask:** "Two senders each send at line rate into one port that can carry one line rate. Where must the extra go, and how long can the buffer hold it?"

**Misconceptions:** "Drops mean a misconfiguration." Here they are expected physics. Also: the loss happens at the egress toward h3, not at the senders' ports. If queue 3 shows nothing, the traffic was not marked DSCP 26 and went to queue 0.

### t1-gbn

**Proves:** the receiver saw packets arrive after a gap in the sequence, which is RC go-back-N reacting to the loss from t1-drops.

**Counter:** `out_of_seq_request` in `rdma statistic show link` on h3. On the senders, `rcvd_seq_err` (NAKs received) and `completer_retry_err` (timeouts) tell the same story.

**Ask:** "If one packet in the middle of a message is lost, what happens to the packets right behind it that did arrive?"

**Misconceptions:** "RDMA retransmits only the lost packet." rxe and many NICs do go-back-N, so one drop costs a whole window. Also, a "retry exceeded" error at the end is not a broken setup. It is the extreme case of the same effect.

### t2-nodrop

**Proves:** with PFC on for priority 3 at both ends, queue 3 of `Ethernet8` carried real load (more than 1000 packets) and dropped nothing.

**Counter:** queue 3 `tx_packets` and `drops.*` in `mira-cli show queue counters Ethernet8` (`t2_queues.json`).

**Ask:** "The offered load is still twice what h3's port can carry. If nothing is dropped, where are the extra packets now?"

**Misconceptions:** "Lossless means faster." Goodput toward h3 is still capped at one port's rate; only the loss and the retransmit collapse are gone. "Enabling PFC on the switch is enough": if the hosts do not hold priority 3, the headroom overflows.

### t2-xoff

**Proves:** leaf1 sent PFC XOFF for priority 3 out of the senders' ingress ports, `Ethernet0` and `Ethernet4`.

**Counter:** `pfc_tx_xoff` per port and priority in `mira-cli show pfc counters` (`t2_pfc.json`). The P badge on the Topology dashboard shows the same thing.

**Ask:** "The congested queue is toward h3. Who has to stop sending, and which port must the pause frame leave from to reach them?"

**Misconceptions:** "XOFF is sent on the congested egress port." PFC is triggered by *ingress* PG accounting and flows upstream, hop by hop. A pause on `Ethernet8` would tell h3 to stop sending, which helps nothing.

### t2-host-h1

**Proves:** h1's host agent received the pause frames for priority 3: the pause reached the sender.

**Counter:** `indications` for priority 3 in `mira-dcb pfc show dev eth1` on h1. `requests` counts the packets the agent held.

**Ask:** "The switch says it sent XOFF. How would you prove the sender heard it, and what should the sender do with priority 3 packets meanwhile?"

**Misconceptions:** "indications" and "requests" are the same thing. Indications are pause frames seen; requests are packets held back. Also: the DSCP-to-priority map on the host matters, because the agent holds only packets it classifies as priority 3.

### t2-host-h2

**Proves:** h2 was paused as well: both incast senders share the backpressure.

**Counter:** `indications` for priority 3 in `mira-dcb pfc show dev eth1` on h2.

**Ask:** "Would you expect both senders to be paused about equally, or only the one that started first? Why?"

**Misconceptions:** "Configuring one host is enough to pass t2." Each sender must honour PFC and map DSCP 26 to priority 3 on its own; the switch cannot do that for it.

### t3-overflow

**Proves:** with `xoff` set to 1600 B on PG 3 of the sender ports, the bytes arriving after XOFF did not fit and the "lossless" PG dropped them.

**Counter:** `headroom_overflow` of PG 3 on `Ethernet0`/`Ethernet4` in `mira-cli show priority-group watermark` (`t3_small_pg.json`). `show priority-group watermark headroom` shows how much headroom the burst used.

**Ask:** "When the switch decides to send XOFF, how many bytes are still on their way to it, and from where?"

**Misconceptions:** "PFC on means zero loss by definition." It is lossless only if the headroom covers the in-flight bytes. A second trap is looking at the queue counters: overflow drops are counted at the ingress PG, so queue 3 can show 0 drops while the PG lost packets.

### t3-formula

**Proves:** the learner can derive the headroom from its terms and restore it on `Ethernet0` (at least 99% of 3000 + 51 us x rate + 270336 + 60000 B).

**Counter:** PG 3 `xoff` of `Ethernet0` in `mira-cli show buffer information`. An unassigned port (for example `Ethernet8`) shows the derived value to compare with.

**Ask:** "Turn 51 microseconds at this port's speed into bytes. Which of the four terms dominates here, and would that still be true on a real ASIC with a long cable?"

**Misconceptions:** Mixing bits and bytes (51 us at 1000 Mb/s is 6375 B, not 51000). Using 1000 Mb/s on the amd64 VM, where the sim port runs at 200 Mb/s (`MIRA_PORT_SPEED`). Believing the 270 KB in-flight term exists on real switches: it is an artefact of the userspace data plane.

### t3-clean

**Proves:** with the formula `xoff`, the same incast added no more headroom overflow than the run with the small one.

**Counter:** `headroom_overflow` of PG 3 in `t3_fixed_pg.json` compared with `t3_small_pg.json`.

**Ask:** "What changed between the two runs, and why does that one number decide whether priority 3 is really lossless?"

**Misconceptions:** "Bigger headroom is free." Headroom is reserved per lossless PG per port, out of a shared buffer, so it is taken from everyone. Also, the check compares two runs instead of demanding zero for a reason given under Sim pitfalls.

### t4-solo

**Proves:** a baseline: the h1 to h4 flow on priority 3, alone, moved more than 1000 packets through `Ethernet12` queue 3 in 3 s.

**Counter:** the change in `tx_packets` of queue 3 between two `mira-cli show queue counters Ethernet12` snapshots (`t4_s0`, `t4_s1`).

**Ask:** "Before you claim a flow was blocked, what do you need to know about how it behaves when nothing blocks it?"

**Misconceptions:** Taking the snapshots before or after the flow instead of while it runs. The perftest server exits after one run and must be started again for the victim.

### t4-hol

**Proves:** while h3 kept priority 3 paused, the victim on an idle path carried less than 10% of its solo packets: head-of-line blocking.

**Counter:** the same `Ethernet12` queue 3 `tx_packets` delta during the storm (`t4_h0`, `t4_h1`), next to `pfc_tx_xoff` climbing on `Ethernet0` in `mira-cli show pfc counters`.

**Ask:** "Nothing on the path from h1 to h4 is congested. What does the pause frame h1 receives actually name: a flow, a destination, or something coarser?"

**Misconceptions:** "PFC pauses the flow that causes congestion." It pauses every packet of that priority on that link. Also: "the victim was slow because Ethernet12 was busy". It was idle, which is the whole point.

### t4-victim

**Proves:** after the pause ended, the victim finished with a bandwidth result: PFC held its packets and dropped none.

**Counter:** the BW average line in the victim's perftest output on h1 (`t4_victim.txt`).

**Ask:** "The victim was stopped for many seconds. Why did it not time out and fail, like the transfers in task 1?"

**Misconceptions:** "Head-of-line blocking loses packets." It costs time, not packets. The danger in production is that one bad receiver stalls unrelated jobs across the fabric, which is why M4 adds a watchdog.

## Sim pitfalls

- **Scale.** The switch is a userspace AF_XDP data plane at 1 Gb/s (arm64) or 200 Mb/s (amd64 VM), standing for 400G. Buffers are scaled to keep the same buffer *time*. Absolute bandwidth means nothing; the checks compare counters with each other.
- **Weak senders.** One simulated queue pair cannot always fill a port, hence 4 QPs in t1. On the amd64 VM the QEMU senders may offer less than the port rate in total. The incast then overloads the port only in bursts: XOFF still happens, but counts are smaller and noisier. If a check is marginal there, a rerun is legitimate.
- **Headroom is not ASIC-like.** The 51 us response time belongs to the userspace data plane, and the 128-frame in-flight term plus the 60 KB margin exist because of its rings and batching. A real switch reacts in hardware, and its headroom is dominated by cable length and port speed. Do not present 340 KB as a scaled real value.
- **Overflow is not exactly zero.** In long incasts (30 s calibration runs, P4) PG headroom occasionally overflowed even with the formula `xoff`, at about 0.01% of frames. That is why t3-clean compares the fixed run with the small-`xoff` run instead of requiring zero. Do not promise the learner a mathematically guaranteed zero in the sim.
- **Host PFC is software.** `mira-pfcd` is an eBPF agent that holds packets in a qdisc, driven by `mira-dcb` (iproute2 `dcb` syntax). A real NIC pauses in hardware and counts differently. While PFC is on, the host qdisc paces at the sim port speed with an 8000 B burst, so do not read t1 vs t2 bandwidth as the cost of PFC.
- **Real:** the rxe RDMA stack and its go-back-N, the PFC frame format and semantics on the wire, and DSCP classification. **Not modelled:** per-NIC buffers, PCP (VLAN-tag) based PFC, link-level (802.3x) pause, and any reaction to ECN (rxe ignores it; that comes in M5).
- The PFC storm is a debug command that emulates a NIC with a stuck receive queue. Real storms come from such faults, not from a tool.

## If stuck

- **Check the evidence first.** Each check reads a file saved under `/root/results/`. Look at the file the check names: does it exist, was it saved *after* the run, and for the right port? Was the counter cleared before the run, and is the perftest output on the senders complete (`BW average`) or an error?
- **No drops in t1, or no queue 3 traffic at all.** Usually the traffic is not marked (missing ToS, so DSCP 0 lands in queue 0), the two senders did not overlap in time, or PFC is still on from a later task (turn it off again, or `mira lab reset`).
- **t2 fails with drops.** The usual wrong model is "PFC is a switch feature". Walk the learner through the three parts that must agree: mapping, switch PG, and the host honouring the pause. Have them check each on every node, including h3 and h4.
- **t2-xoff is 0.** Ask where they looked. People look at `Ethernet8` because that is where the congestion is. Redraw the topology and trace which way the pause travels.
- **t3.** The small profile belongs on the *ingress* PGs of the senders (`Ethernet0`, `Ethernet4`), not on `Ethernet8`. For the formula, have the learner write the four terms with units, then compare their sum with the derived value on an unassigned port. Remember that `buffer profile add` is not idempotent: changing a profile uses a different verb.
- **t4 timing.** The order matters: incast flow running, storm started, XOFF on `Ethernet0` visibly climbing, *then* the victim, *then* the two snapshots while the victim is held. The h4 server must be restarted for each run. If the victim's file has no result, the storm may still have been running when they looked.
- If the learner has tried and wants to see it, offer a demonstration of the one task (it is recorded as assisted), and say first what will change on the switch and the hosts.
