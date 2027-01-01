//! The commands of the binary (RUN-1, RUN-2, RUN-18, RUN-21, RUN-23).

#![cfg(not(target_arch = "wasm32"))]

#[path = "support/command.rs"]
mod command;
mod support;

use std::{
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    process::{Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Receiver,
    },
    time::Duration,
};

use harness_kit::{binary::SUBJECT, sweep::comparable};
use serde_json::{Value, json};
use support::*;

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Runs `run --session` with no prompt on `session`, and fails where the
/// command does not end.
fn resumed(world: &World, session: &str) -> Output {
    let mut child = world
        .command("run")
        .args(["--session", session])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let ended = harness_kit::binary::exit(&mut child, LIMIT);
    if ended.is_err() {
        child.kill().unwrap();
    }
    let output = child.wait_with_output().unwrap();
    ended.unwrap_or_else(|error| panic!("{error:?}: {}", text(&output.stderr)));
    output
}

/// The JSON object a command printed on standard error.
fn failure(output: &Output) -> Value {
    let errors = text(&output.stderr);
    errors
        .lines()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap_or_else(|| panic!("{errors}"))
}

#[test]
fn t_run_13_run_exits_with_the_status_of_its_terminal_state() {
    let refusal = json!({ "respond": { "status": {
        "code": 401, "body": { "error": { "message": "the operator's detail" } } } } });
    let world = World::new(vec![says("Hello."), refusal], json!({}));

    let completed = world.output("run", &["--profile", "main", "Say hello."]);
    assert_eq!(completed.status.code(), Some(0));
    assert_eq!(text(&completed.stdout), "Hello.\n");

    let failed = world.output("run", &["--profile", "main", "Say hello."]);
    assert_eq!(failed.status.code(), Some(1));
    assert!(failed.stdout.is_empty());
    let failure = failure(&failed);
    assert_eq!(failure["boundary"], "gateway");
    assert!(failure.get("detail").is_none());

    for arguments in [
        &["--profile", "main"][..],
        &["--profile", "other", "Say hello."],
        &["--session", "ses-none", "Say hello."],
        &["Say hello."],
        &["--fast", "Say hello."],
    ] {
        let refused = world.output("run", arguments);
        assert_eq!(refused.status.code(), Some(2), "{arguments:?}");
    }
    assert_eq!(world.gateway.recorded().len(), 2);
}

#[test]
fn t_run_13_an_interrupt_cancels_the_run_and_the_command_exits_with_three() {
    let world = World::new(vec![held(says("Never sent."))], json!({}));
    let mut child = world
        .command("run")
        .args(["--profile", "main", "Say hello."])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    assert!(world.gateway.wait_for_requests(1, LIMIT));
    let sent = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    assert_eq!(
        harness_kit::binary::exit(&mut child, LIMIT).unwrap().code(),
        Some(3)
    );
    assert!(world.gateway.wait_for_close(0, LIMIT));
}

#[test]
fn t_run_13_an_interrupt_while_the_session_is_opened_leaves_none_open() {
    // The interrupt arrives while the endpoint is asked for its health, so
    // the session is not stored yet.
    let mut script = bakery();
    script.health = Some(harness_records::Health {
        reachable: true,
        detail: None,
    });
    let world = World::with_endpoint(vec![held(says("Never sent."))], script, 300);
    let mut child = world
        .command("run")
        .args(["--profile", "main", "Say hello."])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    assert!(world.endpoint.as_ref().unwrap().wait_for_requests(1, LIMIT));
    let sent = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    assert_eq!(
        harness_kit::binary::exit(&mut child, LIMIT).unwrap().code(),
        Some(3)
    );
    let store = rusqlite::Connection::open(world.store()).unwrap();
    let statuses: Vec<String> = store
        .prepare("SELECT status FROM session")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(statuses, ["closed"]);
    assert!(world.gateway.recorded().is_empty());
}

