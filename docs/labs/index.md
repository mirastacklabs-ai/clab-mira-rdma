# Labs

Each lab is a Containerlab topology plus a README with tasks, automatic checks, hints and a worked solution.
Start one with `mira lab start <id>` (see [Getting started](../getting-started.md)). Each lab states what is
real and what is modelled.

| Lab | ID | What you do |
|---|---|---|
| [M0: RDMA fundamentals](m0-rdma-basics.md) | `m0-rdma-basics` | Address two RDMA hosts, read the GID table, run perftest and rping, read the NIC counters. |
| [M1: Lossy RoCE](m1-lossy-roce.md) | `m1-lossy-roce` | Run RoCEv2 over a lossy fabric and observe what loss does to RDMA traffic. |
| [M2: Traffic classes and ECN](m2-traffic-classes.md) | `m2-traffic-classes` | Mark RoCE with DSCP, share a congested port 70/30 with ETS, and watch ECN marks. |
| [M3: Lossless RoCE with PFC](m3-pfc-lossless.md) | `m3-pfc-lossless` | Watch an incast drop RoCE packets, make a priority lossless with PFC, size its headroom, and see head-of-line blocking. |
| [M4: PFC deadlock and watchdog](m4-pfc-failure-modes.md) | `m4-pfc-failure-modes` | Build a PFC deadlock on a switch ring, break it with the PFC watchdog, survive a pause storm, and fix the routing. |
| [M5: ECN and DCQCN](m5-ecn-dcqcn.md) | `m5-ecn-dcqcn` | Mark with ECN, notify with CNPs, slow the senders with DCQCN, converge to a fair share, and set ECN thresholds that fire before PFC. |
| [M6: AI fabric design](m6-ai-fabric-design.md) | `m6-ai-fabric-design` | Bring up an eBGP leaf-spine underlay with ECMP, compare rail-aligned and cross-rail traffic, fix low-entropy hashing, break ECMP polarisation, and size oversubscription. |
| [M7: AI traffic patterns](m7-ai-traffic.md) | `m7-ai-traffic` | Run allreduce, all-to-all, incast and elephant plus mice on a lossless fabric; see how a slow link, PFC and DCQCN change job completion time and the tail latency of small messages. |
| [M8: iWARP vs RoCEv2](m8-iwarp-vs-roce.md) | `m8-iwarp-vs-roce` | Run one RDMA test over RoCEv2 (rxe) and iWARP (siw), sweep random loss, see that PFC fixes congestion loss but not bit errors, and compare latency. |
| [M9: InfiniBand management](m9-infiniband-mgmt.md) | `m9-infiniband-mgmt` | Discover a simulated InfiniBand fat-tree, hand the subnet manager over, switch the routing engine, build partitions, and watch OpenSM route around a failed link. |
| [M10: Capstone troubleshooting](m10-troubleshooting.md) | `m10-troubleshooting` | Four symptom tickets on one broken leaf-spine fabric: find two or three hidden faults in each across QoS, PFC, ECN, DCQCN, BGP, ECMP and link speed, fix them, and verify with counters. |

## Course map and resume

Your progress through the labs is recorded locally (`$MIRA_HOME/progress.json`). `mira course` prints the map and
status, and `mira lab panel` shows it in a **Course** view. Pause with `mira lab stop`; `mira course resume` restarts the
lab and fast-forwards through the tasks you finished, but a task you left unfinished restarts from its beginning. Some
labs list recommended earlier labs; that is advice, never a block. See [Learn with your own AI tutor](../tutor.md#course-progress).

More labs (topologies, telemetry) arrive in later phases; see the [engineering plan](../plan.md).
