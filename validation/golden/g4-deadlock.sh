#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Golden scenario 4 (plan section 9): PFC deadlock on a cyclic topology, recovered by the PFC watchdog.
# Uses the M4 topology (labs/m4-pfc-failure-modes): a 4-switch ring, clockwise static routes, four 2-hop RoCE flows.
#   A. PFC only: the ring deadlocks (every ring egress queue stalls, pauses persist).
#   B. Watchdog (action drop) on sw1: a storm is detected, packets are dropped, the queue is alive (liveness test, D39:
#      storms >= 1, drops > 0, sw1 Ethernet4 q3 tx grew in >= 60% of 1 s samples over 20 s; the % of capacity is information).
#   C. Routing without the sw4-sw1 link, watchdog off: no deadlock, all four flows complete.
# The lab runs its ring ports (Ethernet4/8) at a quarter of the port speed (D35), so two flows overload every ring link
# on both arches; "capacity" below is that ring rate.
# Needs a lab VM (kernel >= 7.1). Env: MIRA_ARCH (aarch64|x86_64), DOCKER, MIRA_PORT_SPEED, SETTLE (most seconds to wait
#      for the deadlock before its samples, default 20; the wait ends as soon as sw1's ring queue stops), MIRA_HOST_IMAGE,
#      MIRA_SWITCH_IMAGE (default :dev), CLAB_IMAGE.
# Prints the measured values and PASS/FAIL against relative criteria. Exit 0 = PASS. Tears the lab down on exit.
set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")" || exit 1
ROOT="$(cd ../.. && pwd)"
TOPO_DIR="$ROOT/labs/m4-pfc-failure-modes"
TOPO=m4-pfc-failure-modes.clab.yml
ARCH="${MIRA_ARCH:-aarch64}"
case "$ARCH" in
  aarch64) DEF_DOCKER="docker --context colima-mira"; DEF_SPEED=1000 ;;
  x86_64) DEF_DOCKER="docker --context colima-mira-amd64"; DEF_SPEED=200 ;;
  *) echo "g4: unknown MIRA_ARCH $ARCH" >&2; exit 2 ;;
esac
DOCKER="${DOCKER:-$DEF_DOCKER}"
SPEED="${MIRA_PORT_SPEED:-$DEF_SPEED}"
SETTLE="${SETTLE:-20}"
WIN=5 # seconds between the two samples of a window
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
export MIRA_HOST_IMAGE="${MIRA_HOST_IMAGE:-ghcr.io/mirastacklabs-ai/mira-host:dev}"
export MIRA_SWITCH_IMAGE="${MIRA_SWITCH_IMAGE:-ghcr.io/mirastacklabs-ai/mira-switch:dev}"
LAB="g4-${ARCH//_/}-$$"
OUT="$(mktemp -d)"
TMP="$(mktemp -d "$HOME/.g4-XXXXXX")" # topology copy with a unique name (containerlab 0.83 ignores destroy --name)
sed "s/^name:.*/name: $LAB/" "$TOPO_DIR/$TOPO" >"$TMP/$TOPO"
FAILS=0
RING_SPEED=$((SPEED / 4)) # Mb/s of the ring ports, set by the lab topology
CAP=$(awk -v s="$RING_SPEED" -v w="$WIN" 'BEGIN{printf "%.0f", s * 1e6 / 8 * w}') # bytes a ring port can send in one window

# shellcheck disable=SC2086 # DOCKER is intentionally word-split ("docker --context x")
dk() { $DOCKER "$@"; }
clab() {
  local act=$1 flag=--reconfigure
  [[ "$act" == destroy ]] && flag=--cleanup
  dk run --rm --privileged --network host --pid host -e MIRA_PORT_SPEED="$SPEED" \
    -e MIRA_HOST_IMAGE -e MIRA_SWITCH_IMAGE \
    -v /var/run/docker.sock:/var/run/docker.sock -v "$TMP":"$TMP" -w "$TMP" \
    "$CLAB_IMAGE" containerlab "$act" -t "$TMP/$TOPO" "$flag"
}
destroy() {
  clab destroy >/dev/null 2>&1 || true
  local ids
  ids=$(dk ps -a -q --filter "label=containerlab=$LAB")
  # shellcheck disable=SC2086 # ids is a list of container ids
  [[ -z "$ids" ]] || dk rm -f $ids >/dev/null 2>&1 || true
}
trap 'destroy; rm -rf "$OUT" "$TMP"' EXIT

