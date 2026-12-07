#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Golden scenario 5 (P6): ECMP polarisation. One cross-rail flow (32 queue pairs, h1 eth1 -> h2 eth2) crosses two ECMP stages
# in series on the M6 topology: leaf1 picks a spine, the spine picks one of two parallel links to leaf2.
#   Phase A: every switch has the same hash fields and the same seed (0): the second stage repeats the first stage's
#            choice, so the flows of one spine all take the same link and the other link of every spine stays idle.
#   Phase B: a different seed per switch: all four spine-to-leaf2 links carry traffic.
# The result is read from the four rx counters of leaf2 (Ethernet16, 20, 24, 28) over one common window per phase.
# Needs a lab VM (kernel >= 7.1). Env: MIRA_ARCH (aarch64|x86_64), DOCKER, MIRA_PORT_SPEED, WIN (window in s, default 8),
#      MIRA_HOST_IMAGE, MIRA_SWITCH_IMAGE (default :dev), CLAB_IMAGE, G5_EVID=<dir> keeps the window files.
# Prints the measured values and PASS/FAIL against relative criteria. Exit 0 = PASS. Tears the lab down on exit.
set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")" || exit 1
HERE="$PWD"
ROOT="$(cd ../.. && pwd)"
ARCH="${MIRA_ARCH:-aarch64}"
case "$ARCH" in
  aarch64) DEF_DOCKER="docker --context colima-mira"; DEF_SPEED=1000 ;;
  x86_64) DEF_DOCKER="docker --context colima-mira-amd64"; DEF_SPEED=200 ;;
  *) echo "g5: unknown MIRA_ARCH $ARCH" >&2; exit 2 ;;
esac
DOCKER="${DOCKER:-$DEF_DOCKER}"
SPEED="${MIRA_PORT_SPEED:-$DEF_SPEED}"
WIN="${WIN:-8}"
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
export MIRA_HOST_IMAGE="${MIRA_HOST_IMAGE:-ghcr.io/mirastacklabs-ai/mira-host:dev}"
export MIRA_SWITCH_IMAGE="${MIRA_SWITCH_IMAGE:-ghcr.io/mirastacklabs-ai/mira-switch:dev}"
LAB="g5-${ARCH//_/}-$$"
OUT="$(mktemp -d)"
FAILS=0

