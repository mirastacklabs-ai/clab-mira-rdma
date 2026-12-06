#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# P4 T5 calibration on one lab VM: base RTT (idle and loaded) through one switch hop, and the egress queue 3 depth
# toward the receiver at the first PFC XOFF under a 2:1 incast. Output: raw per-run lines in $OUT/summary.txt.
# Env: MIRA_ARCH (aarch64|x86_64, default aarch64), DOCKER (default "docker --context colima-mira[-amd64]"),
#      MIRA_PORT_SPEED (sim Mb/s; default 1000 on aarch64, 200 on x86_64, D26), RUNS (default 3),
#      BOTTLE (optional: receiver port speed in Mb/s, default unchanged),
#      LOAD_SECS (incast duration per run, default 40), OUT (output dir, default a new dir under $HOME/.cache),
#      MIRA_HOST_IMAGE, MIRA_SWITCH_IMAGE (default :dev), CLAB_IMAGE.
# shellcheck disable=SC2016 # single quotes are deliberate: the topology and in-container commands expand later
set -uo pipefail

ARCH="${MIRA_ARCH:-aarch64}"
case "$ARCH" in
  aarch64) DEF_DOCKER="docker --context colima-mira"; DEF_SPEED=1000 ;;
  x86_64) DEF_DOCKER="docker --context colima-mira-amd64"; DEF_SPEED=200 ;;
  *) echo "calibrate: unknown MIRA_ARCH $ARCH" >&2; exit 2 ;;
esac
DOCKER="${DOCKER:-$DEF_DOCKER}"
SPEED="${MIRA_PORT_SPEED:-$DEF_SPEED}"
RUNS="${RUNS:-3}"
LOAD_SECS="${LOAD_SECS:-40}"
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
export MIRA_HOST_IMAGE="${MIRA_HOST_IMAGE:-ghcr.io/mirastacklabs-ai/mira-host:dev}"
export MIRA_SWITCH_IMAGE="${MIRA_SWITCH_IMAGE:-ghcr.io/mirastacklabs-ai/mira-switch:dev}"
LAB="calib-${ARCH//_/}-$$"
# The lab VM bind-mounts $HOME only, so the scratch topology lives there.
WORK="$(mktemp -d "$HOME/.mira-calib.XXXXXX")"
OUT="${OUT:-$HOME/.cache/mira-calib-$LAB}"
mkdir -p "$OUT"

# shellcheck disable=SC2086 # DOCKER is intentionally word-split ("docker --context x")
dk() { $DOCKER "$@"; }
clab() {
  local act=$1 flag=--reconfigure
  [[ "$act" == destroy ]] && flag=--cleanup
  dk run --rm --privileged --network host --pid host -e CALIB_NAME="$LAB" -e MIRA_PORT_SPEED="$SPEED" \
    -e MIRA_HOST_IMAGE -e MIRA_SWITCH_IMAGE \
    -v /var/run/docker.sock:/var/run/docker.sock -v "$WORK":"$WORK" -w "$WORK" \
    "$CLAB_IMAGE" containerlab "$act" -t topo.clab.yml "$flag"
}
cleanup() {
  clab destroy >/dev/null 2>&1 || true
  rm -rf "$WORK"
}
trap cleanup EXIT

n() { echo "clab-$LAB-$1"; }
hx() { local h=$1; shift; dk exec "$(n "$h")" "$@"; }

# M3 shape, one switch: h1, h2 senders, h4 latency probe, h3 receiver (h3 = Ethernet8, h4 = Ethernet12).
{
  echo "# SPDX-License-Identifier: Apache-2.0"
  echo 'name: ${CALIB_NAME}'
  echo "topology:"
  echo "  defaults: {kind: linux}"
  echo "  nodes:"
  for i in 1 2 3 4; do
    echo "    h$i:"
    echo '      image: ${MIRA_HOST_IMAGE}'
    echo '      env: {MIRA_RDMA: rxe, MIRA_PORT_SPEED: "${MIRA_PORT_SPEED}"}'
    echo "      exec: [\"ip addr add 10.0.$i.1/24 dev eth1\", \"ip link set eth1 mtu 1500 up\","
    echo "        \"ip route replace 10.0.0.0/16 via 10.0.$i.254\", \"mkdir -p /root/results\"]"
  done
  echo "    leaf1:"
  echo '      image: ${MIRA_SWITCH_IMAGE}'
  echo '      env: {MIRA_PORTS: "eth1,eth2,eth3,eth4", MIRA_PORT_MTU: "1500", MIRA_PORT_SPEED: "${MIRA_PORT_SPEED}"}'
  echo "      exec: [\"ip addr add 10.0.1.254/24 dev eth1\", \"ip addr add 10.0.2.254/24 dev eth2\","
  echo "        \"ip addr add 10.0.3.254/24 dev eth3\", \"ip addr add 10.0.4.254/24 dev eth4\"]"
  echo "  links:"
  for i in 1 2 3 4; do echo "    - {endpoints: [\"h$i:eth1\", \"leaf1:eth$i\"], mtu: 1500}"; done
} >"$WORK/topo.clab.yml"

