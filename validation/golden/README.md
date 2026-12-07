# Golden scenarios (P3: scenarios 1 and 4; P4: scenarios 2 and 3; P6: scenarios 5 and 6)

Golden scenarios are end-to-end runs with a known qualitative result (plan section 9). Each script deploys a throwaway
lab, runs the scenario, prints the measured values and `PASS` or `FAIL` against relative criteria (ratios and
orderings, never absolute rates), and destroys the lab on exit, pass or fail. They need a lab VM (kernel 7.1 or newer,
`vm/colima/mira-vm.sh up`) and are run by hand or from the gate, not on GitHub runners.

```sh
MIRA_ARCH=aarch64 validation/golden/g1-parking-lot.sh    # docker context colima-mira, 1000 Mb/s sim
MIRA_ARCH=x86_64  validation/golden/g4-deadlock.sh       # docker context colima-mira-amd64, 200 Mb/s sim
MIRA_ARCH=aarch64 validation/golden/g2-dcqcn-fairness.sh # and g3-incast-ecn.sh; both need the P4 images (mira-rpd, ROCE_LOSSLESS)
```

Environment: `MIRA_ARCH`, `DOCKER`, `MIRA_PORT_SPEED`, `MIRA_HOST_IMAGE`, `MIRA_SWITCH_IMAGE` (default `:dev`),
`CLAB_IMAGE`, and per script `WIN` (g1 measurement window, default 8 s) and `SECS` (g1 upper bound of a client run, default 45) or `SETTLE` (g4 upper bound of the wait for the deadlock before sampling, default 20 s; the wait ends as soon as `sw1` stops sending).

## g1: PFC-only parking lot unfairness

Topology `g1-parking-lot.clab.yml`: `h1 - sw1 - sw2 - sw3 - h4`, with `h2` on `sw2` and `h3` on `sw3`. h1, h2 and
h3 send RoCE (priority 3) to h4 at line rate; the bottleneck is `sw3` toward h4. PFC is on, ECN/DCQCN is off.

Expected: the fabric is lossless (no drops, no headroom overflow, PFC XOFF sent) but not fair. Every switch pauses
its inputs per port, so the flow that joins closest to the bottleneck gets the most: about 1/2 for h3 and about 1/4
each for h1 and h2, against a fair share of 1/3. The shares are the bytes each flow moved through its entry port
(`sw1`, `sw2`, `sw3` `Ethernet0`) over one common window (`WIN`, default 8 s) after all three flows are up; the clients
are started one at a time because a client that starts while the others saturate the chain can wait tens of seconds
in its RDMA CM handshake (comparing the clients' own ib_write_bw averages, which cover different intervals, gave a
false "farthest flow wins"). Criteria (both arches): all flows start and progress; zero drops and overflow at the bottleneck;
`sw3` sent XOFF; Jain index below 0.95 (0.89 for a 1/2, 1/4, 1/4 split). The run also asserts that h3 gets at least 1.4 times the larger of h1 and h2. Measured on amd64 (6 runs): h3 46-54%, h2 27-31%, h1 19-23%, ratio 1.47-1.96, Jain 0.84-0.93. RDMA CM MADs and perftest's control QP travel at DSCP 0 (queue 0); the lossless queue 3 backlog is charged to the separate
`egress_lossless_pool` (D37), so queue 0 is not starved (before D37 the backlog overran the small lossy pool and dropped
20-50% of queue 0 packets per hop; CM handshakes stalled 30 s or more). The run prints the
queue 0 drops (expected 0) and the per-port PG 3 headroom peak (D34 derived headroom is about 334,611 B at 200 Mb/s).
This is the result DCQCN
(scenario 2) must repair.

## g4: PFC deadlock and watchdog recovery

Topology: the M4 lab (`labs/m4-pfc-failure-modes`): four switches in a ring, clockwise static routes, four two-hop
flows (h1 to h3, h2 to h4, h3 to h1, h4 to h2).

Expected, in three phases:

1. **PFC only:** a cyclic buffer dependency forms. All four ring egress queues stop sending (under 2% of the port
   capacity in a 5 s window), priority 3 stays paused for at least 80% of the window, and the queue still holds bytes.