# shellcheck disable=SC2086 # DOCKER is intentionally word-split ("docker --context x")
dk() { $DOCKER "$@"; }
clab() {
  local act=$1 flag=--reconfigure
  [[ "$act" == destroy ]] && flag=--cleanup
  dk run --rm --privileged --network host --pid host -e G5_NAME="$LAB" -e MIRA_PORT_SPEED="$SPEED" \
    -e MIRA_HOST_IMAGE -e MIRA_SWITCH_IMAGE \
    -v /var/run/docker.sock:/var/run/docker.sock -v "$ROOT":"$ROOT" -w "$HERE" \
    "$CLAB_IMAGE" containerlab "$act" -t g5-ecmp.clab.yml "$flag"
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

check() { # check <name> <0 = ok, else fail> <detail>
  if [[ "$2" == 0 ]]; then echo "PASS  $1 ($3)"; else echo "FAIL  $1 ($3)"; FAILS=$((FAILS + 1)); fi
}

# set one ECMP key on a switch from its saved config (flows must be stopped: a reload disturbs them)
ecmp_set() { # ecmp_set <switch> <key> <json value>
  nd "$1" sh -c "mira-cli config save >/dev/null && jq '.ECMP.global.$2 = $3' /etc/mira/config_db.json > /tmp/c.json && mira-cli config reload /tmp/c.json >/dev/null"
}
stop_flows() { for h in h1 h2; do nd "$h" pkill -x ib_write_bw; done; sleep 2; }
# rx bytes of leaf2's four links from the spines, "a b c d"
rx4() { nd leaf2 sh -c "mira-cli show interfaces counters --json | jq -r '[.ports[] | select(.port == \"Ethernet16\" or .port == \"Ethernet20\" or .port == \"Ethernet24\" or .port == \"Ethernet28\") | .rx_bytes] | map(tostring) | join(\" \")'"; }
h1rx() { nd leaf1 sh -c "mira-cli show interfaces counters --json | jq -r '[.ports[] | select(.port == \"Ethernet0\")][0].rx_bytes'"; }

# run <phase>: the flow, then the window; sets W (4 byte counts) and idle (links under 1% of the total)
run_phase() {
  local ph=$1 before after i up=1
  nd h2 sh -c "pkill -x ib_write_bw; (fabric-flow serve eth2 32 90 </dev/null >/tmp/s.log 2>&1 &)"
  sleep 1
  nd h1 sh -c "(fabric-flow send eth1 10.1.2.1 32 90 </dev/null >/tmp/c.log 2>&1 &)"
  before=$(h1rx)
  for ((i = 0; i < 90; i++)); do
    sleep 1
    after=$(h1rx)
    if ((after - before > 200000)); then up=0; break; fi
    before=$after
  done
  check "phase $ph: the flow is sending (leaf1 Ethernet0 moved > 200 KB in 1 s)" "$up" "after ${i}s"
  sleep 4
  local a b
  a=$(rx4)
  sleep "$WIN"
  b=$(rx4)
  stop_flows
  W=$(awk -v a="$a" -v b="$b" 'BEGIN{ split(a, x, " "); split(b, y, " "); printf "%d %d %d %d", y[1]-x[1], y[2]-x[2], y[3]-x[3], y[4]-x[4] }')
  [[ -z "${G5_EVID:-}" ]] || { mkdir -p "$G5_EVID"; echo "$W" >"$G5_EVID/phase$ph.txt"; }
}
summ() { # summ <W>: sets total, idle, minmax
  read -r w1 w2 w3 w4 <<<"$1"
  total=$((w1 + w2 + w3 + w4))
  idle=$(awk -v t="$total" -v a="$w1" -v b="$w2" -v c="$w3" -v d="$w4" 'BEGIN{ n = 0; if (a < t / 100) n++; if (b < t / 100) n++; if (c < t / 100) n++; if (d < t / 100) n++; print n }')
  minmax=$(awk -v a="$w1" -v b="$w2" -v c="$w3" -v d="$w4" 'BEGIN{ m = a; M = a; if (b < m) m = b; if (c < m) m = c; if (d < m) m = d; if (b > M) M = b; if (c > M) M = c; if (d > M) M = d; if (M > 0) printf "%.2f", m / M; else print 0 }')
}

echo "=== g5 ECMP polarisation: $ARCH via '$DOCKER', port speed ${SPEED} Mb/s, window ${WIN}s, lab $LAB ==="
destroy
if ! clab deploy >"$OUT/deploy" 2>&1; then
  tail -20 "$OUT/deploy"; echo "FAIL  deploy"; exit 1
fi
ready=1
for ((i = 0; i < 150; i++)); do
  if nd leaf1 sh -c "test -s /etc/mira/config_db.json" >/dev/null 2>&1 && nd leaf2 sh -c "test -s /etc/mira/config_db.json" >/dev/null 2>&1 \
     && nd spine1 sh -c "test -s /etc/mira/config_db.json" >/dev/null 2>&1 && nd spine2 sh -c "test -s /etc/mira/config_db.json" >/dev/null 2>&1 \
     && nd h1 sh -c "mira-dcb pfc show dev eth1 | grep -q 3:on" >/dev/null 2>&1 && nd h2 sh -c "mira-dcb pfc show dev eth1 | grep -q 3:on" >/dev/null 2>&1; then ready=0; break; fi
  sleep 1
done
check "lab ready (swd and FRR up on all 4 switches, PFC on h1 and h2)" "$ready" "after ${i}s"
if ((ready != 0)); then exit 1; fi

# the lab ships leaf2 with a wrong remote-as on its first spine1 link: fix it, then wait for the full ECMP route set
nd leaf2 vtysh -c 'configure terminal' -c 'router bgp 65012' -c 'neighbor 10.255.3.1 remote-as 65001' >/dev/null
conv=1
for ((i = 0; i < 150; i++)); do
  l2=$(nd leaf2 sh -c "mira-cli show ip route --json | jq '[.[] | select(.prefix == \"10.0.2.0/24\")][0].next_hops | length'" 2>/dev/null)
  l1=$(nd leaf1 sh -c "mira-cli show ip route --json | jq '[.[] | select(.prefix == \"10.1.2.0/24\")][0].next_hops | length'" 2>/dev/null)
  if [[ "$l2" == 4 && "$l1" == 2 ]]; then conv=0; break; fi
  sleep 1
done
check "underlay converged (leaf1 2 next hops, leaf2 4 next hops to the other rail)" "$conv" "after ${i}s"
if ((conv != 0)); then exit 1; fi
ping_ok=$(nd h1 sh -c "ping -c 2 -W 2 -I 10.0.1.1 10.1.2.1 >/dev/null 2>&1; echo \$?")
check "h1 reaches h2 across the fabric" "$ping_ok" "ping rc=$ping_ok"

# Phase A: identical hash on every switch (all five fields, seed 0)
ecmp_set leaf1 hash_fields '"src_ip,dst_ip,proto,src_port,dst_port"'
for sw in leaf1 leaf2 spine1 spine2; do nd "$sw" mira-cli clear counters >/dev/null; done
run_phase A
summ "$W"
echo "phase A (same seed on every switch): leaf2 rx bytes Ethernet16/20/24/28 = $W, total=$total, idle links=$idle, min/max=$minmax"
check "phase A: the flow moved data (> 1 MB over the window)" "$(awk -v t="$total" 'BEGIN{exit !(t > 1000000)}'; echo $?)" "total=$total"
check "phase A polarised: at least 2 of the 4 spine-to-leaf2 links idle (under 1% of the bytes)" "$(awk -v i="$idle" 'BEGIN{exit !(i >= 2)}'; echo $?)" "idle=$idle"
idleA=$idle

# Phase B: a different seed per switch
for pair in leaf1:11 spine1:22 spine2:33 leaf2:44; do ecmp_set "${pair%%:*}" hash_seed "\"${pair##*:}\""; done
run_phase B
summ "$W"
echo "phase B (seed per switch): leaf2 rx bytes Ethernet16/20/24/28 = $W, total=$total, idle links=$idle, min/max=$minmax"
check "phase B: the flow moved data (> 1 MB over the window)" "$(awk -v t="$total" 'BEGIN{exit !(t > 1000000)}'; echo $?)" "total=$total"
check "phase B spread: no spine-to-leaf2 link idle" "$(awk -v i="$idle" 'BEGIN{exit !(i == 0)}'; echo $?)" "idle=$idle"
check "per-switch seeds fixed it: fewer idle links than phase A" "$(awk -v a="$idleA" -v b="$idle" 'BEGIN{exit !(b < a)}'; echo $?)" "idle $idleA -> $idle"

echo
if ((FAILS == 0)); then echo "g5-ecmp-polarisation ($ARCH): PASS"; else echo "g5-ecmp-polarisation ($ARCH): FAIL ($FAILS failed checks)"; fi
destroy
left=$(dk ps -a --filter "label=containerlab=$LAB" -q | wc -l | tr -d ' ')
[[ "$left" == 0 ]] || { echo "WARN: $left containers left for $LAB"; FAILS=$((FAILS + 1)); }
exit $((FAILS > 0))
