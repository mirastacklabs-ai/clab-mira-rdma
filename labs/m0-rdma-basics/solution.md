# M0 solution

## Task 1: Explore

`rdma link` shows one device per host, state `ACTIVE`, bound to `eth1`. (It also lists the other node's device
without a `netdev`: RDMA devices are shared across containers. `mira-dev` picks yours.) `ibv_devinfo` reports
`link_layer: Ethernet`, which means RoCE. `ibv_devinfo -v | grep GID` shows only `GID[0]`, the IPv6 link-local
address, as `RoCE v2`.

## Task 2: Address and GIDs

```sh
# h1
ip addr add 10.0.0.1/24 dev eth1
# h2
ip addr add 10.0.0.2/24 dev eth1
```

`ibv_devinfo -v -d $(mira-dev) | grep GID` now shows `GID[1]: ::ffff:10.0.0.x, RoCE v2`. The RDMA core registers a GID
for every address on the bound netdev. The same table is in `/sys/class/infiniband/<dev>/ports/1/gids/`. An IPv4
address becomes the IPv4-mapped IPv6 address `::ffff:a.b.c.d`. Remove the address and the GID disappears.

## Task 3: ib_write_bw

```sh
# h1
ib_write_bw -R -F -d $(mira-dev) --bind_source_ip=10.0.0.1
# h2
ib_write_bw -R -F -d $(mira-dev) --bind_source_ip=10.0.0.2 10.0.0.1 | tee /root/results/write_bw.txt
```

The output lists the local and remote GIDs, queue pair numbers and PSNs. Those are the RDMA identifiers that replace
TCP's address and port tuple. The result row gives bytes per message, iterations, peak and average bandwidth.

## Task 4: ib_send_lat

```sh
# h1
ib_send_lat -R -F -d $(mira-dev) --bind_source_ip=10.0.0.1
# h2
ib_send_lat -R -F -d $(mira-dev) --bind_source_ip=10.0.0.2 10.0.0.1 | tee /root/results/send_lat.txt
```

`t_avg` is the average half round trip in microseconds. Software rxe is far slower than a hardware NIC (single
microseconds on real silicon).

## Task 5: rping

```sh
# h1
rping -s -a 10.0.0.1 -v
# h2
rping -c -a 10.0.0.1 -C 10 -v | tee /root/results/rping.txt
```

## Task 6: Counters

```sh
# h1
rdma statistic show link $(mira-dev)/1
```

`rcvd_pkts` on h1 is large because h1 received the data of the `ib_write_bw` run. `sent_pkts` on h2 matches. With
the default settings the error counters stay at zero.

## Apply it all

`mira lab solution --apply` runs these steps for you.
