# M6 solution

Steps on a switch are typed on that switch, steps on `h1`..`h4` on that server. `<flow>` means the procedure of the
README (server, client, wait until `Ethernet0` of `leaf1` receives data, then the window); stop all flows with
`pkill -x ib_write_bw` on every server between runs.

## Task 1

```sh
# leaf2: the neighbor statement of spine1 on the first link names the wrong AS (65011 is leaf1's)
vtysh -c 'configure terminal' -c 'router bgp 65012' -c 'neighbor 10.255.3.1 remote-as 65001'
# wait up to 40 s, then
vtysh -c 'show bgp summary'
mira-cli show ip route          # leaf1: 10.1.x.0/24 via Ethernet16 and Ethernet20; leaf2: 10.0.x.0/24 via four links
```

Two next hops on `leaf1`: the paths through the two spines have the same AS-path length, `as-path multipath-relax`
lets different ASNs count as equal, and `maximum-paths 4` puts them all into the table.

## Task 2

```sh
# h2: fabric-flow serve eth1 (aligned, tag t2a) or fabric-flow serve eth2 (cross-rail, tag t2b)
# h1: fabric-flow send eth1 10.0.2.1  (aligned)   or   fabric-flow send eth1 10.1.2.1  (cross-rail)
# leaf1, with the flow running
fabric-snap t2a_w0; sleep 8; fabric-snap t2a_w1
```

Aligned: `Ethernet0` rx equals `Ethernet4` tx, the uplinks stay at about zero. Cross-rail: `Ethernet0` rx equals
`Ethernet16` plus `Ethernet20` tx, and the data leaves `leaf2` on `Ethernet4` (toward `h2` `eth2`).

## Task 3

```sh
# <flow> cross-rail, window on leaf1 as t3a: one uplink carries it all (hash_fields = src_ip,dst_ip)
# stop the flows, then on leaf1
mira-cli config save
jq '.ECMP.global.hash_fields = "src_ip,dst_ip,proto,src_port,dst_port"' /etc/mira/config_db.json > /tmp/c.json
mira-cli config reload /tmp/c.json
# <flow> again, window t3b
```

All queue pairs of the flow pair have identical IPs and UDP destination port, so only the UDP source port can tell
them apart. With it in the hash the 32 queue pairs spread over both uplinks.

## Task 4

```sh
# <flow> cross-rail with the same seed everywhere (0), window on leaf2 as t4a: two of Ethernet16/20/24/28 are idle
# stop the flows; on leaf1, spine1, spine2 and leaf2 (a different value on each)
mira-cli config save
jq '.ECMP.global.hash_seed = "11"' /etc/mira/config_db.json > /tmp/c.json && mira-cli config reload /tmp/c.json
# <flow> again, window on leaf2 as t4b: all four links carry traffic
```

## Task 5

```sh
# four flows at once, 8 queue pairs each: servers first (fabric-flow serve eth2 8) on h1..h4, then
#   h1: fabric-flow send eth1 10.1.2.1 8    h2: ... 10.1.1.1 8    h3: ... 10.1.4.1 8    h4: ... 10.1.3.1 8
# leaf1: window t5a; the baseline in Mb/s is (tx Ethernet16 + tx Ethernet20) * 8 / seconds / 1e6
# stop the flows; set both uplinks to baseline/4:
mira-cli config save
jq --arg u "<baseline/4 as an integer>" '.PORT.Ethernet16.speed = $u | .PORT.Ethernet20.speed = $u' /etc/mira/config_db.json > /tmp/c.json
mira-cli config reload /tmp/c.json
# the four flows again, window t5b: about half the baseline, XOFF toward the servers
```

With 4 server ports and 2 uplinks the ratio of offered load to uplink capacity is now 2:1. Lossless priority 3 turns
the excess into pauses (`xoff` in the snapshot), not drops.
