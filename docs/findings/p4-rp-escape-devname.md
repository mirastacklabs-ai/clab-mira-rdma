<!-- SPDX-License-Identifier: Apache-2.0 -->
# P4 finding: M5 RP escape came from truncated RDMA device names

Date 2026-12-06. Branch `p4-dcqcn`, found at `eef07fb`. Lab VMs `mira` (arm64) and `mira-amd64` (x86_64), kernel 7.3.6.

## Symptom

`mira lab verify m5-ecn-dcqcn` failed on both arches, 3/3 runs: one sender of task 2/3 (`t2-paced-h2` = 100,
`t3-paced-h2` = 99-100; `rp_unslotted` as a percentage of `ect_set`) ran unpaced while the others were paced. Knock-on:
`t3-jain` 0.41/0.79, `t3-share`, the XOFF checks. `rp-it` (one sender) passed.

## Root cause

`QPT_DEVNAME_MAX` in `rp/dcqcn/qptable.h` was 32, so the QP table and `mira-rpd`'s own device name (read from
`/run/mira/rdma-dev`) kept only the first 31 characters of an RDMA device name. `mira-host-init` makes names of up to
63 characters, `<type>-<lab>-<node>-<hash>`, where hosts of one lab differ only after the lab name. `mira lab verify`
names the lab `mira-verify-m5-ecn-dcqcn-<6 hex>`, which gives:

```text
rxe-mira-verify-m5-ecn-dcqcn-cc462f-h1-10fd00
rxe-mira-verify-m5-ecn-dcqcn-cc462f-h2-7a1919
|<---------- first 31 chars equal --->|
```

Truncated, all four hosts' devices compare equal. RDMA restrack entries of every device are visible in every netns,
and rxe numbers QPs per device from 17, so h1 and h2 both own an lqpn 20. `qpt_by_name_lqpn()` returned the first
match in the dump, which is the other host's QP for one of the two senders. That sender's agent keyed its slot with the
other host's remote QPN, so its packets never matched `flow_slot` (100% `rp_unslotted`). The escape detector re-read
the same wrong entry, so re-keying could not repair it. Which host loses depends on device order (h2 in the handoff
runs, h1 in the reproduction below).

Why it was missed: `mira lab start` names the lab `mira-m5-ecn-dcqcn`, so its device names are exactly 31 characters
(`rxe-mira-m5-ecn-dcqcn-h1-99e109`) and stay unique. A by-hand run of t1+t2 in a started lab was paced (h2 1.5%,
0.14%). `rp-it` (`p4it-<arch>-<pid>`, 29-32 characters) and the T6 confirmation runs used short names too. The NP side
(h3) had the same latent bug.

## Evidence

Sampler on h1 during a failing `lab verify` (arm64, HEAD images):

- `rdma res show qp` on h1: own data QP `lqpn 20 rqpn 22`. h2's device also lists `lqpn 20 rqpn 24`.
- `mira-dcqcn show flows` on h1: `10.0.3.1 lqpn 20 rqpn 24 slot 0`, `rp_rekeyed 1`; `rp_unslotted` grew in step
  with `ect_set` (21253 / 45907 two seconds in, 254419 / 279073 at the end of t2).
- Result: `t2-paced-h1` 91.1, `t3-paced-h1` 97.7 (h2 paced in that run).

## Fix

