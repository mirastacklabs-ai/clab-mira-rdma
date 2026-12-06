# P4 QA R3: M5 / g2 / g3 / rp-it criteria (2026-12-06, at 8f93f1d)

Read-only review. No P0. **P1 must be fixed before merge.** Status column: open unless marked.

| ID | Sev | File:line | Issue | Fix |
|---|---|---|---|---|
| Q01 (fixed, untested on a VM) | P1 | validation/golden/g3-incast-ecn.sh:32-33,50,105 | D57 throughput divides bytes by the nominal `WIN`; T0/T1 are ~15 `docker exec` calls apart beyond `sleep WIN`, so the real window is longer (arm64 phase A shows 104% of line). On amd64 (slow exec) B can pass 85% at ~60% real utilisation. Also g3 at HEAD fails D57 on arm64 (79%, 84%). | Timestamp both snapshots on the switch (`/proc/uptime`) in the same exec as the byte read; bytes/elapsed vs configured rate. Re-record g3 refs. |
| Q02 (fixed: new t3-xoff-less; untested on a VM) | P2 | labs/m5-ecn-dcqcn/lab.yaml:234-263, solution.md:56 | On one bottleneck PFC alone is already fair (g3 A Jain 1.000), so t3-jain/t3-share don't show DCQCN does anything; solution.md overclaims "cuts make rates converge". | Add t3 check: XOFF in t3 window ≤ 50% of t1 window (t3_pfc.json is saved, unused). Reword: fairness with few pauses. |
| Q03 (fixed: XOFF per second inside the windows; untested on a VM) | P2 | lab.yaml:180-185, 311-316 | t2-xoff-less / t4-xoff use XOFF totals since `clear counters`, including variable client-start waits (up to 90 s). | Save PFC counters with the w0/w1 snapshots; compare per window. |
| {q} (fixed, untested on a VM) | P2 | g2-dcqcn-fairness.sh:45 | `sr=$?` keeps only sw3's `setup_switch` status; sw1/sw2 pool reload failures pass the D58 setup check. | `setup_switch ... \|\| sr=1` per switch. |
| {q} (fixed, untested on a VM) | P2 | g2-dcqcn-fairness.sh:67 | Lossless check only reads sw3 Ethernet4 q3 drops; sw1/sw2 hops unchecked. | Sum q3 drops over every egress port on the path. |
| {q} (fixed, untested on a VM) | P2 | validation/p4-dcqcn/rp-it.clab.yml:12,19; rp-it.sh:39-40 | `MIRA_DCQCN_TIME_SCALE` / `MIRA_DCQCN_STALL_MS` not passed to hosts: amd64 rp-it runs S=4, no stall floor. | Pass both with per-arch defaults as lib-dcqcn.sh:12-14. |
| Q07 (docs fixed; M5 amd64 rerun with STALL=185 still due) | P2 | labs/m5-ecn-dcqcn/README.md:56,182,206; plan D58 | "Fair share 2.8× the floor", "R_min ≈ 6 Mb/s": with the D58 stall floor (9.6 Mb/s) it is 1.7× on amd64; a flow at the floor gets 57% of share, failing ±20%. | Fix numbers (README, D58); verify M5 3× on amd64 with STALL=185. |
| Q08 (fixed: deltas vs t2_cnt.json; offline-tested) | P3 | lab.yaml:192-219 | mira-dcqcn counters cumulative over t2+t3; t2 dilutes a t3 escape up to ~2× the 5% threshold. | Snapshot at t3 start; compare deltas. |
| Q09 (closed: no change needed; `cnp_rx` is bumped only on the `TC_ACT_SHOT` path, so it is the dropped-CNP counter; comment in rp-it) | P3 | rp-it.sh:141,169-171 | "CNPs consumed before rxe" inferred (cnp_rx>0, RTS, no rxe errors); passes even if BPF lets CNPs through. | BPF counter for dropped CNPs, or rxe rcvd_pkts vs eth1 UDP/4791 minus cnp_rx. |
| {q} (fixed, untested on a VM) | P3 | g3:29, lib-dcqcn.sh:70; g2:66 | Failed/empty XOFF read counts as 0, so `B_xoff*4 <= A_xoff` passes vacuously. | Require numeric reads; else FAIL. |
| Q11 (fixed: docs; t4-kmax now ≤ 80% of P/2; untested on a VM) | P3 | README.md:147, solution.md:43,73-74; lab.yaml:293-305 | Docs say XOFF depth 8 KB on amd64 but D58 pool gives ~42 KB; "queue stays Kmin..Kmax" contradicted by g3 B HWM 305 KB; t4-kmax uses P/2 not the measured depth (spec §6), so Kmax 36-41 KB passes. | Fix numbers/wording; compare Kmax with measured t1 depth or 0.8·P/2. |
| Q12 (fixed; untested on a VM) | P3 | rp-it.sh:44,75/86/104 | `destroy` lacks the label-based `docker rm` fallback; early exits skip the leftover check. | Reuse lib-dcqcn `destroy`; leftover check in the trap. |

Checked, no issue: counter parsing vs compact JSON; rxe stats scoped to the host's own device; smoke-all has no
`$(MAKE)`; D56 implemented as written (no margin on "B beats A", noise can decide it); every M5 check fails safely
before the solution (999), so the verify gate holds.
