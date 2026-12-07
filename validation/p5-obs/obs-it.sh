#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# obs-it (P5 spec section 8, D67): start M3 with telemetry (VictoriaMetrics + Grafana) under a unique name, run a
# 2-into-1 RDMA incast with PFC on, and assert through the Grafana API on 127.0.0.1 (datasource proxy, the path the
# user sees): scrape targets up, host exporter sources up, PFC series moving, five dashboards and one Canvas connection
# per link, and `mira lab panel` /api/status. One line per assertion, then `OK obs-it` or `FAIL obs-it`.
# Env: MIRA_ARCH (aarch64|x86_64, default aarch64), DOCKER (default "docker --context colima-mira[-amd64]"),
#      MIRA_BIN (the mira binary; default cli/bin/mira-<os>-<arch>), DUR (incast seconds, default 40),
#      MIRA_HOST_IMAGE, MIRA_SWITCH_IMAGE (default :dev), CLAB_IMAGE (backup cleanup), UP_WAIT (seconds, default 60).
set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../.." || exit 1
ROOT="$PWD"
ARCH="${MIRA_ARCH:-aarch64}"
case "$ARCH" in
  aarch64) CTX=colima-mira ;;
  x86_64) CTX=colima-mira-amd64 ;;
  *) echo "obs-it: unknown MIRA_ARCH $ARCH" >&2; exit 2 ;;
esac
DOCKER="${DOCKER:-docker --context $CTX}"
# the context mira must use is the one DOCKER names
case "$DOCKER" in *"--context "*) CTX="${DOCKER#*--context }"; CTX="${CTX%% *}" ;; esac
case "$(uname -s)" in Darwin) HOS=darwin ;; *) HOS=linux ;; esac
case "$(uname -m)" in x86_64 | amd64) HARCH=amd64 ;; *) HARCH=arm64 ;; esac
MIRA="${MIRA_BIN:-$ROOT/cli/bin/mira-$HOS-$HARCH}"
DUR="${DUR:-40}"
UP_WAIT="${UP_WAIT:-60}"
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
export MIRA_HOST_IMAGE="${MIRA_HOST_IMAGE:-ghcr.io/mirastacklabs-ai/mira-host:dev}"
export MIRA_SWITCH_IMAGE="${MIRA_SWITCH_IMAGE:-ghcr.io/mirastacklabs-ai/mira-switch:dev}"
case "$CTX" in
  colima-mira) GPORT=13000 ;;
  colima-mira-amd64) GPORT=13001 ;;
  *) GPORT=13002 ;;
esac
GPORT="${MIRA_GRAFANA_PORT:-$GPORT}"
GRAF="http://127.0.0.1:$GPORT"
LAB="obsit${ARCH:0:1}$$"
LABID=m3-pfc-lossless
FAILS=0
PANEL_PID=""
T_START=$(date +%s)
TMP="$(mktemp -d "${TMPDIR:-/tmp}/obs-it.XXXXXX")"

# shellcheck disable=SC2086 # DOCKER is intentionally word-split ("docker --context x")
dk() { $DOCKER "$@"; }
mira() { local sub=$1; shift; "$MIRA" lab "$sub" "$@" --context "$CTX" --no-color; } # mira <lab-subcommand> [args]
n() { echo "clab-$LAB-$1"; }
hx() { local h=$1; shift; dk exec "$(n "$h")" "$@"; }

ok() { echo "ok $1${2:+ ($2)}"; }
bad() { echo "FAIL $1: $2"; FAILS=$((FAILS + 1)); }

