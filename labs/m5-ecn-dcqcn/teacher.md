# Teacher notes: M5 ECN and DCQCN

## Learning goals

- Name the three roles of DCQCN: the congestion point (switch, marks CE), the notification point (receiver, sends a CNP), and the reaction point (sender, cuts the rate of the marked queue pair).
- Show that marks without a reaction change nothing: PFC still carries the load.
- Explain the RP's rate state (`Rc`, `Rt`, alpha) and its phases: cut, fast recovery, additive and hyper increase.
- Distinguish fairness from "fairness with few pauses": on a single bottleneck PFC alone is already fair, and DCQCN's contribution is reaching the share with far fewer pauses.
- State the threshold rule: `Kmax` must lie below the queue depth at which the lossless PG sends XOFF, or ECN never gets to act ("ECN before PFC").

## Concepts by task

- **t1 Marks without reaction.** A derived ECN profile on queue 3 toward h3 marks ECT packets CE above `Kmin`. rxe ignores CE and sends no CNP, so the senders keep going until the ingress PGs reach XOFF. Every check of this task is a "nothing reacted" check: marks yes, CNPs no, pauses yes, drops no. The bottleneck port runs at a quarter of the port speed so that two senders overload it on any machine.
- **t2 Close the loop.** The NP on h3 turns a CE mark into a CNP: RoCEv2 BTH opcode 0x81 with the BECN bit set, at most one per queue pair per interval `K`. CNPs carry DSCP 48, traffic class 6, which is strict priority, so they do not wait behind the congestion they report. The RP on each sender consumes CNPs and cuts the rate of that queue pair, `Rc = Rc x (1 - alpha/2)`, with alpha (the congestion estimate) raised on each CNP and decaying without one. Recovery runs in stages: fast recovery toward `Rt`, then additive and hyper increase, driven by a timer and a byte counter. PFC stays on as the safety net. The goal is that the queue stays short enough that PGs rarely reach XOFF. From t2 on, the RP sets ECT itself, as a NIC with ECN enabled does, so clients send plain DSCP 26.
- **t3 Convergence and fairness.** With three senders, each one queue pair (so one sender is one DCQCN flow), the rates should settle near a third of the bottleneck each. Fairness is measured at the switch over one common window (ingress bytes per port), not from the clients' own averages. Jain's index `(sum x)^2 / (n x sum x^2)` is 1.0 for perfect fairness. DCQCN's value on one switch shows in the XOFF rate: three senders, yet no more pauses than two senders caused in t1. Utilisation must stay reasonable, because a loop that over-cuts leaves the link idle.
- **t4 ECN before PFC.** A PG sends XOFF when its shared use reaches about half the ingress lossless pool (one PG, alpha 1). If `Kmin` is above that depth, the queue never gets long enough to be marked: PFC pauses first and DCQCN is blind. The fix puts `Kmax` at or below 0.8 x the XOFF depth. Real `Kmin` and `Kmax` scaled 1:400 would be smaller than a packet, so the lab floors `Kmin` at 2 frames and calibrates `Kmax` from the measured XOFF depth. `Pmax` is unscaled (1%).

## Checks

### t1-marks

**Proves:** the switch ECN-marked queue 3 toward h3 during the incast. The congestion point works.

**Counter:** queue 3 `ecn_marked` in `mira-cli show queue counters Ethernet8` (`t1_q8.json`).

**Ask:** "The switch has been marking packets for seconds. What has to happen next for anyone to slow down, and who would do it?"

**Misconceptions:** "Marking is congestion control." It is only the signal. Another trap is sending without ECT in t1 (nothing sets it yet), which gives zero marks.

### t1-xoff

**Proves:** with marks but no reaction, PFC carried the load: leaf1 sent XOFF toward h1 and h2.

**Counter:** `pfc_tx_xoff` for priority 3 on `Ethernet0`/`Ethernet4` in `mira-cli show pfc counters` (`t1_pfc.json`).

**Ask:** "If the switch both marks and pauses, which of the two signals actually stopped the senders in this run?"

**Misconceptions:** Expecting no pauses because ECN is configured.

### t1-lossless

**Proves:** queue 3 dropped nothing while carrying real load (more than 1000 packets). The lab starts in M3's lossless end state.

**Counter:** queue 3 `tx_packets` and `drops.*` in `t1_q8.json`.

**Ask:** "What keeps this run lossless even though nobody reacts to the marks?"

**Misconceptions:** "ECN is what makes RoCE lossless." PFC does that. ECN/DCQCN reduces how often PFC must act.

