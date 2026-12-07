# P6 spike (T1): `mira-ibsim` multi-container feasibility

Date 2026-12-07, arm64 lab VM `colima-mira` (kernel 7.3.6), Ubuntu 26.04 base digest from `images/mira-host/Dockerfile`
(`ubuntu:26.04@sha256:d66b366d...b76db`). Fabric 2 spines x 4 leaves x 2 HCAs (14 nodes, 6 switches), one user-defined
docker network, containers `fabric`, `sm1`, `sm2`, `admin` from one image. No kernel modules, no privileges, no `--cap-add`.

## Verdict

| # | Item | Verdict |
|---|---|---|
| 0 | Packages on 26.04 (arm64, amd64) | works: identical versions on both arches |
| 1 | Remote clients across containers | works with caveat (client limit 10; stale slot after `kill -9`) |
| 2 | Two SMs: election, priority, handover | works; failover about 60 s (polling) |
| 3 | minhop, updn, ftree, dfsssp + `ibroute` LFT dump | works (all four) |
| 4 | Partitions (two P_Keys), member check | works with caveat (`smpquery pkeys`; `saquery PKTR` is rejected) |
| 5 | ibnetdiscover, ibroute, ibtracert, smpquery, saquery, sminfo, perfquery | works |
| 6 | Console `Unlink`/`ReLink` non-interactively, SM resweep | works; SM reroutes within about 30 s |
| 7 | Console on a fifo that survives | works only if a writer FD is held open (`3<>fifo`) |

Multi-SM works, so the single-container-SMs fallback is not needed. Not tested: two `opensm` processes in one container (fallback).

## 0. Packages (exact versions)

`apt-get update && apt-cache policy` on the pinned digest, both VMs (`colima-mira` arm64, `colima-mira-amd64` read-only check):

| Package | arm64 | amd64 |
|---|---|---|
| `ibsim-utils` | 0.12-1build1 | 0.12-1build1 |
| `libumad2sim0` | 0.12-1build1 | 0.12-1build1 |
| `opensm` | 3.3.23-3.1build1 | 3.3.23-3.1build1 |
| `infiniband-diags` (+ `libibmad5`) | 61.0-2ubuntu3 | 61.0-2ubuntu3 |

No upstream build needed. The amd64 image was not built or run, only the package policy checked. `libumad2sim.so` lives in an
arch-specific dir (`/usr/lib/aarch64-linux-gnu/umad2sim/`, amd64: `/usr/lib/x86_64-linux-gnu/umad2sim/`). The packaged
`/usr/bin/ibsim-run` is unusable: it hard-codes the aarch64 path and has a typo (`$LD_PRELOAD:sim_so`, missing `$`). Do not
ship it; set `LD_PRELOAD` ourselves.

## 1. Net file format notes (ibsim 0.12)

Learned from the upstream parser (`sim_net.c`) and from errors; the working file is in section 9.

- Format is `ibnetdiscover` output. Each link is listed from both ends. A port line needs the remote lid and speed in the
  comment (`# "name" lid 3 4xEDR`), else `parse_port_connection_data: cannot parse remote lid and connection type`.
  HCA port lines use `# lid 7 lmc 0 "remote" lid 3 4xEDR`.
- **GUIDs are not read from the quoted `"S-..."`/`"H-..."` ids or the `(portguid)`**: those are only node ids. ibsim hands
  out GUIDs from counters. To set them, put `switchguid=0x<guid>` / `caguid=0x<guid>` on the line before the node. A CA
  reserves one GUID per port plus one: port 1 GUID is `caguid + 1`, so `caguid=0x0002c90300000010` gives port GUID
  `0x0002c90300000011`. A switch has one GUID (node = port 0). Without these lines `-g` for OpenSM is not predictable.
- Lids in the file are accepted; OpenSM reassigns anyway (they came out as in the file here). Names (`# "host1 HCA-1"`) are
  the `NodeDescription` and what `SIM_HOST` can match.
- `SIM_HOST` accepts the node description (`SIM_HOST="host1 HCA-1"`, contains a space) or the node id
  (`SIM_HOST=H-0002c90300000080`, no space, easier in env files; the id is built from the node GUID). Unset `SIM_HOST` attaches
  the client to the first node (a switch); an unknown name fails with `sim_init: connect failed`. Always set it.
- `-s` starts the network without waiting for the console `Start`; `-r -l 7070` listens as remote server on UDP 7070..7080.
- The generator used here is a 40-line script (scratch, not committed); `mira-ibfab` must emit both link directions, the
  `switchguid`/`caguid` lines, `lid`/speed comments and `root_guids`.

