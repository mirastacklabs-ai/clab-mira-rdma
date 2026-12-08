# FAQ

## What is real and what is modelled?

The platform runs the **real Linux RDMA stack on the hosts** (rdma-cm, verbs, perftest, the in-kernel rxe and siw
drivers) and **simulates the switch silicon and, in M9, the InfiniBand fabric**. There is no RDMA NIC: packets go through
the CPU over virtual links, so absolute rates and latencies say nothing about real hardware. Compare settings with
each other within one run.

| Layer | Real | Modelled |
|---|---|---|
| Host RDMA | rdma-core, verbs, rdma-cm, perftest, rxe (RoCEv2 on the wire), siw (iWARP) | no NIC hardware; counters are kernel software counters |
| Switch | the packet formats on the wire (DSCP, ECN bits, PFC frames, CNP) and kernel routing | queues, shared buffer, PFC, ECN/WRED, scheduling and the watchdog run in a userspace AF_XDP data plane at a scaled rate |
| Scale | | **1 Gb/s sim = 400G real** (200 Mb/s on the amd64 VM); buffers and thresholds scaled to match; `Real-eq` columns convert back |
| Host PFC and DCQCN | the PFC frame format, the DCQCN algorithm and CNP format | an eBPF agent and a userspace daemon play the NIC (software timing, not NIC hardware) |
| InfiniBand | OpenSM, its routing engines, `infiniband-diags` and the management datagrams | `ibsim` answers for the switches and HCAs; there is no data plane |

Every lab page ends with its own **What's real vs modelled** section. Read it before you trust a number:

- [M0: RDMA fundamentals](labs/m0-rdma-basics.md#whats-real-vs-modelled)
- [M1: Lossy RoCE](labs/m1-lossy-roce.md#whats-real-vs-modelled)
- [M2: Traffic classes and ECN](labs/m2-traffic-classes.md#whats-real-vs-modelled)
- [M3: Lossless RoCE with PFC](labs/m3-pfc-lossless.md#whats-real-vs-modelled)
- [M4: PFC deadlock and watchdog](labs/m4-pfc-failure-modes.md#whats-real-vs-modelled)
- [M5: ECN and DCQCN](labs/m5-ecn-dcqcn.md#whats-real-vs-modelled)
- [M6: AI fabric design](labs/m6-ai-fabric-design.md#whats-real-vs-modelled)
- [M7: AI traffic patterns](labs/m7-ai-traffic.md#whats-real-vs-modelled)
- [M8: iWARP vs RoCEv2](labs/m8-iwarp-vs-roce.md#whats-real-vs-modelled)
- [M9: InfiniBand management](labs/m9-infiniband-mgmt.md#whats-real-vs-modelled)
- [M10: Capstone troubleshooting](labs/m10-troubleshooting.md#whats-real-vs-modelled)

The lab index lists every lab: [Labs](labs/index.md).

## Why a VM on macOS?

macOS cannot load the RDMA kernel modules. A Colima VM on a mainline Linux kernel can, and rxe needs kernel 7.1 or
newer to work across container network namespaces. See [Install](install/index.md).

## Can I run it on Windows?

No. Linux (amd64, arm64) and macOS on Apple Silicon only.

## Can I run it on real RDMA hardware?

The labs use soft-RDMA on purpose, so that they run on a laptop. The host tools and the CONFIG_DB schema follow real
tools (iproute2 `dcb`, SONiC) so that what you learn transfers, but the platform does not drive NICs or switches.

## Do the numbers match a real fabric?

No, and no lab claims they do. Checks compare values within one run (for example "flow B gets at least 75% of
flow A"), never absolute rates. See [M5](labs/m5-ecn-dcqcn.md#whats-real-vs-modelled) for how DCQCN is modelled.

## Does it work offline?

After the first run, yes. The first `mira lab start` pulls the node images and the two telemetry images. Use
`--no-telemetry` to skip the telemetry nodes.

## Does the AI tutor send my data anywhere?

The project sends nothing anywhere and supplies no AI. If you use `mira mcp` with an AI harness, that harness and its
model provider see your conversation and the lab data the tools return. Progress stays in `$MIRA_HOME/progress.json`.
See [Learn with your own AI tutor](tutor.md#privacy).

## Where do I report a problem?

Check [Troubleshooting](troubleshooting.md) first, then open an issue:
<https://github.com/mirastacklabs-ai/clab-mira-rdma/issues>.
