<!-- SPDX-License-Identifier: Apache-2.0 -->
# mira-traffic

AI collective traffic patterns over RDMA WRITE for the clab-mira-rdma labs (plan D76). Plain C11, libibverbs and
librdmacm only. Installed in the `mira-host` image as `/usr/local/bin/mira-traffic`.

## Usage

One process per rank, started on every host with the same job parameters. Rank 0 is the coordinator.

```sh
# h1 (rank 0) ... h4 (rank 3); the addresses are the hosts' RDMA interfaces, in rank order
mira-traffic run --pattern allreduce --rank 0 --hosts 10.0.1.1,10.0.2.1,10.0.3.1,10.0.4.1 --size 64M --iters 5 --out /root/results/job.json
mira-traffic run --pattern allreduce --rank 1 --hosts 10.0.1.1,10.0.2.1,10.0.3.1,10.0.4.1 --size 64M --iters 5
...
```

| Option | Default | Meaning |
|---|---|---|
| `--pattern` | required | `allreduce`, `alltoall`, `incast`, `mice` |
| `--rank`, `--hosts` | required | this rank's index, and one IPv4 address per rank (2..64) |
| `--size` | 64M | job size (K/M/G, up to 4G); see the patterns |
| `--iters`, `--warmup` | 5, 1 | timed iterations (max 100) and untimed warm-up iterations |
| `--qps` | 1 | RC QPs per used pair (max 8); the transfer is split across them |
| `--tos` | 106 | IP TOS through rdma-cm (as perftest `-T`): DSCP 26 plus ECT(0), so PFC and ECN match M3 to M5 |
| `--port` | 18700 | control TCP port; rdma-cm listens on port + 1 |
| `--dev` | any | require this RDMA device (the device is chosen by the rank's own address) |
| `--timeout`, `--step-timeout` | 120, 60 | join and connection setup timeout; per step timeout (seconds) |
| `--interval-us`, `--mice-ms` | 1000, 500 | mice: gap between 4 KB writes; step length when `--size 0` |
| `--out` | stdout | rank 0 writes the job JSON here; rank N writes `FILE.rankN.json` |

Exit status: 0 ok, 1 job failed, 2 usage error. Any peer failure (crash, error completion, stall, parameter
mismatch) makes every rank exit 1 with a message naming the cause; nothing hangs. Set `MT_DEBUG=1` to log cm events and
completion errors.

## Patterns

- `allreduce`: ring, reduce-scatter plus allgather, 2(N-1) steps; each step every rank writes `size/N` to its right
  neighbour. `bus_gbps` in the JSON is the NCCL-style bus bandwidth `2(N-1)/N * size / JCT`, comparable with the port speed.
- `alltoall`: one step, every rank writes `size/N` to every other rank at once.
- `incast`: one step, ranks 1..N-1 each write `size` to rank 0.
- `mice`: rank 1 is the elephant (`size` bytes to rank 0 per iteration); ranks 2..N-1 send 4 KB writes to rank 0 every
  `--interval-us` until the elephant is done. The mice latency is the write completion time (post to ACK), p50/p99/max
  over all mice, and per mouse rank. Needs at least 3 ranks. With `--size 0` there is no elephant: the step lasts
  `--mice-ms`, which gives the unloaded baseline.

QPs are persistent: the whole mesh (only the pairs the pattern needs) is set up before the clock starts, and rank 0
barriers every step over TCP.

## JSON (rank 0)

`jct_s` per iteration, `jct_min_s`/`jct_p50_s`/`jct_max_s`, `step_s[iteration][step]`, `agg_gbps` (all bulk bytes of all
ranks per median JCT), `bus_gbps` (allreduce), `peers[]` with `src`, `dst`, `bytes`, `seconds`, `gbps`, and for `mice`
a `mice` object with `all` and `per_rank` latency (`p50_us`, `p99_us`, `max_us`, `samples`).

## What is modelled

Data movement only: no reduction arithmetic, no GPU, no NCCL protocol. JCT is wall clock of the simulated fabric
(soft-RoCE hosts, simulated switch): compare settings with each other (PFC on or off, ECN thresholds, QPs), never with
real hardware. Step times include the TCP barrier between steps. The control socket carries only barriers and results;
all bulk data uses RDMA WRITE.

## Tests

`make traffic-test` (repo root) runs the pure logic (schedules, statistics, JSON writer, CLI, control wire format with
fuzzed decoders) in the `bpf-c` image under ASan and UBSan; no network or kernel modules needed.
