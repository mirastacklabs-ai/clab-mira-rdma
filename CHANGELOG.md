<!-- SPDX-License-Identifier: Apache-2.0 -->
# Changelog

All notable changes to clab-mira-rdma. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/);
versions follow [Semantic Versioning](https://semver.org/). Releases before 1.0.0 are internal alpha milestones, one per
development phase (P1 to P5). The phase specs under `docs/specs/` have the detail.

## v1.1.1 (2026-12-09)

### Changed

- Tutor docs: opencode tested end to end (opencode 2.4.5, free model), with a setup section and its caveat:
  opencode runs MCP tools without asking.
- Tutor persona: the tutor must write the "what will change, which task is marked assisted" line as visible text
  before calling `apply` or `demo_fix`, since some harnesses don't ask the learner first.

## v1.1.0 (2026-12-09)

### Added

- `mira mcp`: a local MCP tutor server (stdio) that teaches the labs Socratically with the learner's own AI harness.
  Read-only `show` on lab nodes, `query_metrics`, per-lab teacher notes, check and hint tools, and demonstrations
  (`apply`, `demo_fix`) that mark the task assisted (P8).
- `mira course`: course progress kept in `$MIRA_HOME/progress.json` (who passed each check, hints, time), with
  `resume` (replays earlier tasks), `redo`, `export` (markdown or JSON) and `forget`. Passes during a demonstration or
  a replay are never recorded as the learner's own (P8).
- Panel: a Course view with the curriculum map and per-task status, and a Resume button; MiraStack brand and light
  theme (P8).
- Labs: task-tagged solution steps and `requires:` on every lab, per-task `mira lab verify`, and teacher notes for
  M0 to M10 (P8).
- `mira lab solution` records every hint as revealed, and `--apply` marks every task assisted (P8).
- Claude Code tested end to end with `mira mcp` (P8).
- Docs: "Learn with your own AI tutor" page and a README section for `mira mcp` and `mira course` (P8).

### Changed

- `mira course resume` and the panel's Resume start the lab with telemetry, like `mira lab start`; use
  `--no-telemetry` to skip it.

## v1.0.0 (2026-12-08)

The first stable release: everything below, which shipped as `v1.0.0-rc.1` on 2026-12-07, plus the close-out task C.

### Added (since 1.0.0-rc.1)

- Diagrams for the switch data plane, the DCQCN loop (M5), the M6 AI fabric, M9 InfiniBand management (ibsim) and the
  release pipeline.

### Changed (since 1.0.0-rc.1)

- Every diagram matches the shipped system: no "(planned)" components; the architecture diagram's values are measured
  (g3 incast reference, arm64 sim).
- Documentation is published to the GitHub wiki, generated from `docs/` (`make wiki`); GitHub Pages and mike are removed.
  `mkdocs build --strict` stays as the link and format check.

## v1.0.0-rc.1 (2026-12-07)

Phase P6: the curriculum is complete, and the project is installable and documented as a product.

### Added

- Labs M6 (AI fabric design), M7 (AI traffic patterns), M8 (iWARP vs RoCEv2), M9 (InfiniBand management) and M10
  (capstone troubleshooting).
- `mira-traffic`: AI collective traffic patterns (allreduce, alltoall, incast, mice) over RDMA WRITE, with JSON job
  results. Built into the `mira-host` image.
- `mira-ibsim` image: `ibsim`, OpenSM 3.3 and `infiniband-diags` in three roles (`fabric`, `sm`, `admin`), with the
  `mira-ibsim-ctl` and `mira-sm` tools, and a fat-tree and dragonfly net file generator.
- Optional FRR (BGP) in `mira-switch` with `MIRA_FRR=1`; ECMP `hash_fields` and `hash_seed` honoured in the data path;
  `MIRA_RDMA_NETDEV` accepts a list for multi-NIC hosts.
- Prebuilt `mira` binaries for macOS Apple Silicon, Linux amd64 and Linux arm64, with checksums, SPDX SBOMs and keyless
  cosign signatures. `mira version` prints the tag, commit and date.
- Documentation, published to the GitHub wiki: install guides for macOS and Linux,
  reference (generated `mira` CLI, `mira-cli`, CONFIG_DB schema, metrics, host tools, environment variables),
  troubleshooting, FAQ, compatibility and this changelog.
- Golden scenarios g5 (ECMP polarisation) and g6 (RoCE against iWARP under random loss), and the `traffic-it` gate
  (every `mira-traffic` pattern on a lossless fabric), run by `make smoke-all`.

### Changed

- The public docs navigation no longer lists the engineering plan and the P1 spec; they stay in the repository.

### Fixed

- `mira lab start` or `mira lab reset` right after `mira lab stop` could fail with "Failed to read topology file".
  Every start and reset now extracts the lab into a fresh run directory.

## v0.5.0-alpha.1 (2026-12-07)

P5: GUI and observability.

### Added

- Telemetry nodes (VictoriaMetrics and Grafana) added to every lab by `mira lab start`; `--no-telemetry` opts out.
- Dashboards: Topology (live overlay), Fabric, Lossless Health, Congestion Control and Per-Flow.
- `mira lab panel`: tasks, checks, hints and the live topology in one local page.
- Host exporter `mira-host-exporter` on `:9102` and the switch exporter on `:9101`.
- TopoViewer integration.

## v0.4.0-alpha.1 (2026-12-07)

P4: DCQCN.

### Added

- Notification point and CNP generation, and the `mira-rpd` reaction point with per-queue-pair rate limiting in a BPF
  qdisc (`mira-dcqcn` to control it).
- `ROCE_LOSSLESS` ECN marking on the switch.
- Lab M5 (ECN and DCQCN); golden scenarios g2 and g3.

## v0.3.0-alpha.1 (2026-12-05)

P3: lossless fabric.

### Added

- Shared-buffer MMU in the switch, PFC on the switch and on hosts (`mira-pfcd`, `mira-dcb`), headroom accounting and
  the PFC watchdog.
- Labs M3 (lossless RoCE with PFC) and M4 (PFC deadlock and watchdog); golden scenarios g1 and g4.

## v0.2.0-alpha.1 (2026-12-03)

P2: switch v1.

### Added

- `mira-swd`, a userspace AF_XDP switch data plane (Rust), with DSCP to traffic class mapping, ETS scheduling and ECN
  marking; the SONiC-style CONFIG_DB and `mira-cli`; the `mira-switch` image.
- Lab M2 (traffic classes and ECN).

## v0.1.0-alpha.1 (2026-11-30)

P1: MVP.

### Added

- The `mira` CLI and lab engine (`mira lab list|start|status|check|hint|reset|solution|stop`, `mira doctor`).
- The `mira-host` image with the Linux RDMA stack (rxe, siw, perftest).
- Labs M0 (RDMA fundamentals) and M1 (lossy RoCE).
- Colima lab VMs on a pinned mainline kernel.
