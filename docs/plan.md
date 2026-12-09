# `clab-mira-rdma`: Engineering Plan v0.2

## 1. Mission

An open-source, free, laptop-runnable lab platform where **network engineers learn to design, configure and troubleshoot RDMA fabrics for AI workloads**, using real RDMA software stacks over a simulated lossless fabric, on top of Containerlab.

### Target users

| Persona | Background | What they need |
|---|---|---|
| Primary | Routing and switching engineers (BGP, QoS, DC fabrics) | RoCEv2, PFC, ECN/DCQCN, AI fabric design |
| Secondary | Students and certification candidates | Guided, self-checking labs |
| Tertiary | SREs and infra engineers moving into AI clusters | Troubleshooting RDMA fabrics |

### Goals

- Real verbs traffic (`ib_write_bw`, rdma-cm, MPI/UCX) runs across the lab.
- Lossless-Ethernet behaviour is visible and tunable: PFC pauses, headroom, ECN marks, CNPs, DCQCN rate reaction.
- Guided labs with automated checks, built for learners.
- Runs on a MacBook (Apple Silicon) and on Linux.

### Non-goals

- InfiniBand data-plane emulation (management plane only, via ibsim).
- Wire-accurate 400G performance numbers.
- GPU or NCCL execution. Collectives are emulated with MPI/UCX and traffic generators.
- Vendor NOS emulation.
- Windows support (D4). Windows users run a Linux VM or cloud VM.

---

## 2. Design principles

1. **Real stacks, simulated fabric.** Hosts run the real Linux RDMA stack; only the switch silicon is simulated.
2. **Transferable skills.** Configuration mirrors real-world schemas (SONiC-style QoS/buffer config, iproute2 `dcb`, FRR BGP).
3. **Scaled time, preserved ratios.** Link rates are scaled down. Buffers, thresholds and BDP scale proportionally, so behaviour stays correct.
4. **Everything observable.** Every queue, pause, mark and CNP is a metric and shows on the topology.
5. **Upstream first.** Extend Containerlab and TopoViewer and contribute back; no forks.
6. **Honest fidelity.** Every lab states what is real, what is modelled and what is approximated.

---

## 3. Architecture

<picture><source media="(prefers-color-scheme: dark)" srcset="diagrams/architecture.dark.svg"><img alt="Isometric diagram: RDMA hosts connected through a simulated lossless switch, with telemetry, showing incast, ECN and CNP feedback, and PFC pause." src="diagrams/architecture.svg"></picture>

*Animated overview. The DCQCN agent, GUI and ibsim are planned; hosts, containerlab and the lab VMs work today.*

```text
┌──────────────────────────────── Learner ────────────────────────────────┐
│  TopoViewer (VS Code / Desktop / Web) + MIRA RDMA pack   │  mira CLI   │
│  Grafana dashboards                                      │  (labs)     │
└───────────────┬──────────────────────────────────────────┴──────┬───────┘
                │ clab-api-server / containerlab                  │
┌───────────────▼─────────────────────────────────────────────────▼───────┐
│                     Linux host (native or arm64 VM)                     │
│                                                                         │
│  ┌─────────────┐   veth   ┌──────────────────────────┐   veth  ┌──────┐ │
│  │ mira-host   │◄────────►│ mira-switch              │◄───────►│ ...  │ │
│  │ rxe / siw   │          │  FRR (BGP) → kernel FIB  │         │      │ │
│  │ rdma-core   │          │  mira-swd (AF_XDP DP):   │         │      │ │
│  │ perftest    │          │   MMU, PFC, ETS, ECN     │         │      │ │
│  │ UCX / MPI   │          │  mira-cli (QoS config)   │         │      │ │
│  │ mira-rp     │          │  /metrics                │         │      │ │
│  │ (DCQCN RP)  │          └──────────────────────────┘         └──────┘ │
│  │ /metrics    │                                                        │
│  └─────────────┘   ┌──────────────┐  ┌────────────┐  ┌───────────────┐  │
│                    │ mira-ibsim   │  │ Telemetry  │  │ mira-ns3      │  │
│                    │ ibsim+OpenSM │  │ VM+Grafana │  │ (fidelity /   │  │
│                    └──────────────┘  └────────────┘  │  offline)     │  │
│                                                      └───────────────┘  │
│  Kernel: rdma_rxe (netns-aware), siw, AF_XDP, eBPF                      │
└─────────────────────────────────────────────────────────────────────────┘
```

---

## 4. Components

### 4.1 `mira-host` (container image)

| Item | Spec |
|---|---|
| Base | Ubuntu LTS, multi-arch (arm64, amd64) |
| RDMA | rdma-core, rxe (RoCEv2) and siw (iWARP) device setup at boot from env vars |
| Tools | perftest, rdmacm-utils, ibverbs-utils, iproute2 (`rdma`, `dcb`), OpenMPI + UCX, OSU micro-benchmarks |
| Host QoS | DSCP marking for RoCE and CNP traffic, `dcb` PFC config (learners configure it the real way) |
| `mira-rp` | Reaction-point agent (DCQCN). tc-ingress eBPF detects CNPs (BTH opcode); per-flow rate state; EDT pacing on egress (fq + skb timestamps). Algorithm in userspace, with standard DCQCN parameters exposed. |
| Exporter | `/metrics`: rxe/siw counters, QP stats, retransmits, CNPs received, current RP rate per flow |
| Traffic | `mira-traffic`: AI patterns (ring allreduce, all-to-all/MoE, incast, elephant + mice) on top of perftest, UCX and MPI |

