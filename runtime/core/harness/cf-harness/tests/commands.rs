//! The commands of the binary (RUN-1, RUN-2, RUN-18, RUN-21, RUN-23).

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::{os::unix::fs::PermissionsExt, process::Stdio};

use harness_kit::{binary::SUBJECT, sweep::comparable};
use serde_json::{Value, json};
use support::*;

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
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
    let errors = text(&failed.stderr);
    let failure: Value = errors
        .lines()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap();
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
fn t_run_13_an_interrupt_while_a_provider_is_opened_cancels_the_run() {
    // The interrupt arrives before the session has started its run. The
    // configuration and the profiles are read by then.
    let world = World::with_bakery(vec![held(says("Never sent."))]);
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
}

#[test]
fn t_run_1_run_and_the_protocol_on_a_socket_give_the_same_log_and_the_same_export() {
    let steps = || {
        vec![
            calls("place_order", json!({ "loaves": 2 })),
            says("The order is placed."),
        ]
    };
    let command = json!({ "command_line": { "surface": "kit", "subject": SUBJECT } });

    let one = World::with_bakery(steps());
    one.configure(&command);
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
    two.configure(&json!({ "connections": { "socket": { "desktop": {
        "commands": kit_commands(), "export_roots": [two.export_directory("")] } } } }));
    let serving = two.listen();
    let mut client = serving.connect("desktop");
    let session = client.open(None).unwrap().session;
    let part = json!({ "role": "direct-command", "text": "Order two loaves.",
                       "evidence": { "kit": { "subject": SUBJECT } } });
    client.start(&session, part, None).unwrap();
    client.after_runs(&session, 1);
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

#[test]
fn run_26_the_prompt_of_run_is_a_command_only_where_the_configuration_names_its_person() {
    let order = || [calls("place_order", json!({})), says("Done.")];
    let world = World::with_bakery([order(), order()].concat());
    let run = || world.output("run", &["--profile", "main", "Order two loaves."]);
    let effects = || world.endpoint.as_ref().unwrap().effects("place_order");
    assert_eq!(run().status.code(), Some(0));
    assert_eq!(effects(), 0);
    world.configure(&json!({ "command_line": { "surface": "kit", "subject": SUBJECT } }));
    assert_eq!(run().status.code(), Some(0));
    assert_eq!(effects(), 1);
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
fn run_21_the_homes_commands_say_whose_credentials_it_uses_and_show_none() {
    let world = World::new(vec![], json!({}));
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