## 2. Remote clients (item 1)

`fabric` runs `ibsim -s -r -l 7070 /etc/fat.net`; every other container sets
`LD_PRELOAD=/usr/lib/aarch64-linux-gnu/umad2sim/libumad2sim.so IBSIM_SERVER_NAME=<fabric container> IBSIM_SERVER_PORT=7070
SIM_HOST=<node>` and resolves the fabric by docker DNS. `ibstat`, `ibnetdiscover`, `sminfo`, `opensm` all attached
(`sim_connect: attached as client N at node "H-..."`). With `LD_PRELOAD` set container-wide (as env of the container)
`sleep`, `sh` and `docker exec` are unaffected.

- Client limit 10 (ports 7070..7080 are opened): 2 SMs leave 8 concurrent diag processes. 10 parallel `ibnetdiscover` with
  both SMs up: 8 ok, 2 failed `sim_ctl: ctl error / sim_init: connect failed` (exit 255). 6 parallel all ok. A diag frees
  its slot on exit. An OpenSM killed with `kill -9` leaves a stale slot (console `Attached` still lists it) until `X <n>` is
  typed; a clean SIGTERM frees it. Implication: learners must not loop diags in parallel; `mira-sm restart` must SIGTERM and
  wait; add a `mira-ibsim-ctl reap` that sends `X <n>` for dead clients.
- Many clients on the same node (`SIM_HOST`) are fine (all diags ran as host8, the SMs as host1/host2).

## 3. Two SMs (item 2): works

`sm1`: `SIM_HOST="host1 HCA-1"`, `-g 0x0002c90300000011`, priority 10. `sm2`: host2, `-g 0x0002c90300000021`, priority 5.
Started with `opensm -F /etc/opensm/opensm.conf -g <portguid> -e -V` (conf has `sm_priority`; `-p N` also works).

- SM up and `SUBNET UP` within about 8 s of start. sm2 logs `ENTERING STANDBY STATE`.
- `sminfo` (no arg) asks the master; `sminfo <lid>` asks one SM:
  `sminfo: sm lid 7 sm guid 0x2c90300000011, activity count 490 priority 10 state 3 SMINFO_MASTER` and
  `sminfo: sm lid 8 sm guid 0x2c90300000021, activity count 179 priority 5 state 2 SMINFO_STANDBY`.
  `saquery -s` lists both SM ports (`master_sm_base_lid 7`).
- Stop the master (`pkill -TERM opensm` on sm1): `sminfo` fails (`iberror: failed: query`, the master lid is stale) for about
  60 s while sm2 polls (default 4 retries x 10 s), then sm2 logs `ENTERING SM MASTER STATE` and `sminfo` shows lid 8 master.
  `polling_retry_number 2` in the conf shortens it (labs should set it).
- Restart sm1 with higher priority (10 vs 5): sm2 sends the handover, sm1 goes `DISCOVERING` then `MASTER` about 60 s
  later; during that window both report STANDBY.
- Lower the running master priority: set `sm_priority 1` in sm1's conf and `pkill -HUP opensm` (sm1): within 45 s
  `sminfo 7` = priority 1 STANDBY and `sminfo 8` = priority 5 MASTER. This is the M9 t2 mechanism (no restart).

## 4. Routing engines (item 3): all four work

Set `routing_engine <name>` and `root_guid_file /etc/opensm/root_guids` (the two spine node GUIDs, one per line, `0x...`),
restart. The log line `ucast_mgr_route: building routing with '<engine>' routing algorithm...` confirms the engine ran
(the log also prints `setup ... 'minhop'`: minhop is always appended as fallback, ignore it).

| Engine | Result |
|---|---|
| minhop | LFTs full (14 lids on every switch) |
| updn | uses `root_guids` ("Ranking root port GUID ..."); spine-to-spine lids are not routed (13 lids on a spine), host paths fine |
| ftree | "Ranked 2 valid root switches"; same 13-lid result on spines |
| dfsssp | works, 14 lids |

`ibroute 3` (leaf1) in every engine sends remote host lids 9..14 alternately to port 3 (spine1) and port 4 (spine2):
`0x0009>3 0x000a>4 0x000b>3 0x000c>4 0x000d>3 0x000e>4`; `ibtracert 7 14` goes
`host1 -> leaf1 -> spine2 -> leaf4 -> host8`. All engines look alike on this small tree, so t3 cannot be shown by host-LFT
difference alone: assert the engine in the log and the spine LFT lid count, or use a larger/dragonfly fabric.

