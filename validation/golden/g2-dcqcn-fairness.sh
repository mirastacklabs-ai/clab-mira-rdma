#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Golden scenario 2 (plan section 9, P4 spec section 7): DCQCN repairs the parking-lot unfairness of g1.
# Same lab as g1 (h1, h2, h3 send RoCE to h4 through sw1 - sw2 - sw3, bottleneck sw3 Ethernet4), PFC on, in two phases:
#   A: PFC only (the g1 configuration): lossless but unfair (h3 gets about 1/2).
#   B: the derived ROCE_LOSSLESS ECN profile on every switch queue 3, NP on h4, RP on h1..h3 (priority 3).
# Criteria (D56: B must beat A in the same script; ratios only, same on both arches), over one common window:
#   all flows progress in B; 0 queue 3 drops and 0 PG headroom overflow in both phases; every sender received CNPs, cut its
#   rate and is rate-limited by the RP (rp_unslotted <= 5% of ect_set); B's Jain > A's; B's h3 / max(h1,h2) < A's;
#   sw3 PFC XOFF frames in the window in B <= 50% of A. The D53 values (Jain >= 0.95, +-20%) are printed as information.
#   D58: on amd64 both phases use the arm64-size ingress lossless pool (POOL, 83886 B).
# Needs a lab VM (kernel >= 7.1). Env: MIRA_ARCH (aarch64|x86_64), DOCKER, MIRA_PORT_SPEED,
#      POOL (ingress lossless pool bytes, both phases; default 83886 on x86_64, none on aarch64), BOTTLE (Mb/s of sw3 Ethernet4; default none on aarch64, SPEED/4 on x86_64, where QEMU senders offer only ~96 Mb/s;
#      BOTTLE= disables), MIRA_DCQCN_TIME_SCALE (S; default 4 aarch64, 32 x86_64),
#      SETTLE (s from the last flow start to the window, default 12), WIN (window, default 10), SECS (upper bound of a
#      client run, default 70), MIRA_HOST_IMAGE, MIRA_SWITCH_IMAGE (default :dev), CLAB_IMAGE.
# Prints the measured values and PASS/FAIL. Exit 0 = PASS. Tears the lab down on exit.
# shellcheck disable=SC1091,SC2034,SC2329 # lib-dcqcn.sh is sourced; hooks are called by run_phase; eval-set results
set -uo pipefail

NAME=g2 TOPO=g1-parking-lot.clab.yml NAME_VAR=G1_NAME
SECS="${SECS:-70}"; WIN="${WIN:-10}"; SETTLE="${SETTLE:-12}"
source "$(dirname "${BASH_SOURCE[0]}")/lib-dcqcn.sh"
RECV=h4 RECV_IP=10.0.4.1
SENDERS=("h1 10.0.1.1 18515 sw1 Ethernet0" "h2 10.0.2.1 18516 sw2 Ethernet0" "h3 10.0.3.1 18517 sw3 Ethernet0")
SW3_BN=Ethernet4

hook_clear() { for s in sw1 sw2 sw3; do nd "$s" mira-cli clear counters >/dev/null; nd "$s" mira-cli clear watermarks >/dev/null; done; }
hook_begin() { cpu_snap c0; X0=$(xoff_sum sw3); }
hook_end() { cpu_snap c1; for h in h1 h2 h3; do nd "$h" mira-dcqcn show flows >"$OUT/flows.$h" 2>&1; done; X1=$(xoff_sum sw3); }

echo "=== g2 DCQCN fairness: $ARCH via '$DOCKER', port speed ${SPEED} Mb/s${BOTTLE:+, bottleneck sw3 $SW3_BN ${BOTTLE} Mb/s}, S=$MIRA_DCQCN_TIME_SCALE, lab $LAB ==="
destroy
if ! clab deploy >"$OUT/deploy" 2>&1; then
  tail -20 "$OUT/deploy"; echo "FAIL  deploy"; exit 1
fi
wait_ready sw1 sw2 sw3 -- h1 h2 h3; ready=$?
check "lab ready (swd up on sw1..sw3, h1..h3 reach h4)" "$ready" "after ${READY_AFTER}s"
((ready == 0)) || exit 1
agents_ready h1 h2 h3 h4; ag=$?
check "DCQCN agent (mira-rpd) answers on h1..h4" "$ag" "S=$MIRA_DCQCN_TIME_SCALE"
((ag == 0)) || exit 1

