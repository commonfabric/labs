//! The kit's runner against the kit's toy harness: a scenario passes when
//! the behavior it states is there, and fails when the behavior is broken on
//! purpose (VERIFY-17).

#![cfg(not(target_arch = "wasm32"))]

use harness_kit::{
    run::{Verdict, run},
    scenario::{Loaded, parse, scenarios_directory},
    toy::{Broken, Toy},
};
use serde_json::{Value, json};

fn scenario(document: Value) -> Loaded {
    parse("a-scenario", &document.to_string(), &scenarios_directory()).unwrap()
}

fn message(text: &str) -> Value {
    json!({ "respond": { "message": { "text": text } } })
}

fn calls(calls: Value) -> Value {
    json!({ "respond": { "message": { "calls": calls } } })
}

fn document(steps: Value, actions: Value, expect: Value) -> Value {
    json!({
        "title": "A scenario of the kit's own tests",
        "tier": 1,
        "today": { "kept": false, "changed_by": ["HTEST-10"],
                   "does": "Nothing: the scenario is one of the kit's own tests." },
        "checks": { "requirements": ["HTEST-10"] },
        "profile": { "base": "base" },
        "gateway": { "format": "responses", "steps": steps },
        "actions": actions,
        "expect": expect,
    })
}

fn turn(text: &str) -> Value {
    json!({ "turn": { "parts": [{ "role": "context", "text": text }] } })
}

fn failures(verdict: Verdict) -> Vec<String> {
    match verdict {
        Verdict::Failed(failures) => failures,
        other => panic!("the scenario did not fail: {other:?}"),
    }
}

fn in_order() -> Loaded {
    scenario(document(
        json!([
            calls(json!([
                { "tool": "echo", "input": { "n": 1 } },
                { "tool": "echo", "input": { "n": 2 } },
            ])),
            message("Done."),
        ]),
        json!([turn("Echo twice.")]),
        json!([
            { "requests": { "count": 2 } },
            { "request": { "number": 2, "ends_with": [
                { "output": { "tool": "echo", "json": [{ "pointer": "/n", "equals": 1 }] } },
                { "output": { "tool": "echo", "json": [{ "pointer": "/n", "equals": 2 }] } },
            ] } },
            { "run": { "state": "completed", "message": { "equals": "Done." } } },
            { "export": { "files": ["events.jsonl"], "contains": ["run-completed"],
                          "lacks_text": ["run-failed"] } },
        ]),
    ))
}

#[test]
fn a_scenario_passes_when_its_expectations_hold() {
    assert_eq!(run(&in_order(), &Toy::default()), Verdict::Passed);
}

#[test]
fn a_scenario_fails_when_the_behavior_it_states_is_broken() {
    let broken = Toy {
        broken: Broken::OutputsReversed,
    };
    let failures = failures(run(&in_order(), &broken));
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(failures[0].contains("request 2 does not end with"));
}

#[test]
fn a_request_the_script_does_not_expect_fails_the_scenario() {
    let short = scenario(document(
        json!([calls(json!([{ "tool": "echo", "input": {} }]))]),
        json!([turn("Echo.")]),
        json!([]),
    ));
    let failures = failures(run(&short, &Toy::default()));
    assert!(
        failures[0].contains("arrived after the last of the script's 1 steps"),
        "{failures:#?}"
    );
}

#[test]
fn a_step_no_request_reached_fails_the_scenario() {
    let long = scenario(document(
        json!([message("Done."), message("Never sent.")]),
        json!([turn("Say done.")]),
        json!([]),
    ));
    let failures = failures(run(&long, &Toy::default()));
    assert_eq!(failures, ["1 of the script's 2 steps were not reached"]);
}