## 5. Partitions (item 4): works

`/etc/opensm/partitions.conf` (conf key `partition_config_file`), SM restarted:

```text
Default=0x7fff, ipoib : ALL=full;
TenantA=0x8001 : 0x0002c90300000011=full, 0x0002c90300000031=full;
TenantB=0x8002 : 0x0002c90300000021=full, 0x0002c90300000041=full, 0x0002c90300000011=limited;
```

`smpquery pkeys <lid> 1` (members by port GUID): lid 7 (host1) `0xffff 0x8001 0x0002` (0x0002 = 0x8002 limited member),
lid 8 `0xffff 0x8002`, lid 9 `0xffff 0x8001`, lid 10 `0xffff 0x8002`, lid 11 (in no tenant) `0xffff` only. Caveats:
`saquery PKTR 7` returns `SA_ERR_REQ_INVALID` (not usable); `saquery PR 7 9` PathRecords show only `pkey 0xFFFF`.
Use `smpquery pkeys` for membership checks.

## 6. Diags (item 5): all work

All run as `admin` under `LD_PRELOAD`: `ibnetdiscover` (6 switches, 8 CAs, explicit GUIDs, names), `ibroute <lid>`,
`ibtracert <slid> <dlid>`, `smpquery nodeinfo|portinfo|pkeys`, `saquery` (`-s`, `PR`), `sminfo [lid]`, `perfquery <lid>
<port>`. Counters are zero until set. Console: `PerformanceSet "S-0002c90200000201"[1] PortCounters.PortXmitData=777`
then `perfquery 3 1` shows `PortXmitData:....777` (the field name is `PortXmitData`; `port_xmit_data` is not found).
Harmless noise in the fabric log: `no one to handle pkt: class 0x1, attr 0x20`, `trap repress`.

## 7. Link failure (item 6): works

Console, non-interactive: `echo 'Unlink "S-0002c90200000101"[1]' > /run/ibsim.in` (spine1 port 1 = leaf1 port 3).
Before: leaf1 LFT to hosts 9..14 `3 4 3 4 3 4`. About 30 s after the Unlink (sweep_interval 10 s) the SM has resweeped:
every remote host lid goes via port 4 (spine2). `ReLink "S-0002c90200000101"[1]` restores it and the LFT returned to the
alternating pattern within 30 s. `Attached` lists the clients, `X <n>` drops one, `Help` prints all commands. Console
output goes to the fabric log (stdout), so `mira-ibsim-ctl` should print the new log tail.

## 8. Console on a fifo (item 7)

`ibsim` reads commands from stdin and exits when stdin reaches EOF. With `ibsim ... < fifo` and a plain
`echo cmd > fifo` the process died after the first write (writer closed, EOF; seen as a `<defunct>` ibsim). It survives if
the shell holds the fifo open read-write and passes it as stdin:

```sh
mkfifo /run/ibsim.in
exec 3<>/run/ibsim.in
exec ibsim -s -r -l 7070 /etc/fat.net <&3 >>/var/log/ibsim.log 2>&1
```

Writers then do `printf '%s\n' 'Unlink "S-..."[1]' > /run/ibsim.in`. `-n` (no console) keeps ibsim alive but gives no
Unlink; do not use it. One line per command; wait about 1 s, then read the log tail for the result.

## 9. Recommended image design

- One image `mira-ibsim`, `MIRA_IBSIM_ROLE=fabric|sm|admin` selected by an entrypoint script.
- Build time: symlink the arch-specific preload lib to a fixed path so scripts and `ENV` are arch independent
  (`ln -s $(ls /usr/lib/*/umad2sim/libumad2sim.so) /usr/local/lib/libumad2sim.so`; not built here, trivial).
- `fabric`: entry creates the fifo and runs the section 8 snippet (no `LD_PRELOAD` in this process). Net file mounted at a
  fixed path, generated by `mira-ibfab`.
- `sm`: env for the node (`H-<node guid>` form, no space) and port GUID, `IBSIM_SERVER_NAME=<fabric node>`, conf and
  `partitions.conf` in `/etc/opensm`. Supervise `opensm -F /etc/opensm/opensm.conf -g $GUID -e -V` (restart on exit;
  `mira-sm restart` = SIGTERM, wait for exit, start; never `kill -9`). Set `polling_retry_number 2`. Log to the container
  log (`-f /dev/stdout`) or a file plus `tail -F` (the tested runs used `/var/log/opensm.log`).
