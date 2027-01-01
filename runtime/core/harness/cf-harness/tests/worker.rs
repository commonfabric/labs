//! Request delivery through the binary, the signed row protocol, and the
//! conformance kit's gateway and endpoint.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "worker/fixture.rs"]
mod fixture;
mod support;

use fixture::*;
use harness_kit::sweep::comparable;
use serde_json::{Value, json};
use support::*;

fn session_id(world: &World) -> String {
    let store = rusqlite::Connection::open(world.store()).unwrap();
    let session: String = store
        .query_row("SELECT id FROM session", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        store
            .query_row("SELECT count(*) FROM session", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    session
}

fn export(world: &World) -> (String, harness_kit::expect::Export) {
    let session = session_id(world);
    let directory = world.export_directory("records");
    let output = world.output(
        "export",
        &["--session", &session, "--to", directory.to_str().unwrap()],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    (session, files(&directory))
}

/// The event that started the only turn of the store.
fn turn_started(world: &World) -> harness_records::Event {
    let bytes: Vec<u8> = rusqlite::Connection::open(world.store())
        .unwrap()
        .query_row(
            "SELECT body FROM event WHERE kind = 'turn-started'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// The first part of the prompt that `event` started a turn with.
fn first_part(event: &harness_records::Event) -> &harness_records::RecordedPart {
    let harness_records::EventBody::TurnStarted(start) = &event.body else {
        panic!("Expected the start of a turn");
    };
    &start.parts[0]
}

fn run(pattern: &mut Pattern, world: &World) -> Worker {
    run_leased(pattern, world, 10_000)
}

/// Starts a worker and lets it claim the request for `lease` milliseconds.
fn run_leased(pattern: &mut Pattern, world: &World, lease: u64) -> Worker {
    let mut worker = pattern.start(world, 2, lease);
    let event = worker.event(CLAIM);
    assert!(pattern.apply(&mut worker, &event, ""));
    worker
}

#[test]
fn a_private_key_refuses_a_public_profile_before_dispatch() {
    // The connector's row says that the text itself is public. In another queue
    // the text has the label of the row.
    for (connector, reason) in [
        (
            true,
            "Your agent did not run. Its request holds something that its settings do not let it \
             see. The profile's `ceiling` says what it may see.",
        ),
        (
            false,
            "Your agent did not run. The text for it, in the field `promptParts`, holds something \
             that its settings do not let it see. The profile's `ceiling` says what it may see.",
        ),
    ] {
        let mut pattern = Pattern::private_key();
        pattern.connector = connector;
        let world = World::new(
            vec![
                calls("submit_result", json!({"result":"done"})),
                says("done"),
            ],
            json!({}),
        );
        let mut worker = pattern.start(&world, 2, 30_000);
        let result = worker.event(RESULT);
        assert!(world.gateway.recorded().is_empty());
        pattern.check_arguments(&worker, &result, reason);
        // At its start the worker names the command that lifts the public ceiling.
        worker.reports("cf-harness config person --profile main");
    }
}

/// A request of the direct protocol has no task. The scenario
/// `a_public_profile_ends_a_request_of_a_private_space` has one.
#[test]
fn a_direct_request_ends_with_the_reason_when_its_profile_may_not_see_the_space() {
    use commonfabric_core_kernel::{Atom, Label};
    let readable = |people: &[u8]| Label {
        confidentiality: people.iter().map(|&n| vec![Atom::User(did(n))]).collect(),
        ..Default::default()
    };
    let mut pattern = Pattern::new();
    pattern.history.push((2, commonfabric_core_client::now()));
    pattern.until = commonfabric_core_client::now() + 30_000;
    pattern.response = Some(readable(&[1]));
    // The profile admits what person 1 may read, and not what person 4 has to
    // agree to as well.
    pattern.space = readable(&[1, 4]);
    let mut world = World::new(vec![says("done")], json!({}));
    world.profile.ceiling.0.confidentiality =
        vec![vec![commonfabric_core_kernel::Atom::User(did(1))]];
    world.write_profiles();
    let mut worker = pattern.start(&world, 2, 30_000);
    let result = worker.event(RESULT);
    pattern.check_arguments(&worker, &result, PRIVATE_SPACE);
    assert!(world.gateway.recorded().is_empty());
}

#[test]
fn a_private_key_raises_the_conversation_of_a_request() {
    let pattern = Pattern::private_key();
    let mut world = World::with_bakery(vec![calls("list_flavors", json!({})), held(says("done"))]);
    world.profile.ceiling.0.confidentiality =
        vec![vec![commonfabric_core_kernel::Atom::User(did(1))]];
    let harness_records::ProviderSource::ToolEndpoint(endpoint) =
        &mut world.profile.providers[0].source
    else {
        unreachable!()
    };
    endpoint.recipient = harness_records::Recipient::Everyone;
    world.write_profiles();
    let _worker = pattern.start(&world, 2, 30_000);
    assert!(world.gateway.wait_for_step(1, LIMIT));
    world.refused(1, "this conversation may not be sent there");
    assert_eq!(world.endpoint.as_ref().unwrap().effects("list_flavors"), 0);
    let event = turn_started(&world);
    let part = first_part(&event);
    assert_eq!(part.role, harness_records::PromptRole::Context);
    assert_eq!(
        part.raw.as_ref().unwrap().label.0.confidentiality,
        world.profile.ceiling.0.confidentiality
    );
    let conversation = event.labels.unwrap().conversation;
    assert_eq!(
        conversation.0.confidentiality,
        world.profile.ceiling.0.confidentiality
    );
    world.gateway.release(1);
}

// Any pattern can store a row in the form of the connector's, with a certificate
// and a label that names the requester as the author of the text.
#[test]
fn a_text_from_a_queue_that_is_not_the_connectors_is_quoted() {
    use harness_records::PromptRole::{Context, Quote};
    for (connector, role) in [(true, Context), (false, Quote)] {
        let mut pattern = Pattern::private_key();
        pattern.connector = connector;
        let mut world = World::new(vec![held(says("done"))], json!({}));
        let private = vec![vec![commonfabric_core_kernel::Atom::User(did(1))]];
        world.profile.ceiling.0.confidentiality = private.clone();
        world.write_profiles();
        let _worker = pattern.start(&world, 2, 30_000);
        assert!(world.gateway.wait_for_step(0, LIMIT));
        let event = turn_started(&world);
        let harness_records::EventBody::TurnStarted(start) = &event.body else {
            panic!("{event:?}")
        };
        let mut parts = start.parts.iter();
        let part = parts.find(|part| part.content.as_text() == Some(PROMPT));
        let part = part.expect("the text of the request");
        assert_eq!(part.role, role, "connector: {connector}");
        let mut parts = start.parts.iter();
        let schema = |text: &str| text.starts_with(harness_records::RESULT_SCHEMA_HEADING);
        let schema = parts.find(|part| part.content.as_text().is_some_and(schema));
        let schema = schema.expect("the schema of the result");
        assert_eq!(schema.role, role, "connector: {connector}");
        if !connector {
            // The label is the server's and not the one in the row.
            let label = &part.raw.as_ref().unwrap().label.0;
            assert_eq!(label.confidentiality, private);
            assert!(label.integrity.is_empty(), "{label:?}");
        }
        world.gateway.release(0);
    }
}

#[test]
fn a_queue_that_gets_another_plan_is_opened_again() {
    let mut pattern = Pattern::new();
    pattern.replaced = true;
    let world = World::new(vec![says("done")], json!({}));
    let mut worker = pattern.start(&world, 2, 10_000);
    worker.reports("The request queue has another plan. Retrying");
    assert!(world.gateway.recorded().is_empty());
}

#[test]
fn a_request_in_a_private_space_carries_the_readers_of_the_space() {
    let mut pattern = Pattern::private_key();
    pattern.space.confidentiality = vec![vec![commonfabric_core_kernel::Atom::User(did(1))]];
    let mut world = World::new(
        vec![
            calls("submit_result", json!({"result":"done"})),
            says("done"),
        ],
        json!({}),
    );
    world.profile.ceiling = harness_records::Label(pattern.space.clone());
    world.write_profiles();
    let mut worker = pattern.start(&world, 2, 30_000);
    let result = worker.event(RESULT);
    pattern.check_arguments(&worker, &result, "\"done\"");
    let event = turn_started(&world);
    let label = &first_part(&event).raw.as_ref().unwrap().label.0;
    let named = json!(label.confidentiality).to_string();
    assert!(named.contains("space_reader"), "{named}");
    assert!(named.contains(did(1).as_str()), "{named}");
    worker.reply(&result, true);
    worker.stop();
}

#[test]
fn t_run_1_pattern_and_protocol_context_have_the_same_events_and_export() {
    let mut pattern = Pattern::new();
    pattern.author = None;
    let job = World::new(vec![says("done")], json!({}));
    let mut worker = run(&mut pattern, &job);
    let event = worker.event(RESULT);
    assert!(pattern.apply(&mut worker, &event, "done"));
    drop(worker);

    let batch = World::new(vec![says("done")], json!({}));
    let mut serving = batch.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client
        .start(&session, json!({"role":"context","text": PROMPT}), None)
        .unwrap();
    client.after_runs(&session, 1);
    client.raw("close", "session.close", json!({"session":session}));
    drop(serving);
    let records = |world: &World| {
        let (session, mut files) = export(world);
        for bytes in files.values_mut() {
            if let Ok(mut doc) = serde_json::from_slice::<Value>(bytes)
                && let Some(object) = doc.as_object_mut()
            {
                object.remove("idempotency_key");
                *bytes = doc.to_string().into_bytes();
            }
        }
        comparable(&files, &[world.profile.mounts[0].source.clone(), session])
    };
    assert_eq!(records(&job), records(&batch));
}

/// The run keeps the count, so what it causes is further from the act of a person
/// than its request (VIEW-70).
#[test]
fn a_run_keeps_the_count_that_the_queue_states() {
    let mut pattern = Pattern::new();
    (pattern.counted, pattern.count) = (true, Some(3.));
    let world = World::new(vec![says("done")], json!({}));
    let mut worker = pattern.start(&world, 2, 10_000);
    worker.count(&pattern);
    let claim = worker.event(CLAIM);
    assert!(pattern.apply(&mut worker, &claim, ""));
    let done = worker.event(RESULT);
    assert!(pattern.apply(&mut worker, &done, "done"));

    let snapshot: Vec<u8> = rusqlite::Connection::open(world.store())
        .unwrap()
        .query_row("SELECT snapshot FROM session", [], |row| row.get(0))
        .unwrap();
    let snapshot: Value = serde_json::from_slice(&snapshot).unwrap();
    assert_eq!(snapshot["hops"], 3);
}

#[test]
fn a_request_without_a_count_stays_open_for_another_worker() {
    let mut pattern = Pattern::new();
    pattern.counted = true;
    let world = World::new(vec![], json!({}));
    let mut worker = pattern.start(&world, 2, 10_000);
    worker.count(&pattern);
    worker.reports("request failed: The queue does not state the count of a request");

    let sessions: i64 = rusqlite::Connection::open(world.store())
        .unwrap()
        .query_row("SELECT count(*) FROM session", [], |row| row.get(0))
        .unwrap();
    assert_eq!(sessions, 0);
}

#[test]
fn t_run_12_two_delegates_race_then_only_the_claimant_renews_and_submits() {
    let mut pattern = Pattern::new();
    let first = World::new(
        vec![held(calls("submit_result", json!({"result":"rye"})))],
        json!({"loop_tools":["submit_result"],"owes":[{"result":{"schema":{"type":"string"}}}]}),
    );
    let second = World::new(vec![], json!({}));
    let mut a = pattern.start(&first, 2, 3000);
    let mut b = pattern.start(&second, 3, 30_000);
    let left = a.event(CLAIM);
    let right = b.event(CLAIM);
    assert_ne!(left.client_event_id, right.client_event_id);
    assert!(pattern.apply(&mut a, &left, ""));
    assert!(!pattern.apply(&mut b, &right, ""));
    b.update(&pattern);
    assert!(first.gateway.wait_for_step(0, LIMIT));
    let renew = a.event(RENEW);
    assert!(pattern.apply(&mut a, &renew, ""));
    b.update(&pattern);
    first.gateway.release(0);
    let done = a.event_after_renewals(RESULT, &mut pattern);
    assert!(pattern.apply(&mut a, &done, "rye"));
    b.update(&pattern);
    assert_eq!(pattern.history.len(), 1);
    assert_eq!(pattern.result.as_deref(), Some("rye"));
    assert_eq!(first.gateway.recorded().len(), 1);
    assert!(second.gateway.recorded().is_empty());
}

#[test]
fn t_run_12_a_request_changes_no_order_whoever_wrote_its_prompt() {
    use harness_records::PromptRole::{Context, Quote};
    for (author, role) in [(None, Context), (Some(1), Context), (Some(3), Quote)] {
        let mut pattern = Pattern::new();
        pattern.window = 1;
        pattern.requester = 4;
        pattern.author = author;
        let world = World::with_bakery(vec![
            calls("place_order", json!({"loaves":2})),
            says("done"),
        ]);
        let mut worker = pattern.start(&world, 2, 10_000);
        // The first delivery names a person for whom the worker has no
        // chain. Only the second request may produce a claim.
        pattern.requester = 1;
        worker.next_page(4, &pattern);
        let claim = worker.event(CLAIM);
        assert!(pattern.apply(&mut worker, &claim, ""));
        let result = worker.event(RESULT);
        assert!(pattern.apply(&mut worker, &result, "done"));
        let event = turn_started(&world);
        assert_eq!(first_part(&event).role, role, "{author:?}");
        world.refused(1, "this turn holds no direct command");
        assert_eq!(world.endpoint.as_ref().unwrap().effects("place_order"), 0);
    }
}

#[test]
fn t_run_12_an_unanswered_renewal_expires_and_a_second_worker_takes_over() {
    let mut pattern = Pattern::new();
    let first = World::with_bakery(vec![held(calls("list_flavors", json!({})))]);
    let mut a = pattern.start(&first, 2, 3500);
    let claim = a.event(CLAIM);
    assert!(pattern.apply(&mut a, &claim, ""));
    assert!(first.gateway.wait_for_step(0, LIMIT));
    let late = a.event(RENEW);
    let second = World::new(vec![says("successor")], json!({}));
    let mut b = pattern.start(&second, 3, 30_000);
    let takeover = b.event(CLAIM);
    assert!(pattern.apply(&mut b, &takeover, ""));
    assert!(first.gateway.wait_for_close(0, LIMIT));
    assert!(!pattern.apply(&mut a, &late, ""));
    first.gateway.release(0);
    let result = b.event(RESULT);

    assert!(pattern.apply(&mut b, &result, "successor"));
    assert_eq!(
        pattern.history.iter().map(|e| e.0).collect::<Vec<_>>(),
        [2, 3]
    );
    assert!(
        String::from_utf8_lossy(&second.gateway.recorded()[0].body)
            .contains("earlier run may have acted")
    );
    assert_eq!(first.endpoint.as_ref().unwrap().effects("list_flavors"), 0);
    drop(a);
    assert!(
        export(&first)
            .1
            .values()
            .any(|v| String::from_utf8_lossy(v).contains("superseded"))
    );
}

#[test]
fn t_run_12_a_delayed_result_cannot_overwrite_or_preempt_the_successor() {
    let mut pattern = Pattern::new();
    let first = World::new(vec![says("obsolete")], json!({}));
    let mut a = pattern.start(&first, 2, 3500);
    let claim = a.event(CLAIM);
    assert!(pattern.apply(&mut a, &claim, ""));
    let stale = a.event(RESULT);

    let second = World::new(vec![says("new")], json!({}));
    let mut b = pattern.start(&second, 3, 30_000);
    let takeover = b.event(CLAIM);
    assert!(pattern.apply(&mut b, &takeover, ""));
    assert!(!pattern.apply(&mut a, &stale, "obsolete"));
    let result = b.event(RESULT);
    assert_ne!(stale.client_event_id, result.client_event_id);
    assert!(pattern.apply(&mut b, &result, "new"));
    assert_eq!(pattern.result.as_deref(), Some("new"));
}

#[test]
fn t_run_12_a_refused_renewal_stops_the_model_while_the_lease_is_live() {
    let mut pattern = Pattern::new();
    let world = World::with_bakery(vec![held(calls("list_flavors", json!({})))]);
    let mut worker = pattern.start(&world, 2, 4000);
    let claim = worker.event(CLAIM);
    assert!(pattern.apply(&mut worker, &claim, ""));
    assert!(world.gateway.wait_for_step(0, LIMIT));
    let renew = worker.event(RENEW);
    worker.reply(&renew, false);
    assert!(world.gateway.wait_for_close(0, LIMIT));
    assert!(pattern.holds(2));
    world.gateway.release(0);
    assert_eq!(world.endpoint.as_ref().unwrap().effects("list_flavors"), 0);
}

#[test]
fn t_run_12_restart_replays_an_unacknowledged_result_without_a_model_call() {
    let mut pattern = Pattern::new();
    let world = World::new(vec![says("done")], json!({}));
    let mut a = run(&mut pattern, &world);
    let sent = a.event(RESULT);
    drop(a);
    pattern.profile = "renamed";
    world.write_named(&[(pattern.profile, &world.profile)]);
    let mut restarted = pattern.start(&world, 2, 10_000);
    let replay = restarted.event(RESULT);
    assert_eq!(sent.client_event_id, replay.client_event_id);
    assert_eq!(sent.created_at_ms, replay.created_at_ms);
    assert!(pattern.apply(&mut restarted, &replay, "done"));
    assert_eq!(world.gateway.recorded().len(), 1);
}

#[test]
fn t_run_12_restart_resumes_the_existing_turn_under_a_live_lease() {
    let mut pattern = Pattern::new();
    let world = World::new(vec![held(says("recovered"))], json!({}));
    let a = run(&mut pattern, &world);
    assert!(world.gateway.wait_for_step(0, LIMIT));
    drop(a);
    world.gateway.abandon(0);
    world.gateway.release(0);
    let standalone = world.output("run", &["--session", &session_id(&world)]);
    assert!(!standalone.status.success());
    assert!(String::from_utf8_lossy(&standalone.stderr).contains("serve --requests"));
    let mut restarted = pattern.start(&world, 2, 10_000);
    let result = restarted.event(RESULT);
    assert!(pattern.apply(&mut restarted, &result, "recovered"));
    assert_eq!(pattern.history.len(), 1);
    drop(restarted);
    let (_, files) = export(&world);
    assert_eq!(
        files
            .values()
            .map(|v| String::from_utf8_lossy(v)
                .matches("\"kind\":\"turn-started\"")
                .count())
            .sum::<usize>(),
        1
    );
}

#[test]
fn t_run_12_restart_after_takeover_fails_the_old_run_without_a_request() {
    let mut pattern = Pattern::new();
    let first = World::new(vec![held(says("obsolete"))], json!({}));
    let mut a = pattern.start(&first, 2, 3000);
    let claim = a.event(CLAIM);
    assert!(pattern.apply(&mut a, &claim, ""));
    assert!(first.gateway.wait_for_step(0, LIMIT));
    drop(a);
    first.gateway.release(0);

    let second = World::new(vec![says("new")], json!({}));
    let mut b = pattern.start(&second, 3, 30_000);
    let takeover = b.event(CLAIM);
    assert!(pattern.apply(&mut b, &takeover, ""));
    let mut restarted = pattern.start(&first, 2, 3000);
    restarted.superseded();
    drop(restarted);
    assert_eq!(first.gateway.recorded().len(), 1);
    assert!(
        export(&first)
            .1
            .values()
            .any(|bytes| String::from_utf8_lossy(bytes).contains("superseded"))
    );
    let result = b.event(RESULT);
    assert!(pattern.apply(&mut b, &result, "new"));
    assert_eq!(pattern.history.len(), 2);
}

#[test]
fn t_run_12_a_stricter_bound_and_an_excessive_lease_are_refused() {
    for elevated in [false, true] {
        let mut pattern = Pattern::new();
        let mut world = World::new(vec![], json!({}));
        if elevated {
            world.profile.ceiling.0.confidentiality =
                vec![vec![commonfabric_core_kernel::Atom::User(did(1))]];
            world.write_profiles();
        }
        let mut worker = pattern.start(&world, 2, if elevated { 30_000 } else { 45_001 });
        let claim = worker.event(CLAIM);
        assert!(!pattern.apply(&mut worker, &claim, ""));
        assert!(world.gateway.recorded().is_empty());
    }
}

#[test]
fn run_28_progress_is_coalesced_and_a_refusal_does_not_cancel_the_run() {
    let mut pattern = Pattern::new();
    pattern.progress = true;
    let report = |message: &str| calls("report_progress", json!({"message":message}));
    let world = World::new(
        vec![
            report("first"),
            held(report("second")),
            report("latest"),
            held(says("done")),
        ],
        json!({"loop_tools":["report_progress"]}),
    );
    let mut worker = run(&mut pattern, &world);
    let first = worker.event(PROGRESS);
    pattern.check_arguments(&worker, &first, "first");
    worker.reply(&first, false);
    world.gateway.release(1);
    let latest = worker.event(PROGRESS);
    assert!(latest.created_at_ms - first.created_at_ms >= 1500.0);
    assert!(pattern.apply(&mut worker, &latest, "latest"));
    world.gateway.release(3);
    let result = worker.event(RESULT);
    assert!(pattern.apply(&mut worker, &result, "done"));
}

fn in_flight(world: &World) -> usize {
    rusqlite::Connection::open(world.store())
        .unwrap()
        .query_row(
            "SELECT count(*) FROM session WHERE in_flight = 1",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn run_25_clean_stop_preserves_the_live_turn_for_restart() {
    let mut pattern = Pattern::new();
    let world = World::new(vec![held(says("resumed"))], json!({}));
    let worker = run(&mut pattern, &world);
    assert!(world.gateway.wait_for_step(0, LIMIT));
    worker.stop();
    assert_eq!(in_flight(&world), 1);
    world.gateway.abandon(0);
    world.gateway.release(0);
    let mut restarted = pattern.start(&world, 2, 10_000);
    let done = restarted.event(RESULT);
    assert!(pattern.apply(&mut restarted, &done, "resumed"));
    restarted.stop();
    assert_eq!(pattern.history.len(), 1);
    assert!(
        !export(&world)
            .1
            .values()
            .any(|v| String::from_utf8_lossy(v).contains("superseded"))
    );
}

#[test]
fn run_27_a_refused_early_takeover_retries_without_a_delta() {
    let mut pattern = Pattern::new();
    let now = commonfabric_core_client::now();
    pattern.history.push((2, now - 10_000));
    pattern.until = now / 1000 * 1000;
    let world = World::new(vec![says("taken")], json!({}));
    let mut worker = pattern.start(&world, 3, 30_000);
    let early = worker.event(CLAIM);
    // The engine still sees the preceding second. No projection changes.
    assert!(!pattern.apply_at(&mut worker, &early, "", pattern.until - 1));
    let retry = worker.event(CLAIM);
    assert_ne!(early.client_event_id, retry.client_event_id);
    assert!(retry.created_at_ms >= early.created_at_ms + 1000.0);
    assert!(pattern.apply(&mut worker, &retry, ""));
    let done = worker.event(RESULT);
    assert!(pattern.apply(&mut worker, &done, "taken"));
}

#[test]
fn run_27_restart_replays_only_the_unacknowledged_takeover_attempt() {
    let mut pattern = Pattern::new();
    pattern
        .history
        .push((2, commonfabric_core_client::now() - 10_000));
    let world = World::new(vec![], json!({}));
    let mut worker = pattern.start(&world, 3, 30_000);
    let early = worker.event(CLAIM);
    worker.reply(&early, false);
    let retry = worker.event(CLAIM);
    drop(worker);
    let mut worker = pattern.start(&world, 3, 30_000);
    let replay = worker.event(CLAIM);
    assert_ne!(early.client_event_id, replay.client_event_id);
    assert_eq!(retry.client_event_id, replay.client_event_id);
    assert_eq!(retry.created_at_ms, replay.created_at_ms);
}

#[test]
fn run_27_an_expired_person_leaves_the_other_queue_and_control_live() {
    let mut pattern = Pattern::new();
    pattern.expired_person = true;
    let world = World::new(vec![says("done")], json!({}));
    let mut worker = run(&mut pattern, &world);
    let done = worker.event(RESULT);
    assert!(pattern.apply(&mut worker, &done, "done"));
    let mut control = worker.control();
    assert!(control.connect(None, &[]).is_ok());
    assert!(control.raw("list", "session.list", json!({}))["result"]["sessions"].is_array());
}

#[test]
fn run_27_superseding_a_stored_parent_ends_its_child() {
    let mut pattern = Pattern::new();
    let delegate = calls("delegate", json!({"goal":"Say hello.", "profile":"helper"}));
    let mut world = World::new(vec![delegate, held(says("never"))], json!({}));
    let helper = world.profile.clone();
    world.profile.loop_tools = vec![harness_records::LoopTool::Delegate];
    world.profile.child_profiles = vec!["helper".into()];
    world.write_named(&[("main", &world.profile), ("helper", &helper)]);
    let worker = run(&mut pattern, &world);
    assert!(world.gateway.wait_for_step(1, LIMIT));
    drop(worker);
    assert_eq!(in_flight(&world), 2);
    pattern.history.push((3, commonfabric_core_client::now()));
    let mut restarted = pattern.start(&world, 2, 10_000);
    restarted.superseded();
    restarted.stop();
    assert_eq!(in_flight(&world), 0);
    let store = rusqlite::Connection::open(world.store()).unwrap();
    let failures: usize = store.query_row(
        "SELECT count(*) FROM event WHERE kind = 'run-failed' AND instr(body, 'superseded') > 0",
        [], |r| r.get(0)
    ).unwrap();
    assert_eq!(failures, 2);
    assert_eq!(world.gateway.recorded().len(), 2);
}

/// How many events of `kind` the world's store holds.
fn events(world: &World, kind: &str) -> usize {
    rusqlite::Connection::open(world.store())
        .unwrap()
        .query_row("SELECT count(*) FROM event WHERE kind = ?", [kind], |r| {
            r.get(0)
        })
        .unwrap()
}

/// Leaves a slow machine time to cancel before the worker renews.
const LONG_LEASE: u64 = 45_000;

#[test]
fn t_run_17_a_canceled_request_stops_its_run() {
    let mut pattern = Pattern::new();
    let world = World::with_bakery(vec![held(calls("list_flavors", json!({})))]);
    let mut worker = run_leased(&mut pattern, &world, LONG_LEASE);
    assert!(world.gateway.wait_for_step(0, LIMIT));
    pattern.canceled = true;
    worker.update(&pattern);
    assert!(world.gateway.wait_for_close(0, LIMIT));
    worker.reports("canceled by its requester");
    world.gateway.release(0);
    worker.stop();
    assert_eq!(in_flight(&world), 0);
    assert_eq!(events(&world, "cancel-requested"), 1);
    assert_eq!(events(&world, "run-cancelled"), 1);
    assert_eq!(events(&world, "run-failed"), 0);
    assert_eq!(world.endpoint.as_ref().unwrap().effects("list_flavors"), 0);
}

#[test]
fn t_run_17_a_canceled_request_starts_no_run_when_its_claim_was_refused() {
    let mut pattern = Pattern::new();
    let world = World::new(vec![], json!({}));
    let mut worker = pattern.start(&world, 2, LONG_LEASE);
    let claim = worker.event(CLAIM);
    pattern.canceled = true;
    assert!(!pattern.apply(&mut worker, &claim, ""));
    worker.update(&pattern);
    let mut control = worker.control();
    assert!(control.connect(None, &[]).is_ok());
    let listed = control.raw("list", "session.list", json!({}));
    assert_eq!(listed["result"]["sessions"], json!([]));
    assert!(world.gateway.recorded().is_empty());
}

#[test]
fn t_run_17_a_result_that_loses_to_a_cancellation_is_refused() {
    // The refusal and the canceled row can reach the worker in either order.
    for row_first in [true, false] {
        let mut pattern = Pattern::new();
        let world = World::new(vec![says("late")], json!({}));
        let mut worker = run_leased(&mut pattern, &world, LONG_LEASE);
        let result = worker.event(RESULT);
        pattern.canceled = true;
        if row_first {
            worker.update(&pattern);
            worker.reports("canceled by its requester");
            assert!(!pattern.apply(&mut worker, &result, "late"));
        } else {
            assert!(!pattern.apply(&mut worker, &result, "late"));
            worker.reports("The engine refused the request result");
            worker.update(&pattern);
        }
        assert_eq!(pattern.result, None);
        worker.stop();
        assert_eq!(in_flight(&world), 0);
    }
}

#[test]
fn t_run_17_restart_after_a_cancellation_ends_the_run_and_its_child() {
    let mut pattern = Pattern::new();
    let delegate = calls("delegate", json!({"goal":"Say hello.", "profile":"helper"}));
    let mut world = World::new(vec![delegate, held(says("never"))], json!({}));
    let helper = world.profile.clone();
    world.profile.loop_tools = vec![harness_records::LoopTool::Delegate];
    world.profile.child_profiles = vec!["helper".into()];
    world.write_named(&[("main", &world.profile), ("helper", &helper)]);
    let worker = run_leased(&mut pattern, &world, LONG_LEASE);
    assert!(world.gateway.wait_for_step(1, LIMIT));
    drop(worker);
    assert_eq!(in_flight(&world), 2);
    pattern.canceled = true;
    let mut restarted = pattern.start(&world, 2, LONG_LEASE);
    restarted.reports("canceled by its requester");
    restarted.stop();
    assert_eq!(in_flight(&world), 0);
    assert_eq!(events(&world, "run-cancelled"), 2);
    assert_eq!(events(&world, "run-failed"), 0);
    assert_eq!(world.gateway.recorded().len(), 2);
}

#[test]
fn t_run_17_restart_after_a_cancellation_asks_the_provider_about_a_sent_call() {
    // The call is still pending, or it took effect while the worker was
    // down. No provider is asked where another worker has claimed the request
    // since, or where a changed profile refuses the restore. The request
    // carries the press that authorized the order.
    for (resolved, taken, changed) in [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        let asked = !taken && !changed;
        let mut pattern = Pattern::private_key();
        pattern.pressed = true;
        let mut script = bakery();
        let order = script.calls.last_mut().unwrap();
        order.then = Some(order.outcome.clone());
        order.outcome = serde_json::from_value(json!({
            "disposition": {"state": "pending", "on": "person"},
            "label": {"confidentiality": [], "integrity": []},
        }))
        .unwrap();
        let mut world = World::with_endpoint(vec![calls("place_order", json!({}))], script, 0);
        world.profile.ceiling.0.confidentiality =
            vec![vec![commonfabric_core_kernel::Atom::User(did(1))]];
        world.write_profiles();
        let worker = pattern.start(&world, 2, LONG_LEASE);
        let endpoint = world.endpoint.as_ref().unwrap();
        assert!(endpoint.wait_for_calls(1, LIMIT));
        drop(worker);
        if changed {
            // A structured request sends its own profile. The restore
            // compares that saved profile with the opening snapshot.
            let session = session_id(&world);
            let path = world
                .place
                .home()
                .join(format!("sent-profiles/{session}.json"));
            let mut sent: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            sent["profile"]["loop_tools"] = json!(["report_progress"]);
            std::fs::write(path, serde_json::to_vec(&sent).unwrap()).unwrap();
        }
        let id = endpoint.calls().remove(0);
        if resolved {
            assert!(endpoint.resolve(&id));
        }
        if taken {
            pattern.history.push((3, commonfabric_core_client::now()));
        }
        pattern.canceled = true;
        let mut restarted = pattern.start(&world, 2, LONG_LEASE);
        restarted.reports("canceled by its requester");
        restarted.stop();

        assert_eq!(
            endpoint.canceled(&id),
            asked,
            "{resolved} {taken} {changed}"
        );
        assert_eq!(endpoint.calls().len(), 1);
        assert_eq!(in_flight(&world), 0);
        assert_eq!(events(&world, "cancel-requested"), 1);
        assert_eq!(events(&world, "run-cancelled"), 1);
        assert_eq!(world.gateway.recorded().len(), 1);
        let outcome: String = rusqlite::Connection::open(world.store())
            .unwrap()
            .query_row(
                "SELECT CAST(body AS TEXT) FROM event WHERE kind = 'tool-call-outcome'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let expected = if resolved && asked {
            "placed"
        } else {
            "effect is unknown"
        };
        assert!(outcome.contains(expected), "{outcome}");
    }
}

#[test]
fn run_27_a_terminal_turn_closes_without_reopening_providers() {
    let mut pattern = Pattern::new();
    let world = World::with_bakery(vec![says("finished")]);
    let mut worker = run(&mut pattern, &world);
    let sent = worker.event(RESULT);
    drop(worker);
    // Recreate the last durable prefix before the close.
    let store = rusqlite::Connection::open(world.store()).unwrap();
    assert_eq!(
        store
            .execute("DELETE FROM event WHERE kind = 'session-closed'", [])
            .unwrap(),
        1
    );
    store
        .execute("UPDATE session SET status = 'open'", [])
        .unwrap();
    drop(store);
    let endpoint = world.endpoint.as_ref().unwrap();
    let before = endpoint.received().len();
    let mut restarted = pattern.start(&world, 2, 10_000);
    let replay = restarted.event(RESULT);
    assert_eq!(sent.client_event_id, replay.client_event_id);
    assert!(pattern.apply(&mut restarted, &replay, "finished"));
    assert_eq!(endpoint.received().len(), before);
    assert_eq!(world.gateway.recorded().len(), 1);
}

#[test]
fn run_27_a_burst_waits_for_a_free_run_before_claiming_more() {
    let mut pattern = Pattern::new();
    let world = World::new(vec![held(says("done")); 9], json!({}));
    let mut worker = pattern.start(&world, 2, 30_000);
    for id in 1..=8 {
        pattern.request_id = Some(id);
        if id > 1 {
            worker.update(&pattern);
        }
        let claim = worker.event(CLAIM);
        assert!(pattern.apply(&mut worker, &claim, ""));
        pattern.history.clear();
        pattern.until = 0;
    }
    assert!(world.gateway.wait_for_step(7, LIMIT));
    pattern.request_id = Some(9);
    worker.update(&pattern);
    world.gateway.release(0);
    let done = worker.event(RESULT);
    worker.reply(&done, true);
    let next = worker.event(CLAIM);
    assert!(pattern.apply(&mut worker, &next, ""));
    assert!(world.gateway.wait_for_step(8, LIMIT));
    // The first run is over, and the stop leaves the others as they are.
    worker.stop();
    assert_eq!(in_flight(&world), 8);
}

#[test]
fn run_27_reconnecting_attaches_to_the_running_turn_and_its_signal() {
    let mut pattern = Pattern::new();
    let world = World::new(vec![held(says("never"))], json!({}));
    let mut worker = run(&mut pattern, &world);
    assert!(world.gateway.wait_for_step(0, LIMIT));
    worker.reconnect(&pattern);
    let renew = worker.event(RENEW);
    assert_eq!(in_flight(&world), 1);
    assert_eq!(world.gateway.recorded().len(), 1);
    worker.reply(&renew, false);
    assert!(world.gateway.wait_for_close(0, LIMIT));
    assert!(pattern.holds(2));
    world.gateway.release(0);
}

#[test]
fn run_27_an_unreadable_local_delegation_fails_startup() {
    let pattern = Pattern::new();
    let world = World::new(vec![], json!({}));
    drop(pattern.start(&world, 2, 30_000));
    std::fs::remove_file(world.place.home().join("link")).unwrap();
    let output = world.output("serve", &["--stdio", "--requests"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("No such file"));
}

const SITE: &str = "https://bakery.test";

fn browsing_child(
    world: &World,
    host: &harness_kit::browser::BrowserHost,
    ceiling: harness_records::Label,
    page: Value,
) {
    let mut reader = world.profile.clone();
    reader.ceiling = ceiling;
    reader.child_profiles.clear();
    reader.loop_tools.clear();
    reader.providers = serde_json::from_value(json!([{
        "name":"page","source":{"built_in":{"provider":"browsing","settings":{"host":host.address(),"site":SITE}}},
        "trust":"labeled-by-origin","mediator":"browser-host","default_label":page,
        "destination":{"kind":"site","site":SITE},"required":true,"tools":["browser_observe"]
    }])).unwrap();
    world.write_named(&[("main", &world.profile), ("reader", &reader)]);
}

#[test]
fn a_job_records_a_browsing_answer_only_within_its_read_bound() {
    use harness_kit::browser::{BrowserHost, Reply};
    const PRICE: &str = "Rye costs $9.";
    for allowed in [true, false] {
        let host = BrowserHost::start(SITE, |_| {
            Some(Reply::page(
                "https://bakery.test/rye",
                json!({"kind":"text","title":"Bakery","text":PRICE}),
            ))
        })
        .unwrap();
        let page = json!({"confidentiality":[[{"user":did(1)}]],"integrity":[]});
        let mut pattern = Pattern::new();
        pattern.author = None;
        if allowed {
            pattern.response = Some(serde_json::from_value(page.clone()).unwrap());
        }
        let answer = if allowed { PRICE } else { "No access." };
        let world = World::new(
            vec![
                calls(
                    "delegate",
                    json!({"profile":"reader","goal":"Check the rye price."}),
                ),
                calls("browser_observe", json!({"kind":"text"})),
                says(answer),
                says(answer),
            ],
            json!({"loop_tools":["delegate"],"child_profiles":["reader"],"ceiling":pattern.response.clone().unwrap_or_default()}),
        );
        browsing_child(
            &world,
            &host,
            world.profile.ceiling.clone(),
            if allowed {
                json!(harness_records::Label::default())
            } else {
                page.clone()
            },
        );
        let mut worker = run(&mut pattern, &world);
        let result = worker.event(RESULT);
        assert!(pattern.apply(&mut worker, &result, answer));
        assert_eq!(pattern.result.as_deref(), Some(answer));
        assert_eq!(host.recorded().len(), usize::from(allowed));
        let requests = world.gateway.recorded();
        assert_eq!(requests.len(), 4);
        for request in &requests[2..] {
            assert_eq!(
                String::from_utf8_lossy(&request.body).contains(PRICE),
                allowed
            );
        }
        let db = rusqlite::Connection::open(world.store()).unwrap();
        let body: Vec<u8> = db
            .query_row(
                "SELECT body FROM event WHERE kind='run-completed' ORDER BY key LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let event: harness_records::Event = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            event.labels.unwrap().conversation.0.confidentiality,
            harness_records::Label::default().0.confidentiality
        );
    }
}

#[test]
fn a_private_job_cannot_start_a_public_browsing_child() {
    use harness_kit::browser::BrowserHost;
    let host = BrowserHost::start(SITE, |_| None).unwrap();
    let pattern = Pattern::private_key();
    let ceiling = json!({"confidentiality":[[{"user":did(1)}]],"integrity":[]});
    let world = World::new(
        vec![
            calls(
                "delegate",
                json!({"profile":"reader","goal":"Check the rye price."}),
            ),
            held(says("No access.")),
        ],
        json!({"loop_tools":["delegate"],"child_profiles":["reader"],"ceiling":ceiling}),
    );
    let public = harness_records::Label::default();
    browsing_child(&world, &host, public.clone(), json!(public));
    let _worker = pattern.start(&world, 2, 30_000);
    assert!(world.gateway.wait_for_step(1, LIMIT));
    let requests = world.gateway.recorded();
    let next = String::from_utf8_lossy(&requests[1].body);
    assert!(next.contains("within the bounds of this session"));
    assert!(!next.contains("browser_observe"));
    assert!(host.recorded().is_empty());
    // There is only the job's session. The denied delegation never ran.
    session_id(&world);
}

/// The server list contains only locators. A refused history write must
/// leave the list live for a later removal, even with no model configured.
#[test]
fn request_lists_keep_following_removals_after_home_refuses_a_write() {
    let world = World::new(vec![], json!({}));
    let mut pattern = Pattern::new();
    pattern.listing = Some("settled");
    let mut worker = pattern.start(&world, 2, 30_000);
    let settled = pattern.announcement(&mut worker, "completed");
    worker.reply(&settled, false);
    pattern.listing = Some("removed");
    worker.update(&pattern);
    let removed = pattern.announcement(&mut worker, "removed");
    assert_ne!(settled.client_event_id, removed.client_event_id);
    worker.reply(&removed, true);
    worker.stop();
    assert!(world.gateway.recorded().is_empty());
}

/// A terminal state has no next delta to trigger another write. Only a
/// settled failure allows the worker to try a fresh event.
#[test]
fn home_retries_a_refused_removal_without_another_list_update() {
    let world = World::new(vec![], json!({}));
    let mut pattern = Pattern::new();
    pattern.listing = Some("settled");
    let mut worker = pattern.start(&world, 2, 30_000);
    let older = pattern.announcement(&mut worker, "completed");
    // The removal supersedes the in-flight write even if Home refuses
    // both. Retrying completion after removal would restore the run.
    pattern.listing = Some("removed");
    worker.update(&pattern);
    worker.reply(&older, false);
    let first = pattern.announcement(&mut worker, "removed");
    worker.reply(&first, false);
    let retry = pattern.announcement(&mut worker, "removed");
    assert_ne!(first.client_event_id, retry.client_event_id);
    worker.receipt(
        &retry,
        commonfabric_core_protocol::outcome::Disposition::PlanChanged,
    );
    let after_update = pattern.announcement(&mut worker, "removed");
    assert_ne!(retry.client_event_id, after_update.client_event_id);
    worker.reply(&after_update, true);
    worker.stop();
    assert!(world.gateway.recorded().is_empty());
}

/// A disconnect before the receipt leaves the event uncertain. The next
/// subscription finds the same terminal state and recovers the same event.
#[test]
fn home_replays_an_unacknowledged_status_after_reconnecting() {
    let world = World::new(vec![], json!({}));
    let mut pattern = Pattern::new();
    pattern.listing = Some("settled");
    let mut worker = pattern.start(&world, 2, 30_000);
    let first = pattern.announcement(&mut worker, "completed");
    worker.reconnect(&pattern);
    let retry = pattern.announcement(&mut worker, "completed");
    assert_eq!(first.client_event_id, retry.client_event_id);
    assert_eq!(first.created_at_ms, retry.created_at_ms);
    worker.reply(&retry, true);
    worker.stop();
    assert!(world.gateway.recorded().is_empty());
}
