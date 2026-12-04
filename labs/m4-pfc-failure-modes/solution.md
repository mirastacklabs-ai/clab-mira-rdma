# M4 solution

Per-host values: `ME` is the host's own address, `CPORT`/`SPORT` the ports of the flow it sends/receives (h1 18511/18513,
h2 18512/18514, h3 18513/18511, h4 18514/18512), `PEER` the address of its peer (h1: 10.0.1.1 to 10.0.3.1,
h2: 10.0.2.1 to 10.0.4.1, h3: 10.0.3.1 to 10.0.1.1, h4: 10.0.4.1 to 10.0.2.1).

## Task 1

```sh
# every switch (sw1..sw4)
for p in Ethernet0 Ethernet4 Ethernet8; do mira-cli config interface pfc priority $p 3 on; done
# every host
mira-dcb pfc set dev eth1 prio-pfc 3:on
mira-dcb app add dev eth1 dscp-prio 26:3
ib_write_bw -R -F -D 100 -p $SPORT -d $(mira-dev) --bind_source_ip=$ME &                          # servers first
ib_write_bw -R -F -D 100 -T 104 -p $CPORT -d $(mira-dev) --bind_source_ip=$ME $PEER > /root/results/t1_$(hostname).txt &
# sw1, after ~12 s
mira-cli show queue counters Ethernet4 --json > /root/results/t1_q_a.json
mira-cli show pfc counters Ethernet4 --json > /root/results/t1_pfc_a.json
sleep 5
mira-cli show queue counters Ethernet4 --json > /root/results/t1_q_b.json
mira-cli show pfc counters Ethernet4 --json > /root/results/t1_pfc_b.json
```

Start the clients one at a time (h1, h2, h3, h4) and wait for each connection (one more `RC ... RTS` queue pair in
`rdma res show qp` on that host) before the next: a CM handshake that races the saturated ring can be rejected (the client exits with `RDMA_CM_EVENT_REJECTED`:
start it again).

All four ring egress queues are paused by the next switch and every ingress buffer is full, so the cycle is closed:
tx bytes stay flat, `pause_duration_us` grows at the rate of the clock, `pfc_rx` keeps counting refreshes, and
queue 3 keeps its bytes.

## Task 2

```sh
# sw1, with the deadlock in place
mira-cli config pfcwd start --action drop --detection-time 200 --restoration-time 200
sleep 8
mira-cli show queue counters Ethernet4 --json > /root/results/t2_q_a.json
sleep 10
mira-cli show queue counters Ethernet4 --json > /root/results/t2_q_b.json
mira-cli show pfcwd stats Ethernet4 --json > /root/results/t2_wd.json
```

After 200 ms of continuous pause with frames queued the watchdog flags the queue (`stormed`), drops its frames and the
frames that arrive, and so empties `sw2`'s ingress buffer: the cycle is open and the other switches resume. The
watchdog restores the queue 200 ms after the last pause frame. Dropping breaks the lossless promise for those frames.

## Task 3

```sh
# stop all flows (pkill -x ib_write_bw on all hosts), wait ~5 s, then sw1:
mira-cli clear counters
# h1: server; h3: client toward h1 (both -D 16)
ib_write_bw -R -F -D 16 -p 18513 -d $(mira-dev) --bind_source_ip=10.0.1.1                                       # h1
ib_write_bw -R -F -D 16 -T 104 -p 18513 -d $(mira-dev) --bind_source_ip=10.0.3.1 10.0.1.1                       # h3
# h1, 3 s after the client started
mira-dcb pfc storm dev eth1 prio 3 --duration 6
# sw1, 3 s after the storm ended
mira-cli show pfcwd stats --json > /root/results/t3_wd.json
mira-cli show pfc counters --json > /root/results/t3_pfc.json
```

`Ethernet0` receives pause frames continuously, so the queue toward h1 is paused with frames waiting. The watchdog
sees a storm, drops, and restores after the pause frames stop.

## Task 4

```sh
# sw2
ip route replace 10.0.1.0/24 via 10.1.12.1
# sw3
ip route replace 10.0.1.0/24 via 10.1.23.1; ip route replace 10.0.2.0/24 via 10.1.23.1
# sw4
for n in 1 2 3; do ip route replace 10.0.$n.0/24 via 10.1.34.1; done
# sw1
mira-cli config pfcwd stop; mira-cli clear counters
# restart the four flows with -D 70 (client output to /root/results/t4_<host>.txt), then on sw1 after ~8 s
mira-cli show queue counters Ethernet4 --json > /root/results/t4_q_a.json
sleep 5
mira-cli show queue counters Ethernet4 --json > /root/results/t4_q_b.json
```

No flow uses the `sw4`-`sw1` link any more, so no cycle of buffer dependencies exists: pauses propagate along a chain
and always end at a queue that drains. The links are still oversubscribed (PFC slows the senders) but nothing
deadlocks, and no watchdog is needed.