### t1-no-cnp

**Proves:** no CNP crossed the switch: queue 6 toward h1 and h2 sent nothing while the incast ran.

**Counter:** queue 6 `tx_packets` on `Ethernet0`/`Ethernet4` in `mira-cli show queue counters` (all ports, `t1_qall.json`).

**Ask:** "If a CNP existed, which direction would it travel through the switch, and in which queue would you find it?"

**Misconceptions:** Looking for CNPs on the port toward h3. They flow from the receiver back to the senders.

### t1-np-off

**Proves:** h3's DCQCN agent sent no CNP, because it is not running yet. rxe does not do it by itself.

**Counter:** `cnp_sent` in `mira-dcqcn -j show counters` on h3 (`t1_cnp.json`). With no agent there is nothing to read, which also means zero.

**Ask:** "The receiver sees CE on every marked packet. Why doesn't the RDMA stack on h3 answer with a CNP?"

**Misconceptions:** "Every RoCE stack does DCQCN." Hardware NICs typically do; rxe has no ECN, CNP or rate-control code at all (P4 finding). Here an agent plays that part of the NIC.

### t2-cnp-h3

**Proves:** the NP on h3 turned CE marks into CNPs.

**Counter:** `cnp_sent` on h3 (`t2_cnp.json`). `np_ce` counts the CE packets seen; `cnp_suppressed` counts the ones the per-QP interval `K` held back.

**Ask:** "h3 saw many more CE-marked packets than it sent CNPs. Why would the NP deliberately not answer every mark?"

**Misconceptions:** "One CNP per marked packet." The NP rate-limits CNPs per queue pair (`K`). Expect `np_ce` to be much larger than `cnp_sent`.

### t2-rp-h1

**Proves:** h1's RP received CNPs and cut its rate (both `cnp_rx` and `rate_cuts` above 0).

**Counter:** `cnp_rx`, `rate_cuts` in `mira-dcqcn -j show counters` on h1 (`t2_cnt.json`). `mira-dcqcn show flows` shows `Rc`, `Rt` and alpha per queue pair.

**Ask:** "After a cut, what does the sender do if no new CNP arrives, and how quickly?"

**Misconceptions:** "The sender stops on a CNP." It cuts multiplicatively, by alpha/2, and then recovers. A pause stops; a CNP slows.

### t2-rp-h2

**Proves:** h2's RP received CNPs and cut its rate too.

**Counter:** `cnp_rx`, `rate_cuts` on h2 (`t2_cnt.json`).

**Ask:** "Would you expect h1 and h2 to receive about the same number of CNPs here? What would make them differ?"

**Misconceptions:** Enabling the RP on one sender only. Each sender runs its own reaction point.

### t2-paced-h1

**Proves:** every packet h1 sent went through the rate limiter: unpaced packets are at most 5% of the ECT packets.

**Counter:** `rp_unslotted` against `ect_set` in h1's `t2_cnt.json`.

**Ask:** "A sender that receives CNPs but whose packets bypass the limiter: what would its counters look like, and what would it do to fairness?"

**Misconceptions:** "rate_cuts above 0 means the flow is limited." The cut is only effective if the packets actually go through the pacer. This check guards against that escape.

### t2-paced-h2

**Proves:** the same for h2.

**Counter:** `rp_unslotted` against `ect_set` on h2.

**Ask:** "If only one of the two senders escaped pacing, who would win the bottleneck, and which other checks would fail as a result?"

**Misconceptions:** Restarting the agent mid-flow to "fix" pacing. That releases the slot and can reorder packets (see Sim pitfalls). Restart the clients instead.

### t2-nodrop

**Proves:** with DCQCN on, queue 3 still dropped nothing. PFC remains the backstop.

**Counter:** queue 3 `tx_packets` and `drops.*` in `t2_q8.json`.

**Ask:** "Now that senders slow down by themselves, could you turn PFC off? What would happen during the first round trip of a new burst?"

**Misconceptions:** "DCQCN replaces PFC." In RoCE fabrics they are layered. ECN reacts over round trips; PFC catches what gets through in the meantime.

### t2-xoff-less

**Proves:** the XOFF rate per second in the measurement window fell to at most half of t1's.

**Counter:** `pfc_tx_xoff` on `Ethernet0`+`Ethernet4`, priority 3, between the PFC snapshots taken with the window (`t2_pfc0/t2_pfc` against `t1_pfc0/t1_pfc`), divided by the window time.

