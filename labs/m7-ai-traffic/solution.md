# M7 solution

The numbered blocks match the tasks. `<job>` means one job: on h2, h3 and h4 (ranks 1 to 3)
`. /root/job.env; mira-traffic run --pattern <p> --rank <n> --hosts $HOSTS --size $SZ --iters $ITERS &`, then on h1 the same with
`--rank 0 ... --out /root/results/<run>.json` in the foreground. Around it, on `leaf1`, `mira-cli clear counters` first
and `mira-cli show pfc counters --json > /root/results/<run>_pfc.json` and `mira-cli show queue counters --json >
/root/results/<run>_q.json` after.

## Task 1

```sh
# <job> with --pattern allreduce, run t1
# h1
. /root/job.env; f=/root/results/t1.json
awk -v j="$(mt-get $f jct_p50_s)" -v s="$(mt-get $f size_bytes)" 'BEGIN{ print 2 * 3 / 4 * s * 8 / j / 1e9 }' > /root/results/t1_busbw.txt
```

A ring allreduce of `S` bytes over `N = 4` ranks moves `2(N-1)/N x S` over each link (6 steps of `S/4`). Bus bandwidth is that
volume per second, `2(N-1)/N x S x 8 / JCT`, so it compares with the port speed whatever `N` is. It stays below the line
rate: the hosts, the barrier after each step and the switch hop cost the rest.

## Task 2

```sh
# <job> with --pattern alltoall, run t2_base, then on leaf1 slow the port toward h1:
mira-cli config save
jq --arg s "$(( $MIRA_PORT_SPEED / 4 ))" '.PORT.Ethernet0.speed = $s' /etc/mira/config_db.json > /tmp/over.json
mira-cli config reload /tmp/over.json
for p in Ethernet0 Ethernet4 Ethernet8 Ethernet12; do mira-cli config interface pfc priority $p 3 on; done
# <job> again, run t2_over
```

Every rank sends `S/4` to h1, and h1's port now drains at a quarter of the line rate: three flows share it, the lossless
queue fills and `leaf1` pauses the senders. A paused sender cannot send its other flows either (PFC pauses a priority,
not a flow), so the whole all-to-all is held back by one port: the JCT is a multiple of the baseline. The baseline already
shows XOFF (three senders share every egress queue and the simulated hosts send in bursts), so the pause counts are
the mechanism, not the measure.

## Task 3

```sh
# <job> with --pattern incast, run t3_off (no ECN profile on the queue, agents off), then:
# leaf1
mira-cli config queue 'Ethernet0|3' --wred-profile ROCE_LOSSLESS
# h1
mira-dcqcn np enable 3
# h2, h3, h4
mira-dcqcn rp enable 3
# <job> again, run t3_on, then on h1:
mira-dcqcn -j show counters > /root/results/t3_cnp.json
```

With the profile the queue toward h1 marks CE, h1 sends CNPs, and the three senders cut their rates, so the queue stays
shorter and the PFC load falls. The JCT does not improve: DCQCN keeps the port a little below full (M5), so the job takes
somewhat longer than with PFC alone.

## Task 4

```sh
# leaf1: take the profile off the queue, so the elephant and the mice share an unmanaged queue
mira-cli config queue 'Ethernet0|3' --wred-profile none
# <job> --pattern mice --size 0 --mice-ms 2000 --iters 3, run t4_idle
# <job> --pattern mice --size $SZ --iters 3, run t4_off
# leaf1
mira-cli config queue 'Ethernet0|3' --wred-profile ROCE_LOSSLESS
# <job> --pattern mice --size $SZ --iters 3, run t4_on
```

The idle p50 is the base cost of one 4 KB write through the fabric. With the elephant every mouse waits behind the
elephant's bytes in the same queue (and behind its pauses): the median is a multiple of the idle value and the p99 more. With
ECN and DCQCN the elephant is slowed before the queue builds, the mice find a short queue, and both the median and the tail fall.
Separating the mice by traffic class is the other fix; this job sends everything with one ToS.
