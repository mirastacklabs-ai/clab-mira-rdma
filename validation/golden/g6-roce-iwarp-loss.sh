#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Golden scenario 6 (P6 spec section 5, D82): RoCEv2 (rxe, go-back-N) against iWARP (siw, TCP) under random loss.
# Uses the M8 topology (labs/m8-iwarp-vs-roce): c1 and c2 are dual-NIC hosts (eth1 = rxe, eth2 = siw) behind one
# mira-switch. The same ib_write_bw test runs c1 -> c2 over each transport, one after the other, at 0%, 0.1%, 1% and 3%
# random loss (netem on eth1 and eth2 of c1 and c2: each host drops that share of what it sends, so the data and the
# acknowledgements are hit equally on both transports). Only 0% and 1% decide the result, the other points are printed.
# Criteria are relative within the run (D82), never absolute rates:
#   - RoCE at 1% keeps less than 50% of its own 0% bandwidth;
#   - iWARP at 1% keeps more than 25% of its own 0% bandwidth;
#   - the iWARP / RoCE ratio at 1% is at least 1.5 times the ratio at 0%;
#   - go-back-N shows in the rxe counters (out_of_seq_request on c2 grew during the 1% RoCE run);
#   - TCP repaired the iWARP loss (TcpRetransSegs at 1% above 3 x the 0% run + 10).
# Needs a lab VM (kernel >= 7.1). Env: MIRA_ARCH (aarch64|x86_64), DOCKER, MIRA_PORT_SPEED, SECS (length of one test,
#      default 8), LOSSES (space-separated sweep, default "0 0.1 1 3"; 0 and 1 are required), MIRA_HOST_IMAGE,
#      MIRA_SWITCH_IMAGE (default :dev), CLAB_IMAGE.
# Prints the measured values and PASS/FAIL. Exit 0 = PASS. Tears the lab down on exit.
set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")" || exit 1
ROOT="$(cd ../.. && pwd)"
TOPO_DIR="$ROOT/labs/m8-iwarp-vs-roce"
TOPO=m8-iwarp-vs-roce.clab.yml
ARCH="${MIRA_ARCH:-aarch64}"
case "$ARCH" in
  aarch64) DEF_DOCKER="docker --context colima-mira"; DEF_SPEED=1000 ;;
  x86_64) DEF_DOCKER="docker --context colima-mira-amd64"; DEF_SPEED=200 ;;
  *) echo "g6: unknown MIRA_ARCH $ARCH" >&2; exit 2 ;;
esac
DOCKER="${DOCKER:-$DEF_DOCKER}"
SPEED="${MIRA_PORT_SPEED:-$DEF_SPEED}"
SECS="${SECS:-8}"
LOSSES="${LOSSES:-0 0.1 1 3}"
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
export MIRA_HOST_IMAGE="${MIRA_HOST_IMAGE:-ghcr.io/mirastacklabs-ai/mira-host:dev}"
export MIRA_SWITCH_IMAGE="${MIRA_SWITCH_IMAGE:-ghcr.io/mirastacklabs-ai/mira-switch:dev}"
LAB="g6-${ARCH//_/}-$$"
OUT="$(mktemp -d)"
TMP="$(mktemp -d "$HOME/.g6-XXXXXX")" # topology copy with a unique name (containerlab 0.83 ignores destroy --name)
sed "s/^name:.*/name: $LAB/" "$TOPO_DIR/$TOPO" >"$TMP/$TOPO"
FAILS=0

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

check() { # check <name> <0 = ok, else fail> <detail>
  if [[ "$2" == 0 ]]; then echo "PASS  $1 ($3)"; else echo "FAIL  $1 ($3)"; FAILS=$((FAILS + 1)); fi
}
bw() { awk '$1 ~ /^[0-9]+$/ && NF >= 5 && $4 ~ /^[0-9.]+$/ {v=$4} END{print v+0}' "$1" 2>/dev/null; }
# cmp <awk boolean expression with vars a b c>: prints 0 if it holds
awkok() { awk -v a="$1" -v b="${2:-0}" -v c="${3:-0}" "BEGIN{exit !($4)}"; echo $?; }
# shellcheck disable=SC2016 # the single-quoted command runs in the container, where mira-dev exists
oos() { nd c2 sh -c 'rdma statistic show link $(mira-dev eth1)/1' | awk '$1 == "out_of_seq_request" {print $2 + 0}'; }
# TcpRetransSegs since the `nstat -n` that precedes each iWARP run (delta, not the cumulative counter)
retrans() { nd c1 sh -c 'nstat -z TcpRetransSegs' | awk '/TcpRetransSegs/ {print $2 + 0}'; }

