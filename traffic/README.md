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
| `--ack-timeout` | 16 | RC ACK timeout exponent, 4.096 us * 2^N (16 = 268 ms, D39); set on every active rdma-cm id and part of the join comparison |
| `--out` | stdout | rank 0 writes the job JSON here; rank N writes `FILE.rankN.json` |

Exit status:

| Code | Meaning |
|---|---|
| 0 | ok |
| 1 | job failed (crash, stall, timeout, parameter mismatch, lost peer); every rank exits 1 with a message naming the cause |
| 2 | usage error |
| 3 | fabric/QP failure: an error completion or a fatal device event (QP fatal/req err/access err, CQ err, device fatal, port err) |

Nothing hangs: any failure on any rank ends all ranks. Exit 3 comes with a failure record (`status: "failed"`,
`kind: "qp_failure"`, `rank`, `peer`, `qp`, `qp_num`, `wc_status_str`, `vendor_err`, `async_events`, `counters`, `message`):
rank 0 writes it to `--out`, other ranks to `FILE.rankN.json` (only the message when the failure was learned from
another rank). `counters` are this rank's own rxe hw_counters that changed (plus the transport-error ones), so the
receiver's `rcvd_seq_err` and friends are in the receiver's file. Set `MT_DEBUG=1` to log cm events, async events and
completion errors. Result files are written to a temporary name and renamed.

Join check: every rank sends a hash of the host list, port, step timeout and ack timeout together with the job
parameters; rank 0 also checks that each rank connects from `hosts[rank]`. Any mismatch aborts the job.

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
a `mice` object with `all` and `per_rank` latency (`p50_us`, `p99_us`, `max_us`, `samples`, `dropped`, `skipped`; no samples gives `null` percentiles). `skipped` counts mice not sent because the QP's write window was full.

## What is modelled

Data movement only: no reduction arithmetic, no GPU, no NCCL protocol. JCT is wall clock of the simulated fabric
(soft-RoCE hosts, simulated switch): compare settings with each other (PFC on or off, ECN thresholds, QPs), never with
real hardware. Step times include the TCP barrier between steps. The control socket carries only barriers and results;
all bulk data uses RDMA WRITE.

## Tests

`make traffic-test` (repo root) runs the pure logic (schedules, statistics, JSON writer, CLI, control wire format with
fuzzed decoders) in the `bpf-c` image under ASan and UBSan; no network or kernel modules needed.

## Known behaviour on lossy fabrics

A QP can die when the fabric drops packets and nothing pauses the senders. `mira-traffic` reports it as exit 3 with a
failure record (see above), never as a hang, and names the first non-flush completion status, `qp_num`, `vendor_err`,
the async events and the local rxe counters. A bare `WR_FLUSH_ERR` with no async event is reported as "QP entered
error; provider reported no cause": the flush is the symptom of an earlier failure, not the cause. The labs that run
these patterns use lossless (PFC) fabrics; use `--ack-timeout` (default 16, 268 ms) to trade retry latency on lossy ones.

What was measured (arm64 lab VM, rxe, 4 hosts behind one mira-switch, link MTU 1500, 1 Gb/s ports, default lossy queues,
no PFC, `alltoall --qps 2 --ack-timeout 16`):

| Run | Result |
|---|---|
| PFC on, all four patterns, `--qps 2` | exit 0 on every rank |
| PFC off, `alltoall --size 64M --iters 3` | exit 0; the fabric dropped packets: over the run the four rxe devices counted 1167 `rcvd_seq_err`, 1209 `out_of_seq_request`, 3397 `duplicate_request`, 1286 `completer_retry_err`, `retry_exceeded_err` 0; JCT about 1.5 s vs 0.6 s with PFC |
| PFC off, `alltoall --size 256M --iters 3` | exit 0; 5315 `rcvd_seq_err`, 5762 `completer_retry_err`, `retry_exceeded_err` 0; JCT about 6.1 s |

So go-back-N recovery from tail drops was exercised heavily and slowed the job 2.5 to 10 times, but with these settings no
QP died and no failure record was produced; `rdma res show qp` sampled twice a second never showed a QP in `ERR`. The
earlier failure (a QP flushed mid-run, reported as "peer unreachable") could therefore not be reproduced here, and its
root cause is **not confirmed**. The working hypothesis is mid-message replay after drops on a QP with several MiB in
flight (known to kill rxe QPs, see the M4 lab notes), possibly made worse by the rdma-cm default ACK timeout that
`--ack-timeout` now replaces; a new occurrence will now be diagnosable from the failure record. rxe dynamic debug
(`module rdma_rxe +p`) was enabled during both PFC-off runs; the kernel log capture came back empty, so it added no evidence.
