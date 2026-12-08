# Teacher notes: M6 AI fabric design

## Learning goals

- Bring up and debug an eBGP leaf-spine underlay: one AS per switch, sessions per link, and ECMP across equal paths (`maximum-paths`, `as-path multipath-relax`).
- Explain rail-optimised design: NIC *i* of every server on leaf *i*, so same-rail traffic stays on one leaf and only cross-rail traffic uses the spines.
- Explain flow entropy for RoCEv2: queue pairs of one host pair differ only in the UDP source port, so the ECMP hash must include it.
- Explain hash polarisation across two ECMP stages and why per-switch seeds (or different hash functions) fix it.
- Size oversubscription against the load servers actually offer, and see that on a lossless class it shows as pauses, not drops.

## Concepts by task

- **t1 Underlay up.** Each switch has its own AS; each fabric link is a /31 with one eBGP session. One neighbour statement on leaf2 names the wrong remote AS, so that session never reaches Established ("Bad Peer AS"). Once all sessions are up, routes over the two spines tie on AS-path length but differ in ASN. `multipath-relax` lets them count as equal, and `maximum-paths` installs them all. leaf2 has two parallel links to each spine, so it sees four next hops, and each spine sees two toward leaf2. A fixed session can take up to 40 s to return, because the peer backs off.
- **t2 Rail-aligned vs cross-rail.** h1 eth1 to h2 eth1 is rail 0 to rail 0: leaf1 switches it locally and the uplinks stay quiet. h1 eth1 to h2 eth2 is cross-rail and must go up to a spine and down to leaf2. Collective libraries arrange traffic to stay on rails for exactly this reason: spine capacity is the expensive part.
- **t3 Entropy.** An ECMP hash picks one next hop per flow (from header fields) to keep packets in order. With `src_ip,dst_ip` only, all 32 queue pairs between two NICs hash the same and one uplink carries everything. RoCEv2 carries its entropy in the UDP source port (rxe derives it from the QP number; the destination port is always 4791). Adding `src_port` spreads them. The split is statistical, not even.
- **t4 Polarisation.** Traffic from leaf1 to leaf2 passes two ECMP decisions in series: leaf1 picks a spine, then the spine picks one of its two links to leaf2. If both stages compute the same hash with the same seed, every flow that took "choice 0" at leaf1 takes "choice 0" again at the spine, and half the parallel links idle. A different seed per switch decorrelates the stages.
- **t5 Oversubscription.** Oversubscription is offered load against uplink capacity. Simulated servers cannot fill their ports, so a 4:2 port count shows nothing. The lab sizes the uplinks against the measured baseline instead. On lossless priority 3 the excess turns into PFC pauses toward the servers, not drops. The aggregate falls a little short of the uplink sum, because the busier uplink's queue blocks the head of the line for flows behind it.

## Checks

Checks marked "(guard)" in their description pass from the start or also in the baseline. They protect the measurement; do not treat them as evidence the learner understood something.

### t1-sessions-leaf2

**Proves:** all four of leaf2's BGP sessions are Established, including the one that was misconfigured.

**Counter:** `vtysh -c 'show bgp summary'` on leaf2; `show bgp neighbor <ip>` gives the last error.

**Ask:** "Three sessions came up and one did not, with the same template. What does each side check about the other when a BGP session opens?"

**Misconceptions:** "The spine is broken." The wrong value is in leaf2's neighbour statement. Also, a fixed session may sit in Active for a while (peer backoff), which is not a failure.

### t1-sessions-spine1

**Proves:** spine1's three sessions are up: one to leaf1 and both parallel ones to leaf2.

**Counter:** `show bgp summary` on spine1.

**Ask:** "Why does spine1 have two sessions to leaf2 but only one to leaf1?"

**Misconceptions:** Thinking parallel links share one session. Each /31 link has its own session.

### t1-ecmp-leaf1

**Proves:** (guard) leaf1 already has two equal next hops for rail-1 subnets, one per spine.

**Counter:** the route for 10.1.2.0/24 in `mira-cli show ip route` on leaf1 (or `vtysh -c 'show ip route ...'`).

**Ask:** "The two paths go through different autonomous systems. Why does BGP still treat them as equal?"

**Misconceptions:** "Same AS-path length is enough for multipath." By default BGP also requires identical AS paths; `multipath-relax` lifts that.

### t1-ecmp-spine1

**Proves:** spine1 reaches leaf2's subnets over both parallel links, which needs the repaired session.

**Counter:** the route for 10.1.2.0/24 on spine1.