**Ask:** "Why compare pauses per second inside a fixed window rather than the totals since the counters were cleared?"

**Misconceptions:** Comparing totals over runs of different lengths, or a t2 run whose window does not line up with its PFC snapshots.

### t3-paced-h1

**Proves:** h1 stayed paced through the three-sender run (task 3 deltas only).

**Counter:** `rp_unslotted` and `ect_set` in `t3_cnt.json` minus `t2_cnt.json` on h1.

**Ask:** "Why does this check subtract the task 2 counters?"

**Misconceptions:** Overwriting `t2_cnt.json` during t3. The delta needs both files.

### t3-paced-h2

**Proves:** h2 stayed paced through the three-sender run.

**Counter:** the `rp_unslotted`/`ect_set` delta on h2.

**Ask:** "What would a late, unpaced joiner do to the two flows already in steady state?"

**Misconceptions:** Same as t3-paced-h1.

### t3-paced-h4

**Proves:** the new sender h4 was paced as well, which requires its own RP.

**Counter:** the `rp_unslotted`/`ect_set` delta on h4 (h4 has no t2 file, so its counters count from zero).

**Ask:** "What did you have to do on h4 that h1 and h2 already had?"

**Misconceptions:** Forgetting to enable the RP on h4. Its flow then ignores CNPs and takes more than its share.

### t3-jain

**Proves:** the three senders shared the bottleneck fairly: Jain index at least 0.95 over one common window.

**Counter:** `rx_bytes` deltas of `Ethernet0`, `Ethernet4`, `Ethernet12` between `t3_w0.json` and `t3_w1.json`.

**Ask:** "Why measure each sender's share at the switch ingress, over one window, instead of trusting each client's reported average?"

**Misconceptions:** "Fair, so DCQCN works." On one bottleneck, PFC round robin is fair on its own. That is why t3-xoff-less exists.

### t3-share

**Proves:** every sender was within 20% of its fair share (a third of the total).

**Counter:** the same window deltas. The largest deviation from the mean, in percent.

**Ask:** "Jain was high, but could one sender still be 25% off? What does this check add?"

**Misconceptions:** Taking the window too early, before the late joiner converged (the lab waits 30 s for that).

### t3-xoff-less

**Proves:** fairness *with few pauses*: XOFF per second in the t3 window, over all ports, is at most t1's, although three senders now share the port instead of two.

**Counter:** `pfc_tx_xoff` deltas in `t3_pfc0/t3_pfc` against `t1_pfc0/t1_pfc`, per second of window.

**Ask:** "Both PFC alone and DCQCN can split a port three ways. What does the pause count tell you about *how* each achieved it?"

**Misconceptions:** Thinking this check is redundant with t2-xoff-less. It is the one that shows DCQCN, not PFC, set the shares here.

### t3-util

**Proves:** the bottleneck stayed busy: its egress rate in the t3 window is at least 75% of t1's.

**Counter:** `Ethernet8` `tx_bytes` delta divided by the window time, t3 against t1.

**Ask:** "What would happen to link utilisation if every sender cut hard on every CNP and recovered slowly?"

**Misconceptions:** "DCQCN costs about 25% of throughput in real life." This sim's cost comes partly from its own queue noise (see Sim pitfalls).

### t3-nodrop

**Proves:** queue 3 dropped nothing in the three-sender run.

**Counter:** queue 3 `tx_packets` and `drops.*` in `t3_q8.json`.

**Ask:** "Three senders, one quarter-speed port, and no drops. Which mechanisms share the credit?"

**Misconceptions:** As in t2-nodrop.

### t4-kmax

**Proves:** the profile on queue 3 has ECN on and `Kmax` at most 80% of half the ingress lossless pool, so marks start before the PG pauses.

**Counter:** the queue's WRED profile (`mira-cli show scheduler`, `mira-cli show wred`) and the `ingress_lossless_pool` size (`mira-cli show buffer information`).

**Ask:** "At what queue depth does the PG send XOFF, and where are the given profile's thresholds compared with it?"

**Misconceptions:** "Higher thresholds mean fewer needless slow-downs, so they are safer." In a lossless class they hand the job back to PFC. Another: the 0.8 factor exists because frames in flight make the real XOFF depth smaller than P/2.

### t4-xoff

**Proves:** after the fix, the XOFF rate is at most half of the run with the bad profile.

**Counter:** `pfc_tx_xoff` per second in the window, `t4b_*` against `t4a_*`.

**Ask:** "NP and RP were on in both runs. Why did they do almost nothing in the first one?"

