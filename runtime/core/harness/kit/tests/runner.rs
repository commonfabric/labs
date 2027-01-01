//! The kit's runner against the kit's toy harness: a scenario passes when
//! the behavior it states is there, and fails when the behavior is broken on
//! purpose (VERIFY-17).

#![cfg(not(target_arch = "wasm32"))]

use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use harness_kit::{
    binary::Binary,
    clock,
    driver::{Accepted, Driver, DriverError, Session, Setup},
    expect::Export,
    names::NameTable,
    run::{Options, Places, Verdict, run, run_world, run_world_with},
    scenario::{Loaded, Part, load_all, parse, scenarios_directory},
    sweep::{sweep, sweep_loaded},
    temp::TempDir,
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
    let added = scenario(document(
        json!([message("Done.")]),
        json!([{ "message": { "parts": [{ "role": "context", "text": "One more thing." }] } }]),
        json!([]),
    ));
    assert!(matches!(
        run(&added, &Toy::default()),
        Verdict::Unsupported(_)
    ));
}

/// A scenario with a tool endpoint: one tool that returns at once, and one
/// whose call is pending until the scenario resolves it.
fn with_endpoint() -> Loaded {
    scenario(endpoint_document())
}

/// A scenario of one read of the endpoint's, with no call that waits.
fn with_read() -> Loaded {
    let mut document = endpoint_document();
    document["gateway"]["steps"] = json!([
        calls(json!([{ "tool": "list_flavors", "input": {} }])),
        message("Rye and spelt."),
    ]);
    document["actions"] = json!([turn("Which flavors?")]);
    document["expect"] = json!([
        { "endpoint": { "name": "bakery", "effects": { "list_flavors": 1 } } },
        { "run": { "state": "completed" } },
    ]);
    scenario(document)
}

