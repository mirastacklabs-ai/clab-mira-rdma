<!-- SPDX-License-Identifier: Apache-2.0 -->
# rp: host reaction point

Host-side RDMA fabric agents. eBPF and C sources are GPL-2.0; scripts and docs are Apache-2.0.

## PFC pause agent (`rp/pfc/`, plan D28/D29)

- `pfc.bpf.c`: XDP program on the host port that consumes 802.1Qbb frames (ethertype 0x8808, opcode 0x0101) and
  records a per-priority pause time; tc-egress program that maps DSCP to a priority and, for PFC-enabled priorities
  that are paused, sets the packet's earliest departure time so an `fq` qdisc holds it. The agent never drops.
- `mira-pfcd.c`: loads both programs on `${MIRA_RDMA_NETDEV:-eth1}`, sets `fq` (large limits), pins maps under
  `/sys/fs/bpf/mira/<dev>/`, then exits (the programs stay attached). `MIRA_PORT_SPEED` (Mb/s, default 1000) sets the
  length of a pause quantum (512 bit times).
- `mira-dcb.c`: a shim that accepts iproute2 `dcb` syntax (veth has no DCB support): `pfc set|show`, `app add|del|show`,
  `-j` for JSON, and `pfc storm` (debug) that sends continuous PFC frames.
- `mira-host-init` starts it when `MIRA_PFC=on` (default) and never fails the container if it cannot attach.

Build (arm64 and amd64, cross-compiled, nothing runs under QEMU):

```sh
make DOCKER="docker --context colima" dev-image-bpf-c rp-build
make DOCKER="docker --context colima-mira" image-mira-host   # picks up images/mira-host/rp-dist/
```

What is real and what is modelled: the pause is honoured by the real Linux stack, but a held packet leaves when the
quanta that was current when it was queued expires; a later refresh or XON does not move it (see the design notes in
the P3 spec).
