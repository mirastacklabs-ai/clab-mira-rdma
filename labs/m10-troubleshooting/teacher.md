# Teacher notes: M10 Capstone troubleshooting

## Learning goals

- Work a ticket with a method: observe, isolate, hypothesise, fix one thing, verify. Know that one symptom can hide several faults.
- Diagnose from counters across layers: classification (DSCP map), PFC per port, ECN profile per queue, DCQCN roles on hosts, BGP sessions, the ECMP hash, and port speed.
- Use a healthy twin (leaf1 against leaf2, h1 against h2, Ethernet0 against Ethernet4) to spot the odd one out.
- Prove a fix with the same measurement that showed the symptom, as a ratio within one run.

## Concepts by task

Teaching stance for the whole lab: these are tickets, so the learner should find the faults. Lead with "what did you observe?" and "which counter would prove that?". Do not name the fault. Each ticket has two or three causes at different layers, and fixing one often leaves a partial symptom: that is the cue to keep looking. Work the tickets in order, because later symptoms only show once earlier ones are fixed.

- **t1 Lost lossless class.** The symptom is retransmissions, and the RoCE queue empty on the leaf2 side. Two ideas from M2 and M3 combine. If a switch maps DSCP 26 to the wrong traffic class, RoCE lands in a lossy queue and drops. PFC must also be enabled on *every* port in the path, including fabric-facing ones, or that hop is lossy. The healthy twin (leaf1) shows the intended config.
- **t2 Pauses and unfair share.** The symptom is constant XOFF toward the senders and an unequal split. The DCQCN loop (M5) has three parts, and any missing part breaks it: the switch must mark (an ECN profile on the right queue), the receiver must run the NP, and *each* sender must run the RP. The evidence follows the loop: marks, then CNPs sent, then CNPs received and rate cuts per sender. Fairness alone passes even before the fix (PFC is fair on one bottleneck), so the pause rate and the per-sender RP counters are the real tests.
- **t3 One uplink does everything.** Two layers again, from M6. The control plane first: a BGP session that is not Established leaves one equal-cost next hop. Then the data plane: with two next hops but an IP-only hash, all queue pairs of one host pair pick the same uplink. Fixing only the first leaves the symptom, which is the lesson about layered faults.
- **t4 Transfers to h4 crawl and pause.** Compare the two receiver ports on the same leaf. A port that runs far slower than its twin explains the crawl. Once speed is fixed, pauses without marks point to ECN thresholds above the PFC point (M5 task 4).

## Checks

### t1-map

**Proves:** leaf2 classifies DSCP 26 into traffic class 3 again.

**Counter:** `mira-cli show qos map dscp-tc` on leaf2, compared with leaf1.

**Ask:** "The hosts mark the same DSCP as before. Where in the path is that DSCP turned into a queue, and do both leaves agree?"

**Misconceptions:** Changing the hosts' marking to match a broken switch. The fabric must agree on one mapping.

### t1-pfc

**Proves:** priority 3 is lossless on all four ports of leaf2.

**Counter:** the PFC-enabled priorities per port in `mira-cli show buffer information` on leaf2.

**Ask:** "PFC is on toward the hosts. Which other ports does a packet cross on leaf2, and what happens at a hop where its priority is not lossless?"

**Misconceptions:** "PFC only matters at the edge." Every hop in the lossless path must be lossless, including uplinks.

### t1-lossless

**Proves:** the job's incast went through queue 3 of `Ethernet0` (toward h3) with more than 1000 packets and no drops.

**Counter:** queue 3 `tx_packets` and drops in `t1_q.json` on leaf2.

**Ask:** "Before your fix, which queue carried the job on this port, and what did its drop counter say?"

**Misconceptions:** Fixing the config and not rerunning the job. The check reads the evidence of a run after the fix.

### t1-class

**Proves:** the RoCE flows used the lossless queue: queue 0 carried at most 1% of queue 3's packets.

**Counter:** queue 0 against queue 3 `tx_packets` in `t1_q.json`.

**Ask:** "What would it mean if both queue 0 and queue 3 were busy in the same run?"

**Misconceptions:** Stale counters from a previous run (clear them first).

### t2-wred

**Proves:** queue 3 of `Ethernet0` on leaf2 uses the `ROCE_LOSSLESS` ECN profile.