n() { echo "clab-$LAB-$1"; }
nd() { dk exec "$(n "$1")" "${@:2}"; }

# rc <test args>: prints 0 if `test` succeeds, else 1
rc() { if test "$@"; then echo 0; else echo 1; fi; }

check() { # check <name> <0 = ok, else fail> <detail>
  if [[ "$2" == 0 ]]; then echo "PASS  $1 ($3)"; else echo "FAIL  $1 ($3)"; FAILS=$((FAILS + 1)); fi
}
bw() { awk '$1 ~ /^[0-9]+$/ && NF >= 5 && $4 ~ /^[0-9.]+$/ {v=$4} END{print v+0}' "$1" 2>/dev/null; }

# snap <sw>: "tx_bytes pause_duration_us pfc_rx depth_bytes" of queue/priority 3 on Ethernet4 (the clockwise ring port)
snap() {
  nd "$1" sh -c "
    q=\$(mira-cli show queue counters Ethernet4 --json | jq -r '[.ports[0].queues[] | select(.queue == 3)][0] | \"\\(.tx_bytes) \\(.depth_bytes)\"')
    p=\$(mira-cli show pfc counters Ethernet4 --json | jq -r '[.ports[0].priorities[] | select(.priority == 3)][0] | \"\\(.pause_duration_us) \\(.pfc_rx)\"')
    set -- \$q \$p; echo \"\$1 \$3 \$4 \$2\""
}
# wd <sw> <field>: PFC watchdog counter of queue 3 on Ethernet4
wd() { nd "$1" sh -c "mira-cli show pfcwd stats Ethernet4 --json | jq -r '[.ports[0].pfcwd[] | select(.queue == 3)][0].$2 // 0'"; }
ind() { echo "${!1}"; }
# f <line> <1-based field>
f() { awk -v k="$2" '{print $k}' <<<"$1"; }
# pct <numerator> <denominator>
pct() { awk -v a="$1" -v b="$2" 'BEGIN{ if (b > 0) printf "%.1f", 100 * a / b; else print 0 }'; }

