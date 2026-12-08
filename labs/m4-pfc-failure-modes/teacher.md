# Teacher notes: M4 PFC deadlock, pause storms and the watchdog

## Learning goals

- Explain a PFC deadlock as a cycle in the *buffer dependency graph*: each switch's lossless queue waits for the next switch's buffer, all the way around.
- Tell a deadlock from heavy congestion by evidence: no bytes leave, bytes stay queued, the pause never ends, and refreshes keep arriving.
- Explain what the PFC watchdog does (detect continuous pause with frames waiting, then drop and later restore) and what it costs (the lossless promise).
- Recognise a pause storm from a misbehaving host and how the watchdog contains it.
- Fix the root cause with routing that has no cyclic buffer dependency (up/down style), not with the watchdog.
- See why the RC ACK timeout must exceed the worst pause and queueing delay.

## Concepts by task

- **t1 Build the deadlock.** Four switches in a ring route everything clockwise, and each host sends two hops away, so every ring link carries two flows. The ring ports run at a quarter of host speed, so every link is overloaded. With PFC on priority 3, sw1's egress to sw2 is paused by sw2, whose egress to sw3 is paused by sw3, and so on back to sw1. Every ingress buffer is full and every egress is paused. Nothing drains, even after the senders stop. Lossless plus a routing cycle plus enough load can equal a deadlock. Sampling over an interval is what turns "it looks slow" into proof.
- **t2 Watchdog.** The PFC watchdog (as in SONiC) watches each lossless queue. If it is paused continuously for `detection-time` while frames wait, that is a storm. With action `drop` it discards the queue's frames and new arrivals until pause frames have stopped for `restoration-time`. One break anywhere opens the cycle. The routing still allows the cycle, so it can re-form and the watchdog fires again. Recovery is bursty, which is why the check measures liveness (seconds with traffic), not rate.
- **t3 Pause storm from a host.** A broken NIC or driver can send pause frames without end. The switch port obeys, its queue backs up, and the pause spreads upstream. The watchdog on the port facing the host detects it and restores the queue once the frames stop. The watchdog needs frames waiting in the paused queue: a paused but empty queue is not a storm.
- **t4 Fix the routing.** Take the `sw4`-`sw1` link out of all paths and the dependency graph becomes a chain. Pauses can still propagate, but they always end at a queue that drains. The links stay oversubscribed and PFC still slows the senders, but nothing deadlocks and no watchdog is needed. This is the design lesson: lossless fabrics need deadlock-free routing (Clos up/down routing has this property; M6).

## Checks

### t1-stall

**Proves:** queue 3 of `Ethernet4` on sw1 (toward sw2) sent less than 2% of the ring port capacity in 5 s. Traffic stalled.

**Counter:** queue 3 `tx_bytes` difference between `t1_q_a.json` and `t1_q_b.json` (`mira-cli show queue counters Ethernet4`), against a quarter of `MIRA_PORT_SPEED` for 5 s.

**Ask:** "A badly congested link and a deadlocked link can both look 'slow'. What would you measure, over time, to tell them apart?"

**Misconceptions:** "Zero throughput proves a deadlock." It could also mean that no flow is running; t1-backlog and t1-paused rule that out. The other trap is sampling too early, before the cycle has closed.

### t1-backlog

**Proves:** in the second sample the queue still held bytes: frames are stuck, not absent.

**Counter:** queue 3 `depth_bytes` in `t1_q_b.json`.

**Ask:** "If nothing is leaving the queue, is anything still in it? What would an empty queue tell you instead?"

**Misconceptions:** "A stalled queue is an empty queue." In a deadlock the queues are full and frozen. If the queue is empty, the flows probably never started (a rejected CM handshake is common here).

### t1-paused

**Proves:** priority 3 on sw1 `Ethernet4` was paused for at least 80% of the 5 s interval.

**Counter:** `pause_duration_us` for priority 3 in `mira-cli show pfc counters Ethernet4` (`t1_pfc_a/b.json`).

**Ask:** "In a healthy but congested lossless link, pause comes and goes. What does it look like when the pause duration grows as fast as the wall clock?"

**Misconceptions:** Counting XOFF frames as the measure of being paused. A frame count says how often; pause duration says how long, and in a deadlock it is "always".

### t1-refresh

**Proves:** sw2 kept sending pause refreshes to sw1 during the sample, so the pause is sustained, not a single stale frame.

