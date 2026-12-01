// SPDX-License-Identifier: Apache-2.0
//! FIB for swd: LPM table, neighbour table, ECMP hash; netlink sync behind a trait. Stub.

/// Source of kernel routes and neighbours (netlink in production, a fake in tests).
pub trait KernelSync {
    /// Human-readable name of the source.
    fn name(&self) -> &'static str;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;
    impl KernelSync for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }
    }

    #[test]
    fn trait_usable() {
        assert_eq!(Fake.name(), "fake");
    }
}
