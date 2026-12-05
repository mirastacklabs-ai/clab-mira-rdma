# P3 spec: lossless Ethernet (MMU, PFC, headroom, watchdog), M3–M4

Status: approved 2026-12-03 (decisions D28–D32 in [plan §14](../plan.md#14-decisions-decided-2026-11-29)).
Exit criterion (plan §8): zero drops under incast with PFC; PFC deadlock reproducible and cleared by the watchdog;
labs M3 and M4 pass `verify` on arm64 and amd64. Release: tag `v0.3.0-alpha.1`.

## 1. Scope

| In | Out (later) |
|---|---|
| Shared-buffer MMU in `mira-swd`: pools, ingress PG and egress queue accounting, dynamic thresholds, headroom | Per-flow buffer accounting, multicast |
| PFC (802.1Qbb) generation and honouring on the switch; DSCP-based PFC on untagged links | VLAN/PCP-based PFC, link-level 802.3x pause |
| Host PFC honouring: eBPF pause agent in `rp/` (D28) + `mira-dcb` shim (D29) | Host PFC generation (rxe receivers never pause) |
| PFC watchdog (detect, drop or forward, restore) on switch ports | Host-side watchdog |
| Scale profiles (buffer-time preserving), watermarks, show/config commands, metrics | Telemetry stack nodes (P5) |
| `mira-swd` idle sleep; amd64 VM 10 vCPU / 10 GiB (D30) | — |
| Labs M3, M4; golden scenarios 1 and 4 (plan §9) | M5+ |

## 2. Switch MMU (`swd-qos`, pure and property-tested)

- **Pools:** a shared ingress lossless pool, an egress lossy pool and an egress lossless pool (D37), sized in sim
  bytes by the scale profile: ingress and egress lossy split the buffer 50/50, the egress lossless pool is the whole
  scaled buffer (SONiC sizes it likewise). A queue charges the egress pool matching its PFC state. The egress lossless
  pool is accounting and watermarks only: lossless frames are gated at ingress (PG thresholds, PFC, headroom), so it
  never drops, and a lossless backlog cannot take space from lossy queues (queue 0: ARP, RDMA CM, control QPs).
  Each PG and queue has a reserved minimum (`size`) that is not taken from the shared pool.
- **Accounting:** every enqueued frame is charged to its ingress port's PG (priority → PG via
  `PFC_PRIORITY_TO_PRIORITY_GROUP_MAP`, priority = TC from the DSCP map) and to its egress queue, and released on
  dequeue or drop. Conservation is a property test (sum of charges = bytes resident).
- **Dynamic threshold:** a PG or queue may use shared bytes up to `alpha × (pool free)`, `alpha = 2^dynamic_th`
  (SONiC semantics, `dynamic_th` in −7..3). Static thresholds are allowed for teaching contrast.
- **Lossless PG:** when shared usage reaches its threshold, the PG is XOFF: the switch sends PFC XOFF for the PG's
  priorities on that ingress port and keeps accepting into the PG's headroom (`xoff` bytes). A drop on a lossless
  PG happens only when headroom is exhausted, and is counted as `headroom_overflow` (the "lossless violation" metric).
  XON is sent when usage falls below `threshold − xon_offset` (or below `xon` for static profiles).
  On release, bytes come off the PG pooled (headroom first, then shared, then reserved), not per frame's original
  charge: headroom frames are the newest in the FIFO, so XON would otherwise wait for the whole backlog to drain.
- **Lossy queues:** tail drop at the queue's dynamic threshold (replaces P2's static `max_bytes` default; `max_bytes`
  stays as an absolute cap). WRED/ECN from P2 still applies on top.
- **Watermarks:** per PG and per queue, current and peak (`clear` resets peak); pool watermarks.

## 3. PFC on the switch

- **Frame:** dst `01:80:C2:00:00:01`, ethertype `0x8808`, opcode `0x0101`, class-enable vector, 8 × 16-bit quanta.
  One quantum = 512 bit times at the port's **sim** speed (so pause time scales with the sim rate, like buffers).
