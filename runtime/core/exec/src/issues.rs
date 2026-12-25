//! The events that a rule's trigger query sends, and their identity. Issue
//! identity excludes the payload, time, delivery and label class.
use crate::{Datum, Refusal, Value, eval::order::Key};
use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, IdentityKey, SpaceIdentity, mint},
    plan::{PlanTable, RuleId, SiteId},
};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

#[cfg(not(target_arch = "wasm32"))]
mod reads;
#[cfg(not(target_arch = "wasm32"))]
mod rows;
#[cfg(not(target_arch = "wasm32"))]
mod trigger;
#[cfg(not(target_arch = "wasm32"))]
pub use reads::{Reads, markers, reads, reads_instance};
#[cfg(not(target_arch = "wasm32"))]
pub use rows::{RowSteps, Turn};
#[cfg(not(target_arch = "wasm32"))]
pub use trigger::{Event, Failure, Sent, trigger};

/// Each marker key selects one owning row and one event argument.
type Events = PlanTable<Id, (Option<Id>, Datum)>;

/// What the evaluation of a trigger query collects.
#[derive(Clone)]
pub struct Candidates {
    pub rule: RuleId,
    pub events: Rc<RefCell<Events>>,
    /// The responses that the query looked up, whether or not they are stored.
    pub responses: Rc<RefCell<BTreeSet<Id>>>,
}

impl Candidates {
    pub fn new(rule: RuleId) -> Self {
        Self {
            rule,
            events: Default::default(),
            responses: Default::default(),
        }
    }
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
