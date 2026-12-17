//! glibc allocation policy for native space servers.

#![allow(unsafe_code)]

/// Bounds arena retention without forcing all directory workers through two
/// allocator locks. An explicit operator limit takes precedence.
pub fn configure() {
    // glibc grows a secondary heap with mprotect. A worker opening many
    // spaces can exhaust a partial reservation and grow one page at a time.
    // Cover the default 64-bit heap. Only touched pages become resident.
    if cfg!(target_pointer_width = "64") && std::env::var_os("MALLOC_TOP_PAD_").is_none() {
        // SAFETY: the argument is a positive byte count accepted by glibc.
        unsafe {
            libc::mallopt(libc::M_TOP_PAD, 64 * 1024 * 1024);
        }
    }
    if std::env::var_os("MALLOC_ARENA_MAX").is_none() {
        let arenas = std::thread::available_parallelism().map_or(2, |n| n.get().min(8));
        // SAFETY: glibc accepts this option and a positive number of arenas.
        unsafe {
            libc::mallopt(libc::M_ARENA_MAX, arenas as i32);
        }
    }
}

/// Releases unused pages across all arenas from the parking sweeper.
pub fn trim() {
    // SAFETY: malloc_trim is thread safe and takes a byte count.
    unsafe {
        libc::malloc_trim(0);
    }
}
