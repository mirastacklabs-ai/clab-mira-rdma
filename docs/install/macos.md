# macOS (Colima VMs)

macOS cannot load the RDMA kernel modules, so the labs run in a Linux VM that Colima manages. A script in this repo
creates the VM on a pinned mainline kernel (7.3.6) with the modules loaded at every boot. Nothing else is installed
on the Mac besides Colima and the Docker CLI.

## Prerequisites

- Apple Silicon Mac. 16 GiB of RAM is the practical minimum for the arm64 VM (it takes 16 GiB of its own by default;
  both VMs at once need a Mac with more).
- [Colima](https://github.com/abiosoft/colima) and the Docker CLI (for example from Homebrew).
- For the optional amd64 VM only: `qemu` and `lima-additional-guestagents` (Homebrew).
- A clone of this repository (the script lives in `vm/colima/`), or the `mira-vm.sh` file from it.

## The two VMs

| VM | Colima profile | Docker context | Arch and driver | Default size | Simulated port speed |
|---|---|---|---|---|---|
| arm64 (default) | `mira` | `colima-mira` | native (vz) | 8 CPU, 16 GiB RAM, 60 GiB disk | 1000 Mb/s |
| amd64 (optional) | `mira-amd64` | `colima-mira-amd64` | emulated (QEMU), slower | 10 CPU, 10 GiB RAM, 40 GiB disk | 200 Mb/s |

Use the arm64 VM unless you want to check that something also works on x86_64. Labs are verified on both; the amd64
VM runs the simulated links at 200 Mb/s because it is emulated, so absolute rates differ and the lab checks compare
numbers within one run.

## Create, check and stop

```sh
vm/colima/mira-vm.sh up                       # arm64 VM
MIRA_ARCH=x86_64 vm/colima/mira-vm.sh up      # optional amd64 VM
vm/colima/mira-vm.sh status                   # kernel, modules, DNS, Docker
vm/colima/mira-vm.sh down                     # stop it when you are done
```

The first `up` downloads and installs the pinned kernel and takes several minutes. It loads `rdma_rxe`, `siw`,
`rdma_ucm`, `sch_netem` and `sch_tbf` at every boot, and repairs the VM's DNS if lookups fail. The script refuses to
touch the Colima `default` profile. Override sizes with `MIRA_CPU`, `MIRA_MEMORY` (GiB) and `MIRA_DISK` (GiB) before
the first `up`.

## Docker context

`colima start` switches your active Docker context to the VM. `mira` always uses the VM's own context
(`colima-mira`, or `colima-mira-amd64` with `MIRA_ARCH=x86_64`), so it is not affected, but your other `docker`
commands are. Run `docker context use <previous>` afterwards, or pass `--context colima-mira` to `docker` when you
look inside a lab.

## Next

Continue with [Getting started](../getting-started.md#2-get-mira): get `mira` and start your first lab. If `mira doctor`
or a lab fails, see [Troubleshooting](../troubleshooting.md).
