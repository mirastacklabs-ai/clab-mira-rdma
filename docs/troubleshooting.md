# Troubleshooting

Start with `mira doctor` on Linux, or `vm/colima/mira-vm.sh status` on macOS (it shows the VM's kernel, modules, DNS and
Docker). Then find your symptom below.

## The lab will not start

**`topology file missing` on `mira lab start` or `mira lab reset`.**
Seen after a `stop` or a `reset`: the redeploy cannot find the topology file. Run the command again; a retry works.
If it keeps failing, `mira lab stop --force` clears the state, then `mira lab start <lab>`.

**A lab is already active.** Only one lab runs per Docker context. `mira lab status` shows which; `mira lab stop`
destroys it. Check that no `clab-*` containers remain: `docker --context colima-mira ps`.

**Image pulls fail or hang in the amd64 VM.** The amd64 VM's `/etc/resolv.conf` could point at a resolver that never
answers, so DNS lookups failed. `MIRA_ARCH=x86_64 vm/colima/mira-vm.sh up` repairs it (it repoints the VM at Lima's
resolver); `status` shows a `dns:` line that must say `OK`.

**A host node fails with `no RDMA device bound to eth1` or a netdev timeout.** The host container could not create its soft-RDMA
device. Check `MIRA_RDMA` is `rxe` or `siw`, and that the modules are loaded in the VM or on your host
(`vm/colima/mira-vm.sh status`, or `lsmod | grep -E 'rdma_rxe|siw'`).

**A duplicate RDMA device name fails with "Too many open files in system".** RDMA device names are global to the
kernel; two labs (or two Docker contexts on one Linux host) that use the same node names collide. Stop the other lab.

## RDMA does not work

**`ib_write_bw` or `rping` hangs after the handshake (rxe).** rxe passes traffic between containers only on kernel
**7.1 or newer**: before that, its UDP 4791 socket lives in the initial namespace
([why](findings/p0-rdma-on-colima.md)). Check `uname -r` in the VM or on the host. The lab VMs run 7.3.6. siw (iWARP)
works on older kernels, which is why [M8](labs/index.md) uses it.

**`mira doctor` warns "rxe network-namespace support unverified".** The check looks for symbols that only exist once
`rdma_rxe` is loaded. `sudo modprobe rdma_rxe` and run it again.

**Wildcard listen fails with siw (`cma_listen_on_dev -98`).** Bind to the address: `ib_write_bw --bind_source_ip=<ip>`,
`rping -a <ip>`.

## Docker context

**My other `docker` commands now talk to the VM.** `colima start` and `colima restart` switch the active Docker
context to the VM's. `mira` is not affected (it passes its own `--context`), but run `docker context use <previous>`
for everything else, or `docker --context colima-mira ...` for the VM.

**`mira` says it cannot reach Docker.** Check `docker context ls`: `colima-mira` must exist (it is created by
`mira-vm.sh up`) and the VM must be running. For the amd64 VM set `MIRA_ARCH=x86_64` or `MIRA_DOCKER_CONTEXT=colima-mira-amd64`.

## Telemetry and ports

**Grafana is not at `http://127.0.0.1:13000`.** The port depends on the Docker context: 13000 for `colima-mira`, 13001 for
`colima-mira-amd64`, 13002 for other contexts. `mira lab start` prints the URL. Change it with `MIRA_GRAFANA_PORT`.
If another program holds the port, free it or set `MIRA_GRAFANA_PORT`.

**Dashboards are empty.** The first scrape takes a few seconds. If still empty, check the Per-Flow dashboard's exporter
source health, and that the node exposes `:9101` (switch) or `:9102` (host); see [Metrics](reference/metrics.md).
`--no-telemetry` starts a lab without them on purpose.

**First start is slow or offline.** The first `mira lab start` pulls the node images and two telemetry images. Use
`--no-telemetry` to avoid the telemetry pulls.

## Checks fail or give different numbers

Check results are compared **within one run**, never against fixed rates, because the simulation shares a laptop's
CPU. If a measuring check fails once, run `mira lab check` again with nothing else heavy running. The amd64 VM
runs at 200 Mb/s and is slower; Apple Silicon arm64 is the reference.

## Still stuck

Open an issue with the output of `mira version`, `mira doctor`, and `vm/colima/mira-vm.sh status` (macOS):
<https://github.com/mirastacklabs-ai/clab-mira-rdma/issues>.
