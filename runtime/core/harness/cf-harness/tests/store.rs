//! A store that was changed, and one that another process holds (RUN-5,
//! RUN-16, RUN-25).

#![cfg(not(target_arch = "wasm32"))]

mod support;

use harness_records::SessionId;
use rusqlite::Connection;
use serde_json::{Value, json};
use support::*;

/// A session with one turn behind it, in a store no process holds.
fn stored(world: &World) -> SessionId {
    let mut serving = world.serve();
    let session = serving.client.open(Some("job")).unwrap().session;
    serving.client.say(&session, "Say hello.").unwrap();
    serving.client.after_runs(&session, 1);
    assert!(serving.end().success());
    session
}

fn snapshot(world: &World, change: impl FnOnce(&mut Value)) {
    let store = Connection::open(world.store()).unwrap();
    let held: Vec<u8> = store
        .query_row("SELECT snapshot FROM session", [], |row| row.get(0))
        .unwrap();
    let mut snapshot = serde_json::from_slice(&held).unwrap();
    change(&mut snapshot);
    store
        .execute(
            "UPDATE session SET snapshot = ?1",
            [snapshot.to_string().into_bytes()],
        )
        .unwrap();
}

#[test]
fn t_run_5_a_session_whose_snapshot_was_changed_is_refused_and_sends_no_request() {
    let changes: [fn(&mut Value); 5] = [
        |snapshot| snapshot["workspace"] = json!("/elsewhere"),
        |snapshot| snapshot["credential"]["owner"] = json!("somebody"),
        |snapshot| snapshot["profile"]["mounts"][0]["source"] = json!("/"),
        |snapshot| snapshot["model"]["format"] = json!("chat-completions"),
        |snapshot| snapshot["profile"]["enforcement"] = json!("observe"),
    ];
    for change in changes {
        let world = World::new(vec![says("Hello."), says("Again.")], json!({}));
        let session = stored(&world);
        snapshot(&world, change);

        let mut serving = world.serve();
        serving.client.connect(None, &["job"]).unwrap();
        let refused = serving.client.say(&session, "Say it again.").unwrap_err();

        assert_eq!(refused.class.as_str(), "configuration");
        assert_eq!(world.gateway.recorded().len(), 1);
    }
}

#[test]
fn t_run_5_a_log_with_an_event_missing_marks_its_session_failed_and_resumes_nothing() {
    let world = World::new(
        vec![says("Hello."), held(says("Never sent.")), says("Hello.")],
        json!({}),
    );
    let mut serving = world.serve();
    let session = serving.client.open(Some("job")).unwrap().session;
    serving.client.say(&session, "Say hello.").unwrap();
    serving.client.after_runs(&session, 1);
    serving.client.say(&session, "Say it again.").unwrap();
    assert!(world.gateway.wait_for_requests(2, LIMIT));
    serving.kill();
    Connection::open(world.store())
        .unwrap()
        .execute("DELETE FROM event WHERE kind = 'model-message'", [])
        .unwrap();

    let mut serving = world.serve();
    let client = &mut serving.client;
    client.connect(None, &["job"]).unwrap();
    assert!(client.say(&session, "Go on.").is_err());
    assert_eq!(
        client.get(&session).unwrap().status,
        harness_records::SessionStatus::Failed
    );
    assert_eq!(world.gateway.recorded().len(), 2);
    // The store's other sessions go on.
    let other = client.open(None).unwrap().session;
    client.say(&other, "Say hello.").unwrap();
    client.after_runs(&other, 1);
}

#[test]
fn run_5_a_session_is_refused_where_the_configurations_profile_has_changed() {
    let mut world = World::new(vec![says("Hello.")], json!({}));
    let session = stored(&world);
    world.profile.working_directory = "/workspace/deep".into();
    world.write_profiles();
    let mut serving = world.serve();
    serving.client.connect(None, &["job"]).unwrap();
    let refused = serving.client.say(&session, "Again.").unwrap_err();
    assert_eq!(refused.class.as_str(), "configuration");
}

