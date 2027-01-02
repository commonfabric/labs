//! Runs the trigger query of a `once` or `agent` call.
use super::{Candidates, RowSteps, Turn};
use crate::{
    Datum, Refusal, World,
    availability::Reason,
    cfc::Session,
    eval::{EvalCounters, Evaluator, types},
};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::{RuleId, UnavailableReason},
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::schema::outcome::Limit;
use commonfabric_core_verify::VerifiedPlan;
use std::collections::{BTreeMap, BTreeSet};

/// The common rows of a list stop once they used the fuel of this many rows, and
/// so do the others. The space does nothing else during one evaluation.
const CIRCLE: u64 = 4;

/// An event that a trigger query sends under a key that has no marker.
pub struct Event {
    pub marker: Id,
    /// The row that the call site belongs to, where it is inside a `map`.
    pub owner: Option<Id>,
    /// The argument. Its label covers everything that decided the event
    /// (VIEW-68).
    pub value: Datum,
}

/// What a trigger query gave.
pub struct Sent {
    /// The events in marker order.
    pub events: Vec<Event>,
    /// The rows of the list that gave no events, each with the reason, in the
    /// order of their identifiers. The other rows do not depend on them
    /// (VIEW-110).
    pub failed: Vec<(Id, Failure)>,
    /// How many rows of the list were evaluated.
    pub taken: usize,
    /// The rows whose response dependencies this turn replaces.
    pub evaluated: BTreeSet<Id>,
    /// The responses read once before any row. Every evaluated row depends on them.
    pub shared_responses: BTreeSet<Id>,
    /// The rows of the list that a later evaluation has to take.
    pub left: Turn,
    /// The responses that rows of the list looked up, whether or not they are
    /// stored, with the rows that did so.
    pub responses: BTreeMap<Id, BTreeSet<Id>>,
}

impl Sent {
    /// Adds what the next turn over the same rows gave.
    pub fn append(&mut self, mut next: Self) {
        self.events.append(&mut next.events);
        self.failed.append(&mut next.failed);
        self.taken += next.taken;
        self.evaluated.append(&mut next.evaluated);
        self.shared_responses.append(&mut next.shared_responses);
        self.left = next.left;
        for (response, mut rows) in next.responses {
            self.responses
                .entry(response)
                .or_default()
                .append(&mut rows);
        }
        self.sort();
    }

    fn sort(&mut self) {
        self.events.sort_by_key(|event| event.marker);
        self.failed.sort_by_key(|(row, _)| *row);
    }
}

/// Why a trigger query, or one row of its list, gave no events.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    /// The query passed this bound.
    Bound(Limit, u64),
    /// The query read something that the principal it runs as may not read.
    Clearance,
    /// An input is pending or syncing, or it is a wish without a match. The
    /// rule waits for it.
    Waiting,
    /// The offer that a wish matched has no value, or one of another type.
    Offer,
    /// An input has no value for another reason (VIEW-79).
    Input(UnavailableReason),
    Refused(&'static str),
    Fault(crate::Internal),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bound(limit, value) => {
                write!(f, "it passed the {} bound of {value}", limit.name())
            }
            Self::Clearance => f.write_str("it read something that its principal may not read"),
            Self::Waiting => f.write_str("it waits for an input"),
            Self::Offer => f.write_str("the offer that a wish matched has no value of its type"),
            // The message of a failed computation can be private.
            Self::Input(reason) => f.write_str(match reason {
                UnavailableReason::Error => "it read an input whose computation failed",
                UnavailableReason::Obsolete => "it read an input whose source was retired",
                _ => "it read an input that was refused",
            }),
            Self::Refused(message) => f.write_str(message),
            Self::Fault(_) => f.write_str("the server could not run the query"),
        }
    }
}

