//! The events that a rule's trigger query sends, and their identity. Issue
//! identity excludes the payload, time, delivery and label class.
use crate::{Datum, Refusal, Value, eval::order::Key};
#[cfg(not(target_arch = "wasm32"))]
use crate::{
    World,
    cfc::Session,
    eval::{EvalCounters, Evaluator},
};
use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, IdentityKey, SpaceIdentity, mint},
    plan::{PlanTable, RuleId, SiteId},
};
#[cfg(not(target_arch = "wasm32"))]
use commonfabric_core_kernel::LabelDictionary;
#[cfg(not(target_arch = "wasm32"))]
use commonfabric_core_store::schema::outcome::Limit;
#[cfg(not(target_arch = "wasm32"))]
use commonfabric_core_verify::VerifiedPlan;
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

/// Each marker key selects one owning row and one event argument.
type Events = PlanTable<Id, (Option<Id>, Datum)>;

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

/// An event that a trigger query sends under a key that has no marker.
#[cfg(not(target_arch = "wasm32"))]
pub struct Event {
    pub marker: Id,
    /// The row that the call site belongs to, where it is inside a `map`.
    pub owner: Option<Id>,
    /// The argument. Its label covers everything the query observed (VIEW-68).
    pub value: Datum,
}

/// Why a trigger query sent nothing.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Failure {
    pub refusal: Refusal,
    /// The limit that the query reached, and its value.
    pub limit: Option<(Limit, u64)>,
    pub clearance_denied: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.limit {
            Some((limit, bound)) => write!(f, "it reached the {} limit of {bound}", limit.name()),
            None if self.clearance_denied => {
                f.write_str("it read a row that the writer may not read")
            }
            None => write!(f, "it was refused with {:?}", self.refusal),
        }
    }
}

/// Runs the trigger query of `rule` over `world` and returns its events in
/// marker order. The caller decides which of them may fire.
#[cfg(not(target_arch = "wasm32"))]
pub fn trigger(
    plan: &VerifiedPlan<'_>,
    world: &mut World,
    session: &Session,
    identity: &SpaceIdentity,
    rule: RuleId,
    labels: &mut LabelDictionary,
) -> Result<Vec<Event>, Failure> {
    let definition = &plan.rules[&rule];
    let candidates = Candidates::new(rule);
    world.issues = Some(candidates.clone());
    let mut counts = EvalCounters::default();
    let result = Evaluator::new(
        plan,
        world,
        session,
        identity,
        &Default::default(),
        &Default::default(),
    )
    .query(
        definition.query,
        &[],
        labels,
        definition.budget.fuel,
        &mut counts,
    );
    world.issues = None;
    let failure = |refusal| Failure {
        refusal,
        limit: counts.limit,
        clearance_denied: counts.clearance_denied,
    };
    let existence = result.map_err(failure)?.existence;
    let events = candidates.events.take();
    let events = events.into_iter().map(|(marker, (owner, mut value))| {
        value.label = crate::outbox::native::disclosure(&value, labels)
            .and_then(|label| labels.join_ids(&existence, &label).ok())
            .ok_or_else(|| failure(Refusal::Refused))?;
        Ok(Event {
            marker,
            owner,
            value,
        })
    });
    events.collect()
}
