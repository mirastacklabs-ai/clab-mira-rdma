#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Golden scenario 1 (plan section 9): PFC-only parking lot. h1 (3 hops from the bottleneck), h2 (2 hops) and h3
# (1 hop) all send RoCE to h4 at line rate through a chain of three lossless switches, with PFC and no ECN/DCQCN.
# Expected: no loss (lossless), but a bandwidth split that is NOT fair: each switch arbitrates by input port, so
# the flow that enters closest to the bottleneck (h3) gets about 1/2, h2 and h1 about 1/4 each (fair share is 1/3).
# Needs a lab VM (kernel >= 7.1). Env: MIRA_ARCH (aarch64|x86_64), DOCKER, MIRA_PORT_SPEED, SECS (default 10),
#      MIRA_HOST_IMAGE, MIRA_SWITCH_IMAGE (default :dev), CLAB_IMAGE.
# Prints the measured values and PASS/FAIL against relative criteria. Exit 0 = PASS. Tears the lab down on exit.
set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")" || exit 1
HERE="$PWD"
ARCH="${MIRA_ARCH:-aarch64}"
case "$ARCH" in
  aarch64) DEF_DOCKER="docker --context colima-mira"; DEF_SPEED=1000 ;;
  x86_64) DEF_DOCKER="docker --context colima-mira-amd64"; DEF_SPEED=200 ;;
  *) echo "g1: unknown MIRA_ARCH $ARCH" >&2; exit 2 ;;
esac
DOCKER="${DOCKER:-$DEF_DOCKER}"
SPEED="${MIRA_PORT_SPEED:-$DEF_SPEED}"
SECS="${SECS:-10}"
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
export MIRA_HOST_IMAGE="${MIRA_HOST_IMAGE:-ghcr.io/mirastacklabs-ai/mira-host:dev}"
export MIRA_SWITCH_IMAGE="${MIRA_SWITCH_IMAGE:-ghcr.io/mirastacklabs-ai/mira-switch:dev}"
LAB="g1-${ARCH//_/}-$$"
OUT="$(mktemp -d)"
FAILS=0

# shellcheck disable=SC2086 # DOCKER is intentionally word-split ("docker --context x")
dk() { $DOCKER "$@"; }
clab() {
  local act=$1 flag=--reconfigure
  [[ "$act" == destroy ]] && flag=--cleanup
  dk run --rm --privileged --network host --pid host -e G1_NAME="$LAB" -e MIRA_PORT_SPEED="$SPEED" \
    -e MIRA_HOST_IMAGE -e MIRA_SWITCH_IMAGE \
    -v /var/run/docker.sock:/var/run/docker.sock -v "$HERE":"$HERE" -w "$HERE" \
    "$CLAB_IMAGE" containerlab "$act" -t g1-parking-lot.clab.yml "$flag"
}
destroy() {
  clab destroy >/dev/null 2>&1 || true
  local ids
  ids=$(dk ps -a -q --filter "label=containerlab=$LAB")
  # shellcheck disable=SC2086 # ids is a list of container ids
  [[ -z "$ids" ]] || dk rm -f $ids >/dev/null 2>&1 || true
}
trap 'destroy; rm -rf "$OUT"' EXIT

n() { echo "clab-$LAB-$1"; }
nd() { dk exec "$(n "$1")" "${@:2}"; }

# rc <test args>: prints 0 if `test` succeeds, else 1
rc() { if test "$@"; then echo 0; else echo 1; fi; }

check() { # check <name> <0 = ok, else fail> <detail>
  if [[ "$2" == 0 ]]; then echo "PASS  $1 ($3)"; else echo "FAIL  $1 ($3)"; FAILS=$((FAILS + 1)); fi
}

# bw <file>: "BW average" (MB/s) of an ib_write_bw client output, 0 if none
bw() { awk '$1 ~ /^[0-9]+$/ && NF >= 5 && $4 ~ /^[0-9.]+$/ {v=$4} END{print v+0}' "$1" 2>/dev/null; }

# queue 3 drops (tail + WRED) of an egress port; PFC XOFF frames sent; PG 3 headroom overflow drops
qdrops() { nd "$1" sh -c "mira-cli show queue counters $2 --json | jq -r '[.ports[0].queues[] | select(.queue == 3)][0] | (.drops.tail + .drops.wred)'"; }
xoff_sum() { nd "$1" sh -c "mira-cli show pfc counters --json | jq -r '[.ports[].priorities[] | select(.priority == 3) | .pfc_tx_xoff] | add // 0'"; }
overflow_sum() { nd "$1" sh -c "mira-cli show priority-group watermark --json | jq -r '[.ports[].priority_groups[]? | select(.pg == 3) | .headroom_overflow] | add // 0'"; }

echo "=== g1 parking lot: $ARCH via '$DOCKER', port speed ${SPEED} Mb/s, ${SECS}s runs, lab $LAB ==="
destroy
if ! clab deploy >"$OUT/deploy" 2>&1; then
  tail -20 "$OUT/deploy"; echo "FAIL  deploy"; exit 1
fi
ready=1
for ((i = 0; i < 120; i++)); do
  if nd sw1 mira-cli show version >/dev/null 2>&1 && nd sw2 mira-cli show version >/dev/null 2>&1 \
     && nd sw3 mira-cli show version >/dev/null 2>&1 && nd h1 ping -c1 -W1 10.0.4.1 >/dev/null 2>&1 \
     && nd h2 ping -c1 -W1 10.0.4.1 >/dev/null 2>&1 && nd h3 ping -c1 -W1 10.0.4.1 >/dev/null 2>&1; then ready=0; break; fi
  sleep 1
