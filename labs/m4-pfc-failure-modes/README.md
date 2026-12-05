# M4: PFC deadlock, pause storms and the watchdog

Goal: see how PFC, the thing that makes a fabric lossless, can freeze it. You build a deadlock from a routing loop
of buffers, break it with the PFC watchdog, trigger a pause storm from a misbehaving host, and then fix the root cause
(the routing).

```text
 h1 --- sw1 -------- sw2 --- h2        clockwise: sw1 -> sw2 -> sw3 -> sw4 -> sw1
         |  10.1.12.0  |               swN eth1 = Ethernet0 (host)
   10.1.41.0       10.1.23.0           swN eth2 = Ethernet4 (clockwise neighbour)
         |  10.1.34.0  |               swN eth3 = Ethernet8 (counter-clockwise neighbour)
 h4 --- sw4 -------- sw3 --- h3
```

Four `mira-switch` nodes in a ring (`sw1` to `sw4`), one host on each: `hN` is `10.0.N.1` behind `swN` (`10.0.N.254`).
Ring link `swN:eth2` to `sw(N+1):eth3` is `10.1.<N><N+1>.0/24` with `swN` as `.1` (`sw4:eth2` to `sw1:eth3` is
`10.1.41.0/24`). Every switch forwards everything **clockwise** with one aggregate route. Hosts address their peers
two hops away:

| host | address | sends to |
|---|---|---|
| h1 | 10.0.1.1 | h3 (10.0.3.1), via sw2 |
| h2 | 10.0.2.1 | h4 (10.0.4.1), via sw3 |
| h3 | 10.0.3.1 | h1 (10.0.1.1), via sw4 |
| h4 | 10.0.4.1 | h2 (10.0.2.1), via sw1 |

Every ring link therefore carries two flows (one local, one in transit). The ring ports (`Ethernet4`, `Ethernet8`)
are set to a quarter of the host port speed when the lab starts, so the two flows overload every ring link (at least
2:1 on any VM, because the RoCE senders cannot all reach line rate on the slower VMs). With PFC, the
buffer of each switch waits for the next one around the ring: a cyclic buffer dependency.

```sh
docker exec -it clab-mira-m4-pfc-failure-modes-sw1 bash   # also sw2..sw4, h1..h4
```

Run `mira lab check` at any time and `mira lab hint` when stuck. Checks compare counters, so they work at any
simulated speed. This lab needs about ten containers; stop other labs first. Results go under `/root/results/`;
all samples and checks in this lab are on `sw1` (or on the host named in the task).

The same two commands run on every host. Set `ME` to the host's own address, `PEER` to its peer from the table, `CPORT`
to the port of the flow the host sends (h1 18511, h2 18512, h3 18513, h4 18514) and `SPORT` to the port of the flow it
receives (h1 18513, h2 18514, h3 18511, h4 18512). Every flow has its own port:

```sh
# server (all hosts first)
ib_write_bw -R -F -D 100 -p $SPORT -d $(mira-dev) --bind_source_ip=$ME
# client (then all hosts), priority 3
ib_write_bw -R -F -D 100 -T 104 -u 16 -p $CPORT -d $(mira-dev) --bind_source_ip=$ME $PEER > /root/results/t1_$(hostname).txt &
```

First ping each host's peer once: the switches learn their next hops, so the first RDMA CM handshake is not dropped
at a cold neighbour entry and retried for 20 seconds or more. Start the clients **one at a time**, and wait until each
flow has exchanged addresses with its server (the client prints `remote address`; run it under `stdbuf -oL` so the
line shows up at once) before starting the next. Once the first flows saturate the ring, the RDMA CM handshake of a
late client can be delayed behind full buffers, retried, and then rejected by the server (`RDMA_CM_EVENT_REJECTED` in
the client output, and the client exits). The server then sits on a half-open connection: a restarted client
connects (its `RC ... RTS` queue pair is up) but never gets an address exchange and never sends. A flow that never
starts breaks the cycle and the deadlock does not form. If a client exits or has no `remote address` line, restart
its server (whose output then also lacks `remote address`) and then the client. The ring ports run at a quarter of the host speed, set when the lab starts.

