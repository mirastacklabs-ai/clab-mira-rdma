# Linux (native)

On Linux the labs run on your own Docker. `mira doctor` checks everything below and prints the fix for each failure.

## Requirements

| Need | Version | Why |
|---|---|---|
| Linux kernel | **7.1 or newer** for rxe (RoCEv2) | rxe only works across container network namespaces from 7.1. Older kernels cannot run the RoCE labs. |
| Linux kernel | 6.8 or newer for siw (iWARP) only | siw works in containers on older kernels, but most labs need rxe. |
| Kernel config | `CONFIG_BPF_SYSCALL`, `CONFIG_XDP_SOCKETS`, bpffs mounted at `/sys/fs/bpf` | The simulated switch uses AF_XDP, and the host PFC and DCQCN agents use eBPF. |
| Docker Engine | recent | Runs the node containers (privileged). |
| Containerlab | see [Compatibility](../compatibility.md) | Deploys the topologies. `mira` runs the pinned Containerlab container for you, so a host install is optional. |
| iproute2 | with `rdma` | Creates soft-RDMA devices. |
| Resources | 4 CPUs and 8 GiB at the very least; 8 CPUs and 16 GiB recommended | The AF_XDP switch busy-polls. |

The RDMA kernel modules:

```sh
sudo modprobe rdma_rxe        # soft-RoCE
sudo modprobe siw             # soft-iWARP
sudo modprobe rdma_ucm        # user-space RDMA connection manager
sudo modprobe sch_netem       # used by labs that add delay or loss
sudo modprobe sch_tbf         # used by labs that shape rates
```

To load them at every boot, list them in `/etc/modules-load.d/mira.conf`. On Ubuntu, kernels before 7.0 ship rxe and
siw in `linux-modules-extra-$(uname -r)`; a mainline 7.x kernel from kernel.ubuntu.com has them in the main modules
package. This repository pins mainline 7.3.6 for its lab VMs.

## Steps

1. Install Docker Engine and make sure your user can run `docker` (or use `sudo`).
2. Install `mira`: [download and verify a release](../getting-started.md#install-a-prebuilt-mira), or build it with
   `make go-build`.
3. Run the doctor:

    ```sh
    mira doctor
    ```

    Each line is `pass`, `warn` or `fail`. Fix every `fail`. A `warn` on rxe network-namespace support means the
    kernel is below 7.1 or the symbols could not be verified before `rdma_rxe` is loaded; load the module and run it
    again.
4. Start a lab: `mira lab start m0`. See [Getting started](../getting-started.md#4-run-a-lab).

On native Linux there is no `--context`; `mira` uses your default Docker. On other Docker contexts (including native Linux) Grafana is published on port 13002 (`MIRA_GRAFANA_PORT` overrides it).
