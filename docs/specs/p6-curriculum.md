# P6 spec: Curriculum v1 (M6–M10, `mira-traffic`, `mira-ibsim`, docs) → v1.0

Status: **agreed 2026-12-07** on branch `p6-curriculum`; decisions D76+ in [plan §14](../plan.md#14-decisions-decided-2026-11-29) (§11).
Exit criterion (plan §8): every module M0–M10 passes its own `mira lab verify` on amd64 and arm64 (`smoke-all`), and the
docs site is complete. Release: see §10. Task B (prebuilt `mira` binaries) ships with P6.

**Inputs (2026-12-07).**

- **Labs:** `lab.yaml` (tasks, `checks` with `exit` / `regex` / `number` expects, hints, `solution` steps), a `.clab.yml`,
  annotations, `README.md`, `solution.md` (`cli/internal/labspec/spec.go`, `cli/internal/lab/check.go`). Every lab
  uses `kind: linux` with `mira-host` / `mira-switch`. No lab uses siw, FRR or ECMP yet.
- **Switch:** FRR is installed in `mira-switch` but off. `swd-fib` does ECMP with a seeded 5-tuple hash and the
  CONFIG_DB `ECMP` table carries `hash_seed` and `hash_fields`, **but the data path ignores `hash_fields`** (`dp.rs`
  hashes the full tuple). rxe derives the RoCEv2 UDP source port from the QPN, so entropy is per QP.
- **Host:** Ubuntu 26.04 base; perftest 26.04.17 built in its own stage (libibverbs/librdmacm dev libs), OpenMPI and
  UCX (`ucx-utils`), iperf3. No OSU benchmarks, no traffic tool. `mira-host-init` attaches one soft-RDMA device
  (`MIRA_RDMA=rxe|siw|none`) to one netdev (`MIRA_RDMA_NETDEV`, default `eth1`).
- **ibsim (research 2026-12-07):** packaged (`ibsim-utils`, `libumad2sim0`, arch any; noble 0.10, Debian 0.12) with
  `opensm` and `infiniband-diags`. No kernel modules: `libumad2sim.so` (LD_PRELOAD) replaces `/dev/umad*`. Remote
  clients over UDP (`IBSIM_SERVER_NAME`, port 7070 + client id), at most 10 clients, one SM per simulated node
  (`SIM_HOST`). Console (`Unlink`, `ReLink`, `PerformanceSet`, ...) reads stdin. MAD layer only: no data plane.
  Unverified: multi-SM election, routing engines, partitions, `ibroute`/`ibtracert` under umad2sim.
- **Golden:** g1–g4 run by hand. Plan §9 still lists g5 (ECMP polarisation) and g6 (RoCE vs iWARP under loss).
- **Release:** `image.yml` publishes signed images; no binary release, no goreleaser. Docs: mkdocs nav has M0–M5 and
  the GUI pages; no published site. The repo is public.

## 1. Scope

| In | Out (later) |
|---|---|
| `mira-traffic`: ring allreduce, all-to-all, incast, elephant + mice; JCT and per-flow results as JSON | NCCL/GPU semantics, real collectives tuning |
| M6 AI fabric design: leaf-spine vs rail-optimised, oversubscription, FRR eBGP underlay, ECMP entropy, polarisation | 3-tier fabrics, adaptive routing, packet spraying |
| M7 AI traffic patterns: pattern × fabric setting → JCT | Job schedulers, multi-tenant isolation |
| M8 iWARP (siw) vs RoCEv2 (rxe) under loss | Real iWARP NIC offload behaviour |
| `mira-ibsim` image + M9 InfiniBand management (management plane only) | IB data plane, credit flow control, ibsim dashboards |
| M10 capstone: broken fabrics with mixed faults | Randomised fault generator (parking lot) |
| `swd`: honour `ECMP.hash_fields` | New hash algorithms |
| Golden g5 (polarisation), g6 (RoCE vs iWARP under loss), with references for both arches | Fast mode vs ns-3 (P7) |
| Docs site complete (§8); prebuilt `mira` binaries (§9) | Diagrams refresh (task C, after P6) |

## 2. `mira-traffic` (plan §4.1, D76)

A small C program (Apache-2.0, libibverbs + librdmacm) in `traffic/`, built in the `mira-host` perftest stage (same dev
libs, no new toolchain), installed as `/usr/local/bin/mira-traffic`.

- **Job model:** one process per rank, started on each host (`mira-traffic run --pattern P --rank N --hosts
  10.0.1.1,10.0.2.1,... [--size 64M] [--iters 5] [--qps 1] [--tos 106] [--port 18700] [--out f.json]`). Rank 0 is the
  coordinator: ranks join over a TCP control socket, then rdma-cm sets up a **persistent QP mesh** (only the pairs the
  pattern needs) before the clock starts, so connection setup is outside the JCT. Step barriers go over the TCP socket.
  Join timeout and clean exit on any peer failure (no hang: lab checks and gates depend on it).
- **Patterns:** `allreduce` (ring: reduce-scatter + allgather, 2(N−1) steps of S/N RDMA WRITEs to the right neighbour;
  data movement only, no arithmetic: stated as modelled), `alltoall` (every rank writes S/N to every other rank,
  all at once), `incast` (ranks 1..N−1 write S to rank 0), `mice` (elephant: rank 1 → rank 0 for the whole job; mice:
  every other rank sends 4 KB ping-pongs to rank 0 at a fixed interval, latency samples).
- **Results (JSON, one per rank; rank 0 writes the job file):** pattern, ranks, size, iters, per-iteration JCT, JCT
  p50/max, per-step time, bytes and Gb/s per peer, mice latency p50/p99/max. Times are wall clock in the sim; docs
  say JCT is relative between settings, never a real-hardware prediction.
- **Traffic class:** `--tos` sets the IP TOS (DSCP + ECT) through rdma-cm, as perftest `-T` does, so PFC/ECN/DCQCN
  behave as in M3–M5.
- **Tests:** pure schedule and statistics code behind a seeded C harness (as `rp/dcqcn`); `traffic-it` on the VMs runs
  every pattern on a 4-host lossless fabric and checks the JSON (§10).

## 3. M6: AI fabric design

Outcome: the learner can explain why AI fabrics are leaf-spine/rail-optimised, size oversubscription, bring up an eBGP
underlay with ECMP, and diagnose low entropy and polarisation from counters.

- **Topology (≤ 4 switches with FRR, ≤ 4 hosts, so the amd64 QEMU VM keeps up):** spine1, spine2, rail leaves leaf1
  (rail 0) and leaf2 (rail 1); "servers" with two NICs each (`eth1` → leaf1, `eth2` → leaf2, one rxe device per NIC:
  `mira-host-init` learns a list in `MIRA_RDMA_NETDEV`). Rail-aligned traffic stays on one leaf; cross-rail traffic
  crosses a spine. Polarisation needs two ECMP stages in series: parallel spine→leaf links give the second stage. The
  final wiring is the M6 task's call within these limits.
- **Underlay:** FRR eBGP over numbered /31 links (one ASN per switch; D80, unnumbered parked), `maximum-paths`, routes into the kernel FIB, which `swd-fib`
  already follows. `mira-switch-init` starts FRR only when the lab enables it (`MIRA_FRR=1`, new).
- **Tasks:** t1 underlay up (one leaf has a broken neighbor statement; ECMP routes with two next hops); t2 rail-aligned
  vs cross-rail traffic (hops, spine counters); t3 entropy (`hash_fields` = IPs only puts every QP on one uplink;
  adding `src_port` spreads them; per-uplink TX counters); t4 polarisation (two ECMP stages with the same seed leave a
  link idle; per-switch seeds fix it); t5 oversubscription (a 2:1 uplink profile, measured all-to-all throughput).
- **Checks:** FRR state (`vtysh -c 'show bgp summary json'`), `mira-cli` route/port counters; balance criteria are
  relative (max/min uplink bytes), never absolute rates (D56 lesson).
- **swd change:** `dp.rs` hashes only the configured `hash_fields` (default: all five); unit tests in `swd-fib`.

## 4. M7: AI traffic patterns

Outcome: the learner runs allreduce, all-to-all and incast on one fabric and sees how lossless/ECN/DCQCN settings change
job completion time (JCT) and tail latency of mice.

- Topology: M5-style lossless leaf-spine with 4 hosts (reuse M5's DCQCN wiring).
- Tasks: t1 ring allreduce baseline JCT; t2 all-to-all on an oversubscribed uplink (PFC pauses, JCT); t3 incast with
  and without DCQCN (JCT and XOFF); t4 elephant + mice (mice p99 with and without ECN on the shared queue).
- Checks: relative, same run (setting B vs A), from `mira-traffic` JSON results and switch counters.

## 5. M8: iWARP vs RoCEv2

Outcome: the learner sees go-back-N RoCE collapse under random loss while siw (TCP) degrades gracefully, and knows when
each fits.

- Topology: two host pairs, one rxe and one siw (`MIRA_RDMA=siw`), through one `mira-switch` with a lossy port
  (netem on the hosts' egress, on the host side of the link: the switch's AF_XDP ports bypass qdiscs, so netem on the
  switch-side veth does nothing) and no PFC.
- Tasks: t1 baseline both at 0% loss; t2 loss sweep (0.1%, 1%): RoCE throughput falls far more than iWARP; t3 PFC
  makes RoCE lossless again on congestion (but not on bit errors: netem loss stays); t4 latency comparison.
- Checks: ratios within the same run (iWARP/RoCE throughput at 1% loss > X), retransmit counters (`out_of_seq`,
  `rnr`/`seq_err` on rxe; TCP retransmits on siw).
- Golden **g6** is the scripted version of t2 (both arches, references).

## 6. `mira-ibsim` and M9: InfiniBand management (plan §4.3, D77)

**Image `mira-ibsim`** (Apache-2.0 files; ibsim is GPL-2.0/BSD, used as packaged): Ubuntu 26.04 (same digest as
`mira-host`) + `ibsim-utils`, `libumad2sim0`, `opensm`, `infiniband-diags`, `jq`. Built multi-arch and signed like the
other images. Roles via `MIRA_IBSIM_ROLE`:

| Role | Runs | Learner surface |
|---|---|---|
| `fabric` | `ibsim -s <net file>` (remote mode, UDP 7070+) with its console on a fifo | `mira-ibsim-ctl unlink S2 3`, `relink`, `perf-set` (wraps console commands) |
| `sm` | supervised `opensm` under umad2sim, `SIM_HOST=<node>`, GUID from the net file, `opensm.conf` + `partitions.conf` in `/etc/opensm` | `mira-sm restart`, edit conf, `sminfo` |
| `admin` | idle; diags on `PATH` through wrappers that set `LD_PRELOAD` and the server env | `ibnetdiscover`, `ibroute`, `ibtracert`, `smpquery`, `saquery`, `sminfo`, `perfquery` typed as on real IB |

**Generator `mira-ibfab`** (Go, in `cli/cmd/mira-ibfab`, static binary in the image): `fat-tree` (2-level, k-ary,
leaves × spines × HCAs per leaf) and `dragonfly` (small: groups × routers × hosts), explicit GUIDs, emits the net file
plus `root_guids` for ftree/updn. Golden-file tests.

**M9 lab:** nodes `fabric`, `sm1`, `sm2`, `admin` (all `mira-ibsim`, no telemetry nodes, no kernel modules). Fabric:
fat-tree 2 spines × 4 leaves × 2 HCAs (generated, shipped in the lab). Tasks: t1 discovery (`ibnetdiscover`: switch
and HCA counts, LIDs); t2 SM election and priority (raise `sm2` priority, handover, `sminfo` shows the new master);
t3 routing engines (minhop → ftree with root GUIDs; `ibroute` LFTs, `ibtracert` paths spread over both spines);
t4 partitions (`partitions.conf`, two P_Keys, membership via `smpquery pkeys`/`saquery`); t5 link failure (`unlink` a
spine link, the SM resweeps, paths avoid it). Every check is a MAD query result: deterministic, both arches.
"What's real vs modelled": real OpenSM and diags over simulated MADs; no data plane, counters only when set.

**Spike first (T1):** packages on 26.04 for both arches, remote clients across containers, two SMs on one ibsim
(election, priority, handover), each routing engine, partitions, `ibroute`/`ibtracert`, `Unlink`. Fallback if
multi-SM fails: SMs as two processes in one `sm` container (the user's second option), M9 t2 adjusted.

## 7. M10: capstone troubleshooting (D78)

Fixed tickets on one fabric (M6's FRR leaf-spine plus M5's DCQCN host wiring), faults injected at deploy by the
topology's `exec` steps. Each task is a **symptom report** ("the allreduce job takes 3× longer since the change
window"), never the cause; 2–3 faults per ticket, mixed layers. Candidate faults: DSCP→TC map mismatch on one leaf
(RoCE lands in a lossy queue), PFC off for priority 3 on one port, missing ECN profile on a spine queue, DCQCN off on
one host, ECMP `hash_fields` without `src_port`, a BGP neighbor down, an MTU mismatch on one link. Four tickets; the
M10 task picks the final set so every fault is detectable from counters or show commands.

Checks test both the symptom (a `mira-traffic` job or perftest run meets a relative target) and each root cause (the
config is right). Hints are graded: symptom → where to look → the fix. A seeded random fault generator goes to the
parking lot.

## 8. Docs site complete

Published with **mike** (versioned) to GitHub Pages by a workflow on tags (`v1.0.0-rc.1` publishes as `1.0` with alias
`latest`, D79). Contents:

- Lab pages M6–M10; `mira-traffic` and `mira-ibsim` pages; "what's real vs modelled" per lab.
- Reference: `mira` CLI (generated from cobra), `mira-cli` show/config commands, CONFIG_DB schema, metrics names
  (switch `:9101`, host `:9102`).
- Install: macOS (Colima VMs) and native Linux (kernel ≥ 7.1, module list), troubleshooting, FAQ.
- Release notes / `CHANGELOG.md`, compatibility (Containerlab, kernel, images) per plan §10.
- Specs, findings and handoff stay in the repo but out of the public nav (plan and P1 spec move out too).

## 9. Task B: prebuilt `mira` binaries

- `mira` for darwin/arm64, linux/amd64, linux/arm64 built by goreleaser in a container on tag push; GitHub release
  with archives, `checksums.txt`, SBOM, and cosign keyless signatures (D15 pattern). `mira version` prints tag + commit.
- Install docs: download, verify (`cosign verify-blob`), put on `PATH`. No Homebrew tap in v1.0 (parking lot).

## 10. Gate and release

- Release (D79): P6 merges as **`v1.0.0-rc.1`** (images incl. `mira-ibsim`, binaries, docs site). Task C (diagrams)
  follows; then **`v1.0.0`**. Any announcement is the user's call.
- `smoke-all` gains: M6–M10 in `lab verify --all` (automatic), `ibsim-it` (image + M9 checks), `traffic-it`
  (`mira-traffic` patterns on a 4-host lossless fabric). Target ≤ 35 min with both VMs in parallel.
- g5 and g6 are manual goldens with references (as g1–g4).

## 11. Decisions (2026-12-07)

| # | Decision |
|---|---|
| D76 | `mira-traffic` = C verbs tool (rdma-cm, persistent QP mesh, TCP barriers, JSON JCT) built in the `mira-host` perftest stage; not MPI/OSU, not scripted perftest (user, 2026-12-07) |
| D77 | `mira-ibsim` multi-container: ibsim fabric node + two OpenSM nodes + admin node from one image (roles); ibsim from the distro package; spike first, single-container SMs as the fallback (user, 2026-12-07) |
| D78 | M10 = four fixed tickets written as symptom reports, 2–3 mixed faults each; random fault generator parked (user, 2026-12-07) |
| D79 | Release: P6 merge tags `v1.0.0-rc.1` (images, binaries, docs on GitHub Pages via mike); `v1.0.0` after task C (user, 2026-12-07) |
| D80 | M6 underlay: FRR eBGP over numbered /31 links in `mira-switch` (`MIRA_FRR=1`); `swd` honours `ECMP.hash_fields` (default all five). Unnumbered (RFC 5549) fails: `swd-fib` ignores `RTA_VIA` next hops (T4); parked |
| D81 | Multi-NIC hosts: `MIRA_RDMA_NETDEV` takes a list, one soft-RDMA device per netdev |
| D82 | P6 lab checks on balance, JCT and loss are relative within one run (D56 lesson); no absolute rates |
| D83 | VM scheduling: measuring runs (M6 t3–t5, M7, M8, g5, g6, `traffic-it`) hold the VM alone; functional runs (M9, FRR, builds) may share it |

## 12. Work breakdown (Sonnet unless noted; every brief repeats the CLAUDE.md waiter/cleanup rules)

| # | Task | Depends | Verify |
|---|---|---|---|
| T1 | Spike: `mira-ibsim` feasibility (§6 list) on the arm64 VM | — | finding `docs/findings/p6-ibsim-spike.md` |
| T2 | `swd`: honour `hash_fields`; unit tests | — | `rust-test`; swd-it on one VM |
| T3 | `mira-traffic` (C) + harness tests + `mira-host` build stage | — | unit tests in container; every pattern by hand on one VM |
| T4 | `mira-switch` FRR (`MIRA_FRR=1`, supervised, `frr.conf` from the lab); `mira-host-init` NIC list (D81) | — | two-switch eBGP unnumbered: ECMP route in the kernel FIB and used by `swd` |
| T5 | Task B: goreleaser in a container, `release.yml` (binaries, checksums, SBOM, cosign), `mira version` | — | `goreleaser --snapshot` in a container; workflow lint |
| T6 | `mira-ibsim` image, `mira-ibfab`, M9 lab | T1 | M9 verify on both arches |
| T7 | M8 lab + g6 | — | M8 verify, g6 references, both arches |
| T8 | M6 lab + g5 | T2, T4 | M6 verify, g5 references, both arches |
| T9 | M7 lab + `traffic-it` | T3 | M7 verify, `traffic-it` 2× each arch |
| T10 | M10 lab | T3, T4, T8 | M10 verify, both arches |
| T11 | Docs: lab pages, reference, install, changelog, nav, mike + Pages workflow (D79) | labs | `docs-build lint`; mike deploy dry run |
| T12 | `smoke-all` legs (`ibsim-it`, `traffic-it`), image CI for `mira-ibsim` | T6, T9 | full `smoke-all` |

Waves: 1 = T1 (arm64 VM) ∥ T2 ∥ T3 ∥ T4 (amd64 VM for its check) ∥ T5 (containers only); 2 = T6 ∥ T7 ∥ T8 ∥ T9
under D83; 3 = T10, T12; 4 = T11. Agents run `mira` from their own scratch copy.

**QA (qa-reviewer, read-only):** R1 after T3 (C memory safety, untrusted control-socket input, timeouts); R2 after
the labs (criteria, flake risk, real-vs-modelled honesty, as P4 R3); R3 (Opus) on the release workflow (permissions,
signing, supply chain). Then `caffeinate -i make smoke-all`, PR, merge (user OK), tag `v1.0.0-rc.1`.

## 13. Risks

| Risk | Mitigation |
|---|---|
| Multi-SM or a routing engine fails under ibsim | T1 spike first; fallback in §6; drop the failing engine from t3 with a note |
| Four FRR switches + rxe hosts overload the amd64 QEMU VM | ≤ 4 switches; relative checks (D82); D83 scheduling; measure CPU in T8 |
| `mira-traffic` hangs a lab or gate on a dead peer | join/step timeouts, exit non-zero, `traffic-it` kills on timeout |
| siw behaves differently on 7.3.6 under netem | T7 measures first; M8 criteria from measured ratios on both arches |
| `smoke-all` grows past ~35 min | measuring legs stay short; goldens stay manual |
| Pages/mike setup needs repo settings | preflight before T11: Pages source = `gh-pages` branch (ask the user if it isn't set) |

## 14. As built (QA R2)

- M8/g6: loss is netem on the hosts' egress (c1 and c2, `eth1` and `eth2`), not on the switch-side veth: AF_XDP ports
  bypass qdiscs (§5). TCP retransmits are `nstat -z` deltas since an `nstat -n` reset.
- M9: `mira-sm engine` needs a running OpenSM and reads only the log since its last start (the supervisor writes a start
  marker); the t3 checks also require `routing_engine ftree` in each SM's config.
- Checks read the running config with `mira-cli show runningconfiguration` (read-only), never `config save`.
- Docs publishing (D84, 2026-12-08): the site went to the GitHub wiki instead of Pages with mike (T11, D79 amended).
