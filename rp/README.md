<!-- SPDX-License-Identifier: Apache-2.0 -->
# rp: host reaction point

Host-side RDMA fabric agents. eBPF and C sources are GPL-2.0; scripts and docs are Apache-2.0.

## PFC pause agent (`rp/pfc/`, plan D28/D29)

- `pfc.bpf.c`: three parts. An XDP program on the host port consumes 802.1Qbb frames (ethertype 0x8808, opcode
  0x0101) and records a per-priority pause time. A tc-egress classifier maps DSCP to a priority in `skb->priority` and,
  for IPv4 UDP port 4791, tags the flow's slot (below). A `sch_bpf` struct_ops qdisc (D31) keeps one FIFO per
  priority, skips PFC-enabled priorities that are paused (a pause holds the packets, it never drops them), and
  paces dequeue at the port speed (D32).
- Flow slots (D42, `flow.h`): up to 64 flows (key: IPv4 daddr + BTH DestQP) get a slot in the `flow_slot` map and a rate
  in `flow_rate` (kb/s, 0 = unlimited). Slotted packets go to a per-slot FIFO; dequeue picks the eligible flow with the
  earliest next departure, reads the slot's current rate (a rate change applies from the next packet), and never drops
  for rate limiting. This is the enforcement point of the DCQCN reaction point; `rp_enable` keeps the qdisc installed
  while the reaction point is on. Rules (see `flow.h`): CNPs are never slotted; only `rp_enable` priorities are;
  a slot has one priority; packets of a newly assigned slot wait for the earlier unslotted ones (no reordering); a
  slot is released only when `slot_qlen[slot]` is 0. Slotted and unslotted traffic share the link as two classes
  that alternate (modelled, not a per-priority round robin).
- Start order: `mira-pfcd` first, then `mira-rpd`/`mira-dcqcn`. A `mira-pfcd` restart keeps the shared pins
  (`dscp_prio`, `rp_enable`, `flow_slot`, `flow_rate`, `slot_qlen`) and reinstalls the qdisc if needed.
- `mira-pfcd.c`: loads the programs on `${MIRA_RDMA_NETDEV:-eth1}`, registers the qdisc, pins maps and the qdisc link
  under `/sys/fs/bpf/mira/<dev>/`, then exits (the programs stay attached). `MIRA_PORT_SPEED` (Mb/s, default 1000)
  sets the length of a pause quantum (512 bit times) and the pacing rate. The qdisc is installed as the root by
  `qdisc.h` (`mira_sync_qdisc`, shared by `mira-dcb` and the DCQCN agent) while any PFC or RP priority is enabled.
- `mira-dcb.c`: a shim that accepts iproute2 `dcb` syntax (veth has no DCB support): `pfc set|show`, `app add|del|show`,
  `-j` for JSON, and `pfc storm` (debug) that sends continuous PFC frames.
- `mira-host-init` starts it when `MIRA_PFC=on` (default) and never fails the container if it cannot attach.

Build (arm64 and amd64, cross-compiled, nothing runs under QEMU):

```sh
make DOCKER="docker --context colima" dev-image-bpf-c rp-build
make DOCKER="docker --context colima-mira" image-mira-host   # picks up images/mira-host/rp-dist/
```

What is real and what is modelled: the pause is honoured by the real Linux stack. A held priority is polled every
50 us, so XON is noticed within about that time rather than instantly. Flow rate limiting is a software pacer in the
host qdisc, not NIC hardware rate limiters (see the P3 and P4 specs).