# D58: same pool in both phases (stated here and in the README); BOTTLE shapes sw3 toward h4
sr=0
setup_switch sw1 Ethernet0 "" "$POOL" || sr=1; setup_switch sw2 Ethernet0 "" "$POOL" || sr=1; setup_switch sw3 "$SW3_BN" "$BOTTLE" "$POOL" || sr=1
check "switch setup: bottleneck ${BOTTLE:-unchanged} Mb/s, ingress lossless pool ${POOL:-default} B on sw1..sw3 (both phases)" "$sr" "D58"
for p in Ethernet0 Ethernet4; do nd sw1 mira-cli config interface pfc priority $p 3 on >/dev/null; done
for sw in sw2 sw3; do
  for p in Ethernet0 Ethernet4 Ethernet8; do nd "$sw" mira-cli config interface pfc priority $p 3 on >/dev/null; done
done
dcb_setup h1 h2 h3 h4

A_b=0 A_jfi=0 A_ratio=0 A_dev=999 A_sh=0 A_min=0 A_xoff=0 A_drops=1 A_ovf=1
B_b=0 B_jfi=0 B_ratio=0 B_dev=999 B_sh=0 B_min=0 B_xoff=0 B_drops=1 B_ovf=1
# result of one phase: fills <tag>_* globals
measure() { # measure <tag>
  local t=$1 b1 b2 b3 sum
  b1=$(mbs "${WB[0]}"); b2=$(mbs "${WB[1]}"); b3=$(mbs "${WB[2]}")
  sum=$(awk -v a="$b1" -v b="$b2" -v c="$b3" 'BEGIN{printf "%.2f", a+b+c}')
  eval "${t}_b=\"$b1 $b2 $b3\""
  eval "${t}_jfi=$(jain "$b1" "$b2" "$b3")"
  eval "${t}_ratio=$(awk -v a="$b1" -v b="$b2" -v c="$b3" 'BEGIN{ m = (a > b) ? a : b; if (m > 0) printf "%.2f", c / m; else print 0 }')"
  eval "${t}_dev=$(awk -v a="$b1" -v b="$b2" -v c="$b3" -v s="$sum" 'BEGIN{ f = s / 3; m = 0; split(a " " b " " c, v, " "); for (i = 1; i <= 3; i++) { d = (v[i] - f) / f; if (d < 0) d = -d; if (d > m) m = d } if (s > 0) printf "%.1f", 100 * m; else print 999 }')"
  eval "${t}_sh=\"$(awk -v a="$b1" -v b="$b2" -v c="$b3" -v s="$sum" 'BEGIN{ if (s > 0) printf "h1=%.1f%% h2=%.1f%% h3=%.1f%%", 100*a/s, 100*b/s, 100*c/s; else print "none" }')\""
  eval "${t}_min=$(awk -v a="$b1" -v b="$b2" -v c="$b3" -v s="$sum" 'BEGIN{ m = a; if (b < m) m = b; if (c < m) m = c; if (s > 0) printf "%.1f", 100 * m / s; else print 0 }')"
  eval "${t}_xoff=$((X1 - X0))"
  eval "${t}_drops=$(( $(qdrops sw1 Ethernet4) + $(qdrops sw2 Ethernet4) + $(qdrops sw3 "$SW3_BN") ))" # every queue-3 hop toward h4 (R3 Q05)
  eval "${t}_ovf=$(( $(overflow_sum sw1) + $(overflow_sum sw2) + $(overflow_sum sw3) ))"
  echo "[$t] window ${WIN}s ingress bytes: h1=${WB[0]} h2=${WB[1]} h3=${WB[2]}"
  echo "[$t] measured: h1(3 hops)=$b1 h2(2 hops)=$b2 h3(1 hop)=$b3 MB/s (ingress counters, common window)"
  echo "[$t] shares: $(eval echo "\$${t}_sh") (fair 33.3%), Jain $(eval echo "\$${t}_jfi"), max deviation from fair $(eval echo "\$${t}_dev")%, h3 / max(h1,h2) = $(eval echo "\$${t}_ratio")"
  echo "[$t] switch: queue 3 drops on the h4 path (sw1/sw2 Ethernet4, sw3 $SW3_BN)=$(eval echo "\$${t}_drops") headroom_overflow(all)=$(eval echo "\$${t}_ovf") sw3 pfc_tx_xoff in window=$((X1 - X0)) queue 0 drops sw1/sw2/sw3=$(q0d sw1)/$(q0d sw2)/$(q0d sw3)"
  for s in sw1 sw2 sw3; do echo "[$t] headroom $s (pg 3 peak/overflow per port): $(headroom_ports $s)"; done
}

echo "--- phase A: PFC only (g1 configuration) ---"
run_phase A; A_up=$PHASE_UP
check "A: all three flows are sending (each ingress moved > 50 KB in 1 s)" "$A_up" "started one at a time"
measure A; cpu_report A