prep() { # PFC on every switch port, hosts honour priority 3 and map DSCP 26 to it
  for sw in sw1 sw2 sw3 sw4; do
    for p in Ethernet0 Ethernet4 Ethernet8; do nd "$sw" mira-cli config interface pfc priority $p 3 on >/dev/null; done
  done
  for h in h1 h2 h3 h4; do
    nd "$h" mira-dcb pfc set dev eth1 prio-pfc 3:on && nd "$h" mira-dcb app add dev eth1 dscp-prio 26:3 \
      || echo "WARN: mira-dcb setup failed on $h"
  done
}
# bash 3.2 (macOS) has no associative arrays: ME_h1 etc. plus indirect expansion
# shellcheck disable=SC2034 # read through indirect expansion in me() and peer()
ME_h1=10.0.1.1 ME_h2=10.0.2.1 ME_h3=10.0.3.1 ME_h4=10.0.4.1
# shellcheck disable=SC2034 # read through indirect expansion in peer()
PEER_h1=10.0.3.1 PEER_h2=10.0.4.1 PEER_h3=10.0.1.1 PEER_h4=10.0.2.1
me() { local v=ME_$1; echo "${!v}"; }
peer() { local v=PEER_$1; echo "${!v}"; }
# One RDMA CM port per flow (the client's number: h1 18511 ... h4 18514), so a host's own client never uses the port its
# server listens on: with one shared port, a connection that arrives while the host's own client is connected can be
# rejected ("RDMA CM REJECTED", client exits) and the missing flow breaks the cycle.
# shellcheck disable=SC2034 # read through indirect expansion in cport()
PORT_h1=18511 PORT_h2=18512 PORT_h3=18513 PORT_h4=18514
# shellcheck disable=SC2034 # read through indirect expansion in peerh()
PEERH_h1=h3 PEERH_h2=h4 PEERH_h3=h1 PEERH_h4=h2
peerh() { local v=PEERH_$1; echo "${!v}"; }
cport() { local v=PORT_$1; echo "${!v}"; }         # port of the flow h sends
sport() { cport "$(peerh "$1")"; }                  # port h's server listens on (its peer's flow)
# listening <host>: the host's server has an rdma_cm listener (cm_id in state LISTEN on its port). A client whose REQ
# arrives before that is rejected ("invalid service id", RDMA_CM_EVENT_REJECTED), so no client starts before it.
listening() { nd "$1" sh -c "rdma res show cm_id | grep -q 'state LISTEN .*src-addr $(me "$1"):$(sport "$1") '" 2>/dev/null; }
# wait_listen <host...>: poll (0.2 s, at most 5 s per host) until each host's server listens
wait_listen() {
  local h k
  for h in "$@"; do
    for ((k = 0; k < 25; k++)); do listening "$h" && break; sleep 0.2; done
    ((k < 25)) || echo "WARN: server on $h not listening after 5 s"
  done
}
start_servers() { # <seconds>
  for h in h1 h2 h3 h4; do
    nd "$h" sh -c "pkill -x ib_write_bw; true"
    dk exec -d "$(n "$h")" sh -c "stdbuf -oL ib_write_bw -R -F -D $1 -p $(sport $h) -d \$(mira-dev) --bind_source_ip=$(me $h) </dev/null >/tmp/srv.log 2>&1"
  done
  wait_listen h1 h2 h3 h4
}
# cliok <host> <tag>: the host's client runs and has exchanged addresses with its server ("remote address" printed, output
# line-buffered). A connected RC QP alone is not enough: a client can connect to a server that is still stuck on an
# earlier, rejected attempt, and then never sends.
cliok() { nd "$1" sh -c "pgrep -f 'ib_write_b[w] .* -T 104' >/dev/null && grep -q 'remote address' /root/results/$2_$1.txt" 2>/dev/null; }
# start_clients <seconds> <tag> [hosts]: one at a time (default h1 h2 h3 h4). A client counts as started when it has
# exchanged addresses with its server and still runs 2 s later: a CM request delayed behind the saturated ring can be
# rejected ("RDMA CM REJECTED"), the client exits, and that flow would be missing from the cycle (the ring then flows
# instead of deadlocking). On failure the peer's server and the client are restarted (up to 3 tries).
start_clients() {
  local h k try ok
  for h in ${3:-h1 h2 h3 h4}; do
    ok=1
    for try in 1 2 3; do
      dk exec -d "$(n "$h")" sh -c "timeout $(($1 + 60)) stdbuf -oL ib_write_bw -R -F -D $1 -T 104 -u 16 -p $(cport "$h") -d \$(mira-dev) --bind_source_ip=$(me "$h") $(peer "$h") </dev/null >/root/results/$2_$h.txt 2>&1; echo \"client exit status \$?\" >>/root/results/$2_$h.txt"
      for ((k = 0; k < 20; k++)); do
        sleep 1
        nd "$h" pgrep -f 'ib_write_b[w] .* -T 104' >/dev/null 2>&1 || break
        if cliok "$h" "$2"; then
          sleep 2
          cliok "$h" "$2" && ok=0
          break
        fi
      done
      ((ok == 0)) && break
      echo "WARN: client on $h did not start (try $try), restarting its server and the client"
      nd "$h" sh -c "pkill -f 'ib_write_b[w] .* -T 104'; true"
      nd "$(peerh "$h")" sh -c "pkill -f 'ib_write_b[w] -R -F -D [0-9]+ -p [0-9]+ -d [^ ]+ --bind_source_ip=[0-9.]+\$'; true"
      dk exec -d "$(n "$(peerh "$h")")" sh -c "stdbuf -oL ib_write_bw -R -F -D $1 -p $(sport "$(peerh "$h")") -d \$(mira-dev) --bind_source_ip=$(me "$(peerh "$h")") </dev/null >/tmp/srv.log 2>&1"
      wait_listen "$(peerh "$h")"
      sleep "$try" # short backoff
    done
    ((ok == 0)) || echo "WARN: client on $h never started"
  done
}
# txq3 <sw>: tx_bytes of queue 3 on Ethernet4
txq3() { nd "$1" sh -c "mira-cli show queue counters Ethernet4 --json | jq '[.ports[0].queues[] | select(.queue == 3)][0].tx_bytes'"; }
# settle_stall <max s>: wait until sw1's ring queue sends under 1% of the ring rate for a second (at least 3 s)
settle_stall() {
  local a b i lim=$((RING_SPEED * 125000 / 100))
  a=$(txq3 sw1)
  for ((i = 1; i <= $1; i++)); do
    sleep 1; b=$(txq3 sw1)
    ((i >= 3 && ${b:-0} - ${a:-0} < lim)) && break
    a=$b
  done
  echo "settled after ${i}s"
}
# settle_flow <max s>: wait until sw1's ring queue sends over 10% of the ring rate for a second
settle_flow() {
  local a b i lim=$((RING_SPEED * 125000 / 10))
  a=$(txq3 sw1)
  for ((i = 1; i <= $1; i++)); do
    sleep 1; b=$(txq3 sw1)
    ((${b:-0} - ${a:-0} > lim)) && break
    a=$b
  done
  echo "flowing after ${i}s"
}
# series <sw> <n>: tx_bytes of queue 3 on Ethernet4, n+1 samples one second apart (one exec on the switch, so the spacing
# is exact); prints them on one line
series() {
  nd "$1" sh -c "i=0; while [ \$i -le $2 ]; do mira-cli show queue counters Ethernet4 --json | jq -r '[.ports[0].queues[] | select(.queue == 3)][0].tx_bytes'; [ \$i -lt $2 ] && sleep 1; i=\$((i + 1)); done" | tr '\n' ' '
}
# live_stats <series>: "<samples with tx growth> <samples> <total bytes> <deltas in kB, comma separated>"
live_stats() {
  awk '{ for (i = 2; i <= NF; i++) { d = $i - $(i - 1); n++; if (d > 0) l++; t += d; s = s (i > 2 ? "," : "") sprintf("%.0f", d / 1000) }
         print l + 0, n + 0, t + 0, s }' <<<"$1"
}
# drain <max s>: wait until no queue of any switch holds bytes
drain() {
  local i sw d x
  for ((i = 0; i < $1; i++)); do
    d=0
    for sw in sw1 sw2 sw3 sw4; do
      x=$(nd "$sw" sh -c "mira-cli show queue counters --json | jq '[.ports[].queues[].depth_bytes] | add'")
      d=$((d + ${x:-1}))
    done
    ((d == 0)) && return 0
    sleep 1
  done
  echo "WARN: $d bytes still queued after ${1}s"
}
# rxe_counters <label>: RC timeout/retry counters of every host (informational: nonzero local_ack_timeout_err in A or C
# would mean the -u timeout is shorter than a stall on the path)
# shellcheck disable=SC2016 # $(mira-dev) is expanded inside the host
rxe_counters() {
  local h
  echo "rxe counters ($1):"
  for h in h1 h2 h3 h4; do
    echo "  $h: $(nd $h sh -c 'rdma statistic show link $(mira-dev)/1' | tr -s ' ' | grep -oE '(local_ack_timeout_err|completer_retry_err|duplicate_request|out_of_sequence) [0-9]+' | tr '\n' ' ')"
  done
}
# evid <label>: with G4_EVID=<dir>, keep evidence there: full rxe statistics per host, kernel messages with a status, and every client's output
evid() {
  [[ -n "${G4_EVID:-}" ]] || return 0
  mkdir -p "$G4_EVID"
  local h
  for h in h1 h2 h3 h4; do
    # shellcheck disable=SC2016 # $(mira-dev) is expanded inside the host
    nd $h sh -c 'rdma statistic show link $(mira-dev)/1' >"$G4_EVID/$1_rdma_$h.txt" 2>&1
    nd $h sh -c "dmesg | grep -i 'status = '" >"$G4_EVID/$1_dmesg_$h.txt" 2>&1
    # shellcheck disable=SC2016 # $f is expanded inside the host
    nd $h sh -c 'for f in /root/results/*_'"$h"'.txt; do echo "== $f"; cat $f; done' >"$G4_EVID/$1_clients_$h.txt" 2>&1
  done
}
stop_flows() { for h in h1 h2 h3 h4; do nd "$h" sh -c "pkill -x ib_write_bw; true"; done; }