**Counter:** `pfc_rx` for priority 3 on sw1 `Ethernet4`, difference between the two samples.

**Ask:** "A pause frame expires after its quanta run out. If sw1 stays paused for seconds, what must sw2 keep doing, and why can't it stop?"

**Misconceptions:** "The pause is stuck in sw1." sw1 is paused because sw2 keeps telling it to, and sw2 does so because its own buffer cannot drain toward sw3. The cause is the cycle, not a single bad switch.

### t2-storm

**Proves:** the watchdog on sw1 declared a storm on queue 3 of `Ethernet4`: continuous pause with frames waiting for longer than `detection-time`.

**Counter:** `storms` (`StormDetected`) for `Ethernet4` queue 3 in `mira-cli show pfcwd stats` (`t2_wd.json`).

**Ask:** "Why does one watchdog on one switch suffice to open a cycle of four?"

**Misconceptions:** "Storms keep rising, so the watchdog is failing." With the routing unchanged the cycle re-forms and the watchdog fires again; that is the expected behaviour.

### t2-drop

**Proves:** the watchdog dropped frames of the stormed queue. That is how it freed buffer and broke the cycle.

**Counter:** `drop_pkts` (`DroppedPkts`) in `mira-cli show pfcwd stats`.

**Ask:** "What guarantee did you give up to get the fabric moving again, and who pays for it?"

**Misconceptions:** "The watchdog fixes deadlocks." It trades losslessness for liveness on that queue, and the RDMA flows pay with go-back-N retransmits. It is a safety net, not a design.

### t2-resume

**Proves:** after the watchdog fired, queue 3 sent bytes in at least 60% of 1 s samples over 20 s. The ring is alive, even if burstily.

**Counter:** a per-second series of queue 3 `tx_bytes` on sw1 `Ethernet4` (`t2_series.txt`); a sample counts when it grew.

**Ask:** "Why would the average rate be a misleading test here, and what does 'seconds with traffic' capture instead?"

**Misconceptions:** Expecting the line rate back after the watchdog fires. The flows also stall for an RC timeout after every drop. Another trap: the flows may have ended (`-D` too short) or died before sampling, and a dead flow looks just like a deadlock.

### t3-storm

**Proves:** a host flooding pause frames made sw1's queue toward h1 paused with frames waiting long enough to trip the watchdog.

**Counter:** `storms` for `Ethernet0` queue 3 in `mira-cli show pfcwd stats` (`t3_wd.json`).

**Ask:** "If nothing is queued toward h1, does a pause from h1 hurt anyone? What do you need in place for the watchdog to have something to detect?"

**Misconceptions:** "Any pause frame trips the watchdog." It needs continuous pause *and* waiting frames. Another trap is leaving the watchdog off from an earlier step (it must be running for t3).

### t3-restored

**Proves:** once the storm stopped, the watchdog restored the queue to lossless operation after `restoration-time`.

**Counter:** `restorations` (`Restored`) and the status in `mira-cli show pfcwd stats`.

**Ask:** "How does the switch decide it is safe to trust the host's pause frames again?"

**Misconceptions:** Saving the stats while the storm is still running (no restoration yet). Thinking restoration needs an operator: it is automatic.

### t3-pause

**Proves:** sw1 received priority 3 PFC frames on the port facing h1. The storm came from the host.

**Counter:** `pfc_rx` for priority 3 on `Ethernet0` in `mira-cli show pfc counters` (`t3_pfc.json`).

**Ask:** "If you were on call and saw this counter racing on one host-facing port, which device would you suspect first?"

**Misconceptions:** Looking at `pfc_tx`: the switch receives these frames, it does not send them.

### t4-route

**Proves:** sw4 now reaches h2 counter-clockwise through sw3, so the `sw4`-`sw1` link carries no flow.

**Counter:** `ip route show 10.0.2.0/24` on sw4.

**Ask:** "Draw the buffer dependencies of all four flows with the new routes. Is there still a loop?"

**Misconceptions:** "Fix sw4 only." Several switches need specific routes so that *no* flow crosses the removed link in either direction.

### t4-nowd

**Proves:** the watchdog is off on sw1, so the fix stands on its own and a watchdog cannot hide a remaining deadlock.

**Counter:** `mira-cli show pfcwd config` (no enabled port).

**Ask:** "If the watchdog stayed on and traffic flowed, could you tell whether the routing fix worked?"

