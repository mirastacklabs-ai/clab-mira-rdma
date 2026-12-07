# M9 solution

The numbered blocks match the tasks. The comment on the first line of each block names the node.

## Task 1

```sh
# admin
ibnetdiscover > /root/results/t1_ibnetdiscover.txt
grep 'host5 HCA-1' /root/results/t1_ibnetdiscover.txt | grep -o 'lid [0-9]*' | head -1 | cut -d' ' -f2 > /root/results/t1_host5_lid   # 11
```

The fat-tree has 2 spines, 4 leaves and 8 HCAs: 6 `Switch` lines and 8 `Ca` lines. `host5` is on port 1 of `leaf3`
and has LID 11.

## Task 2

```sh
# sm2
sed -i 's/^sm_priority .*/sm_priority 15/' /etc/opensm/opensm.conf
mira-sm reload
# admin: wait for the handover (up to about 30 s)
sminfo 9    # SMINFO_MASTER, priority 15
sminfo 7    # SMINFO_STANDBY, priority 10
```

The master finds a standby with a higher priority during a sweep and hands the subnet over: `sm2` logs
`Entering MASTER state`, `sm1` `Entering STANDBY state`. Note that `sminfo` without a LID asks the master that the port
last learned about and can name the old master for a while: ask the SM you mean by LID.

## Task 3

```sh
# sm1 and sm2
sed -i 's/^#routing_engine.*/routing_engine ftree/' /etc/opensm/opensm.conf
mira-sm restart
# admin, after the election and one sweep
ibroute 1 | grep -c '^0x'      # 13: spine1 has no route to spine2
ibroute 3                      # leaf1: remote hosts alternate over ports 3 and 4
# sm2 (the master)
mira-sm engine                 # ftree, from "building routing with 'ftree' routing algorithm"
```

`ftree` (like `updn`) ranks the switches from the root GUIDs (`/etc/opensm/root_guids`: the two spines) and allows only
up-then-down paths, so a spine cannot reach the other spine and its table lacks that LID (13 of 14). Host to host traffic
is unchanged on this small tree: the leaves still spread the remote hosts over both spines. Both SMs carry the same
setting, so a failover keeps the routing. `sm2` has priority 15 from task 2, so it wins the election after the restart.

## Task 4

```sh
# sm1 and sm2
printf '%s\n' 'Default=0x7fff, ipoib : ALL=full;' \
  'TenantA=0x8001 : 0x0002c90300000011=full, 0x0002c90300000031=full;' \
  'TenantB=0x8002 : 0x0002c90300000021=full, 0x0002c90300000041=full;' > /etc/opensm/partitions.conf
mira-sm reload
# admin
smpquery pkeys 7 1     # host1: 0xffff 0x8001
smpquery pkeys 8 1     # host2: 0xffff 0x8002
smpquery pkeys 11 1    # host5: 0xffff only
```

The GUIDs are the HCA port GUIDs (`0x0002c90300000000 + 0x10*N + 1` for host N): host1 `...11`, host2 `...21`,
host3 `...31`, host4 `...41`. A port in a partition gets its P_Key in its table; ports in none keep only the default.

## Task 5

```sh
# fabric
mira-ibsim-ctl unlink spine1 1
# admin: after a few seconds
ibroute 3 > /root/results/t5_down.txt        # hosts 9..14 all via port 4
ibtracert 7 13 > /root/results/t5_trace.txt  # leaf1 -> spine2 -> leaf4
# fabric
mira-ibsim-ctl relink spine1 1
# admin: after a few seconds
ibtracert 7 13                               # leaf1 -> spine1 -> leaf4 again
```

The simulator reports the link change with a trap, the master SM sweeps, finds `spine1` port 1 down and reprograms the
LFTs: every remote host leaves `leaf1` on port 4. After the relink the SM sweeps again and the alternation over both
spines returns. In this simulation the reroute takes seconds, bounded by OpenSM's trap handling and sweep interval.