**Ask:** "With one of the two parallel sessions down, what would the route look like on spine1, and why does it matter for t4?"

**Misconceptions:** Reading FRR's RIB and assuming the data plane follows. Here `mira-cli show ip route` is what the data plane uses.

### t1-ecmp-leaf2

**Proves:** leaf2 sees four equal next hops toward rail 0, one per link to the spines.

**Counter:** the route for 10.0.2.0/24 on leaf2.

**Ask:** "Count the links from leaf2 to the spine layer. How many next hops should a rail-0 route have?"

**Misconceptions:** Expecting two (one per spine): ECMP counts paths, which here means links.

### t1-ping

**Proves:** (guard) h1's rail-0 NIC reaches h2's rail-1 NIC across the fabric.

**Counter:** ICMP from 10.0.1.1 to 10.1.2.1.

**Ask:** "Which switches does this ping cross, and which of them had to learn the route by BGP?"

**Misconceptions:** Pinging without choosing the source, so the reply path or NIC is not the one intended.

### t2-aligned

**Proves:** rail-aligned traffic stayed on leaf1: its uplinks sent at most 5% of what h1 sent.

**Counter:** `Ethernet0` rx against `Ethernet16`+`Ethernet20` tx between the `t2a` snapshots on leaf1.

**Ask:** "If every server's NIC 0 sits on the same leaf, what does traffic between NIC 0s never need?"

**Misconceptions:** Measuring with a single snapshot (counters are cumulative; only the difference over a window means anything).

### t2-cross

**Proves:** cross-rail traffic went up to the spines: at least 80% of h1's bytes left on the uplinks.

**Counter:** the same deltas in the `t2b` window.

**Ask:** "What does a collective library gain by keeping traffic on rails, and what does a cross-rail transfer cost the fabric?"

**Misconceptions:** Pointing the cross-rail client at h2's eth1 address. The rail is chosen by the destination address.

### t2-spine

**Proves:** (guard) the cross-rail run did not hairpin data back out of h1's port; only ACKs return.

**Counter:** `Ethernet0` tx against rx in the `t2b` window.

**Ask:** "What traffic would you still expect to see going back to h1 during a one-way RDMA WRITE?"

**Misconceptions:** None common; it protects the measurement.

### t3-skew

**Proves:** with an IP-only hash, one uplink carried everything (the smaller one at most 5% of the larger).

**Counter:** `Ethernet16` against `Ethernet20` tx in the `t3a` window on leaf1.

**Ask:** "32 queue pairs, one source IP, one destination IP, one destination port. Which header field is left to tell them apart?"

**Misconceptions:** "ECMP spreads packets." It spreads *flows* by hash, and identical hash inputs give identical choices.

### t3-fields

**Proves:** leaf1's ECMP hash now includes the UDP source port.

**Counter:** `.ECMP.global.hash_fields` in `mira-cli show runningconfiguration` on leaf1.

**Ask:** "Where does a RoCEv2 sender put per-QP entropy, given that the destination port is fixed?"

**Misconceptions:** Adding `dst_port` only. For RoCEv2 it is always 4791.

### t3-balance

**Proves:** after the fix both uplinks carry real load (the smaller at least a quarter of the larger).

**Counter:** uplink tx deltas in the `t3b` window.

**Ask:** "Why is the split not exactly 50/50, and what would make it closer?"

**Misconceptions:** Expecting perfect balance. A hash of 32 flows over 2 links is binomial. More QPs, or flowlet/packet spraying, make it closer.

### t4-polarised

**Proves:** with the same seed everywhere, at least two of the four spine-to-leaf2 links stayed idle.

**Counter:** rx deltas of `Ethernet16/20/24/28` on leaf2 in the `t4a` window.

**Ask:** "leaf1 and the spine both run the same hash over the same fields with the same seed. What does the spine's choice depend on, given leaf1's?"

**Misconceptions:** Measuring on leaf1. Polarisation shows at the *second* stage, on leaf2's links from the spines.

### t4-spread

**Proves:** with a different seed per switch, all four links carried traffic.

**Counter:** the same four deltas in the `t4b` window.

**Ask:** "Changing one number on each switch fixed it. What did that number change about the relationship between the two stages?"

**Misconceptions:** Changing the seed on one switch only and expecting the full effect. The stages must differ from each other.

### t4-seeds

**Proves:** leaf1 runs a non-zero seed.

**Counter:** `.ECMP.global.hash_seed` in `mira-cli show runningconfiguration` on leaf1.

**Ask:** "Why must the seed be different on each switch, rather than just non-zero?"