echo "=== g4 deadlock: $ARCH via '$DOCKER', port speed ${SPEED} Mb/s, lab $LAB ==="
destroy
if ! clab deploy >"$OUT/deploy" 2>&1; then
  tail -20 "$OUT/deploy"; echo "FAIL  deploy"; exit 1
fi
ready=1
for ((i = 0; i < 150; i++)); do
  ok=0
  for sw in sw1 sw2 sw3 sw4; do nd "$sw" mira-cli show version >/dev/null 2>&1 || ok=1; done
  for h in h1 h2 h3 h4; do nd "$h" ping -c1 -W1 "$(peer $h)" >/dev/null 2>&1 || ok=1; done
  if ((ok == 0)); then ready=0; break; fi
  sleep 1
done
check "lab ready (swd up on sw1..sw4, every host reaches its peer over the ring)" "$ready" "after ${i}s"
if ((ready != 0)); then exit 1; fi
prep
for sw in sw1 sw2 sw3 sw4; do nd "$sw" mira-cli clear counters >/dev/null; done

# --- A. PFC only: deadlock -------------------------------------------------------------------------------------------
echo "--- A. clockwise routing, PFC on, no watchdog"
start_servers 150
start_clients 150 a
settle_stall "$SETTLE"
for sw in sw1 sw2 sw3 sw4; do eval "A0_$sw=\"\$(snap $sw)\""; done
A_SER=$(series sw1 "$WIN") # sw1's per-second samples during the window (the window is WIN s)
for sw in sw1 sw2 sw3 sw4; do eval "A1_$sw=\"\$(snap $sw)\""; done
stalled=0
for sw in sw1 sw2 sw3 sw4; do
  dtx=$(( $(f "$(ind A1_$sw)" 1) - $(f "$(ind A0_$sw)" 1) )); dpause=$(( $(f "$(ind A1_$sw)" 2) - $(f "$(ind A0_$sw)" 2) ))
  drx=$(( $(f "$(ind A1_$sw)" 3) - $(f "$(ind A0_$sw)" 3) )); depth=$(f "$(ind A1_$sw)" 4)
  echo "$sw Ethernet4 q3: tx ${dtx} B in ${WIN}s = $(pct "$dtx" "$CAP")% of capacity, paused $(pct "$dpause" "$((WIN * 1000000))")% of the window, pfc_rx +${drx}, depth ${depth} B"
  ok=$(awk -v t="$(pct "$dtx" "$CAP")" -v p="$(pct "$dpause" "$((WIN * 1000000))")" -v d="$depth" 'BEGIN{exit !(t < 2 && p >= 80 && d > 0)}'; echo $?)
  stalled=$((stalled + ok))
