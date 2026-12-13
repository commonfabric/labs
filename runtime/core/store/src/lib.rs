//! The compiled-row runtime's SQLite schema, row format, and durable binding.

#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod binding;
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
pub mod space;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod two_commit;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod vectors;

/// Identifies one class in the space's durable label dictionary.
pub type LabelClassId = u32;

/// Resolves durable class IDs to the kernel's dictionary-scoped handles.
pub trait LabelClasses {
    fn resolve(&self, id: LabelClassId) -> Option<commonfabric_core_kernel::dictionary::LabelId>;
}

#[cfg(all(test, unix, feature = "server", not(target_arch = "wasm32")))]
#[path = "../tests/crash/mod.rs"]
mod crash_tests;
