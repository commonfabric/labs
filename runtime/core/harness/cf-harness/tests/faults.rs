//! Tests that need a harness with a defect or a fault built in (T-HTEST-2,
//! T-HTEST-8). They run in a build with the feature `faults`:
//!
//! ```sh
//! cargo test --locked --workspace --features harness-binary/faults --test faults
//! ```

#![cfg(all(feature = "faults", not(target_arch = "wasm32")))]

use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use harness_kit::{
    binary::Binary,
    cli::{Summary, sweep_all},
    run::{Verdict, run},
    scenario::{Loaded, Tier, load_all, scenarios_directory},
    sweep::{Pace, sweep_at, sweep_loaded},
};

fn binary(faults: &[&str]) -> Binary {
    Binary {
        path: env!("CARGO_BIN_EXE_cf-harness").into(),
        faults: faults.iter().map(|fault| (*fault).to_owned()).collect(),
    }
}

fn named(name: &str) -> Loaded {
    load_all(&scenarios_directory())
        .unwrap()
        .into_iter()
        .find(|loaded| loaded.scenario.name == name)
        .unwrap_or_else(|| panic!("no scenario is named `{name}`"))
}

#[test]
fn t_htest_2_a_scenario_fails_for_each_defect_and_passes_without_it() {
    for (fault, scenario) in [
        (
            "label-check-skipped",
            "result-above-the-ceiling-is-withheld-the-same-in-two-worlds",
        ),
        (
            "withheld-value-shown",
            "result-above-the-ceiling-is-withheld-the-same-in-two-worlds",
        ),
        (
            "handle-minted-from-text",
            "address-in-a-results-text-mints-no-handle",
        ),
        (
            "event-sent-twice",
            "turn-ends-when-a-response-holds-no-tool-call",
        ),
        (
            "event-lost-on-reconnect",
            "run-in-flight-at-a-kill-is-resumed",
        ),
        (
            "process-left",
            "canceling-a-model-request-leaves-no-process",
        ),
        (
            "evidence-from-anyone",
            "direct-command-whose-evidence-names-no-capture-changes-nothing-at-an-endpoint",
        ),
    ] {
        let loaded = named(scenario);
        assert_eq!(run(&loaded, &binary(&[])), Verdict::Passed, "{scenario}");
        let verdict = run(&loaded, &binary(&[fault]));
        assert!(
            matches!(verdict, Verdict::Failed(_)),
            "with the defect `{fault}`, `{scenario}` gives {verdict:?}"
        );
    }
}

#[test]
fn run_3_a_turn_started_on_the_end_of_the_run_before_it_is_not_refused() {
    // The kit starts the next turn as soon as it is sent the run's end,
    // while the harness still holds the run.
    for scenario in [
        "later-turn-holds-a-cancelled-runs-prompt",
        "message-a-canceled-run-never-sent-is-context-of-the-next-turn",
    ] {
        assert_eq!(
            run(&named(scenario), &binary(&["run-let-go-late"])),
            Verdict::Passed,
            "{scenario}"
        );
    }
}

#[test]
fn t_htest_8_each_scenario_of_the_first_tier_is_the_same_after_an_interruption() {
    let all = load_all(&scenarios_directory()).unwrap();
    let first: Vec<&Loaded> = all
        .iter()
        .filter(|loaded| loaded.scenario.tier == Tier::First)
        .collect();
    // A sweep runs a scenario once for each event it stores, and spends its
    // time in the syncs of many processes, so several go on at a time.
    const LANES: usize = 8;
    let next = AtomicUsize::new(0);
    let summaries: Vec<Summary> = std::thread::scope(|scope| {
        let lanes: Vec<_> = (0..LANES)
            .map(|_| {
                scope.spawn(|| {
                    let mut summary = Summary::default();
                    while let Some(loaded) = first.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let one = sweep_all(&[*loaded], &binary(&[]));
                        summary.passed.extend(one.passed);
                        summary.failed.extend(one.failed);
                        summary.unsupported.extend(one.unsupported);
                    }
                    summary
                })
            })
            .collect();
        lanes.into_iter().map(|lane| lane.join().unwrap()).collect()
    });
    let passed = summaries
        .iter()
        .map(|summary| summary.passed.len())
        .sum::<usize>();
    let failed: Vec<_> = summaries
        .iter()
        .flat_map(|summary| &summary.failed)
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(passed > 0);
    for (name, why) in summaries.iter().flat_map(|summary| &summary.unsupported) {
        assert!(why.starts_with("the built-in provider `"), "{name}: {why}");
    }
    eprintln!("swept {passed} scenarios");
}

#[test]
fn t_htest_8_an_interrupted_run_is_the_same_whether_the_kit_or_the_harness_is_slower() {
    // After a restart the harness sends its request again while the kit goes
    // on with the scenario. In the first pace the kit is late, in the second
    // the replies are.
    let time = Duration::from_millis(150);
    let late = Pace {
        pause: time,
        ..Pace::default()
    };
    let slow = Pace {
        delay: time,
        ..Pace::default()
    };
    std::thread::scope(|scope| {
        for scenario in [
            "message-a-canceled-run-never-sent-is-context-of-the-next-turn",
            "message-reaches-the-model-with-its-next-request",
            "canceling-a-run-cancels-its-pending-call",
        ] {
            for pace in [late, slow] {
                scope.spawn(move || {
                    let swept = sweep_at(&named(scenario), &binary(&[]), pace).unwrap();
                    assert!(
                        swept.failures.is_empty(),
                        "{scenario} at {pace:?}: {:#?}",
                        swept.failures
                    );
                });
            }
        }
    });
}

#[test]
fn t_htest_8_a_harness_that_skips_the_sync_before_a_call_fails_the_sweep() {
    let loaded = named("direct-command-with-evidence-authorizes-a-change");
    let swept = sweep_loaded(&loaded, &binary(&["sync-skipped"])).unwrap();
    assert!(
        swept
            .failures
            .iter()
            .any(|failure| failure.contains("AGENT-46")),
        "{:#?}",
        swept.failures
    );
}