- `admin`: container env `LD_PRELOAD`, `IBSIM_SERVER_NAME`, `IBSIM_SERVER_PORT`, `SIM_HOST=H-<admin hca node guid>`, so plain
  `ibnetdiscover`, `ibroute`, ... work with no wrapper (the tested variant). A wrapper is only needed if `LD_PRELOAD` must
  not be container-wide: scripts `exec env LD_PRELOAD=... /usr/sbin/<tool> "$@"` in a dir first on `PATH` (not tested).
- `mira-ibsim-ctl` (needs the fifo, so `docker exec` into `fabric` or an rpc): `unlink S2 3` maps to
  `Unlink "<node id>"[port]` using the net file names; `relink`; `perf-set`; `attached`; `reap` (`X n` for dead SM slots).
- Lab: all four nodes on the clab mgmt network; sm1/sm2 retry until the fabric answers (no `depends_on` in containerlab).

Working Dockerfile (what was built and tested):

```dockerfile
FROM ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      ibsim-utils libumad2sim0 opensm infiniband-diags jq procps iproute2 iputils-ping ca-certificates \
    && rm -rf /var/lib/apt/lists/*
```

Commands that worked (`IMG` is the image, containers were named `p6t1-*`):

```sh
docker network create net
docker run -d --name fabric --network net --hostname fabric IMG sleep infinity   # then docker exec -d fabric bash -c '<section 8 snippet>'
SO=/usr/lib/aarch64-linux-gnu/umad2sim/libumad2sim.so
for n in sm1 sm2 admin; do docker run -d --name $n --network net -e LD_PRELOAD=$SO \
  -e IBSIM_SERVER_NAME=fabric -e IBSIM_SERVER_PORT=7070 IMG sleep infinity; done
docker exec -d -e "SIM_HOST=host1 HCA-1" sm1 opensm -F /etc/opensm/opensm.conf -g 0x0002c90300000011 -e -V
docker exec -d -e "SIM_HOST=host2 HCA-1" sm2 opensm -F /etc/opensm/opensm.conf -g 0x0002c90300000021 -e -V
docker exec -e "SIM_HOST=host8 HCA-1" admin sminfo
```

`opensm.conf` came from `opensm -c /etc/opensm/opensm.conf`; changed keys: `sm_priority` (10 on sm1, 5 on sm2),
`polling_retry_number 2`, `routing_engine`, `root_guid_file /etc/opensm/root_guids` (holds `0x0002c90200000101` and
`0x0002c90200000102`). Defaults kept: `sweep_interval 10`, `partition_config_file /etc/opensm/partitions.conf`.

Net file (generated, 73 lines; lids 1-2 spines, 3-6 leaves, 7-14 hosts; leaf ports 1-2 hosts, 3-4 spine1/spine2; spine
port N = leaf N). The first run with names-only GUIDs (no `switchguid`/`caguid`) is what showed the GUID rule above:

