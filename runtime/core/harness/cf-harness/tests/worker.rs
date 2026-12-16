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

fn run(pattern: &mut Pattern, world: &World) -> Worker {
    let mut worker = pattern.start(world, 2, 10_000);
    let event = worker.event(CLAIM);
    assert!(pattern.apply(&mut worker, &event, ""));
    worker
}

#[test]
fn t_run_1_a_pattern_job_and_run_have_the_same_events_and_export() {
    let mut pattern = Pattern::new();
    pattern.authored = false;
    let job = World::new(vec![says("done")], json!({}));
    let mut worker = run(&mut pattern, &job);
    let event = worker.event(RESULT);
    assert!(pattern.apply(&mut worker, &event, "done"));
    drop(worker);

    let batch = World::new(vec![says("done")], json!({}));
    assert!(
        batch
            .output("run", &["--profile", "main", PROMPT])
            .status
            .success()
    );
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

#[test]
fn t_run_12_two_delegates_race_then_only_the_claimant_renews_and_submits() {
    let mut pattern = Pattern::new();
    let first = World::new(
        vec![
            held(calls("submit_result", json!({"result":"rye"}))),
            says("finished"),
        ],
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
    let done = a.event(RESULT);
    assert!(pattern.apply(&mut a, &done, "rye"));
    b.update(&pattern);
    assert_eq!(pattern.history.len(), 1);
    assert_eq!(pattern.result.as_deref(), Some("rye"));
    assert!(second.gateway.recorded().is_empty());
}

#[test]
fn t_run_12_only_the_authors_prompt_can_change_an_order() {
    for authored in [true, false] {
        let mut pattern = Pattern::new();
        pattern.window = 1;
        pattern.requester = 4;
        pattern.authored = authored;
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
        assert_eq!(
            world.endpoint.as_ref().unwrap().effects("place_order"),
            usize::from(authored)
        );
    }
}

#[test]
fn t_run_12_an_unanswered_renewal_expires_and_a_second_worker_takes_over() {
    let mut pattern = Pattern::new();
    let first = World::with_bakery(vec![held(calls("place_order", json!({})))]);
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
    assert_eq!(first.endpoint.as_ref().unwrap().effects("place_order"), 0);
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
    let world = World::with_bakery(vec![held(calls("place_order", json!({})))]);
    let mut worker = pattern.start(&world, 2, 4000);
    let claim = worker.event(CLAIM);
    assert!(pattern.apply(&mut worker, &claim, ""));
    assert!(world.gateway.wait_for_step(0, LIMIT));
    let renew = worker.event(RENEW);
    worker.reply(&renew, false);
    assert!(world.gateway.wait_for_close(0, LIMIT));
    assert!(pattern.holds(2));
    world.gateway.release(0);
    assert_eq!(world.endpoint.as_ref().unwrap().effects("place_order"), 0);
}

#[test]
fn t_run_12_restart_replays_an_unacknowledged_result_without_a_model_call() {
    let mut pattern = Pattern::new();
    let world = World::new(vec![says("done")], json!({}));
    let mut a = run(&mut pattern, &world);
    let sent = a.event(RESULT);
    drop(a);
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
