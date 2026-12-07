# Host tools

Tools installed in the lab images. Run them in a node with `docker exec <container> <tool>`. Containers are named
`clab-mira-<lab-id>-<node>`.

## `mira-dcb` (mira-host)

A shim for the iproute2 `dcb` tool. veth has no DCB support, so `mira-dcb` accepts the same syntax and drives the host
PFC agent (`mira-pfcd`, an eBPF program on the data interface). Add `-j` for JSON.

```text
mira-dcb [-j] [-s] pfc set dev eth1 prio-pfc 3:on [4:off | all:off ...]
mira-dcb [-j] [-s] pfc show dev eth1
mira-dcb [-j]      app add|del|show dev eth1 dscp-prio 26:3 [...]
mira-dcb pfc storm dev eth1 prio 3 [--quanta N] [--duration S]
```

- `pfc set` turns PFC on or off per priority; `pfc show` prints the state and the pause counters.
- `app` maps a DSCP to a priority (`dscp-prio 26:3`: DSCP 26 to priority 3).
- `pfc storm` sends continuous PFC frames on a priority. It is a debugging tool, used by the PFC failure labs.

## `mira-dcqcn` (mira-host)

Controls the DCQCN agent (`mira-rpd`), which is only running when the node starts with `MIRA_DCQCN=on`.

```text
mira-dcqcn [-j] np|rp enable|disable <prio 0-7>
mira-dcqcn [-j] set <prio> <param> <value>
mira-dcqcn [-j] show [config|counters|flows]
```

`np` is the notification point (generates CNPs for CE-marked packets), `rp` the reaction point (cuts the rate of the
flow on a CNP). `set` changes a parameter:

| Param | Meaning (unit) |
|---|---|
| `k` | NP minimum CNP interval per QP (us) |
| `t_alpha` | alpha update period (us) |
| `t_i` | rate-increase timer (us) |
| `b` | byte counter threshold (bytes, 0 = off) |
| `f` | fast-recovery stages |
| `g` | inverse alpha gain, a power of two (256 means g = 1/256) |
| `r_ai`, `r_hai`, `r_min` | additive increase, hyper increase and minimum rate (kb/s) |
| `reduce_gap` | at most one rate cut per this period (us; 0 = every CNP cuts) |
| `cnp_dscp` | DSCP of generated CNPs, 0 to 63 (default 48) |

Values shown are the scaled simulated values (times multiplied by the time scale, rates in kb/s). RP parameters apply
to all flows of the RP-enabled priorities.

## `mira-traffic` (mira-host)

AI collective traffic patterns: see [`mira-traffic`](mira-traffic.md).

## `mira-ibsim-ctl` (mira-ibsim, fabric node)

The console of the simulated InfiniBand fabric. Run it in the fabric node.

```text
mira-ibsim-ctl unlink <node> <port>                   take the link on <port> of <node> down
mira-ibsim-ctl relink <node> <port>                   bring it back (no arguments: restore every unlinked port)
mira-ibsim-ctl perf-set <node> <port> <Field>=<value> set a PortCounters field
mira-ibsim-ctl clients                                list the attached clients (ibsim accepts 10 at a time)
mira-ibsim-ctl x <n>                                  drop client <n>
mira-ibsim-ctl raw <console command...>               any ibsim console command (try: raw Help)
```

`<node>` is a switch or host name from the net file (`spine1`, `leaf2`, `host3`) or its `S-` or `H-` id.

## `mira-sm` (mira-ibsim, sm nodes)

Controls the OpenSM of an `sm` node, which a supervisor keeps running.

```text
mira-sm restart | reload | stop | start | status | engine | log [lines]
```

| Command | Effect |
|---|---|
| `restart` | Stop OpenSM cleanly (SIGTERM); the supervisor starts it again, re-reading `opensm.conf`. |
| `reload` | SIGHUP: re-read `opensm.conf` and sweep (a standby's `sm_priority`; not `routing_engine`, and not the priority of the running master). |
| `stop`, `start` | Stop OpenSM and keep it stopped, then run it again. |
| `status` | Process state, then `sminfo`. |
| `engine` | The routing engine of the last routing run if this SM is the master, else its state (standby, ...); `stopped` if OpenSM is not running. Only the log since the last start counts. |
| `log` | Tail of `/var/log/opensm.log`. |

The standard `infiniband-diags` tools (`ibnetdiscover`, `ibstat`, `sminfo`, `perfquery`, ...) work as typed in the
`admin` and `sm` nodes.
