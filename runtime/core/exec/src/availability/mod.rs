//! Labeled, transient outcomes of computations and guarded inputs.

use crate::{Datum, Value};
use commonfabric_core_ir::plan::UnavailableReason;
use commonfabric_core_kernel::{Clearance, LabelDictionary, TimedLabel};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reason {
    Pending,
    Syncing,
    Refused,
    Error { kind: String, message: String },
    Obsolete { guidance: Option<String> },
}

impl Reason {
    pub(crate) fn priority(&self) -> u8 {
        match self {
            Self::Error { .. } | Self::Obsolete { .. } | Self::Refused => 0,
            Self::Pending => 1,
            Self::Syncing => 2,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Unavailable {
    pub label: TimedLabel,
    pub reason: Reason,
}

pub type Outcome<T> = Result<T, Unavailable>;

impl From<&Reason> for UnavailableReason {
    fn from(reason: &Reason) -> Self {
        match reason {
            Reason::Pending => Self::Pending,
            Reason::Syncing => Self::Syncing,
            Reason::Refused => Self::Refused,
            Reason::Error { .. } => Self::Error,
            Reason::Obsolete { .. } => Self::Obsolete,
        }
    }
}

impl From<UnavailableReason> for Reason {
    fn from(reason: UnavailableReason) -> Self {
        match reason {
            UnavailableReason::Pending => Self::Pending,
            UnavailableReason::Syncing => Self::Syncing,
            UnavailableReason::Refused => Self::Refused,
            UnavailableReason::Error => Self::Error {
                kind: "computation".into(),
                message: String::new(),
            },
            UnavailableReason::Obsolete => Self::Obsolete { guidance: None },
        }
    }
}

impl Unavailable {
    /// Delivers only a public refusal when the deciding label is private.
    pub fn deliver(&self, clearance: &Clearance, labels: &mut LabelDictionary) -> Self {
        if labels.can_access_id(clearance, &self.label) == Ok(true) {
            self.clone()
        } else {
            Self {
                label: labels.public(),
                reason: Reason::Refused,
            }
        }
    }

    pub(crate) fn from_datum(value: &Datum) -> Option<Self> {
        if let Value::Reason(reason) = *value.value {
            return Some(Self {
                reason: reason.into(),
                label: value.label.clone(),
            });
        }
        None
    }

    /// Resolves ties in written order.
    pub fn first(inputs: impl IntoIterator<Item = Self>) -> Option<Self> {
        inputs.into_iter().min_by_key(|r| r.reason.priority())
    }
}

/// Runs an unguarded operation only when all its operands are ready.
pub fn compute<T, U>(inputs: &[Outcome<T>], run: impl FnOnce(Vec<&T>) -> U) -> Outcome<U> {
    if let Some(r) = Unavailable::first(inputs.iter().filter_map(|x| x.as_ref().err().cloned())) {
        return Err(r);
    }
    Ok(run(inputs
        .iter()
        .map(|x| x.as_ref().expect("available input"))
        .collect()))
}

/// Provides the authorized reason to an explicit guard.
pub fn guard<T, U>(
    input: &Outcome<T>,
    clearance: &Clearance,
    labels: &mut LabelDictionary,
    run: impl FnOnce(Result<&T, Unavailable>) -> U,
) -> U {
    run(input
        .as_ref()
        .map_err(|reason| reason.deliver(clearance, labels)))
}

#[derive(Clone, Copy)]
pub(crate) enum TraversalError {
    Fuel,
    Depth,
    Policy,
}

impl TraversalError {
    pub fn refusal(self) -> crate::Refusal {
        match self {
            Self::Policy => crate::Refusal::Unavailable,
            _ => crate::Refusal::Limit,
        }
    }
}

/// The reason that a stored value, or one that it holds, is unavailable. A value
/// that holds none costs the same whatever its size.
pub(crate) fn within(
    value: &Datum,
    labels: &mut LabelDictionary,
) -> Result<Option<Unavailable>, TraversalError> {
    if !value.may_hold_reason() {
        debug_assert!(value.reason().is_none());
        return Ok(None);
    }
    nested(value, labels, &mut { u64::MAX }, 0)
}

/// Bounds traversal of an untrusted operand and preserves enclosing labels.
pub(crate) fn nested(
    value: &Datum,
    labels: &mut LabelDictionary,
    remaining: &mut u64,
    depth: usize,
) -> Result<Option<Unavailable>, TraversalError> {
    if depth >= commonfabric_core_oplib::collections::MAX_DEPTH {
        return Err(TraversalError::Depth);
    }
    *remaining = remaining.checked_sub(1).ok_or(TraversalError::Fuel)?;
    let mut winner = Unavailable::from_datum(value);
    for child in value.children() {
        if let Some(mut reason) = nested(child, labels, remaining, depth + 1)? {
            reason.label = labels
                .join_ids(&value.label, &reason.label)
                .map_err(|_| TraversalError::Policy)?;
            winner = Unavailable::first(winner.into_iter().chain([reason]));
        }
    }
    Ok(winner)
}
