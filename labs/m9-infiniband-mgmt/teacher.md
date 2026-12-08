# Teacher notes: M9 InfiniBand management

## Learning goals

- Discover an InfiniBand fabric with `infiniband-diags` and read it: switches, HCAs, ports, LIDs, GUIDs.
- Explain the subnet manager's role (assigning LIDs, computing and programming every switch's forwarding table) and master/standby election by priority.
- Compare routing engines: `minhop` against up/down-style engines (`ftree`, `updn`) rooted at the spines, and why up-then-down is deadlock-free.
- Configure partitions (P_Keys) by port GUID and verify membership from a port's P_Key table.
- Watch the SM route around a failed link and back, and know that the timing is OpenSM's polling and sweeps.

## Concepts by task

- **t1 Discover.** InfiniBand is managed centrally. The master SM sweeps the fabric with SMPs (subnet management packets), assigns each port a 16-bit LID, and programs each switch's linear forwarding table (LFT: destination LID to output port). `ibnetdiscover` walks the same fabric from the admin's HCA and prints every node with its GUID, LID and cabling. Switches are `Switch` lines and HCAs are `Ca` lines. Here the LIDs were pre-assigned in the net file and OpenSM kept them.
- **t2 Election.** Several SMs can run, but one is master: the highest priority wins, and the lowest GUID breaks a tie. A standby polls the master. If a standby with a higher priority appears, the master hands over on a sweep. If the master disappears, the standby takes over after missing `polling_retry_number` polls. A master does not step down just because its own priority was lowered on reload. Ask a specific SM by LID (`sminfo <lid>`); without a LID you get whoever the port last heard of.
- **t3 Routing engines.** `minhop` takes shortest paths and routes every LID everywhere, including spine to spine. `ftree` and `updn` rank switches from the roots (the spines) and allow only up-then-down paths. That removes cyclic channel dependencies, so the routing is deadlock-free, the same idea as M4's routing fix on Ethernet. A visible consequence: a spine has no route to the other spine (13 of 14 LIDs). Host-to-host spreading over both spines is unchanged. An engine change needs an OpenSM restart, and both SMs must agree so a failover does not change the routing.
- **t4 Partitions.** P_Keys are InfiniBand's isolation. Ports talk only within a partition both are members of. Every port is in the default partition (`0xffff` full, `0x7fff` with the membership bit clear). The SM pushes the configured P_Keys into each member port's P_Key table. Members are given by port GUID, as full or limited members. Both SMs need the same file, or a failover silently changes tenancy.
- **t5 Link failure.** Taking spine1-to-leaf1 down makes the ports send a trap. The master sweeps, sees the topology change and reprograms the LFTs, so leaf1 sends all remote hosts out of its other uplink. After the relink, the SM rebalances. On real hardware the port detects the failure in microseconds, but the SM's reaction is still bounded by trap handling and sweeps.

## Checks

### t1-switches

**Proves:** the saved discovery lists 6 switches (2 spines, 4 leaves).

**Counter:** the `Switch` entries in `t1_ibnetdiscover.txt` on admin.

**Ask:** "This tool found every switch from a single host port. What kind of packets let it walk the fabric, and who normally uses them?"

**Misconceptions:** "Discovery uses IP or LLDP." It uses management datagrams (SMPs) addressed by directed route, the same way the SM does.

### t1-hcas

**Proves:** the saved discovery lists 8 HCAs.

**Counter:** the `Ca` entries in `t1_ibnetdiscover.txt`.

**Ask:** "The SM and admin containers also attach to the fabric. Which HCAs do they use, and why don't they add extra HCAs to the count?"

**Misconceptions:** Counting ports instead of nodes. An HCA line lists its ports.

### t1-lid

**Proves:** the learner found host5's LID in the fabric's own data.

**Counter:** the `lid` of `host5 HCA-1` in the discovery output (`t1_host5_lid`).

**Ask:** "Who decided this number, and what would happen to it if a different SM became master with no saved assignments?"

**Misconceptions:** "LIDs are configured on the host like IP addresses." The SM assigns them. GUIDs are burned in; LIDs are not.

