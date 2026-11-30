# clab-mira-rdma

An open-source, laptop-runnable [Containerlab](https://containerlab.dev) platform for learning RDMA
fabric design and troubleshooting (RoCEv2, PFC, ECN/DCQCN) for AI workloads. Hosts run the real Linux
RDMA stack; switch silicon is simulated.

**Status:** P0 (Foundations) is complete. The smoke lab passes on macOS (Apple Silicon) and Linux, on
arm64 and amd64 lab VMs. Target: v1.0.

<picture><source media="(prefers-color-scheme: dark)" srcset="diagrams/architecture.dark.svg"><img alt="Isometric diagram: RDMA hosts connected through a simulated lossless switch, with telemetry, showing incast, ECN and CNP feedback, and PFC pause." src="diagrams/architecture.svg"></picture>

*Platform architecture. The switch, DCQCN agent, GUI and ibsim are planned.*

Start with the [engineering plan](plan.md) for architecture, phases and decisions.
