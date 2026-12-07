# P6 QA R2: labs M6–M10, goldens g5 and g6

Read-only review (Opus, `qa-reviewer`), 2026-12-07, branch `p6-curriculum` at `4518e54` plus the M7 and M10 worktrees.
No P0; one P1. Patterns: ratio checks that pass when the second file is missing, checks that also pass in the baseline
(the P4 Q02 lesson), one false README claim, two thin statistical bands. Status column: filled in by the fix pass.

| ID | Sev | Where | Issue | Fix |
|---|---|---|---|---|
| Q01 | P1 | M10 t3-balance | min/max ≥ 0.25 on 16 QPs: P(fail) ≈ 2.1% per run per arch | 32 QPs (P ≈ 5e-4) or threshold 0.12 |
| Q02 | P2 | M8 t2-roce-collapse, t3-loss-hurts | a missing `roce_1.txt` / `pfc_loss.txt` prints 0 and passes `< 50` | missing file → 100; bw 0 counts as collapse only with a completion/retry error in the file |
| Q03 | P2 | M6 README t5, t5-pause | "non-blocking baseline" is false on arm64 (one flow reaches line rate), so t5a already pauses and t5-pause passes in the baseline | reword; t5-pause relative: XOFF/s t5b ≥ 2× t5a |
| Q04 | P2 | M9 t3-log-sm1/sm2, `mira-sm engine` | `standby` is accepted: t3-log-sm2 passes before any work; ftree on both SMs is never checked | per-SM config check `routing_engine ftree`; engine = ftree for the master only |
| Q05 | P2 | M7 t2-pfc | XOFF > 0 also holds in the baseline; `t2_base_pfc.json` unused | XOFF (per s or per byte) over ≥ 1.5× base |
| Q06 | P2 | M7 t4-p99 ≤ 110%, t4-p50 ≤ 120% | ±10% on a p99 on QEMU flakes; "not worse" checks pass on noise without the fix | widen (p99 ≤ 150%, p50 ≤ 130%) or informational; add a ROCE_LOSSLESS config check |
| Q07 | P2 | M10 solution | fixed `sleep 6/10` before `*_w0` instead of waiting for the port to move (amd64 QP setup up to 20 s) | reuse M6's wait loop |
| Q08 | P3 | M6 t5-throughput 30–70% | HoL on the busier uplink centres the ratio below 50% (27/5 split ≈ 29.6% fails) | 25–65% or per-uplink vs its own speed; explain HoL |
| Q09 | P3 | M8 + g6 `nstat -az` | absolute counters; the `nstat -n` reset does nothing; values are cumulative | `nstat -z` deltas; re-record g6 references |
| Q10 | P3 | g6 | an empty 1% RoCE file passes two criteria | as Q02 |
| Q11 | P3 | g6 references | x86 reference says 2×, script prints 1.5×; aarch64 edited by hand | re-run both arches at HEAD |
| Q12 | P3 | golden README | reference list omits g5, lists g6 twice; stale g1–g3 note | fix the list |
| Q13 | P3 | M10 t2-fair | passes before the fix (PFC alone is fair on one bottleneck) | mark as a guard or drop |
| Q14 | P3 | M6 t1-ecmp-leaf1, t1-ping, t2-spine | pass pre-fix / measure something else than the desc | mark as guards or add a spine counter check |
| Q15 | P3 | M6 t4-seeds | only leaf1's seed is checked | per-node seed checks or say leaf1 must change |
| Q16 | P3 | M6, M10 checks | checks run `mira-cli config save`, overwriting a learner's in-place edit of `/etc/mira/config_db.json` | read the running config without saving |
| Q17 | P3 | M9 t5-down-path | any trace avoiding spine1 passes (7→14 already does) | also require the trace ends at host7 |
| Q18 | P3 | M9 t4-sm*-conf | exact text `^TenantA=0x8001` rejects valid syntax | `grep -Eq '=\s*0x8001\b'` |
| Q19 | P3 | M9 t1 check, solution | diag piped into `head` (README forbids it; ibsim slot leak) | write to a file first |
| Q20 | P3 | `mira-sm engine` | stale log lines pass when a restarted OpenSM failed | require `pgrep -x opensm` or scan since the last start |
| Q21 | P3 | M7 t2-slowed | reads the live port speed; restoring it after t2 fails the check | save the speed with t2_over |
| Q22 | P3 | M8 README real vs modelled | lists the mira-switch PFC/queues as real | move to modelled |
| Q23 | P3 | M6 clab header, README | "No PFC" comment is wrong; "real fabrics do exactly this" too strong | fix both |
| Q24 | P3 | spec §5 | netem is on host egress, not the switch-side veth (AF_XDP bypasses qdiscs) | note in the spec |

Checked without issue: check engine semantics, missing files failing in most checks, M6 snapshot timing, M6 t3/t4
statistics (≈ 5e-4; polarisation deterministic), M8 margins (RoCE keeps 4–25% vs < 50%, iWARP 62–100% vs > 25%,
growth 2.65–3.9× vs ≥ 1.5×), M9 determinism and `telemetry: false`, g5/g6 cleanup and relative criteria, docs pages
(README includes), hints, solution.md consistency for M6/M8/M9, safety.

Not covered: M7 README/solution/traffic-it, M10 README/solution/clab, `g5-ecmp.clab.yml`, annotations.
