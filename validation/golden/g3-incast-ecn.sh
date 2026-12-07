#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Golden scenario 3 (plan section 9, P4 spec section 7, D54): 3:1 incast with and without ECN/DCQCN, PFC on.
# h1, h2, h3 send RoCE to h4 through one leaf (leaf1); the bottleneck is leaf1 Ethernet12 (toward h4). Two phases:
#   A: PFC only.
#   B: the derived ROCE_LOSSLESS ECN profile on leaf1 queue 3 (all ports), NP on h4, RP on h1..h3 (priority 3).
# Criteria (ratios only, same on both arches), over one common window per phase after a settle time:
#   0 queue 3 drops and 0 PG headroom overflow in both phases; B's PFC pause of the senders <= 25% of A's; B's bottleneck
#   throughput >= 75% of phase A's in the same run, both over switch-measured time (D59, replaces D57). Also: PFC active in A;
#   CNPs generated and received in B. Queue 3 high-water marks and Jain are information (D62).
# Pause measure: PFC XOFF frames leaf1 sent on the three sender-facing ports (priority 3) in the window. The switch only
#   accumulates pause time for ITS egress being paused (never the case here), so the XOFF frame count, which grows with the
#   time and the number of pause cycles of the senders, stands in for the pause duration. The run prints both.
# Needs a lab VM (kernel >= 7.1). Env: MIRA_ARCH (aarch64|x86_64), DOCKER, MIRA_PORT_SPEED,
#      POOL (ingress lossless pool bytes, both phases, D58; default 83886 on x86_64, none on aarch64), BOTTLE (Mb/s of leaf1 Ethernet12; default none on aarch64, SPEED/4 on x86_64, where QEMU senders offer only ~96 Mb/s;
#      BOTTLE= disables), MIRA_DCQCN_TIME_SCALE (S; default 4 aarch64, 32 x86_64), SETTLE (default 12 s), WIN (window,
#      default 10 s), SECS (upper bound of a client run, default 70), MIRA_HOST_IMAGE, MIRA_SWITCH_IMAGE (default :dev), CLAB_IMAGE.
# Prints the measured values and PASS/FAIL. Exit 0 = PASS. Tears the lab down on exit.
# shellcheck disable=SC1091,SC2034,SC2329 # lib-dcqcn.sh is sourced; hooks are called by run_phase; eval-set results
set -uo pipefail

NAME=g3 TOPO=g3-incast.clab.yml NAME_VAR=G3_NAME
SECS="${SECS:-70}"; WIN="${WIN:-10}"; SETTLE="${SETTLE:-12}"
source "$(dirname "${BASH_SOURCE[0]}")/lib-dcqcn.sh"
RECV=h4 RECV_IP=10.0.4.1
SENDERS=("h1 10.0.1.1 18515 leaf1 Ethernet0" "h2 10.0.2.1 18516 leaf1 Ethernet4" "h3 10.0.3.1 18517 leaf1 Ethernet8")
BN=Ethernet12
SPORTS="Ethernet0 Ethernet4 Ethernet8"

xoff_senders() { local p t=0 v; for p in $SPORTS; do v=$(xoff_port leaf1 "$p"); t=$((t + v)); done; echo "$t"; }
pausedur() { nd leaf1 sh -c "mira-cli show pfc counters --json | jq -r '[.ports[].priorities[] | select(.priority == 3) | .pause_duration_us] | add // 0'"; }
hook_clear() { nd leaf1 mira-cli clear counters >/dev/null; nd leaf1 mira-cli clear watermarks >/dev/null; }
# txbt: leaf1 $BN tx bytes and the switch's uptime from ONE exec, so throughput uses the real elapsed time (R3 Q01)
txbt() { nd leaf1 sh -c "b=\$(mira-cli show interfaces counters --json | jq -r '[.ports[] | select(.port == \"$BN\")][0].tx_bytes'); echo \"\$b \$(cut -d' ' -f1 /proc/uptime)\""; }
hook_begin() { cpu_snap c0; X0=$(xoff_senders); read -r T0 U0 < <(txbt); D0=$(pausedur); nd leaf1 mira-cli clear watermarks >/dev/null; }
hook_end() { cpu_snap c1; for h in h1 h2 h3; do nd "$h" mira-dcqcn show flows >"$OUT/flows.$h" 2>&1; done; X1=$(xoff_senders); read -r T1 U1 < <(txbt); D1=$(pausedur); WM=$(qwm leaf1 "$BN"); }

