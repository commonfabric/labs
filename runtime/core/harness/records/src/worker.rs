//! The worker's records of a request from a pattern (RUN-15, RUN-27).
//!
//! The claim, the lease, and the result are rows of a pattern, which the
//! engine's modules state. These are what the harness itself keeps of them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    ids::{SessionId, Timestamp},
    run::TerminalState,
    schema::Stamp,
};

/// The worker's record of a claim on a request from a pattern (RUN-15).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkerClaim {
    /// The record's schema.
    pub schema: Stamp<WorkerClaim>,
    /// The request's key, which is also the idempotency key of the session
    /// the worker opens for it.
    pub request: String,
    /// The person whose request it is.
    pub person: String,
    /// The harness's own key, which the claim names.
    pub claimant: String,
    /// The claim's event identifier, derived from the request's key and the
    /// harness's key.
    pub event: String,
    /// The session the worker opened for the request.
    pub session: SessionId,
    /// When the claim's lease ends unless it is renewed.
    pub lease_until: Timestamp,
}

/// The worker's record of the result it wrote for a request (RUN-15).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkerResult {
    /// The record's schema.
    pub schema: Stamp<WorkerResult>,
    /// The request's key.
    pub request: String,
    /// The harness's own key.
    pub claimant: String,
    /// The event identifier of the verb that writes the result, derived from
    /// the request's key, so a result is written once.
    pub event: String,
    /// The terminal state of the run.
    pub state: TerminalState,
    /// The result the run supplied with `submit_result`. A result of
    /// `null` is written `null`, and the member is absent where the run
    /// supplied none.
    #[serde(
        default,
        deserialize_with = "crate::raw::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub result: Option<Value>,
}
