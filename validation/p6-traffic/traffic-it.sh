#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# traffic-it (P6, spec section 10): every mira-traffic pattern once on a throwaway 4-host lossless fabric, in one lab VM.
# Functional, not a measurement: every rank exits 0, JCT > 0, the bytes per peer match the schedule, the mice latency
# statistics are present, and a missing rank ends the job on every other rank at once (no hang).
# Env: MIRA_ARCH (aarch64|x86_64, default aarch64), DOCKER (default "docker --context colima-mira[-amd64]"),
#      MIRA_PORT_SPEED (sim Mb/s; default 1000 on aarch64, 200 on x86_64, D26), SIZE (job size, default 8M / 2M),
#      MIRA_HOST_IMAGE, MIRA_SWITCH_IMAGE (default :dev), CLAB_IMAGE.
set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")" || exit 1
HERE="$PWD"
ARCH="${MIRA_ARCH:-aarch64}"
case "$ARCH" in
  aarch64) DEF_DOCKER="docker --context colima-mira"; DEF_SPEED=1000; DEF_SIZE=8M; DEF_S=4; DEF_STALL=0 ;;
  x86_64) DEF_DOCKER="docker --context colima-mira-amd64"; DEF_SPEED=200; DEF_SIZE=2M; DEF_S=32; DEF_STALL=185 ;;
  *) echo "traffic-it: unknown MIRA_ARCH $ARCH" >&2; exit 2 ;;
esac
DOCKER="${DOCKER:-$DEF_DOCKER}"
SPEED="${MIRA_PORT_SPEED:-$DEF_SPEED}"
SIZE="${SIZE:-$DEF_SIZE}"
export MIRA_DCQCN_TIME_SCALE="${MIRA_DCQCN_TIME_SCALE:-$DEF_S}" MIRA_DCQCN_STALL_MS="${MIRA_DCQCN_STALL_MS:-$DEF_STALL}"
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
export MIRA_HOST_IMAGE="${MIRA_HOST_IMAGE:-ghcr.io/mirastacklabs-ai/mira-host:dev}"
export MIRA_SWITCH_IMAGE="${MIRA_SWITCH_IMAGE:-ghcr.io/mirastacklabs-ai/mira-switch:dev}"
LAB="tit-${ARCH//_/}-$$"
HOSTS=10.0.1.1,10.0.2.1,10.0.3.1,10.0.4.1
ITERS=2
FAILS=0
TMP="$(mktemp -d "${TMPDIR:-/tmp}/traffic-it.XXXXXX")"

# shellcheck disable=SC2086 # DOCKER is intentionally word-split ("docker --context x")
dk() { $DOCKER "$@"; }
clab() {
  local act=$1 flag=--reconfigure
  [[ "$act" == destroy ]] && flag=--cleanup
  dk run --rm --privileged --network host --pid host -e TIT_NAME="$LAB" -e MIRA_PORT_SPEED="$SPEED" \
    -e MIRA_HOST_IMAGE -e MIRA_SWITCH_IMAGE -e MIRA_DCQCN_TIME_SCALE -e MIRA_DCQCN_STALL_MS \
    -v /var/run/docker.sock:/var/run/docker.sock -v "$HERE":"$HERE" -w "$HERE" \
    "$CLAB_IMAGE" containerlab "$act" -t traffic-it.clab.yml "$flag"
}
destroy() { # clab destroy, then remove any container of this lab by label
  clab destroy >/dev/null 2>&1 || true
  local ids
  ids=$(dk ps -a -q --filter "label=containerlab=$LAB")
  # shellcheck disable=SC2086 # ids is a list of container ids
  [[ -z "$ids" ]] || dk rm -f $ids >/dev/null 2>&1 || true
}
# shellcheck disable=SC2329 # invoked by the trap
cleanup() { # runs on every exit path, so an early exit can't leak a lab unreported
  local rc=$? left
  destroy; rm -rf "$TMP"
  left=$(dk ps -a -q --filter "label=containerlab=$LAB" | wc -l | tr -d ' ')
  [[ "$left" == 0 ]] || { echo "FAIL  $left containers left for $LAB"; rc=1; }
  exit "$rc"
}
trap cleanup EXIT

