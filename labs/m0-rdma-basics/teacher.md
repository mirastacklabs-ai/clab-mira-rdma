# Teacher notes: M0 RDMA fundamentals

## Learning goals

- Recognise an RDMA device on a Linux host: device, port, port state, link layer, and the netdev it is bound to.
- Explain a GID as the RDMA address of a port, and that a RoCEv2 GID is derived from an IP address on the netdev, not configured.
- Explain why RoCEv2 is routable: RDMA transport headers inside UDP (port 4791) over plain IP.
- Run the standard tools (perftest, rping) through rdma-cm and read their output: QPN, PSN, GID, bandwidth, latency.
- Read per-port RDMA counters and know which ones will matter later (the error counters).

## Concepts by task

- **t1 Explore the device.** `link_layer: Ethernet` means RoCE (InfiniBand would say `InfiniBand`). In this lab RDMA devices are shared across the containers (netdevs are not), so `rdma link` lists every host's rxe device; `mira-dev` names your own. With no IPv4 address yet, the GID table holds only the IPv6 link-local GID, typed `RoCE v2`. This kernel creates no RoCE v1 entries. There is no check for this task; it sets up the questions for t2.
- **t2 Address and GID.** Adding an IPv4 address makes the RDMA core register a new GID, the IPv4-mapped IPv6 form `::ffff:a.b.c.d`. The GID index is what a queue pair uses to choose its source IP, and so what makes RDMA traffic an IP flow a router can forward. Remove the address and the GID goes away.
- **t3 Bandwidth.** `ib_write_bw` uses RDMA WRITE, a one-sided operation: the client writes straight into memory the server registered, without the server's CPU taking part per message. `-R` sets the connection up with rdma-cm (an IP address and port, like TCP connect) instead of exchanging QP numbers out of band. The output's GIDs, QPNs and PSNs are what identify the connection, the RDMA counterpart of a TCP 5-tuple.
- **t4 Latency.** `ib_send_lat` does two-sided SEND/RECEIVE ping-pong. The receiver must have posted a receive buffer. `t_avg` is half a round trip, in microseconds.
- **t5 rdma-cm.** `rping` is a connect, exchange and disconnect over rdma-cm, the smallest end-to-end proof that address resolution, route resolution and connection setup work.
- **t6 Counters.** `rdma statistic show link` gives the per-port counters. rxe keeps 17 software counters. The data receiver (h1, the server) shows large `rcvd_pkts`. On a clean link the error counters (`out_of_seq_request`, `rcvd_seq_err`, `completer_retry_err` and others) stay at zero. M1 makes them move.

## Checks

### t2-addr-h1

**Proves:** h1's `eth1` has its IPv4 address, the first link in the chain from IP to GID.

**Counter:** `ip -4 addr show dev eth1` on h1.

**Ask:** "If RoCEv2 runs over IP, what does the RDMA device need before it can put an address in its packets?"

**Misconceptions:** "The RDMA device has its own address, separate from the netdev." In RoCE the RDMA port borrows the netdev's addresses.

### t2-addr-h2

**Proves:** h2's `eth1` has its IPv4 address on the same /24 as h1.

**Counter:** `ip -4 addr show dev eth1` on h2.

**Ask:** "What would happen to an RDMA connection between two hosts in different subnets with no router between them?"

**Misconceptions:** Giving both hosts the same address, or a different prefix length. RDMA connection setup resolves routes like any IP traffic.

### t2-gid-h1

**Proves:** the kernel turned h1's IPv4 address into the RoCEv2 GID `::ffff:10.0.0.1`.

**Counter:** the GID table in `ibv_devinfo -v` (also under `/sys/class/infiniband/<dev>/ports/1/gids/`).

**Ask:** "Before you added the address, there was one GID. Where did the new one come from, and why is it written like an IPv6 address?"

**Misconceptions:** "GIDs are configured with an RDMA tool." They are derived and follow the netdev's addresses. Another trap is thinking "RoCE v2" in the table means a protocol setting you chose. It is the GID type, and this kernel creates only v2 entries.

### t2-gid-h2

