#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# swd component tests (spec P2 section 7.2) on one lab VM: ETS split, strict priority, ECN marking, tail drops.
# Env: MIRA_ARCH (aarch64|x86_64, default aarch64), DOCKER (default "docker --context colima-mira[-amd64]"),
#      MIRA_PORT_SPEED (sim Mb/s; default 1000 on aarch64, 200 on x86_64, D26), SECS (per-run seconds, default 8),
#      MIRA_HOST_IMAGE, MIRA_SWITCH_IMAGE (default :dev), CLAB_IMAGE.
set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")" || exit 1
HERE="$PWD"
ARCH="${MIRA_ARCH:-aarch64}"
case "$ARCH" in
  aarch64) DEF_DOCKER="docker --context colima-mira"; DEF_SPEED=1000 ;;
  x86_64) DEF_DOCKER="docker --context colima-mira-amd64"; DEF_SPEED=200 ;;
  *) echo "swd-it: unknown MIRA_ARCH $ARCH" >&2; exit 2 ;;
esac
DOCKER="${DOCKER:-$DEF_DOCKER}"
SPEED="${MIRA_PORT_SPEED:-$DEF_SPEED}"
SECS="${SECS:-8}"
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
export MIRA_HOST_IMAGE="${MIRA_HOST_IMAGE:-ghcr.io/mirastacklabs-ai/mira-host:dev}"
export MIRA_SWITCH_IMAGE="${MIRA_SWITCH_IMAGE:-ghcr.io/mirastacklabs-ai/mira-switch:dev}"
LAB="p2it-${ARCH//_/}-$$"
RATE=$((SPEED * 3 / 2)) # UDP offered per sender: 1.5 x port speed, so two senders overload 3 x
FAILS=0

# shellcheck disable=SC2086 # DOCKER is intentionally word-split ("docker --context x")
dk() { $DOCKER "$@"; }
clab() {
  local act=$1 flag=--reconfigure
  [[ "$act" == destroy ]] && flag=--cleanup
  dk run --rm --privileged --network host --pid host -e P2IT_NAME="$LAB" -e MIRA_PORT_SPEED="$SPEED" \
    -e MIRA_HOST_IMAGE -e MIRA_SWITCH_IMAGE \
    -v /var/run/docker.sock:/var/run/docker.sock -v "$HERE":"$HERE" -w "$HERE" \
    "$CLAB_IMAGE" containerlab "$act" -t p2-it.clab.yml "$flag"
}
destroy() { clab destroy >/dev/null 2>&1 || true; }
trap destroy EXIT

n() { echo "clab-$LAB-$1"; }
sw() { dk exec "$(n sw1)" "$@"; }
hx() { local h=$1; shift; dk exec "$(n "$h")" "$@"; }
cli() { sw mira-cli "$@" >/dev/null; }

# <field> of queue <q> on Ethernet8 (counters since the last clear)
qf() { sw sh -c "mira-cli show queue counters Ethernet8 --json | jq -r '.ports[] | select(.port==\"Ethernet8\") | .queues[] | select(.queue==$1) | $2'"; }

# rc <test args>: prints 0 if `test` succeeds, else 1
rc() { if test "$@"; then echo 0; else echo 1; fi; }

check() { # check <name> <condition-result 0/1> <detail>
  if [[ "$2" == 0 ]]; then echo "PASS  $1 ($3)"; else echo "FAIL  $1 ($3)"; FAILS=$((FAILS + 1)); fi
}

reset() {
  cli config reload /run/mira/config_db.default.json || echo "WARN: config reload failed"
  for h in h1 h2 h3; do hx "$h" pkill iperf3 >/dev/null 2>&1; done # no stragglers from the previous test
  sleep 1
  cli clear counters
  for h in h1 h2 h3; do hx "$h" sysctl -qw net.ipv4.tcp_ecn=0 >/dev/null 2>&1; done
}

# udp <host> <port> <tos> <Mb/s>: constant-rate UDP to h3 for $SECS seconds (blocks)
udp() {
  hx "$1" iperf3 -c 10.3.3.1 -p "$2" -u -b "${4}M" -l 1400 -t "$SECS" -S "$3" >/dev/null 2>&1
}
servers() { for p in "$@"; do hx h3 iperf3 -s -p "$p" -1 -D >/dev/null 2>&1; done; sleep 1; }