# run <roce|iwarp> <outfile>: one ib_write_bw c1 -> c2 over the transport's device, with up to 4 starts (an RDMA CM
# handshake can be rejected; a run that gives up on retries counts as a result of 0)
run() {
  local tr=$1 outf=$2 dev cip sip i
  if [[ "$tr" == roce ]]; then dev=eth1 cip=10.0.1.1 sip=10.0.3.1; else dev=eth2 cip=10.0.2.1 sip=10.0.4.1; fi
  : >"$outf"
  for i in 1 2 3 4; do
    nd c2 sh -c "pkill -x ib_write_bw; true"
    dk exec -d "$(n c2)" sh -c "ib_write_bw -R -F -D $SECS -d \$(mira-dev $dev) --bind_source_ip=$sip </dev/null >/tmp/srv.log 2>&1"
    sleep 1
    nd c1 sh -c "timeout $((SECS + 30)) ib_write_bw -R -F -D $SECS -d \$(mira-dev $dev) --bind_source_ip=$cip $sip 2>&1" >"$outf"
    grep -qE 'BW average|ompletion with error|etry' "$outf" && break
    sleep 2
  done
  nd c2 sh -c "pkill -x ib_write_bw; true"
}
netem() { # netem <loss % or 0>
  local h d
  for h in c1 c2; do
    for d in eth1 eth2; do
      if [[ "$1" == 0 ]]; then nd "$h" sh -c "tc qdisc del dev $d root 2>/dev/null; true"
      else nd "$h" tc qdisc replace dev "$d" root netem loss "$1%"; fi
    done
  done
}

echo "=== g6 RoCE vs iWARP under loss: $ARCH via '$DOCKER', port speed ${SPEED} Mb/s, ${SECS}s tests, losses [$LOSSES], lab $LAB ==="
destroy
if ! clab deploy >"$OUT/deploy" 2>&1; then
  tail -20 "$OUT/deploy"; echo "FAIL  deploy"; exit 1
fi
ready=1
for ((i = 0; i < 120; i++)); do
  if nd leaf1 mira-cli show version >/dev/null 2>&1 \
     && nd c1 sh -c 'mira-dev eth1 && mira-dev eth2 && test -e /dev/infiniband/rdma_cm' >/dev/null 2>&1 \
     && nd c2 sh -c 'mira-dev eth1 && mira-dev eth2' >/dev/null 2>&1 \
     && nd c1 ping -c1 -W1 10.0.3.1 >/dev/null 2>&1 && nd c1 ping -c1 -W1 10.0.4.1 >/dev/null 2>&1; then ready=0; break; fi
  sleep 1
done
check "lab ready (swd up, c1 reaches c2 over both NICs, rxe on eth1 and siw on eth2)" "$ready" "after ${i}s"
if ((ready != 0)); then exit 1; fi

r0=0 r1=0 i0=0 i1=0 # bandwidth (MiB/s) at 0% and 1% loss, RoCE (r) and iWARP (i)
OOS_BEFORE=0 OOS_AFTER=0 RT_0=0 RT_1=0
for L in $LOSSES; do
  netem "$L"
  if [[ "$L" == 1 ]]; then OOS_BEFORE=$(oos); fi
  run roce "$OUT/roce_$L.txt"
  if [[ "$L" == 1 ]]; then OOS_AFTER=$(oos); fi
  nd c1 sh -c "nstat -n >/dev/null; true"
  run iwarp "$OUT/iwarp_$L.txt"
  rt=$(retrans)
  [[ "$L" == 0 ]] && RT_0=$rt
  [[ "$L" == 1 ]] && RT_1=$rt
  rb=$(bw "$OUT/roce_$L.txt")
  ib=$(bw "$OUT/iwarp_$L.txt")
  [[ "$L" == 0 ]] && { r0=$rb; i0=$ib; }
  [[ "$L" == 1 ]] && { r1=$rb; i1=$ib; }
  ratio=$(awk -v r="$rb" -v i="$ib" 'BEGIN{ if (r > 0) printf "%.2f", i / r; else print "inf" }')
  echo "loss ${L}%: RoCE ${rb} MiB/s, iWARP ${ib} MiB/s, iWARP/RoCE ${ratio}, TCP retransmits (iWARP run) ${rt}"
