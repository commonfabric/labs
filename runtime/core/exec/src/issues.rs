//! The events that a rule's trigger query sends, and their identity. Issue
//! identity excludes the payload, time, delivery and label class.
use crate::{Datum, Refusal, Value, eval::order::Key};
use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, IdentityKey, SpaceIdentity, mint},
    plan::{PlanTable, RuleId, SiteId},
};
use std::{cell::RefCell, rc::Rc};

#[cfg(not(target_arch = "wasm32"))]
mod reads;
#[cfg(not(target_arch = "wasm32"))]
mod rows;
#[cfg(not(target_arch = "wasm32"))]
mod trigger;
#[cfg(not(target_arch = "wasm32"))]
pub use reads::{Reads, markers, reads};
#[cfg(not(target_arch = "wasm32"))]
pub use rows::RowSteps;
#[cfg(not(target_arch = "wasm32"))]
pub use trigger::{Event, Failure, Sent, trigger};

pub struct Candidate {
    /// The row that the call site belongs to.
    pub owner: Option<Id>,
    /// The time before which the event is not sent, where the call states one.
    pub at: Option<i64>,
    pub event: Datum,
}

/// The candidates by the key of their marker.
type Events = PlanTable<Id, Candidate>;

#[derive(Clone)]
pub struct Candidates {
    pub rule: RuleId,
    pub events: Rc<RefCell<Events>>,
}

impl Candidates {
    pub fn new(rule: RuleId) -> Self {
        Self {
            rule,
            events: Default::default(),
        }
    }
}

/// The whole millisecond from which an event may be sent, or none where the
/// value is not a time.
pub(crate) fn time(value: &Value) -> Option<i64> {
    match value {
        Value::Some(value) => time(&value.value),
        Value::Int(at) => Some(*at),
        Value::Number(at) => {
            let at = f64::from_bits(at.bits());
            at.is_finite().then(|| at.ceil() as i64)
        }
        _ => None,
    }
}

/// The marker of a call with a period. An instance has one, which holds the
/// result of the latest event.
pub fn periodic(space: &SpaceIdentity, instance: Id, site: SiteId) -> Result<Id, Refusal> {
    marker(space, instance, site, None, None, &Value::Undefined)
}

pub fn marker(
    space: &SpaceIdentity,
    instance: Id,
    site: SiteId,
    owner: Option<Id>,
    user: Option<&[u8]>,
    key: &Value,
) -> Result<Id, Refusal> {
    let source = mint(
        space,
        &Cause::Derived {
            site,
            from: Derivation::Join {
                left: instance,
                right: owner,
            },
        },
    );
    let input = mint(
        space,
        &Cause::Derived {
            site,
            from: Derivation::SubKey {
                input: source,
                key: user.map_or(IdentityKey::Absent, IdentityKey::Bytes),
            },
        },
    );
    Ok(Key::new(key)?.with(|key| {
        mint(
            space,
            &Cause::Derived {
                site,
                from: Derivation::SubKey { input, key },
            },
        )
    }))
}
