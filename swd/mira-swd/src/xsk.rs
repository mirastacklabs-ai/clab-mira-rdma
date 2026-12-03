// SPDX-License-Identifier: Apache-2.0
//! Minimal AF_XDP socket (copy mode): UMEM registration, fill/completion/RX/TX rings (mmap) and bind.
//! Single-producer/single-consumer rings shared with the kernel; indices use Acquire/Release atomics.
//! The ring index math lives in [`Ring`] and is tested without a kernel.

use std::{
    ffi::c_void,
    io,
    ptr::NonNull,
    sync::atomic::{
        AtomicU32,
        Ordering::{Acquire, Release},
    },
};

const SOL_XDP: libc::c_int = 283;
const XDP_MMAP_OFFSETS: libc::c_int = 1;
const XDP_RX_RING: libc::c_int = 2;
const XDP_TX_RING: libc::c_int = 3;
const XDP_UMEM_REG: libc::c_int = 4;
const XDP_UMEM_FILL_RING: libc::c_int = 5;
const XDP_UMEM_COMPLETION_RING: libc::c_int = 6;
const XDP_PGOFF_RX_RING: i64 = 0;
const XDP_PGOFF_TX_RING: i64 = 0x8000_0000;
const XDP_UMEM_PGOFF_FILL_RING: i64 = 0x1_0000_0000;
const XDP_UMEM_PGOFF_COMPLETION_RING: i64 = 0x1_8000_0000;
const XDP_COPY: u16 = 1 << 1;
const XDP_USE_NEED_WAKEUP: u16 = 1 << 3;
/// Set by the kernel in a ring's `flags` word when it needs a syscall to make progress on that ring.
const XDP_RING_NEED_WAKEUP: u32 = 1;

