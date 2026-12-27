//! Plans with one mutation each against the runtime's verifier.

use std::{collections::BTreeSet, panic::resume_unwind, thread};

use commonfabric_core_testgen::{
    choices::Choices,
    coverage::variant,
    handlers::Shape,
    mutations::{Mutant, base, mutations, reasons},
};

/// Enough plans that each kind of mutation finds a place in one of them.
const SEEDS: std::ops::Range<u64> = 0..64;

#[derive(Default)]
struct Report {
    /// The mutations that found a place in a plan.
    applied: BTreeSet<&'static str>,
    /// The names of the rejections they expect.
    reasons: BTreeSet<String>,
    failures: Vec<String>,
}

/// Applies every mutation to the plan of a seed.
fn mutate(seed: u64) -> Report {
    let schema = base(&mut Choices::seeded(seed), Shape::default());
    if let Err(rejection) = schema.verify() {
        panic!("seed {seed}, before any mutation: {rejection:?}");
    }
    let mut report = Report::default();
    for (name, change) in mutations() {
        let mut mutant = Mutant::new(&schema, Choices::seeded(seed));
        let Some(expected) = change(&mut mutant) else {
            continue;
        };
        let result = mutant.verify();
        if result != Err(expected) {
            report.failures.push(format!(
                "seed {seed}, {name}: expected {expected:?}, found {result:?}"
            ));
        }
        report.applied.insert(name);
        report.reasons.insert(variant(&expected));
    }
    report
}

#[test]
fn t_verify_2_every_reason_has_a_mutation_the_verifier_rejects_for_it() {
    let mut all = Report::default();
    thread::scope(|scope| {
        let threads: Vec<_> = SEEDS
            .map(|seed| scope.spawn(move || mutate(seed)))
            .collect();
        for thread in threads {
            let report = thread.join().unwrap_or_else(|panic| resume_unwind(panic));
            all.applied.extend(report.applied);
            all.reasons.extend(report.reasons);
            all.failures.extend(report.failures);
        }
    });
    assert!(all.failures.is_empty(), "{}", all.failures.join("\n"));
    let listed: BTreeSet<_> = mutations().map(|(name, _)| *name).collect();
    assert_eq!(all.applied, listed);
    assert_eq!(all.reasons, reasons());
}
