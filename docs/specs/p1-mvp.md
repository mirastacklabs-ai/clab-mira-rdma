# P1 MVP spec: lossy fabric, lab engine, M0–M1

Status: implemented 2026-11-30, gate passing on both arches (decisions D19–D22 in [plan §14](../plan.md#14-decisions-decided-2026-11-29)).
Exit criterion (plan §8): a learner completes M0 and M1 end to end with checks, on arm64 and amd64. Release:
tag `v0.1.0-alpha.1`.

## 1. Scope

| In | Out (later phases) |
|---|---|
| `mira lab list\|start\|status\|check\|hint\|reset\|solution\|stop` and hidden `mira lab verify` | `mira scale`, `mira report`, metrics-based checks (no exporter yet) |
| Labs embedded in the `mira` binary | Lab download from a registry |
| Lossy fabric: a plain Linux router (`mira-host` with `MIRA_RDMA=none`) | `mira-switch`, PFC, ECN |
| Labs M0 (RDMA fundamentals) and M1 (RoCEv2 on a lossy fabric) | M2+ |
| Gate: `smoke-all` runs every lab's `verify` on both lab VMs | CI lab runs (runner kernels < 7.1) |

## 2. Runtime model (D19)

- `mira` runs on the host (macOS or Linux). It shells out to the `docker` CLI; it never links the Docker SDK.
- **Docker context**, first match wins: `--context` flag, `MIRA_DOCKER_CONTEXT`, then on darwin `colima-mira`
  (`colima-mira-amd64` if `MIRA_ARCH=x86_64`), else no `--context` (the current one).
- **Containerlab** runs as a container, exactly as `labs/p0-smoke/smoke.sh` does: image
  `ghcr.io/srl-labs/clab:0.83.0` (override `MIRA_CLAB_IMAGE`), `--privileged --network host --pid host`,
  the Docker socket mounted, and the lab dir mounted at the same path. Deploy with `--name <clab-name> --reconfigure`;
  destroy with `--cleanup`.
- **Embedded labs:** a separate Go module `labs/` (`labs/go.mod`, `labs/embed.go`, package `labs`) exposes an
  `embed.FS` with every directory that contains a `lab.yaml`. `cli/go.mod` requires it with `replace ../labs`.
  (`go:embed` cannot reach a parent dir, so the cli module can't embed `labs/` directly.)
- **Extraction:** `start` and `reset` write the lab to `$MIRA_HOME/labs/<clab-name>/` (default `~/.mira`), replacing
  any previous copy. It must be under `$HOME` on macOS (Colima mounts `$HOME` into the VM at the same path); refuse
  otherwise with a clear message.
- **Image:** topologies use `image: ${MIRA_HOST_IMAGE:-ghcr.io/mirastacklabs-ai/mira-host:edge}`. `mira` passes
  `MIRA_HOST_IMAGE` into the clab container; its default is `:<version>` when `main.version` is a semver tag
  (`v0.1.0-alpha.1` → `0.1.0-alpha.1`), else `:edge`. The gate sets `MIRA_HOST_IMAGE=…:dev`.
- **Names:** clab name `mira-<lab-id>` by default, `--name` to override (tests use unique names). rxe device names
  already derive from the clab lab+node labels, so concurrent labs don't collide.
- **State:** `$MIRA_HOME/state.json`: one active lab per docker context (lab id, clab name, context, start time, hint
  level per check). `start` with an active lab in that context fails and names `mira lab stop`. Writes are atomic
  (temp file + rename). `verify` never reads or writes state.

## 3. Lab format

```text
labs/<lab-id>/
  lab.yaml            manifest (schema below)
  <lab-id>.clab.yml   topology; nodes use the image expression above
  README.md           task sheet: goal, topology, tasks, "what's real vs modelled"
  solution.md         worked solution with explanations (printed by `mira lab solution`)
```

Lab ids: `m0-rdma-basics`, `m1-lossy-roce`. Commands also accept the module alias (`m0`, `m1`, case-insensitive).

```yaml
# lab.yaml
id: m1-lossy-roce
module: M1
title: RoCEv2 on a lossy fabric
summary: One line for `mira lab list`.
topology: m1-lossy-roce.clab.yml
ready:                          # all must pass before start returns; each retried until timeout
  timeout: 120s
  probes:
    - {node: h1, cmd: "test -e /dev/infiniband/rdma_cm && mira-dev"}
tasks:
  - id: t1
    title: Route between the subnets
checks:                         # run in order; each belongs to a task
  - id: t1-ping
    task: t1
    desc: h1 reaches h2 through r1
    node: h1
    cmd: "ping -c2 -W1 10.0.2.1"
    timeout: 20s                # default 30s
    expect: {exit: 0}           # exactly one of: exit | regex | number
    hints:                      # progressive; `mira lab hint` reveals one more per call
      - "h1 has no route to 10.0.2.0/24."
      - "Add one via the router: ip route add 10.0.0.0/16 via 10.0.1.254"
  - id: t2-bw
    task: t2
    desc: baseline bandwidth recorded
    node: h1
    cmd: "cat /root/results/baseline.txt"
    expect:
      number: {regex: '...(capture group 1)...', op: ">", value: 0}   # ops: > >= < <= ==
solution:                       # applied in order by `solution --apply` and `verify`
  - {node: h1, cmd: "ip route add 10.0.0.0/16 via 10.0.1.254"}
```

- Commands run as `docker exec <container> sh -c '<cmd>'`. A check passes iff exit is 0 (for `exit`), stdout matches
  (for `regex`), or the first capture group parses as a float and satisfies `op value` (for `number`). Any other
  outcome, timeout or exec error is a fail, with a one-line reason.
- A `number` check may compute derived values in shell (e.g. a ratio of two result files with awk).
- Validation (unit-tested over every embedded lab): unique ids; every check's task exists; every node in
  checks/probes/solution exists in the topology; regexes compile; `number` regex has a capture group; ops valid;
  every check has ≥ 1 hint; README.md, solution.md and a "What's real vs modelled" heading exist.

## 4. Commands

| Command | Behaviour |
|---|---|
| `lab list` | Table: id, module, title, summary. `--json`. |
| `lab start <lab>` | Extract, deploy, wait for `ready` probes; print the task sheet path and next steps. |
| `lab status` | Active lab, context, clab name, node containers and their state. |
| `lab check` | Run all checks; table grouped by task (PASS/FAIL, id, desc, reason). Exit 1 if any fail. `--json`, `--task t2`. |
| `lab hint` | Run checks quietly; for the first failing check print its next hint (level stored in state). `--check <id>`. All passing: say so. |
| `lab reset` | Destroy, re-extract, deploy, wait ready; reset hint levels. |
| `lab solution` | Print `solution.md`. `--apply` runs the solution steps (asks for confirmation unless `--yes`). |
| `lab stop` | Destroy with cleanup; remove the extracted dir; clear state. |
| `lab verify <lab>\|--all` (hidden) | Gate: unique name; deploy; assert ≥ 1 check FAILS before the solution (checks aren't vacuous); apply solution; assert all checks PASS; destroy on exit, pass or fail (also on SIGINT). Prints PASS/FAIL per lab; exit 1 on any fail. |

Global: `--context`, `--no-color`; colour like `doctor` (TTY and `NO_COLOR`). Errors name the fix.

## 5. Code layout (Go)

- `cli/internal/labspec`: manifest types, YAML parse (`gopkg.in/yaml.v3`), validation, lab lookup by id/alias.
- `cli/internal/runner`: `Exec` interface (`Run(ctx, container, cmd, timeout) (stdout, exit, err)`) with a docker
  implementation; `Clab` (deploy/destroy) via the clab container; context resolution.
- `cli/internal/lab`: engine (start/check/hint/reset/solution/stop/verify), check evaluation, state store,
  rendering. Pure logic is tested against fake `Exec`/`Clab`.
- Unit tests: validation of every embedded lab, each expect type incl. edge cases (no match, bad float, timeout),
  hint progression, state round trip and atomic write, context resolution matrix, image-tag defaulting.
  No network, no Docker in unit tests.

## 6. Lossy fabric and image changes

- Router node: `mira-host` image with `MIRA_RDMA=none`; `exec` enables `net.ipv4.ip_forward=1` and sets IPs.
- `images/mira-host`: add `iperf3`, and `/usr/local/bin/mira-dev` (prints this node's RDMA device, i.e. the one bound
  to `${MIRA_RDMA_NETDEV:-eth1}`; exit 1 if none). Learners and checks use it instead of guessing names.
- `vm/colima/mira-vm.sh`: add `sch_netem sch_tbf` to the modules it loads (containers can't `modprobe`).

## 7. Labs

**M0 `m0-rdma-basics`** (rxe): h1 — h2 direct link, eth1 **unaddressed** at start.

1. Explore: `rdma link`, `ibv_devices`, `ibv_devinfo -d $(mira-dev)`; note the port state and GID table is empty of
   IPv4 GIDs. (No check.)
2. Address eth1 (10.0.0.1/24, 10.0.0.2/24). Checks: address present; the device's GID table contains the
   IPv4-mapped GID (`::ffff:10.0.0.x`), showing RoCEv2 GIDs come from IP addresses.
3. `ib_write_bw` (rdma-cm, `-R`) h1 server / h2 client; save client output to `/root/results/write_bw.txt`. Check:
   average BW > 0.
4. `ib_send_lat`; save to `/root/results/send_lat.txt`. Check: t_avg > 0.
5. rdma-cm with `rping` (10 iterations); save to `/root/results/rping.txt`. Check: completed pings present.
6. Counters: `rdma statistic show link $(mira-dev)/1`. Check: h1 `rcvd_pkts` (or the counter that proves traffic;
   confirm the name on 7.3.6) > 1000.

**M1 `m1-lossy-roce`** (rxe): h1, h2, h3 each on its own /24 to router r1 (`10.0.N.0/24`, r1 = `.254`). Hosts are
addressed; routes are **not** configured.

1. Route: add routes via r1 on all hosts. Check: h1→h2 and h3→h2 ping.
2. Baseline `ib_write_bw` h1→h2 across r1 (`-D` duration mode); save `/root/results/baseline.txt`. Check: BW > 0.
3. Loss: `tc qdisc add dev eth2 root netem loss <p>%` on r1 (toward h2); rerun, save `lossy.txt`. Checks:
   lossy BW < 50% of baseline; a retransmit/sequence-error counter on h1 or h2 > 0 (go-back-N evidence; confirm which
   rxe counters move on 7.3.6).
4. Contrast TCP: `iperf3` h1→h2 with and without the same loss; save `tcp_clean.txt`, `tcp_lossy.txt`. Check: both
   files have a result. README explains why TCP (SACK, cwnd) degrades gracefully while RoCE go-back-N collapses.
5. Stretch, tail-drop: replace netem with a `tbf` bottleneck on r1 eth2 (rate below the measured single-flow rate,
   small buffer); run h1→h2 and h3→h2 at once (2:1 incast); save `incast_h1.txt`, `incast_h3.txt` and
   `tc -s qdisc show dev eth2` to `r1_qdisc.txt` (on r1). Checks: tbf dropped > 0; both incast results present.
   README: congestion loss is what PFC (M3) and ECN/DCQCN (M5) remove.

Checks read saved result files or counters, not live qdisc state, so later tasks don't break earlier checks.
Loss %, rates, `-D` durations and buffer sizes are **tuned by prototype on both VMs** so `verify` passes reliably
(3 consecutive runs per arch) and the lossy/baseline contrast is obvious. amd64 is QEMU-emulated: thresholds are
relative (ratios), never absolute rates. Keep each lab's `verify` under about 5 minutes on amd64.

Each README ends with **What's real vs modelled** (real: rxe RoCEv2 stack, go-back-N, kernel routing and qdiscs;
modelled: link speed, a Linux qdisc standing in for switch buffers; not modelled: PFC/ECN, which come in M3/M5).

## 8. Gate, docs, release

- `make smoke-all`: per VM, after the P0 smoke, build the `mira` binary for the host OS/arch (in the Go container)
  and run `mira lab verify --all --context colima-<profile>` with `MIRA_HOST_IMAGE=…:dev`. Summary lines per arch
  per lab. Add `make labs-verify` for one VM (`MIRA_ARCH`).
- Docs: `docs/getting-started.md` (VM up, build or download `mira`, `mira doctor`, `mira lab start m0`),
  `docs/labs/index.md` and one page per lab that includes the lab README via `pymdownx.snippets`; nav updated;
  `README.md`/`docs/index.md` status lines updated. `docs-build --strict` passes.
- Release: merge to `main`, then tag `v0.1.0-alpha.1` (publishes versioned images per D14; pre-release tags don't
  move `:latest` or `:X.Y`).
