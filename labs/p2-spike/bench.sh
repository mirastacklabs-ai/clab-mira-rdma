#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# P2 spike benchmark: iperf3 TCP, 64 B UDP pps and ib_write_bw (rxe) from h1 to h2 through sw1 (mira-swd),
# with the per-port shaper off and on. Prints one table row per measurement plus sw1 data-plane CPU and drops.
#   bench.sh <docker-context> <tag> [secs]
#   env: SHAPER_MBPS (default 1000), P2S_MTU (default 3400), TESTS (default "tcp udp rdma"), CLAB_IMAGE
# Runs on the Mac host against a lab VM's Docker (e.g. colima-mira, colima-mira-amd64). bash 3.2 compatible.
set -uo pipefail

CTX="${1:?usage: bench.sh <docker-context> <tag> [secs]}"
TAG="${2:?usage: bench.sh <docker-context> <tag> [secs]}"
SECS="${3:-10}"
SHAPER_MBPS="${SHAPER_MBPS:-1000}"
P2S_MTU="${P2S_MTU:-3400}"
TESTS="${TESTS:-tcp udp rdma}"
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
LAB="p2s-$TAG"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
H1="clab-$LAB-h1" H2="clab-$LAB-h2" SW="clab-$LAB-sw1"

dk() { docker --context "$CTX" "$@"; }

clab() {
  local act=$1 flag=--reconfigure
  [[ "$act" == destroy ]] && flag=--cleanup
  dk run --rm --privileged --network host --pid host -e P2S_NAME="$LAB" -e P2S_MTU="$P2S_MTU" \
    -e P2S_SPEED="$SPEED" \
    -v /var/run/docker.sock:/var/run/docker.sock -v "$HERE":"$HERE" -w "$HERE" \
    "$CLAB_IMAGE" containerlab "$act" -t p2-spike.clab.yml "$flag"
}

destroy() { clab destroy >/dev/null 2>&1 || true; }
trap destroy EXIT

# (Re)deploy the lab at the given port speed (0 = effectively unshaped, 1 Tb/s) and wait until h1 reaches h2 and
# both rxe devices exist. swd reads the speed from MIRA_PORT_SPEED; it is supervised by the container's init, so
# it is never restarted in place.
redeploy() {
  local mbps=$1 i
  SPEED=$mbps
  [[ "$SPEED" == 0 ]] && SPEED=1000000
  destroy
  if ! clab deploy >"/tmp/$LAB.deploy" 2>&1; then
    tail -20 "/tmp/$LAB.deploy"; rm -f "/tmp/$LAB.deploy"; return 1
  fi
  rm -f "/tmp/$LAB.deploy"
  for ((i = 0; i < 90; i++)); do
    [[ -n "$(own_dev "$H1")" && -n "$(own_dev "$H2")" ]] && dk exec "$H1" ping -c1 -W1 10.2.2.1 >/dev/null 2>&1 && return 0
    sleep 1
  done
  echo "ERROR: lab not ready (h1 cannot reach h2 / no rxe devices)" >&2
  return 1
}

# Last swd stats line of a port as "key=value ..." counters we care about.
port_stats() { dk exec "$SW" sh -c "grep 'swd: $1 ' /var/log/mira/swd.log | tail -1"; }
field() { sed -n "s/.*[ \\[]$2=\\([0-9]*\\).*/\\1/p" <<<"$1" | head -1; }
rxtx() { sed -n "s/.* $2 \\([0-9]*\\)p.*/\\1/p" <<<"$1" | head -1; }

# Drops so far: port drops + queue tail/WRED drops, from the control socket.
drop_total() {
  dk exec "$SW" sh -c "mira-cli show queue counters --json | jq '[.ports[] | ((.drops | add) + ([.queues[].drops | .tail + .wred] | add))] | add'" 2>/dev/null || echo 0
}

# Share of data-plane loop iterations that did work between two swd stats lines of eth1 (the loop spins, so top
# always shows ~100%; this is the real load).
busy_pair() { dk exec "$SW" curl -s localhost:9101/metrics | awk '/^mira_dp_loop_busy_total/ {b = $2} /^mira_dp_loop_idle_total/ {i = $2} END {print b " " i}'; }
busy_pct() { # busy_pct "<b0> <i0>" "<b1> <i1>"
  awk -v a="$1" -v b="$2" 'BEGIN {split(a, x, " "); split(b, y, " "); db = y[1] - x[1]; di = y[2] - x[2];
    if (db + di > 0) printf "%.0f", 100 * db / (db + di); else printf "0"}'
}

# CPU% of the swd-dp thread over a 4 s window starting 3 s into the test (written to $1).
sample_cpu() {
  ( sleep 3
    dk exec "$SW" sh -c "top -H -b -n 2 -d 4 | grep swd-dp | tail -1" | awk '{print $9}' >"$1" ) &
}

