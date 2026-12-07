# M10 solution

Steps on a switch are typed on that switch, steps on `h1`..`h4` on that server. `<job>` is the incast of the README
(counters cleared, servers on the receiver, `h1` first, `h2` six seconds later, window snapshots on both leaves 10 s and 25 s
in). Stop all flows with `pkill -x ib_write_bw` on every server between runs.

## Ticket 1: faults on leaf2 (QoS)

```sh
mira-cli show qos map dscp-tc          # leaf2: DSCP 26 sits in TC 0, leaf1 has it in TC 3
mira-cli show queue counters Ethernet0 # during <job>: queue 0 carries the job and drops, queue 3 is empty
mira-cli show buffer information       # leaf2: priority 3 is not lossless on Ethernet8 (toward spine1)
# leaf2
mira-cli config qos dscp-tc 26 3
mira-cli config interface pfc priority Ethernet8 3 on
mira-cli config save
```

Run `<job>` again (tag `t1`): queue 3 of `Ethernet0` carries the packets, no drops, queue 0 idle; `leaf1` pauses the senders.

## Ticket 2: faults in ECN and DCQCN (leaf2 queue, h3, h2)

```sh
# leaf2: no marks. mira-cli show wred: ROCE_LOSSLESS exists but no queue uses it
mira-cli config queue 'Ethernet0|3' --wred-profile ROCE_LOSSLESS
mira-cli config save
# h3: marks arrive but no CNP leaves (np_ce 0 or cnp_sent 0): the notification point is off
mira-dcqcn np enable 3
# h2: only h1 slows down (rate_cuts), h2 keeps its rate: the reaction point is off
mira-dcqcn rp enable 3
```

Run `<job>` again (tag `t2`) and save the counters named in the README. Marks on queue 3, CNPs from h3, rate cuts on both
senders, both senders within a factor of two of each other, and the XOFF rate at `leaf1` at most three quarters of the `t1` run.

## Ticket 3: faults in BGP and ECMP (leaf1)

```sh
vtysh -c 'show bgp summary'            # leaf1: the neighbor 10.255.2.1 (spine2) is Idle: remote-as 65099
vtysh -c 'configure terminal' -c 'router bgp 65011' -c 'neighbor 10.255.2.1 remote-as 65002'
# wait up to 40 s; mira-cli show ip route: two next hops toward 10.0.3.0/24
mira-cli config save
jq '.ECMP.global.hash_fields = "src_ip,dst_ip,proto,src_port,dst_port"' /etc/mira/config_db.json > /tmp/c.json
mira-cli config reload /tmp/c.json
mira-cli config save
```

One flow with 32 queue pairs from `h1` to `h3` (tag `t3` on `leaf1`): both uplinks (`Ethernet8`, `Ethernet12`) carry traffic,
the smaller at least a quarter of the larger. With only the BGP fix one uplink carries everything: the hash looks at
the IP pair only, and all queue pairs share it.

## Ticket 4: faults in link speed and ECN thresholds (leaf2, toward h4)

```sh
mira-cli show interfaces status        # leaf2: Ethernet4 runs at a twentieth of the speed, Ethernet0 at a quarter
mira-cli show wred                     # queue Ethernet4|3 has LATE_ECN (400 KB to 800 KB), far above the XOFF depth
mira-cli config save
jq '.PORT.Ethernet4.speed = .PORT.Ethernet0.speed' /etc/mira/config_db.json > /tmp/c.json
mira-cli config reload /tmp/c.json
mira-cli config queue 'Ethernet4|3' --wred-profile ROCE_LOSSLESS
mira-cli config save
```

`<job>` into `h4` (tag `t4`, ports 18517 and 18518): queue 3 of `Ethernet4` marks and drops nothing, and the rate on
`Ethernet4` is about the same as `Ethernet0` in your `t2` run (at least 50%).
