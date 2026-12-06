# SPDX-License-Identifier: Apache-2.0
# Shared helpers of the P4 golden scenarios g2 and g3 (sourced, not run). The caller sets, before sourcing:
#   NAME (script tag, e.g. g2), TOPO (topology file next to this script), NAME_VAR (env var the topology reads for the
#   lab name), WIN, SECS. Provides: ARCH, DOCKER, SPEED, LAB, OUT, FAILS, dk, clab, destroy (trap installed), nd, hx,
#   check, rc, switch counter readers, host DCQCN helpers, Jain.
# shellcheck shell=bash disable=SC2034

cd "$(dirname "${BASH_SOURCE[0]}")" || exit 1
HERE="$PWD"
ARCH="${MIRA_ARCH:-aarch64}"
case "$ARCH" in
  aarch64) DEF_DOCKER="docker --context colima-mira"; DEF_SPEED=1000; DEF_S=4; DEF_STALL=0; DEF_BOTTLE=""; DEF_POOL="" ;;
  # amd64: QEMU senders offer only ~96 Mb/s in total, so the bottleneck port runs at a quarter of the port speed (D35)
  x86_64) DEF_DOCKER="docker --context colima-mira-amd64"; DEF_SPEED=200; DEF_S=32; DEF_STALL=185; DEF_BOTTLE=1; DEF_POOL=83886 ;;
  *) echo "$NAME: unknown MIRA_ARCH $ARCH" >&2; exit 2 ;;
esac
DOCKER="${DOCKER:-$DEF_DOCKER}"
SPEED="${MIRA_PORT_SPEED:-$DEF_SPEED}"
[[ "$DEF_BOTTLE" == 1 ]] && DEF_BOTTLE=$((SPEED / 4))
BOTTLE="${BOTTLE-$DEF_BOTTLE}" # Mb/s of the bottleneck port ("" = unchanged); set BOTTLE= to disable
# D58: on amd64 the DCQCN goldens use the arm64-size ingress lossless pool (83886 B) in BOTH phases, so the XOFF depth (P/2)
# leaves room above Kmax (queue noise is in bytes, p4-dcqcn-tuning.md). POOL= (empty) keeps the arch default.
POOL="${POOL-$DEF_POOL}"
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
export MIRA_HOST_IMAGE="${MIRA_HOST_IMAGE:-ghcr.io/mirastacklabs-ai/mira-host:dev}"
export MIRA_SWITCH_IMAGE="${MIRA_SWITCH_IMAGE:-ghcr.io/mirastacklabs-ai/mira-switch:dev}"
export MIRA_DCQCN=on MIRA_DCQCN_TIME_SCALE="${MIRA_DCQCN_TIME_SCALE:-$DEF_S}" # D49: S per arch (T5 calibration)
export MIRA_DCQCN_STALL_MS="${MIRA_DCQCN_STALL_MS:-$DEF_STALL}" # D58: ACK stall allowance of the R_min floor (modelled)
LAB="$NAME-${ARCH//_/}-$$"
OUT="$(mktemp -d)"
FAILS=0

