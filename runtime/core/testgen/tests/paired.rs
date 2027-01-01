//! Generated handlers on states that differ only in what a viewer cannot read.
//!
//! Each case runs on the reference interpreter and on the executor. The
//! viewer must observe the same from both states (LABEL-35), and both
//! interpreters must produce the same record (CORE-67).
//!
//! These variables change what the tests run:
//!
//! - `TESTGEN_CASES` is the number of cases, and `TESTGEN_FROM` the first
//!   seed. Use them for a longer run or to repeat one seed.
//! - `TESTGEN_LIMITS` is the number of cases that stop at every fuel limit.
//! - `TESTGEN_KNOWN=fail` also fails on the differences that `known.rs` lists.
//! - `TESTGEN_EXCHANGE=both` generates policies that hold both kinds of
//!   exchange rule. The order of such rules awaits a ruling, so the default
//!   cases have at most one kind.
#![cfg(not(target_arch = "wasm32"))]

mod interpreters;

use std::{
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::atomic::{AtomicU64, Ordering},
};

use commonfabric_core_testgen::{
    builder::OPERATIONS, case::Case, choices::Choices, handlers::Shape, reduce::reduce, render,
    state::Exchange,
};
use interpreters::{
    Outcome,
    compare::{Check, Finding, Known, check},
    executor,
};

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn number(name: &str) -> Option<u64> {
    variable(name).map(|text| text.parse().unwrap_or_else(|_| panic!("{name}={text}")))
}

/// Runs `work` on each number below `count`, on every processor.
fn spread<T: Send>(count: u64, work: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let next = AtomicU64::new(0);
    let processors = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..processors)
            .map(|_| {
                scope.spawn(|| {
                    let mut found = vec![];
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= count {
                            return found;
                        }
                        found.push(work(index));
                    }
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap_or_else(|panic| resume_unwind(panic)))
            .collect()
    })
}

/// Names the case in which an interpreter or a generator panics.
fn named<T>(case: &str, work: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|panic| {
        eprintln!("{case} panicked");
        resume_unwind(panic)
    })
}

/// Whether a finding fails the test.
fn fails(finding: &Finding) -> bool {
    finding.known.is_none() || variable("TESTGEN_KNOWN").as_deref() == Some("fail")
}

/// Reduces a failing case and describes it.
fn describe(mut case: Case, name: &str) -> String {
    let first = |case: &mut Case| -> Option<Finding> { check(case).0.into_iter().find(fails) };
    let kind = |finding: &Finding| -> (Check, Option<Known>) { (finding.check, finding.known) };
    let wanted = kind(&first(&mut case).expect("a failing case"));
    reduce(&mut case, |case| {
        check(case).0.iter().any(|finding| kind(finding) == wanted)
    });
    let finding = check(&mut case).0.into_iter().find(|f| kind(f) == wanted);
    let finding = finding.expect("reduction keeps the failure");
    format!(
        "{name}: {:?} {:?}\n{}\n{}",
        finding.check,
        finding.known,
        finding.detail,
        render::case(&case)
    )
}

fn seeded(seed: u64) -> Case {
    match variable("TESTGEN_EXCHANGE").as_deref() {
        Some("both") => Case::combined(seed),
        Some(other) => panic!("TESTGEN_EXCHANGE={other}"),
        None => Case::seeded(seed),
    }
}