- **Generate:** on XOFF, send a PFC frame with quanta `Q` (config, default ≈ 2× the refresh interval); refresh while
  XOFF persists; on XON, send quanta 0. Counted per port and priority (`pfc_tx_xoff`, `pfc_tx_xon`).
- **Honour:** the XDP program redirects ethertype `0x8808` to the XSK (it must never reach the kernel). `mira-swd`
  parses it and pauses the matching egress queues on that port until the quanta expire or quanta 0 arrives; the
  scheduler skips paused queues; pause time is accumulated (`pause_duration_us`). Counted as `pfc_rx`.
- **Watchdog** (SONiC `PFC_WD`): per port and lossless queue, a storm is "paused continuously for
  `detection_time` with frames queued". Action `drop` (drop the queue's frames and ingress for that priority) or
  `forward` (ignore pause); after `restoration_time` without pause frames, restore. Events and counters per queue.

## 4. Host PFC (`rp/`, GPL-2.0, C + libbpf, D28, D29)

- **Toolchain:** new `images/dev/bpf-c/` (clang, libbpf, bpftool pinned). `rp/` builds in it; `mira-host` gets the
  binaries.
- **`mira-pfcd`:** loads (a) an XDP program on the host port that consumes PFC frames (updates a per-priority
  `pause_until` map, counts indications, `XDP_DROP`s them) and passes everything else, and (b) a **BPF qdisc**
  (`sch_bpf` struct_ops, D31) as the port's root qdisc: enqueue maps DSCP → priority (from `dcb app`) into
  per-priority FIFOs; dequeue serves the FIFOs in priority order and **skips priorities that are PFC-enabled and
  paused now**, arming the qdisc watchdog timer for the earliest `pause_until` so dequeue re-runs when a pause ends;
  quanta 0 (XON) clears the pause and kicks the qdisc. Queue limits are large (nothing is dropped while paused; a
  limit hit is counted, never silent). `requests` counts packets held. **Pacing (D32):** while installed, the qdisc
  also paces dequeue at `MIRA_PORT_SPEED` (token bucket incl. 20 B wire overhead), like a NIC at line rate, so a
  released backlog can't arrive faster than the link.
- **Why not EDT (D28 as first written):** `skb->tstamp` is fixed at enqueue, so a refreshed pause can't extend a hold
  already queued; measured on arm64 a 1 s storm only throttled a flow instead of stopping it.