echo "--- phase B: ROCE_LOSSLESS ECN on every switch queue 3, NP on h4, RP on h1..h3 ---"
wred=0
for sp in "sw1 Ethernet0" "sw1 Ethernet4" "sw2 Ethernet0" "sw2 Ethernet4" "sw2 Ethernet8" "sw3 Ethernet0" "sw3 Ethernet4" "sw3 Ethernet8"; do
  read -r sw p <<<"$sp"
  nd "$sw" mira-cli config queue "$p|3" --wred-profile ROCE_LOSSLESS >/dev/null 2>&1 || wred=1
done
check "B: ROCE_LOSSLESS applied to queue 3 of all 8 switch ports" "$wred" "mira-cli config queue <port>|3 --wred-profile ROCE_LOSSLESS"
nd sw3 mira-cli show wred 2>&1 | head -8
dcqcn_on h4 h1 h2 h3; on=$?
check "B: NP enabled on h4, RP on h1..h3 (priority 3)" "$on" "mira-dcqcn np|rp enable 3"
((on == 0)) || exit 1
run_phase B; B_up=$PHASE_UP
check "B: all three flows are sending (each ingress moved > 50 KB in 1 s)" "$B_up" "started one at a time"
measure B; cpu_report B
cnp_sent=$(hc h4 cnp_sent); marks=$(( $(qmarks sw1 Ethernet4) + $(qmarks sw2 Ethernet4) + $(qmarks sw3 "$SW3_BN") ))
echo "[B] DCQCN: h4 cnp_sent=$cnp_sent cnp_suppressed=$(hc h4 cnp_suppressed) np_unmapped=$(hc h4 np_unmapped); switch ecn_marked(sw1+sw2+sw3 egress)=$marks"
cr_ok=0
for h in h1 h2 h3; do
  rx=$(hc "$h" cnp_rx); cuts=$(hc "$h" rate_cuts)
  echo "[B] $h: cnp_rx=$rx rate_cuts=$cuts ect_set=$(hc "$h" ect_set) rp_slots_full=$(hc "$h" rp_slots_full) rp_unslotted=$(hc "$h" rp_unslotted) rp_rekeyed=$(hc "$h" rp_rekeyed)"
  ((rx > 0 && cuts > 0)) || cr_ok=1
  head -6 "$OUT/flows.$h"
done
rp_check h1 h2 h3; rp_bad=$?
dcqcn_off h1 h2 h3 h4

echo "--- criteria (D56: DCQCN must beat PFC-only in the same script; D53 values are information) ---"
echo "info: A (g1 config) ratio=$A_ratio jfi=$A_jfi; B ratio=$B_ratio jfi=$B_jfi max deviation ${B_dev}% (D53 single-bottleneck targets: Jain >= 0.95, +-20%; g2 is multi-hop)"
check "all flows progress in B (each above 5% of the sum)" "$(ok_awk "$B_min > 5")" "min share ${B_min}%"
check "lossless in both phases: 0 queue 3 drops at the bottleneck and 0 PG headroom overflow" \
  "$(rc "${A_drops:-1}" -eq 0 -a "${A_ovf:-1}" -eq 0 -a "${B_drops:-1}" -eq 0 -a "${B_ovf:-1}" -eq 0)" \
  "A drops=$A_drops ovf=$A_ovf, B drops=$B_drops ovf=$B_ovf"
check "CNPs: h4 sent CNPs; h1, h2 and h3 each received CNPs and cut their rate" "$((cr_ok + $(rc "$cnp_sent" -gt 0)))" "cnp_sent=$cnp_sent"
check "RP enforced on all senders (rp_unslotted <= 5% of ect_set)" "$rp_bad" "see [B] lines"
check "B: Jain index above A's" "$(ok_awk "$B_jfi > $A_jfi")" "A=$A_jfi B=$B_jfi"
check "B: h3 / max(h1,h2) below A's" "$(ok_awk "$B_ratio < $A_ratio")" "A=$A_ratio B=$B_ratio"
check "PFC was active in A (sw3 sent XOFF)" "$(rc "${A_xoff:-0}" -gt 0)" "A xoff=$A_xoff"
check "B: sw3 PFC XOFF frames <= 50% of A (ECN acts before PFC)" "$(ok_awk "$B_xoff * 2 <= $A_xoff")" "A=$A_xoff B=$B_xoff"

echo
if ((FAILS == 0)); then echo "g2-dcqcn-fairness ($ARCH): PASS"; else echo "g2-dcqcn-fairness ($ARCH): FAIL ($FAILS failed checks)"; fi
destroy
left=$(dk ps -a --filter "label=containerlab=$LAB" -q | wc -l | tr -d ' ')
[[ "$left" == 0 ]] || { echo "WARN: $left containers left for $LAB"; FAILS=$((FAILS + 1)); }
numeric_check
exit $((FAILS > 0))