**Misconceptions:** Running the two halves with different procedures or lengths. The comparison is only fair under the same load.

### t4-marks

**Proves:** the fixed profile made the switch mark more: ECN marks after minus before is above 0.

**Counter:** queue 3 `ecn_marked` in `t4b_q8.json` minus `t4a_q8.json`.

**Ask:** "Is more marking good or bad here, and how would you know you had gone too far?"

**Misconceptions:** "More marks means more congestion." Here more marks means earlier signals and fewer pauses.

### t4-nodrop

**Proves:** both runs, good and bad profile, were lossless.

**Counter:** queue 3 `drops.*` in `t4a_q8.json` and `t4b_q8.json`, each with more than 1000 packets.

**Ask:** "If a bad ECN profile drops nothing, how would you notice it in production?"

**Misconceptions:** "A misconfigured ECN profile causes loss." With PFC on, it silently moves the work to PFC: more pauses, head-of-line blocking and deadlock risk (M3, M4).

## Sim pitfalls

- **The NP and RP are a host agent, not NIC silicon.** eBPF programs plus `mira-rpd` build CNPs (in tens of microseconds, not sub-microsecond) and pace per queue pair in a BPF qdisc. rxe ignores CE and has no rate limiter. The CNP format (opcode 0x81, DSCP 48, BECN) and the DCQCN equations are real.
- **Time dilation.** DCQCN timers are stretched by `S` (4 on arm64, 32 on amd64) because the sim's round trip is about 35 us or 257 us against about 8 us on a real fabric. `mira-dcqcn show config` prints the dilated values. Never quote them as real timer values.
- **Thresholds are floored and calibrated,** not scaled real values: `Kmin` is about 3 KB, `Kmax` 27 KB (6.7 KB on amd64), and `R_min` about 6 Mb/s (9.6 Mb/s on amd64). `R_AI` is 5 times the paper's fraction. These compensate for the data plane's byte-sized queue noise (pacing bursts and CPU stalls) that an ASIC does not have.
- **Lab shaping.** The bottleneck runs at a quarter of the port speed, and on amd64 the lossless pool is set to the arm64 size, so that ECN can act before PFC there. These are lab settings, not real-fabric rules.
- **The throughput cost is not real-world.** With DCQCN the bottleneck ran at about 66-79% on arm64 (PFC alone 88-97%), largely because the sim's queue noise adds marks. Do not teach that number as DCQCN's cost.
- **Fairness on one switch is partly PFC's.** A symmetric incast is fair under round robin too. The pause-rate checks show DCQCN's contribution.
- **Agent quirks.** The alpha timer runs on a fixed grid (the paper restarts it on each CNP). The byte counter counts before the pacer, not at the wire. Restarting `mira-rpd` mid-flow releases the pacing slot and can reorder packets, which rxe treats as loss: start the agent before the clients and leave it running.
- An occasional `headroom_overflow` at the PGs (about 0.01%) is a userspace data-plane artefact (M3 headroom), not a DCQCN effect.
- **Not modelled:** NIC rate-limiter precision, hardware CNP generation, HPCC, TIMELY or Swift, IPv6.

## If stuck

- **Procedure before physics.** Most failures here are run hygiene: clients started together instead of one by one, a window taken before flows settled, PFC snapshots not taken together with the window snapshots, or counters not cleared. Ask the learner to list the files the failing check reads and when each was saved.
- **No marks (t1).** Is the profile attached to queue 3 of `Ethernet8`? Are the packets ECT in t1? Are there really two overlapping senders?
- **CNPs sent but no cuts.** Walk the path back. Is the CNP leaving h3 (`cnp_sent`)? Is it crossing the switch (queue 6 toward the sender)? Is the RP enabled on that sender for priority 3 (`cnp_rx`)?
- **Paced checks fail.** One sender is not going through its rate limiter. The wrong move is restarting the agent. Restart that sender's client and repeat the run.
- **Fairness fails.** Ask whether all three RPs are on, whether h4 joined last and had time to converge, and whether the window was common to all three. A sender pinned near the floor (`R_min`) on amd64 is a sign of too little settle time.
- **t4.** Have the learner write three numbers side by side: half the lossless pool, the given `Kmin`/`Kmax`, and their new `Kmax`. Thinking of PFC and ECN as two thresholds on one queue-depth axis is the mental model that unlocks this task.
- If the learner wants to see it done, offer to demonstrate one task. Say first that it reconfigures the switch and the DCQCN agents and restarts flows, which takes minutes, and that it is recorded as assisted.