echo "=== swd-it: $ARCH via '$DOCKER', port speed ${SPEED} Mb/s, ${SECS}s runs, lab $LAB ==="
destroy
if ! clab deploy >"/tmp/$LAB.deploy" 2>&1; then
  tail -20 "/tmp/$LAB.deploy"; rm -f "/tmp/$LAB.deploy"; echo "FAIL  deploy"; exit 1
fi
rm -f "/tmp/$LAB.deploy"
ready=1
for ((i = 0; i < 90; i++)); do
  if sw mira-cli show version >/dev/null 2>&1 && hx h1 ping -c1 -W1 10.3.3.1 >/dev/null 2>&1 \
     && hx h2 ping -c1 -W1 10.3.3.1 >/dev/null 2>&1; then ready=0; break; fi
  sleep 1
done
check "lab ready (swd up, h1/h2 reach h3 through sw1)" "$ready" "after ${i}s"
if ((ready != 0)); then sw sh -c 'tail -20 /var/log/mira/swd.log' 2>&1; exit 1; fi

# metrics endpoint: names from the spec
mm=$(sw curl -s localhost:9101/metrics)
miss=0
for m in mira_port_rx_packets_total mira_port_tx_bytes_total mira_port_drops_total mira_queue_tx_packets_total \
         mira_queue_drops_total mira_queue_ecn_marked_total mira_queue_depth_bytes mira_neigh_miss_total mira_dp_loop_busy_total; do
  grep -q "^$m" <<<"$mm" || { miss=1; echo "missing metric $m"; }
done
check "/metrics exports the spec metric names" "$miss" "port 9101"

# --- 1. ETS: queue 3 (DSCP 26) vs queue 0, DWRR 70/30 -----------------------------------------------------------
reset
cli config scheduler 'Ethernet8|3' --type DWRR --weight 70
cli config scheduler 'Ethernet8|0' --type DWRR --weight 30
servers 5201 5202
udp h1 5201 104 "$RATE" & # DSCP 26 -> TC 3
udp h2 5202 0 "$RATE" &
wait
b3=$(qf 3 .tx_bytes); b0=$(qf 0 .tx_bytes)
share=$(awk -v a="$b3" -v b="$b0" 'BEGIN{ if (a+b>0) printf "%.1f", 100*a/(a+b); else print 0 }')
ok=$(awk -v s="$share" 'BEGIN{exit !(s>=60 && s<=80)}'; echo $?)
check "ETS: queue 3 share of bytes is 70% +-10% under 3x overload (DWRR 70/30)" "$ok" "q3=$b3 B q0=$b0 B share=${share}%"

# --- 2. strict priority: queue 6 (DSCP 48) starves DWRR queue 0 ---------------------------------------------------
reset
# One sender must be able to saturate the port for strict priority to show: slow Ethernet8 down for this test
# (the QEMU amd64 hosts push only about 100 Mb/s of UDP each).
S2=$((SPEED / 4))
sw sh -c "jq '.PORT.Ethernet8.speed=\"$S2\"' /run/mira/config_db.default.json >/tmp/slow.json && mira-cli config reload /tmp/slow.json" >/dev/null
servers 5201 5202
# Start the queue 0 flow first: once queue 6 saturates the port, a new queue 0 TCP control connection (iperf3
# handshake) would itself be starved, which is correct strict-priority behaviour but would delay the flow.
SAVE=$SECS
SECS=$((SAVE + 6))
udp h2 5202 0 "$RATE" & # DSCP 0 -> TC 0
SECS=$SAVE
sleep 3
udp h1 5201 192 "$RATE" & # DSCP 48 -> TC 6 (strict)
# Measure only the steady state: the first and last second contain the q6 sender's start-up and tail, when queue 0
# legitimately gets the port.
sleep 2
cli clear counters
t0=$(date +%s)
sleep $((SECS - 4))
el=$(($(date +%s) - t0))
b6=$(qf 6 .tx_bytes); b0=$(qf 0 .tx_bytes)
p6=$(qf 6 .tx_packets); d6=$(qf 6 '.drops.tail + .drops.wred')
# offered load of the queue 6 sender as seen by the switch (accepted + dropped packets x mean frame size)
offered=$(awk -v p="$p6" -v d="$d6" -v b="$b6" -v t="$el" 'BEGIN{ if (p>0 && t>0) printf "%.0f", (p+d)*(b/p)*8/1e6/t; else print 0 }')
ratio=$(awk -v o="$offered" -v s="$S2" 'BEGIN{printf "%.2f", o/s}')
share=$(awk -v a="$b6" -v b="$b0" 'BEGIN{ if (a+b>0) printf "%.1f", 100*b/(a+b); else print 100 }')
ok=$(awk -v s="$share" 'BEGIN{exit !(s<5)}'; echo $?)
if awk -v r="$ratio" 'BEGIN{exit !(r<1.5)}'; then
  check "strict: harness load (queue 6 offered >= 1.5 x port rate)" 1 "harness: insufficient load, offered=${offered} Mb/s port=${S2} Mb/s ratio=${ratio}"
