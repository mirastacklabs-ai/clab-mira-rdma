// SPDX-License-Identifier: Apache-2.0
//! Pure QoS logic for swd: classifier, queues, DWRR/strict scheduler, shaper, WRED/ECN. Stub.

/// Number of egress queues (traffic classes) per port.
pub const NUM_QUEUES: usize = 8;

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn tc_in_range(tc in 0usize..NUM_QUEUES) {
            prop_assert!(tc < NUM_QUEUES);
        }
    }
}