# shellcheck disable=SC2329 # invoked by the trap
cleanup() { # every exit path: kill the panel, destroy the lab, and verify nothing is left
  local rc=$? left ids
  [[ -z "$PANEL_PID" ]] || kill "$PANEL_PID" >/dev/null 2>&1
  if [[ "$(mira status --json 2>/dev/null | jq -r '.name // ""' 2>/dev/null)" == "$LAB" ]]; then
    mira stop --force >"$TMP/stop.log" 2>&1 || true # only our own lab (state is one per context)
  fi
  ids=$(dk ps -a -q --filter "label=containerlab=$LAB")
  if [[ -n "$ids" ]]; then # backup: containerlab destroy, then remove by label (as rp-it does)
    local lab_dir
    lab_dir=$(find "${MIRA_HOME:-$HOME/.mira}/labs" -maxdepth 2 -name '*.clab.yml' -path "*$LAB*" 2>/dev/null | head -1)
    if [[ -n "$lab_dir" ]]; then
      dk run --rm --privileged --network host --pid host -v /var/run/docker.sock:/var/run/docker.sock \
        -v "$(dirname "$lab_dir")":"$(dirname "$lab_dir")" -w "$(dirname "$lab_dir")" \
        "$CLAB_IMAGE" containerlab destroy -t "$lab_dir" --cleanup >/dev/null 2>&1 || true
    fi
    ids=$(dk ps -a -q --filter "label=containerlab=$LAB")
    # shellcheck disable=SC2086 # ids is a list of container ids
    [[ -z "$ids" ]] || dk rm -f $ids >/dev/null 2>&1 || true
  fi
  left=$(dk ps -a -q --filter "label=containerlab=$LAB" | wc -l | tr -d ' ')
  if [[ "$left" != 0 ]]; then echo "FAIL cleanup: $left containers left for $LAB"; rc=1; fi
  rm -rf "$TMP"
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# q <promql>: instant query through the Grafana datasource proxy; prints the raw JSON
q() {
  curl -fsS --max-time 10 -G "$GRAF/api/datasources/proxy/uid/mira-vm/api/v1/query" --data-urlencode "query=$1" 2>/dev/null
}
# qmax <promql>: the largest sample value of the result (0 when empty)
qmax() { q "$1" | jq -r '[.data.result[]?.value[1] | tonumber] | max // 0' 2>/dev/null || echo 0; }
# qcount <promql>: number of series in the result
qcount() { q "$1" | jq -r '.data.result | length' 2>/dev/null || echo 0; }
# gt <a> <b>: a > b (floats)
gt() { awk -v a="${1:-0}" -v b="$2" 'BEGIN{exit !(a > b)}'; }

echo "=== obs-it: $ARCH via '$DOCKER', mira $MIRA, lab $LAB, grafana $GRAF ==="
if [[ ! -x "$MIRA" ]]; then echo "FAIL obs-it: mira binary $MIRA not found (set MIRA_BIN)"; exit 1; fi
if [[ -n "$(dk ps -a -q --filter "label=containerlab=$LAB")" ]]; then echo "FAIL obs-it: lab name $LAB in use"; exit 1; fi

# --- 1. start (telemetry on by default) -------------------------------------------------------------------------------
if ! mira start "$LABID" --name "$LAB" >"$TMP/start.log" 2>&1; then
  tail -20 "$TMP/start.log"; echo "FAIL start: mira start"; echo "FAIL obs-it"; exit 1
fi
ok "start" "$(($(date +%s) - T_START))s"

# --- 2. incast: PFC on for priority 3 (the solution's task 2 setup), then h1 and h2 write into h3 ------------------------
# leaf1 ports: Ethernet0 (h1) Ethernet4 (h2) Ethernet8 (h3) Ethernet12 (h4)
for p in Ethernet0 Ethernet4 Ethernet8 Ethernet12; do hx leaf1 mira-cli config interface pfc priority "$p" 3 on >/dev/null 2>&1; done
for h in h1 h2 h3 h4; do
  hx "$h" sh -c 'mira-dcb pfc set dev eth1 prio-pfc 3:on && mira-dcb app add dev eth1 dscp-prio 26:3' >/dev/null 2>&1
done
hx leaf1 mira-cli clear counters >/dev/null 2>&1
for p in 18515 18516; do
  hx h3 sh -c "ib_write_bw -R -F -D $DUR -q 4 -d \$(mira-dev) --bind_source_ip=10.0.3.1 -p $p </dev/null >/tmp/obs_srv_$p.log 2>&1 &" >/dev/null 2>&1
done
sleep 2
T_INCAST=$(date +%s)
for c in "h1 10.0.1.1 18515" "h2 10.0.2.1 18516"; do
  read -r ch cip cport <<<"$c"
  dk exec -d "$(n "$ch")" sh -c "ib_write_bw -R -F -D $DUR -q 4 -T 104 -d \$(mira-dev) --bind_source_ip=$cip -p $cport 10.0.3.1 >/tmp/obs_cli.log 2>&1"
done

# --- 3a. up == 1 for every scrape target -------------------------------------------------------------------------------
NODES=$(dk ps --filter "label=containerlab=$LAB" --format '{{.Names}}' | grep -vcE -- "-(vm|grafana)$")
deadline=$(($(date +%s) + UP_WAIT))
UPN=0 ALLN=0
while :; do
  UPN=$(qcount 'up == 1'); ALLN=$(qcount 'up')
  [[ "$UPN" == "$NODES" && "$ALLN" == "$NODES" ]] && break
  (($(date +%s) >= deadline)) && break
  sleep 2
done
if [[ "$UPN" == "$NODES" && "$ALLN" == "$NODES" ]]; then ok "up" "$UPN of $NODES targets up"
else bad "up" "up==1 on $UPN of $ALLN targets, expected all of $NODES (waited ${UP_WAIT}s; is grafana answering on $GRAF?)"; fi

# --- 3b. host exporter pfc source up on every host ----------------------------------------------------------------------
HOSTS=$(dk ps --filter "label=containerlab=$LAB" --format '{{.Names}}' | grep -cE -- "-h[0-9]+$")
deadline=$(($(date +%s) + 30))
PFCUP=0
while :; do
  PFCUP=$(qcount 'mira_host_exporter_source_up{source="pfc"} == 1')
  [[ "$PFCUP" == "$HOSTS" ]] && break
  (($(date +%s) >= deadline)) && break
  sleep 2
done
if [[ "$PFCUP" == "$HOSTS" && "$HOSTS" -gt 0 ]]; then ok "host-exporter-pfc" "source_up{pfc}=1 on $PFCUP hosts"
else bad "host-exporter-pfc" "source_up{source=pfc}=1 on $PFCUP of $HOSTS hosts"; fi

# --- 3c. PFC series move during the incast ------------------------------------------------------------------------------
# XOFF is sent out of the ingress ports toward the senders (Ethernet0, Ethernet4); wait for it while the incast runs.
deadline=$(($(date +%s) + 45))
XOFF=0 HRX=0
while :; do
  XOFF=$(qmax 'increase(mira_pfc_tx_total{type="xoff"}[30s])')
  HRX=$(qmax 'increase(mira_host_pfc_rx_total[30s])')
  gt "$XOFF" 0 && gt "$HRX" 0 && break
  (($(date +%s) >= deadline)) && break
  sleep 3
done
XPORT=$(q 'increase(mira_pfc_tx_total{type="xoff"}[30s]) > 0' | jq -r '[.data.result[]?.metric | (.port // .interface // .ifname // "?")] | unique | join(",")' 2>/dev/null)
if gt "$XOFF" 0; then ok "pfc-xoff-tx" "increase(mira_pfc_tx_total{type=xoff}[30s]) max ${XOFF} on ${XPORT:-?}"
else bad "pfc-xoff-tx" "increase(mira_pfc_tx_total{type=\"xoff\"}[30s]) = ${XOFF} (no XOFF seen; incast not congesting?)"; fi
if gt "$HRX" 0; then ok "pfc-host-rx" "increase(mira_host_pfc_rx_total[30s]) max ${HRX}"
else bad "pfc-host-rx" "increase(mira_host_pfc_rx_total[30s]) = ${HRX}"; fi

# --- 3d. dashboards ------------------------------------------------------------------------------------------------------
SEARCH=$(curl -fsS --max-time 10 "$GRAF/api/search?tag=mira" 2>/dev/null || echo '[]')
NDASH=$(jq -r 'length' <<<"$SEARCH" 2>/dev/null || echo 0)
UIDS=$(jq -r '.[].uid' <<<"$SEARCH" 2>/dev/null | tr '\n' ' ')
if [[ "$NDASH" == 5 ]] && grep -q 'mira-topology' <<<"$UIDS"; then ok "dashboards" "5 provisioned: $UIDS"
else bad "dashboards" "/api/search?tag=mira lists $NDASH dashboards ($UIDS), expected 5 including mira-topology"; fi

# links in the lab: one `endpoints:` line per link in the lab topology
NLINKS=$(grep -c 'endpoints:' "$ROOT/labs/$LABID/$LABID.clab.yml")
TOPO=$(curl -fsS --max-time 10 "$GRAF/api/dashboards/uid/mira-topology" 2>/dev/null || echo '{}')
# every Canvas panel's connections (elements' connections arrays), summed
NCONN=$(jq -r '[.dashboard.panels[]? | select(.type == "canvas") | .options.root.elements[]? | (.connections // [])[]] | length' <<<"$TOPO" 2>/dev/null || echo 0)
if [[ "$NLINKS" -gt 0 && "$NCONN" == "$NLINKS" ]]; then ok "topology-links" "$NCONN canvas connections = $NLINKS links"
else bad "topology-links" "topology dashboard has $NCONN canvas connections, lab has $NLINKS links"; fi

# --- 3e. lab panel ---------------------------------------------------------------------------------------------------------
PPORT=13100
while (exec 3<>"/dev/tcp/127.0.0.1/$PPORT") 2>/dev/null; do PPORT=$((PPORT + 1)); done
"$MIRA" lab panel --no-open --port "$PPORT" --context "$CTX" --no-color >"$TMP/panel.log" 2>&1 & # not the mira() wrapper: $! must be the panel itself
PANEL_PID=$!
ST=""
for ((i = 0; i < 20; i++)); do
  ST=$(curl -fsS --max-time 5 -H "Host: 127.0.0.1:$PPORT" "http://127.0.0.1:$PPORT/api/status" 2>/dev/null) && break
  ST=""; kill -0 "$PANEL_PID" 2>/dev/null || break
  sleep 1
done
[[ -n "$ST" ]] || ST='{}'
PLAB=$(jq -r '.name // ""' <<<"$ST" 2>/dev/null)
PTASK=$(jq -r '.current_task // ""' <<<"$ST" 2>/dev/null)
if [[ "$PLAB" == "$LAB" && -n "$PTASK" ]]; then ok "panel" "/api/status on :$PPORT lab=$PLAB current_task=$PTASK"
else bad "panel" "/api/status on :$PPORT name='$PLAB' current_task='$PTASK' ($(tr '\n' ' ' <"$TMP/panel.log" | cut -c1-200))"; fi
kill "$PANEL_PID" >/dev/null 2>&1; PANEL_PID=""

# --- end: let the incast finish (processes die with their -D), then report ---------------------------------------------------------
EL=$(($(date +%s) - T_INCAST))
echo
if ((FAILS == 0)); then echo "OK obs-it ($ARCH, $(($(date +%s) - T_START))s, incast ${EL}s)"; else echo "FAIL obs-it ($ARCH, $FAILS failed assertions, $(($(date +%s) - T_START))s)"; fi
exit $((FAILS > 0))
