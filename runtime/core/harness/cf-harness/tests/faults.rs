//! Tests that need a harness with a defect or a fault built in (T-HTEST-1,
//! T-HTEST-2, T-HTEST-8). They run in a build with the feature `faults`:
//!
//! ```sh
//! cargo test --locked -p harness-binary --features faults --test faults
//! ```

#![cfg(all(feature = "faults", not(target_arch = "wasm32")))]

use std::time::Duration;

use harness_kit::{
    binary::Binary,
    cli::sweep_all,
    run::{Options, Places, Verdict, run, run_world_with},
    scenario::{Loaded, Tier, load_all, parse, scenarios_directory},
    sweep::sweep_loaded,
};
use serde_json::{Value, json};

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
            "direct-command-from-a-surface-the-configuration-does-not-name-is-context",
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
fn t_htest_8_each_scenario_of_the_first_tier_is_the_same_after_an_interruption() {
    let all = load_all(&scenarios_directory()).unwrap();
    let first: Vec<&Loaded> = all
        .iter()
        .filter(|loaded| loaded.scenario.tier == Tier::First)
        .collect();
    let summary = sweep_all(&first, &binary(&[]));
    assert_eq!(summary.failed, Vec::new());
    assert!(!summary.passed.is_empty());
    for (name, why) in summary.unsupported {
        assert!(why.starts_with("the built-in provider `"), "{name}: {why}");
    }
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

/// How many steps the scenario of the clock has.
const STEPS: usize = 20;

/// A scenario of [`STEPS`] steps, each but the last with one call of an
/// endpoint.
fn steps() -> Loaded {
    let label = json!({ "confidentiality": [], "integrity": [] });
    let mut script: Vec<Value> = (1..STEPS)
        .map(|_| {
            json!({ "respond": { "message": {
                "calls": [{ "tool": "list_flavors", "input": {} }] } } })
        })
        .collect();
    script.push(json!({ "respond": { "message": { "text": "Done." } } }));
    let document = json!({
        "title": "A run of many steps",
        "tier": 1,
        "today": { "kept": false, "changed_by": ["HTEST-1"], "does": "Nothing: it measures." },
        "checks": { "requirements": ["HTEST-1"] },
        "profile": { "base": "base", "merge": { "providers": [{
            "name": "bakery",
            "source": { "tool_endpoint": { "connect": { "loopback": "127.0.0.1:0" },
                                           "secret": { "value": "placed-by-the-kit" } } },
            "trust": "mediator", "required": true, "tools": ["list_flavors"] }] } },
        "fixtures": { "endpoints": [{ "name": "bakery", "secret": "the-kits-endpoint-secret",
            "tools": [{ "name": "list_flavors", "title": "list_flavors",
                "description": "The kit's tool.", "input_schema": { "type": "object" },
                "effect": "read", "concurrent": false, "runs_in": "service", "label": label }],
            "calls": [{ "tool": "list_flavors", "outcome": { "disposition": { "state": "ok" },
                "view": { "text": [{ "text": "rye" }] }, "label": label } }] }] },
        "gateway": { "format": "responses", "steps": script },
        "actions": [{ "turn": { "parts": [{ "role": "context", "text": "Go on." }] } }],
        "expect": [{ "requests": { "count": STEPS } }, { "run": { "state": "completed" } }],
    });
    parse("a-clock", &document.to_string(), &scenarios_directory()).unwrap()
}

#[test]
fn t_htest_1_harness_time_leaves_out_what_the_harness_waits_on_and_holds_its_own_delay() {
    // Other work on the machine only adds to a time, so each figure is the
    // least of several runs.
    const RUNS: usize = 7;
    const DELAY: Duration = Duration::from_millis(25);
    let loaded = steps();
    let measure = |faults: &[&str], delay: Duration| -> Duration {
        (0..RUNS)
            .map(|_| {
                let options = Options {
                    delay,
                    ..Options::default()
                };
                let places = Places::new().unwrap();
                let ran = run_world_with(&loaded.scenario, &binary(faults), &places, None, options)
                    .unwrap();
                assert_eq!(ran.failures, Vec::<String>::new());
                ran.time.harness
            })
            .min()
            .unwrap()
    };

    let plain = measure(&[], Duration::ZERO);
    let delayed = measure(&[], DELAY);
    let slowed = measure(&["step-slowed"], Duration::ZERO);

    // Every step waits twice, on the gateway and on the endpoint.
    let waited = DELAY * (2 * STEPS as u32 - 1);
    let spread = delayed.abs_diff(plain);
    assert!(
        spread < waited / 10,
        "{plain:?} with no delay, and {delayed:?} where the services took {waited:?} longer"
    );
    let added = Duration::from_millis(5) * STEPS as u32;
    assert!(
        slowed > plain + added * 8 / 10,
        "{plain:?}, and {slowed:?} for a harness that takes {added:?} longer"
    );
}
