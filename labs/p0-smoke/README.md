# P0 smoke lab

Two `mira-host` containers (`h1`, `h2`) joined by one link. The lab runs `ib_write_bw` and
`ib_send_lat` between them over soft-RoCE (rxe) and then soft-iWARP (siw).

<picture><source media="(prefers-color-scheme: dark)" srcset="../../docs/diagrams/p0-smoke.dark.svg"><img alt="Isometric diagram of the P0 smoke lab: h1 and h2 linked eth1 to eth1 inside the Colima lab VM, each with an rxe device." src="../../docs/diagrams/p0-smoke.svg"></picture>

*Deploy, create the rxe devices, run `ib_write_bw` from h2 to h1, then tear down.*

## What it proves

This is the P0 exit criterion on the Mac: two containers run `ib_write_bw` over rxe and over siw
on the Apple Silicon Colima VM (kernel 7.3.6, from `vm/colima/mira-vm.sh up`). The same lab
works on a Linux host that passes `mira doctor`.

## Run

```sh
make DOCKER="docker --context colima-mira" image-mira-host   # build the image in the mira VM
make smoke-p0                                                # deploy, test rxe then siw, destroy
MODES=rxe make smoke-p0                                      # one transport only
```

`make smoke-all` builds the image and runs this lab in both the arm64 (`mira`) and emulated amd64 (`mira-amd64`) VMs.

`smoke.sh` deploys with containerlab `0.83.0` in a container, waits for the devices, prints a
PASS/FAIL summary with bandwidth and latency, and always destroys the lab. The topology reads
`MIRA_RDMA` (default `rxe`), so it can also be deployed by hand with `MIRA_RDMA=siw`.

## What's real vs modelled

- Real: the Linux RDMA stack (rdma-core, verbs, rdma_cm, perftest) and the in-kernel rxe/siw
  drivers, including RoCEv2 framing for rxe.
- Modelled: there is no RDMA NIC. Packets are processed in software on a veth link, so
  bandwidth and latency numbers say nothing about real hardware. There is no switch here, no
  PFC, no ECN and no lossless behaviour.
