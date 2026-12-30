//! T-HTEST-1, against a harness that can be slowed on purpose. It has a file
//! of its own, since Cargo runs one file at a time and another test beside it
//! would be in its figures. It needs the feature `faults`:
//!
//! ```sh
//! cargo test --locked --workspace --features harness-binary/faults --test clock
//! ```

#![cfg(all(feature = "faults", not(target_arch = "wasm32")))]

use std::time::Duration;

use harness_kit::{
    binary::Binary,
    run::{Options, Places, run_world_with},
    scenario::{Loaded, parse, scenarios_directory},
};
use serde_json::{Value, json};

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
            "source": { "tool_endpoint": { "recipient":"deployment", "connect": { "loopback": "127.0.0.1:0" },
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
    // least of its runs. The three take turns, so that a busy minute is in
    // the runs of each.
    const ROUNDS: usize = 15;
    const DELAY: Duration = Duration::from_millis(25);
    let loaded = steps();
    let measure = |faults: &[&str], delay: Duration| -> Duration {
        let options = Options {
            delay,
            ..Options::default()
        };
        let binary = Binary {
            path: env!("CARGO_BIN_EXE_cf-harness").into(),
            faults: faults.iter().map(|fault| (*fault).to_owned()).collect(),
        };
        let places = Places::new().unwrap();
        let ran = run_world_with(&loaded.scenario, &binary, &places, None, options).unwrap();
        assert_eq!(ran.failures, Vec::<String>::new());
        ran.time.harness
    };
    let [mut plain, mut delayed, mut slowed] = [Duration::MAX; 3];
    for _ in 0..ROUNDS {
        plain = plain.min(measure(&[], Duration::ZERO));
        delayed = delayed.min(measure(&[], DELAY));
        slowed = slowed.min(measure(&["step-slowed"], Duration::ZERO));
    }
    eprintln!("plain {plain:?}, delayed {delayed:?}, slowed {slowed:?}");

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
