# P2 spec: switch v1 (`mira-swd`, `mira-cli`, `mira-switch`, M2)

Status: implemented 2026-12-02, gate passing on both arches (decisions D23–D27 in [plan §14](../plan.md#14-decisions-decided-2026-11-29)).
Exit criterion (plan §8): ECN marks are observed and counted; lab M2 passes `verify` on arm64 and amd64.
Release: tag `v0.2.0-alpha.1`.

## 1. Scope

| In | Out (later phases) |
|---|---|
| IPv4 L3 forwarding in userspace over AF_XDP, FIB + neighbours synced from the kernel by netlink, ECMP | IPv6 forwarding (IPv4 RoCE only until 7.4.y, D17) |
| DSCP → TC classification, 8 egress queues per port, strict priority + DWRR (ETS), per-port shaper at the scaled rate | Shared-buffer MMU, ingress PG accounting, headroom (P3) |
| Per-queue static tail-drop limit; per-queue WRED/ECN profile (CE marking) | PFC generation/honouring, watchdog (P3) |
| `/metrics` exporter, `mira-cli` config + show commands | VictoriaMetrics/Grafana nodes (P5) |
| `mira-switch` image (FRR installed, off by default), multi-arch publish | BGP labs (M6, P6) |
| Lab M2 (traffic classification, ETS; ECN marking preview) | M3+ |

## 2. Repository and build

```text
swd/                       Cargo workspace (Apache-2.0, except swd-ebpf: GPL-2.0)
  swd-config/              config schema (serde), validation, defaults; shared by daemon and CLI
  swd-qos/                 pure QoS logic: classifier, queues, DWRR/strict scheduler, shaper, WRED/ECN
  swd-fib/                 LPM table, neighbour table, ECMP hash; netlink sync behind a trait
  swd-ebpf/                XDP program (aya-ebpf): redirect transit IPv4 to the port's XSK, else XDP_PASS
  mira-swd/                daemon: AF_XDP I/O (own rings over libc, D27), pipeline, control socket, /metrics
  mira-cli/                CLI: config + show commands over the control socket
images/dev/rust-bpf/       pinned build image: stable + nightly Rust, rust-src, bpf-linker (D24)
images/mira-switch/        Dockerfile (multi-stage, builder = images/dev/rust-bpf), mira-switch-init
```

- `make rust-test rust-lint` run in containers; unit tests need no network, no kernel and no eBPF toolchain
  (the userspace build embeds the XDP object from a build step that is skipped, or stubbed, for unit tests).
- `make image-mira-switch` builds the image for the local arch. CI builds it on PRs and publishes it with
  `mira-host` (same tags, signing, SBOM, both registries: D14–D18).
- `swd-qos`, `swd-fib` and `swd-config` logic is pure and property-tested (`proptest`).

## 3. Data path

- **Ports:** containerlab `eth1..ethN` are routed L3 ports. Their SONiC-style names are `Ethernet{4*(k-1)}` (`eth1` =
  `Ethernet0`, `eth2` = `Ethernet4`, ...). The kernel owns interface IPs, ARP and routes (connected, static, FRR
  later). `net.ipv4.ip_forward=0` and IPv6 forwarding off: swd is the only forwarding path.
- **XDP (per port, native mode on veth):** IPv4 whose destination is not a local address and whose TTL > 1 goes to
  that port's XSK (queue 0). Everything else is `XDP_PASS` to the kernel (ARP, ICMP to the switch, BGP, TTL expiry).
- **Pipeline (per packet):** RX → parse Ethernet/IPv4 (+UDP for the ECMP hash) → classify DSCP → TC (queue = TC) →
  route lookup (LPM; ECMP over next hops by 5-tuple hash with a configurable seed) → neighbour lookup (miss: drop,
  count, ask the kernel to resolve via netlink `NTF_USE`, rate-limited) → rewrite MACs, TTL−1, incremental IPv4
  checksum → enqueue on egress port queue → egress scheduler → TX.
- **Enqueue:** if the queue's bytes + frame > its `max_bytes` → tail drop (counted). Else apply the queue's WRED/ECN
  profile on the **instantaneous** queue depth: below `min` → enqueue; between `min` and `max` → with probability
  rising linearly to `max_prob`, mark CE if ECT(0/1) (incremental checksum), else drop if `wred` is on; at or above
  `max` → mark (ECT) or drop (non-ECT, `wred` on). ECN-capable packets are never dropped by WRED when `ecn` is on.
- **Egress:** per port, a token-bucket shaper at the port's sim speed (bytes incl. 20 B preamble/IFG overhead)
  feeds a scheduler: queues of type `STRICT` first (higher queue index wins), then `DWRR` queues by weight
  (deficit round robin, quantum = weight × MTU). Frames stay in UMEM; queues hold descriptors.
- **Threads:** start with one data-plane thread busy-polling all ports (with an idle back-off). Change only if the
  benchmark (§7) demands it. Counters are lock-free atomics read by the control/metrics thread.
- **Scale (D5, D26):** port `speed` is the sim rate. Default 1000 Mb/s on arm64 and native hosts; **200 Mb/s on the
  QEMU amd64 lab VM** (its hosts push only ~395 Mbit/s). `mira` picks the default from the Docker context
  (`colima-mira-amd64` → 200) and passes it as `MIRA_PORT_SPEED` to switch nodes; `mira-switch-init` uses it for
  ports the config doesn't set. Lab checks use ratios, never absolute rates; `scale.real_speed` (default 400G) is only used
  to print real-equivalent numbers in show commands. Queue byte thresholds are configured in sim bytes.

## 4. Config schema (`swd-config`, SONiC-like CONFIG_DB JSON)

`/etc/mira/config_db.json`, tables keyed like SONiC (`"Ethernet0"`, `"Ethernet0\|3"`, `"AZURE"`-style profile names
replaced by neutral ones such as `"DEFAULT"`, `"ROCE"`):

| Table | Key | Fields |
|---|---|---|
| `DEVICE_METADATA` | `localhost` | `hostname`, `scale_profile` (`400G`) |
| `PORT` | `Ethernet0` | `alias` (`eth1`), `speed` (Mb/s sim), `mtu`, `admin_status` |
| `INTERFACE` | `Ethernet0\|10.0.1.254/24` | — (applied to the kernel by init/swd) |
| `DSCP_TO_TC_MAP` | `DEFAULT` | `"0".."63"` → TC `"0".."7"` (default all 0, 26 → 3, 48 → 6) |
| `PORT_QOS_MAP` | `Ethernet0` | `dscp_to_tc_map` (`DEFAULT`) |
| `SCHEDULER` | `scheduler.0` … | `type` (`STRICT`/`DWRR`), `weight` |
| `QUEUE` | `Ethernet0\|3` | `scheduler`, `wred_profile`, `max_bytes` |
| `WRED_PROFILE` | `ROCE` | `ecn` (`ecn_all`/`ecn_none`), `wred` (`true`/`false`), `min_bytes`, `max_bytes`, `max_prob` (%) |
| `ECMP` | `global` | `hash_seed`, `hash_fields` (`src_ip,dst_ip,proto,src_port,dst_port`) |

- Defaults (when a key is absent): every queue `DWRR` weight 1 with `max_bytes` 256 KiB, no WRED profile; queue 6 strict.
- Validation errors name the table, key and field. Apply is atomic: the whole new config validates before the
  data path switches to it (no partial config).

## 5. Control, CLI and exporter

- **Control socket:** `/run/mira/swd.sock`, newline-delimited JSON requests (`get_config`, `apply_config`,
  `get_counters`, `clear_counters`, `get_fib`, `get_state`). Only root in the container can connect.
- **`mira-cli`** (inside the switch; learners `docker exec` into it):
  - `config reload [file]` (default `/etc/mira/config_db.json`), `config save`, `config qos dscp-tc <dscp> <tc>`,
    `config scheduler <queue-or-port|q> --type --weight`, `config wred <profile> --min --max --prob --ecn on|off`,
    `config queue <port|q> --wred-profile <p> --max-bytes <n>`, `config interface ip add|remove <port> <cidr>`.
  - `show interfaces status|counters`, `show queue counters [port]` (pkts, bytes, drops, ECN-marked, depth),
    `show qos map dscp-tc`, `show scheduler`, `show wred`, `show ip route` (kernel FIB as swd sees it),
    `show arp`, `show version`. Output is modelled on real NOS tables (no vendor names). Every show command takes
    `--json` (stable field names; lab checks use it). `clear counters`.
- **Exporter:** `http://<switch>:9101/metrics` (Prometheus text): `mira_port_{rx,tx}_{packets,bytes}_total`,
  `mira_port_drops_total{reason}`, `mira_queue_{tx_packets,tx_bytes,drops,ecn_marked}_total{port,queue}`,
  `mira_queue_depth_bytes{port,queue}`, `mira_neigh_miss_total`, `mira_dp_loop_*`. Names are stable for P5 dashboards.

## 6. `mira-switch` image

Ubuntu 26.04 (same digest pin as `mira-host`), FRR (installed, daemons off unless the config enables them),
iproute2, ethtool, tcpdump, curl, `mira-swd`, `mira-cli`. `mira-switch-init`: wait for the ports listed in `PORT`
(or env `MIRA_PORTS`, timeout like `mira-host-init`), set MTU/IPs, sysctls, start `mira-swd`, exec CMD. Logs go to
stdout and `/var/log/mira/swd.log`. Lab topologies use
`${MIRA_SWITCH_IMAGE:-ghcr.io/mirastacklabs-ai/mira-switch:edge}`; `mira` passes `MIRA_SWITCH_IMAGE` like
`MIRA_HOST_IMAGE` (same version defaulting), and the gate uses `:dev`.

## 7. Milestones (each gated before the next)

1. **Skeleton + spike:** workspace, build image, XDP + xdpilone forwarding between two hosts through one switch,
   FIB sync, no QoS. **Benchmark on both VMs** (iperf3 TCP, `ib_write_bw` over rxe, pps with 64 B UDP) and report.
   If a single port can't sustain the sim speed on amd64, stop and report: the default speed (D5) is then a user
   decision.
2. **QoS:** classifier, queues, shaper, scheduler, WRED/ECN wired into the pipeline; component tests on veth pairs in
   the lab VM: ETS split within ±10% of weights under 2:1 overload; ECN-marked counter > 0 with ECT traffic and
   0 without the profile; tail drops counted.
3. **CLI, exporter, image, CI publish.**
4. **M2 lab** and gate: `make smoke-all` adds the swd component tests and runs M2 via `mira lab verify --all`.

## 8. Lab M2 `m2-traffic-classes`

h1, h2, h3 on one `mira-switch` leaf1 (each host on its own /24, gateway = leaf1). Sim speed of the port to h3 low
enough that h1 + h2 oversubscribe it.

1. Inspect the defaults: `show qos map dscp-tc`, `show scheduler`. (No check.)
2. Mark RoCE traffic: run `ib_write_bw` h1 → h3 with DSCP 26 (perftest `--tclass`/`--tos` or rdma-cm ToS), observe it
   in queue 3. Check: `show queue counters --json` on h3's port: queue 3 tx packets > N, queue 0 ≈ 0 for that run.
3. ETS: RoCE (h1, TC3) and TCP `iperf3` (h2, TC0) both to h3; configure DWRR weights 70/30 (queue 3 / queue 0) and
   save results. Check: the measured share of queue 3 bytes over the run is within ±10% of 70%.
4. ECN preview: apply a WRED/ECN profile to queue 3, rerun RoCE incast (h1 + h2 → h3, both DSCP 26). Check:
   ECN-marked counter > 0 on queue 3. README: rxe on 7.3.6 doesn't react to CE (no CNP reaction); DCQCN comes in M5.

Each README ends with **What's real vs modelled** (real: Linux RDMA stack, DSCP marking, kernel routing control
plane; modelled: switch queues, scheduler and ECN marking in a userspace data plane at scaled rates; not modelled:
PFC, shared buffer, CNP reaction).