done
echo "sw1 Ethernet4 q3 per-second tx (kB), deadlock: $(live_stats "$A_SER" | awk '{print $4 "  live samples " $1 "/" $2}')"
check "A: deadlock: all four ring egress queues stalled (tx < 2%), paused >= 80% of the window, bytes held" "$stalled" "ports not stalled: ${stalled}"

rxe_counters "after A, before the watchdog"
evid afterA
# --- B. Watchdog on sw1 -----------------------------------------------------------------------------------------------
echo "--- B. PFC watchdog (drop) on sw1"
nd sw1 mira-cli config pfcwd start --action drop --detection-time 200 --restoration-time 200 >/dev/null
for ((i = 0; i < 10; i++)); do (($(wd sw1 storms) > 0)) && break; sleep 1; done
sleep 4 # the RC flows recover by retransmission after the first drops
# Liveness (D39): the watchdog breaks the cycle and the cycle re-forms (200 ms storm/restore), so the rate is bursty, not
# steady. A deadlock sends 0 in every second; a live queue grows in most seconds.
BSEC=20
B_SER=$(series sw1 "$BSEC")
read -r live nsamp dtx bser <<<"$(live_stats "$B_SER")"
CAPB=$((BSEC * CAP / WIN))
storms=$(wd sw1 storms); dpk=$(wd sw1 drop_pkts)
echo "sw1 Ethernet4 q3 per-second tx (kB): ${bser}"
echo "sw1 Ethernet4 q3: live samples ${live}/${nsamp} = $(pct "$live" "$nsamp")%, tx ${dtx} B in ${BSEC}s = $(pct "$dtx" "$CAPB")% of capacity (information), storms=${storms} restorations=$(wd sw1 restorations) dropped_pkts=${dpk}"
check "B: watchdog detected a storm (>= 1) and dropped packets" \
  "$(rc "${storms:-0}" -ge 1 -a "${dpk:-0}" -gt 0)" "storms=${storms} drop_pkts=${dpk}"