n() { echo "clab-$LAB-$1"; }
hx() { local h=$1; shift; dk exec "$(n "$h")" "$@"; }
check() { # check <name> <condition-result 0/1> <detail>
  if [[ "$2" == 0 ]]; then echo "PASS  $1 ($3)"; else echo "FAIL  $1 ($3)"; FAILS=$((FAILS + 1)); fi
}

# job <label> <pattern> <extra mira-traffic args...>: one process per rank (ranks 1..3 in the background, rank 0 in the
# foreground, as the lab does); the exit status of every rank lands in $TMP/<label>.rc<rank> (0 = all ranks exited 0).
JOB_RC=0
job() {
  local label=$1 pat=$2 r; shift 2
  JOB_RC=0
  for r in 1 2 3; do
    ( hx "h$((r + 1))" timeout 90 mira-traffic run --pattern "$pat" --rank "$r" --hosts "$HOSTS" "$@" >"$TMP/$label.log$r" 2>&1
      echo "$?" >"$TMP/$label.rc$r" ) &
  done
  hx h1 timeout 90 mira-traffic run --pattern "$pat" --rank 0 --hosts "$HOSTS" "$@" --out "/root/results/$label.json" >"$TMP/$label.log0" 2>&1
  echo "$?" >"$TMP/$label.rc0"
  wait
  for r in 0 1 2 3; do
    [[ "$(cat "$TMP/$label.rc$r" 2>/dev/null || echo 99)" == 0 ]] || JOB_RC=1
  done
}

# verify <label> <pattern> <size bytes>: JSON sanity of rank 0's file, run inside h1 (python3 is in the image)
verify() {
  dk exec -i "$(n h1)" python3 - "/root/results/$1.json" "$2" "$3" "$ITERS" <<'PY'
import json, sys
f, pat, size, iters = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
try:
    d = json.load(open(f))
except Exception as e:
    print("no JSON: %s" % e); sys.exit(1)
n = d.get("ranks", 0)
errs = []
if d.get("pattern") != pat: errs.append("pattern %s" % d.get("pattern"))
if n != 4: errs.append("ranks %s" % n)
if d.get("size_bytes") != size: errs.append("size %s" % d.get("size_bytes"))
if not (d.get("jct_p50_s", 0) > 0 and d.get("jct_min_s", 0) > 0): errs.append("JCT not > 0")
if len(d.get("jct_s", [])) != iters: errs.append("%d iterations" % len(d.get("jct_s", [])))
peers = d.get("peers", [])
want = {}
if pat == "allreduce":
    for r in range(n): want[(r, (r + 1) % n)] = iters * 2 * (n - 1) * size // n
elif pat == "alltoall":
    for a in range(n):
        for b in range(n):
            if a != b: want[(a, b)] = iters * size // n
elif pat == "incast":
    for r in range(1, n): want[(r, 0)] = iters * size
elif pat == "mice":
    if size > 0: want[(1, 0)] = iters * size
got = {(p["src"], p["dst"]): p["bytes"] for p in peers if p.get("bytes", 0) > 0}
if pat == "mice":
    # mice bytes are 4 KB writes, counted too: only the elephant pair must match exactly
    for k, v in want.items():
        if got.get(k) != v: errs.append("peer %s bytes %s != %s" % (k, got.get(k), v))
else:
    if got != want: errs.append("bytes per peer %s != schedule %s" % (sorted(got.items()), sorted(want.items())))
if pat == "allreduce" and not d.get("bus_gbps", 0) > 0: errs.append("bus_gbps")
if pat == "mice":
    m = d.get("mice", {}).get("all", {})
    if not (m.get("samples", 0) > 0 and (m.get("p50_us") or 0) > 0 and (m.get("p99_us") or 0) >= (m.get("p50_us") or 0)):
        errs.append("mice stats %s" % m)
    if not d.get("mice", {}).get("per_rank"): errs.append("no per-rank mice stats")
print("; ".join(errs) if errs else "jct_p50=%.3fs" % d["jct_p50_s"] + (" mice p50=%dus p99=%dus" % (m["p50_us"], m["p99_us"]) if pat == "mice" else ""))
sys.exit(1 if errs else 0)
PY
}