**Proves:** the same derivation on h2. Both ends now have routable RoCEv2 addresses.

**Counter:** the GID table in `ibv_devinfo -v` on h2.

**Ask:** "If you add a second IPv4 address to eth1, what do you predict the GID table will show?"

**Misconceptions:** Reading the other host's device by typing a device name by hand. RDMA devices are visible across containers, so `mira-dev` matters.

### t3-bw

**Proves:** an rdma-cm connected RC queue pair moved data with RDMA WRITE, and the client saved a bandwidth result.

**Counter:** the `BW average` column of the client's perftest output (`write_bw.txt` on h2).

**Ask:** "During an RDMA WRITE, what does the server's CPU do for each message, compared with a TCP receiver?"

**Misconceptions:** "This number says how fast RDMA is." It measures a CPU running a software RDMA device over a virtual link, nothing about real NICs. Also: running the client before the server is up, or saving the server's output instead of the client's.

### t4-lat

**Proves:** two-sided SEND/RECEIVE round trips work, and the client saved a latency result.

**Counter:** `t_avg` in the client's output (`send_lat.txt` on h2), in microseconds.

**Ask:** "Why does a SEND need the other side to have done something in advance, when a WRITE does not?"

**Misconceptions:** Reading `t_avg` as a full round trip (it is half). Comparing it with hardware RDMA: real NICs reach a few microseconds, while rxe in a VM is far slower, and that says nothing about the protocol.

### t5-rping

**Proves:** rdma-cm resolved the address, connected, exchanged 10 messages and disconnected.

**Counter:** the `ping data` lines in the client output (`rping.txt` on h2).

**Ask:** "What steps must succeed between 'I know an IP address' and 'I can send RDMA messages', and which tool in this lab shows each one?"

**Misconceptions:** "rping is ICMP ping." It uses no ICMP; it is an RDMA connection over rdma-cm. Forgetting the count makes the client run forever.

### t6-counters

**Proves:** the receiver's RDMA port counted the packets of the earlier transfers (more than 1000 `rcvd_pkts`).

**Counter:** `rcvd_pkts` in `rdma statistic show link` on h1. `sent_pkts` on h2 should be close to it.

**Ask:** "Which host received the data in the bandwidth test, and which counters would you expect to be zero on a perfect link?"

**Misconceptions:** Looking on h2 (the sender). Thinking these are NIC hardware counters: here rxe counts them in the kernel.

## Sim pitfalls

- There is no RDMA NIC. rxe implements RoCEv2 in the kernel over a virtual Ethernet link, so bandwidth and latency depend on the laptop's CPU and on arm64 vs the emulated amd64 VM. Never compare them with real hardware, or across VMs.
- The RDMA stack is real (rdma-core, verbs, rdma-cm, perftest, rxe), and so are GIDs, QPs and counters. perftest is built from upstream 26.04.17, which retries a rejected `-R` connect; the distro build may crash there.
- rxe counters are software counters (17 of them, listed from `rxe_hw_counters.h` in docs/findings/p4-rxe-cnp.md). Real NICs expose more, with vendor-specific names.
- There are no switches, PFC or ECN here. The link is plain and loses nothing, which is why the error counters stay at zero.
- RDMA devices are shared across containers (`rdma link` shows both), while netdevs are not. That is a container artefact. On a real host you would see only your own devices.

## If stuck

- **A GID check fails although the address is there.** Ask the learner to look at the GID table on the *right* device (`mira-dev`) and to compare the exact address and prefix with the check. The wrong model is usually "the GID is set separately".
- **perftest hangs or refuses.** The usual causes: the server is not running or already exited (it serves one run and stops), the client targets its own IP, or the address is bound to the wrong source. Ask what the server terminal shows.
- **A result file exists but the check reads 0.** Look at the file: it may hold an error, a server-side output, or an interrupted run. The checks parse the result row of the client output.
- **t6 is low.** The counter reflects traffic already sent. Ask which host was the receiver, and whether the bandwidth test ran to completion after the device came up.
- If the learner wants to see it done, offer to demonstrate the one task and say first what will change.