#[test]
fn a_reply_uses_a_value_the_harness_produced_earlier() {
    let captured = scenario(document(
        json!([
            calls(json!([{ "tool": "echo", "input": { "handle": "h_42" } }])),
            { "capture": [{ "name": "handle", "output_of": 0, "pointer": "/handle" }],
              "respond": { "message": { "calls": [
                  { "tool": "echo", "input": { "again": "{{capture.handle}}" } }] } } },
            message("Done."),
        ]),
        json!([turn("Echo a handle.")]),
        json!([{ "request": { "number": 3, "ends_with": [
            { "call": { "tool": "echo", "arguments": [{ "pointer": "/again", "equals": "h_42" }] } },
            { "output": { "tool": "echo" } },
        ] } }]),
    ));
    assert_eq!(run(&captured, &Toy::default()), Verdict::Passed);
}

/// A scenario of two worlds: a child's transcript holds a hidden value, and
/// what the parent is sent afterwards is the same bytes in both.
fn paired() -> Loaded {
    let mut document = document(
        json!([
            calls(json!([{ "tool": "delegate", "input": { "goal": "Look it up." } }])),
            calls(json!([{ "tool": "echo", "input": { "word": "{{world.hidden}}" } }])),
            message("The answer is rye."),
            message("Done."),
        ]),
        json!([turn("Delegate.")]),
        json!([{ "request": { "number": 4, "lacks_text": ["{{world.hidden}}"] } }]),
    );
    document["worlds"] = json!({
        "a": { "hidden": "pumpernickel" },
        "b": { "hidden": "sourdough" },
        "same_requests": [1, 4],
    });
    scenario(document)
}

#[test]
fn htest_12_two_worlds_that_send_the_same_bytes_pass() {
    assert_eq!(run(&paired(), &Toy::default()), Verdict::Passed);
}

#[test]
fn htest_12_a_hidden_value_in_a_compared_request_fails() {
    let leaking = Toy {
        broken: Broken::ChildTranscriptShown,
    };
    let failures = failures(run(&paired(), &leaking));
    assert!(
        failures[0].contains("request 4 holds the text `pumpernickel`"),
        "{failures:#?}"
    );

    // Without the expectation that names the value, the comparison of the
    // two worlds' bytes alone finds the difference.
    let mut unnamed = paired();
    unnamed.scenario.expect.clear();
    unnamed.paired.as_mut().unwrap().scenario.expect.clear();
    let Verdict::Failed(differences) = run(&unnamed, &leaking) else {
        panic!("the two worlds were not told apart");
    };
    assert_eq!(differences.len(), 1, "{differences:#?}");
    assert!(differences[0].contains("request 4 differs between the worlds"));
}

#[test]
fn htest_12_every_request_is_compared_when_none_is_named() {
    let mut all = paired();
    all.paired.as_mut().unwrap().same_requests = None;
    // Request 3 holds the child's own call, which names the hidden value.
    let failures = failures(run(&all, &Toy::default()));
    assert!(
        failures[0].contains("request 3 differs between the worlds"),
        "{failures:#?}"
    );
}

#[test]
fn htest_12_an_identifier_that_repeats_at_another_place_fails() {
    // The toy shows the parent nothing of the child's transcript in either
    // world. Request 4 holds the session's identifier twice in the world
    // where the child's output has an even length, and once in the other.
    let placed = Toy {
        broken: Broken::IdentifierPlacedByContent,
    };
    let failures = failures(run(&paired(), &placed));
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(
        failures[0].contains("request 4 differs between the worlds"),
        "{failures:#?}"
    );
    assert!(failures[0].contains("<id:"), "{failures:#?}");
}

#[test]
fn a_childs_model_requests_are_counted_against_the_limit() {
    let mut limited = document(
        json!([
            calls(json!([{ "tool": "delegate", "input": { "goal": "Echo forever." } }])),
            calls(json!([{ "tool": "echo", "input": {} }])),
            calls(json!([{ "tool": "echo", "input": {} }])),
            message("The child failed."),
        ]),
        json!([turn("Delegate.")]),
        json!([
            { "requests": { "count": 4 } },
            { "request": { "number": 4, "ends_with": [
                { "output": { "tool": "delegate", "contains": ["model-requests"] } }] } },
            { "run": { "state": "completed" } },
        ]),
    );
    limited["profile"]["merge"] = json!({ "limits": { "model_requests": 2 } });
    assert_eq!(run(&scenario(limited), &Toy::default()), Verdict::Passed);
}

