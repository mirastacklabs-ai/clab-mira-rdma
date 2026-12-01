# Labs

Each lab is a Containerlab topology plus a README with tasks, automatic checks, hints and a worked solution.
Start one with `mira lab start <id>` (see [Getting started](../getting-started.md)). Each lab states what is
real and what is modelled.

| Lab | ID | What you do |
|---|---|---|
| [M0: RDMA fundamentals](m0-rdma-basics.md) | `m0-rdma-basics` | Address two RDMA hosts, read the GID table, run perftest and rping, read the NIC counters. |
| [M1: Lossy RoCE](m1-lossy-roce.md) | `m1-lossy-roce` | Run RoCEv2 over a lossy fabric and observe what loss does to RDMA traffic. |
| [M2: Traffic classes and ECN](m2-traffic-classes.md) | `m2-traffic-classes` | Mark RoCE with DSCP, share a congested port 70/30 with ETS, and watch ECN marks. |

More labs (PFC, ECN/DCQCN, topologies) arrive in later phases; see the [engineering plan](../plan.md).