```text
switchguid=0x0002c90200000101
Switch 8 "S-0002c90200000101"  # "spine1" base port 0 lid 1 lmc 0
[1] "S-0002c90200000201"[3]  # "leaf1" lid 3 4xEDR
[2] "S-0002c90200000202"[3]  # "leaf2" lid 4 4xEDR
[3] "S-0002c90200000203"[3]  # "leaf3" lid 5 4xEDR
[4] "S-0002c90200000204"[3]  # "leaf4" lid 6 4xEDR

switchguid=0x0002c90200000102
Switch 8 "S-0002c90200000102"  # "spine2" base port 0 lid 2 lmc 0
[1] "S-0002c90200000201"[4]  # "leaf1" lid 3 4xEDR
[2] "S-0002c90200000202"[4]  # "leaf2" lid 4 4xEDR
[3] "S-0002c90200000203"[4]  # "leaf3" lid 5 4xEDR
[4] "S-0002c90200000204"[4]  # "leaf4" lid 6 4xEDR

switchguid=0x0002c90200000201
Switch 8 "S-0002c90200000201"  # "leaf1" base port 0 lid 3 lmc 0
[1] "H-0002c90300000010"[1](2c90300000011)  # "host1 HCA-1" lid 7 4xEDR
[2] "H-0002c90300000020"[1](2c90300000021)  # "host2 HCA-1" lid 8 4xEDR
[3] "S-0002c90200000101"[1]  # "spine1" lid 1 4xEDR
[4] "S-0002c90200000102"[1]  # "spine2" lid 2 4xEDR

switchguid=0x0002c90200000202
Switch 8 "S-0002c90200000202"  # "leaf2" base port 0 lid 4 lmc 0
[1] "H-0002c90300000030"[1](2c90300000031)  # "host3 HCA-1" lid 9 4xEDR
[2] "H-0002c90300000040"[1](2c90300000041)  # "host4 HCA-1" lid 10 4xEDR
[3] "S-0002c90200000101"[2]  # "spine1" lid 1 4xEDR
[4] "S-0002c90200000102"[2]  # "spine2" lid 2 4xEDR

switchguid=0x0002c90200000203
Switch 8 "S-0002c90200000203"  # "leaf3" base port 0 lid 5 lmc 0
[1] "H-0002c90300000050"[1](2c90300000051)  # "host5 HCA-1" lid 11 4xEDR
[2] "H-0002c90300000060"[1](2c90300000061)  # "host6 HCA-1" lid 12 4xEDR
[3] "S-0002c90200000101"[3]  # "spine1" lid 1 4xEDR
[4] "S-0002c90200000102"[3]  # "spine2" lid 2 4xEDR

switchguid=0x0002c90200000204
Switch 8 "S-0002c90200000204"  # "leaf4" base port 0 lid 6 lmc 0
[1] "H-0002c90300000070"[1](2c90300000071)  # "host7 HCA-1" lid 13 4xEDR
[2] "H-0002c90300000080"[1](2c90300000081)  # "host8 HCA-1" lid 14 4xEDR
[3] "S-0002c90200000101"[4]  # "spine1" lid 1 4xEDR
[4] "S-0002c90200000102"[4]  # "spine2" lid 2 4xEDR

caguid=0x0002c90300000010
Ca 1 "H-0002c90300000010"  # "host1 HCA-1"
[1](2c90300000011) "S-0002c90200000201"[1]  # lid 7 lmc 0 "leaf1" lid 3 4xEDR

caguid=0x0002c90300000020
Ca 1 "H-0002c90300000020"  # "host2 HCA-1"
[1](2c90300000021) "S-0002c90200000201"[2]  # lid 8 lmc 0 "leaf1" lid 3 4xEDR

caguid=0x0002c90300000030
Ca 1 "H-0002c90300000030"  # "host3 HCA-1"
[1](2c90300000031) "S-0002c90200000202"[1]  # lid 9 lmc 0 "leaf2" lid 4 4xEDR

caguid=0x0002c90300000040
Ca 1 "H-0002c90300000040"  # "host4 HCA-1"
[1](2c90300000041) "S-0002c90200000202"[2]  # lid 10 lmc 0 "leaf2" lid 4 4xEDR

caguid=0x0002c90300000050
Ca 1 "H-0002c90300000050"  # "host5 HCA-1"
[1](2c90300000051) "S-0002c90200000203"[1]  # lid 11 lmc 0 "leaf3" lid 5 4xEDR

caguid=0x0002c90300000060
Ca 1 "H-0002c90300000060"  # "host6 HCA-1"
[1](2c90300000061) "S-0002c90200000203"[2]  # lid 12 lmc 0 "leaf3" lid 5 4xEDR

caguid=0x0002c90300000070
Ca 1 "H-0002c90300000070"  # "host7 HCA-1"
[1](2c90300000071) "S-0002c90200000204"[1]  # lid 13 lmc 0 "leaf4" lid 6 4xEDR

caguid=0x0002c90300000080
Ca 1 "H-0002c90300000080"  # "host8 HCA-1"
[1](2c90300000081) "S-0002c90200000204"[2]  # lid 14 lmc 0 "leaf4" lid 6 4xEDR
```

## 10. Fallback and risks

- Multi-SM works. If a later ibsim or OpenSM bump breaks it, run two `opensm` processes in one `sm` container with distinct
  `SIM_HOST`, `-g`, `-F` conf, `-f` log and dump/cache dirs (untested here), and adjust M9 t2.
- Failover and handover take 30 to 60 s: M9 t2 text must say so, and `lab check` must poll (up to 90 s).
- Client slots: 10 total, 2 SMs resident; document "one diag at a time"; stale slot after an SM `kill -9`.
- All four routing engines give the same host LFT shape on a 2-level fat-tree; the t3 check should assert the engine in the
  log and the spine LFT (13 vs 14 lids), not host LFT differences.
- Parking lot: report the `ibsim-run` typo and hard-coded path to Debian/upstream.
