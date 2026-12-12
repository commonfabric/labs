//! The compiled-row runtime's SQLite schema, row format, and durable binding.

#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod binding;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod events;
pub mod image;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod labels;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod log;
pub mod schema;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod sequencer;

/// Identifies one class in the space's durable label dictionary.
pub type LabelClassId = u32;

/// Resolves durable class IDs to the kernel's dictionary-scoped handles.
pub trait LabelClasses {
    fn resolve(&self, id: LabelClassId) -> Option<commonfabric_core_kernel::dictionary::LabelId>;
}