#[test]
fn t_run_1_run_and_the_protocol_on_standard_input_give_the_same_log_and_the_same_export() {
    let steps = || {
        vec![
            calls("place_order", json!({ "loaves": 2 })),
            says("The order is placed."),
        ]
    };
    let one = World::with_bakery(steps());
    let ran = one.output("run", &["--profile", "main", "Order two loaves."]);
    assert_eq!(
        text(&ran.stdout),
        "The order is placed.\n",
        "{}",
        text(&ran.stderr)
    );
    let session = std::fs::read_dir(one.place.home().join("store"))
        .unwrap()
        .count();
    assert!(session > 0);
    let mut serving = one.serve();
    let listed = {
        // The operator's own command sees every session, and no connection
        // does, so the session's identifier is read from the store.
        let store = rusqlite::Connection::open(one.store()).unwrap();
        store
            .query_row("SELECT id FROM session", [], |row| row.get::<_, String>(0))
            .unwrap()
    };
    assert!(serving.client.get(&listed.as_str().into()).is_err());
    assert!(serving.end().success());
    let exported = one.export_directory("one");
    let status = one.output(
        "export",
        &["--session", &listed, "--to", exported.to_str().unwrap()],
    );
    assert_eq!(status.status.code(), Some(0), "{}", text(&status.stderr));

    let two = World::with_bakery(steps());
    let mut serving = two.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    let part = json!({ "role": "direct-command", "text": "Order two loaves.",
                       "evidence": { "kit": { "subject": SUBJECT } } });
    client.start(&session, part, None).unwrap();
    client.after_runs(&session, 1);
    assert_eq!(two.command_subject(), "local");
    client.raw("close", "session.close", json!({ "session": session }));
    let directory = two.export_directory("two");
    client.export(&session, &directory);

    // The two worlds differ in the addresses the kit served its endpoints
    // at, in the home's paths, and in what each surface calls its capture.
    let differing = |world: &World, session: &str| -> Vec<String> {
        let Some(endpoint) = &world.endpoint else {
            unreachable!("both worlds have an endpoint")
        };
        let mut differing = vec![
            format!("{:?}", endpoint.address())
                .trim_start_matches("Loopback(")
                .trim_end_matches(')')
                .to_owned(),
            world.profile.mounts[0].source.clone(),
            session.to_owned(),
        ];
        differing.extend(endpoint.calls().iter().map(ToString::to_string));
        differing
    };
    let without_captures = |files: harness_kit::expect::Export| -> harness_kit::expect::Export {
        files
            .into_iter()
            .map(|(name, bytes)| {
                let mut lines = Vec::new();
                for line in bytes.split(|byte| *byte == b'\n') {
                    match serde_json::from_slice::<Value>(line) {
                        Ok(mut value) => {
                            drop_evidence(&mut value);
                            lines.push(value.to_string().into_bytes());
                        }
                        Err(_) => lines.push(line.to_vec()),
                    }
                }
                (name, lines.join(&b'\n'))
            })
            .collect()
    };
    assert_eq!(
        comparable(
            &without_captures(files(&exported)),
            &differing(&one, &listed)
        ),
        comparable(
            &without_captures(files(&directory)),
            &differing(&two, session.as_str())
        )
    );
}

/// Removes what a surface states of a capture.
fn drop_evidence(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(drop_evidence),
        Value::Object(members) => {
            members.remove("evidence");
            members.values_mut().for_each(drop_evidence);
        }
        _ => {}
    }
}

#[test]
fn run_1_run_is_a_connection_of_the_harness_that_serves_the_home() {
    let world = World::new(vec![says("Hello.")], json!({}));
    let _serving = world.listen();
    let ran = world.output("run", &["--profile", "main", "Say hello."]);
    assert_eq!(text(&ran.stdout), "Hello.\n", "{}", text(&ran.stderr));
}