2. **Watchdog (drop) on sw1:** at least 1 `storm` and `drop_pkts` above 0 on queue 3 of `Ethernet4`, and the queue is
   alive (D39): `tx_bytes` grew in at least 60% of the 1 s samples over 20 s (phase A's samples are all 0). A liveness
   test, not a rate: the watchdog breaks the cycle and the static routing may re-form it (the watchdog then fires again: bursty
   recovery, tens of storms on amd64), or the break stays broken (steady flow, 1-2 storms on arm64). The run prints the per-second series and the % of capacity as information only. Dropping is
   the price of liveness.
3. **Fixed routing (no sw4-sw1 link), watchdog off:** no deadlock; traffic flows (above 10%) and all four flows
   finish with a bandwidth result.

Setup (D35, same on both arches): the lab runs its ring ports at a quarter of the port speed, so two flows overload
every ring link even where a QEMU sender tops out near 11 MB/s; ARP, ICMP and RDMA CM (queue 0) still pass once the
deadlock has filled the lossless queues, because those charge the separate egress lossless pool (D37). "Capacity" in the criteria is the ring
port rate. Every flow has its own RDMA CM port. Clients start one at a time. Root cause of the old 65%: in roughly
one start in five an RDMA CM request is rejected (`RDMA_CM_EVENT_REJECTED`, the client exits), a flow that never
starts breaks the cycle, and the ring settles into a flowing state (14-28% of capacity). A client counts as started
only once it has exchanged addresses with its server (`remote address` in its line-buffered output) and still runs 2 s
later; otherwise it is started again together with its server (up to 3 tries). A connected queue pair alone is not
proof: after a rejected handshake the server keeps a half-open connection, and a client restarted without its server
connects but never sends (the M4 solution did exactly that and failed in the gate: sw1 still sent 24% of capacity).
With that, phase 1 deadlocked in 20 of 20 starts on arm64. The clients run with `-u 16` (RC ACK timeout about 268 ms instead of the default 67 ms): a PFC pause or a QEMU stall
longer than 67 ms made the client replay, rxe NAKed the replay with Invalid Request, and the client exited with
status 9 (`IBV_WC_REM_INV_REQ_ERR`; counters `completer_retry_err`, `duplicate_request`) without any switch drop. After the watchdog's drops the RC flows retransmit (go-back-N); on rxe a replay that lands mid-message can make the
responder NAK "invalid request" and the QP dies (status 9). That is rxe behaviour (real RoCE NICs recover by retransmission).
In 8 runs (2026-12-05) 4 had a flow die in phase B and none in phase C. g4 checks the ring's liveness, not individual
flows; a flow may end early in phase B. `G4_EVID=<dir>` keeps the rxe statistics, kernel messages and client output.
The timeout is a trade-off: it must exceed the worst ACK stall (about 185 ms on amd64; `-u 14` breaks clients there), but
too long slows recovery after drops (`-u 18`, about 1.07 s, resumed at about 4% of the ring rate), so `-u 16`. Phase A/C
print the rxe counters (`completer_retry_err`, `duplicate_request`) as information.
The check itself has no retry or tolerance. Waits are
polls with caps: the deadlock sample starts when `sw1` has stopped sending, the watchdog sample 4 s after the storm is
detected, and in phase C h1 (the only flow on `sw1` `Ethernet4` then) starts last with a 20 s run.

## g2: DCQCN repairs the parking-lot unfairness

Topology: g1's (`g1-parking-lot.clab.yml`; its hosts also take `MIRA_DCQCN` and `MIRA_DCQCN_TIME_SCALE`, default off, so g1
is unchanged). One script run, two phases on the same lab, clients started one at a time (as g1), shares from the
ingress-port byte counters over one common window (`WIN`, default 10 s, after `SETTLE`, default 12 s, from the last flow start):

- **A: PFC only** (the g1 configuration), printed as the baseline.
- **B: DCQCN.** `ROCE_LOSSLESS` (derived ECN profile, D46/D55) on queue 3 of every switch port, NP on h4, RP on h1..h3
  (`mira-dcqcn np|rp enable 3`; the RP sets ECT itself, D44).

Criterion (D56, relative: DCQCN must beat PFC-only in the same script; same on both arches, ratios only):

- all flows progress in B (each above 5% of the sum);
- 0 queue 3 drops at the bottleneck and 0 PG headroom overflow, in A and in B (the calibration saw a small non-zero
  overflow under PFC-only incast; if it fails on a VM it is a finding to record, not to hide);
- h4 sent CNPs; h1, h2 and h3 each received CNPs and cut their rate (`cnp_sent`, `cnp_rx`, `rate_cuts`);
- the RP is enforced on every sender: `rp_unslotted` at most 5% of `ect_set` (a sender whose packets are not paced
  escapes DCQCN; the per-sender values are printed);
