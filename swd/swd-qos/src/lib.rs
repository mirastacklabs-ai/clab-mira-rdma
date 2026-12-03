// SPDX-License-Identifier: Apache-2.0
//! Pure QoS logic for swd: classifier, queues, WRED/ECN, DWRR/strict scheduler, shaper.
//!
//! No I/O, no clocks (time is passed in as nanoseconds), no threads, no allocation per packet
//! (queues are pre-sized rings).

mod classifier;
mod mmu;
mod pfc;
mod pfcwd;
mod port;
mod scale;
mod scheduler;
mod shaper;
mod wred;

pub use classifier::Classifier;
pub use mmu::{
    Admitted, IngressCharge, Mmu, MmuDrop, NUM_PGS, PgConfig, PgStats, PgTransition,
    QueueMmuConfig, QueueStats, Threshold, Ticket, threshold_limit,
};
pub use pfc::{
    ETHERTYPE_MAC_CONTROL, NUM_PRIOS, PFC_DST_MAC, PFC_FRAME_LEN, PFC_OPCODE, PfcDecodeError,
    PfcFrame, PfcPortTx, PfcRx, PfcRxCounters, PfcTxConfig, PfcTxCounters, quanta_to_ns,
};
pub use pfcwd::{PfcWatchdog, WdAction, WdConfig, WdCounters, WdEvent};
pub use port::{
    Descriptor, DropReason, EgressPort, Enqueue, PortConfig, QueueConfig, QueueCounters,
};
pub use scale::{PROFILE_400G, PROFILES, ScaleProfile, headroom_bytes, scale_bytes};
pub use scheduler::{SchedKind, Scheduler};
pub use shaper::{Shaper, WIRE_OVERHEAD};
pub use wred::{Decision, Rng, WredProfile, XorShift64Star};

/// Number of egress queues (traffic classes) per port.
pub const NUM_QUEUES: usize = 8;
