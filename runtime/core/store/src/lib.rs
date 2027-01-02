//! The runtime's SQLite schema, row format, and durable binding.

#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod binding;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod calls;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod daily;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod events;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod fence;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod history;
pub mod image;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod instances;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod invitations;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod kept;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod labels;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod log;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod members;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod names;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod outbox;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod park;
pub mod schema;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod search;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod sequencer;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod signers;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod space;
#[cfg(all(feature = "tables", target_arch = "wasm32"))]
mod sqlite_host;
// Only the server uses some parts of it.
#[cfg(feature = "tables")]
#[cfg_attr(
    not(all(feature = "server", not(target_arch = "wasm32"))),
    allow(dead_code, unused_imports)
)]
pub mod tables;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod two_commit;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod vectors;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod watermarks;

/// Identifies one class in the space's durable label dictionary.
pub type LabelClassId = u32;

/// Resolves durable class IDs to the kernel's dictionary-scoped handles.
pub trait LabelClasses {
    fn resolve(&self, id: LabelClassId) -> Option<commonfabric_core_kernel::dictionary::LabelId>;
}

#[cfg(all(test, unix, feature = "server", not(target_arch = "wasm32")))]
#[path = "../tests/crash/mod.rs"]
mod crash_tests;

/// Absolute seconds in the durable SQL and grant formats.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    feature = "server",
    derive(serde::Serialize, serde::Deserialize),
    serde(transparent)
)]
pub struct TimestampSecs<T>(pub T);

impl TimestampSecs<u64> {
    /// Returns the exclusive cutoff for event and lease clocks.
    pub fn millis(self) -> u64 {
        self.0.saturating_mul(1000)
    }
}

impl TimestampSecs<i64> {
    /// Tests a signed row deadline without overflowing at either clock extreme.
    pub fn expired_at_ms(self, now_ms: i64) -> bool {
        self.0 <= now_ms.div_euclid(1000)
    }

    pub fn millis(self) -> u64 {
        TimestampSecs(u64::try_from(self.0).unwrap_or_default()).millis()
    }
}

#[test]
fn signed_deadlines_expire_at_the_exact_millisecond() {
    for seconds in [-2_i64, 0, 2] {
        let end = TimestampSecs(seconds);
        assert!(!end.expired_at_ms(seconds * 1000 - 1));
        assert!(end.expired_at_ms(seconds * 1000));
        assert!(end.expired_at_ms(seconds * 1000 + 1));
    }
    assert!(!TimestampSecs(i64::MAX).expired_at_ms(i64::MAX));
    assert!(TimestampSecs(i64::MIN).expired_at_ms(i64::MIN));
}

/// The glibc arena controls used by native server entry points.
#[cfg(all(
    feature = "server",
    any(test, all(target_os = "linux", target_env = "gnu"))
))]
pub mod allocator;