#[test]
fn run_25_run_starts_the_next_turn_of_a_session_of_the_harness_that_serves_the_home() {
    let world = World::new(vec![says("Hello."), says("Goodbye.")], json!({}));
    let serving = world.listen();
    let mut client = serving.connect("default");
    let session = client.open(None).unwrap().session;
    client.say(&session, "Say hello.").unwrap();
    client.after_runs(&session, 1);

    let next = world.output("run", &["--session", session.as_str(), "Say goodbye."]);
    assert_eq!(text(&next.stdout), "Goodbye.\n", "{}", text(&next.stderr));
    // A connection with an entry's secret sees the session no more for it.
    assert!(serving.connect("default").get(&session).is_err());
    let mut secret = serving.socket.clone().into_os_string();
    secret.push(".secret");
    let mode = std::fs::metadata(secret).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn run_1_run_closes_the_session_it_opened_however_its_turn_came_out() {
    let sessions = |world: &World| -> Vec<String> {
        let store = rusqlite::Connection::open(world.store()).unwrap();
        let mut query = store.prepare("SELECT status FROM session").unwrap();
        let rows = query.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    // The prompt is above the ceiling of the session, so the turn is refused.
    let world = World::new(vec![], json!({}));
    let ada = json!({ "confidentiality": [[{ "user": "did:key:z6MkAda" }]], "integrity": [] });
    world.configure(&json!({ "connections": { "standard_io": { "default_label": ada } } }));
    let ran = world.output("run", &["--profile", "main", "Say hello."]);
    assert_eq!(ran.status.code(), Some(2), "{}", text(&ran.stderr));
    assert_eq!(sessions(&world), ["closed"]);
}

#[test]
fn run_25_run_resumes_a_session_and_starts_its_next_turn() {
    let world = World::new(
        vec![held(says("Hello.")), says("Hello."), says("Goodbye.")],
        json!({}),
    );
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    serving.client.say(&session, "Say hello.").unwrap();
    assert!(world.gateway.wait_for_requests(1, LIMIT));
    serving.kill();

    let resumed = world.output("run", &["--session", session.as_str()]);
    assert_eq!(
        text(&resumed.stdout),
        "Hello.\n",
        "{}",
        text(&resumed.stderr)
    );
    let next = world.output("run", &["--session", session.as_str(), "Say goodbye."]);
    assert_eq!(text(&next.stdout), "Goodbye.\n", "{}", text(&next.stderr));
    let last = world.gateway.recorded().pop().unwrap();
    assert!(text(&last.body).contains("Say hello."));
}

/// The snapshot of a run that an earlier harness started has no count of the
/// run's request.
#[test]
fn run_25_run_resumes_a_run_whose_snapshot_has_an_earlier_revision() {
    let world = World::new(vec![held(says("Hello.")), says("Hello.")], json!({}));
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    serving.client.say(&session, "Say hello.").unwrap();
    assert!(world.gateway.wait_for_requests(1, LIMIT));
    serving.kill();
    let store = rusqlite::Connection::open(world.store()).unwrap();
    let snapshot: Vec<u8> = store
        .query_row("SELECT snapshot FROM session", [], |row| row.get(0))
        .unwrap();
    let mut snapshot: Value = serde_json::from_slice(&snapshot).unwrap();
    assert_eq!(snapshot["schema"]["revision"], 10);
    assert_eq!(snapshot.get("hops"), None);
    snapshot["schema"]["revision"] = 9.into();
    store
        .execute(
            "UPDATE session SET snapshot=?1",
            [serde_json::to_vec(&snapshot).unwrap()],
        )
        .unwrap();
    drop(store);

    let ended = resumed(&world, session.as_str());

    assert_eq!(text(&ended.stdout), "Hello.\n", "{}", text(&ended.stderr));
}

#[test]
fn run_25_run_reports_the_run_it_ended_as_interrupted() {
    let world = World::new(vec![held(says("Never sent."))], json!({}));
    world.configure(&json!({ "interrupted_runs": "fail" }));
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    serving.client.say(&session, "Say hello.").unwrap();
    assert!(world.gateway.wait_for_requests(1, LIMIT));
    serving.kill();

    let resumed = || world.output("run", &["--session", session.as_str(), "--json"]);
    let ended = resumed();
    assert_eq!(ended.status.code(), Some(1));
    let report: Value =
        serde_json::from_slice(&ended.stdout).unwrap_or_else(|_| panic!("{}", text(&ended.stderr)));
    assert_eq!(report["outcome"]["failure"]["class"], "interrupted");

    // The run has ended, so the session has none for the next command.
    let none = resumed();
    assert_eq!(none.status.code(), Some(1));
    assert!(none.stdout.is_empty());
    assert!(text(&none.stderr).contains("no run in flight"));
    assert_eq!(world.gateway.recorded().len(), 1);
}

#[test]
fn run_25_run_says_why_a_run_was_not_resumed_and_leaves_it_in_flight() {
    let mut world = World::with_bakery(vec![held(says("Never sent."))]);
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    serving.client.say(&session, "Say hello.").unwrap();
    assert!(world.gateway.wait_for_requests(1, LIMIT));
    serving.kill();
    drop(world.endpoint.take());

    let refused = || {
        let ended = resumed(&world, session.as_str());
        assert_eq!(ended.status.code(), Some(2), "{}", text(&ended.stderr));
        assert!(ended.stdout.is_empty());
        let failure = failure(&ended);
        assert_eq!(failure["boundary"], "tool");
        let message = failure["message"].as_str().unwrap();
        assert!(message.contains("was not resumed"), "{message}");
    };
    refused();
    // The run is still in flight, so the next command tries it again, in a
    // process of its own and in one that serves the home.
    refused();
    let _serving = world.listen();
    refused();
    assert_eq!(world.gateway.recorded().len(), 1);
}

#[test]
fn run_25_run_says_that_a_log_cannot_be_read_and_the_session_is_marked_failed() {
    let world = World::new(vec![held(says("Never sent."))], json!({}));
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    serving.client.say(&session, "Say hello.").unwrap();
    assert!(world.gateway.wait_for_requests(1, LIMIT));
    serving.kill();
    let store = rusqlite::Connection::open(world.store()).unwrap();
    let deleted = store
        .execute("DELETE FROM event WHERE kind = 'turn-started'", [])
        .unwrap();
    assert_eq!(deleted, 1);

    let ended = resumed(&world, session.as_str());
    assert_eq!(ended.status.code(), Some(2), "{}", text(&ended.stderr));
    let failure = failure(&ended);
    assert_eq!(failure["boundary"], "store");
    let message = failure["message"].as_str().unwrap();
    assert!(message.contains("was not resumed"), "{message}");
    let status: String = store
        .query_row("SELECT status FROM session", [], |row| row.get(0))
        .unwrap();
    assert_eq!(status, "failed");
}

#[test]
fn run_25_run_ends_when_the_store_fails_and_the_next_command_resumes_the_run() {
    let world = World::new(
        vec![held(says("Never sent.")), says("Hello."), says("Hello.")],
        json!({}),
    );
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    serving.client.say(&session, "Say hello.").unwrap();
    assert!(world.gateway.wait_for_requests(1, LIMIT));
    serving.kill();
    let store = rusqlite::Connection::open(world.store()).unwrap();
    store
        .execute_batch(
            "CREATE TRIGGER refuse_response BEFORE INSERT ON event
             WHEN NEW.kind = 'model-message' BEGIN
                 SELECT RAISE(ABORT, 'refused response');
             END;",
        )
        .unwrap();

    let failed = resumed(&world, session.as_str());
    let errors = text(&failed.stderr);
    assert_eq!(failed.status.code(), Some(1), "{errors}");
    assert!(failed.stdout.is_empty());
    assert!(
        errors.contains("stays in flight") && errors.contains("refused response"),
        "{errors}"
    );
    assert!(errors.contains(session.as_str()), "{errors}");

    store.execute_batch("DROP TRIGGER refuse_response").unwrap();
    let ended = resumed(&world, session.as_str());
    assert_eq!(text(&ended.stdout), "Hello.\n", "{}", text(&ended.stderr));
}

#[test]
fn run_23_run_reports_its_run_where_the_session_cannot_be_closed() {
    let world = World::new(vec![says("Hello."), says("Hello.")], json!({}));
    let say = || world.output("run", &["--profile", "main", "Say hello."]);
    assert_eq!(say().status.code(), Some(0));
    rusqlite::Connection::open(world.store())
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_close BEFORE INSERT ON event
             WHEN NEW.kind = 'session-closed' BEGIN
                 SELECT RAISE(ABORT, 'refused close');
             END;",
        )
        .unwrap();

    let ended = say();
    let errors = text(&ended.stderr);
    assert_eq!(text(&ended.stdout), "Hello.\n", "{errors}");
    assert_eq!(ended.status.code(), Some(1), "{errors}");
    assert!(errors.contains("could not be closed"), "{errors}");
}

/// Relays `front` to `address` until `silent` is set. Each connection after
/// that is sent to the returned receiver, and nothing on it is answered.
fn relay(front: TcpListener, address: SocketAddr, silent: Arc<AtomicBool>) -> Receiver<TcpStream> {
    let (held, holds) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for near in front.incoming() {
            let near = near.unwrap();
            if silent.load(Ordering::Acquire) {
                if held.send(near).is_err() {
                    return;
                }
                continue;
            }
            let far = TcpStream::connect(address).unwrap();
            for (mut from, mut to) in [
                (near.try_clone().unwrap(), far.try_clone().unwrap()),
                (far, near),
            ] {
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut from, &mut to);
                    let _ = to.shutdown(Shutdown::Write);
                });
            }
        }
    });
    holds
}