**Misconceptions:** "Keep the watchdog on for safety, so this check is silly." In production you would keep it on; here it is off to prove the routing alone removes the deadlock.

### t4-flow

**Proves:** with the new routing and no watchdog, queue 3 of sw1 `Ethernet4` carried more than 10% of the ring port capacity in 5 s.

**Counter:** queue 3 `tx_bytes` difference between `t4_q_a.json` and `t4_q_b.json`.

**Ask:** "The links are still oversubscribed and PFC is still on. Why does the traffic keep moving now?"

**Misconceptions:** Sampling before h1's flow (the only one left on that port) starts, or leaving old deadlocked flows running.

### t4-bw-h3

**Proves:** h3's flow, now routed through sw2, finished with a bandwidth result.

**Counter:** `BW average` in `t4_h3.txt` on h3.

**Ask:** "Which path does h3's traffic take now, and what made it fail before?"

**Misconceptions:** Not pinging after changing routes. The first CM handshake on a new path can hit a cold neighbour entry and be delayed.

### t4-bw-h4

**Proves:** h4's flow, now routed through sw3, finished with a bandwidth result.

**Counter:** `BW average` in `t4_h4.txt` on h4.

**Ask:** "Both changed flows completed without a single watchdog action. What does that tell you about where deadlock prevention belongs?"

**Misconceptions:** Same as t4-bw-h3. An empty file usually means a CM reject or an old deadlocked state, not a routing error.

## Sim pitfalls

- **Whether and how fast the ring deadlocks is a property of the model.** Buffer sizes, the userspace data plane's buffering, host pacing and the extra headroom slack (D33) all shift when the cycle closes. Do not say "real fabrics deadlock after N seconds". Sometimes the learner must wait and sample again.
- The ring ports run at a quarter of host speed so that even slow (amd64 QEMU) senders overload every link at least 2:1. Real rings are not built that way; the setting just guarantees the load.
- Lossless queues charge to a separate egress lossless pool (as in SONiC), so ARP, ICMP and RDMA CM on queue 0 keep working during the deadlock. That is a design choice of the model.
- **rxe fragility.** After watchdog drops, rxe can answer a mid-message replay with an invalid-request NAK and the QP dies (status 9, `IBV_WC_REM_INV_REQ_ERR`). Real NICs usually just retransmit. That is why t2 checks the ring, not individual flows, and a flow may end early.
- **RC ACK timeout, real and a lesson.** `-u 16` (about 268 ms) must exceed the worst pause and queueing delay (about 185 ms measured on amd64). Shorter breaks the QP, and much longer (`-u 18`) slows recovery after drops. Real stacks have the same knob (`NCCL_IB_TIMEOUT`).
- **CM handshake races.** Clients started together on a saturated ring can be rejected (`RDMA_CM_EVENT_REJECTED`), leaving a half-open server. A flow that never starts breaks the cycle and no deadlock forms. This is a lab-timing artefact worth recognising, not a PFC concept.
- Host PFC is an eBPF agent, and the storm is a debug generator, not a failing NIC. **Not modelled:** per-NIC buffers, PCP-based PFC, link-level pause, and ECN/DCQCN (which would reduce the load that makes deadlock likely; M5).

## If stuck

- **No deadlock forms.** First establish that all four flows are actually sending. Look at each client's output for `remote address` and each server's too. One missing flow breaks the cycle. Then check that PFC for priority 3 is on on every ring and host port of every switch, and on every host.
- **The learner thinks a slow ring is deadlocked.** Have them predict the four signals (tx flat, depth above 0, pause near 100%, refreshes rising) before looking, then compare.
- **The watchdog never fires.** It must be started while the deadlock exists, on sw1, and frames must be waiting. If the flows died (status 9 or ended), restart them with a longer duration and rebuild the deadlock.
- **t2-resume fails.** Usually the flows ended or died before the series was taken. The wrong mental model is "after the watchdog, things return to normal"; ask what happens to the cycle when the watchdog restores.
- **t3 has no storm.** Ask what is queued toward h1 at the moment of the storm. Without an active flow into h1, there is nothing to pause.
- **t4.** Ask the learner to list, for each of the four flows, the switches it crosses with their new routes. Any flow still crossing `sw4`-`sw1` (either way) means the fix is incomplete. The watchdog must be off, and the old flows stopped, before sampling.
- If the learner wants to see it, offer to demonstrate one task. Say first that it will touch several switches and restart flows, and that it is recorded as assisted.
