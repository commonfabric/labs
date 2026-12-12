//! Verified recomputation, event admission, subscription delivery, and browser prediction.

#![forbid(unsafe_code)]

pub mod across;
pub mod availability;
pub mod cfc;
pub mod client;
pub mod demand;
pub mod eval;
pub mod instances;
pub mod kept;
pub mod label_test;
pub mod members;
pub mod pattern_refs;
pub mod render;
pub mod rules;
pub mod runtime;
pub mod scalar;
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
