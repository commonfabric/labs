//! Counts live requested Rust bytes in an isolated test process.

use std::{
    alloc::{GlobalAlloc, Layout},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

pub struct LiveHeap<A> {
    inner: A,
    bytes: AtomicUsize,
}

impl<A> LiveHeap<A> {
    pub const fn new(inner: A) -> Self {
        Self {
            inner,
            bytes: AtomicUsize::new(0),
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes.load(Relaxed)
    }

    fn record(&self, ptr: *mut u8, old: usize, new: usize) -> *mut u8 {
        if !ptr.is_null() {
            // Apply a shrink or growth in one atomic operation.
            self.bytes.fetch_add(new.wrapping_sub(old), Relaxed);
        }
        ptr
    }
}

// SAFETY: Forward each operation unchanged, including the allocator's own
// zeroing and resizing paths. A failed resize leaves the old allocation live.
unsafe impl<A: GlobalAlloc> GlobalAlloc for LiveHeap<A> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.record(unsafe { self.inner.alloc(layout) }, 0, layout.size())
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        self.record(unsafe { self.inner.alloc_zeroed(layout) }, 0, layout.size())
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        self.record(
            unsafe { self.inner.realloc(ptr, layout, size) },
            layout.size(),
            size,
        )
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.bytes.fetch_sub(layout.size(), Relaxed);
        unsafe { self.inner.dealloc(ptr, layout) };
    }
}

#[test]
fn live_bytes_follow_successful_allocations_and_resizes() {
    let heap = LiveHeap::new(std::alloc::System);
    let layout = |size| Layout::from_size_align(size, 8).unwrap();
    // SAFETY: Each successful allocation is used with its current size and
    // original alignment until it is resized or freed.
    unsafe {
        let first = heap.alloc(layout(8));
        assert!(!first.is_null());
        let second = heap.alloc_zeroed(layout(16));
        assert!(!second.is_null());
        assert_eq!(second.read(), 0);
        assert_eq!(heap.bytes(), 24);
        let grown = heap.realloc(second, layout(16), 32);
        assert!(!grown.is_null());
        assert_eq!(heap.bytes(), 40);
        assert!(heap.record(std::ptr::null_mut(), 32, 64).is_null());
        assert_eq!(heap.bytes(), 40);
        let shrunk = heap.realloc(grown, layout(32), 8);
        assert!(!shrunk.is_null());
        assert_eq!(heap.bytes(), 16);
        heap.dealloc(first, layout(8));
        heap.dealloc(shrunk, layout(8));
        assert_eq!(heap.bytes(), 0);
    }
}