The clients use `-u 16` (RC local ACK timeout, about 268 ms instead of perftest's default `-u 14`, about 67 ms). The
timeout must exceed the worst pause and queueing delay on the path: with PFC pausing a priority for 100 ms or more, a
short timer fires, the sender replays (go-back-N), and on rxe a replay in the middle of a message can make the responder
answer with an invalid-request NAK. The client then ends with `IBV_WC_REM_INV_REQ_ERR` (status 9) and exits, although no
switch dropped anything (counters: `completer_retry_err`, `duplicate_request`). Real stacks have the same knob (NCCL:
`NCCL_IB_TIMEOUT`).
The value is a trade-off: it must exceed the worst ACK stall on the path (about 185 ms measured on the amd64 VM), or the
client breaks; but too long a timer slows recovery after the watchdog drops packets (a dropped packet is only
retransmitted when the timer expires). At `-u 18` (about 1.07 s) the flows resumed slowly (about
4% of the ring rate, against 6-30% at `-u 16`), so the lab uses `-u 16`.

## Task 1: Build the deadlock

Enable PFC for priority 3 on every switch port and on every host, then start the four flows:

```sh
# on every switch
for p in Ethernet0 Ethernet4 Ethernet8; do mira-cli config interface pfc priority $p 3 on; done
# on every host
mira-dcb pfc set dev eth1 prio-pfc 3:on
mira-dcb app add dev eth1 dscp-prio 26:3
# servers, then clients on all four hosts (see above), then on sw1, a few seconds after the last client started:
mira-cli show pfc counters Ethernet4
mira-cli show queue counters Ethernet4
```

The ring is oversubscribed, so every switch fills its ingress buffer and pauses its upstream neighbour, which
cannot send because **its** egress is paused by the next switch, all the way around. Nothing moves, forever. Prove
it with two samples five seconds apart on `sw1`:

```sh
mira-cli show queue counters Ethernet4 --json > /root/results/t1_q_a.json
mira-cli show pfc counters Ethernet4 --json > /root/results/t1_pfc_a.json
sleep 5
mira-cli show queue counters Ethernet4 --json > /root/results/t1_q_b.json
mira-cli show pfc counters Ethernet4 --json > /root/results/t1_pfc_b.json
```

Checks: queue 3 of `Ethernet4` sent almost nothing between the samples but still holds bytes; priority 3 on that
port was paused (`pause_duration_us`) for the whole interval; and pause refreshes (`pfc_rx`) kept arriving. A busy
but congested link looks different: it keeps sending. Whether the ring deadlocks at once or after some seconds
depends on timing; if the queue still moves, wait a little longer and sample again. Also try stopping the clients:
the pauses stay.

## Task 2: Break it with the PFC watchdog

The PFC watchdog (SONiC `PFC_WD`) watches each lossless queue. If it is paused continuously for `detection-time`
while frames wait, it declares a **storm** and (action `drop`) drops the queue's frames and ingress until pause frames
have stopped for `restoration-time`. One watchdog on the cycle is enough. Start it on `sw1`, while the deadlock is in
place:

```sh
mira-cli show pfcwd config
mira-cli config pfcwd start --action drop --detection-time 200 --restoration-time 200
sleep 8
# one tx_bytes sample of queue 3 per second for 20 s, one value per line
: > /root/results/t2_series.txt
for i in $(seq 21); do
  mira-cli show queue counters Ethernet4 --json | jq '[.ports[0].queues[] | select(.queue == 3)][0].tx_bytes' >> /root/results/t2_series.txt
  sleep 1
done
mira-cli show pfcwd stats Ethernet4
mira-cli show pfcwd stats Ethernet4 --json > /root/results/t2_wd.json
```

Checks: `StormDetected` is above 0 on queue 3 of `Ethernet4`, packets were dropped, and the queue is **alive**: its
`tx_bytes` grew in at least 60% of the 1 s samples (a deadlock sends 0 in every second). The check counts seconds with
traffic, not the average rate, because the recovery is bursty by nature: the watchdog breaks the cycle, the flows resume,
the routing may close the cycle again, the queues stall, and 200 ms later the watchdog fires again (so storms can keep
rising; one break that stays broken also passes). The watchdog treats the symptom; the cycle comes back as long as the routing is unchanged, and the cure is
removing the cycle (task 4). Dropping is the price: the watchdog trades the lossless guarantee for liveness.

## Task 3: A pause storm from a host

A failing NIC or a bad driver can send PFC pause frames continuously. A lossless switch port obeys, its queue backs
up, and the damage spreads. `mira-dcb pfc storm` makes a host do exactly that (a debug command, not real `dcb`).

Stop all flows first, let the ring drain, clear the counters on `sw1`, and keep one flow running **toward** h1 so
that `sw1` has frames waiting for the stormed port: h3 sends to h1 (server on h1 `-D 16`, client on h3 `-D 16`).
Then on h1:

```sh
mira-dcb pfc storm dev eth1 prio 3 --duration 6
```

Three seconds after the storm ended, on `sw1`:

```sh
mira-cli show pfcwd stats
mira-cli show pfcwd stats --json > /root/results/t3_wd.json
mira-cli show pfc counters --json > /root/results/t3_pfc.json
```

Checks: the watchdog on `Ethernet0` (the port facing h1) detected a storm, restored the queue after the storm
stopped (`Restored` above 0), and `sw1` counted the PFC frames received on that port.

## Task 4: Fix the routing

A watchdog is a safety net, not a design. The root cause is the cycle: every flow crosses the link from `sw4` to
`sw1` in a ring of clockwise paths. Use paths that make no cycle of buffer dependencies, for example up/down routing:
never use the `sw4`-`sw1` link. Then h3 reaches h1 through `sw2` and h4 reaches h2 through `sw3`, counter-clockwise.

```sh
# sw2
ip route replace 10.0.1.0/24 via 10.1.12.1
# sw3
ip route replace 10.0.1.0/24 via 10.1.23.1
ip route replace 10.0.2.0/24 via 10.1.23.1
# sw4
for n in 1 2 3; do ip route replace 10.0.$n.0/24 via 10.1.34.1; done
# sw1: turn the watchdog off again, clear counters
mira-cli config pfcwd stop
mira-cli clear counters
```

Stop the old flows, ping each peer once (the paths are new), restart all four with `-D 20` (client output to
`/root/results/t4_<host>.txt`, h1 last: only its flow crosses `Ethernet4` on `sw1` now), and sample queue 3
of `Ethernet4` on `sw1` twice, five seconds apart (`t4_q_a.json`, `t4_q_b.json`). Checks: the route on `sw4`, the
watchdog is off, traffic keeps flowing on `sw1`, and the flows of h3 and h4 (whose paths changed) finished with a
bandwidth result. No deadlock, and no watchdog needed.

## What's real vs modelled

- **Real:** the Linux RDMA stack on the hosts (rxe, `rdma_cm`, perftest); the PFC frame format and semantics
  on the wire (class-enable vector, quanta, XOFF/XON, refresh); kernel routing state on the switches.
- **Modelled:** the switches. Lossless queues charge their backlog to a separate `egress_lossless_pool` (as in SONiC),
  so a deadlocked ring does not starve control traffic (ARP, ICMP, RDMA CM on queue 0) in the lossy pool.
  Shared buffer, priority-group accounting, thresholds, pause timing, and the watchdog
  run in a userspace data plane at a scaled rate (1 Gb/s sim stands for 400G real; buffers keep the buffer time).
  Whether and how fast a ring deadlocks depends on this model's buffer sizes and timing, not on an ASIC's: the
  userspace data plane's buffering, the hosts' pacing at the port rate, and the fixed headroom slack added for it
  (decision D33) all shift when the cycle closes and how much is queued when it does. After the watchdog fires, the
  rate is bursty (the cycle re-forms and RC retransmits the dropped frames), which is why the check tests liveness (traffic in most seconds), not a rate. Host PFC
  is an eBPF agent holding packets in a qdisc, and the pause storm is a debug generator, not a failing NIC.
- **rxe, not real NICs:** after the watchdog's drops the RC flows retransmit (go-back-N). On rxe a replay that lands in
  the middle of a message can make the responder NAK "invalid request", and the QP dies (status 9). Real RoCE NICs
  recover by retransmission. The lab therefore checks the ring's liveness, not individual flows, and a flow may end
  early in task 2.
- **Real, and a lesson:** the RC ACK timeout. Pauses longer than the timer cause retransmits, and on rxe a mid-message
  replay can break the queue pair (status 9). The lab sets `-u 16`; a real fabric needs the timeout above its worst
  pause or queueing time, too. The exact failure on a given NIC differs, since hardware often retries instead of failing.
- **Not modelled:** per-NIC buffers, VLAN/PCP based PFC, link-level pause, ECN/DCQCN (they would reduce the load
  that makes the deadlock likely; see M5).
