# Golden scenarios (P3: scenarios 1 and 4)

Golden scenarios are end-to-end runs with a known qualitative result (plan section 9). Each script deploys a throwaway
lab, runs the scenario, prints the measured values and `PASS` or `FAIL` against relative criteria (ratios and
orderings, never absolute rates), and destroys the lab on exit, pass or fail. They need a lab VM (kernel 7.1 or newer,
`vm/colima/mira-vm.sh up`) and are run by hand or from the gate, not on GitHub runners.

```sh
MIRA_ARCH=aarch64 validation/golden/g1-parking-lot.sh    # docker context colima-mira, 1000 Mb/s sim
MIRA_ARCH=x86_64  validation/golden/g4-deadlock.sh       # docker context colima-mira-amd64, 200 Mb/s sim
```

Environment: `MIRA_ARCH`, `DOCKER`, `MIRA_PORT_SPEED`, `MIRA_HOST_IMAGE`, `MIRA_SWITCH_IMAGE` (default `:dev`),
`CLAB_IMAGE`, and per script `WIN` (g1 measurement window, default 8 s) and `SECS` (g1 upper bound of a client run, default 45) or `SETTLE` (g4 seconds before sampling, default 12).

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
`sw3` sent XOFF; Jain index below 0.95 (0.89 for a 1/2, 1/4, 1/4 split). The run also asserts that h3 gets at least 1.4 times the larger of h1 and h2. Measured on amd64 (6 runs): h3 46-54%, h2 27-31%, h1 19-23%, ratio 1.47-1.96, Jain 0.84-0.93. The script reserves 20000 B of egress buffer for queue 0 (`ctrl_q` profile, as in the M4 ring): RDMA CM MADs and perftest's
control QP travel at DSCP 0, and without a reservation the queue 3 backlog exhausts the small egress pool and drops 20-50%
of queue 0 packets per hop (findings: CM handshakes stalled 30 s or more, sometimes never finished). The run prints the
queue 0 drops (expected 0) and the per-port PG 3 headroom peak (D34 derived headroom is about 334,611 B at 200 Mb/s).
This is the result DCQCN
(scenario 2) must repair.

## g4: PFC deadlock and watchdog recovery

Topology: the M4 lab (`labs/m4-pfc-failure-modes`): four switches in a ring, clockwise static routes, four two-hop
flows (h1 to h3, h2 to h4, h3 to h1, h4 to h2).

Expected, in three phases:

1. **PFC only:** a cyclic buffer dependency forms. All four ring egress queues stop sending (under 2% of the port
   capacity in a 5 s window), priority 3 stays paused for at least 80% of the window, and the queue still holds bytes.
2. **Watchdog (drop) on sw1:** `storms` and `drop_pkts` rise on queue 3 of `Ethernet4`, and traffic resumes (above 2%
   of capacity averaged over 10 s: the rate is bursty after the drops). Dropping is the price of liveness.
3. **Fixed routing (no sw4-sw1 link), watchdog off:** no deadlock; traffic flows (above 10%) and all four flows
   finish with a bandwidth result.

Setup (D35, same on both arches): the lab runs its ring ports at a quarter of the port speed, so two flows overload
every ring link even where a QEMU sender tops out near 11 MB/s, and every port keeps a 20 KB reserve for queue 0 so
ARP, ICMP and RDMA CM still pass once the deadlock has filled the egress pool. "Capacity" in the criteria is the ring
port rate. Every flow has its own RDMA CM port. Clients start one at a time. Root cause of the old 65%: in roughly
one start in five an RDMA CM request is rejected (`RDMA_CM_EVENT_REJECTED`, the client exits), a flow that never
starts breaks the cycle, and the ring settles into a flowing state (14-28% of capacity). A client that exits before
its connection is up is started again together with its server (up to 3 tries). With that, phase 1 deadlocked in 20 of 20
starts on arm64. The check itself has no retry or tolerance.

## reference/

`reference/` holds recorded results of accepted runs, one file per scenario and architecture
(`g1-aarch64.txt`, `g1-x86_64.txt`, `g4-aarch64.txt`, `g4-x86_64.txt`): the full script output plus the date,
the git commit and the image tags. Nothing is recorded yet: the first runs happen when the switch and host PFC
integration land (P3 milestone 3).
