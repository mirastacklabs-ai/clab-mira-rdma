// SPDX-License-Identifier: Apache-2.0
//! Pure QoS logic for swd: classifier, queues, WRED/ECN, DWRR/strict scheduler, shaper.
//!
//! No I/O, no clocks (time is passed in as nanoseconds), no threads, no allocation per packet
//! (queues are pre-sized rings).

mod classifier;
mod port;
mod scheduler;
mod shaper;
mod wred;

pub use classifier::Classifier;
pub use port::{
    Descriptor, DropReason, EgressPort, Enqueue, PortConfig, QueueConfig, QueueCounters,
};
pub use scheduler::{SchedKind, Scheduler};
pub use shaper::{Shaper, WIRE_OVERHEAD};
pub use wred::{Decision, Rng, WredProfile, XorShift64Star};

/// Number of egress queues (traffic classes) per port.
pub const NUM_QUEUES: usize = 8;
