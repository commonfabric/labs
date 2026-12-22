//! Runs the trigger query of a rule that fires as its writer.
use super::Candidates;
use crate::{
    Datum, Refusal, World,
    cfc::Session,
    eval::{EvalCounters, Evaluator},
};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::RuleId,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::schema::outcome::Limit;
use commonfabric_core_verify::VerifiedPlan;

/// An event that a trigger query sends under a key that has no marker.
pub struct Event {
    pub marker: Id,
    /// The row that the call site belongs to, where it is inside a `map`.
    pub owner: Option<Id>,
    /// The argument. Its label covers everything the query observed (VIEW-68).
    pub value: Datum,
}

/// Why a trigger query gave no events.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    /// The query passed this bound.
    Bound(Limit, u64),
    /// The query read something that the writer may not read.
    Clearance,
    /// An input has no value, as a wish has none before it is matched. The
    /// rule waits for it, as a view does (VIEW-79).
    Unavailable,
    Refused(Refusal),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bound(limit, value) => {
                write!(f, "it passed the {} bound of {value}", limit.name())
            }
            Self::Clearance => f.write_str("it read something that the writer may not read"),
            Self::Unavailable => f.write_str("it read an input that has no value"),
            Self::Refused(refusal) => write!(f, "it was refused with {refusal:?}"),
        }
    }
}

impl Failure {
    fn new(refusal: Refusal, counts: &EvalCounters) -> Self {
        if let Some((limit, value)) = counts.limit {
            Self::Bound(limit, value)
        } else if counts.clearance_denied {
            Self::Clearance
        } else if counts.unavailable.is_some() {
            Self::Unavailable
        } else {
            Self::Refused(refusal)
        }
    }
}

/// Runs the trigger query of `rule` over `world` and returns its events in
/// marker order. The caller decides which of them may fire.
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
    let existence = result
        .map_err(|refusal| Failure::new(refusal, &counts))?
        .existence;
    let events = candidates.events.take();
    let events = events.into_iter().map(|(marker, (owner, mut value))| {
        value.label = crate::outbox::native::disclosure(&value, labels)
            .and_then(|label| labels.join_ids(&existence, &label).ok())
            .ok_or(Failure::Refused(Refusal::Refused))?;
        Ok(Event {
            marker,
            owner,
            value,
        })
    });
    events.collect()
}
