# clab-mira-rdma

An open-source, laptop-runnable [Containerlab](https://containerlab.dev) platform for learning RDMA
fabric design and troubleshooting (RoCEv2, PFC, ECN/DCQCN) for AI workloads. Hosts run the real Linux
RDMA stack; switch silicon is simulated.

**Status:** P5 (telemetry, dashboards, a live topology overlay and the lab panel) is built on the `p5-observability` branch; the next release is v0.5.0-alpha.1. Last release: P4 (DCQCN) is complete in v0.4.0-alpha.1: a host agent for ECN marking, CNPs and per-flow rate limiting, with lab
M5 and golden scenarios g2 and g3, on top of P3 (shared-buffer MMU, PFC, watchdog, labs M3–M4) and the P2 switch
(DSCP→TC, ETS, ECN; labs M0–M2), checked on arm64 and amd64 lab VMs. Target: v1.0. Start with [Getting started](getting-started.md).

<picture><source media="(prefers-color-scheme: dark)" srcset="diagrams/architecture.dark.svg"><img alt="Isometric diagram: RDMA hosts connected through a simulated lossless switch, with telemetry, showing incast, ECN and CNP feedback, and PFC pause." src="diagrams/architecture.svg"></picture>

*Platform architecture. The GUI and ibsim are planned.*

Start with the [engineering plan](plan.md) for architecture, phases and decisions.