# In-switch sampler (about 40 Hz): <ns> <q3 depth E8> <xoff E0> <xoff E4> <PG3 shared E0> <PG3 shared E4> <hdrm E0> <hdrm E4>
cat >"$WORK/sampler.sh" <<'EOF'
#!/bin/sh
end=$(( $(date +%s) + $1 ))
while [ "$(date +%s)" -lt "$end" ]; do
  curl -s localhost:9101/metrics | awk -v t="$(date +%s%N)" '
    index($0,"mira_queue_depth_bytes{port=\"Ethernet8\",queue=\"3\"}")==1 {d=$NF}
    index($0,"mira_pg_xoff{port=\"Ethernet0\",pg=\"3\"}")==1 {x0=$NF}
    index($0,"mira_pg_xoff{port=\"Ethernet4\",pg=\"3\"}")==1 {x4=$NF}
    index($0,"mira_pg_shared_bytes{port=\"Ethernet0\",pg=\"3\"}")==1 {s0=$NF}
    index($0,"mira_pg_shared_bytes{port=\"Ethernet4\",pg=\"3\"}")==1 {s4=$NF}
    index($0,"mira_pg_headroom_bytes{port=\"Ethernet0\",pg=\"3\"}")==1 {h0=$NF}
    index($0,"mira_pg_headroom_bytes{port=\"Ethernet4\",pg=\"3\"}")==1 {h4=$NF}
    END {print t, d, x0, x4, s0, s4, h0, h4}'
done
EOF
chmod +x "$WORK/sampler.sh"

echo "=== calibrate: $ARCH via '$DOCKER', port speed ${SPEED} Mb/s${BOTTLE:+ (Ethernet8 ${BOTTLE} Mb/s)}, $RUNS runs, lab $LAB, out $OUT ==="
clab destroy >/dev/null 2>&1 || true
if ! clab deploy >"$WORK/deploy.log" 2>&1; then tail -20 "$WORK/deploy.log"; echo "FAIL deploy"; exit 1; fi
ready=1
for ((i = 0; i < 90; i++)); do
  if hx leaf1 mira-cli show version >/dev/null 2>&1 && hx h1 ping -c1 -W1 10.0.3.1 >/dev/null 2>&1 \
     && hx h4 ping -c1 -W1 10.0.3.1 >/dev/null 2>&1; then ready=0; break; fi
  sleep 1
done
((ready == 0)) || { echo "FAIL lab not ready"; exit 1; }

# BOTTLE (sim Mb/s): slow the receiver port Ethernet8 so two slow senders can overload it (amd64: M4/D35 uses SPEED/2).
if [[ -n "${BOTTLE:-}" ]]; then
  hx leaf1 sh -c "jq '.PORT.Ethernet8.speed=\"$BOTTLE\"' /run/mira/config_db.default.json >/tmp/slow.json && mira-cli config reload /tmp/slow.json" >/dev/null
fi
# M3 end state: PFC on priority 3 on the switch and the hosts, DSCP 26 -> prio 3.
for p in Ethernet0 Ethernet4 Ethernet8 Ethernet12; do hx leaf1 mira-cli config interface pfc priority "$p" 3 on >/dev/null; done
for h in h1 h2 h3 h4; do hx "$h" sh -c 'mira-dcb pfc set dev eth1 prio-pfc 3:on && mira-dcb app add dev eth1 dscp-prio 26:3' >/dev/null; done
hx leaf1 mira-cli show buffer information >"$OUT/buffer-information.txt"
hx leaf1 mira-cli show buffer information --json >"$OUT/buffer-information.json"
docker_ver=$($DOCKER version --format '{{.Server.Version}}' 2>/dev/null); echo "docker $docker_ver" >"$OUT/env.txt"
hx leaf1 uname -r >>"$OUT/env.txt"

# lat <perftest-binary> <tag> <n>: h4 -> h3, RDMA CM, DSCP 26. Prints the summary row (2 B).
lat() {
  local bin=$1 port=$2 cnt=$3
  hx h3 sh -c "$bin -R -F -T 104 -n $cnt -d \$(mira-dev) --bind_source_ip=10.0.3.1 -p $port >/dev/null 2>&1 &"
  sleep 2
  hx h4 sh -c "$bin -R -F -T 104 -n $cnt -d \$(mira-dev) --bind_source_ip=10.0.4.1 -p $port 10.0.3.1" 2>&1 \
    | awk '$1==2 && NF>=9 {print "tmin="$3" tmax="$4" median="$5" avg="$6" p99="$8" p99.9="$9}'
}
pingrtt() { hx h4 ping -Q 104 -c 200 -i 0.02 -q 10.0.3.1 2>&1 | awk -F'[/ =]+' '/^rtt/ {print "min="$6" avg="$7" max="$8" mdev="$9}'; }

