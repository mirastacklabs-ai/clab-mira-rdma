# P5 spec: GUI and observability (telemetry nodes, Grafana, live overlay, lab panel, host `/metrics`)

Status: **agreed 2026-12-07; built on branch `p5-observability` (T1-T8, T9 docs; release pending)**; decisions D64–D75 in [plan §14](../plan.md#14-decisions-decided-2026-11-29) (§9).
Exit criterion (plan §8): a live pause/ECN overlay on the lab topology. Release: tag `v0.5.0-alpha.1`.

**Inputs (2026-12-07).** The switch already exports stable `mira_*` names on `:9101/metrics` (P2/P3). The host has no
endpoint: DCQCN state is JSON on `/run/mira/rpd.sock`, PFC state is `mira-dcb -j pfc show`, and the rxe counters are in
sysfs. TopoViewer moved to `srl-labs/containerlab-app` (VS Code, desktop, web; MIT). It has no plugin API and no
external metrics feed, and node templates are per-user settings, not topology state. Grafana 13 dropped the Angular
Flowcharting panel; the built-in Canvas and Node Graph panels remain.

## 1. Scope

| In | Out (later) |
|---|---|
| Host exporter `mira-host-exporter` on `:9102/metrics` (D47 names + PFC + rxe counters) | Per-packet tracing, INT, pcaps in the GUI |
| VictoriaMetrics + Grafana as lab nodes, added by `mira lab start` | Long-term storage, alerting, remote-write |
| Grafana bundles: Fabric, Lossless Health, Congestion Control, Per-Flow | ibsim dashboards (P6, with `mira-ibsim`) |
| Generated per-lab **Topology** dashboard: Canvas overlay (link util, PFC/ECN/drop/CNP badges) | A TopoViewer fork or plugin |
| `mira lab panel` (local web page) + `mira lab status --json` | Multi-user / remote access, auth |
| TopoViewer pack: per-lab annotations, `graph-icon` labels, node-template snippet, docs | Upstream overlay features (draft discussion only, D74) |
| `obs-it` component test in `smoke-all` | Telemetry inside `lab verify` (D66) |

## 2. Architecture

```text
 Mac (or Linux host)                         lab VM (colima-mira / colima-mira-amd64), clab mgmt bridge
 ┌──────────────────────────┐                ┌───────────────────────────────────────────────────────────┐
 │ mira lab panel :13100    │   docker ctx   │ hosts: mira-host-exporter :9102 ─┐                        │
 │  tasks · checks · hints  │ ─────────────► │ switches: mira-swd :9101 ────────┼─ scrape 2 s ─► vm :8428 │
 │  <iframe> Topology dash  │                │                                  │                  │     │
 │ browser ─► localhost:130x│ ◄─ lima fwd ── │ grafana :3000 (published 127.0.0.1:1300x) ◄─ PromQL ─┘     │
 └──────────────────────────┘                └───────────────────────────────────────────────────────────┘
```

- `mira lab start` extracts the lab (as today), then, unless `--no-telemetry`, appends two nodes to the extracted
  topology (`vm`, `grafana`), writes `scrape.yml` and the Grafana provisioning tree next to it, and generates the
  lab's Topology dashboard (§5). Nothing is added to the lab sources; `lab verify` and the gate never add them (D66).
- Scrape targets come from the topology: nodes whose image is `mira-switch` → `:9101`, `mira-host` → `:9102`, by
  container name over the clab management network (Docker DNS). Interval 2 s (D68).
- Grafana publishes on `127.0.0.1:<port>` in the VM; Lima forwards it to the Mac. Ports per context so both VMs can run
  labs at once: `colima-mira` 13000, `colima-mira-amd64` 13001, other contexts 13002+ (D69). VictoriaMetrics is not
  published (Grafana proxies queries).

## 3. Host exporter `mira-host-exporter` (D47, D64)

Go, Apache-2.0, static binary in `cli/cmd/mira-host-exporter`, copied into `mira-host`; started by `mira-host-init`
(env `MIRA_EXPORTER`, default on). Reads on each scrape, never caches more than one scrape:

| Source | Metrics |
|---|---|
| `rpd.sock` `counters` (when `mira-rpd` runs) | `mira_host_cnp_sent_total`, `mira_host_cnp_rx_total`, `mira_host_cnp_suppressed_total` `{dev,prio}`; `mira_host_rp_rate_cuts_total{dev}`; `mira_host_rp_slots_full_total{dev}`; `mira_host_np_ce_total{dev}` |
| `rpd.sock` `flows` | `mira_host_rp_rate_bps{dev,qpn,peer}`, `mira_host_rp_target_bps{…}`, `mira_host_rp_alpha{…}` (0–1) |
| `mira-dcb -j pfc show dev <if>` | `mira_host_pfc_tx_total{dev,priority}` (requests), `mira_host_pfc_rx_total{dev,priority}` (indications), `mira_host_pfc_drops_total{dev,priority}`, `mira_host_pfc_enabled{dev,priority}` |
| `/sys/class/infiniband/<dev>/ports/1/hw_counters/*` | `mira_host_rdma_counter_total{dev,counter}` (rxe/siw names as the kernel gives them) |
| `/sys/class/net/<if>/statistics` | `mira_host_if_{rx,tx}_{bytes,packets}_total{if}` |
| self | `mira_host_exporter_source_up{source}` (1/0 per source, so a dead `mira-rpd` is visible, not silent) |

Names are part of the API from here on (the P2 rule). P4 spec §5 names are kept; additions above are new. A source that
is off (DCQCN disabled, D50) exports no series for it and `source_up 0`. Unit tests: fixture JSON/sysfs trees → expected
text (golden files), no sockets or kernel.

## 4. Telemetry nodes and Grafana bundles (D65–D70)

- Images pinned by digest, pulled from Docker Hub, not rebuilt: `victoriametrics/victoria-metrics:v1.157.0`,
  `grafana/grafana:13.3.2` (both multi-arch). Their pins live in one Go file; Dependabot-style bumps follow the
  base-image rule (CLAUDE.md: `smoke-all` + `obs-it` before merge).
- VictoriaMetrics single node, `-promscrape.config=/etc/mira/scrape.yml`, retention 1 d, no vmagent.
- Grafana: anonymous **Viewer**, login form off, `allow_embedding=true` (the panel iframes it), provisioning bind-mounted
  read-only. Datasource `mira-vm` (`type: prometheus`, `http://vm:8428`). Dashboards in `gui/grafana/dashboards/`,
  embedded in the `mira` binary like the labs (`gui/embed.go`).
- Bundles (fixed JSON, variables `$switch`, `$port`, `$host`, `$prio`):

| Dashboard | Panels |
|---|---|
| Fabric | port rx/tx Mb/s and % of `MIRA_PORT_SPEED`, drops by reason, per-queue tx, queue depth, dp loop busy % |
| Lossless Health | PFC XOFF/XON tx and rx per priority (switch + host), pause time %, PG xoff/headroom/watermark, pools, watchdog |
| Congestion Control | ECN marks/s per queue, CNP sent/rx/suppressed, RP rate per QP vs fair share, α, rate cuts |
| Per-Flow | one QP: rate, target, α, host interface bytes, rxe counters (retransmits, out-of-sequence, RNR) |
| Topology (generated, §5) | the live overlay; links to the other four with the clicked node/port as variables |

- Displayed rates state the scale (D5): panels show sim Mb/s and the real-equivalent unit in the title (e.g.
  "1000 Mb/s sim = 400G"), read from the lab's `MIRA_PORT_SPEED`.

## 5. Live overlay: generated Canvas dashboard (D65, exit criterion)

`mira` generates `topology.json` at `lab start` from the extracted `.clab.yml` and its annotations file (§7):

- One Canvas element per node at its annotation position (fallback layout: switches in a top row, hosts below, in
  topology order). Element colour shows health: red when a watchdog storm is active (`mira_pfcwd_stormed`).
- One connection per link. Colour = utilisation of the busier direction, from the switch port counters
  (`ethN` → `Ethernet{4(N−1)}`, swd naming); thresholds 0–50% green, 50–90% amber, > 90% red. Width grows with util.
  Host–host or non-mira links are grey (no data).
- Badges at each switch-port end: **P** (PFC XOFF tx or rx in the last 10 s), **E** (ECN marks), **D** (drops), and at
  each host **C** (CNPs received). A badge shows the 10 s rate as a value; zero hides it.
- Window: `now-5m` refresh 2 s. Clicking a node opens Fabric (switch) or Per-Flow (host) with the variable set.
- **Spike first (T1):** Grafana 13.3.2 Canvas must support field-driven connection colour/width. If it doesn't, use the
  Node Graph panel (edges carry `color` and `mainstat` fields) with the same queries; the generator emits either form
  (D65 fallback).
- Generator is pure Go (topology + annotations → dashboard JSON), golden-file tested for every embedded lab.

## 6. Lab panel `mira lab panel` and `mira lab status --json` (D71, D72)

- `mira lab status --json`: active lab, context, name, started, telemetry URLs, tasks with their checks and the last
  result of each (`pass|fail|unknown`, reason, time), hints revealed per check, and `current_task` = the first task
  with a check that is not passing.
- `mira lab check` records results in `state.json` (new `results` field, per check, last run only); old state files
  still load.
- `mira lab panel [--port 13100] [--no-open]`: serves `127.0.0.1` only. A single static page (HTML + vanilla JS + CSS,
  embedded, no JS build step) with the lab title and README rendered per task, a check list with status, **Run
  checks** (calls the same code as `lab check`), **Hint** per failing check (same progressive hints as `lab hint`,
  same counter), and the Topology dashboard in an iframe (`kiosk` mode). JSON endpoints: `GET /api/status`,
  `POST /api/check?task=`, `POST /api/hint?check=`. Writes are local only; `Origin`/`Host` checked against
  `127.0.0.1:<port>` (DNS-rebinding guard). Solutions are not exposed in the panel.
- Without telemetry, the iframe slot shows how to start a lab with it.

## 7. TopoViewer pack (D73, D74)

- Each lab ships `<lab>.clab.yml.annotations.json` (node positions, groups such as "spine/leaf/hosts", a note per task
  where useful); positions feed §5 too. Nodes get `labels: graph-icon: host|switch|server` for TopoViewer/`graph`.
- `gui/topoviewer/`: a node-template JSON snippet for `mira-host` and `mira-switch` (and the two telemetry nodes) with
  icons, plus docs "Open a lab in TopoViewer" (VS Code / desktop / web against the lab VM's Docker context), stating
  that live data lives in Grafana.
- Upstream (D74): Claude drafts a GitHub Discussion for `srl-labs/containerlab-app` asking about an external
  Prometheus/URL feed for link styling; the user reviews and posts it. P5 does not depend on the answer.

## 8. Gate: `obs-it` (D67)

`validation/p5-obs/obs-it.sh` per VM, added to `smoke-all`: start M3 (PFC incast) **with** telemetry under a unique
name, run its solution traffic, then assert via the Grafana API (through the datasource proxy, i.e. the path the user
sees):

1. `up` = 1 for every target; `mira_host_exporter_source_up{source="pfc"}` = 1 on every host.
2. `increase(mira_pfc_tx_total[30s]) > 0` on the incast port and `mira_host_pfc_rx_total` > 0 on a sender.
3. All five dashboards provisioned (`/api/search`), the Topology dashboard has one connection per link.
4. `mira lab panel` `/api/status` returns the lab and a `current_task`.
5. Destroy; `docker ps` empty. Budget ≤ 4 min per arch. DCQCN series are covered by a host-exporter step in `rp-it`
   (`mira_host_cnp_sent_total` > 0 after its CE phase), not a second lab.

## 9. Work breakdown (Sonnet unless noted; every brief repeats the CLAUDE.md waiter/cleanup rules)

| # | Task | Depends | Verify |
|---|---|---|---|
| T1 | Spike (VM, arm64): VM + Grafana 13.3.2 next to a running M3 by hand; Canvas field-driven connections yes/no; Lima port forward from `127.0.0.1` in the VM; image digests | — | short finding `docs/findings/p5-canvas-spike.md` |
| T2 | `mira-host-exporter` + fixtures + golden tests; `mira-host-init` + Dockerfile + make target | — | `go-test`; on a VM: `curl :9102/metrics` in an M5 host |
| T3 | Telemetry injection in the lab engine: topology append, `scrape.yml`, provisioning, port per context, `--no-telemetry`, URLs in `lab start` output | T1 | `go-test` (golden topology/scrape); VM: M3 starts with both nodes |
| T4 | Four dashboard bundles (JSON) + `gui/embed.go` | T1, T2 names | provisioned on a VM; every panel query returns data during M3/M5 traffic (screenshots in the PR) |
| T5 | Topology generator (Canvas or Node Graph per T1) + golden tests for all labs; lab annotations + `graph-icon` labels | T1, T3 | `go-test`; VM: overlay shows P/E badges in M3/M5 (screenshot) |
| T6 | `lab status --json`, check results in state, `mira lab panel` (Opus reviews the local-HTTP security) | T3 | `go-test` (httptest, Origin guard); manual: panel on the Mac against the arm64 VM |
| T7 | `obs-it` + `rp-it` exporter step + `smoke-all` wiring | T2–T6 | `obs-it` 2× each arch |
| T8 | TopoViewer pack docs + node-template snippet + upstream discussion draft (to the user, not posted) | T5 | `docs-build lint` |
| T9 | Docs: dashboards page, panel page, "what's real vs modelled" for the overlay (sampled at 2 s, 10 s badges), plan §14, handoff, status lines | all | `docs-build lint` |

Parallel: wave 1 = T1 (VM) ∥ T2 (containers only); wave 2 = T3, T4; wave 3 = T5 ∥ T6; then T7 (VMs), T8 ∥ T9.
At most one VM job per VM at a time. **QA (qa-reviewer, read-only):** R1 after T2+T3 (exporter parsing, socket/exec
input, topology injection, generated files, ports), R2 after T6 (panel HTTP surface, Origin/Host guard, no shell from
request input, state file races). Then full `caffeinate -i make smoke-all`, PR, merge (user OK), tag
`v0.5.0-alpha.1`.

## 10. Risks

| Risk | Mitigation |
|---|---|
| Canvas can't drive connection colour from data | Node Graph fallback (D65), decided in T1 |
| Scraping steals CPU on the amd64 QEMU VM | Off in `verify`/gate legs that measure fairness (D66); 2 s interval; `--no-telemetry`; exporter does no work between scrapes |
| Lima doesn't forward a port, or two VMs collide | Per-context ports (D69); `lab start` prints the URL and checks it answers, warns otherwise |
| Image pulls (≈ 300 MB) on first start or offline | `mira doctor` reports missing telemetry images; `--no-telemetry` works offline |
| Grafana JSON churn across versions | Pinned image; dashboards schema-tested by provisioning in `obs-it` |
| Overlay misread as exact | 2 s samples and 10 s badge windows stated in the dashboard and lab notes |

## 11. Decisions (2026-12-07)

| # | Decision |
|---|---|
| D64 | Host exporter `mira-host-exporter` in Go (Apache-2.0), `:9102`, reads `rpd.sock`, `mira-dcb -j`, sysfs on each scrape; `source_up` per source |
| D65 | Live overlay = per-lab **Grafana Canvas** dashboard generated by `mira` from the topology + annotations; Node Graph fallback if T1 finds Canvas can't colour connections from data (user, 2026-12-07) |
| D66 | Telemetry nodes on by default in `mira lab start` (`--no-telemetry` opts out); never in `lab verify`, golden runs or fairness legs (user, 2026-12-07) |
| D67 | Gate adds `obs-it` (M3 with telemetry, assertions through Grafana) to `smoke-all` |
| D68 | VictoriaMetrics single node scrapes directly (`-promscrape.config`), 2 s interval, 1 d retention; no vmagent |
| D69 | Grafana on `127.0.0.1:13000` (arm64 VM), `13001` (amd64 VM), Lima-forwarded; VictoriaMetrics not published |
| D70 | Grafana anonymous Viewer, login off, embedding on; images pinned by digest, pulled not rebuilt; dashboards embedded in `mira` |
| D71 | Lab panel = `mira lab panel`, a local web page served by the CLI (no JS build), iframing the Topology dashboard (user, 2026-12-07) |
| D72 | `lab check` stores last results in `state.json`; `lab status --json` is the panel's API; current task = first task not passing |
| D73 | TopoViewer pack = per-lab annotations + `graph-icon` labels + node-template snippet + docs; no fork |
| D74 | Upstream: Claude drafts a containerlab-app Discussion on external metric feeds, the user posts it; P5 doesn't wait (user, 2026-12-07) |
| D75 | P5 release tag `v0.5.0-alpha.1` (P4 already took v0.4) |

## 12. As built (deviations)

- **rdma counters:** rxe on 7.3.6 has no sysfs `hw_counters`, so the exporter falls back to `rdma -j statistic`
  (same `mira_host_rdma_counter_total{dev,counter}` names).
- **CNP `prio` label** is the constant `"6"`.
- **Custom containerlab `prefix:`** in a lab topology is rejected for telemetry (only the default `clab` is supported).
- **Injection failure** (start or reset) falls back to no telemetry, with a warning.
- **Grafana:** minimum refresh interval set to 2 s; plugin preinstall off (`GF_PLUGINS_PREINSTALL_DISABLED`).
- **Overlay badges** are a letter element plus a value element; switch badges sit halfway along the link.
- **Dashboards:** `$speed_mbps` is rewritten per lab from the sim port speed.
- **VictoriaMetrics** runs with `-search.latencyOffset=1s` (the 30 s default hid the last 30 s from a 2 s overlay).
- **Build:** `.dockerignore` fixed for the `BIN=build` path.
- **`mira-vm.sh`:** DNS self-heal (the amd64 VM's `resolv.conf` pointed at a dead resolver); `status` shows dns.
- **Hardening (F1/F2):** exporter sources bounded and output capped, exporter supervised, `GO_IMAGE` pinned,
  per-metric label allowlist; check results are tied to the lab instance and never record cancelled or errored runs.
