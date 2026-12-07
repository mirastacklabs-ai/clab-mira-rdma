# Environment variables

## Read by `mira` (your shell)

| Variable | Default | Meaning |
|---|---|---|
| `MIRA_DOCKER_CONTEXT` | `colima-mira` on macOS | Docker context the lab runs on. `--context` overrides it. |
| `MIRA_ARCH` | `aarch64` | `x86_64` selects the amd64 VM (`colima-mira-amd64`) in `mira` and in `vm/colima/mira-vm.sh`. |
| `MIRA_CLAB_IMAGE` | pinned `ghcr.io/srl-labs/clab` tag | The Containerlab image `mira` runs. See [Compatibility](../compatibility.md). |
| `MIRA_HOST_IMAGE`, `MIRA_SWITCH_IMAGE`, `MIRA_IBSIM_IMAGE` | the release's own tag, else `:edge` | Override the `mira-host`, `mira-switch` and `mira-ibsim` images a lab uses. |
| `MIRA_PORT_SPEED` | 200 on the amd64 VM, 1000 elsewhere | Simulated switch port speed in Mb/s. |
| `MIRA_DCQCN_TIME_SCALE` | 4 (arm64 VM), 32 (amd64 VM) | DCQCN time scale S: DCQCN timers are multiplied by it so that they make sense at the simulated speed. |
| `MIRA_GRAFANA_PORT` | 13000 (arm64 VM), 13001 (amd64 VM), 13002 otherwise | Host port of the lab's Grafana. |

## Read by the images (set in a lab's topology file)

### `mira-host`

| Variable | Default | Meaning |
|---|---|---|
| `MIRA_RDMA` | `rxe` | Soft-RDMA driver: `rxe` (RoCEv2), `siw` (iWARP) or `none`. |
| `MIRA_RDMA_NETDEV` | `eth1` | Netdev(s) to attach a soft-RDMA device to, one device each. A space- or comma-separated list on multi-NIC hosts. |
| `MIRA_NETDEV_TIMEOUT` | 60 | Seconds to wait for the netdev to appear. |
| `MIRA_PFC` | `on` | `on` starts the host PFC agent (`mira-pfcd`); `off` skips it. |
| `MIRA_DCQCN` | `off` | `on` starts the DCQCN agent (`mira-rpd`); needs `MIRA_PFC=on`. Off keeps labs M0 to M4 free of congestion control. |
| `MIRA_DCQCN_TIME_SCALE`, `MIRA_DCQCN_STALL_MS` | set by `mira` | DCQCN time scale S, and the ACK stall allowance of the minimum-rate floor (ms). |
| `MIRA_EXPORTER` | `on` | `off` skips `mira-host-exporter` (`:9102`). |
| `MIRA_PORT_SPEED` | 1000 | Simulated port speed in Mb/s, used for the pause quanta. |

### `mira-switch`

| Variable | Default | Meaning |
|---|---|---|
| `MIRA_PORTS` | every `ethN`, N >= 1 | Comma-separated ports to switch. |
| `MIRA_PORTS_EXPECTED` | 2 | Number of ports to wait for when `MIRA_PORTS` is unset. |
| `MIRA_NETDEV_TIMEOUT` | 60 | Seconds to wait for the ports. |
| `MIRA_PORT_SPEED` | 1000 | Simulated speed of every port in the generated default config. |
| `MIRA_PORT_MTU` | 1500 | MTU of the ports. Native XDP on veth caps it near 3500. |
| `MIRA_SWD_ARGS` | empty | Extra arguments for `mira-swd run`. |
| `MIRA_FRR` | `0` | `1` starts FRR (zebra, mgmtd, staticd, bgpd) in the node; it needs `/etc/frr/frr.conf` from the lab. |
| `MIRA_FRR_WAIT` | 30 | Seconds to wait for FRR's `vtysh` after starting it. |
| `MIRA_SWD_SOCKET`, `MIRA_CONFIG` | `/run/mira/swd.sock`, `/etc/mira/config_db.json` | Read by `mira-cli`. |

### `mira-ibsim`

| Variable | Default | Meaning |
|---|---|---|
| `MIRA_IBSIM_ROLE` | `admin` | `fabric` runs the simulated fabric, `sm` runs a supervised OpenSM, `admin` is a node with the diagnostics tools. |
| `MIRA_IBSIM_NODE` | required for `sm` and `admin` | The fabric host this node attaches to. |
| `MIRA_IBSIM_FABRIC` | `fabric` | Name of the fabric container. |
| `MIRA_SM_PRIORITY` | from `opensm.conf` | `sm_priority` of this OpenSM. |
| `MIRA_SM_START_DELAY` | 0 | Seconds to hold back the first OpenSM start (decides which SM wins the first election). |

### Other

`MIRA_PROFILE`, `MIRA_CPU`, `MIRA_MEMORY` and `MIRA_DISK` configure the lab VM script `vm/colima/mira-vm.sh`
(Colima profile name, CPUs, GiB of memory, GiB of disk). `MT_DEBUG=1` makes [`mira-traffic`](mira-traffic.md) log
connection-manager events.
