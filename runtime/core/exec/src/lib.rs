//! Verified recomputation, event admission, subscription delivery, and browser prediction.

#![forbid(unsafe_code)]

#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod across;
pub mod availability;
pub mod cfc;
pub mod client;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod demand;
pub mod eval;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod instances;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod kept;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod label_test;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod members;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod pattern_refs;
pub mod render;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod rules;
pub mod runtime;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod scalar;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub mod sources;
pub mod subs;

pub use crate::runtime::{Datum, Reference, Row, RowKey, Value, World};
pub use commonfabric_core_verify::{InstalledPlan, VerifiedPlan};

/// Fixed outcomes of an executor boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Refused,
    InvalidInput,
    Limit,
    Missing,
}

#[cfg(test)]
extern crate self as commonfabric_core_exec;

#[cfg(test)]
#[path = "../../tests/recompute/mod.rs"]
mod recompute;
