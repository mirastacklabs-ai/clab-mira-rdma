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
