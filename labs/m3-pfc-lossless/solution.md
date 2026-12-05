# M3 solution

Every `mira-cli config` command is idempotent except `buffer profile add` (use `set` to change an existing profile).
Quote `'Ethernet0,Ethernet4|3'`.

## Task 1

```sh
# leaf1
mira-cli clear counters
# h3
ib_write_bw -R -F -D 8 -q 4 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18515 &
ib_write_bw -R -F -D 8 -q 4 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18516 &
# h1 and h2 together
ib_write_bw -R -F -D 8 -q 4 -T 104 -d $(mira-dev) --bind_source_ip=10.0.1.1 -p 18515 10.0.3.1 | tee /root/results/t1_h1.txt
ib_write_bw -R -F -D 8 -q 4 -T 104 -d $(mira-dev) --bind_source_ip=10.0.2.1 -p 18516 10.0.3.1 | tee /root/results/t1_h2.txt
# leaf1
mira-cli show queue counters Ethernet8 --json > /root/results/t1_queues.json
```

Two senders into one port, four queue pairs each (`-q 4`, so even a slow host offers well over the port rate): queue 3 overflows its threshold and tail-drops. rxe has no selective repeat,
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
# formula: 2 x 1500 + 51 us x rate + 128 x 2112 B in-flight frames + 60000 B margin
#          = 333336 + 6.375 x MIRA_PORT_SPEED (339711 at 1000 Mb/s, 334611 at 200 Mb/s);
#          mira-cli show buffer information shows the same value
mira-cli config buffer profile set lossless_hr --xoff 339711   # 334611 on the amd64 VM
mira-cli clear counters
# incast again (files t3_*b), then
mira-cli show priority-group watermark --json > /root/results/t3_fixed_pg.json
```

With 1600 B of headroom the in-flight packets after XOFF do not fit and are dropped (`headroom_overflow`). With the
formula value they do. Removing the assignment (`--profile none`) returns to the same derived value.

## Task 4

```sh
# solo: h4 server -p 18520 -D 12, h1 client -T 104 -D 12 -> t4_solo.txt; on leaf1, 4 s in:
mira-cli show queue counters Ethernet12 --json > /root/results/t4_s0.json; sleep 3
mira-cli show queue counters Ethernet12 --json > /root/results/t4_s1.json
# h3: server -p 18515 -D 30; h1: incast client -T 104 -p 18515 -D 30; h4: victim server -p 18520 -D 12
mira-dcb pfc storm dev eth1 prio 3 --duration 20      # h3, the stuck receiver
# leaf1: wait for Ethernet0 XOFF to climb, then h1 starts the victim (-D 12 -T 104 -p 18520 10.0.4.1) -> t4_victim.txt
# leaf1, 2 s later: t4_h0.json, then 3 s later t4_h1.json (same command as the solo pair)
```

h3's pauses stop `Ethernet8` queue 3; the buffer fills and `leaf1` sends XOFF out of `Ethernet0`. h1's host agent
holds all of priority 3, so the victim (same priority, same host queue and same priority group) stops, although
`Ethernet12` is idle. When the storm ends the victim resumes and finishes: PFC delays, it does not drop.