### t2-master

**Proves:** sm2 (LID 9) is the master SM.

**Counter:** `sminfo 9` (state `SMINFO_MASTER` and priority).

**Ask:** "sm2 started as standby. What does an SM compare, during election, to decide who should be master?"

**Misconceptions:** Lowering sm1's priority and expecting it to step down at once. A master does not give up on reload. Raise the standby above it instead.

### t2-standby

**Proves:** sm1 (LID 7) is now standby.

**Counter:** `sminfo 7`.

**Ask:** "What does a standby SM do all day, and what would make it take over without anyone touching the configuration?"

**Misconceptions:** Asking `sminfo` with no LID right after the handover. It can still name the old master for a while.

### t2-priority

**Proves:** sm2 advertises a higher priority than sm1.

**Counter:** the priority fields of `sminfo 7` and `sminfo 9`.

**Ask:** "If both SMs had the same priority, which would win, and is that a good way to run a production fabric?"

**Misconceptions:** Editing the config file without reload or restart, so the running SM still advertises the old value.

### t3-log-sm1

**Proves:** sm1 is configured with `routing_engine ftree`, and is either standby or a master that routed with ftree.

**Counter:** `/etc/opensm/opensm.conf` on sm1; `mira-sm engine` (a master prints its engine, a standby prints `standby`).

**Ask:** "Why must the standby SM have the same routing engine as the master, even though a standby does not route?"

**Misconceptions:** Changing the engine with a reload. It needs a restart. Another is configuring only the current master.

### t3-log-sm2

**Proves:** the same for sm2.

**Counter:** sm2's config and `mira-sm engine` (or the `ucast_mgr_route ... 'ftree'` line in `mira-sm log`).

**Ask:** "How can you tell from the SM itself which engine actually built the current tables, not just which one is configured?"

**Misconceptions:** Reading an old log line from before the restart. Only the log since the last start counts.

### t3-spine-lft

**Proves:** with ftree, spine1 routes 13 of 14 LIDs: no route to the other spine (minhop routes all 14).

