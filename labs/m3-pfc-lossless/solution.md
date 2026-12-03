# M3 solution

Every `mira-cli config` command is idempotent except `buffer profile add` (use `set` to change an existing profile).
Quote `'Ethernet0,Ethernet4|3'`.

## Task 1

```sh
# leaf1
mira-cli clear counters
# h3
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18515 &
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18516 &
# h1 and h2 together
ib_write_bw -R -F -D 8 -T 104 -d $(mira-dev) --bind_source_ip=10.0.1.1 -p 18515 10.0.3.1 | tee /root/results/t1_h1.txt
ib_write_bw -R -F -D 8 -T 104 -d $(mira-dev) --bind_source_ip=10.0.2.1 -p 18516 10.0.3.1 | tee /root/results/t1_h2.txt
# leaf1
mira-cli show queue counters Ethernet8 --json > /root/results/t1_queues.json
```

Two senders at line rate into one port: queue 3 overflows its threshold and tail-drops. rxe has no selective repeat,
so each loss makes the receiver discard everything after the gap (`out_of_seq_request` on h3, `rcvd_seq_err` and
retries on the senders) and the throughput collapses.

## Task 2

```sh
# leaf1
for p in Ethernet0 Ethernet4 Ethernet8 Ethernet12; do mira-cli config interface pfc priority $p 3 on; done
mira-cli show buffer information
# every host
mira-dcb pfc set dev eth1 prio-pfc 3:on
mira-dcb app add dev eth1 dscp-prio 26:3
# leaf1, then the incast as in task 1 (files t2_*)
mira-cli clear counters
mira-cli show queue counters Ethernet8 --json > /root/results/t2_queues.json
mira-cli show pfc counters --json > /root/results/t2_pfc.json
# h1, h2
mira-dcb pfc show dev eth1
```

`pfc_enable 3` makes PG 3 lossless with the derived headroom. When PG 3 of `Ethernet0` fills, leaf1 sends XOFF out
of `Ethernet0`; the agent on h1 holds priority 3 (`requests` grows) until the pause ends, so the loss moves into the
sender's queue and the switch queue never overflows.

## Task 3

```sh
# leaf1
mira-cli config buffer profile add lossless_hr --pool ingress_lossless_pool --size 0 --dynamic-th 0 --xoff 1600 --xon-offset 3000
mira-cli config buffer pg 'Ethernet0,Ethernet4|3' --profile lossless_hr
mira-cli clear counters
# incast again (files t3_*), then
mira-cli show priority-group watermark --json > /root/results/t3_small_pg.json
# formula: 2 x 1500 + 51 us x rate = 3000 + 6.375 x MIRA_PORT_SPEED (9375 at 1000 Mb/s, 4275 at 200 Mb/s)
mira-cli config buffer profile set lossless_hr --xoff 9375
mira-cli clear counters
# incast again (files t3_*b), then
mira-cli show priority-group watermark --json > /root/results/t3_fixed_pg.json
```

With 1600 B of headroom the in-flight packets after XOFF do not fit and are dropped (`headroom_overflow`). With the
formula value they do. Removing the assignment (`--profile none`) returns to the same derived value.

## Task 4

```sh
# solo: h4 server -p 18520, h1 client -T 104 -p 18520 10.0.4.1 -> t4_solo.txt
# incast, all -D 12 -T 104: h1 -p 18515, h2 -p 18516, h4 -p 18517 (to 10.0.3.1, servers on h3)
# 3 s later, h1 -> h4 victim (-D 8, -p 18520, h4 server -D 8) -> t4_victim.txt
```

h1's priority 3 is paused until the incast drains. The victim sits in the same priority queue on h1 and in the same
priority group on `Ethernet0`, so it is paused with the incast flow although its own path is free. Expect about a
third of the solo bandwidth (a fair share would be about two thirds).
