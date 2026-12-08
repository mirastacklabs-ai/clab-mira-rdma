# `mira-cli`: the switch shell

`mira-cli` runs inside a `mira-switch` node and talks to the switch daemon (`mira-swd`) over its control socket. Its
commands mimic a SONiC-style NOS: `show` reads state, `config` edits `CONFIG_DB` and applies it live, `clear` resets
counters. It is a command line, not an interactive shell. Run it with `docker exec`:

```sh
docker --context colima-mira exec clab-mira-m3-pfc-lossless-sw1 mira-cli show interfaces status
```

Every `show` command takes `--json`. Tables show simulated values; columns named `Real-eq` or `*_REAL` convert them
to the real-world equivalent at the platform scale (1 Gb/s sim = 400G real). Environment: `MIRA_SWD_SOCKET`
(default `/run/mira/swd.sock`) and `MIRA_CONFIG` (default `/etc/mira/config_db.json`).

<picture><source media="(prefers-color-scheme: dark)" srcset="../diagrams/switch-dataplane.dark.svg"><img alt="Isometric diagram of the mira-switch container: ports feed an XDP program that redirects transit IPv4 over AF_XDP to mira-swd (FIB with ECMP, DSCP classification, MMU, ETS queues, WRED and ECN marking, PFC), with mira-cli reaching CONFIG_DB over swd.sock, FRR routes over netlink, and metrics on port 9101." src="../diagrams/switch-dataplane.svg"></picture>

The switch is simulated silicon: forwarding runs in userspace (`mira-swd`) at a scaled rate. `mira-cli` is the only
control path into it.

## `show`

| Command | Prints |
|---|---|
| `show interfaces status` | One row per port: Interface, Alias, Oper, Admin, Speed, Real-eq, MTU, IPv4 address. |
| `show interfaces counters` | RX_OK, RX_BYTES, RX_RATE, RX_REAL, TX_OK, TX_BYTES, TX_RATE, TX_REAL, DROPS per port. |
| `show queue counters [port]` | Port, Queue, TxPkts, TxBytes, Drops, TailDrop, WredDrop, EcnMarked, Depth(B), TxRate, TxReal. |
| `show qos map dscp-tc` | The DSCP to traffic-class map (TC and the DSCPs that map to it). |
| `show scheduler` | Port, Queue, Scheduler, Type (STRICT or DWRR), Weight, MaxBytes, WRED profile. |
| `show wred` | Profile, ECN, WRED, MinBytes, MaxBytes, MaxProb, Real-eq min and max, the queues using it, and whether the profile is configured or derived. |
| `show ip route`, `show arp` | The forwarding table (Destination, Proto, Next hop, Interface) and the neighbours (Address, MacAddress, Iface, State). |
| `show version` | The switch software version. |
| `show runningconfiguration` | The running CONFIG_DB as JSON (read-only; unlike `config save` it does not touch the saved file). |
| `show pfc counters [port]` | PFC frames sent and received per priority, as grids with columns 0 to 7. |
| `show priority-group watermark\|persistent-watermark [headroom] [port]` | Peak bytes per priority group since the last clear (persistent: since start). |
| `show queue watermark\|persistent-watermark [port]` | The same per egress queue. |
| `show buffer pool watermark` | Pool, Type, Size, Used, Watermark, Peak, Real-eq size and watermark. |
| `show buffer information` | Pools, buffer profiles (Size, Threshold, Xoff, Xon, XonOffset), priority-group and queue assignments, PFC priorities and the priority to PG map. |
| `show pfcwd config\|stats [port]` | Watchdog settings per port (Status, Action, Detection, Restoration), or per queue: StormDetected, Restored, DroppedPkts, DroppedBytes. |

## `config`

Changes are written to `CONFIG_DB` and applied to the running data plane. `config save` persists them to
`MIRA_CONFIG`; `config reload [file]` re-reads a file. Values are validated first; an invalid change is refused.

| Command | Effect |
|---|---|
| `config reload [file]`, `config save` | Reload from a file, or write the running config back to `MIRA_CONFIG`. |
| `config qos dscp-tc <dscp> <tc> [--map NAME]` | Map a DSCP value to a traffic class. |
| `config scheduler <queue \| port\|queue \| name> [--type STRICT\|DWRR] [--weight N]` | Scheduling of a queue. |
| `config wred <profile> [--min B] [--max B] [--prob PCT] [--ecn on\|off] [--wred on\|off]` | ECN marking and WRED drop thresholds (bytes of sim buffer). |
| `config queue <queue \| port\|queue> [--wred-profile NAME\|none] [--max-bytes B]` | Attach a WRED profile to a queue, or cap it. |
| `config interface ip add\|remove <port> <cidr>` | The address of a port. |
| `config interface pfc priority <port> <prio> on\|off` | Enable PFC on a priority of a port. |
| `config pfcwd start\|stop [--action drop\|forward] [--detection-time MS] [--restoration-time MS] [port]` | The PFC watchdog. |
| `config buffer profile add\|set <name> --pool P --size B --dynamic-th N\|--static-th B --xoff B --xon B --xon-offset B` | Create or change a buffer profile. |
| `config buffer profile remove <name>` | Delete a buffer profile. |
| `config buffer pg\|queue <[port\|]range> --profile NAME\|none` | Assign a profile to priority groups or queues. |
| `clear counters`, `clear watermarks [port]` | Reset counters or watermarks. |

Exit status: 0 ok, 1 the command failed, 2 usage error. The tables and fields behind these commands are in the
[CONFIG_DB schema](config-db.md).