# "<value> <unit>" bits/sec of the last matching iperf3 line -> Mbit/s
iperf_mbps() {
  awk -v which="$2" '$0 ~ which {for (i = 2; i <= NF; i++) if ($i ~ /bits\/sec/) {v = $(i-1); u = $i}}
    END {if (u ~ /^G/) v *= 1000; else if (u ~ /^K/) v /= 1000; printf "%.0f", v}' <<<"$1"
}

row() { printf '| %-6s | %-10s | %-5s | %-34s | %-18s | %8s |\n' "$TAG" "$1" "$2" "$3" "$4" "$5"; }

run_iperf_server() { dk exec -d "$H2" iperf3 -s -1; sleep 1; }

bench_tcp() {
  local cfg=$1 out mbps d0 d1 cpu f b0 b1
  f=$(mktemp)
  run_iperf_server; d0=$(drop_total); b0=$(busy_pair); sample_cpu "$f"
  out=$(dk exec "$H1" iperf3 -c 10.2.2.1 -t "$SECS" 2>&1)
  wait; sleep 1.2; d1=$(drop_total); b1=$(busy_pair); cpu="$(cat "$f" | tr -d '\n') top/$(busy_pct "$b0" "$b1") busy"; rm -f "$f"
  mbps=$(iperf_mbps "$out" receiver)
  row "$cfg" tcp "${mbps} Mbit/s, retr $(awk '/sender/ {print $(NF-1)}' <<<"$out" | tail -1)" "$cpu" "$((d1 - d0))"
}

bench_udp() {
  local cfg=$1 out lt lost total pps offered d0 d1 cpu f b0 b1
  f=$(mktemp)
  run_iperf_server; d0=$(drop_total); b0=$(busy_pair); sample_cpu "$f"
  out=$(dk exec "$H1" iperf3 -c 10.2.2.1 -u -b 0 -l 64 -t "$SECS" 2>&1)
  wait; sleep 1.2; d1=$(drop_total); b1=$(busy_pair); cpu="$(cat "$f" | tr -d '\n') top/$(busy_pct "$b0" "$b1") busy"; rm -f "$f"
  lt=$(grep receiver <<<"$out" | tail -1 | sed -n 's/.* \([0-9]*\)\/\([0-9]*\) (.*/\1 \2/p')
  lost=${lt% *}; total=${lt#* }
  if [[ -n "${lt:-}" ]]; then
    pps=$(((total - lost) / SECS)); offered=$((total / SECS))
    row "$cfg" udp64 "${pps} pps rx (${offered} pps offered)" "$cpu" "$((d1 - d0))"
  else
    row "$cfg" udp64 "FAILED: $(tail -2 <<<"$out" | tr '\n' ' ')" "?" "?"
  fi
}

own_dev() { dk exec "$1" rdma link show 2>/dev/null | awk '$NF == "eth1" {sub("/.*","",$2); print $2; exit}'; }

bench_rdma() {
  local cfg=$1 dev1 dev2 out bw d0 d1 cpu f b0 b1
  dev1=$(own_dev "$H1"); dev2=$(own_dev "$H2")
  if [[ -z "$dev1" || -z "$dev2" ]]; then row "$cfg" rdma "FAILED: no rxe devices" "?" "?"; return; fi
  f=$(mktemp)
  d0=$(drop_total); b0=$(busy_pair)
  dk exec -d "$H2" sh -c "ib_write_bw -R -F --bind_source_ip=10.2.2.1 -d $dev2 -D $SECS >/tmp/bw.srv 2>&1"
  sleep 2
  sample_cpu "$f"
  out=$(dk exec "$H1" timeout $((SECS + 30)) ib_write_bw -R -F --bind_source_ip=10.1.1.1 -d "$dev1" -D "$SECS" 10.2.2.1 2>&1)
  wait; sleep 1.2; d1=$(drop_total); b1=$(busy_pair); cpu="$(cat "$f" | tr -d '\n') top/$(busy_pct "$b0" "$b1") busy"; rm -f "$f"
  bw=$(awk '$1 ~ /^[0-9]+$/ && NF >= 5 && $4 ~ /^[0-9.]+$/ {v=$4} END{print v+0}' <<<"$out")
  if awk -v b="$bw" 'BEGIN{exit !(b > 0)}'; then
    row "$cfg" rdma "${bw} MiB/s (ib_write_bw -R)" "$cpu" "$((d1 - d0))"
  else
    row "$cfg" rdma "FAILED: $(tail -3 <<<"$out" | tr '\n' ' ')" "$cpu" "$((d1 - d0))"
  fi
}

echo "=== $TAG ($CTX): MTU $P2S_MTU, ${SECS}s per test ==="
printf '| %-6s | %-10s | %-5s | %-34s | %-18s | %8s |\n' arch config test result "sw1 CPU%" drops
for mbps in 0 "$SHAPER_MBPS"; do
  cfg="shaper off"; [[ "$mbps" != 0 ]] && cfg="shaper ${mbps}M"
  redeploy "$mbps" || exit 1
  for t in $TESTS; do
    case "$t" in tcp) bench_tcp "$cfg" ;; udp) bench_udp "$cfg" ;; rdma) bench_rdma "$cfg" ;; esac
  done
done
