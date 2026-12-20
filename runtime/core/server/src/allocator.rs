//! The server executable and its viewer benchmark use the same allocator.

// Projection workers allocate and return rows across thread boundaries.
#[cfg(target_os = "linux")]
pub(crate) use mimalloc::MiMalloc as ServerAllocator;
#[cfg(not(target_os = "linux"))]
pub(crate) use std::alloc::System as ServerAllocator;
