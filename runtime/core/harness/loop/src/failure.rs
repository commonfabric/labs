//! The failures the loop itself states, and what stops a run.

use harness_records::{Boundary, Class, Failure, LimitName, LoopClass, Owed};
use harness_store::StoreError;

use crate::provider::Fault;

/// What stops a run before its model has finished the turn.
#[derive(Debug)]
pub(crate) enum Stop {
    /// The run fails, and the failure is in its terminal state.
    Fail(Failure),
    /// The run was canceled.
    Cancel,
    /// The store failed, in the run or in a child the run carries, so the
    /// run records nothing more. A later process resumes it from what is
    /// durable (AGENT-43, AGENT-47). The failure states the store's.
    Store(Failure),
}

impl From<StoreError> for Stop {
    fn from(error: StoreError) -> Self {
        Self::Store(store(error))
    }
}

impl From<Failure> for Stop {
    fn from(failure: Failure) -> Self {
        Self::Fail(failure)
    }
}

impl From<Fault> for Stop {
    fn from(fault: Fault) -> Self {
        Self::Fail(fault.into())
    }
}

/// What a step of a run returns.
pub(crate) type Step<T> = Result<T, Stop>;

pub(crate) fn failure(class: Class, boundary: Boundary, message: impl Into<String>) -> Failure {
    Failure {
        class,
        boundary,
        message: message.into(),
        detail: None,
        limit: None,
        owed: Vec::new(),
        field: None,
    }
}

/// A configuration that cannot be used (AGENT-6).
pub(crate) fn configuration(message: impl Into<String>) -> Failure {
    failure(Class::configuration(), Boundary::Configuration, message)
}

/// A configuration that cannot be used, for the field `field` of the
/// profile or of the request to open a session (RUN-14).
pub(crate) fn configuration_at(field: impl Into<String>, message: impl Into<String>) -> Failure {
    Failure {
        field: Some(field.into().into_boxed_str()),
        ..configuration(message)
    }
}

/// What a caller asked for cannot be done as asked.
pub(crate) fn caller(class: Class, message: impl Into<String>) -> Failure {
    failure(class, Boundary::Caller, message)
}

/// The store failed. The error's text is the operator's detail.
pub(crate) fn store(error: StoreError) -> Failure {
    Failure {
        detail: Some(error.to_string()),
        ..failure(
            LoopClass::Store.into(),
            Boundary::Store,
            "The store failed.",
        )
    }
}

/// A run ended at a limit (AGENT-10).
pub(crate) fn limit(name: LimitName) -> Failure {
    Failure {
        limit: Some(name),
        ..failure(
            LoopClass::Limit.into(),
            Boundary::Run,
            "The run reached one of its limits.",
        )
    }
}

/// A run ended while it owed something (AGENT-15).
pub(crate) fn owed(owed: Vec<Owed>) -> Failure {
    Failure {
        owed,
        ..failure(
            LoopClass::Owed.into(),
            Boundary::Run,
            "The model stopped while the run owed something.",
        )
    }
}

/// The model's response held no text and no tool call (AGENT-17).
pub(crate) fn empty_response() -> Failure {
    failure(
        LoopClass::EmptyResponse.into(),
        Boundary::Run,
        "The model's response held no text and no tool call.",
    )
}

/// A part of the loop found one of its own records unreadable.
pub(crate) fn corrupt(what: impl Into<String>) -> Failure {
    Failure {
        detail: Some(what.into()),
        ..failure(
            LoopClass::Store.into(),
            Boundary::Store,
            "A record of the session cannot be read.",
        )
    }
}
