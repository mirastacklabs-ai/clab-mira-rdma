# CONFIG_DB schema

The switch is configured by one JSON file, `/etc/mira/config_db.json`, in the SONiC `CONFIG_DB` style: top-level
tables, each a map from a key to an entry whose fields are all **strings**. Composite keys join their parts with `|`
(`Ethernet0|3`). Unknown tables and unknown fields are rejected. Labs ship the file in their `config/` folder; a
node without one gets a generated default (speed from `MIRA_PORT_SPEED`). Edit it live with
[`mira-cli config`](mira-cli.md) and `config save`.

Byte values are **simulated** bytes (the platform scales buffers to the simulated speed), rates are Mb/s of the
simulated link.

| Table | Key | Fields |
|---|---|---|
| `DEVICE_METADATA` | `localhost` | `hostname`; `scale_profile` (the real speed the sim stands for, such as `400G`, `100G`, `800G`; default `400G`; suffix M, G or T) |
| `PORT` | `Ethernet0` | `alias`; `speed` (sim Mb/s); `mtu`; `admin_status` (`up` or `down`) |
| `INTERFACE` | `Ethernet0\|10.0.1.254/24` | no fields. The key assigns the address. A plain `Ethernet0` key is accepted and ignored. |
| `DSCP_TO_TC_MAP` | map name | `"0"` to `"63"` (DSCP) mapped to `"0"` to `"7"` (traffic class) |
| `PORT_QOS_MAP` | `Ethernet0` | `dscp_to_tc_map` (name); `pfc_enable` (lossless priorities, comma-joined, such as `3,4`); `pfc_to_pg_map` (name of a priority to PG map; default identity); `pfc_quanta` (1 to 65535, default 65535, sent with each XOFF) |
| `SCHEDULER` | name | `type` (`STRICT` or `DWRR`); `weight` |
| `QUEUE` | `Ethernet0\|3` | `scheduler`; `wred_profile`; `max_bytes` |
| `WRED_PROFILE` | name | `ecn` (`ecn_all` or `ecn_none`); `wred` (`true`/`false`: drop non-ECT packets between min and max); `min_bytes`; `max_bytes`; `max_prob` (percent, 0 to 100) |
| `BUFFER_POOL` | `ingress_lossless_pool`, `egress_lossy_pool`, `egress_lossless_pool` | `type` (`ingress` or `egress`); `mode` (accepted for SONiC compatibility); `size` (bytes; default derived from the scale profile) |
| `BUFFER_PROFILE` | name | `pool`; `size` (reserved bytes per PG or queue); `dynamic_th` (-7 to 3, alpha = 2^value) or `static_th` (bytes), exclusive; `xoff` (headroom bytes); `xon`; `xon_offset` |
| `BUFFER_PG` | `Ethernet0\|3-4` | `profile`. The key may name several ports (`Ethernet0,Ethernet4`) and a PG range. |
| `BUFFER_QUEUE` | `Ethernet0\|0-2` | `profile`. Same key syntax as `BUFFER_PG`. |
| `PFC_PRIORITY_TO_PRIORITY_GROUP_MAP` | map name | `"0"` to `"7"` (priority) mapped to `"0"` to `"7"` (PG) |
| `PFC_WD` | `GLOBAL` or a port | `status` (`enabled` default, or `disabled` to override `GLOBAL` on one port); `detection_time` (ms, default 200); `restoration_time` (ms, default 200); `action` (`drop` default, or `forward`) |
| `ECMP` | `global` (the only key) | `hash_seed` (0 to 4294967295, default 0); `hash_fields` (see below) |

## ECMP

`ECMP|global` controls how the switch spreads flows over equal-cost next hops:

- `hash_fields` is a comma-joined subset of `src_ip,dst_ip,proto,src_port,dst_port`. The default is all five.
  Dropping `src_port` and `dst_port` makes every flow between two hosts take one path (hash polarisation); RoCEv2
  uses the UDP source port as its entropy, so it is the field that spreads queue pairs.
- `hash_seed` changes which path each flow takes without changing the spreading. Two tiers with the same seed
  and fields hash identically, which is the classic polarisation trap.

```json
{
  "ECMP": { "global": { "hash_fields": "src_ip,dst_ip,proto,src_port,dst_port", "hash_seed": "7" } }
}
```

## Errors

An invalid value is rejected with the table, key, field and reason, for example
`ECMP|global: hash_fields: unknown field "ip", allowed: src_ip,dst_ip,proto,src_port,dst_port`.