### 4.2 `mira-switch` (container image), the Tier-2 core

| Subsystem | Spec |
|---|---|
| Control plane | FRR (BGP unnumbered or eBGP underlay, ECMP). Routes go into the kernel FIB in the switch netns. |
| `mira-swd` data plane | Userspace AF_XDP switch on each veth port. Reads FIB and neighbours via netlink (SONiC-style control/data split). |
| Classification | DSCP → TC map (default: RoCE DSCP 26 → TC3, CNP DSCP 48 → TC6) |
| Queues | 8 egress queues per port; scheduler with strict priority + DWRR/ETS |
| MMU | Shared buffer pool; per-queue dynamic threshold (alpha); per-ingress-PG accounting; headroom pool |
| PFC | Per-PG XOFF/XON thresholds, then 802.1Qbb frame generation; per-priority pause on received frames; pause timers |
| PFC watchdog | Storm detection, then drop or forward action (teaches deadlock and storm handling) |
| ECN | Per-queue WRED/ECN profile (Kmin, Kmax, Pmax) marking CE |
| ECMP | 5-tuple hash with configurable seed and fields (teaches polarisation and RoCE entropy via UDP source port) |
| Scaling | `time_scale` / `rate_scale` profile: e.g. a 1 Gb/s link represents 400G, with buffers and thresholds scaled to match |
| `mira-cli` | SONiC-like config schema (QoS maps, buffer profiles, PFC, ECN, watchdog); show commands modelled on real NOS output |
| Exporter | Per port/queue: occupancy, drops, ECN marks, PFC TX/RX per priority, pause duration, watchdog events |

**Decision D1 (proposed):** AF_XDP userspace data plane instead of pure tc/eBPF, because Linux qdiscs can't pause individual priorities or model ingress-PG accounting cleanly. Language: **Rust** (memory safety, performance). Alternative: C with libxdp.

### 4.3 `mira-ibsim` (container image)

- ibsim + umad2sim, OpenSM, infiniband-diags.
- A fabric generator turns a `.clab.yml`-style IB topology (fat-tree, dragonfly) into an ibsim net file.
- Labs cover: SM election and priority, LID assignment, routing engines (minhop, updn, ftree, dfsssp), partitions (P_Keys), `ibnetdiscover` and `ibroute`.
- Clearly labelled **management-plane only**.

### 4.4 `mira-ns3` (later phase)

- Port the HPCC/DCQCN/PFC models to current ns-3 (CMake build).
- **Fidelity mode:** real-time ns-3 switch bridged to veths (low rate, model-accurate MMU).
- **Offline mode:** import the lab topology plus a traffic profile, run in batch, produce flow-completion-time, PFC and queue reports that learners compare against fast mode.

### 4.5 GUI: MIRA RDMA pack for TopoViewer

| Feature | Mechanism |
|---|---|
| Node templates | `mira-host`, `mira-switch`, `mira-ibsim`, VictoriaMetrics, Grafana |
| Live overlay | Link colour by utilisation; badges for PFC pauses, ECN marks, drops, CNPs |
| Dashboards | Grafana bundles: Fabric, Lossless Health, Congestion Control, Per-Flow |
| Lab panel | Current lab step, hints, check status (via the `mira` CLI API) |
| Delivery | Templates and annotations work today; deeper overlay features get contributed upstream (talk to maintainers before building) |

### 4.6 `mira` CLI (learner entry point)

`doctor`, `lab list | start | check | hint | reset | solution`, `scale set`, `report`.

- `doctor` checks: kernel version, rxe netns support, siw, AF_XDP, eBPF, memory and CPU.
- Lab checks are assertions on metrics and state, e.g. "zero drops on TC3", "PFC pauses observed on leaf1:eth3", "rate converged within ±10%".
- Language: Go (matches the Containerlab ecosystem).

---

## 5. Learning curriculum

| Module | Topic | Learner outcome |
|---|---|---|
| M0 | RDMA fundamentals | Verbs, QPs, MRs, rdma-cm; run `ib_write_bw`/`ib_send_lat` |
| M1 | RoCEv2 on a lossy fabric | See go-back-N, retransmits and throughput collapse under drops |
| M2 | Traffic classification | DSCP/PCP, DSCP→TC mapping, ETS bandwidth allocation |
| M3 | PFC and lossless Ethernet | XOFF/XON, headroom sizing, pause propagation, head-of-line blocking |
| M4 | PFC failure modes | Pause storms, PFC deadlock (cyclic buffer dependency), watchdog |
| M5 | ECN and DCQCN | Kmin/Kmax/Pmax tuning, CNP flow, rate convergence, fairness |
| M6 | AI fabric design | Leaf-spine vs rail-optimised, oversubscription, BGP underlay, ECMP entropy and polarisation |
| M7 | AI traffic patterns | Allreduce, all-to-all, incast; job-completion-time impact |
| M8 | iWARP vs RoCEv2 | Loss tolerance, behaviour differences, when each fits |
| M9 | InfiniBand management | SM, LIDs, routing engines, partitions (simulated plane) |
| M10 | Capstone troubleshooting | Broken-fabric scenarios with mixed faults |

Each lab ships: topology, startup configs, a task sheet, automated checks, hints, a solution and a "what's real vs modelled" note.

---

## 6. Platform support

| Platform | Approach | Status target |
|---|---|---|
| Linux amd64/arm64 | Native Containerlab | v0.1 |
| macOS Apple Silicon (M-series) | Colima `mira` profile set up by `vm/colima/mira-vm.sh`: Ubuntu 24.04 VM with a pinned mainline kernel and RDMA modules; Containerlab runs as a container | v0.1 |
| Windows | Not supported (D4); use a Linux VM or cloud VM | Dropped |
| Cloud | Any Linux VM with module loading (not Codespaces-style sandboxes) | v0.2 docs |