done
check "lab ready (swd up on sw1..sw3, h1..h3 reach h4)" "$ready" "after ${i}s"
if ((ready != 0)); then exit 1; fi

# PFC for priority 3 on every switch port; hosts mark DSCP 26 -> priority 3 and honour pause
for p in Ethernet0 Ethernet4; do nd sw1 mira-cli config interface pfc priority $p 3 on >/dev/null; done
for sw in sw2 sw3; do
  for p in Ethernet0 Ethernet4 Ethernet8; do nd "$sw" mira-cli config interface pfc priority $p 3 on >/dev/null; done
done
for h in h1 h2 h3 h4; do
  nd "$h" mira-dcb pfc set dev eth1 prio-pfc 3:on && nd "$h" mira-dcb app add dev eth1 dscp-prio 26:3 \
    || echo "WARN: mira-dcb setup failed on $h"
done
for sw in sw1 sw2 sw3; do nd "$sw" mira-cli clear counters >/dev/null; done

# three servers on h4, one per sender; clients start together
nd h4 sh -c "pkill -x ib_write_bw; true"
for p in 18515 18516 18517; do
  dk exec -d "$(n h4)" sh -c "ib_write_bw -R -F -D $SECS -d \$(mira-dev) --bind_source_ip=10.0.4.1 -p $p </dev/null >/tmp/s$p.log 2>&1"
done
sleep 2
cl() { # cl <host> <own ip> <port> <outfile>
  nd "$1" sh -c "timeout $((SECS + 40)) ib_write_bw -R -F -D $SECS -T 104 -d \$(mira-dev) --bind_source_ip=$2 -p $3 10.0.4.1 2>&1" >"$4"
}
cl h1 10.0.1.1 18515 "$OUT/h1" &
cl h2 10.0.2.1 18516 "$OUT/h2" &
cl h3 10.0.3.1 18517 "$OUT/h3" &
wait

b1=$(bw "$OUT/h1"); b2=$(bw "$OUT/h2"); b3=$(bw "$OUT/h3")
echo "measured: h1(3 hops)=${b1} h2(2 hops)=${b2} h3(1 hop)=${b3} MB/s"
sum=$(awk -v a="$b1" -v b="$b2" -v c="$b3" 'BEGIN{printf "%.2f", a+b+c}')
sh1=$(awk -v a="$b1" -v s="$sum" 'BEGIN{ if (s > 0) printf "%.1f", 100 * a / s; else print 0 }')
sh2=$(awk -v a="$b2" -v s="$sum" 'BEGIN{ if (s > 0) printf "%.1f", 100 * a / s; else print 0 }')
sh3=$(awk -v a="$b3" -v s="$sum" 'BEGIN{ if (s > 0) printf "%.1f", 100 * a / s; else print 0 }')
jfi=$(awk -v a="$b1" -v b="$b2" -v c="$b3" 'BEGIN{ d = 3 * (a*a + b*b + c*c); if (d > 0) printf "%.3f", (a+b+c)^2 / d; else print 0 }')
ratio=$(awk -v a="$b1" -v b="$b2" -v c="$b3" 'BEGIN{ m = (a > b) ? a : b; if (m > 0) printf "%.2f", c / m; else print 0 }')
echo "shares: h1=${sh1}% h2=${sh2}% h3=${sh3}% (fair 33.3%), Jain index ${jfi} (1.0 = fair), h3 / max(h1,h2) = ${ratio}"

drops=$(qdrops sw3 Ethernet4); xoff=$(xoff_sum sw3); ovf=$(( $(overflow_sum sw1) + $(overflow_sum sw2) + $(overflow_sum sw3) ))
echo "switch: sw3 Ethernet4 queue 3 drops=${drops} pfc_tx_xoff(sw3)=${xoff} headroom_overflow(all)=${ovf}"

check "all three flows made progress (each above 5% of the sum)" \
  "$(awk -v a="$sh1" -v b="$sh2" -v c="$sh3" 'BEGIN{exit !(a > 5 && b > 5 && c > 5)}'; echo $?)" "shares ${sh1}/${sh2}/${sh3}%"
check "lossless: no drops in queue 3 at the bottleneck and no headroom overflow" \
  "$(rc "${drops:-1}" -eq 0 -a "${ovf:-1}" -eq 0)" "drops=${drops} overflow=${ovf}"
check "PFC was active (sw3 sent XOFF)" "$(rc "${xoff:-0}" -gt 0)" "pfc_tx_xoff=${xoff}"
check "unfair: the flow entering closest to the bottleneck gets >= 1.4 x the larger of the other two" \
  "$(awk -v r="$ratio" 'BEGIN{exit !(r >= 1.4)}'; echo $?)" "ratio=${ratio}"
check "unfair: Jain index below 0.95" "$(awk -v j="$jfi" 'BEGIN{exit !(j > 0 && j < 0.95)}'; echo $?)" "jfi=${jfi}"

echo
if ((FAILS == 0)); then echo "g1-parking-lot ($ARCH): PASS"; else echo "g1-parking-lot ($ARCH): FAIL ($FAILS failed checks)"; fi
destroy
left=$(dk ps -a --filter "label=containerlab=$LAB" -q | wc -l | tr -d ' ')
[[ "$left" == 0 ]] || { echo "WARN: $left containers left for $LAB"; FAILS=$((FAILS + 1)); }
exit $((FAILS > 0))