#[test]
fn run_25_an_interrupt_while_a_run_is_resumed_ends_the_command_at_once() {
    let mut world = World::with_bakery(vec![held(says("Never sent."))]);
    let harness_kit::http::Address::Loopback(address) = *world.endpoint.as_ref().unwrap().address()
    else {
        unreachable!("the endpoint is on the loopback interface")
    };
    let front = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut profile = serde_json::to_value(&world.profile).unwrap();
    profile["providers"][0]["source"]["tool_endpoint"]["connect"] =
        json!({ "loopback": front.local_addr().unwrap().to_string() });
    world.profile = serde_json::from_value(profile).unwrap();
    world.write_profiles();
    let silent = Arc::new(AtomicBool::new(false));
    let holds = relay(front, address, silent.clone());

    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    serving.client.say(&session, "Say hello.").unwrap();
    assert!(world.gateway.wait_for_requests(1, LIMIT));
    serving.kill();
    silent.store(true, Ordering::Release);

    let mut child = world
        .command("run")
        .args(["--session", session.as_str()])
        .spawn()
        .unwrap();
    let _held = holds.recv_timeout(LIMIT).unwrap();
    let sent = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    // The command waits ten seconds for a session that it opens itself.
    let ended = harness_kit::binary::exit(&mut child, Duration::from_secs(8));
    if ended.is_err() {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    assert_eq!(ended.unwrap().code(), Some(3));
}

#[test]
fn run_25_run_refuses_the_session_of_a_child() {
    let delegates = calls("delegate", json!({ "profile": "helper", "goal": "Help." }));
    let mut world = World::new(
        vec![delegates, held(says("Never sent.")), held(says("Helped."))],
        json!({}),
    );
    let helper = world.profile.clone();
    world.profile.loop_tools = vec![harness_records::LoopTool::Delegate];
    world.profile.child_profiles = vec!["helper".into()];
    world.write_named(&[("main", &world.profile), ("helper", &helper)]);
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    serving.client.order(&session, "Ask for help.").unwrap();
    assert!(world.gateway.wait_for_requests(2, LIMIT));
    serving.kill();
    let child: String = rusqlite::Connection::open(world.store())
        .unwrap()
        .query_row(
            "SELECT id FROM session WHERE id != ?1",
            [session.as_str()],
            |row| row.get(0),
        )
        .unwrap();

    let refused = || {
        let ended = resumed(&world, &child);
        assert_eq!(ended.status.code(), Some(2), "{}", text(&ended.stderr));
        let message = failure(&ended)["message"].to_string();
        assert!(message.contains("The session is a child"), "{message}");
    };
    refused();
    assert_eq!(world.gateway.recorded().len(), 2);
    // The process that serves the home resumes the parent, which takes the
    // child's run up.
    let _serving = world.listen();
    assert!(world.gateway.wait_for_requests(3, LIMIT));
    refused();
}

#[test]
fn run_26_a_prompt_is_a_command_with_or_without_a_running_server() {
    let order = || [calls("place_order", json!({})), says("Done.")];
    let world = World::with_bakery([order(), order()].concat());
    let run = || world.output("run", &["--profile", "main", "Order two loaves."]);
    let effects = || world.endpoint.as_ref().unwrap().effects("place_order");
    assert_eq!(run().status.code(), Some(0));
    assert_eq!(effects(), 1);
    let _serving = world.listen();
    assert_eq!(run().status.code(), Some(0));
    assert_eq!(effects(), 2);
}

#[test]
fn serve_names_the_removed_setting_before_starting() {
    for (patch, field) in [
        (json!({"surfaces": {"desk": ["Ada"]}}), "surfaces"),
        (
            json!({"command_line": {"surface":"desk","subject":"Ada"}}),
            "command_line",
        ),
        (
            json!({"connections":{"socket":{"desk":{"commands":{"desk":["Ada"]}}}}}),
            "commands",
        ),
    ] {
        let world = World::new(vec![], json!({}));
        world.configure(&patch);
        let result = world.output("serve", &["--stdio"]);
        assert!(!result.status.success());
        assert!(text(&result.stderr).contains(field), "{result:?}");
    }
}

#[test]
fn t_run_15_describe_lists_what_the_harness_has_and_sends_nothing() {
    let world = World::with_bakery(vec![]);
    let printed = world.output("describe", &[]);
    let description: Value = serde_json::from_slice(&printed.stdout).unwrap();
    for method in harness_records::METHODS {
        assert!(
            description["methods"]
                .as_array()
                .unwrap()
                .contains(&json!(method.name))
        );
    }
    assert_eq!(
        description["adapters"],
        json!(["openai-compatible", "codex"])
    );
    assert!(description.get("profile").is_none());

    let printed = world.output("describe", &["--profile", "main"]);
    let description: Value = serde_json::from_slice(&printed.stdout).unwrap();
    assert_eq!(
        description["profile"]["tools_outside_sandbox"],
        json!(["list_flavors", "place_order", "finish"])
    );
    assert_eq!(description["profile"]["tools"], json!([]));

    // A child profile is listed with its own tools, powers, and return
    // apart from its parent's (AH-CAP-2, AH-DEL-2).
    let schema = json!({ "type": "object", "required": ["flavor"] });
    let mut helper = world.profile.clone();
    helper.owes = vec![harness_records::ProfileOwed::Result {
        schema: schema.clone().into(),
        shown: None,
    }];
    helper.limits.model_requests = 3;
    let mut parent = world.profile.clone();
    parent.providers.clear();
    parent.loop_tools = vec![harness_records::LoopTool::Delegate];
    parent.child_profiles = vec!["helper".into()];
    world.write_named(&[("main", &parent), ("helper", &helper)]);
    let printed = world.output("describe", &["--profile", "main"]);
    let from_home: Value = serde_json::from_slice(&printed.stdout).unwrap();
    let described = &from_home["profile"];
    assert_eq!(described["tools_outside_sandbox"], json!(["delegate"]));
    let child = &described["child_profiles"][0];
    assert_eq!(child["name"], "helper");
    let tools = json!(["list_flavors", "place_order", "finish"]);
    assert_eq!(child["tools"], tools);
    assert_eq!(child["tools_outside_sandbox"], tools);
    assert_eq!(child["network"], json!({ "posture": "none" }));
    assert_eq!(child["limits"]["model_requests"], 3);
    assert_eq!(child["return_schema"], schema);

    // Both are described alike where a request sends them (RUN-13).
    world.write_named(&[]);
    let mut serving = world.serve();
    let sent = serving.client.raw(
        "describe",
        "describe",
        json!({ "profile": { "inline": parent }, "child_profiles": { "helper": helper } }),
    );
    assert_eq!(&sent["result"]["profile"], described, "{sent}");
    assert!(serving.end().success());

    assert!(world.gateway.recorded().is_empty());
    // Nothing was stored.
    let sessions: i64 = rusqlite::Connection::open(world.store())
        .unwrap()
        .query_row("SELECT COUNT(*) FROM session", [], |row| row.get(0))
        .unwrap();
    assert_eq!(sessions, 0);
}

#[test]
fn a_home_a_store_or_a_file_another_user_can_reach_refuses_every_command() {
    let set = |path: &std::path::Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let world = World::new(vec![], json!({}));
    world.output("describe", &["--profile", "main"]);
    let home = world.place.home().to_owned();
    for (path, exposed, private) in [
        (home.clone(), 0o755, 0o700),
        (home.join("store"), 0o750, 0o700),
        (home.join("configuration.json"), 0o666, 0o600),
        (home.join("profiles.json"), 0o644, 0o600),
    ] {
        set(&path, exposed);
        for command in [
            &["serve", "--stdio"][..],
            &["describe", "--profile", "main"],
        ] {
            let refused = world
                .command(command[0])
                .args(&command[1..])
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert_eq!(refused.status.code(), Some(1), "{}", path.display());
        }
        set(&path, private);
    }
    let served = world
        .command("serve")
        .arg("--stdio")
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(served.success());
}

#[test]
fn run_23_a_command_names_the_argument_it_cannot_use_and_exits_with_two() {
    let world = World::new(vec![], json!({}));
    for (command, arguments, problem) in [
        ("fetch", &[][..], "`fetch` is no command."),
        ("run", &["--profile"], "`--profile` takes a value."),
        (
            "run",
            &["--profile", "main", "--profile", "other", "Say hello."],
            "`--profile` is stated twice.",
        ),
        (
            "run",
            &["--profile", "main", "--profile-file", "main.json", "Hello."],
            "The command takes one of `--profile` and `--profile-file`.",
        ),
        (
            "export",
            &["--session", "ses-none"],
            "The command needs `--to`.",
        ),
        ("audit", &[], "The audit needs one export directory."),
        ("serve", &["--stdio", "--console"], "Use `serve "),
        (
            "auth",
            &["login"],
            "`auth` takes `login`, `key`, or `logout`",
        ),
    ] {
        let refused = world.output(command, arguments);
        assert_eq!(
            refused.status.code(),
            Some(2),
            "{command} {arguments:?}: {}",
            text(&refused.stderr)
        );
        assert!(refused.stdout.is_empty(), "{command} {arguments:?}");
        let errors = text(&refused.stderr);
        assert!(
            errors.starts_with(&format!("cf-harness: {problem}")),
            "{command} {arguments:?}: {errors}"
        );
    }
    assert!(world.gateway.recorded().is_empty());
}

#[test]
fn run_21_the_homes_commands_say_whose_credentials_it_uses_and_show_none() {
    let world = World::new(vec![], json!({}));
    let unnamed = world.output("auth", &["logout", "kit", "--owner", ""]);
    assert!(text(&unnamed.stderr).contains("names the credential's owner"));
    let model = world.output("models", &[]);
    assert_eq!(text(&model.stdout), "kit gpt-kit\n");
    world.configure(&json!({ "gateways": { "kit": { "credential": {
        "kind": "api-key", "variable": null, "owner": "ada" } } } }));
    assert!(text(&world.output("whoami", &[]).stdout).contains("`ada` has none in the home"));

    let key = "an-api-key-of-the-test";
    let mut child = world
        .command("auth")
        .args(["key", "kit"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), key.as_bytes()).unwrap();
    let stored = child.wait_with_output().unwrap();
    assert!(stored.status.success());
    let who = world.output("whoami", &[]);
    assert!(text(&who.stdout).contains("the API key of `ada`"));
    assert!(!text(&who.stdout).contains(key) && !text(&stored.stdout).contains(key));
    assert!(world.output("auth", &["logout", "kit"]).status.success());
    assert!(text(&world.output("whoami", &[]).stdout).contains("has none"));
    assert!(world.output("config", &["check"]).status.success());
}

#[test]
fn runner_manifest_binds_a_session_before_any_model_request() {
    let world = World::new(vec![says("One."), says("Two.")], json!({}));
    let file = world.export_directory("run-manifest.json");
    let path = file.to_str().unwrap();
    let mut manifest = json!({"source":"agent-runner","type":"cf-harness.loom-run-manifest","version":1,"cfc":{"promptConfidentiality":[]}});
    std::fs::write(&file, manifest.to_string()).unwrap();
    let first = world.output(
        "run",
        &[
            "--profile",
            "main",
            "--run-manifest",
            path,
            "--keep-open",
            "--json",
            "One",
        ],
    );
    assert!(first.status.success(), "{}", text(&first.stderr));
    let report: Value = serde_json::from_slice(&first.stdout).unwrap();
    let id = report["session"].as_str().unwrap();
    let follow = || world.output("run", &["--session", id, "--run-manifest", path, "Two"]);
    assert_eq!(text(&follow().stdout), "Two.\n");
    for extra in [
        json!({"owner":"other"}),
        json!({"source":"unknown"}),
        json!({"cfc":{"mode":"disabled"}}),
        json!({"cfc":{}}),
    ] {
        let mut bad = manifest.clone();
        bad.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        std::fs::write(&file, bad.to_string()).unwrap();
        assert!(!follow().status.success());
    }
    manifest["cfc"]["promptConfidentiality"] = json!([[{"user":"other"}]]);
    std::fs::write(&file, manifest.to_string()).unwrap();
    assert!(!follow().status.success());
    assert_eq!(world.gateway.recorded().len(), 2);
}
