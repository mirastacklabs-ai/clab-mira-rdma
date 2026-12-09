# clab-mira-rdma

An open-source, laptop-runnable [Containerlab](https://containerlab.dev) platform for learning RDMA
fabric design and troubleshooting (RoCEv2, PFC, ECN/DCQCN) for AI workloads. Build a GPU-cluster-style
fabric on your laptop, break it, and learn to fix it, with no hardware and no vendor licences.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/architecture.dark.svg"><img alt="Isometric diagram: RDMA hosts connected through a simulated lossless switch, with telemetry, showing incast, ECN and CNP feedback, and PFC pause." src="docs/diagrams/architecture.svg"></picture>

*Target architecture: real RDMA hosts around a simulated lossless switch. The GUI and ibsim are planned.*

## Status

P5 (telemetry, dashboards, a live topology overlay and the lab panel) is built on the `p5-observability` branch; the next release is v0.5.0-alpha.1.
Last release: P4 (DCQCN) is complete in v0.4.0-alpha.1: a host agent (eBPF plus the `mira-rpd` daemon) plays the NIC's notification
and reaction point (ECT marking, CNPs, per-queue-pair rate limiting), with lab M5 (ECN and DCQCN) and golden scenarios
g2 (DCQCN repairs the parking lot) and g3 (incast with and without ECN), checked on arm64 and amd64 lab VMs (macOS Apple
Silicon via Colima, and Linux). The cost is stated in the lab: with DCQCN the sim's bottleneck runs at about 66-79% of
its configured rate. Earlier: P3 (v0.3.0-alpha.1) shared-buffer MMU, PFC and watchdog, labs M3-M4, goldens g1 and g4;
P2 (v0.2.0-alpha.1) switch with DSCP→TC classification, ETS and ECN, labs M0–M2. See
[Getting started](docs/getting-started.md).
Target: v1.0.

## Learn with your own AI tutor

Bring the AI assistant you already use and `mira` makes it a lab instructor: it knows your course position, asks
before it tells, ties each counter to the concept behind it, follows the hint ladder, can show you the fix when you
ask, and picks up where you stopped. The project ships no AI and sends nothing anywhere.

```json
{"mcpServers": {"mira": {"command": "mira", "args": ["mcp"]}}}
```

Add that to your harness's MCP configuration and ask it to start the course. Claude Code is tested end to end.
Other MCP-capable harnesses should work (plain stdio MCP) but are not yet tested. Full setup, privacy and how
pause and resume work: [Learn with your own AI tutor](docs/tutor.md).

The session below is real tutor output from Claude Code with `mira mcp` on lab M0 (2026-12-09). The learner turns were
typed by an AI agent playing a new-graduate network engineer, at the maintainer's request; the tutor side is
unedited. It is not a human learner. More in [Learn with your own AI tutor](docs/tutor.md#recorded-session).

```text
! docker --context colima-mira exec clab-mira-m0-rdma-basics-h2 bash -c 'rping -c -a 10.0.0.1 -C 10 -v | tee /root/results/rping.txt'
  cma event RDMA_CM_EVENT_REJECTED, error 8
  wait for CONNECTED state 4
  connect error -1

Tutor: You've hit a real failure mode, and it's a good one to learn from. Look at the
  first line: RDMA_CM_EVENT_REJECTED. It's the RDMA equivalent of a TCP connect
  getting a RST back: h2 reached h1, but h1 turned the connection request down.

  I looked at h1 with rdma res show cm_id, which lists rdma-cm endpoints,
  including any that are listening. The list is empty.

  Compare the command you just ran with the two-step pattern for this task.
  What's missing on the h1 side?

Learner: oh! I never started the server on h1. starting it now

Tutor: That's it. Nothing was listening on h1, so the connection request got
  rejected. Start the server in the background, wait a second, then run the
  client again: …
```

## Quickstart (macOS)

Needs Colima and the Docker CLI; nothing else is installed on the Mac.

```sh
vm/colima/mira-vm.sh up                                       # lab VM on the pinned 7.3.6 kernel
make go-build                                                 # builds cli/bin/mira-<os>-<arch> (no prebuilt binaries yet)
cli/bin/mira-darwin-arm64 lab start m0                        # first lab; see docs/getting-started.md
make smoke-all                                                # developer gate: P0 smoke and all labs, per VM
```

## What is real and what is simulated

Real: the Linux RDMA stack on hosts (soft-RoCE `rdma_rxe`, soft-iWARP `siw`, verbs, `perftest`). Simulated:
there is no RDMA NIC, so bandwidth and latency say nothing about hardware. The planned switch simulates
buffers, PFC, ECN and ETS in user space at a scaled rate (1 Gb/s stands for 400G). Each lab states which
behaviours are real and which are modelled.

## Platforms

Linux amd64 and arm64, and macOS on Apple Silicon through Colima VMs. No Windows.

## Docs

- [Documentation wiki](https://github.com/mirastacklabs-ai/clab-mira-rdma/wiki): install, labs, reference (generated from `docs/`)
- [Engineering plan](docs/plan.md): architecture, phases, decisions
- [P0 finding: RDMA on Colima](docs/findings/p0-rdma-on-colima.md)
- [P0 smoke lab](labs/p0-smoke/README.md) and [lab VM setup](vm/colima/README.md)
- [CONTRIBUTING.md](CONTRIBUTING.md): workflow, hooks, DCO sign-off

Everything builds, tests and lints in containers (`make help`).

## License

Apache-2.0 by default. GPL-2.0 applies to the eBPF programs, the kernel module backport and the ns-3
port, as the kernel and ns-3 require. See [LICENSE](LICENSE) and plan section 11.