**Kernel strategy (validated in P0, see [findings](findings/p0-rdma-on-colima.md)):** rxe passes traffic between containers only on kernels **>= 7.1**, where upstream added rxe netns support. siw works on 6.8 and later.

- The macOS VM pins mainline **7.3.6** (IPv4 RoCE only) and moves to **7.4.y stable**, which carries fix 4af07308d822.
- Linux hosts need >= 7.1 for rxe labs. Older kernels run siw labs only.
- A DKMS rdma_rxe backport is a fallback, not the default. 7.0 lacks the core `dellink` hook, so teardown could leak.
- `mira doctor` enforces this.

---

## 7. Repository layout (monorepo)

```text
clab-mira-rdma/
├── images/
│   ├── mira-host/        # Dockerfile, init, mira-rp, exporter
│   ├── mira-switch/      # FRR, mira-swd, mira-cli, exporter
│   ├── mira-ibsim/
│   └── mira-ns3/         # later
├── swd/                  # Rust AF_XDP data plane (MMU, PFC, ETS, ECN)
├── rp/                   # DCQCN reaction point (eBPF + agent)
├── cli/                  # Go: mira CLI, lab engine, checks
├── traffic/              # mira-traffic AI patterns
├── gui/                  # TopoViewer templates, overlays, Grafana bundles
├── labs/                 # M0–M10: topology, configs, checks, docs
├── kernel/               # DKMS rxe backport, kernel validation
├── vm/                   # macOS lab VM setup (Colima profile + pinned kernel)
├── validation/           # golden scenarios + reference results
├── docs/                 # mkdocs-material site
└── .github/              # CI, release, issue templates
```

---

## 8. Phased delivery

Estimates assume **1 engineer directing Claude Code with subagents** (D3): agents implement, a parallel subagent reviews every change, and up to about 3 workstreams run at once (e.g. P5 GUI next to P3–P4, lab content next to code). Agents don't remove these bottlenecks: maintainer review, kernel/VM debug loops that share one machine, fidelity validation, and upstream/external dependencies. **Target: v1.0, full scope (no cuts), in about 3.5–4 months including buffer.** v0.1–v0.4 are internal milestones (git tags, not announced); v1.0 is the first public release.

| Phase | Scope | Duration | Exit criteria | Release |
|---|---|---|---|---|
| **P0 Foundations** | Kernel validation, `mira doctor`, `mira-host` image, macOS Colima VM setup, Linux validation | 1 wk | Two containers run `ib_write_bw` over rxe and siw on Linux arm64 and amd64 kernels (the Mac's `mira` and `mira-amd64` VMs, D8) | — |
| **P1 MVP** | Lossy fabric (plain Linux router), lab engine, M0–M1 | 1–2 wks | Learner completes M0–M1 end to end with checks | **v0.1 alpha** |
| **P2 Switch v1** | `mira-swd` forwarding + FIB sync, DSCP→TC, ETS, ECN, exporter, `mira-cli` | 2–3 wks | ECN marks observed and counted; M2 lab | v0.2 |
| **P3 Lossless** | MMU, PFC gen/honour, headroom, watchdog, scaling profiles | 3 wks | Zero-drop under incast with PFC; deadlock reproducible; M3–M4 | v0.3 beta |
| **P4 Congestion control** | `mira-rp` DCQCN, CNP path | 2 wks | Flows converge to fair share; M5 | v0.4 |
| **P5 GUI + observability** | TopoViewer pack, Grafana bundles, lab panel (parallel to P3–P4) | 1–2 wks | Live pause/ECN overlay on the topology | with v0.4 |
| **P6 Curriculum v1** | M6–M10, `mira-traffic`, `mira-ibsim` | 2–3 wks | All modules pass CI checks; docs site complete | **v1.0** |
| **P7 Fidelity** | ns-3 port (HPCC models), offline mode first, fidelity mode optional, comparison reports | 1–2 wks (offline) | Golden scenarios agree qualitatively between fast mode and ns-3 | deferred: decide next (D85) |
| **P8 MCP / AI tutor** | MCP server over the lab engine + metrics that turns the learner's own AI harness into a teacher (D85) | TBD (design in progress) | Learners feel a real teacher is guiding them through a lab, in any MCP harness | done: v1.1.0 (2026-12-09) |
| **Close-out: diagrams refresh** | After all planned tasks: regenerate every PlatformCosmo diagram in `docs/diagrams/` from the as-built system. Drop the "(planned)" labels, replace illustrative metric values with measured ones, and add diagrams for new labs and components | about 1 day | Every diagram matches the shipped system; lint and docs-build pass | with the final release |

---

## 9. Validation strategy

| Level | What |
|---|---|
| Unit | MMU thresholds, PFC state machine, WRED, ETS scheduler, DCQCN rate math (property-based tests) |
| Component | `mira-swd` packet tests via veth pairs; PFC frame encode/decode; FIB sync |
| Golden scenarios | 1) PFC-only parking-lot unfairness. 2) DCQCN convergence to fair share. 3) Incast with/without ECN. 4) PFC deadlock on a cyclic topology + watchdog recovery. 5) ECMP polarisation. 6) RoCE vs iWARP under loss. |
| Cross-check | Fast mode vs ns-3 offline: same trends, documented tolerance |
| Lab CI | Every lab's solution must pass its own checks on amd64 and arm64 |
| Performance | Max sustainable scaled rate per port and per topology size on reference hardware (M-series VM, 8-core Linux) |