check "B: queue alive (tx grew in >= 60% of 1 s samples over ${BSEC} s; a deadlock sends 0 in every sample)" \
  "$(awk -v l="$live" -v n="$nsamp" 'BEGIN{exit !(n > 0 && l / n >= 0.6)}'; echo $?)" "${live}/${nsamp} samples"

# --- C. Fixed routing, watchdog off -----------------------------------------------------------------------------------
echo "--- C. routing without the sw4-sw1 link, watchdog off"
stop_flows
rxe_counters "after B, before C"
evid beforeC
drain 10
nd sw1 mira-cli config pfcwd stop >/dev/null
nd sw2 ip route replace 10.0.1.0/24 via 10.1.12.1
nd sw3 sh -c "ip route replace 10.0.1.0/24 via 10.1.23.1; ip route replace 10.0.2.0/24 via 10.1.23.1"
nd sw4 sh -c "for k in 1 2 3; do ip route replace 10.0.\$k.0/24 via 10.1.34.1; done"
for sw in sw1 sw2 sw3 sw4; do nd "$sw" mira-cli clear counters >/dev/null; done
# Only h1's flow crosses sw1 Ethernet4 now, and it starts last, so its run covers the sample: about 10 s from its start
# (flowing within 8 s, then the window), plus margin. Every flow must also end with a bandwidth result.
RUN=20
start_servers "$RUN"
start_clients "$RUN" c "h2 h3 h4 h1"
settle_flow 8
C0=$(snap sw1); sleep "$WIN"; C1=$(snap sw1)
dtx=$(( $(f "$C1" 1) - $(f "$C0" 1) ))
echo "sw1 Ethernet4 q3: tx ${dtx} B in ${WIN}s = $(pct "$dtx" "$CAP")% of capacity"
check "C: no deadlock: traffic flows (tx > 10% of capacity) with the watchdog off" \
  "$(awk -v t="$(pct "$dtx" "$CAP")" 'BEGIN{exit !(t > 10)}'; echo $?)" "$(pct "$dtx" "$CAP")%"
for ((i = 0; i < RUN + 30; i++)); do # wait for the -D runs to end and write their results
  busy=0
  for h in h1 h2 h3 h4; do nd "$h" pgrep -f 'ib_write_b[w] .* -T 104' >/dev/null 2>&1 && busy=1; done
  ((busy == 0)) && break
  sleep 1
done
done_all=0
for h in h1 h2 h3 h4; do
  nd "$h" cat "/root/results/c_$h.txt" >"$OUT/c_$h" 2>/dev/null
  v=$(bw "$OUT/c_$h"); echo "flow $h -> $(peer $h): ${v} MB/s"
  awk -v v="$v" 'BEGIN{exit !(v > 0)}' || done_all=$((done_all + 1))
done
for h in h1 h2 h3 h4; do echo "client $h: $(nd $h sh -c "grep -E 'Failed status|client exit' /root/results/c_$h.txt" | tr '\n' ' ')"; done
rxe_counters "after C"
evid afterC
check "C: all four flows completed with a bandwidth result" "$done_all" "flows without result: ${done_all}"

echo
if ((FAILS == 0)); then echo "g4-deadlock ($ARCH): PASS"; else echo "g4-deadlock ($ARCH): FAIL ($FAILS failed checks)"; fi
destroy
left=$(dk ps -a --filter "label=containerlab=$LAB" -q | wc -l | tr -d ' ')
[[ "$left" == 0 ]] || { echo "WARN: $left containers left for $LAB"; FAILS=$((FAILS + 1)); }
exit $((FAILS > 0))