/// RX/TX descriptor (kernel ABI).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct XdpDesc {
    pub addr: u64,
    pub len: u32,
    pub options: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct UmemReg {
    addr: u64,
    len: u64,
    chunk_size: u32,
    headroom: u32,
    flags: u32,
    tx_metadata_len: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct RingOffsets {
    producer: u64,
    consumer: u64,
    desc: u64,
    flags: u64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct MmapOffsets {
    rx: RingOffsets,
    tx: RingOffsets,
    fr: RingOffsets,
    cr: RingOffsets,
}

#[repr(C)]
struct SockaddrXdp {
    family: u16,
    flags: u16,
    ifindex: u32,
    queue_id: u32,
    shared_umem_fd: u32,
}

/// One single-producer/single-consumer ring. We are the producer of fill/TX and the consumer of RX/completion.
///
/// Producer side: `local` = our producer index, `seen` = last observed kernel consumer index.
/// Consumer side: `local` = our consumer index, `seen` = last observed kernel producer index.
pub struct Ring<T: Copy> {
    prod: *const AtomicU32,
    cons: *const AtomicU32,
    desc: *mut T,
    size: u32,
    local: u32,
    seen: u32,
}

impl<T: Copy> Ring<T> {
    /// # Safety
    /// `prod`, `cons` and `desc` must point to a live ring of `size` (power of two) entries that outlives `self`,
    /// shared with exactly one counterparty that follows the SPSC protocol.
    pub unsafe fn from_raw(
        prod: *const AtomicU32,
        cons: *const AtomicU32,
        desc: *mut T,
        size: u32,
        as_producer: bool,
    ) -> Self {
        assert!(size.is_power_of_two());
        // SAFETY: caller guarantees the pointers are valid.
        let (local, seen) = unsafe {
            if as_producer {
                ((*prod).load(Acquire), (*cons).load(Acquire))
            } else {
                ((*cons).load(Acquire), (*prod).load(Acquire))
            }
        };
        Ring {
            prod,
            cons,
            desc,
            size,
            local,
            seen,
        }
    }

    /// Producer: free slots (at most `want`), refreshing the kernel's consumer index only when the cache is short.
    pub fn free(&mut self, want: u32) -> u32 {
        let used = self.local.wrapping_sub(self.seen);
        let mut free = self.size - used;
        if free < want {
            // SAFETY: `cons` is valid for the ring's lifetime.
            self.seen = unsafe { (*self.cons).load(Acquire) };
            free = self.size - self.local.wrapping_sub(self.seen);
        }
        free.min(want)
    }

    /// Producer: enqueue as many of `items` as fit and publish them. Returns how many were taken (the caller
    /// keeps the rest and retries later: a partial reservation is normal, not an error).
    pub fn push(&mut self, items: &[T]) -> usize {
        let n = self.free(items.len().min(u32::MAX as usize) as u32) as usize;
        for (i, it) in items[..n].iter().enumerate() {
            let slot = self.local.wrapping_add(i as u32) & (self.size - 1);
            // SAFETY: slot < size; the slot is free (not yet published).
            unsafe { self.desc.add(slot as usize).write(*it) };
        }
        if n > 0 {
            self.local = self.local.wrapping_add(n as u32);
            // SAFETY: `prod` is valid; Release publishes the descriptor writes above.
            unsafe { (*self.prod).store(self.local, Release) };
        }
        n
    }

    /// Producer: entries published but not yet consumed by the kernel (refreshes the kernel index).
    pub fn pending(&mut self) -> u32 {
        // SAFETY: `cons` is valid.
        self.seen = unsafe { (*self.cons).load(Acquire) };
        self.local.wrapping_sub(self.seen)
    }

    /// Consumer: dequeue up to `out.len()` entries and release them. Returns the number read.
    pub fn pop(&mut self, out: &mut [T]) -> usize {
        let want = out.len().min(u32::MAX as usize) as u32;
        let mut avail = self.seen.wrapping_sub(self.local);
        if avail < want {
            // SAFETY: `prod` is valid; Acquire pairs with the kernel's release of descriptors.
            self.seen = unsafe { (*self.prod).load(Acquire) };
            avail = self.seen.wrapping_sub(self.local);
        }
        let n = avail.min(want) as usize;
        for (i, o) in out[..n].iter_mut().enumerate() {
            let slot = self.local.wrapping_add(i as u32) & (self.size - 1);
            // SAFETY: slot < size and the entry was published by the kernel.
            *o = unsafe { self.desc.add(slot as usize).read() };
        }
        if n > 0 {
            self.local = self.local.wrapping_add(n as u32);
            // SAFETY: `cons` is valid; Release hands the slots back after our reads.
            unsafe { (*self.cons).store(self.local, Release) };
        }
        n
    }
}

struct Mapping {
    ptr: NonNull<c_void>,
    len: usize,
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: ptr/len come from a successful mmap.
        unsafe { libc::munmap(self.ptr.as_ptr(), self.len) };
    }
}

/// A bound AF_XDP socket with its UMEM rings.
pub struct Xsk {
    fd: libc::c_int,
    pub fill: Ring<u64>,
    pub comp: Ring<u64>,
    pub rx: Ring<XdpDesc>,
    pub tx: Ring<XdpDesc>,
    fill_flags: *const AtomicU32,
    tx_flags: *const AtomicU32,
    _maps: Vec<Mapping>,
}

// SAFETY: the rings are only touched by the owning thread; the raw pointers target mmaps owned by `_maps`.
unsafe impl Send for Xsk {}

fn os_err(what: &str) -> String {
    format!("{what}: {}", io::Error::last_os_error())
}

fn setsockopt<T>(fd: libc::c_int, opt: libc::c_int, v: &T, what: &str) -> Result<(), String> {
    // SAFETY: v is a valid buffer of size_of::<T>() bytes.
    let rc = unsafe {
        libc::setsockopt(
            fd,
            SOL_XDP,
            opt,
            (v as *const T).cast(),
            std::mem::size_of::<T>() as u32,
        )
    };
    if rc != 0 { Err(os_err(what)) } else { Ok(()) }
}

fn map_ring(
    fd: libc::c_int,
    pgoff: i64,
    off: &RingOffsets,
    size: u32,
    elem: usize,
) -> Result<(Mapping, *mut u8), String> {
    let len = off.desc as usize + size as usize * elem;
    // SAFETY: plain mmap of a socket ring.
    let p = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED | libc::MAP_POPULATE,
            fd,
            pgoff,
        )
    };
    if p == libc::MAP_FAILED {
        return Err(os_err("mmap ring"));
    }
    let ptr = NonNull::new(p).ok_or("mmap returned null")?;
    Ok((Mapping { ptr, len }, p.cast()))
}

