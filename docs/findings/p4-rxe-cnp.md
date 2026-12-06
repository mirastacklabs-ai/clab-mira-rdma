# P4 finding: rxe has no ECN/CNP/DCQCN support

Date 2026-12-06. Lab kernels: mainline 7.3.6 (arm64 and x86_64), soft-RoCE `rdma_rxe`.

## Question

(a) Does rxe set ECT on outgoing RoCEv2 packets? (b) Does an rxe receiver send a CNP (BTH opcode 0x81) on CE-marked
packets? (c) Does an rxe sender change rate or behaviour on a CNP? (d) Does rxe expose DCQCN/ECN knobs or counters?

## Answer

No to all four. rxe neither marks ECT, nor generates CNPs, nor reacts to them, and has no CC knobs or counters.
mira-rp must supply both the notification point (NP, receiver side) and the reaction point (RP, sender side).

## Source evidence (torvalds/linux tag v7.3, `drivers/infiniband/sw/rxe/`)

Files read: `rxe_net.c rxe_recv.c rxe_req.c rxe_resp.c rxe_verbs.c rxe_qp.c rxe.c rxe_hdr.h rxe_opcode.h rxe_hw_counters.[ch]`.

- `grep -niE "cnp|ecn|congest|0x81"` over those files: no hit in any logic (only unrelated "vectors"/"read" matches).
  No `INET_ECN_*` use, no CNP opcode, no congestion-control state in the QP.
- IP TOS is copied verbatim from the address vector, nothing else: `rxe_net.c:385` and `:409` pass
  `av->grh.traffic_class` to `rxe_init_ipv4_hdr/ipv6_hdr` (`iph->tos = tos`, `rxe_net.c:334`). ECT is therefore set only
  if the application sets a traffic class (rdma_cm `tos`), never by rxe itself.
- `rxe_hdr.h:76-77,192-223,350-367`: `BTH_FECN_MASK`/`BTH_BECN_MASK` accessors (`bth_fecn/bth_becn/bth_set_*`) exist
  but are not called from `rxe_recv.c`, `rxe_resp.c`, `rxe_req.c` or `rxe_net.c`. A received CE mark and a received
  BECN bit are both ignored.
- `rxe_hw_counters.h`: 17 counters only (`sent_pkts rcvd_pkts duplicate_request out_of_seq_request rcvd_rnr_err
  send_rnr_err rcvd_seq_err ack_deferred retry_exceeded_err retry_rnr_exceeded_err completer_retry_err send_err
  link_downed rdma_sends rdma_recvs sent_bytes rcvd_bytes`). Nothing for ECN, CNP or rate.

## Experiment

Two `mira-host:dev` containers on a throwaway containerlab (labs/p0-smoke topology, unique lab name, rxe), h2 writes to
h1: `ib_write_bw -R -F -D 8` (65536-byte messages, ~8 s). tcpdump on eth1 of both containers, then BPF filters on the
saved pcap: `ip[1]&3` (ECN bits), `udp[8]==0x81` (BTH opcode CNP), `udp[12]&0x40` (BECN), `udp[12]&0x80` (FECN).
CE forced on h2's egress (the data sender) with:

```sh
tc qdisc replace dev eth1 root handle 1: prio
tc filter add dev eth1 parent 1: protocol ip prio 1 u32 match ip protocol 17 0xff match ip dport 4791 0xffff \
  action pedit munge ip tos set 0x03 retain 0x03 pipe action csum ip4h
```

(The `csum ip4h` action is required: without it the IP checksum is wrong and the receiver drops everything. The mira
host image has no `iptables`; the host `clsact` qdisc is owned by `mira_pfc_tx`, so a root `prio` qdisc is used.)

| Arch | Run | write_bw avg | data pkts h2->h1 | ECT (01/10) | CE | CNP 0x81 | BECN/FECN bit |
|---|---|---|---|---|---|---|---|
| arm64 | baseline | 1132 MiB/s | 2,177,001 | 0 | 0 | 0 | 0 / 0 |
| arm64 | CE forced | 1078 MiB/s | 2,152,584 | 0 | 2,152,584 (100%) | 0 | 0 / 0 |
| amd64 (QEMU) | baseline | 26.0 MiB/s | 51,210 | 0 | 0 | 0 | 0 / 0 |
| amd64 (QEMU) | CE forced | 25.6 MiB/s | 51,257 | 0 | 51,257 (100%) | 0 | 0 / 0 |

Packets from h1 back to h2 (ACKs) stayed at ToS 0 and carried no opcode 0x81 in any run. The 2-5% bandwidth
difference is run-to-run noise (the receiver saw every packet CE-marked; the sender did not slow down or change its
packet rate). Earlier baseline runs of the same lab gave 796-838 MiB/s on arm64 and 23-40 MiB/s on amd64, so spread
between runs exceeds the CE effect.

Control surface: `rdma statistic show link <dev>/1` returns only the 17 generic counters above;
`/sys/class/infiniband/<dev>/ports/1/` has no `hw_counters/` and no `cc_params/`; `rdma sys show` has only
`netns/privileged-qkey/monitor/copy-on-fork`. No DCQCN or ECN tunables exist.

## Implication for P4

- Marking: ECN CE marking must come from the mira-switch (WRED/ECN, already in swd) on ECT traffic. Since rxe does not
  set ECT, either the lab hosts set the RoCE traffic class to ECT(0) (rdma_cm `tos`, `ib_write_bw --tclass`/`-T`, or
  `cma_roce_tos` in configfs; verify per tool) or the switch must mark ECN-capable and non-ECT alike for
  UDP/4791 (or mira-rp/tc can rewrite ToS to ECT(0) at the host). Decide in the P4 design.
- mira-rp must provide the NP: observe CE-marked RoCEv2 packets at the receiver (eBPF/AF_XDP on the host NIC), and
  emit a CNP (BTH opcode 0x81, BECN set, dest QP from the data flow) at most once per N us per flow (DCQCN `K` timer).
- mira-rp must provide the RP: on a CNP, apply the DCQCN rate-reduction/recovery state machine and enforce the rate
  externally (e.g. eBPF/tc shaping of the QP's flow), because rxe has no per-QP rate limiter and ignores CNPs. The CNP
  received at the sender is passed to rxe, which drops or ignores it; confirm that an unknown opcode 0x81 does not
  disturb the QP (not tested: no CNP was ever generated).
- Labs must say that "CNP generation and rate reaction are modelled by mira-rp, not by the rxe stack".
