//! Verified recomputation, event admission, subscription delivery, and browser prediction.

#![forbid(unsafe_code)]

pub mod cfc;
pub mod client;
pub mod eval;
pub mod render;
pub mod subs;

pub use commonfabric_core_reference::plan_exec::{Datum, Reference, Row, RowKey, Value, World};
pub use commonfabric_core_verify::{InstalledPlan, VerifiedPlan};

/// Fixed outcomes of an executor boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Refused,
    InvalidInput,
    Limit,
    Missing,
}
