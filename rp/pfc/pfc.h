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

#endif
