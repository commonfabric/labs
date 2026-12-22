//! Compares the runs of one case.

use commonfabric_core_ir::plan::Operation;
use commonfabric_core_testgen::{
    case::Case,
    coverage::variant,
    schema::FILTERED,
    state::{Exchange, State},
};

use super::{Observation, Trace, executor, reference};

/// A difference between the interpreters that has a fixed case in
/// `known.rs` and awaits a decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Known {
    /// A query is charged different fuel by its two evaluators. Neither the
    /// charge nor a fault it causes is compared, between the interpreters or
    /// between the executor's two runs.
    QueryFuel,
    /// A copied blob is charged for its fields by the executor only.
    BlobFuel,
    /// A scan that is refused was charged for the refused row by the
    /// executor only.
    ScanFuel,
    /// The executor pays for storing the event's own bytes outside the budget,
    /// so it can use more fuel than the budget holds.
    EventBytes,
    /// A thrown message keeps its authorship in the executor's fault label.
    FaultAuthorship,
    /// The executor charges a text write for the instructions it searches for
    /// the source of the text.
    WriteFuel,
    /// Labels are checked in a different order, so a refusal can carry a
    /// different one.
    RefusalLabel,
    /// The executor checks the join of the labels that a seek read. The join
    /// drops the evidence that released one of them, so it refuses a read that
    /// the reference allows.
    ReleasedJoin,
    /// An existence test carries the row's own existence label in the executor
    /// and only the relation's bound in the reference. Exchange rules can make
    /// their join differ from the bound.
    ExistenceLabel,
    /// The distance of vectors that have none is undefined, though its type is
    /// a number. Library operations of the two interpreters differ on it.
    MissingDistance,
    /// The executor refuses to filter a row that the same run gave a present
    /// optional value.
    CreatedOptional,
}