fn endpoint_document() -> Value {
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
        "source": { "tool_endpoint": { "recipient":"deployment",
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
    document
}

#[test]
fn a_scenarios_endpoint_serves_the_harness_and_records_what_it_received() {
    assert_eq!(run(&with_endpoint(), &Toy::default()), Verdict::Passed);
}

#[test]
fn an_endpoint_expectation_states_the_requests_it_received_in_order() {
    let mut loaded = with_read();
    let expect = |requests: Value| {
        serde_json::from_value(json!({ "endpoint": { "name": "bakery", "requests": requests } }))
            .unwrap()
    };
    // The toy asks for the endpoint's tools when the session opens.
    loaded.scenario.expect = vec![expect(json!(["GET /tools", "POST /calls"]))];
    assert_eq!(run(&loaded, &Toy::default()), Verdict::Passed);
    // It does not ask for the endpoint's health, and a request found once
    // is not found again after it.
    for requests in [json!(["GET /health"]), json!(["POST /calls", "GET /tools"])] {
        loaded.scenario.expect = vec![expect(requests)];
        let found = failures(run(&loaded, &Toy::default()));
        assert!(
            found[0].starts_with("the endpoint `bakery` received no request"),
            "{found:#?}"
        );
    }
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

#[test]
fn htest_15_a_run_interrupted_at_each_stored_event_ends_as_the_run_that_was_not() {
    // Seven events: the session's opening, the turn's start, the outcome of
    // a read, the wait on a person, the outcome of the change, the model's
    // message, and the run's end.
    let swept = sweep(&with_endpoint().scenario, &Toy::default()).unwrap();
    assert_eq!(swept.failures, Vec::<String>::new());
    assert_eq!(swept.boundaries, 7);

    let swept = sweep(&in_order().scenario, &Toy::default()).unwrap();
    assert_eq!(swept.failures, Vec::<String>::new());
    assert_eq!(swept.boundaries, 6);

    // A child's run is inside its parent's call, between two boundaries.
    // Each world is swept.
    let swept = sweep_loaded(&paired(), &Toy::default()).unwrap();
    assert_eq!(swept.failures, Vec::<String>::new());
    assert!(swept.boundaries > 4, "{swept:?}");
}

#[test]
fn htest_15_a_close_the_harness_stored_as_it_ended_is_not_sent_again() {
    // The close's event is the last of five, so the harness ends its
    // process in the close at the fifth boundary.
    let closing = scenario(document(
        json!([message("Hello.")]),
        json!([turn("Say hello."), { "close": {} }]),
        json!([{ "events": { "last": { "kind": "session-closed" } } }]),
    ));
    let swept = sweep(&closing.scenario, &Toy::default()).unwrap();
    assert_eq!(swept.failures, Vec::<String>::new());
    assert_eq!(swept.boundaries, 5);
}

#[test]
fn run_7_a_close_cancels_the_run_in_flight_first() {
    let closing = scenario(document(
        json!([{ "respond": { "message": { "text": "Too late." } }, "hold": true }]),
        json!([
            { "start": { "parts": [{ "role": "context", "text": "Wait." }] } },
            { "await_request": { "count": 1 } },
            { "close": {} },
            { "release": { "step": 1 } },
        ]),
        json!([
            { "requests": { "count": 1 } },
            { "run": { "state": "cancelled" } },
            { "events": {
                "holds": [{ "kind": "run-cancelled" }, { "kind": "session-closed" }],
                "lacks": [{ "kind": "model-message" }, { "kind": "run-completed" }],
                "last": { "kind": "session-closed" },
            } },
        ]),
    ));
    assert_eq!(run(&closing, &Toy::default()), Verdict::Passed);
}

#[test]
fn htest_15_a_scenario_of_two_worlds_is_swept_in_both() {
    let broken = Toy {
        broken: Broken::EventLostOnResume,
    };
    let swept = sweep_loaded(&paired(), &broken).unwrap();
    for world in ["a", "b"] {
        let prefix = format!("in world {world}: interrupted after event");
        assert!(
            swept
                .failures
                .iter()
                .any(|failure| failure.starts_with(&prefix)),
            "{:#?}",
            swept.failures
        );
    }
}

#[test]
fn htest_15_two_worlds_that_differ_after_a_resume_fail_the_sweep() {
    // Both worlds send the same bytes until the harness is resumed, and
    // then the identifier a request repeats depends on the hidden value.
    // Each interrupted run is the run that was not interrupted in its own
    // world, so only the comparison of the two worlds finds it.
    let broken = Toy {
        broken: Broken::IdentifierPlacedByContentOnResume,
    };
    assert_eq!(run(&paired(), &broken), Verdict::Passed);
    let swept = sweep_loaded(&paired(), &broken).unwrap();
    assert!(
        swept
            .failures
            .iter()
            .any(|failure| failure.contains("in both worlds: request 4")),
        "{:#?}",
        swept.failures
    );
    assert!(
        swept
            .failures
            .iter()
            .all(|failure| failure.contains("in both worlds")),
        "{:#?}",
        swept.failures
    );
}

#[test]
fn htest_15_an_effect_that_happens_twice_after_a_resume_fails_the_sweep() {
    let broken = Toy {
        broken: Broken::CallRepeatedOnResume,
    };
    let swept = sweep(&with_read().scenario, &broken).unwrap();
    assert_eq!(swept.boundaries, 5);
    // The read has its outcome at the third event, so a process that
    // starts after it repeats the call.
    let twice = "interrupted after event 3: the tool `list_flavors` of the endpoint `bakery` \
                 took effect 2 times in the interrupted run, and 1 times in the run that was \
                 not interrupted";
    assert!(
        swept.failures.iter().any(|failure| failure == twice),
        "{:#?}",
        swept.failures
    );
    // Before the call has an outcome there is nothing to repeat.
    assert!(
        !swept
            .failures
            .iter()
            .any(|failure| failure.starts_with("interrupted after event 1:")
                || failure.starts_with("interrupted after event 2:")),
        "{:#?}",
        swept.failures
    );
}

#[test]
fn htest_15_an_event_lost_at_a_resume_fails_the_sweep() {
    let broken = Toy {
        broken: Broken::EventLostOnResume,
    };
    let swept = sweep(&with_endpoint().scenario, &broken).unwrap();
    // The event of the read's outcome is lost at the third boundary, and
    // every later event is one place early.
    assert!(
        swept.failures.iter().any(|failure| failure
            .starts_with("interrupted after event 3: the events differ at place 3:")),
        "{:#?}",
        swept.failures
    );
    assert!(
        swept.failures.iter().any(|failure| failure.starts_with(
            "interrupted after event 7: the lines of the export's file `events.jsonl` differ"
        )),
        "{:#?}",
        swept.failures
    );
}

#[test]
fn htest_15_a_harness_that_cannot_end_its_process_at_a_boundary_is_not_swept() {
    let binary = Binary::new("no-such-binary");
    assert!(matches!(
        sweep(&in_order().scenario, &binary),
        Err(DriverError::Unsupported(_))
    ));
}

fn refused_at_open() -> Value {
    let mut document = document(
        json!([]),
        json!([]),
        json!([{ "requests": { "count": 0 } }]),
    );
    document["profile"]["merge"] = json!({ "model": { "model": "" } });
    document["open"] = json!({ "refused": true });
    document
}

#[test]
fn a_session_the_scenario_expects_refused_is_refused_with_a_class() {
    let refused = scenario(refused_at_open());
    assert_eq!(run(&refused, &Toy::default()), Verdict::Passed);

    let broken = Toy {
        broken: Broken::OpensWithoutModel,
    };
    let failures = failures(run(&refused, &broken));
    assert_eq!(
        failures,
        ["the harness opened a session the scenario expects it to refuse"]
    );
}

#[test]
fn a_session_refused_that_the_scenario_expects_opened_fails() {
    let mut document = document(json!([message("Done.")]), json!([turn("Go.")]), json!([]));
    document["profile"]["merge"] = json!({ "model": { "model": "" } });
    let failures = failures(run(&scenario(document), &Toy::default()));
    assert!(
        failures[0].starts_with("the harness refused the session: configuration:"),
        "{failures:#?}"
    );
}

#[test]
fn a_scenario_that_expects_a_refused_session_states_no_action() {
    let mut document = refused_at_open();
    document["actions"] = json!([turn("Go.")]);
    let problem = parse("a-scenario", &document.to_string(), &scenarios_directory()).unwrap_err();
    assert!(problem.contains("states no action"), "{problem}");
}

fn read_from_a_position(after: usize) -> Loaded {
    scenario(document(
        json!([
            calls(json!([{ "tool": "echo", "input": {} }])),
            message("Done.")
        ]),
        json!([turn("Echo.")]),
        json!([{ "cursor": { "after": after } }, { "run": { "state": "completed" } }]),
    ))
}

#[test]
fn a_read_of_the_events_from_a_position_returns_each_later_event_once() {
    assert_eq!(
        run(&read_from_a_position(2), &Toy::default()),
        Verdict::Passed
    );
    assert_eq!(
        run(&read_from_a_position(0), &Toy::default()),
        Verdict::Passed
    );
    let broken = Toy {
        broken: Broken::CursorSkipsAnEvent,
    };
    let failures = failures(run(&read_from_a_position(2), &broken));
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(
        failures[0].starts_with("a read of the events after the first 2 returned"),
        "{failures:#?}"
    );
    // The position after the last event reads nothing. A position past it
    // is no position of the session.
    assert_eq!(
        run(&read_from_a_position(5), &Toy::default()),
        Verdict::Passed
    );
    let failures = failures_of(&read_from_a_position(40));
    assert!(
        failures[0].contains("the session has 5 events"),
        "{failures:#?}"
    );
}

fn failures_of(loaded: &Loaded) -> Vec<String> {
    failures(run(loaded, &Toy::default()))
}

#[test]
fn htest_1_the_time_of_a_run_is_divided_between_the_harness_and_its_waits() {
    let places = Places::new().unwrap();
    let ran = run_world(&with_endpoint().scenario, &Toy::default(), &places, None).unwrap();
    assert_eq!(ran.failures, Vec::<String>::new());
    let time = ran.time;
    assert_eq!(time.harness + time.waited, time.elapsed);
    // The toy waited on the gateway three times and on the endpoint for
    // each call, and it did some work of its own.
    assert!(
        !time.waited.is_zero() && !time.harness.is_zero(),
        "{time:?}"
    );
}

/// What the runner asked of a session, each with the time on the kit's
/// clock at which it asked.
type Noted = Arc<Mutex<Vec<(&'static str, Duration)>>>;

/// The toy, with each read of a session's records, each start of its
/// process after the first, and the session's stop noted.
struct Noting {
    noted: Noted,
}

struct NotingSession {
    session: Box<dyn Session>,
    noted: Noted,
}

impl NotingSession {
    fn note(&self, what: &'static str) {
        self.noted.lock().unwrap().push((what, clock::now()));
    }
}

impl Driver for Noting {
    fn name(&self) -> &'static str {
        "the toy, with what the runner asks of it noted"
    }

    fn names(&self) -> NameTable {
        Toy::default().names()
    }

    fn halts_after_events(&self) -> bool {
        Toy::default().halts_after_events()
    }

    fn start(&self, setup: &Setup<'_>) -> Result<Box<dyn Session>, DriverError> {
        Ok(Box::new(NotingSession {
            session: Toy::default().start(setup)?,
            noted: self.noted.clone(),
        }))
    }
}

impl Session for NotingSession {
    fn start_turn(&mut self, parts: &[Part]) -> Result<Accepted, DriverError> {
        self.session.start_turn(parts)
    }

    fn message(&mut self, parts: &[Part]) -> Result<Accepted, DriverError> {
        self.session.message(parts)
    }

    fn cancel(&mut self) -> Result<(), DriverError> {
        self.session.cancel()
    }

    fn close(&mut self) -> Result<(), DriverError> {
        self.session.close()
    }

    fn await_run_end(&mut self, limit: Duration) -> Result<bool, DriverError> {
        self.session.await_run_end(limit)
    }

    fn events(&mut self) -> Result<Vec<Value>, DriverError> {
        self.note("events");
        self.session.events()
    }

    fn export(&mut self) -> Result<Export, DriverError> {
        self.note("export");
        self.session.export()
    }

    fn kill(&mut self) -> Result<(), DriverError> {
        self.session.kill()
    }

    fn halted(&mut self) -> Result<bool, DriverError> {
        self.session.halted()
    }

    fn stored_export(&mut self) -> Result<Export, DriverError> {
        self.note("stored export");
        self.session.stored_export()
    }

    fn start_again(&mut self) -> Result<(), DriverError> {
        self.note("start again");
        self.session.start_again()
    }

    fn identifiers(&mut self) -> Vec<String> {
        self.session.identifiers()
    }

    fn stop(&mut self) -> String {
        self.note("stop");
        self.session.stop()
    }
}

#[test]
fn htest_1_the_span_of_a_run_ends_when_its_last_action_has() {
    let noted = Noted::default();
    let driver = Noting {
        noted: noted.clone(),
    };
    let places = Places::new().unwrap();
    let ran = run_world(&in_order().scenario, &driver, &places, None).unwrap();
    assert_eq!(ran.failures, Vec::<String>::new());
    assert_eq!(ran.time.elapsed, ran.span.to - ran.span.from);
    // The last action is a turn, which ends after its last response left
    // the gateway. What the runner reads after it is not in the span.
    let last = ran.observed.requests.last().unwrap();
    assert!(last.left.unwrap() <= ran.span.to);
    let noted = noted.lock().unwrap();
    let names: Vec<&str> = noted.iter().map(|(what, _)| *what).collect();
    assert_eq!(names, ["events", "export", "stop"]);
    assert!(noted.iter().all(|(_, at)| ran.span.to <= *at), "{noted:?}");
}

#[test]
fn htest_15_the_store_is_read_before_the_harness_is_started_again() {
    // A process that runs has a request in flight, and its limit on a
    // silent gateway would pass while the kit reads the store.
    let noted = Noted::default();
    let driver = Noting {
        noted: noted.clone(),
    };
    let options = Options {
        halt_after_events: Some(2),
        ..Options::default()
    };
    let places = Places::new().unwrap();
    let ran = run_world_with(&in_order().scenario, &driver, &places, None, options).unwrap();
    assert_eq!(ran.failures, Vec::<String>::new());
    assert_eq!(ran.restarts, 1);
    let noted = noted.lock().unwrap();
    let names: Vec<&str> = noted.iter().map(|(what, _)| *what).collect();
    let restart = names
        .iter()
        .position(|name| *name == "start again")
        .unwrap();
    assert_eq!(names[..restart].last(), Some(&"stored export"), "{names:?}");
    assert!(
        names[restart..].iter().all(|name| *name != "stored export"),
        "{names:?}"
    );
}

#[test]
fn htest_1_each_command_of_the_runsc_wrappers_record_is_a_wait() {
    let places = Places::new().unwrap();
    let directory = TempDir::new("runsc").unwrap();
    let record = directory.path().join("runsc.jsonl");
    let options = Options {
        runsc_record: Some(record.clone()),
        ..Options::default()
    };
    // A record file that does not exist is a wrapper that ran nothing.
    let ran = run_world_with(
        &in_order().scenario,
        &Toy::default(),
        &places,
        None,
        options.clone(),
    )
    .unwrap();
    assert_eq!(ran.failures, Vec::<String>::new());
    assert!(!ran.time.harness.is_zero());
    // A command that ran from before the run until after it covers the
    // whole span, and leaves the harness no time of its own.
    let hour_from_now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        + 3_600_000_000_000;
    std::fs::write(
        &record,
        format!(
            "{}\n",
            json!({ "started": "1", "exited": hour_from_now.to_string(), "status": 0,
                    "arguments": ["run"] })
        ),
    )
    .unwrap();
    let ran = run_world_with(
        &in_order().scenario,
        &Toy::default(),
        &places,
        None,
        options.clone(),
    )
    .unwrap();
    assert_eq!(ran.failures, Vec::<String>::new());
    assert_eq!(ran.time.harness, Duration::ZERO);
    assert_eq!(ran.time.waited, ran.time.elapsed);
    // A record that cannot be read fails the run.
    std::fs::write(&record, "not a record\n").unwrap();
    let ran = run_world_with(
        &in_order().scenario,
        &Toy::default(),
        &places,
        None,
        options,
    )
    .unwrap();
    assert!(
        ran.failures[0].starts_with("the `runsc` wrapper's record"),
        "{:?}",
        ran.failures
    );
}

/// The scenario file of this name.
fn scenario_file(name: &str) -> Loaded {
    load_all(&scenarios_directory())
        .unwrap()
        .into_iter()
        .find(|loaded| loaded.scenario.name == name)
        .unwrap()
}

#[test]
fn agent_47_a_call_in_flight_at_a_kill_is_sent_again_only_where_it_may_be() {
    let in_flight = scenario_file("tool-call-in-flight-at-a-kill-is-resumed");
    assert_eq!(run(&in_flight, &Toy::default()), Verdict::Passed);

    // A harness that sends the change again makes the order twice.
    let again = Toy {
        broken: Broken::EveryCallSentAgainOnResume,
    };
    let found = failures(run(&in_flight, &again));
    assert!(
        found.iter().any(|failure| failure.contains("[2, 2] times")),
        "{found:#?}"
    );
    // A harness that marks the read as interrupted does not send it again.
    let never = Toy {
        broken: Broken::NoCallSentAgainOnResume,
    };
    let found = failures(run(&in_flight, &never));
    assert!(
        found.iter().any(|failure| failure.contains("[1, 1] times")),
        "{found:#?}"
    );
}

fn cancelled_and_killed() -> Loaded {
    scenario(document(
        json!([
            { "respond": { "message": { "text": "Too late." } }, "hold": true },
            message("Second turn."),
        ]),
        json!([
            { "start": { "parts": [{ "role": "context", "text": "Wait." }] } },
            { "await_request": { "count": 1 } },
            { "cancel": {} },
            { "kill": {} },
            turn("Go on."),
            { "release": { "step": 1 } },
        ]),
        json!([
            { "requests": { "count": 2 } },
            { "run": { "number": 1, "state": "cancelled" } },
            { "run": { "number": 2, "state": "completed",
                       "message": { "equals": "Second turn." } } },
        ]),
    ))
}

#[test]
fn agent_18_a_run_whose_process_ends_after_a_cancel_was_accepted_is_cancelled_on_resume() {
    assert_eq!(
        run(&cancelled_and_killed(), &Toy::default()),
        Verdict::Passed
    );
}

#[test]
fn a_harness_that_goes_on_with_a_run_it_was_asked_to_cancel_fails_the_scenario() {
    let broken = Toy {
        broken: Broken::CancelLostOnResume,
    };
    // The run goes on, so the next turn is refused while it is in flight,
    // or, where the run has ended by then, the gateway has its request.
    let failures = failures(run(&cancelled_and_killed(), &broken));
    assert!(
        failures.iter().any(|failure| {
            failure.contains("a run of the session is in flight")
                || failure.contains("the gateway received 3 requests, not 2")
        }),
        "{failures:#?}"
    );
}

const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

fn with_an_image(file: &str) -> Value {
    let mut document = document(
        json!([message("A loaf.")]),
        json!([{ "turn": { "parts": [
            { "role": "context", "text": "What is this?" },
            { "role": "context", "image": { "media_type": "image/png", "file": file } },
        ] } }]),
        json!([{ "request": { "number": 1, "holds": [{ "message": {
            "role": "user",
            "images": [format!("data:image/png;base64,{PIXEL}")] } }] } }]),
    );
    document["fixtures"] = json!({ "sandbox": [{ "path": "loaf.png", "base64": PIXEL }] });
    document
}

#[test]
fn a_prompt_part_states_an_image_as_a_file_of_the_sandbox_fixture() {
    let loaded = scenario(with_an_image("loaf.png"));
    // The toy shows a model no image, and says so.
    assert!(matches!(
        run(&loaded, &Toy::default()),
        Verdict::Unsupported(_)
    ));

    let directory = scenarios_directory();
    let problem = parse(
        "a-scenario",
        &with_an_image("bun.png").to_string(),
        &directory,
    );
    assert!(problem.unwrap_err().contains("holds no file of that path"));
    let mut both = with_an_image("loaf.png");
    both["actions"][0]["turn"]["parts"][1]["text"] = json!("A caption.");
    let problem = parse("a-scenario", &both.to_string(), &directory);
    assert!(problem.unwrap_err().contains("a text and an image"));
    let mut unreadable = with_an_image("loaf.png");
    unreadable["fixtures"]["sandbox"][0]["base64"] = json!("not base64");
    assert!(parse("a-scenario", &unreadable.to_string(), &directory).is_err());
}
