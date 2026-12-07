# clab-mira-rdma

An open-source, laptop-runnable [Containerlab](https://containerlab.dev) platform for learning RDMA
fabric design and troubleshooting (RoCEv2, PFC, ECN/DCQCN) for AI workloads. Hosts run the real Linux
RDMA stack; switch silicon is simulated.

**Status:** release candidate for v1.0 (`1.0.0-rc.1`): labs M0 to M10, a simulated lossless switch (PFC, ECN, DCQCN),
telemetry and dashboards, `mira-traffic` and a simulated InfiniBand fabric, checked on arm64 and amd64 lab VMs. Start with
[Install](install/index.md) and [Getting started](getting-started.md); see the [Changelog](changelog.md) for what is in each release.

<picture><source media="(prefers-color-scheme: dark)" srcset="diagrams/architecture.dark.svg"><img alt="Isometric diagram: RDMA hosts connected through a simulated lossless switch, with telemetry, showing incast, ECN and CNP feedback, and PFC pause." src="diagrams/architecture.svg"></picture>

*Platform architecture.*

Reference: [`mira` CLI](reference/index.md), [troubleshooting](troubleshooting.md), [FAQ](faq.md) and [compatibility](compatibility.md).
The architecture, phases and decisions are in the [engineering plan](plan.md).
