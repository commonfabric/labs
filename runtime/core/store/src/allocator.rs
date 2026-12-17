//! glibc allocation policy for native space servers.

#![allow(unsafe_code)]

/// Bounds arena retention without forcing all directory workers through two
/// allocator locks. An explicit operator limit takes precedence.
///
/// # Safety
/// Call only during single-threaded process startup, before spawning any
/// workers. glibc requires exclusive access during allocator initialization.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub unsafe fn configure() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let tunables = std::env::var_os("GLIBC_TUNABLES").unwrap_or_default();
        let configured = |legacy: &str, name: &str| {
            std::env::var_os(legacy).is_some() || has_tunable(&tunables.to_string_lossy(), name)
        };
        // glibc grows a secondary heap with mprotect. A worker opening many
        // spaces can exhaust a partial reservation and grow one page at a time.
        // Cover the default 64-bit heap. Only touched pages become resident.
        if cfg!(target_pointer_width = "64")
            && !configured("MALLOC_TOP_PAD_", "glibc.malloc.top_pad")
        {
            // SAFETY: startup is single-threaded and the byte count fits in an int.
            unsafe {
                libc::mallopt(libc::M_TOP_PAD, 64 * 1024 * 1024);
            }
        }
        if !configured("MALLOC_ARENA_MAX", "glibc.malloc.arena_max") {
            let arenas = std::thread::available_parallelism().map_or(2, |n| n.get().min(8));
            // SAFETY: startup is single-threaded and the arena count is positive.
            unsafe {
                libc::mallopt(libc::M_ARENA_MAX, arenas as i32);
            }
        }
    });
}

fn has_tunable(tunables: &str, name: &str) -> bool {
    tunables
        .split(':')
        .any(|item| item.split_once('=').is_some_and(|(key, _)| key == name))
}

#[test]
fn allocator_overrides_match_entire_tunable_names() {
    for name in ["glibc.malloc.top_pad", "glibc.malloc.arena_max"] {
        assert!(has_tunable(&format!("{name}=0"), name));
        assert!(has_tunable(
            &format!("glibc.cpu.x=1:{name}=4:glibc.malloc.check=2"),
            name
        ));
        assert!(!has_tunable(
            &format!("x={name}:{name}_extra=1:{name}"),
            name
        ));
        assert!(!has_tunable("", name));
    }
}

/// Releases unused pages across all arenas from the parking sweeper.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn trim() {
    // SAFETY: malloc_trim is thread safe and takes a byte count.
    unsafe {
        libc::malloc_trim(0);
    }
}