**Misconceptions:** Editing the saved config file without reloading it: the running configuration is what counts.

### t4-seeds-leaf2

**Proves:** leaf2 runs a non-zero seed.

**Counter:** the running configuration on leaf2.

**Ask:** "leaf2 is the last hop for this flow. Does its seed matter for these measurements, and for traffic in the other direction?"

**Misconceptions:** As for t4-seeds.

### t4-seeds-spine1

**Proves:** spine1 runs a non-zero seed.

**Counter:** the running configuration on spine1.

**Ask:** "Which stage of the leaf1-to-leaf2 path does spine1's seed control?"

**Misconceptions:** As for t4-seeds.

### t4-seeds-spine2

**Proves:** spine2 runs a non-zero seed.

**Counter:** the running configuration on spine2.

**Ask:** "If the two spines had the same seed as each other but differed from leaf1, would that be enough here? Why?"

**Misconceptions:** As for t4-seeds.

### t5-sizing

**Proves:** the learner measured the offered load and set the two uplinks to half of it in total (within 10 points).

**Counter:** the uplink tx rate in the `t5a` window, against the configured `speed_mbps` of `Ethernet16`/`Ethernet20` in `mira-cli show interfaces status`.

**Ask:** "Four ports down and two up looks like 2:1 on paper. Why did it not behave like 2:1 until you measured the real offered load?"

**Misconceptions:** Setting each uplink to half the baseline (that gives 1:1), or mixing bytes and bits, or Mb/s per window with Mb/s per second.

### t5-throughput

**Proves:** with 2:1 uplinks the same four flows got about half of the baseline (25 to 65%).

**Counter:** the uplink tx rate in `t5b` against `t5a`.

**Ask:** "Why would the aggregate land a little *below* half, not exactly at it?"

**Misconceptions:** "Oversubscription causes loss." On a lossless class it causes pauses and head-of-line blocking, which is why the band sits below 50%.

### t5-pause

**Proves:** (guard) leaf1 paused its servers in the oversubscribed run.

**Counter:** the `xoff` deltas of the host ports in the `t5b` snapshots.

**Ask:** "Where did the excess traffic go, if not into drops?"

**Misconceptions:** "More oversubscription means more XOFF frames." XOFF counts frames, not bytes paused, and follows throughput. On a fast VM the baseline pauses too.

## Sim pitfalls

- **Real:** FRR (bgpd, zebra) with real sessions, best-path selection and ECMP; rxe queue pairs whose UDP source port really derives from the QP number; PFC frames; perftest.
- **The ECMP hash is the simulator's own** seeded hash over the fields you choose. Low entropy and polarisation are real effects, but the exact link a flow picks is not what any ASIC would pick. Real ASICs usually differ in seed or hash function by default, so polarisation this clean is a lab setup.
- **Two NICs are two soft-RDMA devices on one container.** Only eth1 runs the host PFC agent, so only eth1 can send lossless traffic.
- **Oversubscription is manufactured** by lowering the uplink speed against measured load, because simulated servers cannot offer line rate.
- **Balance numbers are statistical.** With 32 QPs an extreme split is very unlikely but not impossible. A rare marginal result can be rerun.
- `mira-cli config reload` rebuilds the switch state and can kill running queue pairs (reordering looks like loss to rxe). Stop flows before reloading.
- **Not modelled:** BGP unnumbered (RFC 5549), BFD, weighted or resilient ECMP, adaptive routing or packet spraying, IPv6, rail-only designs.

## If stuck

- **BGP.** Ask the learner to compare the failing neighbour's configured remote AS with the AS the peer actually runs. If they fixed it, ask how long they waited (up to 40 s).
- **Windows.** Every traffic check reads two snapshot files on a named switch. Confirm the flow was moving data *before* the first snapshot (the ingress port counter grows), that server and client used the same QP count and duration, and that the window is on the switch the task names.
- **t3/t4 show no change after the fix.** The usual cause is a config that was saved but not reloaded, or a flow left running across the reload. Have them read back the running configuration.
- **t4.** Draw the two-stage decision on paper with the learner: leaf1's choice, then the spine's choice, for the same hash value. The insight comes from seeing that the second choice is a function of the first.
- **t5.** Have them write the baseline in Mb/s with units, divide by four, and read the configured speeds back. Arithmetic in the wrong unit is the usual failure.
- If the learner wants to see it done, offer to demonstrate one task. Say first which switches will be reconfigured or reloaded and which flows restarted, and that it is recorded as assisted.
