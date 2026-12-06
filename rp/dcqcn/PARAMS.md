<!-- SPDX-License-Identifier: GPL-2.0 -->
# DCQCN parameters: values and sources

Paper = Zhu et al., "Congestion Control for Large-Scale RDMA Deployments", SIGCOMM 2015 (read from the PDF,
`conferences.sigcomm.org/sigcomm/2015/pdf/papers/p523.pdf`, section 3.2 algorithm text, section 5 "Parameter
settings" and Figure 14 "DCQCN parameters used in our datacenters"). The paper's testbed and deployment are 40G.
"chosen" = our value where the paper gives none or where we extrapolate to 400G. The code holds the real 400G values in
`dcqcn_params_real()` and scales them in `dcqcn_params_scale()` (spec section 3).

| Parameter | Paper (40G) | Real 400G value in code | Source / status |
|---|---|---|---|
| g | 1/256 (Fig. 14) | `g_shift = 8` | paper |
| alpha init | 1 (section 3.2, flows start at line rate) | `DCQCN_ONE` | paper |
| alpha update period (paper "K") | 55 us (section 3.2: "Our implementation uses K = 55us"; section 5: alpha interval 55 us) | 55 us | paper |
| rate-increase timer T | 55 us (Fig. 14; section 5: "minimum timer value 55 us") | 55 us | paper |
| NP CNP interval N | 50 us (section 3.1/5: "use N = 50us", hardware limit) | 50 us | paper |
| byte counter B | 10 MB (Fig. 14) | 100 MB | paper at 40G; x10 for 400G **chosen** |
| F (fast recovery stages) | 5 (section 3.2) | 5 | paper |
| R_AI | 40 Mb/s (Table 2 / section 5 model "fixed at 40 Mbps") = 0.1% of 40G | 0.5% of line = 2 Gb/s | **chosen** (sim tuning): 5x the paper fraction, see docs/findings/p4-dcqcn-tuning.md |
| R_HAI | not given in the paper (hyper increase is "as in QCN", only the state machine in Fig. 7) | 1% of line (2 x R_AI), scaled by stage excess `min(T,BC)-F` | **chosen** |
| R_min | not given | 0.1% of line, raised to the spec section 3 floor in the sim | **chosen** |
| rate-cut hold-off | none (every CNP cuts) | `reduce_gap_ns = 0` (off) | paper; spec's optional `rate_reduce_period` kept as an option |
| Switch Kmin | 5 KB (Fig. 14; section 5 "set Kmin = 5KB") | 50 KB (x10 for 400G) | paper at 40G; extrapolation **chosen** (switch side: spec section 3 floors) |
| Switch Kmax | 200 KB (Fig. 14) | 2 MB (x10) | paper at 40G; extrapolation **chosen** |
| Switch Pmax | 1% (Fig. 14) | 1% | paper |

Rate decrease (section 3.2): `Rt = Rc; Rc = Rc (1 - alpha/2); alpha = (1-g) alpha + g`. Alpha decay without CNPs:
`alpha = (1-g) alpha` each alpha period. Increase (Fig. 7): fast recovery while `max(T,BC) < F`, hyper increase when
`min(T,BC) > F`, else additive; fast recovery and additive both end with `Rc = (Rt + Rc)/2`.

## Differences from docs/specs/p4-dcqcn.md

- Values: R_AI is 0.5% of line, 5x the paper's 0.1% (40 Mb/s at 40G) and the spec table: chosen by the P4 tuning sweep
  (docs/findings/p4-dcqcn-tuning.md), because the sim's queue noise adds marks beyond the congestion signal and the
  paper fraction left the 3:1 incast at 84-87% of the PFC-only throughput (88% with 0.5%). Everything else matches.
- alpha is Q20, not Q10: with g = 1/256 and a right-shift update, Q10 decay stops at alpha = 255/1024 = 0.25 (a floor that
  would halve every cut), Q20 stops at 2^-12.
- Fast recovery is exactly F events after a cut (stage counters are incremented after each increase event).
- The optional cut hold-off (`reduce_gap_ns`, spec's `rate_reduce_period`) is off by default: the NP already limits CNPs to one per K per QP, so a second limit would only delay the reaction.
- Modelled: the alpha timer runs on a fixed period grid, so alpha starts decaying 1-2 periods after the last CNP, where the paper's text restarts the timer on each CNP.
- `dcqcn_on_cnp` first settles expired timers (`dcqcn_on_tick`); at most 64 missed periods per timer are replayed, the rest are skipped.
- `dcqcn_params_scale` refuses invalid input (returns -1) instead of clamping; `dcqcn_params_valid` is the single validity check.
- The Rc update rounds up, so fast recovery reaches Rt instead of stalling 1 kb/s below it.

## Scaling and floors in code

- Sim parameters: rates keep their fraction of line; timers and N x S; `B_sim = B_real x (sim/real) x S` (spec section 3).
- R_min floor: `2 x 64 x (MTU + 58) x 8 / T_ack` (`dcqcn_rmin_floor_kbps`; 1500 B, 268 ms gives 5.95 Mb/s).
  Modelled, not real: on the amd64 (QEMU) lab VM the floor also allows for ACK stalls (D58): the larger of the above and
  `64 x (MTU + 58) x 8 / (T_ack - T_stall)` (`dcqcn_rmin_floor_stall_kbps`), with `MIRA_DCQCN_STALL_MS` set by `mira`
  (arm64 0, amd64 185 ms: 9.6 Mb/s). Real NICs do not stall like this.

## Modelled, not real (host agent)

- **Byte counter timing:** the byte counter B counts bytes at tcx egress (when rxe hands the packet to the host stack),
  not at dequeue from the rate-limiting qdisc. While a paced flow's FIFO is non-empty the counter therefore runs ahead
  of what has left the port, so byte-counter increase stages come slightly early at low rates. A NIC counts at the wire.
- **Parameter scope:** the CNP path does not know the data flow's priority, so all flows use the lowest RP-enabled
  priority's parameter set (NP's interval K likewise, one global slot in BPF).