echo "=== traffic-it: $ARCH via '$DOCKER', port speed ${SPEED} Mb/s, size $SIZE, ${ITERS} iterations, lab $LAB ==="
destroy
if ! clab deploy >"$TMP/deploy" 2>&1; then
  tail -20 "$TMP/deploy"; echo "FAIL  deploy"; exit 1
fi
ready=1
for ((i = 0; i < 120; i++)); do
  if hx leaf1 mira-cli show version >/dev/null 2>&1 \
     && hx leaf1 sh -c "mira-cli show buffer information --json | jq -e '[.ports[] | select(.pfc_enable | index(3))] | length == 4' >/dev/null" 2>/dev/null \
     && hx h1 ping -c1 -W1 10.0.4.1 >/dev/null 2>&1 \
     && hx h1 sh -c 'rdma link show 2>/dev/null | grep -q ACTIVE' && hx h4 sh -c 'rdma link show 2>/dev/null | grep -q ACTIVE'; then
    ready=0; break
  fi
  sleep 1
done
check "lab ready (swd up, PFC on 4 ports, rxe active, h1 reaches h4 through leaf1)" "$ready" "after ${i}s"
if ((ready != 0)); then hx leaf1 sh -c 'tail -20 /var/log/mira/swd.log' 2>&1; exit 1; fi

case "$SIZE" in
  *K) BYTES=$((${SIZE%K} * 1024)) ;;
  *M) BYTES=$((${SIZE%M} * 1048576)) ;;
  *) echo "traffic-it: SIZE must end in K or M" >&2; exit 2 ;;
esac
for spec in "allreduce|$BYTES|--size $SIZE --iters $ITERS" "alltoall|$BYTES|--size $SIZE --iters $ITERS" \
            "incast|$BYTES|--size $SIZE --iters $ITERS" "mice|$BYTES|--size $SIZE --iters $ITERS" \
            "mice-idle|0|--size 0 --mice-ms 1000 --iters $ITERS"; do
  IFS='|' read -r label size args <<<"$spec"
  pat=${label%-idle}
  # shellcheck disable=SC2086 # args is a list of options
  job "$label" "$pat" $args
  detail=$(verify "$label" "$pat" "$size" 2>&1); vrc=$?
  check "$label: all 4 ranks exit 0, JSON valid (JCT > 0, bytes match the schedule, mice stats where used)" \
    "$((JOB_RC != 0 || vrc != 0))" "$detail"
done

# a rank that never joins must end the job on the others at once with a non-zero exit (no hang)
for r in 1 2; do
  ( hx "h$((r + 1))" timeout 60 mira-traffic run --pattern allreduce --rank "$r" --hosts "$HOSTS" --size 1M --timeout 8 >/dev/null 2>&1
    echo "$?" >"$TMP/nojoin.rc$r" ) &
done
T0=$(date +%s)
hx h1 timeout 60 mira-traffic run --pattern allreduce --rank 0 --hosts "$HOSTS" --size 1M --timeout 8 >/dev/null 2>&1
RC0=$?
wait
EL=$(($(date +%s) - T0))
check "a missing rank ends the job on every other rank with a non-zero exit within the join timeout" \
  "$(((RC0 == 0 || $(cat "$TMP/nojoin.rc1") == 0 || $(cat "$TMP/nojoin.rc2") == 0 || EL > 40) ? 1 : 0))" \
  "rc0=$RC0 rc1=$(cat "$TMP/nojoin.rc1") rc2=$(cat "$TMP/nojoin.rc2") after ${EL}s (join timeout 8 s)"

echo
if ((FAILS == 0)); then echo "traffic-it ($ARCH): PASS"; else echo "traffic-it ($ARCH): FAIL ($FAILS failed checks)"; fi
exit $((FAILS > 0)) # the EXIT trap destroys the lab and fails the run if containers are left