# shellcheck disable=SC2086 # DOCKER is intentionally word-split ("docker --context x")
dk() { $DOCKER "$@"; }
clab() {
  local act=$1 flag=--reconfigure
  [[ "$act" == destroy ]] && flag=--cleanup
  dk run --rm --privileged --network host --pid host -e "$NAME_VAR=$LAB" -e MIRA_PORT_SPEED="$SPEED" \
    -e MIRA_HOST_IMAGE -e MIRA_SWITCH_IMAGE -e MIRA_DCQCN -e MIRA_DCQCN_TIME_SCALE -e MIRA_DCQCN_STALL_MS \
    -v /var/run/docker.sock:/var/run/docker.sock -v "$HERE":"$HERE" -w "$HERE" \
    "$CLAB_IMAGE" containerlab "$act" -t "$TOPO" "$flag"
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
# ok_awk <awk condition>: prints 0 if the awk condition holds
ok_awk() { awk "BEGIN{exit !($1)}"; echo $?; }

check() { # check <name> <0 = ok, else fail> <detail>
  if [[ "$2" == 0 ]]; then echo "PASS  $1 ($3)"; else echo "FAIL  $1 ($3)"; FAILS=$((FAILS + 1)); fi
}

# --- switch readers (mira-cli JSON, jq runs in the switch) ---
# qdrops <sw> <port>: queue 3 drops (tail + WRED) of an egress port
# num <what>: pass a counter read through if it is a non-negative integer; otherwise print 0 and flag a read error,
# which numeric_check turns into a FAIL (a failed read must never make a "fewer than" check pass vacuously).
num() { local v; read -r v || true; if [[ "$v" =~ ^[0-9]+$ ]]; then echo "$v"; else echo "read error: $1 -> '$v'" >&2; touch "$OUT/read_error"; echo 0; fi; }
numeric_check() { local e=0; [[ -e "$OUT/read_error" ]] && e=1; check "all counter reads numeric" "$e" "a failed read counts as FAIL"; }
qdrops() { nd "$1" sh -c "mira-cli show queue counters $2 --json | jq -r '[.ports[0].queues[] | select(.queue == 3)][0] | (.drops.tail + .drops.wred)'" | num qdrops; }
# qmarks <sw> <port>: queue 3 ECN-marked packets
qmarks() { nd "$1" sh -c "mira-cli show queue counters $2 --json | jq -r '[.ports[0].queues[] | select(.queue == 3)][0].ecn_marked'"; }
# xoff_port <sw> <port>: PFC XOFF frames sent on a port for priority 3
xoff_port() { nd "$1" sh -c "mira-cli show pfc counters --json | jq -r '[.ports[] | select(.port == \"$2\") | .priorities[] | select(.priority == 3) | .pfc_tx_xoff] | add // 0'" | num xoff_port; }
# xoff_sum <sw>: PFC XOFF frames sent on all ports for priority 3
xoff_sum() { nd "$1" sh -c "mira-cli show pfc counters --json | jq -r '[.ports[].priorities[] | select(.priority == 3) | .pfc_tx_xoff] | add // 0'" | num xoff_sum; }
overflow_sum() { nd "$1" sh -c "mira-cli show priority-group watermark --json | jq -r '[.ports[].priority_groups[]? | select(.pg == 3) | .headroom_overflow] | add // 0'" | num overflow_sum; }
# per ingress port: pg 3 headroom peak bytes and overflow, as "Ethernet0=peakB/ovfN ..."
headroom_ports() { nd "$1" sh -c "mira-cli show priority-group watermark --json | jq -r '[.ports[] | .port as \$p | .priority_groups[]? | select(.pg == 3) | \"\(\$p)=\(.headroom_peak_bytes)B/ovf\(.headroom_overflow)\"] | join(\" \")'"; }
rxb() { nd "$1" sh -c "mira-cli show interfaces counters --json | jq -r '[.ports[] | select(.port == \"$2\")][0].rx_bytes'"; }
txb() { nd "$1" sh -c "mira-cli show interfaces counters --json | jq -r '[.ports[] | select(.port == \"$2\")][0].tx_bytes'"; }
# qwm <sw> <port>: queue 3 watermark (high-water mark since the last `clear watermarks`) and persistent peak, bytes
qwm() { nd "$1" sh -c "mira-cli show queue watermark $2 --json | jq -r '[.ports[0].queues[] | select(.queue == 3)][0].watermark_bytes'"; }
qpeak() { nd "$1" sh -c "mira-cli show queue watermark $2 --json | jq -r '[.ports[0].queues[] | select(.queue == 3)][0].peak_bytes'"; }
q0d() { nd "$1" sh -c "for p in \$(mira-cli show interfaces counters --json | jq -r '.ports[].port'); do mira-cli show queue counters \$p --json 2>/dev/null | jq -r '[.ports[0].queues[] | select(.queue == 0)][0] | (.drops.tail + .drops.wred)'; done | awk '{s += \$1} END {print s + 0}'"; }

# setup_switch <sw> <port> <mbps> <pool bytes>: one config reload of the default config: port speed (empty = unchanged)
# and ingress lossless pool size (empty = default). Do this before any other switch configuration: a reload replaces it.
setup_switch() {
  local f='.'
  [[ -z "$3" ]] || f="$f | .PORT.$2.speed=\"$3\""
  [[ -z "$4" ]] || f="$f | .BUFFER_POOL.ingress_lossless_pool={type:\"ingress\",mode:\"dynamic\",size:\"$4\"}"
  [[ "$f" != . ]] || return 0
  nd "$1" sh -c "jq '$f' /run/mira/config_db.default.json >/tmp/shape.json && mira-cli config reload /tmp/shape.json" >/dev/null
}

# --- host DCQCN helpers (flat JSON, parsed with sed: hosts have no guaranteed jq) ---
# hc <host> <key>: a `mira-dcqcn show counters -j` value (0 if unreadable)
hc() {
  local v
  v=$(nd "$1" mira-dcqcn -j show counters 2>/dev/null | grep -o "\"$2\":[0-9]*" | head -1 | cut -d: -f2)
  echo "${v:-0}"
}
dcqcn_on() { # dcqcn_on <np host> <rp host>...
  local h np=$1
  shift
  nd "$np" mira-dcqcn np enable 3 >/dev/null || return 1
  for h in "$@"; do nd "$h" mira-dcqcn rp enable 3 >/dev/null || return 1; done
}
dcqcn_off() { local h; for h in "$@"; do nd "$h" mira-dcqcn np disable 3 >/dev/null 2>&1; nd "$h" mira-dcqcn rp disable 3 >/dev/null 2>&1; done; }

# jain <a> <b> ...: Jain fairness index
jain() { awk -v list="$*" 'BEGIN{ k = split(list, v, " "); s = 0; q = 0; for (i = 1; i <= k; i++) { s += v[i]; q += v[i] * v[i] } if (q > 0) printf "%.3f", s * s / (k * q); else print 0 }'; }

# wait_ready <switch>... -- <host>...: until swd answers on every switch and every host reaches $RECV_IP
wait_ready() {
  local sw=() hs=() x i ready
  while [[ "$1" != -- ]]; do sw+=("$1"); shift; done
  shift
  hs=("$@")
  for ((i = 0; i < 120; i++)); do
    ready=0
    for x in "${sw[@]}"; do nd "$x" mira-cli show version >/dev/null 2>&1 || ready=1; done
    for x in "${hs[@]}"; do nd "$x" ping -c1 -W1 "$RECV_IP" >/dev/null 2>&1 || ready=1; done
    ((ready == 0)) && break
    sleep 1
  done
  READY_AFTER=$i
  return "$ready"
}

# agent_ready <host>...: mira-rpd answers on the socket (MIRA_DCQCN=on starts it in mira-host-init)
agents_ready() {
  local h i ok
  for ((i = 0; i < 60; i++)); do
    ok=0
    for h in "$@"; do nd "$h" mira-dcqcn -j show counters >/dev/null 2>&1 || ok=1; done
    ((ok == 0)) && return 0
    sleep 1
  done
  return 1
}

# dcb_setup <host>...: PFC on priority 3 and DSCP 26 -> priority 3 on the hosts
dcb_setup() {
  local h
  for h in "$@"; do
    nd "$h" mira-dcb pfc set dev eth1 prio-pfc 3:on && nd "$h" mira-dcb app add dev eth1 dscp-prio 26:3 \
      || echo "WARN: mira-dcb setup failed on $h"
  done
}

# --- one measured phase ---
# The caller sets SENDERS=("host ip port switch ingress-port" ...), RECV (host), RECV_IP, SECS, SETTLE, WIN and defines
# hook_clear (reset switch counters and watermarks), hook_begin and hook_end (snapshots around the window).
# run_phase fills WB[i] with the bytes sender i moved through its switch ingress port over ONE common window (D48),
# after the clients were started one at a time (D36/D38: a client that starts while the others saturate the fabric can
# wait tens of seconds in its RDMA CM handshake) and a settle time. PHASE_UP=0 if every flow started.
rx_of() { rxb "$1" "$2"; }
run_phase() {
  local i s h ip port sw sp before after pids=() b0=() b1=() p
  PHASE_UP=0
  nd "$RECV" sh -c "pkill -x ib_write_bw; true"
  for i in "${!SENDERS[@]}"; do
    read -r h ip port sw sp <<<"${SENDERS[$i]}"
    dk exec -d "$(n "$RECV")" sh -c "ib_write_bw -R -F -D $SECS -d \$(mira-dev) --bind_source_ip=$RECV_IP -p $port </dev/null >/tmp/s$port.log 2>&1"
  done
  sleep 2
  hook_clear
  for i in "${!SENDERS[@]}"; do
    read -r h ip port sw sp <<<"${SENDERS[$i]}"
    nd "$h" sh -c "timeout $((SECS + 40)) ib_write_bw -R -F -D $SECS -u 16 -T 104 -d \$(mira-dev) --bind_source_ip=$ip -p $port $RECV_IP 2>&1" >"$OUT/$1.$h" &
    pids+=($!)
    before=$(rx_of "$sw" "$sp")
    s=0
    for ((p = 0; p < 90; p++)); do
      sleep 1
      after=$(rx_of "$sw" "$sp")
      if ((after - before > 50000)); then s=1; break; fi
      before=$after
    done
    ((s == 1)) || { echo "WARN: $h did not start sending within 90 s"; PHASE_UP=1; }
  done
  sleep "$SETTLE"
  for i in "${!SENDERS[@]}"; do read -r h ip port sw sp <<<"${SENDERS[$i]}"; b0+=("$(rx_of "$sw" "$sp")"); done
  hook_begin
  sleep "$WIN"
  for i in "${!SENDERS[@]}"; do read -r h ip port sw sp <<<"${SENDERS[$i]}"; b1+=("$(rx_of "$sw" "$sp")"); done
  hook_end
  WB=()
  for i in "${!SENDERS[@]}"; do WB+=($((b1[i] - b0[i]))); done
  for i in "${!SENDERS[@]}"; do read -r h _ <<<"${SENDERS[$i]}"; nd "$h" pkill -x ib_write_bw; done
  wait "${pids[@]}" 2>/dev/null
  nd "$RECV" sh -c "pkill -x ib_write_bw; true"
}
# mbs <bytes>: MB/s over WIN
mbs() { awk -v w="$1" -v t="$WIN" 'BEGIN{printf "%.2f", w / t / 1048576}'; }

# rp_check <host>...: prints each sender's rp_unslotted / ect_set; returns 1 if a sender is not rate-limited (RP escape:
# rp_unslotted > 5% of ect_set, or no ECT-marked packets at all)
rp_check() {
  local h u e bad=0
  for h in "$@"; do
    u=$(hc "$h" rp_unslotted); e=$(hc "$h" ect_set)
    echo "[B] $h: rp_unslotted=$u ect_set=$e rp_rekeyed=$(hc "$h" rp_rekeyed)"
    ((e > 0 && u * 20 <= e)) || bad=1
  done
  return "$bad"
}

# cpu_ticks <host> <process name>: utime+stime (clock ticks, 100/s) summed over the processes of that name
cpu_ticks() { nd "$1" sh -c "t=0; for p in \$(pidof $2); do set -- \$(cut -d' ' -f14,15 /proc/\$p/stat); t=\$((t + \$1 + \$2)); done; echo \$t"; }
# cpu_snap <var prefix>: snapshot mira-rpd and ib_write_bw ticks of h1..h3 into <prefix>_<host>_<proc>
cpu_snap() { local h; for h in h1 h2 h3; do eval "$1_${h}_rpd=$(cpu_ticks $h mira-rpd)"; eval "$1_${h}_pt=$(cpu_ticks $h ib_write_bw)"; done; }
# cpu_report <tag>: % of one CPU over the window (needs cpu_snap c0 at the window start and c1 at its end)
cpu_report() {
  local h out="" r p
  for h in h1 h2 h3; do
    eval "r=\$((c1_${h}_rpd - c0_${h}_rpd)); p=\$((c1_${h}_pt - c0_${h}_pt))"
    out="$out $h: mira-rpd=$(awk -v t="$r" -v w="$WIN" 'BEGIN{printf "%.1f", t / w}')% ib_write_bw=$(awk -v t="$p" -v w="$WIN" 'BEGIN{printf "%.1f", t / w}')%;"
  done
  echo "[$1] CPU in window (% of one core):$out"
}