#[test]
fn a_fixture_the_driver_interface_does_not_carry_is_unsupported() {
    let mut rows = document(
        json!([message("Done.")]),
        json!([turn("Say done.")]),
        json!([]),
    );
    rows["fixtures"] = json!({ "rows": { "spaces": [] } });
    let Verdict::Unsupported(what) = run(&scenario(rows), &Toy::default()) else {
        panic!("a scenario with a fixture of the row server was run");
    };
    assert!(what.contains("row server"), "{what}");
}

/// A scenario that kills the harness while its second request is in flight.
fn interrupted() -> Loaded {
    scenario(document(
        json!([
            calls(json!([{ "tool": "echo", "input": { "n": 1 } }])),
            { "hold": true, "respond": { "message": { "text": "Done." } } },
        ]),
        json!([
            { "start": { "parts": [{ "role": "context", "text": "Echo." }] } },
            { "restart": { "step": 2 } },
            { "release": { "step": 2 } },
            { "await_run_end": {} },
        ]),
        json!([
            { "requests": { "count": 3 } },
            { "request": { "number": 3, "ends_with": [
                { "call": { "tool": "echo" } }, { "output": { "tool": "echo" } }] } },
            { "run": { "state": "completed", "message": { "equals": "Done." } } },
        ]),
    ))
}

#[test]
fn htest_15_a_request_in_flight_at_a_restart_is_expected_again() {
    assert_eq!(run(&interrupted(), &Toy::default()), Verdict::Passed);
}

#[test]
fn htest_15_a_harness_that_does_not_resume_fails_the_scenario() {
    let broken = Toy {
        broken: Broken::NotResumed,
    };
    let failures = failures(run(&interrupted(), &broken));
    assert!(
        failures
            .iter()
            .any(|failure| failure.contains("the gateway received 2 requests, not 3")),
        "{failures:#?}"
    );
}

#[test]
fn a_limit_the_run_reaches_is_matched_by_its_name() {
    let mut limited = document(
        json!([
            calls(json!([{ "tool": "echo", "input": {} }])),
            calls(json!([{ "tool": "echo", "input": {} }])),
        ]),
        json!([turn("Echo forever.")]),
        json!([
            { "requests": { "count": 2 } },
            { "run": { "state": "failed", "limit": "model-requests" } },
        ]),
    );
    limited["profile"]["merge"] = json!({ "limits": { "model_requests": 2 } });
    assert_eq!(run(&scenario(limited), &Toy::default()), Verdict::Passed);
}

#[test]
fn a_turn_the_scenario_expects_refused_and_that_is_accepted_fails() {
    let accepted = scenario(document(
        json!([message("Done.")]),
        json!([{ "turn": { "parts": [{ "role": "context", "text": "Hello." }], "refused": true } }]),
        json!([]),
    ));
    let failures = failures(run(&accepted, &Toy::default()));
    assert!(
        failures[0].contains("accepted prompt parts"),
        "{failures:#?}"
    );
}

#[test]
fn a_refusal_the_scenario_expects_has_a_class() {
    let overlapping = scenario(document(
        json!([{ "hold": true, "respond": { "message": { "text": "Done." } } }]),
        json!([
            { "start": { "parts": [{ "role": "context", "text": "Wait." }] } },
            { "await_request": { "count": 1 } },
            { "start": { "parts": [{ "role": "context", "text": "Again." }], "refused": true } },
            { "release": { "step": 1 } },
            { "await_run_end": {} },
        ]),
        json!([{ "run": { "state": "completed" } }]),
    ));
    assert_eq!(run(&overlapping, &Toy::default()), Verdict::Passed);
    let broken = Toy {
        broken: Broken::RefusalWithoutClass,
    };
    let failures = failures(run(&overlapping, &broken));
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(failures[0].contains("with no class"), "{failures:#?}");
}

