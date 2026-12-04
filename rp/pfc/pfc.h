/* SPDX-License-Identifier: GPL-2.0 */
/* Shared between the eBPF programs and the userspace tools: map layout and constants. */
#ifndef MIRA_PFC_H
#define MIRA_PFC_H

#define MIRA_NPRIO 8
#define MIRA_ETH_P_PAUSE 0x8808
#define MIRA_PFC_OPCODE 0x0101
#define MIRA_PIN_ROOT "/sys/fs/bpf/mira"

/* cfg[0]: nanoseconds per pause quantum (512 bit times at the port's sim speed), times 1000. */
#define MIRA_CFG_NSQ_MILLI 0
/* cfg[1]: port speed in Mb/s (the qdisc paces dequeue at this rate while it is installed, D32). */
#define MIRA_CFG_SPEED_MBPS 1
/* cfg[2]: pacing burst in bytes (about 2 x MTU of 1500 plus wire overhead). */
#define MIRA_CFG_BURST_BYTES 2
/* cfg[3]: packets the qdisc still held when `prio-pfc off` had to remove it after the drain timeout (userspace-written). */
#define MIRA_CFG_LEFTOVER 3
#define MIRA_WIRE_OVERHEAD 20 /* preamble + SFD + inter-frame gap, added to every frame's length */

#endif
