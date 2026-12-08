# M6: AI fabric design

Goal: build and read the network under an AI cluster. You bring up an **eBGP leaf-spine underlay** with ECMP, see why a
**rail-optimised** design keeps traffic on one leaf, find out why all queue pairs of a flow pair can end up on **one
uplink** (low entropy), fix a fabric where two ECMP stages **polarise** and leave links idle, and size
**oversubscription**. Everything is measured from switch counters and compared as ratios.

```text
  h1.eth1 .. h4.eth1 --- leaf1 ===1 link each===  spine1, spine2   (rail 0)
  h1.eth2 .. h4.eth2 --- leaf2 ===2 links each==  spine1, spine2   (rail 1)
```

Each server `h1`..`h4` has **two NICs**: `eth1` goes to `leaf1` (rail 0, subnets `10.0.<n>.0/24`) and `eth2` to `leaf2`
(rail 1, subnets `10.1.<n>.0/24`), each with its own soft-RDMA device (`mira-dev eth1`, `mira-dev eth2`). The leaves are
`.254` of their server subnets. The fabric links are numbered `/31`s in `10.255.<k>.0/31` (the leaf or spine with the even
address is the leaf side). Every switch has its own AS: `spine1` 65001, `spine2` 65002, `leaf1` 65011, `leaf2` 65012.
FRR runs inside every switch (`vtysh`); the data plane (`mira-swd`) follows the routes that FRR puts in the kernel table.
Priority 3 is lossless (PFC on every port and on each server's `eth1`, as at the end of M3).

<picture><source media="(prefers-color-scheme: dark)" srcset="../../docs/diagrams/m6-fabric.dark.svg"><img alt="Isometric diagram of the M6 fabric: four dual-NIC servers (eth1 to leaf1, eth2 to leaf2), two leaves and two spines linked by numbered /31 eBGP links, leaf2 with two parallel links to each spine, showing ECMP hash polarisation and the per-switch seed fix." src="../../docs/diagrams/m6-fabric.svg"></picture>

The servers run the real Linux RDMA stack (soft-RoCE); the switches are simulated data planes with real FRR.

Switch ports: `leaf1`: `eth1`..`eth4` = `Ethernet0`, `4`, `8`, `12` (h1..h4), `eth5` = `Ethernet16` (spine1), `eth6` =
`Ethernet20` (spine2). `leaf2`: `eth1`..`eth4` = `Ethernet0`..`12` (h1..h4), `eth5`, `eth6` = `Ethernet16`, `20` (two
links to spine1), `eth7`, `eth8` = `Ethernet24`, `28` (two links to spine2). `spine1`/`spine2`: `Ethernet0` leaf1,
`Ethernet4` and `8` leaf2.

```sh
docker exec -it clab-mira-m6-ai-fabric-design-leaf1 bash   # also leaf2, spine1, spine2, h1, h2, h3, h4
```

Run `mira lab check` at any time and `mira lab hint` when stuck. Checks compare counters and **ratios** within one run,
never absolute rates, so they hold at any simulated speed.

## Read this first

- **Send from `eth1` only.** The host PFC agent runs on the first NIC, so only `eth1` can be a sender in a lossless
  run. `eth2` is the receiving side of cross-rail flows (and of rail-1 traffic you start from another host's `eth1`).
  `fabric-flow` always uses the NIC you name, so it is `send eth1 ...` and `serve eth1|eth2 ...`.
- **Two address plans.** Rail 0 is `10.0.x.x`, rail 1 is `10.1.x.x`. A flow from `h1` `eth1` (10.0.1.1) to `h2` `eth1`
  (10.0.2.1) is rail-aligned; to `h2` `eth2` (10.1.2.1) it is cross-rail. Each NIC always sends through its own leaf.
- **A BGP session takes up to 40 s to come back** after you fix it (the other end backs off). Be patient, then check.
- **`mira-cli config reload` disturbs running flows** (switch state is rebuilt, packets reorder, a queue pair can
  die). Stop the flows before you reload and start them again afterwards.
- **Counters are cumulative.** A measurement is the difference of two snapshots a few seconds apart, never a single read.

## Helpers (lab scripts, not part of the images)

```sh
# servers and switches: on a server
fabric-flow serve <netdev> [qps] [secs]               # e.g. fabric-flow serve eth2     (32 queue pairs, 60 s)
fabric-flow send  <netdev> <peer-ip> [qps] [secs]     # e.g. fabric-flow send eth1 10.1.2.1
# on a switch: save one counter snapshot (bytes in and out per port, PFC XOFF) as /root/results/<tag>.json
fabric-snap <tag>
```

`fabric-flow` wraps `ib_write_bw -R -F -q <qps> -D <secs> -T 104` (DSCP 26 = priority 3). **qps and secs must be the
same on the server and the client.** Stop everything with `pkill -x ib_write_bw` on every host between runs.

## Run a flow

Every task uses the same procedure: a server, a client, wait until the flow moves data, then a **window**: two
snapshots on a switch a few seconds apart.

```sh
# h2 (server on the NIC that should receive)         # h1 (client from its rail-0 NIC)
fabric-flow serve eth2 &                              fabric-flow send eth1 10.1.2.1 &
# a switch, after about 10 s (the flow is up when Ethernet0 of leaf1 receives data)
fabric-snap <tag>_w0; sleep 8; fabric-snap <tag>_w1
# done: pkill -x ib_write_bw on h1 and h2
```

The snapshots are the files `/root/results/<tag>_w0.json` and `<tag>_w1.json` on the switch named in the task. Checks
read them. Start the server first, then the client; give the client up to 20 s on the slow VM, where 32 queue pairs take a while to set up.

## Task 1: Underlay up

`leaf2` ships with one broken neighbor statement. Find it:

```sh
# leaf2
vtysh -c 'show bgp summary'                  # which neighbor is not Established?
vtysh -c 'show bgp neighbor 10.255.3.1'      # last error
vtysh -c 'show running-config'               # compare with the other neighbors and with the AS numbers above
```

Fix it in `vtysh` (`configure terminal`, `router bgp 65012`, ...), wait for the session, and look at the result:

```sh
mira-cli show ip route                        # on leaf1: 10.1.x.0/24 has two next hops, one per spine
vtysh -c 'show ip route 10.1.2.0/24'          # FRR's view of the same route
```

Why two next hops? The two spine paths have the same AS-path length but different ASNs: `bgp bestpath as-path
multipath-relax` lets them both count, and `maximum-paths 4` allows them into the table. `leaf2` reaches the rail-0
subnets over four next hops, one for each of its four links to the spines. Checks: all sessions of `leaf2` and `spine1` are
Established, both leaves have the expected number of equal next hops, and `h1` can ping `h2` on the other rail.

## Task 2: Rail-aligned and cross-rail traffic

A **rail-optimised** cluster connects NIC *i* of every server to leaf *i*. Collective libraries keep most traffic on a
rail, so it never touches a spine; only traffic between different rails crosses the spine layer. Measure both:

1. Rail-aligned: server on `h2` `eth1` (`10.0.2.1`), client on `h1` `eth1`. Window on `leaf1` with tag `t2a`.
2. Cross-rail: server on `h2` `eth2` (`10.1.2.1`), client on `h1` `eth1`. Window on `leaf1` with tag `t2b`.

Compare, in the two windows, what `leaf1` received from `h1` (`Ethernet0` rx) with what it sent up to the spines
(`Ethernet16` and `Ethernet20` tx). Checks: the aligned run sent at most 5% of its bytes up, the cross-rail run at least 80%, and
the cross-rail run did not bounce data back to `h1`.

## Task 3: Entropy

The leaves start with a hash that only looks at the IP addresses. Run **one cross-rail flow with 32 queue pairs**
(the defaults of `fabric-flow`): same two IPs, same UDP destination port 4791, so **every queue pair hashes to the same
uplink**. The whole flow pair uses one link while the other idles: tag `t3a` on `leaf1`.

RoCEv2 puts its entropy in the **UDP source port** (rxe derives it from the queue pair number): that is what lets ECMP
spread the queue pairs of one flow pair. Add it to the hash:

```sh
# leaf1 (stop the flows first)
mira-cli config save                                       # writes the running config to /etc/mira/config_db.json
jq '.ECMP.global.hash_fields' /etc/mira/config_db.json     # "src_ip,dst_ip"
jq '.ECMP.global.hash_fields = "src_ip,dst_ip,proto,src_port,dst_port"' /etc/mira/config_db.json > /tmp/c.json
mira-cli config reload /tmp/c.json
```

Run the same flow again, tag `t3b`. Checks: with IPs only the smaller uplink carried at most 5% of the larger, after the fix at least
a quarter (32 random queue pairs on two links always give a split far from 0%), and `hash_fields` of `leaf1` includes `src_port`.

## Task 4: Polarisation

Traffic from `leaf1` to `leaf2` crosses **two ECMP stages in series**: `leaf1` picks a spine, then the spine picks one of
two parallel links to `leaf2`. If both stages hash the same fields with the **same seed**, they compute the same
number, so every flow that took the first uplink also takes the first parallel link, and the second link of every spine
carries nothing. Identical switches with identical hashing and seeds polarise like this; real ASICs usually differ in seed or hash function to avoid it.

All switches start with seed 0 (and `leaf1` hashes all five fields after task 3). Run the cross-rail flow and save the
window on **leaf2**, whose `Ethernet16`, `20`, `24`, `28` are the four links from the spines (tag `t4a`): two of them stay idle.
Then give every switch its own seed (a string):

```sh
# on each switch, stop the flows first; use a different value everywhere (leaf1 11, spine1 22, spine2 33, leaf2 44)
mira-cli config save
jq '.ECMP.global.hash_seed = "11"' /etc/mira/config_db.json > /tmp/c.json && mira-cli config reload /tmp/c.json
```

Run the flow again and save the window on `leaf2` as `t4b`. Checks: with one seed at least 2 of the 4 links carried under 1% of
the bytes, with different seeds none did, and every switch runs a non-zero seed.

## Task 5: Oversubscription

`leaf1` has four server ports and two uplinks of the same speed: **2:1 by link count**, but a simulated server cannot
fill its port on a laptop, so the oversubscription never shows. You make it show by sizing the uplinks against what the
servers actually offer:

1. Start four cross-rail flows at once (every server sends from `eth1` to the next server's `eth2`):
   `h1` to `h2` (`10.1.2.1`), `h2` to `h1` (`10.1.1.1`), `h3` to `h4` (`10.1.4.1`), `h4` to `h3` (`10.1.3.1`). Use 8 queue
   pairs per flow here and **start the servers on `eth2` first**. Window on `leaf1` with tag `t5a`: the sum of
   the uplink tx bytes over the window, as Mb/s (`bytes * 8 / seconds / 1e6`), is the **baseline** (on a fast VM a single flow can already fill a server port, so the baseline may pause a little).
2. Make the uplinks 2:1: set `Ethernet16` and `Ethernet20` of `leaf1` to **a quarter of the baseline each** (half in total),
   with `.PORT.Ethernet16.speed` and `.PORT.Ethernet20.speed` as strings in the saved config, then reload.
3. Repeat the four flows, tag `t5b`.

The same four flows now get about half of the baseline, and because priority 3 is lossless the pressure shows as
**PFC pauses** toward the servers (the `xoff` field of the snapshot) instead of drops. Checks: your uplinks are
at 50% of the baseline (within 10 points), the throughput of `t5b` is 25 to 65% of `t5a`, and `leaf1` sent XOFF to its servers in `t5b`. The last check is a guard: on a fast VM the baseline pauses too (the XOFF count is per pause frame, not per byte, so it does not grow with the oversubscription).
The ratio sits below 50% on purpose: with several flows per uplink the busier uplink blocks the head of its queue (head-of-line blocking), so the aggregate falls a bit short of the sum of the uplink speeds.
Per-flow shares are not checked: on the slow VM they depend on which sender starts first.

## What's real vs modelled

- **Real:** FRR 10.5.1 (bgpd, zebra) with real BGP sessions, ECMP route selection and `maximum-paths`; the Linux RDMA stack
  (rxe queue pairs; the UDP source port really derives from the queue pair number, so queue pairs really differ in
  entropy); PFC frames; perftest.
- **Modelled:** the switch data plane (`mira-swd`, a userspace data plane at a scaled rate: 1 Gb/s stands for 400G on
  arm64, 200 Mb/s on the amd64 VM); the **ECMP hash** is the simulator's own seeded hash over the fields you choose
  (`ECMP.hash_fields`, `ECMP.hash_seed`), not a vendor ASIC's hash: the effects (low entropy, polarisation) are real,
  the exact picks are not. Two-NIC servers are two soft-RDMA devices on one host. Oversubscription is created by
  lowering the uplink speed against the measured offered load, because the simulated servers cannot offer line rate.
- **Not modelled:** BGP unnumbered (RFC 5549 next hops over IPv6; the data plane does not follow them yet), BFD,
  ECMP weights or resilient hashing, adaptive routing or packet spraying, IPv6, rail-only designs with a different
  spine plane per rail.
- **Honest limits:** single-run balance numbers are statistical (32 queue pairs make an empty link or a 0 / 100% split
  practically impossible, not impossible). Absolute rates, queue depths and convergence times are **not** 400G numbers.