impl Failure {
    fn refused(refusal: Refusal) -> Self {
        Self::Refused(match refusal {
            // `Clearance` covers a value that the principal may not read.
            Refusal::Unavailable | Refusal::Handler => "it could not compute a value that it needs",
            Refusal::Fault(cause) => {
                eprintln!("Cannot run the trigger query: {cause:?}");
                return Self::Fault(cause);
            }
            Refusal::Evidence => "an input lacks the required evidence",
            Refusal::Unsupported => "the query needs an unsupported operation",
            #[cfg(not(target_arch = "wasm32"))]
            Refusal::Observed(_) => "the query was refused",
            Refusal::Denied(_) => "a label does not allow the query",
            Refusal::InvalidInput => "its input does not have the declared type",
            Refusal::Limit => "it reached a limit",
            Refusal::Missing => "it read something that does not exist",
        })
    }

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
            Self::refused(refusal)
        }
    }
}

/// Runs the trigger query of `rule` over `world` and returns its events. The
/// caller decides which of them may fire. An error is a failure of the whole
/// query. A query that takes the rows of its list one at a time takes only those
/// of `turn`, and any other query everything (see `RowSteps`).
pub fn trigger(
    plan: &VerifiedPlan<'_>,
    world: &mut World,
    session: &Session,
    identity: &SpaceIdentity,
    rule: RuleId,
    turn: Turn,
    labels: &mut LabelDictionary,
) -> Result<Sent, Failure> {
    let definition = &plan.rules[&rule];
    let candidates = Candidates::new(rule);
    world.issues = Some(candidates.clone());
    let mut counts = EvalCounters::default();
    let (random, instances) = Default::default();
    let evaluator = Evaluator::new(plan, world, session, identity, &random, &instances);
    let failure = |refusal, counts: &EvalCounters, labels: &mut LabelDictionary| {
        let failure = Failure::new(refusal, counts);
        // The evaluator gives every wish without a value the same reason.
        match (failure, counts.refused_wish) {
            (Failure::Input(_), Some(wish))
                if evaluator.wish(wish, labels) == Err(crate::wish::Unavailable::Shape) =>
            {
                Failure::Offer
            }
            _ => failure,
        }
    };
    let (query, fuel) = (definition.query, definition.budget.fuel);
    let argument = plan.handlers[&definition.handler].argument_row_type;
    let mut sent = Sent {
        events: Vec::new(),
        failed: Vec::new(),
        taken: 0,
        evaluated: BTreeSet::new(),
        shared_responses: BTreeSet::new(),
        left: Turn {
            rows: Some(Default::default()),
            after: turn.after,
        },
        responses: BTreeMap::new(),
    };
    // Moves the events found so far to `sent`, under the label of what was read
    // to find them.
    let take = |sent: &mut Sent, read: &TimedLabel, labels: &mut LabelDictionary| {
        let events = candidates.events.take().into_iter();
        let events = events.map(|(marker, (owner, mut value))| {
            types::event(plan, argument, &mut value, labels).map_err(Failure::refused)?;
            value.label = crate::outbox::native::disclosure(&value, labels)
                .and_then(|label| labels.join_ids(read, &label).ok())
                .ok_or(Failure::refused(Refusal::Unavailable))?;
            Ok(Event {
                marker,
                owner,
                value,
            })
        });
        let events = events.collect::<Result<Vec<_>, _>>()?;
        sent.events.extend(events);
        Ok(())
    };
    let result = if let Some(steps) = RowSteps::new(plan, rule) {
        let done = |row, read: Result<_, (_, &_)>, labels: &mut _| {
            sent.taken += 1;
            sent.evaluated.insert(row);
            for response in candidates.responses.take() {
                sent.responses.entry(response).or_default().insert(row);
            }
            let result = match read {
                Ok(label) => take(&mut sent, &label, labels),
                Err((refusal, counts)) => Err(failure(refusal, counts, labels)),
            };
            if let Err(failure) = result {
                candidates.events.take();
                sent.failed.push((row, failure));
            }
        };
        let fuel = (fuel, fuel.saturating_mul(CIRCLE));
        evaluator
            .each_row((query, &steps), turn, labels, fuel, &mut counts, done)
            .map_err(|refusal| failure(refusal, &counts, labels))
            .map(|(left, shared)| {
                sent.left = left;
                sent.shared_responses = shared;
            })
    } else {
        evaluator
            .query(query, &[], labels, fuel, &mut counts)
            .map_err(|refusal| failure(refusal, &counts, labels))
            .and_then(|output| take(&mut sent, &output.existence, labels))
    };
    world.issues = None;
    result?;
    sent.sort();
    Ok(sent)
}