`QPT_DEVNAME_MAX` 64 (the kernel's `IB_DEVICE_NAME_MAX`), so names are never truncated. Regression test in
`rp/dcqcn/test/test_qptable.c`: the two real names above with the same lqpn, plus a 63-character name. It failed with
32 (3 failures) and passes with 64.

## Verification (fresh `mira-host:dev` images on both VMs)

| Run | Paced checks (%, `rp_unslotted` / `ect_set`) | Verify result |
|---|---|---|
| M5 amd64 #1 | all pass (values not captured) | PASS |
| M5 amd64 #2 (image also had an rp-it experiment, since reverted) | t2 h1 0.33, h2 0.64; t3 h1 0.17, h2 0.18, h4 0.25 | PASS |
| M5 arm64 #1 | all pass (values not captured) | `t3-xoff-less` 57.4, `t3-util` 78.8 |
| M5 arm64 #2 | t2 h1 0.09, h2 0.22; t3 h1 0.03, h2 0.03, h4 0.08 | `t3-xoff-less` 72.1 |
| M5 arm64 #3 | t2 h1 0.10, h2 0.39; t3 h1 0.03, h2 0.09, h4 0.12 | `t3-xoff-less` 84.5, `t3-util` 77.5 |
| rp-it arm64 ×2, amd64 ×2 | — | PASS |

The escape is gone on both arches. The remaining arm64 M5 failures happened with all three senders paced. D61
(`16fbb83`: `t3-xoff-less` <= 100% of t1, `t3-util` >= 75%) settles them; every value above passes the D61 limits.

## Dead end on the way

None for this bug: the first hypothesis from the evidence (two hosts' devices resolve to the same QP table entries) was
the cause.

## Second issue: amd64 rp-it flake (one cause fixed; a rarer residual is a known issue, D63)

rp-it device names are at most 32 characters, and h1 and h2 differ before character 31, so the truncation above does
not touch rp-it. The flake persisted with that fix: 6 failures in 17 amd64 runs with DCQCN on (2026-12-06), always the
same signature, for example `completer_retry_err` h1 +1, `rcvd_seq_err` h1 +2, `out_of_seq_request` h2 +2,
`duplicate_request` h2 +9 to +47. arm64 has never failed.

Evidence from a per-second sampler (rxe counters, agent counters and flows, host qdisc, switch port and queue drops,
`ethtool -S` drop and error counters on every veth of the path), 2026-12-06:

- Errors appear in every phase (line rate, the CE to line-rate step, the R_min phase).
- `rp_unslotted` (counted by the dcqcn tcx program, which ignores the heartbeat) did not move, no `slot_release`, no
  `rp_rekeyed`. A debug `mira-rpd` logged no heartbeat gap above 200 ms. That was read as "the classifier never saw a
  stale heartbeat"; it could not see a heartbeat that is *ahead* of the classifier's clock (below).
- No drop is counted anywhere (host qdisc, host and switch veths, switch port and queues).

**Packet capture (2026-12-07).** tcpdump of RoCEv2 on h1 and h2 `eth1` caught a failing run (1 in 12). On h1's own
egress tap (after the qdisc) QP 19 went PSN 9775735 → 9775800; the 64 originals 9775736..9775799 followed 1.2 ms
later and then 9775801, and about 32 ms later rxe's go-back-N retransmission. Nothing was lost: one packet overtook the
64 packets queued in its flow slot (64 = rxe's per-QP in-flight skb limit). h2 saw the same sequence and NAKed
(PSN sequence error).

**Root cause (fixed).** mira-rpd writes `clock_gettime(CLOCK_MONOTONIC)` into `rpd_heartbeat`, and the classifier
tested `bpf_ktime_get_ns() - *hb < MIRA_RPD_HB_NS` unsigned. When the agent writes between the classifier's clock read
and its map load (a wide window under QEMU TCG), the subtraction wraps, the heartbeat counts as stale, the packet is
not slotted and the priority FIFO sends it ahead of its slot. The qdisc's dequeue had the same wrap (one packet then
left unpaced). Fix: `mira_hb_stale()` in `rp/pfc/flow.h` treats a heartbeat at or ahead of now as fresh; both call
sites use it; unit test `rp/dcqcn/test/test_hb.c`. A debug `bpf_printk` in the classifier saw the heartbeat ahead of
the clock twice in 13 amd64 runs.

**Residual (known issue, D63).** With the fix, 1 of 13 amd64 runs still failed (and the `smoke-all` gate at `8278662` logged
the WARN once more: 2 of 16 amd64 runs) (`out_of_seq_request` h2 +5,
`duplicate_request` h2 +5, `completer_retry_err` h1 +1), so another, rarer reorder remains; it was not captured. It is
not an ACK timeout (rp-it runs perftest with `-u 16`, 268 ms, against about 59 ms of slot queueing at R_min, and a
timeout alone gives no `out_of_seq_request`). On x86_64 the rp-it retry check is a WARN; aarch64 keeps it a FAIL.
Next step (parking lot): capture a failing run at the fixed tree (`caprun.sh`/`psn.py`, kept with the debug logs).

Dead ends: (1) release only an idle QP (2 of 5 runs still failed, reverted). (2) the 200 ms heartbeat gap log (it
looks for an old heartbeat, not one ahead of the clock).