---

## 10. CI/CD and release

- GitHub Actions: lint, unit tests, multi-arch image builds.
- Lab and integration tests run **locally on the Mac** (`make smoke-all` on the arm64 and amd64 VMs, via a pre-push hook; D8, D10), since they need kernel >= 7.1 modules that hosted runners lack.
- Images on GHCR, signed with cosign, with an SBOM per release.
- Semantic versioning; each release pins Containerlab and kernel compatibility.
- macOS: `vm/colima/mira-vm.sh` with pinned, checksum-verified kernel debs. No VM image artifact.
- Docs: mkdocs-material, with versioned docs per release.

---

## 11. Licensing and governance

| Part | License |
|---|---|
| CLI, images, labs, GUI pack, docs | Apache-2.0 |
| eBPF programs, DKMS rxe backport | GPL-2.0 (kernel requirement) |
| ns-3 port | GPL-2.0 (ns-3 requirement) |

- Contributions under DCO; Code of Conduct; CONTRIBUTING; maintainer guide.
- **Hosting:** GitHub org `mirastacklabs-ai` (`github.com/mirastacklabs-ai/clab-mira-rdma`).
- **Naming check:** confirm with the Containerlab maintainers that the `clab-` prefix is fine for a community project, and check "MIRA" for trademark conflicts.
- No vendor trademarks in product naming; vendor-neutral content.

---

## 12. Risks and mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| rxe netns support needs kernel >= 7.1 (confirmed in P0) | rxe labs blocked on older distro kernels | Pinned mainline kernel in the macOS VM; `mira doctor` gates rxe labs; siw labs on older kernels; DKMS backport as last resort |
| ~~siw netns behaviour unverified~~ | Resolved in P0: siw works between containers on 6.8+ | Shared netns mode, unique device names, bound source IPs |
| AF_XDP on veth throughput too low | Small labs only | Scaling profiles; benchmark early in P2; tc/eBPF fallback for simple modes |
| PFC/MMU timing fidelity in userspace | Misleading behaviour | Scaled time; golden scenarios; ns-3 cross-check; honest notes per lab |
| rxe doesn't implement DCQCN reaction (to verify) | No closed congestion loop | `mira-rp` eBPF reaction point; later propose rxe DCQCN upstream |
| TopoViewer has no plugin API | GUI pack limited | Templates/annotations now; upstream collaboration; fallback panel using the TopoViewer React package |
| Apple Silicon VM friction | macOS users drop off | One-command Colima setup (`mira-vm.sh up`); tested on M-series |
| Hosted CI runners have kernels < 7.1 | rxe labs can't run in GitHub-hosted CI | Self-hosted or VM-based runner with the pinned kernel; siw-only checks on hosted runners |
| Mainline kernel is pre-7.4 and lacks fix 4af07308d822 | IPv6 RoCE teardown race (KASAN UAF) | IPv4 RoCE only until 7.4.y; bump the pin in `mira-vm.sh` |
| Scope creep (IB data plane, GPUs) | Delays v1.0 | Non-goals enforced; roadmap parking lot |
| Maintainer review bandwidth (solo + agents, D3) | Agents produce faster than one person can review; quality slips or work queues | Small PRs; automated gates (unit, golden scenarios, lab CI) before human review; read-only reviewer subagent on every change; good-first-issues and community labs |

---

## 13. Success metrics (12 months after v1.0)

- Time from install to first `ib_write_bw` under 20 minutes on a MacBook.
- At least 90% of lab solutions pass CI on both architectures.
- Community: stars, contributors, community-submitted labs.
- Learner completion rate per module (opt-in telemetry only, off by default).
- At least one upstream contribution accepted (Containerlab, TopoViewer or rxe).

---

## 14. Decisions (decided 2026-11-29)

