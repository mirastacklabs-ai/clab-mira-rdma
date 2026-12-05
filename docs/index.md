# clab-mira-rdma

An open-source, laptop-runnable [Containerlab](https://containerlab.dev) platform for learning RDMA
fabric design and troubleshooting (RoCEv2, PFC, ECN/DCQCN) for AI workloads. Hosts run the real Linux
RDMA stack; switch silicon is simulated.

**Status:** P3 (lossless) is complete as v0.3.0-alpha.1: a shared-buffer MMU with headroom, PFC on switches and hosts,
and a PFC watchdog, with labs M3–M4 on top of the P2 switch (DSCP→TC, ETS, ECN; labs M0–M2), checked on arm64 and
amd64 lab VMs. DCQCN comes next. Target: v1.0. Start with [Getting started](getting-started.md).

<picture><source media="(prefers-color-scheme: dark)" srcset="diagrams/architecture.dark.svg"><img alt="Isometric diagram: RDMA hosts connected through a simulated lossless switch, with telemetry, showing incast, ECN and CNP feedback, and PFC pause." src="diagrams/architecture.svg"></picture>

*Platform architecture. The DCQCN agent, GUI and ibsim are planned.*

Start with the [engineering plan](plan.md) for architecture, phases and decisions.
