# Telemetry and dashboards

`mira lab start` adds two telemetry nodes to the running lab: VictoriaMetrics (scrapes every 2 s, keeps 1 day) and
Grafana (anonymous viewer, no login). Nothing is added to the lab sources, and `mira lab verify` never adds them.
Pass `--no-telemetry` to start a lab without them (this also works offline; the first start pulls two images).
If injecting the nodes fails, the lab starts without telemetry and says so.

## Where to open it

`mira lab start` prints the Grafana URL. It depends on the Docker context:

| Context | URL |
|---|---|
| `colima-mira` (arm64 VM) | <http://127.0.0.1:13000> |
| `colima-mira-amd64` (x86_64 VM) | <http://127.0.0.1:13001> |
| other contexts | `13002` and up, as printed |

Set `MIRA_GRAFANA_PORT` to override the port. The [lab panel](panel.md) embeds the Topology dashboard.

## Dashboards

| Dashboard | What it shows |
|---|---|
| **Topology** | The live overlay of this lab (generated per lab, see below). Click a node to open Fabric (switch) or Per-Flow (host). |
| **Fabric** | Port rx/tx in Mb/s and as % of the lab's port speed, packets, drops by reason, per-queue tx and drops, queue depth, data-plane loop busy %. |
| **Lossless Health** | PFC XOFF/XON sent and received per priority (switch and host), pause time %, PG XOFF, headroom, watermarks and overflows, buffer pools, PFC watchdog storms, restorations and drops. |
| **Congestion Control** | ECN marks per queue, queue depth, CNPs sent / received / suppressed, CE packets seen, DCQCN rate per queue pair against target and fair share, alpha, rate cuts. |
| **Per-Flow** | One host and flow: DCQCN rate and target, alpha, interface Mb/s and packets, rxe counters (retransmits, out-of-sequence, RNR), CNPs, PFC indications, exporter source health. |

Rate panels state the scale in the title (for example "1000 Mb/s sim = 400G"). The `$speed_mbps` variable is
rewritten for each lab from its sim port speed.

## The Topology overlay

The overlay is a Grafana Canvas panel generated from the lab's topology and its annotations (node positions).
It refreshes every 2 s and shows the last 5 minutes.

- **Link colour** is the utilisation of the busier direction of the switch port, as a percentage of the lab's sim port
  speed: green below 50%, orange 50-90%, red above 90%. The line gets wider as utilisation grows.
  Links with no switch end (host to host) are grey: there is no counter to read.
- **Badges** sit on the switch port end of a link (halfway along it) and at a host. Each is a letter and a
  per-second rate over the last 10 s, and is hidden when the rate is zero:
  - **P**: PFC XOFF sent plus PFC frames received on that switch port.
  - **E**: ECN marks on that port.
  - **D**: drops (port and queue).
  - **C**: CNPs received by a host.
- **Node colour**: a switch turns red while its PFC watchdog reports a storm.

## Metric reference

Both exporters export `# HELP` and `# TYPE` lines; names are stable.

### Switch, `mira-swd` on `:9101`

| Family | Labels | Meaning |
|---|---|---|
| `mira_port_{rx,tx}_{bytes,packets}_total` | `port` | port counters |
| `mira_port_drops_total` | `port`, `reason` | drops by reason |
| `mira_queue_{tx_bytes,tx_packets,drops,ecn_marked}_total` | `port`, `queue` | per-queue counters |
| `mira_queue_depth_bytes` | `port`, `queue` | current depth |
| `mira_pfc_tx_total` | `port`, `priority`, `type` (`xoff`/`xon`) | PFC frames sent |
| `mira_pfc_rx_total` | `port`, `priority` | PFC frames received |
| `mira_pause_duration_seconds_total` | `port`, `priority` | time the port was paused by its peer |
| `mira_pg_{xoff,reserved_bytes,shared_bytes,headroom_bytes,watermark_bytes}`, `mira_pg_headroom_overflow_total` | `port`, `pg` | priority-group state |
| `mira_buffer_pool_{size,used,watermark}_bytes` | `pool`, `kind` | shared-buffer pools |
| `mira_pfcwd_{stormed,storms_total,restorations_total,drop_packets_total,drop_bytes_total}` | `port`, `queue` | PFC watchdog |
| `mira_dp_loop_{busy,idle}_total`, `mira_neigh_miss_total` | none | data-plane loop and neighbour misses |

### Host, `mira-host-exporter` on `:9102`

| Metric | Labels | Source |
|---|---|---|
| `mira_host_cnp_sent_total`, `mira_host_cnp_rx_total`, `mira_host_cnp_suppressed_total` | `dev`, `prio` | `mira-rpd` |
| `mira_host_np_ce_total` | `dev` | `mira-rpd` |
| `mira_host_rp_rate_cuts_total`, `mira_host_rp_slots_full_total` | `dev` | `mira-rpd` |
| `mira_host_rp_rate_bps`, `mira_host_rp_target_bps`, `mira_host_rp_alpha` | `dev`, `peer`, `qpn` | `mira-rpd` flows (alpha 0-1) |
| `mira_host_pfc_tx_total` (requests), `mira_host_pfc_rx_total` (indications), `mira_host_pfc_drops_total` | `dev`, `priority` | `mira-dcb` |
| `mira_host_pfc_enabled` | `dev`, `priority` | `mira-dcb` |
| `mira_host_rdma_counter_total` | `dev`, `counter` | `rdma statistic` |
| `mira_host_if_{rx,tx}_{bytes,packets}_total` | `if` | `/sys/class/net/<if>/statistics` |
| `mira_host_exporter_source_up` | `source` | 1 or 0 per source, so a dead agent is visible |

The `prio` label of the CNP counters is the constant `"6"`. A source that is off (for example DCQCN disabled) exports
no series and `source_up 0`.

## What's real vs modelled

- **Sampling.** Scrape interval 2 s; badges and the rates behind them are computed over 10 s windows. A short burst
  can fall between samples or be averaged away. The overlay shows trends, not exact instants.
- **Utilisation comes from switch counters only.** Host to host links are grey. A host's own interface counters appear
  in Per-Flow, not on the overlay links.
- **Rates are sim rates.** Panels show the sim speed (default 1 Gb/s sim = 400G real). The 400G figure is a label
  from the scale, not a measurement.
- **CNP and RP values come from `mira-rpd`**, the NIC-like host agent, not from rxe. Real hardware exposes these
  through vendor counters; here they are the agent's own.
- **RDMA counters come from rxe** via `rdma statistic`: rxe on kernel 7.3.6 has no sysfs `hw_counters`. Counter names
  are the kernel's, and they count software-RDMA events, not NIC hardware events.