- B's Jain index is above A's, and B's h3 / max(h1, h2) is below A's;
- sw3 PFC XOFF frames in the window in B at most 50% of A's (ECN acts before PFC: the repair).

D53's absolute values (Jain at least 0.95, every flow within +-20% of the fair share) apply to single-bottleneck scenarios
(M5 task 3, g3). In g2 they are printed as information only: every switch hop marks on the userspace data plane's queue
spikes, so the farthest flow receives more CNPs per packet (multi-hop beat-down) and absolute fairness is not reached; this
is documented in `docs/findings/p4-dcqcn-tuning.md`, not hidden.

Per-arch handling as D35: on x86_64 the QEMU senders offer only about 96 Mb/s in total, so `sw3` `Ethernet4` (the bottleneck)
runs at `SPEED/4` (`BOTTLE`, default 50 Mb/s there; none on aarch64) to be overloaded at least 1.5 times. **D58: on x86_64 both
phases use the arm64-size ingress lossless pool (`POOL`, default 83886 B; the time-preserving 16.8 KB pool puts the XOFF depth
too close above Kmax for ECN to act first), on all three switches; the script prints it. `POOL=` keeps the arch default.**
The DCQCN time scale S is `MIRA_DCQCN_TIME_SCALE` (default 4 on aarch64, 32 on x86_64, from
`docs/findings/p4-calibration.md`, D49). The run prints the per-flow `mira-dcqcn show flows` (information) and the PG 3
headroom peaks.

Measured at `b24e408` (2026-12-07, 3 runs per arch, all PASS): aarch64 A Jain 0.726-0.737, h3 ratio 2.63-2.71; B Jain
0.884-0.898, ratio 1.76-1.89; sw3 XOFF B/A 11%. x86_64 A Jain 0.883-0.933, ratio 1.70-1.99; B Jain 0.998-0.999, ratio
1.05-1.06; XOFF B/A 6-8%. On aarch64 B stays short of D53's absolute targets (multi-hop bias, information).

## g3: incast with and without ECN

Topology `g3-incast.clab.yml`: `h1`, `h2`, `h3` and `h4` on one `leaf1` (M3 shape); h1..h3 send to h4, so `leaf1` `Ethernet12`
is a 3:1 bottleneck. PFC on. Same phases and measurement discipline as g2: A is PFC only, B adds `ROCE_LOSSLESS` on
leaf1 queue 3 and NP/RP. Criteria (both arches):

- 0 queue 3 drops and 0 PG headroom overflow in A and in B; PFC active in A; CNPs sent and received in B; the RP enforced
  on all senders (`rp_unslotted` at most 5% of `ect_set`);
- B's pause of the senders at most 25% of A's. The pause measure is the PFC XOFF frames `leaf1` sent on the three sender
  ports in the window, because the switch only accumulates `pause_duration_us` for its own egress being paused (zero here;
  printed as information). Frame counts follow the pause cycles the senders see;
- B's bottleneck throughput (`Ethernet12` `tx_bytes` over the switch-measured window) at least **75% of phase A's in the
  same run** (D59, replaces D57's 85% of configured rate: timed correctly, DCQCN reaches 66-79% of the configured rate on
  arm64, PFC-only 88-97%; sim queue noise makes the marking cost throughput. The share of the configured rate is printed
  as information);