#[test]
fn t_core_4_t_core_5_a_viewer_and_both_interpreters_agree_on_generated_handlers() {
    let from = number("TESTGEN_FROM").unwrap_or(0);
    let count = number("TESTGEN_CASES").unwrap_or(1_500);
    let results = spread(count, |index| {
        let seed = from + index;
        let (findings, observed) = named(&format!("seed {seed}"), || check(&mut seeded(seed)));
        (seed, findings, observed)
    });
    let mut failed = BTreeMap::<Check, Vec<u64>>::new();
    let mut outcomes = BTreeMap::<Outcome, u64>::new();
    let mut batches = 0;
    for (seed, findings, observed) in results {
        if let Some(finding) = findings.iter().find(|finding| fails(finding)) {
            failed.entry(finding.check).or_default().push(seed);
        }
        for run in observed {
            *outcomes.entry(run.outcome).or_default() += 1;
            batches += u64::from(!run.changes.is_empty());
        }
    }
    println!("{count} cases: {outcomes:?}, {batches} readable batches of changes");
    if !failed.is_empty() {
        // Reducing a case takes a second or so. A few show the cause.
        let shown: Vec<_> = failed
            .values()
            .flat_map(|seeds| &seeds[..seeds.len().min(2)])
            .collect();
        let described = spread(shown.len() as u64, |index| {
            let seed = *shown[index as usize];
            describe(seeded(seed), &format!("seed {seed}"))
        });
        panic!("failed seeds {failed:?}\n\n{}", described.join("\n\n"));
    }
    if count >= 1_000 {
        // Cases that all end in refusals would compare nothing.
        for (outcome, share) in [
            (Outcome::Completed, 25),
            (Outcome::Faulted, 15),
            (Outcome::Refused, 15),
        ] {
            let runs = outcomes.get(&outcome).copied().unwrap_or(0);
            assert!(runs * 100 >= 2 * count * share, "{outcome:?}: {runs} runs");
        }
        assert!(batches * 100 >= 2 * count * 4, "{batches} readable batches");
    }
}

/// Runs a case at every fuel limit that one of its runs can reach. Returns the
/// first limit at which the viewer tells the executor's two runs apart.
fn limit_that_tells(case: &mut Case) -> Option<u64> {
    let states = [case.pair.left.clone(), case.pair.right.clone()];
    let mut run = |budget| {
        states.each_ref().map(|state| {
            let run = executor::run(&case.schema, &mut case.pair.catalog, state, budget);
            run.expect("a run that no harness error ends")
        })
    };
    let most = run(case.budget).iter().map(|run| run.0.fuel.0).max();
    (0..=most.unwrap_or(0)).find(|&budget| {
        let [left, right] = run(budget);
        left.1 != right.1
    })
}

/// A limit is public. So where a run reaches it must not depend on what the
/// viewer cannot read, unless the run's failure is hidden too.
#[test]
fn t_core_5_no_fuel_limit_tells_a_viewer_what_it_cannot_read() {
    let from = number("TESTGEN_FROM").unwrap_or(0);
    let count = number("TESTGEN_LIMITS").unwrap_or(300);
    let results = spread(count, |index| {
        let seed = from + index;
        let case = || {
            // Every second handler starts with a query, which the host charges.
            let focus = seed.is_multiple_of(2).then_some("Query");
            let length = (seed % 6) as usize;
            let shape = Shape { length, focus };
            let mut case = Case::new(&mut Choices::seeded(seed), shape, Exchange::None);
            case.budget = case.budget.min(1_000);
            case
        };
        named(&format!("seed {seed}"), || limit_that_tells(&mut case()))?;
        let mut case = case();
        reduce(&mut case, |case| limit_that_tells(case).is_some());
        let limit = limit_that_tells(&mut case);
        Some(format!("seed {seed} {limit:?}\n{}", render::case(&case)))
    });
    let failed: Vec<_> = results.into_iter().flatten().collect();
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

/// A handler generated for one operation runs it on every path that
/// completes, so a completed run shows that the operation was reached.
#[test]
fn t_verify_3_every_generated_operation_completes_on_both_interpreters() {
    const TRIES: u64 = 60;
    let results = spread(OPERATIONS.len() as u64, |index| {
        let (name, _) = OPERATIONS[index as usize];
        let shape = Shape {
            length: 0,
            focus: Some(name),
        };
        let mut completed = 0;
        for seed in 0..TRIES {
            let new = || Case::new(&mut Choices::seeded(seed), shape, Exchange::None);
            let case = format!("{name}, seed {seed}");
            let (findings, observed) = named(&case, || check(&mut new()));
            if findings.iter().any(fails) {
                return Err(describe(new(), &case));
            }
            completed += observed
                .iter()
                .filter(|run| run.outcome == Outcome::Completed)
                .count();
            if seed >= 5 && completed >= 3 {
                return Ok(());
            }
        }
        Err(format!("{name}: {completed} completed runs"))
    });
    let failed: Vec<_> = results.into_iter().filter_map(Result::err).collect();
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}
