# M0: RDMA fundamentals

Goal: see what an RDMA device looks like on a Linux host, how RoCEv2 ties it to an IP address, and how to
measure it with the standard tools. You are a routing engineer, so the first stop is the thing you know best:
the IP address.

```text
h1 (eth1) ---------------- (eth1) h2
10.0.0.1/24                10.0.0.2/24
```

Both hosts are `mira-host` containers with a software RDMA device (rxe) on `eth1`. `eth1` starts **without an
IP address**. Open a shell in each host in its own terminal:

```sh
docker exec -it clab-mira-m0-rdma-basics-h1 bash
docker exec -it clab-mira-m0-rdma-basics-h2 bash
```

Run `mira lab check` at any time. `mira lab hint` reveals the next hint for the first failing check.
Save every result under `/root/results/` on the node named in the task (the directory already exists).

> **Use `mira-dev`.** RDMA devices are shared across containers, so `rdma link` lists every host's device.
> `mira-dev` prints the one that belongs to the node you are on. Use `$(mira-dev)` instead of typing a device name.

## Task 1: Explore the RDMA device

On h1 run these and read the output:

```sh
rdma link
ibv_devices
ibv_devinfo -d $(mira-dev)
ibv_devinfo -v -d $(mira-dev) | grep GID
```

Questions to answer for yourself: what is the port state and `link_layer`? How many GIDs are in the table, and
what kind are they? (No check for this task.) On this kernel the table holds one entry per address, all of type `RoCE v2`: there are no RoCE v1 entries.

A **GID** is the RDMA address of a port, 128 bits like an IPv6 address. A RoCEv2 GID is not configured by hand: the
kernel derives it from the addresses on the netdev. Right now you only see `GID[0]`, the IPv6 link-local GID, and no IPv4 one.

## Task 2: Address eth1 and find the RoCEv2 GID

1. Add `10.0.0.1/24` to `eth1` on h1 and `10.0.0.2/24` on h2.
2. Look at the GID table again. A new entry should appear: the IPv4 address mapped into IPv6 as
   `::ffff:10.0.0.1`. RoCEv2 carries RDMA inside UDP port 4791 over normal IP, which is why a plain router can
   forward it. The GID is how the RDMA stack knows which IP address to put in the packets.

The checks verify both addresses and both IPv4-mapped GIDs.

## Task 3: Measure bandwidth with ib_write_bw

`ib_write_bw` (from perftest) does RDMA WRITEs. `-R` sets up the connection with rdma-cm (like a TCP connect to
an IP address) and `-F` silences a CPU-frequency warning. The server waits, the client connects.

```sh
# h1 (server, in its own terminal)
ib_write_bw -R -F -d $(mira-dev) --bind_source_ip=10.0.0.1
# h2 (client): save the output
ib_write_bw -R -F -d $(mira-dev) --bind_source_ip=10.0.0.2 10.0.0.1 | tee /root/results/write_bw.txt
```

The server exits when the client finishes. Result file: `/root/results/write_bw.txt` on h2. The check reads the
`BW average` column.

## Task 4: Measure latency with ib_send_lat

Same pattern with SEND/RECEIVE round trips. Save the client output to `/root/results/send_lat.txt` on h2. The check
reads `t_avg` (in microseconds).

```sh
# h1:
ib_send_lat -R -F -d $(mira-dev) --bind_source_ip=10.0.0.1
# h2:
ib_send_lat -R -F -d $(mira-dev) --bind_source_ip=10.0.0.2 10.0.0.1 | tee /root/results/send_lat.txt
```

## Task 5: Connect with rdma-cm using rping

`rping` is the "ping" of rdma-cm: it connects, exchanges small messages and disconnects.

```sh
# h1:
rping -s -a 10.0.0.1 -v
# h2: 10 round trips, saved
rping -c -a 10.0.0.1 -C 10 -v | tee /root/results/rping.txt
```

The check counts the `ping data` lines in `/root/results/rping.txt` on h2.

## Task 6: Read the hardware counters

RDMA devices keep per-port counters. Real NICs count in hardware. Here, rxe counts in the kernel.

```sh
rdma statistic show link $(mira-dev)/1
```

h1 was the server, so it received all the data. Check that `rcvd_pkts` on h1 is above 1000. Notice the error
counters (`out_of_seq_request`, `duplicate_request`, `rcvd_seq_err`, `completer_retry_err`): all zero on a clean
link. They come alive in M1.

## What's real vs modelled

- **Real:** the Linux RDMA stack (rdma-core, verbs, rdma-cm, perftest) and the in-kernel rxe driver, which speaks
  real RoCEv2 (RDMA over UDP/4791). GIDs, queue pairs and counters behave as on a real host. perftest is built from
  upstream release 26.04.17 (not the distro package): it retries a rejected `-R` connect, which the distro 25.x crashes on.
- **Modelled:** there is no RDMA NIC. Packets are processed by the CPU through a virtual Ethernet link, so the
  bandwidth and latency numbers (and how they differ between your laptop's CPU architectures) say nothing about real
  hardware. rxe counters are kernel software counters.
- **Not modelled:** switches, PFC, ECN and lossless behaviour. There is a plain link here. Those arrive in later
  modules.
