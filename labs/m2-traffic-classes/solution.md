# M2 solution

Every `mira-cli config` command is idempotent: run it twice and the result is the same. Quote `'Ethernet8|3'`.

## Task 1

```sh
mira-cli show qos map dscp-tc   # DSCP 26 -> TC 3, DSCP 48 -> TC 6, everything else -> TC 0
mira-cli show scheduler         # all queues DWRR weight 1, queue 6 strict
```

## Task 2

```sh
# leaf1
mira-cli clear counters
# h3
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.3.1
# h1
ib_write_bw -R -F -D 8 -T 104 -d $(mira-dev) --bind_source_ip=10.0.1.1 10.0.3.1 | tee /root/results/t2_roce.txt
# leaf1
mira-cli show queue counters Ethernet8 --json > /root/results/t2_queues.json
```

`-T 104` is ToS 104 = DSCP 26 << 2, which the switch maps to TC 3, so the packets leave Ethernet8 in queue 3.

## Task 3

```sh
# leaf1
mira-cli config scheduler 'Ethernet8|3' --type DWRR --weight 70
mira-cli config scheduler 'Ethernet8|0' --type DWRR --weight 30
mira-cli clear counters
# h3
ib_write_bw -R -F -D 10 -d $(mira-dev) --bind_source_ip=10.0.3.1 &
iperf3 -s -1 &
# h1 and h2 together
ib_write_bw -R -F -D 10 -T 104 -d $(mira-dev) --bind_source_ip=10.0.1.1 10.0.3.1 | tee /root/results/t3_roce.txt
iperf3 -c 10.0.3.1 -t 10 -f m | tee /root/results/t3_tcp.txt
# leaf1
mira-cli show queue counters Ethernet8 --json > /root/results/t3_queues.json
```

With both queues backlogged, DWRR serves bytes in proportion to the weights: queue 3 gets about 70% of the port.

## Task 4

```sh
# leaf1
mira-cli config wred ROCE --min 20000 --max 100000 --prob 20 --ecn on --wred off
mira-cli config queue 'Ethernet8|3' --wred-profile ROCE
mira-cli clear counters
# h3
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18515 &
ib_write_bw -R -F -D 8 -d $(mira-dev) --bind_source_ip=10.0.3.1 -p 18516 &
# h1 and h2 together
ib_write_bw -R -F -D 8 -T 106 -d $(mira-dev) --bind_source_ip=10.0.1.1 -p 18515 10.0.3.1 | tee /root/results/t4_h1.txt
ib_write_bw -R -F -D 8 -T 106 -d $(mira-dev) --bind_source_ip=10.0.2.1 -p 18516 10.0.3.1 | tee /root/results/t4_h2.txt
# leaf1
mira-cli show queue counters Ethernet8 --json > /root/results/t4_queues.json
```

ToS 106 = 104 + 2 sets ECT(0), so the profile marks packets (CE) once queue 3 is deeper than 20000 bytes. The
marks are counted but rxe does not react to them.
