# clab-mira-rdma

An open-source, laptop-runnable [Containerlab](https://containerlab.dev) platform for learning RDMA
fabric design and troubleshooting (RoCEv2, PFC, ECN/DCQCN) for AI workloads. Build a GPU-cluster-style
fabric on your laptop, break it, and learn to fix it, with no hardware and no vendor licences.

## Status

Pre-release, phase P0 (Foundations). Target: v1.0. Nothing is installable yet. See the
[engineering plan](docs/plan.md) for architecture, phases and decisions.

## What is real and what is simulated

Hosts run the real Linux RDMA stack (soft-RoCE / `rdma_rxe`, verbs, `perftest`). Switch silicon is
simulated by a user-space data plane (buffers, PFC, ECN, ETS) at a scaled rate: 1 Gb/s simulated stands
for 400G. Each lab states which behaviours are real and which are modelled; do not read more fidelity
into it than the note claims.

## Platforms

Linux amd64 and arm64, and macOS on Apple Silicon through a Colima VM. No Windows.

## Development

Everything builds, tests and lints inside containers; install nothing on your host except Docker.

```sh
make help      # list targets
make lint      # markdown, Dockerfile and shell linters
make docs-serve
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for the workflow and DCO sign-off.

## License

Apache-2.0 by default. GPL-2.0 applies to the eBPF programs, the kernel module backport and the ns-3
port, as the kernel and ns-3 require. See [LICENSE](LICENSE) and plan section 11.