- **`mira-dcb` shim (D29):** accepts and prints iproute2 `dcb` syntax: `dcb pfc set|show dev eth1 prio-pfc 3:on`,
  `dcb app add|del|show dev eth1 dscp-prio 26:3`, `dcb pfc show dev eth1` with `requests`/`indications` counters.
  Installed as `mira-dcb` (and `dcb` resolves to it inside `mira-host` only if the real one can't drive veth).
- **Counters** via `/metrics` on the host later (P5); now via `mira-dcb pfc show` and a JSON flag for checks.

## 5. Config, CLI, metrics (SONiC-like)

Tables: `BUFFER_POOL` (`type` ingress|egress, `mode`, `size`; defaults `ingress_lossless_pool`, `egress_lossy_pool`,
`egress_lossless_pool`, the last being the `egress` pool of that name), `BUFFER_PROFILE` (`pool`, `size`, `dynamic_th` | `static_th`, `xoff`, `xon`, `xon_offset`),
`BUFFER_PG` (`Ethernet0|3-4`), `BUFFER_QUEUE` (`Ethernet0|0-2`), `PORT_QOS_MAP` (`pfc_enable`, `pfc_to_pg_map`),
`PFC_PRIORITY_TO_PRIORITY_GROUP_MAP`, `PFC_WD` (`detection_time`, `restoration_time`, `action`), and the scale
profile in `DEVICE_METADATA` (`scale_profile`). Same atomic apply as P2.

Show: `show pfc counters`, `show priority-group watermark|persistent-watermark`, `show queue watermark`,
`show buffer pool watermark`, `show buffer information`, `show pfcwd config|stats`; config:
`config pfcwd start|stop`, `config interface pfc priority <port> <prio> on|off`, `config buffer profile …`.
All `show` commands take `--json`. Metrics add `mira_pg_*`, `mira_pfc_{tx,rx}_total{port,priority}`,
`mira_pause_duration_seconds_total`, `mira_pfcwd_*`, `mira_buffer_pool_*` (one series per pool, including `egress_lossless_pool`).

## 6. Scale profiles

Buffer time is preserved: `sim_bytes = real_bytes × sim_speed / real_speed`. Default profile `400G` models a generic
400G-class switch: 64 MiB shared buffer per switch (≈ 168 KB at 1000 Mb/s, ≈ 34 KB at 200 Mb/s on amd64), headroom
per lossless PG = `2 × MTU + (cable + response time) × rate + userspace slack`, computed from sim rates (D34: `slack = TX_INFLIGHT_CAP (128) × max(MTU + 18, 2112) + 60 KB margin`, ≈ 330 KB at MTU 1500, so headroom ≈ 340 KB at 1000 Mb/s; ≈ 1.3× the measured 242–258 KB switch-fed peak, host-fed ≤ 135 KB; it tracks the upstream switch's unrecallable TX ring, modelled, not ASIC); the response time is
**calibrated by measurement** of the userspace data plane + host agent (D32) and documented in the profile. Profiles are data (a table), so labs can switch them.

## 7. Performance (D30)

- `mira-swd` busy-polls only while there's work or timers due within a short window; otherwise it sleeps in `poll()`
  on the XSK fds with `XDP_USE_NEED_WAKEUP`, with the timeout set to the next timer (shaper, PFC refresh, watchdog).
  Idle CPU per switch is near 0.
- `vm/colima/mira-vm.sh`: amd64 defaults 10 vCPU / 10 GiB; `up` applies the new size to an existing VM (stop/start,
  same disk and kernel).

## 8. Milestones

1. `swd-qos` MMU + PFC state machine + watchdog (pure, property tests); `rp/` agent + `mira-dcb` + dev image;
   `mira-swd` idle sleep and VM sizing (parallel).
2. Integration: PFC frames on the wire both ways, config/CLI/metrics; component tests in `swd-it`: zero drops on the
   lossless queue under 2:1 incast with PFC, drops without; headroom too small → `headroom_overflow`; watchdog trips on
   a synthetic storm and restores.
3. Labs M3, M4; golden scenarios 1 and 4 in `validation/` with reference results; gate; merge; tag.

## 9. Labs

**M3 `m3-pfc-lossless`** (h1, h2 → leaf1 → h3; h4 victim): (1) lossy baseline: 2:1 RoCE incast drops and go-back-N
retransmits; (2) enable lossless on switch (`pfc_enable 3`, buffer profiles) and hosts (`mira-dcb`): zero drops on
queue 3, PFC TX on leaf ingress, host indications; (3) headroom sizing: shrink `xoff` → `headroom_overflow` drops;
fix with the formula; (4) HOL blocking: a victim flow from h1 to h4 sharing priority 3 slows while h1 is paused.

**M4 `m4-pfc-failure-modes`** (4-switch ring, 4 hosts): (1) build a cyclic buffer dependency with static routes and
show throughput → 0 with pauses persisting (deadlock); (2) enable `PFC_WD` (action drop) and watch it break the
deadlock (events, drops); (3) pause storm: a host sends continuous PFC (`mira-dcb` debug storm command) → watchdog on
the switch port, restoration after the storm stops; (4) fix the routing (up/down) and show no deadlock.

Each README ends with **What's real vs modelled** (real: Linux RDMA stack, PFC frame format and semantics on the
wire; modelled: buffer and headroom accounting and timing in a userspace data plane at scaled rates, host PFC via
eBPF qdisc, not NIC hardware).