**Counter:** the `ROCE_LOSSLESS` line of `mira-cli show wred`, which lists the queues that use it.

**Ask:** "The profile exists. How would you find out whether any queue actually uses it?"

**Misconceptions:** "A defined profile is an active profile." It does nothing until attached to a queue.

### t2-marks

**Proves:** the bottleneck queue now ECN-marks during the incast.

**Counter:** queue 3 `ecn_marked` in `t2_q.json` on leaf2.

**Ask:** "Marks are the first link of the loop. If they appear but pauses stay high, which link do you check next?"

**Misconceptions:** Expecting marks to reduce pauses on their own (M5 t1).

### t2-np

**Proves:** h3, the receiver, now generates CNPs.

**Counter:** `cnp_sent` (and `np_ce`) in `mira-dcqcn -j show counters` on h3 (`t2_cnp.json`).

**Ask:** "Marks reach h3. Which component on h3 should turn them into a message for the senders, and is it running?"

**Misconceptions:** Looking for the fault on the senders first. Follow the loop in order: switch, receiver, sender.

### t2-rp-h1

**Proves:** h1 received CNPs and cut its rate.

**Counter:** `cnp_rx` and `rate_cuts` on h1 (`t2_cnt.json`).

**Ask:** "h1 reacts. Is that enough to conclude the loop works for the whole job?"

**Misconceptions:** Stopping at one sender. This check passes early because h1 was healthy.

### t2-rp-h2

**Proves:** h2 also received CNPs and cut its rate.

**Counter:** `cnp_rx` and `rate_cuts` on h2, compared with h1.

**Ask:** "Compare h1's and h2's DCQCN counters side by side. What does the difference tell you about the unfair share in the ticket?"

**Misconceptions:** "Both hosts run the same image, so they have the same config." Runtime state differs. The healthy twin comparison finds it.

### t2-fair

**Proves:** (guard) the two senders share the bottleneck within a factor of two over a common window. This also passes before the fix.

**Counter:** per-sender ingress bytes on leaf1 between `t2_w0` and `t2_w1`.

**Ask:** "This passed even before your fix. Why is fairness on one bottleneck weak evidence that congestion control works?"

**Misconceptions:** Treating a pass here as proof of the fix. The RP and XOFF checks discriminate.

### t2-xoff

**Proves:** pauses dropped clearly: XOFF per second toward h1 and h2 is at most 75% of the post-ticket-1 run.

**Counter:** XOFF in the `t1_w*` and `t2_w*` snapshots on leaf1, per second of window.

**Ask:** "Why compare against a run taken *after* ticket 1 was fixed, rather than against the broken start?"

**Misconceptions:** Comparing runs of different lengths or with different senders.

### t3-sessions

**Proves:** both of leaf1's BGP sessions are Established.

**Counter:** `vtysh -c 'show bgp summary'` on leaf1; `show bgp neighbor` gives the last error.

**Ask:** "A route has only one next hop. Before looking at hashing, what must be true in the control plane for there to be two?"

**Misconceptions:** Waiting too little after a fix. The peer may back off for up to 40 s.

### t3-ecmp

**Proves:** leaf1 now has two equal next hops toward h3's subnet.

**Counter:** `mira-cli show ip route` on leaf1.

**Ask:** "Two next hops exist now. Does that guarantee both uplinks will carry this job?"

**Misconceptions:** "ECMP routes mean balanced traffic." The hash decides per flow (M6 t3).

### t3-fields

**Proves:** leaf1's ECMP hash includes the UDP source port.

**Counter:** `ECMP.global.hash_fields` in `mira-cli show runningconfiguration` on leaf1.

**Ask:** "All 32 queue pairs go from one IP to one IP. Which field differs between them in RoCEv2?"

**Misconceptions:** Editing the saved file without reloading. The running configuration is what counts.

### t3-balance

**Proves:** the two uplinks share the 32-QP flow: the smaller at least a quarter of the larger in the window.

**Counter:** `Ethernet8` against `Ethernet12` tx bytes in `t3_w0`/`t3_w1` on leaf1.

**Ask:** "With only the BGP fix applied, what would this window have shown, and why?"

**Misconceptions:** Running the measurement with the flows started before a config reload. Reloads disturb running flows.

### t4-speed

**Proves:** the port toward h4 runs at the same speed as the port toward h3.