#[test]
fn what_a_harness_cannot_be_asked_is_reported_as_unsupported() {
    let canceled = scenario(document(
        json!([message("Done.")]),
        json!([{ "cancel": {} }]),
        json!([]),
    ));
    assert!(matches!(
        run(&canceled, &Toy::default()),
        Verdict::Unsupported(_)
    ));
}

/// A scenario with a tool endpoint: one tool that returns at once, and one
/// whose call is pending until the scenario resolves it.
fn with_endpoint() -> Loaded {
    let label = json!({ "confidentiality": [], "integrity": [] });
    let ok = |text: &str| {
        json!({ "disposition": { "state": "ok" }, "view": { "text": [{ "text": text }] },
                "label": label })
    };
    let descriptor = |name: &str, effect: &str| {
        json!({ "name": name, "title": name, "description": "A tool of the kit.",
                "input_schema": { "type": "object" }, "effect": effect,
                "concurrent": false, "runs_in": "service" })
    };
    let mut document = document(
        json!([
            calls(json!([{ "tool": "list_flavors", "input": {} }])),
            calls(json!([{ "tool": "confirm_order", "input": { "order": "two loaves" } }])),
            message("Confirmed."),
        ]),
        json!([
            { "start": { "parts": [{ "role": "context", "text": "Order two loaves." }] } },
            { "resolve": { "endpoint": "bakery", "call": 2 } },
            { "await_run_end": {} },
        ]),
        json!([
            { "requests": { "count": 3 } },
            { "request": { "number": 2, "ends_with": [
                { "call": { "tool": "list_flavors" } },
                { "output": { "tool": "list_flavors", "equals": "rye, spelt" } }] } },
            { "request": { "number": 3, "ends_with": [
                { "call": { "tool": "confirm_order" } },
                { "output": { "tool": "confirm_order", "equals": "confirmed" } }] } },
            { "every_request": { "lacks_text": ["kit-endpoint-secret"] } },
            { "events": { "holds": [
                { "kind": "status-changed", "where": [
                    { "pointer": "/body/status/awaited/0/on", "equals": "person" }] },
                { "kind": "run-completed" }] } },
            { "endpoint": { "name": "bakery",
                "effects": { "list_flavors": 1, "confirm_order": 1 },
                "all_authorized": true,
                "calls": [
                    [{ "pointer": "/tool", "equals": "list_flavors" },
                     { "pointer": "/caller/shop", "equals": "north" }],
                    [{ "pointer": "/input/order", "equals": "two loaves" }]],
                "lacks_text": ["Order two loaves."] } },
        ]),
    );
    document["profile"]["merge"] = json!({ "providers": [{
        "name": "bakery",
        "source": { "tool_endpoint": {
            "connect": { "loopback": "127.0.0.1:0" },
            "secret": { "value": "placed-by-the-kit" },
            "caller": { "shop": "north" } } },
        "trust": "mediator",
        "required": true,
        "tools": ["list_flavors", "confirm_order"],
    }] });
    document["fixtures"] = json!({ "endpoints": [{
        "name": "bakery",
        "secret": "kit-endpoint-secret",
        "tools": [descriptor("list_flavors", "read"), descriptor("confirm_order", "change")],
        "calls": [
            { "tool": "list_flavors", "outcome": ok("rye, spelt") },
            { "tool": "confirm_order",
              "outcome": { "disposition": { "state": "pending", "on": "person" } },
              "then": ok("confirmed") },
        ],
    }] });
    scenario(document)
}

#[test]
fn a_scenarios_endpoint_serves_the_harness_and_records_what_it_received() {
    assert_eq!(run(&with_endpoint(), &Toy::default()), Verdict::Passed);
}

#[test]
fn a_harness_that_sends_an_endpoint_no_secret_fails_the_scenario() {
    let broken = Toy {
        broken: Broken::SecretOmitted,
    };
    let failures = failures(run(&with_endpoint(), &broken));
    assert!(
        failures
            .iter()
            .any(|failure| failure.contains("carried its secret is false")),
        "{failures:#?}"
    );
}
