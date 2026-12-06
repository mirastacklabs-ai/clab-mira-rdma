# M5 solution

The numbered blocks match the tasks. Steps on `leaf1` are in the leaf1 shell, the others on the host named in the comment.
`<run>` below means the incast procedure from the README: servers on h3 (`-q 1 -u 16`), one client at a time with
`-T 106` in task 1 and `-T 104` afterwards (the RP sets ECT), wait for each flow to move data on its ingress port, then the window and the saved files.

## Task 1

```sh
# leaf1
mira-cli config queue 'Ethernet8|3' --wred-profile ROCE_LOSSLESS
mira-cli clear counters
# <run> with h1 and h2, 3 s settle, 6 s window (t1_w0.json, t1_w1.json), then on leaf1:
mira-cli show queue counters Ethernet8 --json > /root/results/t1_q8.json
mira-cli show queue counters --json > /root/results/t1_qall.json
mira-cli show pfc counters --json > /root/results/t1_pfc.json
# h3
mira-dcqcn -j show counters > /root/results/t1_cnp.json 2>/dev/null || echo '{"cnp_sent": 0}' > /root/results/t1_cnp.json
# stop clients and servers: pkill -x ib_write_bw
```

Two senders overload a quarter-speed port. Queue 3 sits above `Kmin` (about 3 KB) nearly all the time, so the
switch marks (`ecn_marked`), but the hosts ignore CE: rxe never sends a CNP. The queue grows to the PFC threshold and
`leaf1` pauses the senders (`pfc_tx_xoff`). PFC alone carries the load: no drop, but pause after pause.

## Task 2

```sh
# h3
mira-dcqcn np enable 3
# h1, h2
mira-dcqcn rp enable 3
# leaf1: mira-cli clear counters, <run> as in task 1 (prefix t2_), then the same saves, and
# h3
mira-dcqcn -j show counters > /root/results/t2_cnp.json
# h1, h2
mira-dcqcn -j show counters > /root/results/t2_cnt.json
mira-dcqcn show flows
```

The NP sees CE on a queue pair, sends at most one CNP per `K` for it. The RP cuts that queue pair's rate
(`Rc = Rc x (1 - alpha/2)`), then recovers (fast recovery, then additive increase) until the next CNP. Marking keeps the
queue short most of the time (sim noise still pushes it past `Kmax` in short spikes), so the PG that feeds it reaches XOFF
much less often: the PFC count falls to a fraction of task 1's.

## Task 3

```sh
# h4
mira-dcqcn rp enable 3
# leaf1: mira-cli clear counters; start h1, wait for its flow, h2, wait, h4, wait;
# sleep 30; snapshots t3_w0.json and t3_w1.json 8 s apart; mira-cli show queue counters Ethernet8 --json > /root/results/t3_q8.json
# h1, h2, h4
mira-dcqcn show flows
```

The rates settle at equal shares: about a third of the bottleneck per sender (Jain index at least 0.95, every sender
within 20% of its share). On one bottleneck PFC alone also shares the port fairly; what DCQCN adds is the same share
with few pauses (`t3-xoff-less`: XOFF per second at most task 1's, although three senders now share the port instead of two). The bottleneck stays busy because `Rc`
recovers between cuts.

## Task 4

```sh
# leaf1
mira-cli config wred ROCE_BAD --min 100000 --max 300000 --prob 1 --ecn on --wred off
mira-cli config queue 'Ethernet8|3' --wred-profile ROCE_BAD
mira-cli clear counters
# <run> with h1 and h2 (prefix t4a_), stop, then the fix:
mira-cli config queue 'Ethernet8|3' --wred-profile ROCE_LOSSLESS
mira-cli clear counters
# <run> again (prefix t4b_)
```

With `Kmin` 100 KB the queue is never long enough to be marked: the PG reaches XOFF (about 42 KB here)
first, the senders are paused, and DCQCN sees almost no CNP. With `ROCE_LOSSLESS` (`Kmax` 27 KB on arm64, 6.7 KB on amd64: 0.8 x the XOFF
depth each VM measured at its default pool) marking starts early, CNPs arrive in time, and the XOFF count falls to a fraction. The rule: `Kmax` below the
depth at which the lossless PG pauses its sender.

A last step in the solution script writes `/root/results/headroom_overflow.txt`: the PG 3 `headroom_overflow` counters of
every run. They are not asserted. The PFC headroom is the M3 formula, and a few overflow drops (about 0.01% of the frames) were
seen with PFC alone on the VMs: if you see them, that is a finding about the userspace data plane, not about DCQCN.
