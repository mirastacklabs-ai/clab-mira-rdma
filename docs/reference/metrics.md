# Metrics

Both exporters serve Prometheus text on `/metrics`. VictoriaMetrics scrapes them when a lab starts with telemetry
(see [Telemetry and dashboards](../gui/grafana.md)). Values are **simulated**: byte counts and rates are those of the
simulated link, not the real-world equivalent.

## Switch: `mira-swd` on `:9101`

Labels: `port` (such as `Ethernet0`), `queue` (0 to 7), `pg` (priority group), `priority`.

| Metric | Type | Labels | Meaning |
|---|---|---|---|
| `mira_port_rx_packets_total`, `mira_port_rx_bytes_total` | counter | `port` | Received on the port. |
| `mira_port_tx_packets_total`, `mira_port_tx_bytes_total` | counter | `port` | Transmitted on the port. |
| `mira_port_drops_total` | counter | `port`, `reason` | Dropped before queueing. Reasons: `parse_error`, `no_route`, `neigh_miss`, `ttl_expired`, `tx_error`, `no_port`, `hairpin`, `local_dst`, `egress_mtu`, `admin_down`. |
| `mira_queue_tx_packets_total`, `mira_queue_tx_bytes_total` | counter | `port`, `queue` | Dequeued from the queue. |
| `mira_queue_drops_total` | counter | `port`, `queue` | Dropped at enqueue (tail drop and WRED). |
| `mira_queue_ecn_marked_total` | counter | `port`, `queue` | Marked CE by the queue. |
| `mira_queue_depth_bytes` | gauge | `port`, `queue` | Instantaneous queue depth. |
| `mira_pg_reserved_bytes`, `mira_pg_shared_bytes`, `mira_pg_headroom_bytes` | gauge | `port`, `pg` | Reserved, shared-pool and headroom bytes in use by the priority group. |
| `mira_pg_watermark_bytes` | gauge | `port`, `pg` | Peak PG bytes since the last `clear watermarks`. |
| `mira_pg_xoff` | gauge | `port`, `pg` | 1 while the priority group asserts XOFF. |
| `mira_pg_headroom_overflow_total` | counter | `port`, `pg` | Lossless drops because headroom ran out. |
| `mira_pfc_tx_total` | counter | `port`, `priority`, `type` | PFC frames sent; `type` is `xoff` or `xon`. |
| `mira_pfc_rx_total` | counter | `port`, `priority` | PFC frames received that pause the priority. |
| `mira_pause_duration_seconds_total` | counter | `port`, `priority` | Time the egress queue was held by a PFC pause. |
| `mira_pfcwd_storms_total`, `mira_pfcwd_restorations_total` | counter | `port`, `queue` | Watchdog storms detected and restored. |
| `mira_pfcwd_drop_packets_total`, `mira_pfcwd_drop_bytes_total` | counter | `port`, `queue` | Dropped by the watchdog. |
| `mira_pfcwd_stormed` | gauge | `port`, `queue` | 1 while the queue is in a watchdog storm. |
| `mira_buffer_pool_size_bytes`, `mira_buffer_pool_used_bytes`, `mira_buffer_pool_watermark_bytes` | gauge | `pool`, `kind` | Buffer pool size, bytes in use, peak since the last clear. |
| `mira_neigh_miss_total` | counter | | Forwarding lookups that found no neighbour entry. |
| `mira_dp_loop_busy_total`, `mira_dp_loop_idle_total` | counter | | Data-plane loop iterations that did work, and that had nothing to do. |

## Host: `mira-host-exporter` on `:9102`

One exporter per `mira-host` data interface (`dev` is the netdev, such as `eth1`). A source that cannot be read in a
scrape drops its metrics and reports `mira_host_exporter_source_up{source=...} 0`; the others still answer.
Disable it with `MIRA_EXPORTER=off`.

| Metric | Type | Labels | Meaning |
|---|---|---|---|
| `mira_host_exporter_source_up` | gauge | `source` | 1 if the source was read in this scrape. |
| `mira_host_cnp_sent_total` | counter | `dev`, `prio` | CNPs sent by the notification point. |
| `mira_host_cnp_rx_total` | counter | `dev`, `prio` | CNPs received by the reaction point. |
| `mira_host_cnp_suppressed_total` | counter | `dev`, `prio` | CNPs suppressed by the NP interval filter. |
| `mira_host_np_ce_total` | counter | `dev` | CE-marked packets seen by the notification point. |
| `mira_host_rp_rate_cuts_total` | counter | `dev` | Rate cuts applied by the reaction point. |
| `mira_host_rp_slots_full_total` | counter | `dev` | Flows not rate-limited because all RP slots were in use. |
| `mira_host_rp_rate_bps`, `mira_host_rp_target_bps` | gauge | `dev`, `peer`, `qpn` | Current and target DCQCN rate of a flow. |
| `mira_host_rp_alpha` | gauge | `dev`, `peer`, `qpn` | DCQCN congestion estimate alpha of a flow, 0 to 1. |
| `mira_host_pfc_enabled` | gauge | `dev`, `priority` | 1 if PFC is enabled on the priority. |
| `mira_host_pfc_tx_total`, `mira_host_pfc_rx_total` | counter | `dev`, `priority` | PFC pause requests sent, and indications received. |
| `mira_host_pfc_drops_total` | counter | `dev`, `priority` | Packets dropped by the PFC agent. |
| `mira_host_rdma_counter_total` | counter | `dev`, `counter` | RDMA device counters, named as the kernel gives them. |
| `mira_host_if_rx_bytes_total`, `mira_host_if_rx_packets_total`, `mira_host_if_tx_bytes_total`, `mira_host_if_tx_packets_total` | counter | `if` | Netdev statistics. |

To look at the raw text from inside a node: `docker exec <node> curl -s localhost:9101/metrics` (switch) or
`localhost:9102/metrics` (host).