- information only (D62): the queue 3 high-water mark of each phase (`show queue watermark`, cleared at the window
  start; one peak sample per window, B was above A in 2 of 6 arm64 runs while XOFF and throughput held) and the
  Jain index (on one bottleneck PFC alone already shares fairly, so fairness is not DCQCN's claim here).

**Throughput cost (D59):** with DCQCN the bottleneck runs at about 66-79% of its configured rate on arm64 (PFC alone:
88-97%). No ECN or DCQCN knob we swept raised it without bringing pauses back (Tune2 in
`docs/findings/p4-dcqcn-tuning.md`). The 75% floor is relative to A of the same run: it catches a loop that stalls
without pretending the sim keeps hardware throughput.

Measured at `b24e408` (2026-12-07, 3 runs per arch, all PASS): aarch64 B throughput 82-83% of A (80-81% of configured),
sender XOFF B/A 4.8-7.2%, Jain 1.000 / 0.999-1.000. x86_64 B 101-116% of A (71-76% of configured; PFC-only A is the
weaker phase under QEMU), XOFF B/A 0.4-3.1%, Jain 1.000 / 0.990-0.995. High-water mark B/A (information): aarch64
67-81%, x86_64 23-27%; in earlier aarch64 runs B was above A twice (D62).

The bottleneck is shaped to `SPEED/4` on x86_64 and the amd64 pool is the arm64-size 83886 B in both phases (D58), as in g2.

Both scripts share `lib-dcqcn.sh` (deploy and destroy with `-t`, readers, the staggered-start phase runner). Environment as
g1 plus `BOTTLE` (bottleneck port speed in Mb/s; `BOTTLE=` turns shaping off), `POOL` (ingress lossless pool bytes), `SETTLE`, `MIRA_DCQCN_TIME_SCALE`.
Expected runtime: about 5 to 8 minutes per script and arch (deploy and settle about 1 min; each phase about 1 to 2 min
with staggered starts; two phases).

## g5: ECMP polarisation

Script `g5-ecmp-polarisation.sh`, topology `g5-ecmp.clab.yml` (the M6 lab's, `labs/m6-ai-fabric-design`, with the lab
name parameterised): two leaves, two spines (leaf2 has two parallel links to each spine), FRR eBGP, PFC on. The script
fixes the shipped BGP neighbor statement of leaf2, waits for the ECMP routes, then runs one cross-rail flow (h1 `eth1` to h2
`eth2`, 32 queue pairs) in two phases on the same lab, each read from the four rx counters of leaf2 (`Ethernet16`,
`20`, `24`, `28`: the links from the spines) over one common window (`WIN`, default 8 s):

- **A, same hash on every switch (all five fields, seed 0):** the second stage repeats the first stage's choice; criterion
  at least 2 of the 4 links idle (under 1% of the window bytes).
- **B, a different seed per switch (11, 22, 33, 44):** criterion no idle link, and fewer idle links than in A.

Criteria are relative counts within one run (D82), not rates. Also checked: the flow moved data in both phases and the
underlay converged. The M6 lab's task 4 teaches the same fix. Run it like the others
(`MIRA_ARCH=x86_64 validation/golden/g5-ecmp-polarisation.sh`); about 3 minutes per run.

## g6: RoCE against iWARP under loss

Topology: the M8 lab (`labs/m8-iwarp-vs-roce`, copied under a unique name): `c1` and `c2` are dual-NIC hosts, `eth1` a
soft-RoCE device (rxe) and `eth2` a soft-iWARP device (siw), through one `leaf1`, no PFC. The same `ib_write_bw` runs
c1 to c2 over each transport, one after the other, at 0%, 0.1%, 1% and 3% random loss (`LOSSES`, default `0 0.1 1 3`;
0 and 1 are required). Loss is `netem` on `eth1` and `eth2` of both hosts: each host drops that share of the packets it
sends, so the data and the acknowledgements of both transports are hit equally (the loss is on the host side of the
switch-facing link, not on the switch, whose AF_XDP ports bypass the qdisc). Criteria, all relative within the run (D82):

- RoCE at 1% keeps less than 50% of its own 0% bandwidth;
- iWARP at 1% keeps more than 25% of its own 0% bandwidth;
- the iWARP / RoCE ratio at 1% is at least 1.5 times the ratio at 0%;
- `out_of_seq_request` on c2 grew during the 1% RoCE run (go-back-N is visible to rxe);
- `TcpRetransSegs` of the 1% iWARP run is above 3 times the 0% run plus 10 (TCP repaired the loss);
- both baselines carry traffic and the slower one is at least 30% of the faster.

The 0.1% and 3% points are printed as information. Environment as g1 plus `SECS` (length of one test, default 8) and
`LOSSES`. This is rxe's go-back-N against Linux TCP, in software: modern RoCE NICs with selective retransmission fall
off less (see the M8 README). The lab is a measuring lab (D83): run it with the VM to itself.

## reference/

`reference/` holds recorded results of accepted runs, one file per scenario and architecture
(`g6-aarch64.txt`, `g6-x86_64.txt`, `g1-aarch64.txt`, `g1-x86_64.txt`, `g4-aarch64.txt`, `g4-x86_64.txt`, and for P4 `g2-*.txt`, `g3-*.txt`, and for P6 `g6-*.txt`): the full script output plus the date,
the git commit and the image tags. `g4-aarch64.txt` and `g4-x86_64.txt` are recorded (P3); g1 follows when its P3 re-run lands, g2 and g3 when their first accepted P4 runs land.