done
netem 0

ratio0=$(awk -v r="$r0" -v i="$i0" 'BEGIN{ if (r > 0) printf "%.2f", i / r; else print 0 }')
ratio1=$(awk -v r="$r1" -v i="$i1" 'BEGIN{ if (r > 0) printf "%.2f", i / r; else print 99 }')
[[ -s "$OUT/roce_1.txt" ]] || ratio1=0
growth=$(awk -v a="$ratio1" -v b="$ratio0" 'BEGIN{ if (b > 0) printf "%.2f", a / b; else print 0 }')
# a result of 0 counts only when the run really failed (completion or retry error in its output); an empty or
# missing file is "no result" and fails the criteria
res_ok() { [[ -s "$1" ]] && grep -qE 'BW average|ompletion with error|etry' "$1"; }
if res_ok "$OUT/roce_1.txt"; then RES_R1=0; else RES_R1=1; fi
if res_ok "$OUT/iwarp_1.txt"; then RES_I1=0; else RES_I1=1; fi
keep_r=$(awk -v l="$r1" -v b="$r0" -v ok="$RES_R1" 'BEGIN{ if (b > 0 && ok == 0) printf "%.1f", 100 * l / b; else print 100 }')
keep_i=$(awk -v l="$i1" -v b="$i0" 'BEGIN{ if (b > 0) printf "%.1f", 100 * l / b; else print 0 }')
echo "summary: RoCE keeps ${keep_r}% at 1% loss, iWARP keeps ${keep_i}%; iWARP/RoCE ratio ${ratio0} at 0% -> ${ratio1} at 1% (x${growth})"
doos=$((OOS_AFTER - OOS_BEFORE))
echo "rxe c2 out_of_seq_request during the 1% RoCE run: ${doos}; TcpRetransSegs iWARP run: 0% ${RT_0}, 1% ${RT_1}"

check "both baselines carry traffic at 0% loss" "$(awkok "$r0" "$i0" 0 'a > 0 && b > 0')" "RoCE ${r0} iWARP ${i0} MiB/s"
check "both transports fill their port: the slower baseline is at least 30% of the faster" \
  "$(awkok "$r0" "$i0" 0 '(a < b ? a : b) >= 0.3 * (a < b ? b : a) && a > 0 && b > 0')" "iWARP/RoCE ${ratio0}"
check "the 1% RoCE and iWARP runs both produced a result" "$((RES_R1 + RES_I1))" "RoCE ${RES_R1}, iWARP ${RES_I1} (0 = result)"
check "RoCE at 1% loss keeps less than 50% of its 0% bandwidth" "$(awkok "$keep_r" 0 0 'a < 50')" "${keep_r}%"
check "iWARP at 1% loss keeps more than 25% of its 0% bandwidth" "$(awkok "$keep_i" 0 0 'a > 25')" "${keep_i}%"
check "iWARP/RoCE ratio at 1% is at least 1.5 times the ratio at 0%" "$(awkok "$growth" 0 0 'a >= 1.5')" "x${growth}"
check "go-back-N in the rxe counters (out_of_seq_request on c2 grew during the 1% RoCE run)" "$(awkok "$doos" 0 0 'a > 0')" "+${doos}"
check "TCP repaired the iWARP loss (TcpRetransSegs at 1% above 3 x the 0% run + 10)" \
  "$(awkok "$RT_1" "$RT_0" 0 'a > 3 * b + 10')" "0%: ${RT_0}, 1%: ${RT_1}"

echo
if ((FAILS == 0)); then echo "g6-roce-iwarp-loss ($ARCH): PASS"; else echo "g6-roce-iwarp-loss ($ARCH): FAIL ($FAILS failed checks)"; fi
destroy
left=$(dk ps -a --filter "label=containerlab=$LAB" -q | wc -l | tr -d ' ')
[[ "$left" == 0 ]] || { echo "WARN: $left containers left for $LAB"; FAILS=$((FAILS + 1)); }
exit $((FAILS > 0))
