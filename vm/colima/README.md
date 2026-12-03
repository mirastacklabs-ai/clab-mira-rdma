# mira lab VM on macOS (Colima)

`mira-vm.sh` turns a Mac with Colima into a lab host: a Colima VM running a pinned mainline kernel with
`rdma_rxe`, `siw` and `rdma_ucm` loaded at every boot. rxe needs kernel 7.1 or later to pass traffic between
containers; the stock Ubuntu 24.04 kernels (6.8, 7.0) do not.

<picture><source media="(prefers-color-scheme: dark)" srcset="../../docs/diagrams/lab-vms.dark.svg"><img alt="Isometric diagram of the Mac layout: macOS host, Colima default VM, and the mira (arm64) and mira-amd64 lab VMs on kernel 7.3.6." src="../../docs/diagrams/lab-vms.svg"></picture>

*Three Colima VMs: `default` for builds and lint, plus the two lab VMs on the pinned kernel.*

## Requirements

- Apple Silicon Mac, [Colima](https://github.com/abiosoft/colima) and the Docker CLI.
- Nested virtualization is not needed (Colima's `vz` VM type).
- Nothing is installed on the Mac; packages go inside the VM only.

## Usage

```sh
vm/colima/mira-vm.sh up       # create or start, install kernel, load modules (safe to re-run)
vm/colima/mira-vm.sh status   # state, kernel, modules, pin check
vm/colima/mira-vm.sh ssh [cmd]
vm/colima/mira-vm.sh down
```

Settings via env vars. `MIRA_ARCH` selects the VM: `aarch64` (default) or `x86_64`. Defaults per arch:

| `MIRA_ARCH` | Profile | VM type | CPU | Memory | Disk |
|---|---|---|---|---|---|
| `aarch64` | `mira` | `vz` (native) | 8 | 16 GiB | 60 GiB |
| `x86_64` | `mira-amd64` | `qemu` (emulated) | 6 | 10 GiB | 40 GiB |

`MIRA_PROFILE`, `MIRA_CPU`, `MIRA_MEMORY` and `MIRA_DISK` override these. The x86_64 VM is emulated
(QEMU on Apple Silicon), so it is much slower, including first boot and the kernel install. It exists to
validate labs on amd64: `MIRA_ARCH=x86_64 vm/colima/mira-vm.sh up`, then use `docker --context colima-mira-amd64`.
`make smoke-all` runs the smoke lab on both VMs. `up` on an existing VM applies a changed CPU or memory size (stop, then start with the new size; same disk).
The first `up` downloads about 330 MB and takes several minutes. Run labs with `docker --context colima-mira`.

## What it changes in the VM

- Installs the pinned kernel debs (SHA-256 verified), boots it once, and restarts the VM. Only after
  `uname -r` matches the pin does it become the GRUB default (`GRUB_DEFAULT=saved` in
  `/etc/default/grub.d/99-mira.cfg`, then `grub-set-default`).
- Rollback: if the new kernel does not boot, the previous kernel is still the saved default, so the next
  `colima restart -p <profile>` returns to it and `up` reports the mismatch. Re-running `up` migrates an
  older permanent-default setup to this mechanism (a no-op once migrated).
- If a new kernel hangs at boot, the one-shot GRUB entry is already consumed, so
  `colima stop -f -p <profile> && colima start -p <profile>` boots the previous kernel.
- Writes `/etc/modules-load.d/mira.conf` and sets `rdma system` netns mode to `shared`.

Colima start and restart switch your active docker context to `colima-<profile>`. The script restores the
previous context on exit; if you run `colima` yourself, run `docker context use colima` afterwards.

## Kernel pin

The version, URLs and SHA-256 sums sit in one block at the top of the script. To bump: change the block, with
sums from `<base URL>CHECKSUMS`, and re-run `up`. Move to 7.4.y stable when released: it carries rxe fix
`4af07308d822`.

## Remove

```sh
colima delete -p mira
```