impl Xsk {
    /// Create a socket on `ifindex` queue `queue` using the UMEM area `[umem, umem+len)` (page aligned, must
    /// outlive the socket), registered in `chunk`-sized frames. Copy mode.
    ///
    /// # Safety
    /// The UMEM area must stay mapped and writable for the socket's lifetime.
    pub unsafe fn open(
        umem: *mut u8,
        len: usize,
        chunk: u32,
        ifindex: u32,
        queue: u32,
        ring_sizes: [u32; 4],
    ) -> Result<Xsk, String> {
        let [fill_n, comp_n, rx_n, tx_n] = ring_sizes;
        // SAFETY: plain socket syscall.
        let fd = unsafe { libc::socket(libc::AF_XDP, libc::SOCK_RAW | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return Err(os_err("socket(AF_XDP)"));
        }
        let close_on_err = |e: String| {
            // SAFETY: fd is ours and not yet wrapped.
            unsafe { libc::close(fd) };
            e
        };
        let reg = UmemReg {
            addr: umem as u64,
            len: len as u64,
            chunk_size: chunk,
            ..Default::default()
        };
        setsockopt(fd, XDP_UMEM_REG, &reg, "XDP_UMEM_REG").map_err(close_on_err)?;
        setsockopt(fd, XDP_UMEM_FILL_RING, &fill_n, "XDP_UMEM_FILL_RING").map_err(close_on_err)?;
        setsockopt(
            fd,
            XDP_UMEM_COMPLETION_RING,
            &comp_n,
            "XDP_UMEM_COMPLETION_RING",
        )
        .map_err(close_on_err)?;
        setsockopt(fd, XDP_RX_RING, &rx_n, "XDP_RX_RING").map_err(close_on_err)?;
        setsockopt(fd, XDP_TX_RING, &tx_n, "XDP_TX_RING").map_err(close_on_err)?;

        let mut off = MmapOffsets::default();
        let mut olen = std::mem::size_of::<MmapOffsets>() as libc::socklen_t;
        // SAFETY: off is a valid buffer of olen bytes.
        let rc = unsafe {
            libc::getsockopt(
                fd,
                SOL_XDP,
                XDP_MMAP_OFFSETS,
                (&raw mut off).cast(),
                &mut olen,
            )
        };
        if rc != 0 {
            return Err(close_on_err(os_err("XDP_MMAP_OFFSETS")));
        }

        let mut maps = Vec::new();
        let mut mk = |pgoff: i64,
                      o: &RingOffsets,
                      n: u32,
                      elem: usize|
         -> Result<
            (
                *const AtomicU32,
                *const AtomicU32,
                *mut u8,
                *const AtomicU32,
            ),
            String,
        > {
            let (m, base) = map_ring(fd, pgoff, o, n, elem)?;
            maps.push(m);
            // SAFETY: offsets come from the kernel for this mapping.
            unsafe {
                Ok((
                    base.add(o.producer as usize).cast(),
                    base.add(o.consumer as usize).cast(),
                    base.add(o.desc as usize),
                    base.add(o.flags as usize).cast(),
                ))
            }
        };
        let r = (|| {
            let f = mk(XDP_UMEM_PGOFF_FILL_RING, &off.fr, fill_n, 8)?;
            let c = mk(XDP_UMEM_PGOFF_COMPLETION_RING, &off.cr, comp_n, 8)?;
            let rx = mk(XDP_PGOFF_RX_RING, &off.rx, rx_n, 16)?;
            let tx = mk(XDP_PGOFF_TX_RING, &off.tx, tx_n, 16)?;
            Ok::<_, String>((f, c, rx, tx))
        })();
        let (f, c, rx, tx) = r.map_err(close_on_err)?;
        let tx_f = tx.3;

        let sa = SockaddrXdp {
            family: libc::AF_XDP as u16,
            flags: XDP_COPY | XDP_USE_NEED_WAKEUP,
            ifindex,
            queue_id: queue,
            shared_umem_fd: 0,
        };
        // SAFETY: sa is a valid sockaddr_xdp.
        let rc = unsafe {
            libc::bind(
                fd,
                (&raw const sa).cast(),
                std::mem::size_of::<SockaddrXdp>() as u32,
            )
        };
        if rc != 0 {
            return Err(close_on_err(os_err("bind(AF_XDP, copy mode, need_wakeup)")));
        }
        // SAFETY: pointers come from the mappings kept alive in `maps`.
        let (fill, comp, rx, tx) = unsafe {
            (
                Ring::from_raw(f.0, f.1, f.2.cast(), fill_n, true),
                Ring::from_raw(c.0, c.1, c.2.cast(), comp_n, false),
                Ring::from_raw(rx.0, rx.1, rx.2.cast(), rx_n, false),
                Ring::from_raw(tx.0, tx.1, tx.2.cast(), tx_n, true),
            )
        };
        Ok(Xsk {
            fd,
            fill,
            comp,
            rx,
            tx,
            fill_flags: f.3,
            tx_flags: tx_f,
            _maps: maps,
        })
    }

    pub fn fd(&self) -> libc::c_int {
        self.fd
    }

    /// The kernel asks for a syscall to process the fill ring (RX needs a wakeup).
    pub fn fill_needs_wakeup(&self) -> bool {
        // SAFETY: the flags word lives in the fill-ring mapping kept alive by `_maps`.
        unsafe { (*self.fill_flags).load(Acquire) & XDP_RING_NEED_WAKEUP != 0 }
    }

    /// The kernel asks for a syscall to process the TX ring.
    pub fn tx_needs_wakeup(&self) -> bool {
        // SAFETY: the flags word lives in the TX-ring mapping kept alive by `_maps`.
        unsafe { (*self.tx_flags).load(Acquire) & XDP_RING_NEED_WAKEUP != 0 }
    }

    /// Wake the kernel's RX path (`recvfrom`, the need-wakeup protocol for the fill ring).
    pub fn wake_rx(&self) {
        // SAFETY: zero-length recvfrom on our socket.
        unsafe {
            libc::recvfrom(
                self.fd,
                std::ptr::null_mut(),
                0,
                libc::MSG_DONTWAIT,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
    }

    /// Kick the kernel to transmit pending TX descriptors (copy mode sends one budget per call).
    pub fn kick_tx(&self) {
        // SAFETY: zero-length sendto on our socket.
        unsafe {
            libc::sendto(
                self.fd,
                std::ptr::null(),
                0,
                libc::MSG_DONTWAIT,
                std::ptr::null(),
                0,
            )
        };
    }
}

impl Drop for Xsk {
    fn drop(&mut self) {
        // Mappings are unmapped by `_maps` after this; close the socket first.
        // SAFETY: fd is ours.
        unsafe { libc::close(self.fd) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// In-memory ring plus a "kernel" counterparty.
    struct Fake {
        prod: Box<AtomicU32>,
        cons: Box<AtomicU32>,
        mem: Vec<u64>,
        size: u32,
    }

    impl Fake {
        fn new(size: u32, start: u32) -> Fake {
            Fake {
                prod: Box::new(AtomicU32::new(start)),
                cons: Box::new(AtomicU32::new(start)),
                mem: vec![0; size as usize],
                size,
            }
        }
        fn ring(&mut self, producer: bool) -> Ring<u64> {
            // SAFETY: the boxes and vec outlive the ring within each test.
            unsafe {
                Ring::from_raw(
                    &*self.prod,
                    &*self.cons,
                    self.mem.as_mut_ptr(),
                    self.size,
                    producer,
                )
            }
        }
        /// Kernel consumes `n` entries of a ring we produce into.
        fn kernel_consume(&self, n: u32) {
            self.cons.fetch_add(n, Release);
        }
        /// Kernel produces `vals` into a ring we consume from.
        fn kernel_produce(&mut self, vals: &[u64]) {
            let p = self.prod.load(Acquire);
            for (i, v) in vals.iter().enumerate() {
                self.mem[(p.wrapping_add(i as u32) & (self.size - 1)) as usize] = *v;
            }
            self.prod.store(p.wrapping_add(vals.len() as u32), Release);
        }
    }

    #[test]
    fn producer_partial_reserve_and_wraparound() {
        let mut k = Fake::new(8, u32::MAX - 2); // indices wrap through u32::MAX
        let mut r = k.ring(true);
        assert_eq!(
            r.push(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]),
            8,
            "only 8 fit; the caller keeps the rest"
        );
        assert_eq!(r.push(&[11]), 0, "full until the kernel consumes");
        k.kernel_consume(3);
        assert_eq!(r.push(&[11, 12, 13, 14]), 3, "partial reserve: 3 of 4");
        assert_eq!(r.pending(), 8);
        k.kernel_consume(8);
        assert_eq!(r.pending(), 0);
        assert_eq!(r.push(&[20, 21]), 2);
    }

    #[test]
    fn consumer_wraparound_and_release() {
        let mut k = Fake::new(4, u32::MAX - 1);
        let mut r = k.ring(false);
        let mut out = [0u64; 8];
        assert_eq!(r.pop(&mut out), 0);
        k.kernel_produce(&[1, 2, 3]);
        assert_eq!(r.pop(&mut out[..2]), 2);
        assert_eq!(&out[..2], &[1, 2]);
        k.kernel_produce(&[4, 5, 6]);
        assert_eq!(r.pop(&mut out), 4);
        assert_eq!(&out[..4], &[3, 4, 5, 6]);
        assert_eq!(
            k.cons.load(Acquire),
            (u32::MAX - 1).wrapping_add(6),
            "consumer index released"
        );
    }

    proptest! {
        /// A random interleaving of produce/consume never loses, duplicates or reorders entries.
        #[test]
        fn spsc_roundtrip(start in any::<u32>(), ops in proptest::collection::vec((0u8..2, 1u32..9), 1..200)) {
            let size = 8u32;
            let mut a = Fake::new(size, start); // we produce, "kernel" consumes
            let mut prod = a.ring(true);
            let (mut next, mut kernel_read) = (0u64, 0u64);
            let mut inflight = 0u32;
            for (op, n) in ops {
                if op == 0 {
                    let items: Vec<u64> = (next..next + u64::from(n)).collect();
                    let took = prod.push(&items) as u32;
                    for i in 0..took {
                        // kernel side: read slot in order
                        let idx = a.cons.load(Acquire).wrapping_add(inflight + i) & (size - 1);
                        prop_assert_eq!(a.mem[idx as usize], next + u64::from(i));
                    }
                    next += u64::from(took);
                    inflight += took;
                } else {
                    let c = n.min(inflight);
                    a.kernel_consume(c);
                    kernel_read += u64::from(c);
                    inflight -= c;
                }
                prop_assert!(inflight <= size);
                prop_assert_eq!(kernel_read + u64::from(inflight), next);
            }
        }
    }
}
