# mira lab VM on macOS (Colima)

`mira-vm.sh` turns a Mac with Colima into a lab host: a Colima VM running a pinned mainline kernel with
`rdma_rxe`, `siw` and `rdma_ucm` loaded at every boot. rxe needs kernel 7.1 or later to pass traffic between
containers; the stock Ubuntu 24.04 kernels (6.8, 7.0) do not.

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

Settings via env vars: `MIRA_PROFILE` (mira), `MIRA_CPU` (8), `MIRA_MEMORY` (16 GiB), `MIRA_DISK` (60 GiB).
The first `up` downloads about 330 MB and takes several minutes. Run labs with `docker --context colima-mira`.

## What it changes in the VM

- Installs the pinned kernel debs (SHA-256 verified) and makes it the GRUB default, then restarts the VM.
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
