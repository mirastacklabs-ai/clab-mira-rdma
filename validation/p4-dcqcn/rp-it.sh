#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# rp component test (spec P4 section 7) on one lab VM: CE -> CNP per QP (interval filter), CNPs consumed before rxe,
# RP rate cut and recovery, ECT set, no host qdisc drops, no rxe retries. One long ib_write_bw runs through all phases.
# Env: MIRA_ARCH (aarch64|x86_64, default aarch64), DOCKER (default "docker --context colima-mira[-amd64]"),
#      MIRA_PORT_SPEED (sim Mb/s; default 1000 on aarch64, 200 on x86_64, D26), QPS (default 2),
#      DUR (ib_write_bw seconds, default 50), CE_SECS (CE phase seconds, default 12), RECOVER_MAX (seconds to wait for
#      recovery, default 30), MIRA_HOST_IMAGE, MIRA_SWITCH_IMAGE (default :dev), CLAB_IMAGE.
set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")" || exit 1
HERE="$PWD"
ARCH="${MIRA_ARCH:-aarch64}"
case "$ARCH" in
  aarch64) DEF_DOCKER="docker --context colima-mira"; DEF_SPEED=1000; DEF_S=4; DEF_STALL=0 ;;
  x86_64) DEF_DOCKER="docker --context colima-mira-amd64"; DEF_SPEED=200; DEF_S=32; DEF_STALL=185 ;;
  *) echo "rp-it: unknown MIRA_ARCH $ARCH" >&2; exit 2 ;;
esac
DOCKER="${DOCKER:-$DEF_DOCKER}"
SPEED="${MIRA_PORT_SPEED:-$DEF_SPEED}"
# D49/D58: per-arch DCQCN timer scale and ACK-stall allowance of the R_min floor, as `mira` and lib-dcqcn.sh set them
export MIRA_DCQCN_TIME_SCALE="${MIRA_DCQCN_TIME_SCALE:-$DEF_S}" MIRA_DCQCN_STALL_MS="${MIRA_DCQCN_STALL_MS:-$DEF_STALL}"
QPS="${QPS:-2}"
DUR="${DUR:-50}"
CE_SECS="${CE_SECS:-12}"
RECOVER_MAX="${RECOVER_MAX:-30}"
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
export MIRA_HOST_IMAGE="${MIRA_HOST_IMAGE:-ghcr.io/mirastacklabs-ai/mira-host:dev}"
export MIRA_SWITCH_IMAGE="${MIRA_SWITCH_IMAGE:-ghcr.io/mirastacklabs-ai/mira-switch:dev}"
LAB="p4it-${ARCH//_/}-$$"
S3=$((SPEED / 4)) # switch egress toward h2: slow enough that one sender builds a queue (QEMU hosts push ~100 Mb/s)
TH=$((20 * SPEED)) XON=$((5 * SPEED)) XOFFSET=$((3 * SPEED))
FAILS=0
TMP="$(mktemp -d "${TMPDIR:-/tmp}/rp-it.XXXXXX")"

