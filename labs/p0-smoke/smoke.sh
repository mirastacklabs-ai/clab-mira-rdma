#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# P0 smoke test: ib_write_bw and ib_send_lat between two mira-host containers, over rxe then siw.
# Env: DOCKER (default "docker --context colima-mira"), MODES (default "rxe siw"), CLAB_IMAGE.
set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")" || exit 1
HERE="$PWD"
DOCKER="${DOCKER:-docker --context colima-mira}"
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
MODES="${MODES:-rxe siw}"
LAB=p0-smoke
TOPO=p0-smoke.clab.yml
LOG="$(mktemp)"
# A fresh containerlab lab directory per run: smoke-all runs this script for both lab VMs at once from the same
# checkout, and containerlab deletes and recreates its lab directory on deploy (the runs would delete each other's).
RUN="$(mktemp -d "$HERE/.run.XXXXXX")" || exit 1

# shellcheck disable=SC2086 # DOCKER is intentionally word-split ("docker --context x")
dk() { $DOCKER "$@"; }

clab() {
  dk run --rm --privileged --network host --pid host -e MIRA_RDMA -e CLAB_LABDIR_BASE="$RUN" \
    -v /var/run/docker.sock:/var/run/docker.sock \
    -v "$HERE":"$HERE" -w "$HERE" "$CLAB_IMAGE" containerlab "$@"
}

destroy() { clab destroy -t "$TOPO" --cleanup >/dev/null 2>&1 || true; }
trap 'destroy; rm -f "$LOG"; rm -rf "$RUN"' EXIT

# Name of the RDMA device attached to eth1 in the given container (devices are shared across netns,
# but only the local one shows a netdev). Prints nothing if absent.
own_dev() { dk exec "$1" rdma link show 2>/dev/null | awk '$NF == "eth1" {sub("/.*","",$2); print $2; exit}'; }

# bash 3.2 (macOS) has no associative arrays: run_mode sets these globals and appends to SUMMARY.
SUMMARY=()
RC=0
BW=0 LAT=0 RES=""

run_mode() {
  BW=0 LAT=0 RES=""
  local mode=$1 n1="clab-$LAB-h1" n2="clab-$LAB-h2" out dev1="" dev2="" i
  echo "=== MIRA_RDMA=$mode ==="
  destroy
  if ! MIRA_RDMA=$mode clab deploy -t "$TOPO" --reconfigure >"$LOG" 2>&1; then
    tail -20 "$LOG"; RES="FAIL (deploy)"; return
  fi
  # Device names are chosen by mira-host-init; discover each host's own device (the one on its eth1).
  for ((i = 0; i < 60; i++)); do
    dev1=$(own_dev "$n1"); dev2=$(own_dev "$n2")
    if [[ -n "$dev1" && -n "$dev2" && "$dev1" != "$dev2" ]] \
       && dk exec "$n1" test -e /dev/infiniband/rdma_cm 2>/dev/null \
       && dk exec "$n2" test -e /dev/infiniband/rdma_cm 2>/dev/null \
       && dk exec "$n2" ping -c1 -W1 10.0.0.1 >/dev/null 2>&1; then break; fi
    sleep 1
  done
  if ((i == 60)); then RES="FAIL (devices/link not ready)"; dk logs "$n1" 2>&1 | tail -5; return; fi

  echo "devices: h1=$dev1 h2=$dev2"
  # Server on h1 (bound), client on h2.
  dk exec -d "$n1" sh -c "ib_write_bw -R -F --bind_source_ip=10.0.0.1 -d $dev1 >/tmp/bw.srv 2>&1"
  sleep 2
  out=$(dk exec "$n2" timeout 60 ib_write_bw -R -F --bind_source_ip=10.0.0.2 -d "$dev2" 10.0.0.1 2>&1) || true
  echo "$out" | tail -8
  # Result row: #bytes #iterations BW peak MB/s BW average MB/s MsgRate
  BW=$(awk '$1 ~ /^[0-9]+$/ && NF >= 5 && $4 ~ /^[0-9.]+$/ {v=$4} END{print v+0}' <<<"$out")

  dk exec -d "$n1" sh -c "ib_send_lat -R -F --bind_source_ip=10.0.0.1 -d $dev1 >/tmp/lat.srv 2>&1"
  sleep 2
  out=$(dk exec "$n2" timeout 60 ib_send_lat -R -F --bind_source_ip=10.0.0.2 -d "$dev2" 10.0.0.1 2>&1) || true
  echo "$out" | tail -6
  # Columns: bytes iters t_min t_max t_typical t_avg ...
  LAT=$(awk '$1 ~ /^[0-9]+$/ && NF >= 8 && $3 ~ /^[0-9.]+$/ {v=$6} END{print v+0}' <<<"$out")

  if awk -v b="$BW" 'BEGIN{exit !(b > 0)}'; then RES=PASS; else RES="FAIL (no bandwidth)"; fi
  destroy
}

for m in $MODES; do
  run_mode "$m"
  SUMMARY+=("$(printf '%-4s %-22s write_bw avg %s MB/s, send_lat avg %s us' "$m" "$RES" "$BW" "$LAT")")
  [[ "$RES" == PASS ]] || RC=1
done

echo
echo "=== P0 smoke summary ==="
printf '%s\n' "${SUMMARY[@]}"
((RC == 0)) && echo "PASS" || echo "FAIL"
exit "$RC"