else
  check "strict: harness load (queue 6 offered >= 1.5 x port rate)" 0 "offered=${offered} Mb/s port=${S2} Mb/s ratio=${ratio}"
fi
wait
check "strict: queue 6 starves queue 0 under overload at ${S2} Mb/s (queue 0 share < 5%)" "$ok" "q6=$b6 B q0=$b0 B q0share=${share}% elapsed=${el}s total=$(awk -v a="$b6" -v b="$b0" -v t="$el" 'BEGIN{printf "%.0f", (a+b)*8/1e6/t}') Mb/s"

# --- 3. ECN: WRED/ECN profile on queue 0, TCP with ECN --------------------------------------------------------------
reset
for h in h1 h2 h3; do hx "$h" sysctl -qw net.ipv4.tcp_ecn=1 >/dev/null 2>&1; done
cli config wred ROCE --min 8000 --max 64000 --prob 50 --ecn on
cli config queue 'Ethernet8|0' --wred-profile ROCE
servers 5201 5202
hx h3 sh -c "rm -f /tmp/ce.txt; (timeout $((SECS + 6)) tcpdump -l -nn -c 1 -i eth1 'ip[1] & 3 = 3' >/tmp/ce.txt 2>/dev/null &)"
sleep 1
hx h1 iperf3 -c 10.3.3.1 -p 5201 -t "$SECS" >/dev/null 2>&1 &
hx h2 iperf3 -c 10.3.3.1 -p 5202 -t "$SECS" >/dev/null 2>&1 &
wait
sleep 1
marked=$(qf 0 .ecn_marked)
ce=$(hx h3 sh -c 'grep -c "IP" /tmp/ce.txt 2>/dev/null || true' | tail -1)
check "ECN: marks counted with the WRED/ECN profile (TCP, ECT)" "$(rc "${marked:-0}" -gt 0)" "ecn_marked=$marked"
check "ECN: tcpdump on h3 sees CE-marked packets" "$(rc "${ce:-0}" -gt 0)" "ce_packets_seen=$ce"
# without the profile: no marks
cli config queue 'Ethernet8|0' --wred-profile none
cli clear counters
servers 5201 5202
hx h1 iperf3 -c 10.3.3.1 -p 5201 -t "$SECS" >/dev/null 2>&1 &
hx h2 iperf3 -c 10.3.3.1 -p 5202 -t "$SECS" >/dev/null 2>&1 &
wait
marked=$(qf 0 .ecn_marked); tx=$(qf 0 .tx_packets)
check "ECN: no marks without the profile" "$(rc "${marked:-1}" -eq 0 -a "${tx:-0}" -gt 0)" "ecn_marked=$marked tx_packets=$tx"

# --- 4. tail drops: small max_bytes, non-ECT ---------------------------------------------------------------------
reset
cli config queue 'Ethernet8|0' --max-bytes 6000
servers 5201 5202
udp h1 5201 0 "$RATE" &
udp h2 5202 0 "$RATE" &
wait
tail_drops=$(qf 0 .drops.tail); depth_ok=$(qf 0 .tx_bytes)
check "tail drops counted when max_bytes is small and traffic is non-ECT" \
  "$(rc "${tail_drops:-0}" -gt 0 -a "${depth_ok:-0}" -gt 0)" "drops.tail=$tail_drops tx_bytes=$depth_ok"

echo
if ((FAILS == 0)); then echo "swd-it ($ARCH): PASS"; else echo "swd-it ($ARCH): FAIL ($FAILS failed checks)"; fi
destroy
left=$(dk ps -a --filter "name=clab-$LAB" -q | wc -l | tr -d ' ')
[[ "$left" == 0 ]] || { echo "WARN: $left containers left for $LAB"; FAILS=$((FAILS + 1)); }
exit $((FAILS > 0))