for ((r = 1; r <= RUNS; r++)); do
  hx leaf1 mira-cli clear counters >/dev/null
  hx leaf1 mira-cli clear watermarks >/dev/null
  {
    echo "run $r idle write_lat: $(lat ib_write_lat 18601 3000)"
    echo "run $r idle send_lat:  $(lat ib_send_lat 18602 3000)"
    echo "run $r idle ping:      $(pingrtt)"
  } | tee -a "$OUT/summary.txt"

  # Loaded: h1 and h2 incast into h3 (4 QPs each, as M3), clients started one at a time (D38/M4).
  hx leaf1 mira-cli clear counters >/dev/null
  hx leaf1 mira-cli clear watermarks >/dev/null
  hx h3 sh -c 'for p in 18515 18516; do ib_write_bw -R -F -D '"$LOAD_SECS"' -q 4 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p $p >/dev/null 2>&1 & done'
  sleep 2
  dk exec -i "$(n leaf1)" sh -c "cat >/tmp/sampler.sh" <"$WORK/sampler.sh"
  hx leaf1 sh -c "chmod +x /tmp/sampler.sh; nohup /tmp/sampler.sh $((LOAD_SECS - 2)) >/tmp/samples.$r 2>&1 &"
  hx h1 sh -c 'ib_write_bw -R -F -D '"$LOAD_SECS"' -q 4 -T 104 -d $(mira-dev) --bind_source_ip=10.0.1.1 -p 18515 10.0.3.1 >/root/results/bw_h1 2>&1 &'
  sleep 3
  hx h2 sh -c 'ib_write_bw -R -F -D '"$LOAD_SECS"' -q 4 -T 104 -d $(mira-dev) --bind_source_ip=10.0.2.1 -p 18516 10.0.3.1 >/root/results/bw_h2 2>&1 &'
  sleep 6 # both flows saturating and PFC engaged
  {
    echo "run $r loaded write_lat: $(lat ib_write_lat 18603 2000)"
    echo "run $r loaded send_lat:  $(lat ib_send_lat 18604 2000)"
    echo "run $r loaded ping:      $(pingrtt)"
  } | tee -a "$OUT/summary.txt"
  # wait for the bw clients to finish (poll, no blind sleep)
  for ((i = 0; i < LOAD_SECS + 60; i++)); do
    if hx h1 pgrep -x ib_write_bw >/dev/null 2>&1 || hx h2 pgrep -x ib_write_bw >/dev/null 2>&1; then sleep 1; else break; fi
  done
  for h in h1 h2 h3 h4; do hx "$h" pkill -f 'ib_(write|send)_' >/dev/null 2>&1 || true; done
  for ((i = 0; i < 20; i++)); do hx leaf1 pgrep -f sampler.sh >/dev/null 2>&1 || break; sleep 1; done
  hx leaf1 cat "/tmp/samples.$r" >"$OUT/samples.$r"
  hx leaf1 mira-cli show pfc counters --json >"$OUT/pfc.$r.json"
  hx leaf1 mira-cli show queue watermark Ethernet8 --json >"$OUT/qwm.$r.json"
  hx leaf1 mira-cli show priority-group watermark --json >"$OUT/pgwm.$r.json"
  hx leaf1 mira-cli show queue counters Ethernet8 --json >"$OUT/qctr.$r.json"
  hx h1 cat /root/results/bw_h1 >"$OUT/bw_h1.$r" 2>&1
  hx h2 cat /root/results/bw_h2 >"$OUT/bw_h2.$r" 2>&1
  # XOFF analysis from the samples: depth at the first sample with XOFF set, and the median while XOFF was set
  awk -v run="$r" '
    ($3==1 || $4==1) { nx++; if (!first) { first=NR; fd=$2 } }
    { if ($2>mx) mx=$2; if ($5>s0) s0=$5; if ($6>s4) s4=$6 }
    END { printf "run %d xoff: samples=%d first_xoff_sample=%s depth_at_first=%s xoff_samples=%d max_depth_sampled=%d max_PG3_shared=%d/%d\n", run, NR, first, fd, nx, mx, s0, s4 }' "$OUT/samples.$r" | tee -a "$OUT/summary.txt"
  awk '($3==1 || $4==1) {print $2}' "$OUT/samples.$r" | sort -n \
    | awk '{a[NR]=$1} END {if (NR) printf "run '"$r"' queue3 depth while XOFF: median=%d p10=%d p90=%d\n", a[int((NR+1)/2)], a[int(NR*0.1)+1], a[int(NR*0.9)]}' | tee -a "$OUT/summary.txt"
  pfcx=$(jq -r '[.ports[] | select(.port=="Ethernet0" or .port=="Ethernet4") | .priorities[] | select(.priority==3) | .pfc_tx_xoff] | add' "$OUT/pfc.$r.json")
  q3pk=$(jq -r '.ports[0].queues[] | select(.queue==3) | .peak_bytes' "$OUT/qwm.$r.json")
  q3dr=$(jq -r '.ports[0].queues[] | select(.queue==3) | (.drops.tail + .drops.wred)' "$OUT/qctr.$r.json")
  echo "run $r pfc_tx_xoff(E0+E4)=$pfcx q3_peak_watermark=$q3pk q3_drops=$q3dr" | tee -a "$OUT/summary.txt"
done
echo "OK (raw files in $OUT)"
