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
        let defaults = defaults(
            std::env::var_os("MALLOC_ARENA_MAX").as_deref(),
            std::env::var_os("MALLOC_TOP_PAD_").as_deref(),
            &tunables.to_string_lossy(),
        );
        // glibc grows a secondary heap with mprotect. A worker opening many
        // spaces can exhaust a partial reservation and grow one page at a time.
        // Cover the default 64-bit heap. Only touched pages become resident.
        if cfg!(target_pointer_width = "64") && defaults.top_pad {
            // SAFETY: startup is single-threaded and the byte count fits in an int.
            unsafe {
                libc::mallopt(libc::M_TOP_PAD, 64 * 1024 * 1024);
            }
        }
        if defaults.arena_max {
            let arenas = std::thread::available_parallelism().map_or(2, |n| n.get().min(8));
            // SAFETY: startup is single-threaded and the arena count is positive.
            unsafe {
                libc::mallopt(libc::M_ARENA_MAX, arenas as i32);
            }
        }
    });
}

#[derive(Debug, PartialEq)]
struct Defaults {
    arena_max: bool,
    top_pad: bool,
}

fn defaults(
    arena: Option<&std::ffi::OsStr>,
    pad: Option<&std::ffi::OsStr>,
    tunables: &str,
) -> Defaults {
    Defaults {
        arena_max: arena.is_none() && !has_tunable(tunables, "glibc.malloc.arena_max"),
        top_pad: pad.is_none() && !has_tunable(tunables, "glibc.malloc.top_pad"),
    }
}

#[test]
fn allocator_honors_independent_legacy_and_tunable_overrides() {
    let arena = Some(std::ffi::OsStr::new("4"));
    let pad = Some(std::ffi::OsStr::new("0"));
    let arena_key = "glibc.malloc.arena_max=2";
    let pad_key = "glibc.malloc.top_pad=4096";
    for (legacy_arena, legacy_pad, tunables, arena_max, top_pad) in [
        (None, None, "", true, true),
        (arena, None, "", false, true),
        (None, pad, "", true, false),
        (arena, pad, "", false, false),
        (None, None, arena_key, false, true),
        (None, None, pad_key, true, false),
        (arena, None, pad_key, false, false),
        (None, pad, arena_key, false, false),
        (
            None,
            None,
            "glibc.malloc.top_pad=0:glibc.malloc.arena_max=1",
            false,
            false,
        ),
        (
            arena,
            pad,
            "glibc.malloc.top_pad=0:glibc.malloc.arena_max=1",
            false,
            false,
        ),
    ] {
        assert_eq!(
            defaults(legacy_arena, legacy_pad, tunables),
            Defaults { arena_max, top_pad }
        );
    }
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