echo "=== g3 incast with/without ECN: $ARCH via '$DOCKER', port speed ${SPEED} Mb/s${BOTTLE:+, bottleneck leaf1 $BN ${BOTTLE} Mb/s}, S=$MIRA_DCQCN_TIME_SCALE, lab $LAB ==="
destroy
if ! clab deploy >"$OUT/deploy" 2>&1; then
  tail -20 "$OUT/deploy"; echo "FAIL  deploy"; exit 1
fi
wait_ready leaf1 -- h1 h2 h3; ready=$?
check "lab ready (swd up on leaf1, h1..h3 reach h4)" "$ready" "after ${READY_AFTER}s"
((ready == 0)) || exit 1
agents_ready h1 h2 h3 h4; ag=$?
check "DCQCN agent (mira-rpd) answers on h1..h4" "$ag" "S=$MIRA_DCQCN_TIME_SCALE"
((ag == 0)) || exit 1

# D58: same pool in both phases; BOTTLE shapes leaf1 toward h4
setup_switch leaf1 "$BN" "$BOTTLE" "$POOL"; sr=$?
check "switch setup: bottleneck ${BOTTLE:-unchanged} Mb/s, ingress lossless pool ${POOL:-default} B (both phases)" "$sr" "D58"
CFG=$(awk -v s="${BOTTLE:-$SPEED}" -v w="$WIN" 'BEGIN{printf "%.0f", s * 1e6 / 8 * w}') # bytes the bottleneck can send in one window (information)
for p in $SPORTS $BN; do nd leaf1 mira-cli config interface pfc priority "$p" 3 on >/dev/null; done
dcb_setup h1 h2 h3 h4

A_tp=0 A_xoff=0 A_wm=0 A_drops=1 A_ovf=1 A_jfi=0 B_tp=0 B_xoff=0 B_wm=0 B_drops=1 B_ovf=1 B_jfi=0
measure() { # measure <tag>
  local t=$1 b1 b2 b3
  b1=$(mbs "${WB[0]}"); b2=$(mbs "${WB[1]}"); b3=$(mbs "${WB[2]}")
  # bytes the port sent, normalised to WIN by the switch-measured elapsed time (docker exec latency stretches the window)
  eval "${t}_el=$(awk -v a="$U0" -v b="$U1" 'BEGIN{printf "%.2f", b - a}')"
  eval "${t}_tp=$(awk -v d="$((T1 - T0))" -v e="$(eval echo "\$${t}_el")" -v w="$WIN" 'BEGIN{ if (e > 0) printf "%.0f", d * w / e; else print 0 }')"
  eval "${t}_xoff=$((X1 - X0))"
  eval "${t}_wm=$WM"
  eval "${t}_drops=$(qdrops leaf1 "$BN")"
  eval "${t}_ovf=$(overflow_sum leaf1)"
  eval "${t}_jfi=$(jain "$b1" "$b2" "$b3")"
  echo "[$t] window ${WIN}s ingress bytes: h1=${WB[0]} h2=${WB[1]} h3=${WB[2]}; measured $b1 $b2 $b3 MB/s, Jain $(eval echo "\$${t}_jfi") (information)"
  echo "[$t] leaf1 $BN: tx bytes in window=$((T1 - T0)) over $(eval echo "\$${t}_el") s switch time (normalised to ${WIN} s: $(eval echo "\$${t}_tp") B, $(mbs "$(eval echo "\$${t}_tp")") MB/s), queue 3 high-water mark in window=${WM} B (persistent peak $(qpeak leaf1 "$BN") B)"
  echo "[$t] leaf1: queue 3 drops=$(eval echo "\$${t}_drops") headroom_overflow=$(eval echo "\$${t}_ovf") sender-port pfc_tx_xoff in window=$((X1 - X0)) pause_duration_us in window (switch egress, information)=$((D1 - D0)) queue 0 drops=$(q0d leaf1)"
  echo "[$t] headroom (pg 3 peak/overflow per port): $(headroom_ports leaf1)"
}

echo "--- phase A: PFC only ---"
run_phase A; A_up=$PHASE_UP
check "A: all three flows are sending (each ingress moved > 50 KB in 1 s)" "$A_up" "started one at a time"
measure A; cpu_report A

