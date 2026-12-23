//! Runs the trigger query of a rule that fires as its writer.
use super::Candidates;
use crate::{
    Datum, Refusal, World,
    availability::Reason,
    cfc::Session,
    eval::{EvalCounters, Evaluator},
};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::{RuleId, UnavailableReason},
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::schema::outcome::Limit;
use commonfabric_core_verify::VerifiedPlan;

/// An event that a trigger query sends under a key that has no marker.
pub struct Event {
    pub marker: Id,
    /// The row that the call site belongs to, where it is inside a `map`.
    pub owner: Option<Id>,
    /// The time before which the event is not sent, where the call states one.
    pub at: Option<i64>,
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
    /// An input is pending or syncing, or it is a wish without a match. The
    /// rule waits for it.
    Waiting,
    /// The offer that a wish matched has no value, or one of another type.
    Offer,
    /// An input has no value for another reason (VIEW-79).
    Input(UnavailableReason),
    Refused(Refusal),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bound(limit, value) => {
                write!(f, "it passed the {} bound of {value}", limit.name())
            }
            Self::Clearance => f.write_str("it read something that the writer may not read"),
            Self::Waiting => f.write_str("it waits for an input"),
            Self::Offer => f.write_str("the offer that a wish matched has no value of its type"),
            // The message of a failed computation can be private.
            Self::Input(reason) => f.write_str(match reason {
                UnavailableReason::Error => "it read an input whose computation failed",
                UnavailableReason::Obsolete => "it read an input whose source was retired",
                _ => "it read an input that was refused",
            }),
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
        } else if counts.waiting {
            Self::Waiting
        } else if let Some(input) = &counts.unavailable {
            match input.reason {
                Reason::Pending | Reason::Syncing => Self::Waiting,
                Reason::Refused => Self::Input(UnavailableReason::Refused),
                Reason::Error { .. } => Self::Input(UnavailableReason::Error),
                Reason::Obsolete { .. } => Self::Input(UnavailableReason::Obsolete),
            }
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
    let (random, instances) = Default::default();
    let evaluator = Evaluator::new(plan, world, session, identity, &random, &instances);
    let result = evaluator.query(
        definition.query,
        &[],
        labels,
        definition.budget.fuel,
        &mut counts,
    );
    let result = result.map_err(|refusal| {
        let failure = Failure::new(refusal, &counts);
        // The evaluator gives every wish without a value the same reason.
        match (failure, counts.refused_wish) {
            (Failure::Input(_), Some(wish))
                if evaluator.wish(wish, labels) == Err(crate::wish::Unavailable::Shape) =>
            {
                Failure::Offer
            }
            _ => failure,
        }
    });
    world.issues = None;
    let existence = result?.existence;
    let events = candidates.events.take();
    let events = events.into_iter().map(|(marker, candidate)| {
        let mut value = candidate.event;
        value.label = crate::outbox::native::disclosure(&value, labels)
            .and_then(|label| labels.join_ids(&existence, &label).ok())
            .ok_or(Failure::Refused(Refusal::Refused))?;
        Ok(Event {
            marker,
            owner: candidate.owner,
            at: candidate.at,
            value,
        })
    });
    events.collect()
}
