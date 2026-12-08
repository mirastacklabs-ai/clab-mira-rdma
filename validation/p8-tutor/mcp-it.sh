#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# mcp-it (P8, spec section 10): the MCP tutor end to end. cli/bin/mira-mcp-it spawns `mira mcp` over stdio and drives
# m0-rdma-basics in one lab VM: start_lab, run_checks (some fail), next_hint, show, demo_fix, run_checks (assisted),
# redo_task (marks cleared), stop_lab, resume (lands on the same task), stop_lab. Prints `mcp-it: PASS` / `mcp-it: FAIL <step>`.
# Env: MIRA_ARCH (aarch64|x86_64, default aarch64), DOCKER (default "docker --context colima-mira[-amd64]"),
#      MIRA_BIN, MIRA_MCP_IT_BIN (default cli/bin/mira[-mcp-it]-<os>-<arch>), MIRA_HOST_IMAGE, MIRA_SWITCH_IMAGE, CLAB_IMAGE.
# State lives in a throwaway MIRA_HOME under $HOME/.cache (Colima mounts $HOME only); it never touches ~/.mira.
set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../.." || exit 1
ROOT="$PWD"
ARCH="${MIRA_ARCH:-aarch64}"
case "$ARCH" in
  aarch64) CTX=colima-mira ;;
  x86_64) CTX=colima-mira-amd64 ;;
  *) echo "mcp-it: unknown MIRA_ARCH $ARCH" >&2; exit 2 ;;
esac
DOCKER="${DOCKER:-docker --context $CTX}"
case "$DOCKER" in *"--context "*) CTX="${DOCKER#*--context }"; CTX="${CTX%% *}" ;; esac
case "$(uname -s)" in Darwin) HOS=darwin ;; *) HOS=linux ;; esac
case "$(uname -m)" in x86_64 | amd64) HARCH=amd64 ;; *) HARCH=arm64 ;; esac
MIRA="${MIRA_BIN:-$ROOT/cli/bin/mira-$HOS-$HARCH}"
IT="${MIRA_MCP_IT_BIN:-$ROOT/cli/bin/mira-mcp-it-$HOS-$HARCH}"
export MIRA_HOST_IMAGE="${MIRA_HOST_IMAGE:-ghcr.io/mirastacklabs-ai/mira-host:dev}"
export MIRA_SWITCH_IMAGE="${MIRA_SWITCH_IMAGE:-ghcr.io/mirastacklabs-ai/mira-switch:dev}"
CLAB_IMAGE="${CLAB_IMAGE:-ghcr.io/srl-labs/clab:0.83.0}"
LABID=m0-rdma-basics
NAME="mcpit${ARCH:0:1}$$"
DEFAULT_NAME="mira-$LABID" # `resume` takes no name, so it deploys under the default name
export MIRA_HOME="$HOME/.cache/mira-mcp-it-$$"

# shellcheck disable=SC2086 # DOCKER is intentionally word-split ("docker --context x")
dk() { $DOCKER "$@"; }
containers() { dk ps -a -q --filter "label=containerlab=$1"; }

for f in "$MIRA" "$IT"; do [[ -x "$f" ]] || { echo "mcp-it: FAIL missing binary $f (run make mira-host-bin mira-mcp-it-bin)"; exit 2; }; done
# resume deploys under the default name: refuse to run next to a real lab of that name
if [[ -n "$(containers "$DEFAULT_NAME")" ]]; then
  echo "mcp-it: FAIL a lab named $DEFAULT_NAME is already running in $CTX"; exit 2
fi
# shellcheck disable=SC2329 # invoked by the trap
cleanup() { # every exit path: stop through mira, then by label, then drop the throwaway state
  local rc=$? left=0 n ids rest
  if [[ -x "$MIRA" && -d "$MIRA_HOME" ]]; then "$MIRA" lab stop --force --context "$CTX" >/dev/null 2>&1 || true; fi
  for n in "$NAME" "$DEFAULT_NAME"; do
    ids=$(containers "$n")
    # shellcheck disable=SC2086 # ids is a list of container ids
    [[ -z "$ids" ]] || dk rm -f $ids >/dev/null 2>&1 || true
    if ! rest=$(dk ps -a -q --filter "label=containerlab=$n" 2>&1); then
      echo "mcp-it: FAIL cannot query docker for leftover containers: $rest"; rc=1; continue
    fi
    left=$((left + $(printf '%s' "$rest" | grep -c .)))
  done
  rm -rf "$MIRA_HOME"
  [[ "$left" == 0 ]] || { echo "mcp-it: FAIL $left containers left"; rc=1; }
  exit "$rc"
}
trap cleanup EXIT

mkdir -p "$MIRA_HOME"

echo "mcp-it: $ARCH ($CTX), lab $LABID, name $NAME"
"$IT" -mira "$MIRA" -context "$CTX" -lab "$LABID" -name "$NAME" ${MCP_IT_VERBOSE:+-v}