echo "--- phase B: ROCE_LOSSLESS ECN on leaf1 queue 3, NP on h4, RP on h1..h3 ---"
wred=0
for p in $SPORTS $BN; do nd leaf1 mira-cli config queue "$p|3" --wred-profile ROCE_LOSSLESS >/dev/null 2>&1 || wred=1; done
check "B: ROCE_LOSSLESS applied to queue 3 of every leaf1 port" "$wred" "mira-cli config queue <port>|3 --wred-profile ROCE_LOSSLESS"
nd leaf1 mira-cli show wred 2>&1 | head -8
dcqcn_on h4 h1 h2 h3; on=$?
check "B: NP enabled on h4, RP on h1..h3 (priority 3)" "$on" "mira-dcqcn np|rp enable 3"
((on == 0)) || exit 1
run_phase B; B_up=$PHASE_UP
check "B: all three flows are sending (each ingress moved > 50 KB in 1 s)" "$B_up" "started one at a time"
measure B; cpu_report B
cnp_sent=$(hc h4 cnp_sent); marks=$(qmarks leaf1 "$BN")
echo "[B] DCQCN: h4 cnp_sent=$cnp_sent cnp_suppressed=$(hc h4 cnp_suppressed) np_unmapped=$(hc h4 np_unmapped); leaf1 $BN ecn_marked=$marks"
cr_ok=0
for h in h1 h2 h3; do
  rx=$(hc "$h" cnp_rx); cuts=$(hc "$h" rate_cuts)
  echo "[B] $h: cnp_rx=$rx rate_cuts=$cuts ect_set=$(hc "$h" ect_set) rp_slots_full=$(hc "$h" rp_slots_full) rp_unslotted=$(hc "$h" rp_unslotted) rp_rekeyed=$(hc "$h" rp_rekeyed)"
  ((rx > 0 && cuts > 0)) || cr_ok=1
  head -6 "$OUT/flows.$h"
done
rp_check h1 h2 h3; rp_bad=$?
dcqcn_off h1 h2 h3 h4

echo "--- criteria ---"
check "lossless in both phases: 0 queue 3 drops at the bottleneck and 0 PG headroom overflow" \
  "$(rc "${A_drops:-1}" -eq 0 -a "${A_ovf:-1}" -eq 0 -a "${B_drops:-1}" -eq 0 -a "${B_ovf:-1}" -eq 0)" \
  "A drops=$A_drops ovf=$A_ovf, B drops=$B_drops ovf=$B_ovf"
check "PFC was active in A (leaf1 sent XOFF to the senders)" "$(rc "${A_xoff:-0}" -gt 0)" "A xoff=$A_xoff"
check "CNPs: h4 sent CNPs; h1, h2 and h3 each received CNPs and cut their rate" "$((cr_ok + $(rc "$cnp_sent" -gt 0)))" "cnp_sent=$cnp_sent ecn_marked=$marks"
check "B: PFC pause of the senders <= 25% of A (XOFF frames in the window)" "$(ok_awk "$B_xoff * 4 <= $A_xoff")" "A=$A_xoff B=$B_xoff"
check "B: bottleneck throughput >= 75% of A's, same run (D59)" "$(ok_awk "$A_tp > 0 && $B_tp >= 0.75 * $A_tp")" "B=$B_tp A=$A_tp bytes per ${WIN} s of switch time ($(awk -v b="$B_tp" -v a="$A_tp" 'BEGIN{ if (a > 0) printf "%.0f", 100*b/a; else print 0 }')% of A; $(awk -v b="$B_tp" -v c="$CFG" 'BEGIN{printf "%.0f", 100*b/c}')% of configured, information)"
check "RP enforced on all senders (rp_unslotted <= 5% of ect_set)" "$rp_bad" "see [B] lines"
echo "info: queue 3 high-water mark A=${A_wm}B B=${B_wm}B (one peak sample per window, information: D62)"

echo
if ((FAILS == 0)); then echo "g3-incast-ecn ($ARCH): PASS"; else echo "g3-incast-ecn ($ARCH): FAIL ($FAILS failed checks)"; fi
destroy
left=$(dk ps -a --filter "label=containerlab=$LAB" -q | wc -l | tr -d ' ')
[[ "$left" == 0 ]] || { echo "WARN: $left containers left for $LAB"; FAILS=$((FAILS + 1)); }
numeric_check
exit $((FAILS > 0))
