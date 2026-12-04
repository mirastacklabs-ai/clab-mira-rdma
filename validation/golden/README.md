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
false "farthest flow wins"). Criteria (D36): all flows start and progress; zero drops and overflow at the bottleneck;
`sw3` sent XOFF; Jain index below 0.95 (0.89 for a 1/2, 1/4, 1/4 split). On **arm64** the run also asserts that h3 gets
at least 1.4 times the larger of h1 and h2. On **amd64** (QEMU, senders capped near 11 MB/s) the ratio is printed but
not asserted; measured there: h3 about 56-59%, h2 25-27%, h1 16-17%, Jain 0.76-0.80. This is the result DCQCN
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

Whether the ring deadlocks depends on buffer sizes and timing in the userspace data plane, so a run that does not
stall in phase 1 is a finding about the model, not necessarily a bug in the script: raise `SETTLE`, or check
`mira-cli show pfc counters` on each switch.

## reference/

`reference/` holds recorded results of accepted runs, one file per scenario and architecture
(`g1-aarch64.txt`, `g1-x86_64.txt`, `g4-aarch64.txt`, `g4-x86_64.txt`): the full script output plus the date,
the git commit and the image tags. Nothing is recorded yet: the first runs happen when the switch and host PFC
integration land (P3 milestone 3).