# shellcheck disable=SC2086 # DOCKER is intentionally word-split ("docker --context x")
dk() { $DOCKER "$@"; }
clab() {
  local act=$1 flag=--reconfigure
  [[ "$act" == destroy ]] && flag=--cleanup
  dk run --rm --privileged --network host --pid host -e RPIT_NAME="$LAB" -e MIRA_PORT_SPEED="$SPEED" \
    -e MIRA_HOST_IMAGE -e MIRA_SWITCH_IMAGE -e MIRA_DCQCN_TIME_SCALE -e MIRA_DCQCN_STALL_MS \
    -v /var/run/docker.sock:/var/run/docker.sock -v "$HERE":"$HERE" -w "$HERE" \
    "$CLAB_IMAGE" containerlab "$act" -t rp-it.clab.yml "$flag"
}
destroy() { # clab destroy, then remove any container of this lab by label (as lib-dcqcn.sh does; R3 Q12)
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
sw() { dk exec "$(n sw1)" "$@"; }
hx() { local h=$1; shift; dk exec "$(n "$h")" "$@"; }
cli() { sw mira-cli "$@" >/dev/null; }

check() { # check <name> <condition-result 0/1> <detail>
  if [[ "$2" == 0 ]]; then echo "PASS  $1 ($3)"; else echo "FAIL  $1 ($3)"; FAILS=$((FAILS + 1)); fi
}
rc() { if test "$@"; then echo 0; else echo 1; fi; }

# jn <host> <mira-dcqcn args>: all values of "<key>":N in the JSON, one per line (key = last arg)
jvals() { local h=$1 key=$2; shift 2; hx "$h" mira-dcqcn -j "$@" 2>/dev/null | grep -o "\"$key\":[0-9]*" | cut -d: -f2; }
ctr() { jvals "$1" "$2" show counters | head -1; }
rxe() { # rxe <host> <counter,...>: sum of the rxe counters over the host's devices
  hx "$1" sh -c "rdma statistic show link \$(mira-dev)/1 2>/dev/null" | awk -v keys="$2" 'BEGIN{n=split(keys,k,",")}
    {for(i=1;i<NF;i++)for(j=1;j<=n;j++)if($i==k[j])s+=$(i+1)} END{print s+0}'
}
qd() { # qd <host>: sum of "dropped N" over the host qdiscs on eth1
  hx "$1" sh -c "tc -s qdisc show dev eth1 2>/dev/null" | grep -o 'dropped [0-9]*' | awk '{s+=$2} END{print s+0}'
}
RETRY=completer_retry_err,retry_exceeded_err,out_of_seq_request,rcvd_seq_err,duplicate_request,rcvd_rnr_err,send_rnr_err
ERRS=send_err,retry_exceeded_err,retry_rnr_exceeded_err

echo "=== rp-it: $ARCH via '$DOCKER', port speed ${SPEED} Mb/s, ${QPS} QPs, ${DUR}s run, lab $LAB ==="
destroy
if ! clab deploy >"$TMP/deploy" 2>&1; then
  tail -20 "$TMP/deploy"; echo "FAIL  deploy"; exit 1
fi
ready=1
for ((i = 0; i < 90; i++)); do
  if sw mira-cli show version >/dev/null 2>&1 && hx h1 ping -c1 -W1 10.2.2.1 >/dev/null 2>&1 \
     && hx h1 sh -c 'rdma link show 2>/dev/null | grep -q ACTIVE' && hx h2 sh -c 'rdma link show 2>/dev/null | grep -q ACTIVE'; then
    ready=0; break
  fi
  sleep 1
done
check "lab ready (swd up, rxe active, h1 reaches h2 through sw1)" "$ready" "after ${i}s"
if ((ready != 0)); then sw sh -c 'tail -20 /var/log/mira/swd.log' 2>&1; exit 1; fi

# --- setup: lossless priority 3 end to end (as M3), WRED/ECN forced to mark everything queued, NP + RP on -----------
for h in h1 h2; do
  hx "$h" sh -c 'mira-dcb pfc set dev eth1 prio-pfc 3:on; mira-dcb app add dev eth1 dscp-prio 26:3' >/dev/null 2>&1
done
sw sh -c "jq '.PORT.Ethernet4.speed=\"$S3\"' /run/mira/config_db.default.json >/tmp/slow.json && mira-cli config reload /tmp/slow.json" >/dev/null
for p in Ethernet0 Ethernet4; do cli config interface pfc priority "$p" 3 on; done
cli config buffer profile add pg_lossless --pool ingress_lossless_pool --size 0 --static-th "$TH" --xon "$XON" --xon-offset "$XOFFSET"
cli config buffer pg 'Ethernet0,Ethernet4|3' --profile pg_lossless
# CE on (nearly) every queued packet: tiny thresholds, probability 100 (floors from the P4 calibration, Kmin 2 x MTU)
cli config wred RPIT --min 3028 --max 6700 --prob 100 --ecn on
cli config queue 'Ethernet4|3' --wred-profile RPIT
for h in h1 h2; do hx "$h" mira-dcqcn np enable 3 >/dev/null 2>&1; hx "$h" mira-dcqcn rp enable 3 >/dev/null 2>&1; done
LINE=$(jvals h1 line_kbps show config | head -1)
K_US=$(jvals h2 k_us show config | head -1)
if [[ -z "$LINE" || -z "$K_US" || "$K_US" == 0 ]]; then
  check "agent up (mira-rpd answers on h1 and h2)" 1 "line_kbps='$LINE' k_us='$K_US'"
  hx h1 sh -c 'cat /var/log/mira/rpd.log 2>/dev/null | tail -10'; exit 1
fi
check "agent up (mira-rpd answers on h1 and h2)" 0 "line=${LINE} kb/s k=${K_US} us (scaled)"

# baselines (after setup, before traffic)
R1_RETRY=$(rxe h1 "$RETRY"); R2_RETRY=$(rxe h2 "$RETRY"); R1_ERR=$(rxe h1 "$ERRS"); R2_ERR=$(rxe h2 "$ERRS")
D1=$(qd h1); D2=$(qd h2)
for c in ${RETRY//,/ }; do echo "$(rxe h1 "$c") $(rxe h2 "$c")" >"$TMP/base.$c"; done

# --- traffic: one long write_bw, QPS queue pairs, Not-ECT (tos 104 = DSCP 26) ------------------------------------------
hx h2 sh -c "ib_write_bw -R -F -D $DUR -q $QPS -T 104 -u 16 -d \$(mira-dev) --bind_source_ip=10.2.2.1 -p 18515 >/tmp/bw_srv 2>&1 &" >/dev/null
sleep 2
T0=$(date +%s)
( hx h1 sh -c "ib_write_bw -R -F -D $DUR -q $QPS -T 104 -u 16 -d \$(mira-dev) --bind_source_ip=10.1.1.1 -p 18515 10.2.2.1" \
    >"$TMP/bw_h1" 2>&1; echo "$?" >"$TMP/bw_rc" ) &
BW=$!

sleep "$CE_SECS"
EL=$(($(date +%s) - T0))
# snapshot at the end of the CE phase
FLOWS=$(jvals h1 rc_kbps show flows)
NFLOWS=$(grep -c . <<<"$FLOWS")
MAXRC=$(sort -n <<<"$FLOWS" | tail -1)
CUTS=$(ctr h1 rate_cuts); CNPRX=$(ctr h1 cnp_rx); ECTSET=$(ctr h1 ect_set); SLOTS_FULL=$(ctr h1 rp_slots_full)
CNPSENT=$(ctr h2 cnp_sent); NPCE=$(ctr h2 np_ce); SUPP=$(ctr h2 cnp_suppressed); NPUNM=$(ctr h2 np_unmapped); SENDERR=$(ctr h2 cnp_send_errors)
PERQP=$(jvals h2 cnp_sent show counters | tail -n +2)
NQP=$(grep -c . <<<"$PERQP")
MAXQP=$(sort -n <<<"$PERQP" | tail -1); MINQP=$(sort -n <<<"$PERQP" | head -1)
BOUND=$(( (EL * 1000000 + K_US - 1) / K_US + 1 ))
QP_RTS=$(hx h1 sh -c 'rdma res show qp 2>/dev/null | grep -c "state RTS"')
SHARE_PCT=$(awk -v m="${MAXRC:-0}" -v l="$LINE" 'BEGIN{printf "%.1f", 100*m/l}')

check "CNP: CE-marked RoCEv2 gets a CNP per QP (every QP sent >= 1, no send errors, no unmapped QPs)" \
  "$(rc "${NQP:-0}" -ge "$QPS" -a "${MINQP:-0}" -gt 0 -a "${SENDERR:-1}" -eq 0 -a "${NPUNM:-1}" -eq 0 -a "${NPCE:-0}" -gt 0)" \
  "qps=$NQP min_cnp_sent=$MINQP np_ce=$NPCE np_unmapped=$NPUNM send_errors=$SENDERR"
check "CNP: interval filter holds (cnp_sent per QP <= ceil(${EL}s / K) + 1 = $BOUND)" \
  "$(rc "${MAXQP:-0}" -gt 0 -a "${MAXQP:-0}" -le "$BOUND" -a "${SUPP:-0}" -gt 0)" "max_per_qp=$MAXQP total=$CNPSENT suppressed=$SUPP"
# cnp_rx is bumped only on the TC_ACT_SHOT path of dcqcn_ingress (rp/dcqcn/dcqcn.bpf.c), so it counts CNPs dropped
# before rxe, not CNPs merely seen (R3 Q09).
check "CNP: consumed before rxe, reaches the sender (cnp_rx > 0), QPs alive (RTS) mid-run" \
  "$(rc "${CNPRX:-0}" -gt 0 -a "${QP_RTS:-0}" -ge "$QPS")" "cnp_rx=$CNPRX qps_in_RTS=$QP_RTS"
check "RP: rate cut (rate_cuts > 0, every limited flow below line)" \
  "$(rc "${CUTS:-0}" -gt 0 -a "${NFLOWS:-0}" -gt 0 -a "${SLOTS_FULL:-1}" -eq 0 -a "$(awk -v s="$SHARE_PCT" 'BEGIN{print (s<100)?0:1}')" -eq 0)" \
  "rate_cuts=$CUTS flows=$NFLOWS max_rc=${MAXRC}kb/s (${SHARE_PCT}% of line) slots_full=$SLOTS_FULL"
check "RP: ECT(0) set on Not-ECT RoCEv2 (ect_set > 0)" "$(rc "${ECTSET:-0}" -gt 0)" "ect_set=$ECTSET"

# P5 (D64, D67): the host exporter shows the same CNP counters on :9102/metrics (the container has python3, no curl)
mval() { # mval <host> <metric>: sum of all series of <metric> scraped from the host's exporter (integer part)
  hx "$1" python3 -c '
import sys, urllib.request
t = urllib.request.urlopen("http://127.0.0.1:9102/metrics", timeout=5).read().decode()
print(int(sum(float(l.rsplit(" ", 1)[1]) for l in t.splitlines() if l.startswith(sys.argv[1] + "{") or l.startswith(sys.argv[1] + " "))))' \
    "$2" 2>/dev/null
}
EXP_SENT=$(mval h2 mira_host_cnp_sent_total); EXP_RX=$(mval h1 mira_host_cnp_rx_total)
check "exporter: :9102/metrics shows mira_host_cnp_sent_total on the receiver and mira_host_cnp_rx_total on the sender (> 0)" \
  "$(rc "${EXP_SENT:-0}" -gt 0 -a "${EXP_RX:-0}" -gt 0)" "h2 cnp_sent=${EXP_SENT:-?} h1 cnp_rx=${EXP_RX:-?}"

# --- CE stops: the same connection must recover to >= 95% of line -------------------------------------------------------
cli config queue 'Ethernet4|3' --wred-profile none
rec=1; best=0; t=0
for ((t = 0; t < RECOVER_MAX; t++)); do
  mn=$(jvals h1 rc_kbps show flows | sort -n | head -1)
  nf=$(jvals h1 rc_kbps show flows | grep -c .)
  if ((nf == 0)); then rec=0; best=$LINE; break; fi # no limited flow left: back at line rate, slot released
  ((${mn:-0} > best)) && best=${mn:-0}
  if awk -v m="${mn:-0}" -v l="$LINE" 'BEGIN{exit !(m >= 0.95 * l)}'; then rec=0; break; fi
  [[ -e "$TMP/bw_rc" ]] && break
  sleep 1
done
check "RP: rate recovers to >= 95% of line after CE stops (all flows, or released)" "$rec" \
  "after ${t}s, slowest flow ${best} of ${LINE} kb/s"

wait "$BW"
BWRC=$(cat "$TMP/bw_rc" 2>/dev/null || echo 99)
check "perftest completes through CNPs and rate cuts (exit 0, bandwidth reported)" \
  "$(rc "$BWRC" -eq 0 -a -n "$(grep -E '^ *[0-9]+ +[0-9]+ +[0-9.]+ +[0-9.]+' "$TMP/bw_h1" | head -1)")" "exit=$BWRC $(grep -E '^ *[0-9]+ +[0-9]+ +[0-9.]+ +[0-9.]+' "$TMP/bw_h1" | head -1 | tr -s ' ')"

# --- end state ---------------------------------------------------------------------------------------------------------
E1=$(rxe h1 "$ERRS"); E2=$(rxe h2 "$ERRS")
check "rxe unaffected by CNPs (no send/retry-exceeded errors)" \
  "$(rc "$E1" -eq "$R1_ERR" -a "$E2" -eq "$R2_ERR")" "h1 $R1_ERR->$E1 h2 $R2_ERR->$E2"
X1=$(rxe h1 "$RETRY"); X2=$(rxe h2 "$RETRY")
DET=""
for c in ${RETRY//,/ }; do read -r b1 b2 <"$TMP/base.$c"; DET="$DET $c(h1 +$(($(rxe h1 "$c") - b1)) h2 +$(($(rxe h2 "$c") - b2)))"; done
# D63: on x86_64 (QEMU) a rare reorder of unknown cause (about 1 run in 13 after the heartbeat fix) still makes rxe
# retry; there this check is a WARN known issue (docs/findings/p4-rp-escape-devname.md). aarch64 keeps it a FAIL.
RETRY_OK=$(rc "$X1" -eq "$R1_RETRY" -a "$X2" -eq "$R2_RETRY")
if [[ "$ARCH" == x86_64 && "$RETRY_OK" != 0 ]]; then
  echo "WARN  no rxe retries or out-of-sequence at the reduced rate (R_min floor) (known issue on x86_64, D63; h1 $R1_RETRY->$X1 h2 $R2_RETRY->$X2;$DET)"
else
  check "no rxe retries or out-of-sequence at the reduced rate (R_min floor)" "$RETRY_OK" "h1 $R1_RETRY->$X1 h2 $R2_RETRY->$X2;$DET"
fi
Q1=$(qd h1); Q2=$(qd h2)
check "0 host qdisc drops (the rate limiter never drops)" "$(rc "$Q1" -eq "$D1" -a "$Q2" -eq "$D2")" "h1 $D1->$Q1 h2 $D2->$Q2"

echo
if ((FAILS == 0)); then echo "rp-it ($ARCH): PASS"; else echo "rp-it ($ARCH): FAIL ($FAILS failed checks)"; fi
exit $((FAILS > 0)) # the EXIT trap destroys the lab and fails the run if containers are left