**Counter:** the entries of `ibroute 1` (spine1's LFT).

**Ask:** "In an up-then-down scheme, what path could take a packet from one spine to the other, and is it allowed?"

**Misconceptions:** "A missing entry is a broken table." It is the direct consequence of up/down routing, and harmless because hosts never need spine-to-spine paths.

### t3-spread

**Proves:** leaf1 still spreads remote hosts (LIDs 9 to 14) over both spines.

**Counter:** `ibroute 3` (leaf1's LFT): uplink ports 3 and 4 alternate.

**Ask:** "The engine changed, but host-to-host load spreading did not. Why would the two engines agree on this small tree?"

**Misconceptions:** Looking before the post-restart sweep finished, and seeing stale or partial tables.

### t4-tenant-a

**Proves:** TenantA (`0x8001`) contains host1 and host3, which are not in TenantB.

**Counter:** `smpquery pkeys <lid> 1` for host1 (LID 7) and host3 (LID 9).

**Ask:** "The SM's file names port GUIDs. How did you find host3's GUID, and where does the P_Key end up?"

**Misconceptions:** Using node GUIDs or LIDs as members. The file takes port GUIDs.

### t4-tenant-b

**Proves:** TenantB (`0x8002`) contains host2 and host4, which are not in TenantA.

**Counter:** `smpquery pkeys` for host2 (LID 8) and host4 (LID 10).

**Ask:** "host1 and host2 are both in the default partition. Can they still talk to each other? What would full isolation need?"

**Misconceptions:** "Partitions isolate completely." Ports that share the default partition (`ALL=full` here) can still reach each other through it. Multi-tenant fabrics often make hosts limited members of the default partition (two limited members cannot talk to each other), keeping full membership for the SM and services.

### t4-others

**Proves:** host5 to host8 have only the default P_Key.

**Counter:** `smpquery pkeys` for LIDs 11 to 14.

**Ask:** "Why is it worth checking the hosts you did *not* put in a partition?"

**Misconceptions:** A typo in a GUID that lands a tenant on the wrong host. This check catches it.

### t4-sm1-conf

**Proves:** sm1's partition file carries both tenants.

**Counter:** `/etc/opensm/partitions.conf` on sm1.

**Ask:** "sm2 is master and the partitions work. What breaks, and when, if sm1's file is missing them?"

**Misconceptions:** "Only the master needs config." After a failover, the new master's files define the fabric.

### t4-sm2-conf

**Proves:** sm2's partition file carries both tenants.

**Counter:** `/etc/opensm/partitions.conf` on sm2.

**Ask:** "How would you keep SM configs identical in a real fabric?"

**Misconceptions:** Forgetting the reload after writing the file. The SM reads it on SIGHUP or restart.

### t5-down-routes

**Proves:** with spine1 port 1 down, leaf1 sent every remote host via port 4 (spine2).

**Counter:** `ibroute 3` saved during the outage (`t5_down.txt`).

**Ask:** "Who noticed the link went down, who decided the new routes, and who installed them in leaf1?"

**Misconceptions:** "The switch reroutes by itself." InfiniBand switches forward from tables the SM programs. Without an SM sweep, nothing changes.

### t5-down-path

**Proves:** during the outage the host1-to-host7 path avoided spine1 and still reached host7.

**Counter:** `ibtracert 7 13` saved during the outage (`t5_trace.txt`).

**Ask:** "Before the failure this path used spine1. What would the trace look like if you ran it too soon after the unlink?"

**Misconceptions:** Saving the trace before the SM swept, or after the relink.

### t5-restored

**Proves:** after the relink, host1 to host7 goes through spine1 again.

**Counter:** a live `ibtracert 7 13` on admin.

**Ask:** "When the link comes back, does the SM have to move traffic back? What would a fabric look like if it never rebalanced?"

**Misconceptions:** Checking before the SM resweeps. Give it a few seconds.

## Sim pitfalls

- **There is no data plane.** `ibsim` answers management datagrams for 6 switches and 8 HCAs. No packets flow, and there is no bandwidth, queues, credits, congestion or RDMA. Port counters stay zero unless set by hand. Never claim a traffic effect in this lab.
- **Real:** OpenSM (unmodified), its election, polling, routing engines, partitions, sweeps and traps, and `infiniband-diags`, whose commands and output match a production fabric.
- **Timing is OpenSM's,** not hardware's. Handover takes seconds to about a minute (10 s polling); reroutes follow trap handling and sweeps. A real port detects link loss in microseconds.
- **The 10-client limit is the simulator's.** Each running diagnostic holds a slot. Running diagnostics in parallel, or piping into a command that quits early (`head`, `grep -q`), can leak slots until freed from the fabric console. `kill -9` on OpenSM also leaks its slot.
- **Simplified:** all links 4x EDR, a single subnet, no SL-to-VL QoS, adaptive routing, SHARP or congestion control. InfiniBand uses credit-based flow control and has no PFC.
- LIDs here were pre-assigned in the net file, so they are stable across SM changes. A real fabric keeps them stable through the SM's GUID-to-LID cache.

## If stuck

- **Checks that read the fabric fail right after a change.** The SM has not swept yet. Ask the learner to wait, then check again. Timing is part of the lesson.
- **Handover does not happen.** Ask which SM's priority they changed, whether they reloaded it, and what `sminfo` with an explicit LID says for each SM. The wrong mental model is usually "lowering the master's priority makes it step down".
- **ftree checks fail.** Did both SMs get the setting, and were both restarted (not reloaded)? Is the engine line in the log from after the restart?
- **Partition checks fail.** Have the learner derive one port GUID by hand from `ibnetdiscover` and compare it with the file. Then confirm the file is on both SMs and was reloaded.
- **Diagnostics hang or refuse.** The simulator may be out of client slots. Look at the slot list on the fabric console, and run commands one at a time.
- **t5.** Ask the learner to predict leaf1's table before unlinking, then compare. Make sure the outage files were saved while the link was down.
- If the learner wants to see it done, offer to demonstrate one task. Say first which SM or fabric setting will change (a restart can trigger an election), and that it is recorded as assisted.
