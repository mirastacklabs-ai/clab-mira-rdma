// SPDX-License-Identifier: Apache-2.0
//! LPM route table and neighbour table, built from a [`KernelState`] snapshot.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use crate::{KernelState, NextHop};

/// Longest-prefix-match table: one hash map per prefix length, probed from the longest present length.
#[derive(Clone, Debug, Default)]
pub struct Lpm {
    by_len: Vec<HashMap<u32, Arc<[NextHop]>>>,
    lens: Vec<u8>, // present lengths, descending
}

fn mask(len: u8) -> u32 {
    if len == 0 {
        0
    } else {
        u32::MAX << (32 - u32::from(len))
    }
}

impl Lpm {
    pub fn new() -> Self {
        Lpm {
            by_len: vec![HashMap::new(); 33],
            lens: Vec::new(),
        }
    }

    /// Insert or replace the route for `prefix/len`.
    pub fn insert(&mut self, prefix: u32, len: u8, hops: Arc<[NextHop]>) {
        assert!(len <= 32);
        if self.by_len.is_empty() {
            self.by_len = vec![HashMap::new(); 33];
        }
        self.by_len[usize::from(len)].insert(prefix & mask(len), hops);
        if !self.lens.contains(&len) {
            self.lens.push(len);
            self.lens.sort_unstable_by(|a, b| b.cmp(a));
        }
    }

    /// Next hops of the longest matching prefix.
    pub fn lookup(&self, addr: u32) -> Option<&[NextHop]> {
        self.lens
            .iter()
            .find_map(|&l| self.by_len[usize::from(l)].get(&(addr & mask(l))))
            .map(|h| &**h)
    }
}

/// An immutable forwarding snapshot read by the data plane.
#[derive(Clone, Debug, Default)]
pub struct Fib {
    lpm: Lpm,
    neigh: HashMap<(u32, u32), [u8; 6]>,
    local: HashSet<u32>,
}

impl Fib {
    /// Build from kernel state. For equal prefixes the lowest metric wins.
    pub fn build(st: &KernelState) -> Fib {
        let mut best: HashMap<(u32, u8), (u32, &[NextHop])> = HashMap::new();
        for r in st.routes.iter().filter(|r| !r.nexthops.is_empty()) {
            let key = (r.dst & mask(r.prefix_len), r.prefix_len);
            match best.get(&key) {
                Some((m, _)) if *m <= r.metric => {}
                _ => {
                    best.insert(key, (r.metric, &r.nexthops));
                }
            }
        }
        let mut lpm = Lpm::new();
        for ((p, l), (_, hops)) in best {
            lpm.insert(p, l, hops.into());
        }
        let neigh = st
            .neighs
            .iter()
            .map(|n| ((n.ifindex, n.ip), n.mac))
            .collect();
        let local = st.addrs.iter().map(|a| a.addr).collect();
        Fib { lpm, neigh, local }
    }

    pub fn route(&self, dst: u32) -> Option<&[NextHop]> {
        self.lpm.lookup(dst)
    }

    /// True if `ip` is an address of this switch (never forwarded).
    pub fn is_local(&self, ip: u32) -> bool {
        self.local.contains(&ip)
    }

    pub fn neigh(&self, ifindex: u32, ip: u32) -> Option<[u8; 6]> {
        self.neigh.get(&(ifindex, ip)).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Neigh, Route};
    use proptest::prelude::*;

    fn hop(i: u32) -> Arc<[NextHop]> {
        vec![NextHop {
            gw: None,
            ifindex: i,
        }]
        .into()
    }

    proptest! {
        /// LPM agrees with a brute-force scan over all routes.
        #[test]
        fn lpm_matches_linear_scan(
            routes in proptest::collection::vec((any::<u32>(), 0u8..=32), 0..40),
            addrs in proptest::collection::vec(any::<u32>(), 1..40),
        ) {
            let mut lpm = Lpm::new();
            let mut table: HashMap<(u32, u8), u32> = HashMap::new();
            for (i, (p, l)) in routes.iter().enumerate() {
                lpm.insert(*p, *l, hop(i as u32));
                table.insert((p & mask(*l), *l), i as u32);
            }
            for a in addrs {
                let want = table
                    .iter()
                    .filter(|((p, l), _)| a & mask(*l) == *p)
                    .max_by_key(|((_, l), _)| *l)
                    .map(|(_, i)| *i);
                let got = lpm.lookup(a).map(|h| h[0].ifindex);
                prop_assert_eq!(got, want);
            }
        }
    }

    #[test]
    fn build_prefers_lowest_metric_and_resolves_neighbours() {
        let h = |i| {
            vec![NextHop {
                gw: Some(0x0a00_0001),
                ifindex: i,
            }]
        };
        let st = KernelState {
            routes: vec![
                Route {
                    dst: 0,
                    prefix_len: 0,
                    metric: 100,
                    nexthops: h(1),
                },
                Route {
                    dst: 0,
                    prefix_len: 0,
                    metric: 10,
                    nexthops: h(2),
                },
                Route {
                    dst: 0x0a02_0200,
                    prefix_len: 24,
                    metric: 0,
                    nexthops: h(3),
                },
            ],
            neighs: vec![Neigh {
                ifindex: 3,
                ip: 0x0a00_0001,
                mac: [1, 2, 3, 4, 5, 6],
            }],
            ..Default::default()
        };
        let f = Fib::build(&st);
        assert_eq!(f.route(0x0808_0808).unwrap()[0].ifindex, 2);
        assert_eq!(f.route(0x0a02_0205).unwrap()[0].ifindex, 3);
        assert_eq!(f.neigh(3, 0x0a00_0001), Some([1, 2, 3, 4, 5, 6]));
        assert_eq!(f.neigh(2, 0x0a00_0001), None);
        assert!(Fib::default().route(1).is_none());
    }
}