/// One finding of a case.
#[derive(Clone, Debug)]
pub struct Finding {
    pub check: Check,
    pub known: Option<Known>,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Check {
    /// The reference's two runs, as the viewer observes them.
    ReferencePair,
    /// The executor's two runs, as the viewer observes them.
    ExecutorPair,
    /// The reference and the executor on one state.
    Interpreters,
    /// A run ended in a way that no verified plan allows.
    Harness,
}

/// More fuel than any generated handler uses.
const AMPLE_FUEL: u64 = 10_000_000;

/// Runs a case's two states on both interpreters and compares every pair.
/// Returns the reference's observations too, which show what the case tests.
pub fn check(case: &mut Case) -> (Vec<Finding>, Vec<Observation>) {
    let mut findings = vec![];
    let mut runs = vec![];
    let states = [case.pair.left.clone(), case.pair.right.clone()];
    for state in &states {
        match both(case, state) {
            (Ok(reference), Ok(executor)) => runs.push((reference, executor)),
            failed => findings.push(Finding {
                check: Check::Harness,
                known: None,
                detail: format!("refused {:?} {:?}", failed.0.err(), failed.1.err()),
            }),
        }
    }
    for (reference, executor) in &runs {
        let seen = [
            (Check::ReferencePair, &reference.1),
            (Check::ExecutorPair, &executor.1),
        ];
        for (check, seen) in seen {
            if seen.partial {
                findings.push(Finding {
                    check,
                    known: None,
                    detail: format!("the viewer reads part of a batch: {seen:#?}"),
                });
            }
        }
    }
    if let [left, right] = &runs[..] {
        let pairs = [
            (Check::ReferencePair, &left.0.1, &right.0.1),
            (Check::ExecutorPair, &left.1.1, &right.1.1),
        ];
        for (check, left, right) in pairs {
            if left != right {
                let known = (check == Check::ExecutorPair
                    && queries(case)
                    && (only_fuel_differs(left, right) || left.exhausted() || right.exhausted()))
                .then_some(Known::QueryFuel);
                findings.push(Finding {
                    check,
                    known,
                    detail: format!("left {left:#?}\nright {right:#?}"),
                });
            }
        }
    }
    for (((reference, _), (executor, _)), state) in runs.iter().zip(&states) {
        for (name, trace) in [("reference", reference), ("executor", executor)] {
            if let Err((fault, _)) = &trace.result
                && [
                    "InvalidPlan",
                    "UnknownLibraryOperation",
                    "PolicyUnavailable",
                ]
                .contains(&fault.as_str())
            {
                findings.push(Finding {
                    check: Check::Harness,
                    known: None,
                    detail: format!("the {name} ended with {fault}"),
                });
            }
        }
        if reference != executor {
            let known = attribute(case, state, reference, executor);
            findings.push(Finding {
                check: Check::Interpreters,
                known,
                detail: format!("reference {reference:#?}\nexecutor {executor:#?}"),
            });
        }
    }
    let observed = runs.into_iter().map(|((_, seen), _)| seen).collect();
    (findings, observed)
}

type Ran = Result<(Trace, Observation), String>;

/// Runs one state on the reference and on the executor.
fn both(case: &mut Case, state: &State) -> (Ran, Ran) {
    let catalog = &mut case.pair.catalog;
    (
        reference::run(&case.schema, catalog, state, case.budget),
        executor::run(&case.schema, catalog, state, case.budget),
    )
}

/// Attributes a difference between the interpreters to a known one.
///
/// Two of the known differences can change anything later in the run. For
/// those, the case runs again without the cause. A difference that remains
/// must be a known one too, or it is new.
fn attribute(case: &mut Case, state: &State, reference: &Trace, executor: &Trace) -> Option<Known> {
    if reference.exhausted() || executor.exhausted() {
        // A different charge moves the point at which a small budget ends.
        let outside = executor.fuel.0 > case.budget;
        let budget = std::mem::replace(&mut case.budget, AMPLE_FUEL);
        let again = both(case, state);
        case.budget = budget;
        let (Ok((reference, _)), Ok((executor, _))) = again else {
            return None;
        };
        if reference == executor {
            return outside.then_some(Known::EventBytes);
        }
        if reference.exhausted() || executor.exhausted() {
            return None;
        }
        return attribute(case, state, &reference, &executor);
    }
    if let Some(known) = known(case, reference, executor) {
        return Some(known);
    }
    let tests_existence = case
        .schema
        .uses(|instruction| matches!(instruction.operation, Operation::RowExists { .. }));
    if case.exchange == Exchange::None || !tests_existence {
        return None;
    }
    // Where each row carries its relation's bound, both interpreters read the
    // same label for an existence test.
    let mut bounded = state.clone();
    let bounds = &case.pair.catalog.bounds;
    for ((relation, _), row) in &mut bounded.rows {
        row.existence = bounds[relation];
    }
    for ((relation, _), label) in &mut bounded.tombstones {
        *label = bounds[relation];
    }
    let (Ok((reference, _)), Ok((executor, _))) = both(case, &bounded) else {
        return None;
    };
    (reference == executor || known(case, &reference, &executor).is_some())
        .then_some(Known::ExistenceLabel)
}

fn only_fuel_differs(left: &Observation, right: &Observation) -> bool {
    left.delivered == right.delivered && left.changes == right.changes
}

fn queries(case: &Case) -> bool {
    case.schema
        .uses(|instruction| matches!(instruction.operation, Operation::Query { .. }))
}

/// Recognizes a known difference by the operations and the two records.
fn known(case: &Case, reference: &Trace, executor: &Trace) -> Option<Known> {
    let uses = |names: &[&str]| {
        case.schema
            .uses(|instruction| names.contains(&variant(&instruction.operation).as_str()))
    };
    let queries = queries(case);
    let filters = case.schema.uses(|instruction| {
        matches!(&instruction.operation, Operation::Query { query, .. } if *query == FILTERED)
    });
    let blob = case.schema.types.blob;
    let blobs = case.schema.uses(|instruction| {
        matches!(instruction.operation, Operation::Copy { .. }) && instruction.result == Some(blob)
    });
    let fault = |trace: &Trace| trace.result.as_ref().err().map(|(fault, _)| fault.clone());
    let (left, right) = (fault(reference), fault(executor));
    let is = |fault: &Option<String>, name: &str| fault.as_deref() == Some(name);
    let refused = is(&right, "ReadRefused");
    let fuel = || {
        if queries {
            Some(Known::QueryFuel)
        } else if executor.fuel.0 < reference.fuel.0 {
            None
        } else if blobs {
            Some(Known::BlobFuel)
        } else if refused && uses(&["RowScan"]) {
            Some(Known::ScanFuel)
        } else {
            uses(&["RowCreate", "RowSet", "FieldSet"]).then_some(Known::WriteFuel)
        }
    };
    let exchange = case.exchange != Exchange::None;
    if exchange && refused && uses(&["RowSeek"]) {
        return Some(Known::ReleasedJoin);
    }
    // The executor stops at the library operation. The reference goes on, and
    // can end with the same fault later.
    let stopped = reference.result != executor.result || executor.fuel.0 < reference.fuel.0;
    if is(&right, "InvalidValue") && stopped && uses(&["Distance"]) && uses(&["Library"]) {
        return Some(Known::MissingDistance);
    }
    if left != right {
        return (refused && filters && uses(&["RowCreate", "RowSet", "FieldSet"]))
            .then_some(Known::CreatedOptional);
    }
    if let (Err((fault, a)), Err((_, b))) = (&reference.result, &executor.result)
        && a != b
    {
        let label = |id| {
            let dictionary = &case.pair.catalog.dictionary;
            dictionary.resolve(id).expect("a label of the run")
        };
        return if refused {
            (uses(&["RowSeek", "RowProbe"]) || exchange && queries).then_some(Known::RefusalLabel)
        } else {
            (fault.starts_with("FailedAssertion") && label(a).confidentiality_equivalent(label(b)))
                .then_some(Known::FaultAuthorship)
        };
    }
    let same = reference.result == executor.result
        && reference.changes == executor.changes
        && reference.fuel.1 == executor.fuel.1;
    if same { fuel() } else { None }
}
