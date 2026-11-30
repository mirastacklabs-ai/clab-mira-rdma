# clab-mira-rdma

An open-source, laptop-runnable [Containerlab](https://containerlab.dev) platform for learning RDMA
fabric design and troubleshooting (RoCEv2, PFC, ECN/DCQCN) for AI workloads. Build a GPU-cluster-style
fabric on your laptop, break it, and learn to fix it, with no hardware and no vendor licences.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/architecture.dark.svg"><img alt="Isometric diagram: RDMA hosts connected through a simulated lossless switch, with telemetry, showing incast, ECN and CNP feedback, and PFC pause." src="docs/diagrams/architecture.svg"></picture>

*Target architecture: real RDMA hosts around a simulated lossless switch. The switch, DCQCN agent, GUI and ibsim are planned.*

## Status

P0 (Foundations) is complete: the smoke lab runs `ib_write_bw` over rxe and siw on macOS (Apple Silicon)
and Linux lab VMs, arm64 and amd64. Target: v1.0.

## Quickstart (macOS)

Needs Colima and the Docker CLI; nothing else is installed on the Mac.

```sh
vm/colima/mira-vm.sh up                                       # lab VM on the pinned 7.3.6 kernel
make DOCKER="docker --context colima-mira" image-mira-host    # build the host image
make smoke-p0                                                 # two hosts, ib_write_bw over rxe and siw
make smoke-all                                                # the same on both arm64 and amd64 VMs
```

## What is real and what is simulated

Real: the Linux RDMA stack on hosts (soft-RoCE `rdma_rxe`, soft-iWARP `siw`, verbs, `perftest`). Simulated:
there is no RDMA NIC, so bandwidth and latency say nothing about hardware. The planned switch simulates
buffers, PFC, ECN and ETS in user space at a scaled rate (1 Gb/s stands for 400G). Each lab states which
behaviours are real and which are modelled.

## Platforms

Linux amd64 and arm64, and macOS on Apple Silicon through Colima VMs. No Windows.

## Docs

- [Engineering plan](docs/plan.md): architecture, phases, decisions
- [P0 finding: RDMA on Colima](docs/findings/p0-rdma-on-colima.md)
- [P0 smoke lab](labs/p0-smoke/README.md) and [lab VM setup](vm/colima/README.md)
- [CONTRIBUTING.md](CONTRIBUTING.md): workflow, hooks, DCO sign-off

Everything builds, tests and lints in containers (`make help`).

## License

Apache-2.0 by default. GPL-2.0 applies to the eBPF programs, the kernel module backport and the ns-3
port, as the kernel and ns-3 require. See [LICENSE](LICENSE) and plan section 11.