#[test]
fn run_13_a_session_opened_from_a_profile_its_caller_sent_is_restored_with_its_secret() {
    let world = World::with_bakery(vec![
        says("Hello."),
        calls("list_flavors", json!({})),
        says("Rye."),
    ]);
    let mut serving = world.serve();
    let profile = serde_json::to_value(&world.profile).unwrap();
    let opened = serving.client.raw(
        "open",
        "session.open",
        json!({ "profile": { "inline": profile }, "idempotency_key": "job" }),
    );
    let session: SessionId = opened["result"]["session"]["session"]
        .as_str()
        .unwrap()
        .into();
    serving.client.say(&session, "Say hello.").unwrap();
    serving.client.after_runs(&session, 1);
    assert!(serving.end().success());

    let mut serving = world.serve();
    let client = &mut serving.client;
    client.connect(None, &["job"]).unwrap();
    client.say(&session, "Which flavors are there?").unwrap();
    client.after_runs(&session, 2);
    assert_eq!(world.endpoint.as_ref().unwrap().effects("list_flavors"), 1);

    // T-TOOL-10: the secret is in no request of the model, no message, and
    // no file of the export, which holds its digest.
    let secret = bakery().secret;
    let directory = world.export_directory("one");
    let export = client.export(&session, &directory);
    for (file, bytes) in &export {
        assert!(!String::from_utf8_lossy(bytes).contains(&secret), "{file}");
    }
    let digest = harness_records::Digest::of(secret.as_bytes());
    assert!(String::from_utf8_lossy(&export["snapshot.json"]).contains(digest.as_str()));
    for request in world.gateway.recorded() {
        assert!(!String::from_utf8_lossy(&request.body).contains(&secret));
    }
    for message in client.connection.received() {
        assert!(!message.to_string().contains(&secret));
    }
    // The file of what the caller sent ends with the session.
    let sent = world
        .place
        .home()
        .join(format!("sent-profiles/{session}.json"));
    assert!(sent.exists());
    client.raw("close", "session.close", json!({ "session": session }));
    assert!(!sent.exists());
}

#[test]
fn run_16_one_process_holds_the_store() {
    let world = World::new(vec![], json!({}));
    let mut serving = world.serve();
    serving.client.open(None).unwrap();
    let second = world.output("serve", &["--stdio"]);
    assert_eq!(second.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&second.stderr).contains("another process holds the store"));
}

#[test]
fn t_run_5_a_snapshot_changed_to_name_another_owner_with_a_stored_key_is_refused() {
    let world = World::new(vec![says("Hello."), says("Again.")], json!({}));
    world.configure(&json!({ "gateways": { "kit": { "credential": null } } }));
    world.configure(&json!({ "gateways": { "kit": { "credential":
        { "kind": "api-key", "owner": "ada" } } } }));
    for owner in ["ada", "bea"] {
        store_key(&world, owner, &format!("the-kits-key-of-{owner}"));
    }
    let session = stored(&world);
    // A key that its owner replaced is still the owner's.
    store_key(&world, "ada", "the-kits-second-key-of-ada");
    let mut serving = world.serve();
    serving.client.connect(None, &["job"]).unwrap();
    serving.client.say(&session, "Say it again.").unwrap();
    serving.client.after_runs(&session, 2);
    assert!(serving.end().success());

    snapshot(&world, |snapshot| {
        snapshot["credential"]["owner"] = json!("bea");
    });
    let mut serving = world.serve();
    serving.client.connect(None, &["job"]).unwrap();
    let refused = serving.client.say(&session, "Once more.").unwrap_err();

    assert_eq!(refused.class.as_str(), "configuration");
    assert_eq!(refused.field.as_deref(), Some("credential"));
    assert_eq!(world.gateway.recorded().len(), 2);
}

#[test]
fn run_25_a_run_whose_session_is_refused_a_restore_fails_and_names_what_differs() {
    type Change = (&'static str, fn(&mut Value));
    let changes: [Change; 5] = [
        ("workspace", |snapshot| {
            snapshot["workspace"] = json!("/a-value-of-the-snapshot");
        }),
        ("credential", |snapshot| {
            snapshot["credential"]["owner"] = json!("a-value-of-the-snapshot");
        }),
        ("mounts", |snapshot| {
            snapshot["profile"]["mounts"][0]["source"] = json!("/a-value-of-the-snapshot");
            snapshot["workspace"] = json!("/a-value-of-the-snapshot");
        }),
        ("enforcement", |snapshot| {
            snapshot["profile"]["enforcement"] = json!("observe");
        }),
        ("tools", |snapshot| {
            snapshot["providers"][0]["tools"][0]["title"] = json!("a-value-of-the-snapshot");
        }),
    ];
    for (field, change) in changes {
        let world = World::with_bakery(vec![held(says("Never sent."))]);
        let mut serving = world.serve();
        let session = serving.client.open(Some("job")).unwrap().session;
        serving.client.say(&session, "Say hello.").unwrap();
        assert!(world.gateway.wait_for_requests(1, LIMIT));
        serving.kill();
        snapshot(&world, change);

        let mut serving = world.serve();
        let client = &mut serving.client;
        client.connect(None, &["job"]).unwrap();
        let events = client.after_runs(&session, 1);

        let failure = &events.last().unwrap()["body"]["report"]["outcome"]["failure"];
        assert_eq!(failure["class"], "interrupted", "{field}: {failure}");
        assert!(failure["message"].as_str().unwrap().contains(field));
        assert!(!failure.to_string().contains("a-value-of"), "{failure}");
        assert_eq!(
            client.say(&session, "Again.").unwrap_err().class.as_str(),
            "configuration"
        );
        assert_eq!(world.gateway.recorded().len(), 1);
    }
}