| # | Decision | Choice |
|---|---|---|
| D1 | `mira-swd` language | Rust + AF_XDP |
| D2 | Config schema style | SONiC-like (skills transfer to real AI fabrics) |
| D3 | Team size and timeline | Solo + Claude Code subagents; full scope; v1.0 (first public release) in about 3.5–4 months; v0.x are internal milestones |
| D4 | Windows support | Dropped; Linux and macOS (Apple Silicon VM) only |
| D5 | Default scale profile | 1 Gb/s sim link = 400G real, with buffers scaled |
| D6 | Telemetry stack | VictoriaMetrics + Grafana as lab nodes (PromQL-compatible, lighter on laptops) |
| D7 | Project hosting | GitHub org `mirastacklabs-ai` |
| D8 | Linux lab validation | Local on the Mac, not CI: GitHub-hosted runner kernels are < 7.1. arm64 uses the `mira` VM; amd64 uses an emulated x86_64 Colima VM, `mira-amd64` (QEMU) (decided 2026-11-30) |
| D9 | Lab host kernel | Same pinned mainline (7.3.6) on both arches; users' Linux hosts need >= 7.1 (`mira doctor`) |
| D10 | Lab-test cadence | `make smoke-all` on both VMs, run by a git pre-push hook when `images/`, `labs/`, `vm/` or `cli/` change; CI runs lint and unit tests only |
| D11 | amd64 emulation | QEMU and `lima-additional-guestagents` installed on the Mac via Homebrew for Colima's x86_64 VM: the only approved exceptions to "install nothing on the host" (2026-11-30) |
| D12 | Missing lab VM | `smoke-all` skips an arch whose Colima profile doesn't exist, with a loud WARN; it fails only on real test failures |
| D13 | Diagram tooling | PlatformCosmo (`pcosmo`) diagrams in `docs/diagrams/`. `node`, `ffmpeg`, `poppler` and `mupdf-tools` installed on the Mac via Homebrew as approved host exceptions (2026-11-30) |
| D14 | Image publishing | CI builds `mira-host` on PRs (no push); pushes to `main` publish `:edge` + `:sha-<short>`; `vX.Y.Z` tags publish versioned images (2026-11-30) |
| D15 | Image signing | cosign keyless (GitHub OIDC / Sigstore) signature, plus SBOM and provenance attestations |
| D16 | Multi-arch build | Native runners (`ubuntu-24.04` amd64, `ubuntu-24.04-arm` arm64), merged into one multi-arch manifest |
| D17 | Kernel 7.4 | Stay on 7.3.6 (IPv4 RoCE) until the first 7.4.y stable, then bump via `mira-vm.sh` + `smoke-all` |
| D18 | Registries | Publish to both `ghcr.io/mirastacklabs-ai/mira-host` and `docker.io/mirastack/mira-host` (same tags and signatures); Docker Hub uses repo secrets `DOCKERHUB_USERNAME` and `DOCKERHUB_TOKEN` and is skipped if they're absent |
| D19 | Lab engine runtime | `mira` runs on the host and drives Docker through the lab VM's context; Containerlab runs as a container; labs are embedded in the binary (Go module `labs/`) and extracted to `~/.mira/labs`. Spec: [specs/p1-mvp.md](specs/p1-mvp.md) (2026-11-30) |
| D20 | M1 drop mechanism | tc netem random loss on the router first, then a stretch task with a `tbf` bottleneck and 2:1 incast tail-drop (2026-11-30) |
| D21 | Lab gate | `make smoke-all` (and so the pre-push hook) runs `mira lab verify --all` on both lab VMs after the P0 smoke (2026-11-30) |
| D22 | v0.1 tag | Tag `v0.1.0-alpha.1` once P1 passes the gate (2026-11-30) |
| D23 | Phase cadence to v1.0 | Each phase: plan → build → gate → merge → tag `v0.N.0-alpha.1` (publishes images), then a short report and on to the next phase without waiting (2026-12-01) |
| D24 | AF_XDP stack | Pure Rust: aya (XDP redirect program + loader) and xdpilone (AF_XDP rings); no libxdp/C deps. eBPF build toolchain (nightly + bpf-linker) lives in a pinned container image (2026-12-01) |
| D25 | `mira-cli` language | Rust, in the `swd/` workspace, sharing the config schema types with `mira-swd` (2026-12-01) |
| D26 | Port speed on amd64 (amends D5) | Per-arch default sim speed: 1000 Mb/s = 400G on arm64 and native hosts; the QEMU amd64 VM defaults to 200 Mb/s with buffers and thresholds scaled the same, because its hosts push only ~395 Mbit/s each and could not congest a 1000 Mb/s port (2026-12-01) |
| D27 | AF_XDP rings (amends D24) | Replace `xdpilone` (EUPL-1.2) with our own AF_XDP ring code over libc, keeping `mira-swd` Apache-2.0; aya stays for the XDP program and loader (2026-12-01) |
| D28 | Host PFC honouring | eBPF pause agent in `rp/` (C, libbpf, GPL): XDP on the host port consumes 802.1Qbb frames; tc-egress eBPF holds paused-priority packets with EDT timestamps in an `fq` qdisc (lossless). Shares machinery with P4's DCQCN pacing (2026-12-02) |
| D29 | Host PFC config surface | `mira-dcb` shim that accepts and prints iproute2 `dcb pfc`/`dcb app` syntax (veth has no DCB support); labs say it's a shim (2026-12-02) |
| D30 | Multi-switch labs on laptops | `mira-swd` sleeps in `poll()` when idle (need-wakeup, timer-driven) instead of spinning; the amd64 lab VM grows to 6 vCPU / 10 GiB (2026-12-02) |
| D31 | Host PFC hold mechanism (amends D28) | A BPF struct_ops qdisc (`sch_bpf`, `CONFIG_NET_SCH_BPF=y` on the pinned 7.3.6 kernel) with per-priority queues whose dequeue skips paused priorities, instead of EDT timestamps in `fq`: EDT fixes a packet's release time at enqueue, so a refreshed (sustained) pause leaked packets. Holds for the whole pause and releases early on XON (2026-12-03) |
| D32 | Host pacing and headroom calibration | While the host PFC qdisc is installed it also paces egress at `MIRA_PORT_SPEED` (a NIC at line rate), so a released pause can't burst faster than the link; the 400G profile's response time is calibrated from measurement so the derived default headroom suffices. Documented as modelled. M0–M2 hosts stay unpaced (2026-12-04) |
| D33 | Headroom slack for the userspace data plane (amends D32) | Default headroom = `2·MTU + (cable + response)·rate + userspace_slack_bytes`, with response time left ASIC-like (50 µs) and a fixed 160 KB slack. Paced peaks were 72 KB (arm64, 1 Gb/s) and 105 KB (amd64, 200 Mb/s): they track veth ring and batch depth, not rate × RTT, so no single response time fits both arches. Headroom sits outside the shared pool. Host pacing burst 8000 B (97–101% of port on both arches). Documented as modelled. `mira-pfcd attach` must survive detach/re-attach in one netns (2026-12-04) |
| D34 | Headroom slack derived from the TX in-flight cap (amends D33) | After the review fixes (MMU XON mid-drain, TX in-flight cap 128 per port), switch-fed ingress peaked at ~258 KB (the upstream switch's in-flight TX frames it can't recall) vs ≤135 KB host-fed, so the fixed 160 KB slack overflowed on inter-switch links. The slack becomes `TX_INFLIGHT_CAP × max(MTU + 18, 2112) + 60 KB margin` from one shared constant in `swd-config`, so the two can't drift: ≈ 340 KB headroom at MTU 1500 (1000 or 200 Mb/s); measured g1 peaks 256 KB switch-fed, ≤ 118 KB host-fed, 0 overflow (2026-12-04) |
| D35 | Deadlock scenario reliability (g4, M4) | More precise PFC made the 4-switch ring deadlock in only ~65% of starts. Tune the scenario's load, buffer profile and start sequence until it deadlocks in ≥ 20/20 starts per arch; no statistical/retry criteria (2026-12-04) |
| D36 | g1 criteria per arch (**reverted** the same day) | First decided as per-arch criteria because amd64 looked inverted; that was a measurement artifact (simultaneous client starts stalled h1's RDMA CM handshake ~30 s, and per-client averages covered different windows). With clients started one at a time and shares from per-ingress switch counters over one common window, amd64 shows the parking-lot pattern too (h3/max 1.68–2.35; arm64 2.6–2.8), so g1 asserts the full criteria on both arches (2026-12-04) |
| D37 | Egress lossless pool | Lossless queues charged their backlog to the egress lossy pool without admission, so under PFC that pool ran at 8–12× its size and starved lossy queue 0 (RDMA CM and control QPs, DSCP 0): handshakes stalled or failed in g1/M4. Add a SONiC-like `egress_lossless_pool`: lossless queues charge it (admission is gated at ingress by PFC), lossy queues keep `egress_lossy_pool`. Lab-level queue-0 reserves become unnecessary (2026-12-05) |
| D38 | perftest from upstream 26.04.17 | The distro perftest (25.x) races in `-R` mode: the server creates its data-QP listener only after its handshake send completes, but the client sends that REQ on receiving the handshake, so the server's CM rejects it (reason 8, invalid service id; ~1 in 6 late starts on a loaded ring) and 25.x's retry path segfaults. Build perftest from the pinned upstream tag 26.04.17 (commit 720b610) in `mira-host`: a rejected client retries after 100 ms, up to 10 times. Keep `-R` in every lab. Also: clients set the RC ACK timeout explicitly (see D39) (2026-12-05) |
| D39 | Watchdog "traffic resumed" is an alive test; RC timeout `-u 16` | With action drop, the PFC watchdog's detect/restore cycle (200 ms + 200 ms) keeps re-forming the ring deadlock, so resumed traffic is bursty (~3–8% of capacity) and a fixed "> 2% over 10 s" check failed ~1 in 10 runs. g4 phase B and M4's matching check now test liveness: storms ≥ 1, drop_pkts > 0, and the ring queue sends in ≥ 60% of 1 s samples over 20–30 s (a deadlock sends 0 every second; a single break that stays broken passes, amended the same day). Clients use perftest `-u 16` (≈ 268 ms): the default `-u 14` (≈ 67 ms) is below PFC/QEMU ACK stalls (up to ~185 ms on amd64) and breaks rxe QPs on replay; `-u 18` (≈ 1 s) recovers too slowly after watchdog drops. Taught as a trade-off (2026-12-05) |
| D40 | P4 host agent | One host agent `mira-rpd` (C + libbpf, GPL-2.0) does NP and RP like a NIC; eBPF detects/enforces, userspace decides; rxe untouched. Spec [specs/p4-dcqcn.md](specs/p4-dcqcn.md) (2026-12-06) |
| D41 | CNP path | NP detects CE in tcx ingress with a per-QP interval filter in BPF; `mira-rpd` builds a standard A17 CNP (DSCP 48, BECN, sender QPN from the rdma netlink QP table, ICRC) and sends it on AF_PACKET; RP consumes CNPs in tcx ingress so rxe never sees one (2026-12-06) |
| D42 | RP enforcement | Per-QP rate limiting in the existing `rp/pfc` `sch_bpf` qdisc, rate read at dequeue (amends §4.1 "fq + EDT", as D31 did); EDT + rbtree is the documented fallback (2026-12-06) |
| D43 | DCQCN flow key | Flow = QP; egress key (daddr, BTH DestQP); ≤ 64 slots per host, overflow counted (2026-12-06) |
| D44 | ECT marking | RP-enabled priorities get ECT(0) set by tcx egress; app-set ECT kept (2026-12-06) |
| D45 | DCQCN math | Integer fixed point, pure module; parameters given as real 400G values plus the scale rule (D49) (2026-12-06) |
| D46 | Switch ECN defaults | Derived `ROCE_LOSSLESS` profile = max(scaled real, calibrated floor), Kmax below the XOFF depth; applied by labs only (2026-12-06) |
| D47 | Host DCQCN metrics | Host `/metrics` lands in P5 with the PFC counters; P4 fixes the metric names and `mira-dcqcn show -j` (2026-12-06) |
| D48 | Fairness measurement | Switch ingress-port counters over one common window with staggered client starts (g1 method, D36) (2026-12-06) |
| D49 | DCQCN timer scale | Per-arch time scale S = measured sim RTT / 8 µs, set by `mira` from the context; displayed times are dilated, explained in M5 (user, 2026-12-06) |
| D50 | DCQCN default | Off in `mira-host`; M5+ labs enable NP/RP explicitly, so M0–M4, g1, g4 are unchanged (user, 2026-12-06) |
| D51 | Host DCQCN config surface | `mira-dcqcn` shim with generic DCQCN-paper parameter names; vendor-neutral (plan §11), `mira-dcb` stays a faithful `dcb` shim (D29) (2026-12-06) |
| D52 | Agent language | C + libbpf in `rp/dcqcn`, same toolchain/image as `rp/pfc` (CLAUDE.md); DCQCN math property-tested with a seeded C harness (2026-12-06) |
| D53 | Fair-share criterion | Jain ≥ 0.95 and every flow within ±20% of fair share over the window, both arches (M5 t3, g2) (user, 2026-12-06) |
| D54 | P4 goldens | g2 (fairness) and g3 (incast with/without ECN), run manually with per-arch references; not in `smoke-all` (user, 2026-12-06) |
| D55 | DCQCN tuning defaults | Derived `ROCE_LOSSLESS` Kmax = the calibrated cap (27 KB at 1000 Mb/s, 6.7 KB at 200 Mb/s), Kmin and Pmax unchanged; R_AI = 0.5% of line ("chosen", 5× the paper) because sim queue noise exceeded the old 6 KB Kmax and froze every rate. S stays idle-RTT based (D49). See [findings/p4-dcqcn-tuning.md](findings/p4-dcqcn-tuning.md) (2026-12-06) |
| D56 | g2 criterion (multi-hop) | g2 passes if DCQCN beats PFC-only in the same script: phase B Jain and h3/max(h1,h2) better than phase A, sw3 XOFF B ≤ 50% A, lossless. D53's absolute fairness applies to single-bottleneck scenarios (M5 t3; g3 corrected by D62). Multi-hop bias (sim queue spikes mark at every hop) is documented, not hidden (user, 2026-12-06) |
| D57 | g3 throughput baseline | Phase B bottleneck throughput ≥ 85% of the bottleneck port's configured rate, both arches (the PFC-only phase swings 47–75 Mb/s on the QEMU-shaped 50 Mb/s port) (user, 2026-12-06) |
| D58 | amd64 DCQCN lab settings | DCQCN labs/goldens on amd64 use the arm64-size lossless pool (≈ 84 KB; spec §9 mitigation, stated in the lab), M5 runs one QP per sender (`-q 1`: fair share 16.7 Mb/s, 1.7× the amd64 R_min floor; R3 Q07), and the amd64 R_min floor allows for QEMU ACK stalls (≈ 9.6 Mb/s, modelled) (2026-12-06) |
| D59 | g3 throughput criterion | Phase B bottleneck throughput ≥ 75% of phase A's in the same run, both over switch-measured time; replaces D57 (85% of configured). Timed correctly, DCQCN B is 66–79% of configured on arm64 and no ECN/DCQCN knob raised it without bringing pauses back ([findings/p4-dcqcn-tuning.md](findings/p4-dcqcn-tuning.md) Tune2). README states the throughput cost (user, 2026-12-06) |
| D60 | M5 amd64 fairness | Keep D53 (±20%). First try lab fixes: 30 s settle and measure later in task 3; rerun 3× amd64 + 2× arm64. If still flaky, revisit (user, 2026-12-06) |
| D61 | M5 task 3 criteria | `t3-xoff-less`: XOFF/s in the t3 window ≤ 100% of t1's (three DCQCN senders vs two PFC-only; arm64 measured 57–84%, the old ≤ 50% compared unequal loads; `t2-xoff-less` keeps ≤ 50% at equal load). `t3-util` ≥ 75% of t1 (was 80; arm64 77.5–79%), matching D59 (user, 2026-12-06) |
| D62 | g3 information-only items | g3's queue 3 high-water mark (B < A) becomes information: one peak sample per window, B was above A in 2 of 6 arm64 runs (260 vs 263 KB) while XOFF (B ≈ 5% of A) and throughput (82–83% of A) held. D56 corrected: D53's absolute fairness applies to M5 t3 only; g3 Jain is information (on one bottleneck PFC alone is already fair; arm64 1.000 in both phases) (user, 2026-12-07) |
| D63 | rp-it retry check on amd64 | The heartbeat wrap (classifier saw a heartbeat ahead of its clock as stale and let a packet overtake its slot) is fixed (`mira_hb_stale`). A rarer reorder remains on x86_64 (1 of 13 runs, cause unknown): the rp-it "no rxe retries" check is a WARN known issue there, FAIL on aarch64; the residual goes to the parking lot ([findings/p4-rp-escape-devname.md](findings/p4-rp-escape-devname.md)) (user, 2026-12-07) |
| D64 | Host exporter | `mira-host-exporter` (Go, `:9102`) reads `rpd.sock`, `mira-dcb -j` and sysfs per scrape; `source_up` per source. Spec [specs/p5-observability.md](specs/p5-observability.md) (2026-12-07) |
| D65 | Live overlay | Per-lab Grafana Canvas dashboard generated by `mira` from topology + annotations; Node Graph fallback if Canvas can't colour connections from data (user, 2026-12-07) |
| D66 | Telemetry default | VictoriaMetrics + Grafana on by default in `mira lab start` (`--no-telemetry`); never in `lab verify`, goldens or fairness legs (user, 2026-12-07) |
| D67 | P5 gate | `obs-it` (M3 with telemetry, assertions through Grafana) joins `smoke-all` (2026-12-07) |
| D68 | Scraping | VictoriaMetrics single node with `-promscrape.config`, 2 s interval, 1 d retention; no vmagent (2026-12-07) |
| D69 | Grafana ports | `127.0.0.1:13000` (arm64 VM) / `13001` (amd64 VM), Lima-forwarded; VictoriaMetrics not published (2026-12-07) |
| D70 | Grafana setup | Anonymous Viewer, login off, embedding on; upstream images pinned by digest; dashboards embedded in `mira` (2026-12-07) |
| D71 | Lab panel | `mira lab panel`: local web page served by the CLI (no JS build), iframes the Topology dashboard (user, 2026-12-07) |
| D72 | Lab progress API | `lab check` stores last results in `state.json`; `lab status --json`; current task = first task not passing (2026-12-07) |
| D73 | TopoViewer pack | Per-lab annotations, `graph-icon` labels, node-template snippet and docs; no fork (2026-12-07) |
| D74 | Upstream contact | Question on external metric feeds posted by the user as srl-labs/containerlab-app#178 and srl-labs/containerlab#3674; P5 doesn't wait (user, 2026-12-07) |
| D75 | P5 release | `v0.5.0-alpha.1` (2026-12-07) |
| D76 | `mira-traffic` | C verbs tool (rdma-cm, persistent QP mesh, TCP barriers, JSON JCT) built in the `mira-host` perftest stage. Spec [specs/p6-curriculum.md](specs/p6-curriculum.md) (user, 2026-12-07) |
| D77 | `mira-ibsim` shape | Multi-container: ibsim fabric node + two OpenSM nodes + admin node from one image; distro ibsim; spike first, single-container SMs as fallback (user, 2026-12-07) |
| D78 | M10 format | Four fixed tickets written as symptom reports, 2–3 mixed faults each; random fault generator parked (user, 2026-12-07) |
| D79 | v1.0 release | P6 merge tags `v1.0.0-rc.1` (images, binaries, docs on GitHub Pages via mike, now the GitHub wiki: D84); `v1.0.0` after task C (user, 2026-12-07) |
| D80 | M6 underlay | FRR eBGP over numbered /31 links in `mira-switch` (`MIRA_FRR=1`); `swd` honours `ECMP.hash_fields`. Unnumbered (RFC 5549) needs `RTA_VIA` + IPv6 neighbour support in `swd-fib`: parked (2026-12-07) |
| D81 | Multi-NIC hosts | `MIRA_RDMA_NETDEV` takes a list, one soft-RDMA device per netdev (2026-12-07) |
| D82 | P6 check style | Balance, JCT and loss checks are relative within one run; no absolute rates (2026-12-07) |
| D83 | VM scheduling | Measuring runs hold a lab VM alone; functional runs (M9, FRR, builds) may share it (2026-12-07) |
| D84 | Docs on the GitHub wiki | Public docs are published to the GitHub wiki, generated from `docs/` (single source) by `tools/wiki/build_wiki.py` on `v*` tags; GitHub Pages, mike and the gh-pages branch are dropped; `mkdocs build --strict` stays as the link and format check. Amends D79 (user, 2026-12-08) |
| D85 | P8 before P7; tutor is bring-your-own-AI | P8 is delivered next and P7 (ns-3) is deferred, decided after P8 (kept in the tracker). The project supplies **no AI**: learners use their own MCP-capable harness (Claude, Antigravity, VS Code, opencode, …). The `mira` MCP server carries the teacher: instructions/prompts that make any harness teach like a human (curriculum-aware, Socratic, follows the graded hint ladder, never hands over answers), plus tools/resources over lab state, checks, hints, metrics and configs. The teacher may also **demonstrate**: besides reading state and running diagnostics it can change config and apply fixes when the learner asks ("show me"), then reset (user, 2026-12-08) |
| D86 | P8 MCP server shape | `mira mcp`: a stdio MCP server built into the Go `mira` binary (official Go MCP SDK), calling the lab engine in-process; ships with the release, one harness config entry. Teacher persona in server instructions, prompts and lab resources. Demonstration tools carry MCP `destructiveHint` so harnesses ask for consent. Optional `--http` later; no separate wrapper runtime (user, 2026-12-08) |
| D87 | P8 course progress | A local, per-learner course tracker that survives stop/reset/upgrade (`$MIRA_HOME/progress.json`), a visual curriculum map with sequencing (optional `requires:` per lab, advisory, never blocking) in the panel, `mira course`, and `mira course export` (JSON/Markdown) to hand to an instructor; no accounts or sync. Resume mid-lab = **fast-forward**: redeploy and replay the solution steps of finished tasks (solution steps tagged by task), keeping their passes (user, 2026-12-08) |
| D88 | P8 demonstrations | A demonstration runs only on the learner's request, counts as all of that check's hints revealed, and keeps its config so the lesson continues; checks it makes pass are recorded **assisted** in the tracker. `redo` (fast-forward to the task start) lets the learner clear the mark (user, 2026-12-08) |
| D89 | P8 teacher notes | Every lab gets a `teacher.md` (learning goals, the concept behind each check, common misconceptions, Socratic questions, which counter proves what), served by `mira mcp` as a resource (user, 2026-12-08) |
| D90 | P8 visibility | The tutor is a headline feature: a README section near the top (what, sample transcript, 3-line setup), a docs page "Learn with your own AI tutor" with per-harness setup, and a short recorded real session. "Works with X" is claimed only for harnesses actually tested (user, 2026-12-08) |
| D91 | P8 tutor quality pass | A Claude Code subagent role-plays a learner per lab script to tune the persona and teacher notes; then the user runs one real session in Claude Code, which supplies the README transcript and recording and makes Claude Code the first tested harness (user, 2026-12-08) |