**Counter:** `mira-cli show interfaces status` on leaf2 (`Ethernet4` against `Ethernet0`).

**Ask:** "Two receivers on the same leaf, same software, ten times different throughput. Which per-port property would you compare first?"

**Misconceptions:** Suspecting the host first when a switch-side comparison is one command away.

### t4-profile

**Proves:** queue 3 toward h4 uses the `ROCE_LOSSLESS` ECN profile.

**Counter:** the queue's profile and its thresholds in `mira-cli show wred`.

**Ask:** "This queue has *a* profile. Where are its thresholds compared with the depth at which the PG pauses?"

**Misconceptions:** "Any ECN profile is fine." Thresholds above the XOFF depth never mark (M5 t4). Also: a `config reload` (for the speed fix) restores the saved config, so a profile attached before the reload but not saved is gone.

### t4-marks

**Proves:** queue 3 toward h4 now ECN-marks during the incast into h4.

**Counter:** queue 3 `ecn_marked` of `Ethernet4` in `t4_q.json`.

**Ask:** "The ticket said 'pauses but never marks'. What does that pattern tell you about the order of the two thresholds?"

**Misconceptions:** Running the t4 job into h3 instead of h4. Use h4's address and the ticket's ports.

### t4-nodrop

**Proves:** queue 3 toward h4 carried real load and dropped nothing.

**Counter:** queue 3 `tx_packets` and drops of `Ethernet4` in `t4_q.json`.

**Ask:** "This port was slow, yet lossless. Where did the slowness show up instead of drops?"

**Misconceptions:** Thinking a slow port must drop. With PFC it pauses, and the pauses spread upstream.

### t4-rate

**Proves:** the incast into h4 moves at least 50% of what the incast into h3 moved in the ticket-2 run.

**Counter:** tx rate of `Ethernet4` (`t4_w*`) against `Ethernet0` (`t2_w*`) on leaf2.

**Ask:** "Why is this a relative check between two of your own runs and not an absolute rate?"

**Misconceptions:** Comparing with a ticket-2 run taken before ticket 2 was fixed.

## Sim pitfalls

- **The faults are injected configuration faults,** standing for typical change-window mistakes, not vendor defects. Real tickets also involve optics, cables, MTU and firmware, none of which are here.
- **The switch is modelled** (`mira-swd`, scaled rates; the ECMP hash is the simulator's own). FRR, BGP, rxe, the DCQCN agent and PFC frames are real.
- **The bottleneck ports run at a quarter speed by design,** and on amd64 leaf2's lossless pool is set to the arm64 size (as in M5). Do not mistake the intended quarter speed for a fault. The fault is a port that differs from its twin.
- **Slow VM.** On amd64 the senders offer only about 96 Mb/s in total, and QP setup can take up to 20 s. Flows must be moving before the first snapshot.
- **The job is plain `ib_write_bw` flows,** not a real allreduce library.
- DCQCN quirks from M5 apply: the agent is software, timers are dilated, and restarting `mira-rpd` under a running flow can break it.

## If stuck

- **Ask for the observation first.** "What did the counters show before you changed anything?" A learner who skipped the observation will not recognise a partial fix.
- **Use the twin.** For every ticket there is a healthy counterpart: the other leaf, the other sender, the other receiver port. Suggest the learner run the same `show` command on both and diff the outputs.
- **Partial fix.** If the symptom improved but a check still fails, say so plainly: "Tickets have more than one cause. What is still abnormal in the counters?" Then go back to observing.
- **Follow the packet.** Have the learner list the hops (host, leaf, spine, leaf, host) and, at each one, the config that applies to priority 3: map, PFC, queue profile, route, hash.
- **Evidence files.** Checks read files from runs *after* the fix. Ask whether the job was rerun with counters cleared, and whether the window was taken while both flows ran.
- **"Just tell me what's broken."** Finding the fault is the skill this lab trains, so the first answer is the next rung below, not the fault. Never reveal a later fault of the same ticket (for example PFC on the uplink while the learner is still on the map) before they have seen its symptom.
- **Escalation order:** first point to the layer ("this is a classification question"), then to the device ("compare leaf2 with leaf1"), then to the command family ("look at the QoS maps"). Only if the learner asks, and after that, offer a demonstration of the ticket, recorded as assisted. Say first what will change.
