<!-- SPDX-License-Identifier: Apache-2.0 -->
# rp: host reaction point

Host-side RDMA fabric agents. eBPF and C sources are GPL-2.0; scripts and docs are Apache-2.0.

Two agents: `rp/pfc` (PFC and the rate-limiting qdisc) and `rp/dcqcn` (DCQCN). Start `mira-pfcd` first.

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

## DCQCN agent (`rp/dcqcn/`, plan D40-D44, spec `docs/specs/p4-dcqcn.md`)

- `dcqcn.bpf.c`: tcx programs on the host port, independent of the `pfc.bpf.c` tc classifier. Ingress: the **NP** part
  sees RoCEv2 data with CE on an NP-enabled priority, filters per queue pair (one event per `K`) and sends an event to
  userspace; the **RP** part consumes CNPs (BTH opcode 0x81) with `TC_ACT_SHOT`, so rxe never sees them, only while RP is
  enabled on some priority. Egress: on RP-enabled priorities it sets ECT(0) on Not-ECT RoCEv2 (checksum fixed
  incrementally) and counts bytes per flow slot at tcx egress, not at the NIC wire. It never drops data.
- `mira-rpd.c`: the agent, one per host container (`mira-rpd [-f] [dev]`, `mira-rpd stop`; started by `mira-host-init`
  when `MIRA_DCQCN=on`, or on demand by `mira-dcqcn`). It builds CNPs (`cnp.c`; `qptable.c` maps local to remote QPN),
  runs the DCQCN math (`dcqcn.c`) per flow on a timer, and writes each flow's rate into `flow_rate`; the `sch_bpf`
  qdisc of `rp/pfc` enforces it per flow slot (above). Control socket: `/run/mira/rpd.sock`.
- `mira-dcqcn.c`: the CLI. `mira-dcqcn [-j] np|rp enable|disable <prio>`, `set <prio> <param> <value>` (`k`, `t_alpha`,
  `t_i`, `b`, `f`, `g`, `r_ai`, `r_hai`, `r_min`, `reduce_gap`, `cnp_dscp`) and `show [config|counters|flows]`.
- Environment: `MIRA_RDMA_NETDEV` (default `eth1`), `MIRA_PORT_SPEED` (Mb/s, default 1000), `MIRA_DCQCN_TIME_SCALE`
  (the time scale S, set by `mira` per VM: 4 on arm64, 32 on amd64), `MIRA_DCQCN_STALL_MS` (0-267, D58): the host's
  ACK stall allowance. It raises the `R_min` floor (amd64: 185 ms gives about 9.6 Mb/s; arm64: 0 gives about 6 Mb/s) so a
  paced flow does not hold its packets past the RC ACK timeout.
- Counters (`mira-dcqcn show counters`): `np_ce` (CE packets seen), `cnp_sent`, `cnp_rx` (CNPs dropped before rxe, so
  it counts only CNPs the RP consumed), `rate_cuts`, `ect_set` (packets the RP marked ECT), `rp_unslotted` (RP-priority
  packets that took the unpaced path; more than a few percent of `ect_set` means a sender escapes DCQCN), `slot_assign`,
  `slot_release`, `rp_rekeyed` (a flow's remote QPN changed and its slot moved to the new key), `rp_slots_full`,
  `np_unmapped` / `rp_unmapped` (no QP table entry), `min_rc_kbps`, `ringbuf_full`.
- Parameters, their paper values and what is chosen or modelled: [PARAMS.md](dcqcn/PARAMS.md).
- Restarting `mira-rpd` while a flow is slotted releases its slots at once; packets queued in a slot can then be
  overtaken by later ones of the same queue pair (reordering, which rxe treats as loss). If the agent dies, the qdisc
  ignores its slots once the heartbeat is stale, so a crash never paces a flow forever.

Build and test: `make DOCKER="docker --context colima" dev-image-bpf-c rp-build rp-test` (`rp-test` runs the pure unit
and property tests of the DCQCN math, CNP and ICRC, and the QP table parser).

What is real and what is modelled: the NP and RP are a host agent (eBPF plus a daemon), not NIC firmware; see
[PARAMS.md](dcqcn/PARAMS.md) and the lab M5 note for the differences (alpha timer grid, byte counter at tcx egress).
