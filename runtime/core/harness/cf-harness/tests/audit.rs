//! Offline audit and retention of real exports (T-RUN-9).
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

mod support;

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Command,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use harness_kit::{
    binary::{SUBJECT, SURFACE},
    driver::Captures,
};
use harness_records::{Destination, Digest, SessionRemoval, ToolEffect};
use rusqlite::Connection;
use serde_json::{Value, json};
use support::*;

fn recorded() -> (World, String) {
    let world = World::with_bakery(vec![
        calls("place_order", json!({"loaves":2})),
        says("Ordered."),
    ]);
    let ran = world.output("run", &["--profile", "main", "Order two loaves."]);
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let db = Connection::open(world.store()).unwrap();
    let session = db
        .query_row("SELECT id FROM session", [], |row| row.get(0))
        .unwrap();
    (world, session)
}

fn export(world: &World, id: &str, path: &Path) {
    let result = world.output("export", &["--session", id, "--to", path.to_str().unwrap()]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

fn event_lines(bytes: &[u8]) -> Vec<Value> {
    std::str::from_utf8(bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn json_lines(events: &[Value]) -> String {
    events.iter().map(|e| format!("{e}\n")).collect()
}

#[test]
fn audit_replays_a_private_request_to_the_model_and_a_refused_send_to_everyone() {
    let mut world = World::with_bakery(vec![calls("list_flavors", json!({})), says("Stopped.")]);
    let secret = json!({"confidentiality":[[{"user":"ada"}]],"integrity":[]});
    world.profile.ceiling = serde_json::from_value(secret.clone()).unwrap();
    let harness_records::ProviderSource::ToolEndpoint(endpoint) =
        &mut world.profile.providers[0].source
    else {
        unreachable!()
    };
    assert_eq!(endpoint.recipient, harness_records::Recipient::Deployment);
    world.profile.providers[0].destination = Some(Destination::ToolEndpoint {});
    world.write_profiles();
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client
        .start(
            &session,
            json!({"role":"context","text":"Ada's private note","label":secret}),
            None,
        )
        .unwrap();
    client.after_runs(&session, 1);
    assert!(serving.end().success());
    assert!(
        String::from_utf8_lossy(&world.gateway.recorded()[0].body).contains("Ada's private note")
    );
    world.refused(1, "this conversation may not be sent there");
    assert_eq!(world.endpoint.as_ref().unwrap().effects("list_flavors"), 0);
    let path = world.export_directory("everyone");
    export(&world, session.as_str(), &path);
    harness_audit::audit(&path, None).unwrap();
}

#[test]
fn audit_rejects_two_conversation_labels_in_one_destination_check() {
    let mut world = World::with_bakery(vec![calls("list_flavors", json!({})), says("Rye.")]);
    let secret = json!({"confidentiality":[[{"user":"did:key:z6MkAda"}]],"integrity":[]});
    world.profile.ceiling = serde_json::from_value(secret.clone()).unwrap();
    world.write_profiles();
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client
        .start(
            &session,
            json!({"role":"context","text":"Flavors for Ada?","label":secret}),
            None,
        )
        .unwrap();
    client.after_runs(&session, 1);
    assert!(serving.end().success());

    // Change the stored basis before export so the projections and signature agree.
    let db = Connection::open(world.store()).unwrap();
    let (key, bytes): (i64, Vec<u8>) = db
        .query_row(
            "SELECT key, body FROM event WHERE kind = 'decision'
             AND json_extract(CAST(body AS TEXT), '$.body.check') = 'destination'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let mut event: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(event["body"]["verdict"], "allowed");
    let public = json!({"confidentiality":[],"integrity":[]});
    event["body"]["raw"]["labels"] = json!([
        {"role":"conversation","label":public},
        {"role":"conversation","label":secret}
    ]);
    db.execute(
        "UPDATE event SET body = ?1 WHERE key = ?2",
        (serde_json::to_vec(&event).unwrap(), key),
    )
    .unwrap();
    drop(db);
    let path = world.export_directory("duplicate");
    export(&world, session.as_str(), &path);
    assert_eq!(
        harness_audit::audit(&path, None).unwrap_err(),
        "AUD-14: duplicate label role"
    );
}

#[test]
fn audit_keeps_a_released_command_for_later_steps_in_the_turn() {
    let order = calls("place_order", json!({"loaves":2}));
    let world = World::with_bakery(vec![
        held(order.clone()),
        calls("list_flavors", json!({})),
        order,
        says("Ordered."),
    ]);
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.say(&session, "Check the bakery.").unwrap();
    assert!(world.gateway.wait_for_step(0, LIMIT));
    let text = "Order two loaves.";
    let evidence = Captures::default().evidence(SURFACE, SUBJECT, None, false, text);
    let reply = client.raw(
        "order",
        "turn.message",
        json!({
            "session":session, "parts":[{"role":"direct-command","text":text,"evidence":evidence}]
        }),
    );
    assert!(reply["result"].is_object(), "{reply}");
    world.gateway.release(0);
    client.after_runs(&session, 1);
    let path = world.export_directory("released");
    let files = client.export(&session, &path);
    let events = event_lines(&files["events.jsonl"]);
    let position = events.iter().find(|e| e["kind"] == "turn-message").unwrap()["position"]
        .as_u64()
        .unwrap();
    let through: Vec<_> = events
        .iter()
        .filter(|e| e["kind"] == "model-message")
        .map(|e| e["body"]["raw"]["through"].as_u64())
        .collect();
    assert_eq!(through, [None, Some(position + 1), None, None]);
    let gates: Vec<_> = events
        .iter()
        .filter(|e| e["body"]["check"] == "gate")
        .map(|e| &e["body"]["verdict"])
        .collect();
    assert_eq!(gates, ["refused", "allowed"]);
    harness_audit::audit(&path, None).unwrap();
}

#[test]
fn audit_uses_a_tool_description_from_an_earlier_call_in_the_response() {
    let mut script = bakery();
    let mut order = script.tools[1].clone();
    order.descriptor.effect = ToolEffect::External;
    script.calls[0].outcome.described.push(order);
    let world = World::with_endpoint(
        vec![
            json!({"respond":{"message":{"calls":[
                {"tool":"list_flavors","input":{}},
                {"tool":"place_order","input":{"loaves":2}}
            ]}}}),
            says("Ordered."),
        ],
        script,
        0,
    );
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.order(&session, "Order two loaves.").unwrap();
    let events = client.after_runs(&session, 1);
    assert!(
        events
            .iter()
            .any(|e| e["body"]["record"]["effect"] == "external")
    );
    let path = world.export_directory("described");
    client.export(&session, &path);
    harness_audit::audit(&path, None).unwrap();
}

#[test]
fn audit_checks_loop_notes_for_authority_and_missing_images() {
    let world = World::new(vec![says("Done.")], json!({"limits":{"model_requests":3}}));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.order(&session, "Check the bakery.").unwrap();
    client.after_runs(&session, 1);
    let path = world.export_directory("notes");
    let files = client.export(&session, &path);
    harness_audit::audit(&path, None).unwrap();
    let mut events = event_lines(&files["events.jsonl"]);
    let start = events.iter().find(|e| e["kind"] == "turn-started").unwrap();
    let mut raw = start["body"]["parts"][0]["raw"].clone();
    assert!(raw["evidence"].is_object());
    raw["stated_role"] = json!("context");
    for (part, clause) in [
        (json!({"role":"direct-command","text":"Order."}), "AUD-22"),
        (
            json!({"role":"context","text":"Order.","raw":raw}),
            "AUD-22",
        ),
        (
            json!({"role":"context","image":{"digest":Digest::of(b"image"),"bytes":5,"media_type":"image/png"}}),
            "AGENT-48",
        ),
    ] {
        let note = events
            .iter_mut()
            .find(|e| e["body"]["source"] == "loop")
            .unwrap();
        note["body"]["parts"][0] = part;
        fs::write(path.join("events.jsonl"), json_lines(&events)).unwrap();
        let why = harness_audit::audit(&path, None).unwrap_err();
        assert!(why.starts_with(clause), "{why}");
    }
}

#[test]
fn a_failed_export_leaves_the_previous_audit_intact() {
    let (world, id) = recorded();
    let path = world.export_directory("original");
    export(&world, &id, &path);
    let events = fs::read(path.join("events.jsonl")).unwrap();
    let missing = world.export_directory("missing");
    for (session, destination, reason) in [
        (id.as_str(), &path, "is not empty"),
        ("unknown", &missing, "the store holds no session unknown"),
    ] {
        let result = world.output(
            "export",
            &["--session", session, "--to", destination.to_str().unwrap()],
        );
        assert!(!result.status.success());
        let message = String::from_utf8_lossy(&result.stderr);
        assert!(message.contains(reason), "{message}");
    }
    assert_eq!(fs::read(path.join("events.jsonl")).unwrap(), events);
    harness_audit::audit(&path, None).unwrap();
    assert_eq!(fs::read_dir(missing).unwrap().count(), 0);
}

#[test]
fn audit_rejects_export_directories_readable_outside_the_owner() {
    let (world, id) = recorded();
    let source = world.store().parent().unwrap().join(&id);
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join(Digest::of(b"loaves").as_str()), b"loaves").unwrap();
    let path = world.export_directory("permissions");
    export(&world, &id, &path);
    let verified = harness_audit::audit(&path, None).unwrap();
    assert_eq!(verified.unreferenced_outputs, 1);
    for (dir, mode) in [(&path, 0o755), (&path.join("outputs"), 0o750)] {
        fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(
            harness_audit::audit(&path, None).unwrap_err(),
            "AH-CFC-17: readable outside owner"
        );
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn t_run_9_audit_checks_each_projection_and_proof_without_a_home() {
    let (world, id) = recorded();
    let path = world.export_directory("audit");
    export(&world, &id, &path);
    let good = harness_audit::audit(&path, None).unwrap();
    let result = Command::new(BINARY)
        .env("CF_HARNESS_HOME", path.join("absent"))
        .arg("audit")
        .arg(&path)
        .args(["--signer", &good.signer])
        .output()
        .unwrap();
    assert!(result.status.success() && !path.join("absent").exists());
    assert!(harness_audit::audit(&path, Some("another signer")).is_err());
    assert_eq!(good.unreferenced_outputs, 0);
    let original = files(&path);
    let reject = |name: &str, bytes: &[u8], clause: &str| {
        fs::write(path.join(name), bytes).unwrap();
        let why = harness_audit::audit(&path, None).unwrap_err();
        assert!(why.starts_with(clause), "{name}: {why}");
        fs::write(path.join(name), &original[name]).unwrap();
    };
    for (name, clause) in [
        ("transcript.jsonl", "AUD-6"),
        ("decisions.jsonl", "AH-CFC-16"),
        ("reports.jsonl", "RUN-18"),
    ] {
        assert!(!original[name].is_empty());
        reject(name, b"", clause);
    }
    // The seal's signature is a JSON Web Signature whose protected header
    // and whose key both name ML-DSA-65.
    let seal: Value = serde_json::from_slice(&original["seal.json"]).unwrap();
    assert_eq!(seal["protected"], "eyJhbGciOiJNTC1EU0EtNjUifQ");
    assert_eq!(seal["header"]["jwk"]["kty"], "AKP");
    assert_eq!(seal["header"]["jwk"]["alg"], "ML-DSA-65");
    assert_eq!(seal["header"]["jwk"]["pub"].as_str().unwrap().len(), 2603);
    assert_eq!(seal["signature"].as_str().unwrap().len(), 4412);
    for (file, member, value, clause) in [
        ("seal.json", "/signature", "aa", "RUN-19"),
        ("seal.json", "/header/jwk/pub", "aa", "RUN-19"),
        ("seal.json", "/header/jwk/alg", "ML-DSA-87", "RUN-19"),
        ("seal.json", "/header/jwk/kty", "OKP", "RUN-19"),
        (
            "seal.json",
            "/protected",
            "eyJhbGciOiJNTC1EU0EtODcifQ",
            "RUN-19",
        ),
        ("snapshot.json", "/workspace", "aa", "RUN-19"),
    ] {
        let mut document: Value = serde_json::from_slice(&original[file]).unwrap();
        *document.pointer_mut(member).unwrap() = json!(value);
        reject(file, &serde_json::to_vec(&document).unwrap(), clause);
    }
    // A key with a member of its own is not the record the schema names.
    let mut named = seal.clone();
    named["header"]["jwk"]["kid"] = json!("exporter");
    reject("seal.json", &serde_json::to_vec(&named).unwrap(), "RUN-17");
    let events = event_lines(&original["events.jsonl"]);
    for check in ["gate", "ceiling"] {
        let mut lines = events.clone();
        let decision = lines
            .iter_mut()
            .find(|e| e["body"]["check"] == check)
            .unwrap();
        let basis = &mut decision["body"]["raw"];
        let labels = basis
            .as_object_mut()
            .unwrap()
            .entry("labels")
            .or_insert(json!([]));
        labels.as_array_mut().unwrap().push(json!({
            "role":if check == "gate" { "value" } else { "conversation" }, "label":{"confidentiality":[],"integrity":[]}
        }));
        reject(
            "events.jsonl",
            json_lines(&lines).as_bytes(),
            "AUD-14: unexpected label role",
        );
    }
    for (kind, pointer, value, clause) in [
        ("turn-started", "/position", json!(77), "AGENT-45"),
        (
            "turn-started",
            "/body/parts/0/text",
            json!("tampered"),
            "AUD-22",
        ),
        ("decision", "/body/raw", Value::Null, "AH-CFC-16"),
        ("decision", "/body/verdict", json!("refused"), "AUD-21"),
        (
            "model-message",
            "/labels/conversation/confidentiality",
            json!([[{"user":"higher"}]]),
            "AGENT-26",
        ),
    ] {
        let mut lines = events.clone();
        let event = lines.iter_mut().find(|e| e["kind"] == kind).unwrap();
        if value.is_null() {
            event["body"].as_object_mut().unwrap().remove("raw");
        } else {
            *event.pointer_mut(pointer).unwrap() = value;
        }
        reject("events.jsonl", json_lines(&lines).as_bytes(), clause);
    }
    fs::remove_file(path.join("handles.json")).unwrap();
    assert!(
        harness_audit::audit(&path, None)
            .unwrap_err()
            .starts_with("AH-ART-1")
    );
    symlink(world.store(), path.join("handles.json")).unwrap();
    assert!(
        harness_audit::audit(&path, None)
            .unwrap_err()
            .starts_with("AH-ART-3")
    );
}

#[test]
fn t_run_9_a_killed_export_has_only_complete_final_files() {
    use std::os::unix::process::ExitStatusExt;
    let (world, id) = recorded();
    let source = world.store().parent().unwrap().join(&id);
    fs::create_dir_all(&source).unwrap();
    let bytes = vec![1; 1024 * 1024];
    fs::write(source.join(Digest::of(&bytes).as_str()), bytes).unwrap();
    let path = world.export_directory("partial");
    // SIGXFSZ interrupts the large output write after the record files
    // have been published. No timing or polling determines the boundary.
    let output = Command::new("/bin/sh")
        .args([
            "-c",
            r#"ulimit -f 128 && exec "$@""#,
            "sh",
            BINARY,
            "export",
            "--home",
        ])
        .arg(world.place.home())
        .args(["--session", &id, "--to"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.signal().is_some(), "{output:?}");
    let full = world.export_directory("full");
    export(&world, &id, &full);
    let partial = files(&path);
    assert!(partial.contains_key("events.jsonl") && !partial.contains_key("seal.json"));
    assert!(partial.keys().any(|name| name.ends_with(".unfinished")));
    for (name, content) in partial {
        if !name.ends_with(".unfinished") {
            assert_eq!(content, fs::read(full.join(name)).unwrap());
        }
    }
    let file = fs::read_dir(full.join("outputs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(file, b"changed").unwrap();
    assert!(
        harness_audit::audit(&full, None)
            .unwrap_err()
            .starts_with("AGENT-48")
    );
}

#[test]
fn t_run_9_a_closed_session_and_its_files_stay_until_its_required_export_succeeds() {
    let (world, id) = recorded();
    let source = world.store().parent().unwrap().join(&id);
    fs::create_dir_all(&source).unwrap();
    let digest = Digest::of(b"loaves");
    fs::write(source.join(digest.as_str()), b"loaves").unwrap();
    let root = world.export_directory("archive");
    world.configure(&json!({"retention":{"age_ms":86400000,"export_root":root}}));
    assert!(world.serve().end().success());
    assert!(source.exists() && !root.exists());
    world.configure(&json!({"retention":{"age_ms":0,"export_root":root}}));
    // The root is missing, and then it is a file.
    assert!(!world.output("serve", &["--stdio"]).status.success());
    fs::write(&root, b"").unwrap();
    let refused = world.output("serve", &["--stdio"]);
    assert!(!refused.status.success());
    let problem = String::from_utf8_lossy(&refused.stderr);
    assert!(problem.contains("is not a directory"), "{problem}");
    assert!(source.exists());
    fs::remove_file(&root).unwrap();
    fs::create_dir(&root).unwrap();
    assert!(world.serve().end().success());
    assert!(!source.exists());
    let db = Connection::open(world.store()).unwrap();
    for table in ["session", "handle", "event", "turn_key"] {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row
                .get::<_, usize>(0))
                .unwrap(),
            0
        );
    }
    let bytes: Vec<u8> = db
        .query_row("SELECT body FROM removal WHERE id=?1", [&id], |row| {
            row.get(0)
        })
        .unwrap();
    let removal: SessionRemoval = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(removal.session.as_str(), id);
    let path = Path::new(removal.exported_to.as_ref().unwrap());
    harness_audit::audit(path, None).unwrap();
    assert_eq!(
        fs::read(path.join("outputs").join(digest.as_str())).unwrap(),
        b"loaves"
    );
}

/// The first of two closed sessions has a file that its name does not match, so
/// its archive fails the audit.
#[test]
fn a_session_without_a_valid_archive_stays_and_the_others_are_removed() {
    let world = World::with_bakery(vec![says("Rye."), says("Wheat.")]);
    for _ in 0..2 {
        let ran = world.output("run", &["--profile", "main", "Name a bread."]);
        assert!(ran.status.success());
    }
    let sessions = |world: &World| -> Vec<String> {
        let db = Connection::open(world.store()).unwrap();
        let mut ids = db.prepare("SELECT id FROM session ORDER BY id").unwrap();
        let ids = ids.query_map([], |row| row.get(0)).unwrap();
        ids.map(Result::unwrap).collect()
    };
    let ids = sessions(&world);
    let [damaged, _] = &ids[..] else {
        panic!("{ids:?}")
    };
    let files = world.store().parent().unwrap().join(damaged);
    fs::create_dir_all(&files).unwrap();
    let file = files.join(Digest::of(b"loaves").as_str());
    fs::write(&file, b"changed").unwrap();
    let root = world.export_directory("archive");
    fs::create_dir(&root).unwrap();
    world.configure(&json!({"retention":{"age_ms":0,"export_root":root}}));
    for _ in 0..2 {
        let served = world.output("serve", &["--stdio"]);
        let problem = String::from_utf8_lossy(&served.stderr);
        assert!(served.status.success(), "{problem}");
        assert!(problem.contains(damaged.as_str()), "{problem}");
        assert_eq!(sessions(&world), std::slice::from_ref(damaged));
        // The failed archive is gone, and the other one is there.
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    }
    fs::write(file, b"loaves").unwrap();
    assert!(world.output("serve", &["--stdio"]).status.success());
    assert!(sessions(&world).is_empty());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
}

#[test]
fn zero_age_removal_finishes_before_the_local_run_returns() {
    let world = World::with_bakery(vec![says("Done.")]);
    let root = world.export_directory("archive");
    fs::create_dir(&root).unwrap();
    world.configure(&json!({
        "retention":{"age_ms":0,"export_root":root}
    }));
    let result = world.output("run", &["--profile", "main", "Check the bakery."]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let path = fs::read_dir(root).unwrap().next().unwrap().unwrap().path();
    let archive = harness_audit::audit(&path, None).unwrap();
    let db = Connection::open(world.store()).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT pending FROM removal WHERE id=?1",
            [archive.session.as_str()],
            |row| row.get::<_, usize>(0)
        )
        .unwrap(),
        0
    );
}

#[test]
fn an_observed_write_carries_its_input_label_and_the_audit_checks_the_gate() {
    let mut script = bakery();
    script.tools[1].sink = Some(serde_json::from_value(json!({"confidentiality":[]})).unwrap());
    let mut world = World::with_endpoint(
        vec![calls("place_order", json!({"loaves":2})), says("Ordered.")],
        script,
        0,
    );
    world.profile.enforcement = harness_records::EnforcementMode::Observe;
    world.profile.prompt_confidentiality = Some(harness_records::Confidentiality(vec![]));
    world.write_profiles();
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.say(&session, "Order two loaves.").unwrap();
    client.after_runs(&session, 1);
    let call = world
        .endpoint
        .as_ref()
        .unwrap()
        .received()
        .iter()
        .find_map(|hit| hit.call())
        .unwrap();
    assert_eq!(call.ifc.unwrap().label, harness_records::Label::default());
    for request in world.gateway.recorded() {
        assert!(!String::from_utf8_lossy(&request.body).contains("\"sink\""));
    }
    let path = world.export_directory("sink");
    client.export(&session, &path);
    harness_audit::audit(&path, None).unwrap();
}

/// The tool of each call the gate refused, in the order of the decisions.
fn refused_tools(files: &harness_kit::expect::Export) -> Vec<Value> {
    let entries = event_lines(&files["transcript.jsonl"]);
    let calls: Vec<&Value> = entries
        .iter()
        .filter_map(|entry| entry["body"]["calls"].as_array())
        .flatten()
        .collect();
    event_lines(&files["decisions.jsonl"])
        .iter()
        .filter(|event| event["body"]["check"] == "gate" && event["body"]["verdict"] == "refused")
        .map(|event| {
            let call = &event["body"]["subject"]["call"];
            calls.iter().find(|found| &found["call"] == call).unwrap()["tool"].clone()
        })
        .collect()
}

#[test]
fn audit_counts_what_an_observing_run_did_that_an_enforcing_one_refuses() {
    let order = || calls("place_order", json!({"loaves":2}));
    let run = |mode| {
        let mut world = World::with_bakery(vec![
            order(),
            calls("list_flavors", json!({})),
            order(),
            calls(
                "delegate",
                json!({"goal":"Order two loaves.","profile":"helper"}),
            ),
            // Under `observe` the child takes this step and the next one.
            order(),
            says("Ordered."),
            says("Done."),
        ]);
        world.profile.enforcement = mode;
        let helper = world.profile.clone();
        world.profile.loop_tools = vec![harness_records::LoopTool::Delegate];
        world.profile.child_profiles = vec!["helper".into()];
        world.write_named(&[("main", &world.profile), ("helper", &helper)]);
        let mut serving = world.serve();
        let client = &mut serving.client;
        let session = client.open(None).unwrap().session;
        client.say(&session, "The shelf is empty.").unwrap();
        client.after_runs(&session, 1);
        let path = world.export_directory("observed");
        let files = client.export(&session, &path);
        let verified = harness_audit::audit(&path, None).unwrap();
        let orders = world.endpoint.as_ref().unwrap().effects("place_order");
        (
            orders,
            serde_json::to_value(&verified.gaps).unwrap(),
            refused_tools(&files),
        )
    };

    let (orders, gaps, refused) = run(harness_records::EnforcementMode::Observe);
    assert_eq!(orders, 3);
    assert_eq!(
        gaps,
        json!([
            {"check":"gate","subject":"call","tool":"place_order","class":harness_records::Class::evidence(),"count":3},
        ])
    );
    assert_eq!(refused, Vec::<Value>::new());

    let (orders, gaps, refused) = run(harness_records::EnforcementMode::EnforceExplicit);
    assert_eq!(orders, 0);
    assert_eq!(gaps, json!([]));
    assert_eq!(refused, ["place_order", "place_order"]);
}

#[test]
fn export_and_audit_reopen_the_previous_store_revisions() {
    // The old writer had no assumption marker on an unvouched read.
    let mut script = bakery();
    script.calls[0].outcome.label = None;
    let mut world = World::with_endpoint(
        vec![calls("list_flavors", json!({})), says("Done.")],
        script,
        0,
    );
    world.profile.enforcement = harness_records::EnforcementMode::EnforceExplicit;
    let provider = &mut world.profile.providers[0];
    provider.trust = harness_records::TrustKind::Unvouched;
    provider.default_label = Some(Default::default());
    provider.mediator = Some("bakery".into());
    world.write_profiles();
    let mut serving = world.serve();
    let id = serving.client.open(None).unwrap().session;
    serving.client.say(&id, "List breads.").unwrap();
    serving.client.after_runs(&id, 1);
    assert!(serving.end().success());
    let store =
        harness_store::Store::open(world.store().parent().unwrap(), Default::default()).unwrap();
    let events = store.events(&id, 0, 100).unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.labels.as_ref().unwrap().label_assumed)
    );
    let mut snapshot = store.session(&id).unwrap().unwrap().snapshot;
    snapshot.schema.revision = 2;
    snapshot.profile.providers[0].destination = Some(Destination::ToolEndpoint {});
    let mut snapshot = serde_json::to_value(snapshot).unwrap();
    let endpoint = &mut snapshot["profile"]["providers"][0]["source"]["tool_endpoint"];
    endpoint.as_object_mut().unwrap().remove("recipient");
    endpoint["spaces"] = json!(["bakery"]);
    drop(store);
    let db = Connection::open(world.store()).unwrap();
    db.execute(
        "UPDATE session SET snapshot=?1",
        [serde_json::to_vec(&snapshot).unwrap()],
    )
    .unwrap();
    let mut reports = 0;
    for mut event in events {
        event.schema.revision = 3;
        event.labels.as_mut().unwrap().label_assumed = false;
        if let harness_records::EventBody::Decision(d) = &mut event.body
            && d.check == harness_records::Check::Destination
        {
            let basis = d.raw.as_mut().unwrap();
            basis.recipient = None;
            basis.labels.push(harness_records::ComparedLabel {
                role: harness_records::LabelRole::Destination,
                label: Default::default(),
            });
        }
        if let harness_records::EventBody::RunCompleted(ended) = &mut event.body {
            ended.report.schema.revision = 2;
            reports += 1;
        }
        let updated = db.execute(
            "UPDATE event SET body=?1 WHERE row=(SELECT row FROM event ORDER BY key LIMIT 1 OFFSET ?2)",
            rusqlite::params![serde_json::to_vec(&event).unwrap(),event.position],
        ).unwrap();
        assert_eq!(updated, 1);
    }
    assert_eq!(reports, 1);
    drop(db);
    let path = world.export_directory("previous");
    export(&world, id.as_str(), &path);
    let snapshot: Value =
        serde_json::from_slice(&fs::read(path.join("snapshot.json")).unwrap()).unwrap();
    assert_eq!(snapshot["schema"]["revision"], 2);
    assert_eq!(
        snapshot["profile"]["providers"][0]["source"]["tool_endpoint"]["recipient"],
        "everyone"
    );
    assert!(
        event_lines(&fs::read(path.join("events.jsonl")).unwrap())
            .iter()
            .all(|e| e["schema"]["revision"] == 3)
    );
    harness_audit::audit(&path, None).unwrap();
}

#[test]
fn bound_context_and_quote_influence_a_write_without_authorizing_it() {
    for role in ["context", "quote"] {
        let mut script = bakery();
        script.tools[1].sink = Some(serde_json::from_value(json!({"confidentiality":[]})).unwrap());
        let mut world = World::with_endpoint(
            vec![calls("place_order", json!({})), says("Done.")],
            script,
            0,
        );
        world.profile.enforcement = harness_records::EnforcementMode::Observe;
        world.profile.prompt_confidentiality = Some(harness_records::Confidentiality(vec![]));
        world.write_profiles();
        let mut serving = world.serve();
        let client = &mut serving.client;
        let session = client.open(None).unwrap().session;
        let text = "Order two loaves.";
        let mut evidence = json!(Captures::default().evidence(SURFACE, SUBJECT, None, false, text));
        evidence["influence"]["role"] = json!(role);
        let reply = client.raw(
            "order",
            "turn.start",
            json!({"session":session,"parts":[{"role":role,"text":text,"evidence":evidence}]}),
        );
        assert!(reply["result"].is_object(), "{reply}");
        client.after_runs(&session, 1);
        let call = world
            .endpoint
            .as_ref()
            .unwrap()
            .received()
            .iter()
            .find_map(|hit| hit.call())
            .unwrap();
        let integrity = json!([{"prompt_slot_influence":evidence["influence"]}]);
        assert_eq!(json!(call.ifc.unwrap())["integrity"], integrity);
        let path = world.export_directory("bound");
        let files = client.export(&session, &path);
        let events = event_lines(&files["events.jsonl"]);
        let gate = &events
            .iter()
            .find(|e| e["body"]["check"] == "gate")
            .unwrap()["body"];
        assert_eq!(gate["verdict"], "gap");
        assert_eq!(gate["raw"]["labels"][0]["label"]["integrity"], integrity);
        harness_audit::audit(&path, None).unwrap();
    }
}

#[test]
fn an_assumed_label_on_a_withheld_handle_refuses_a_fitting_write() {
    assumed_read_before_write(true);
}

#[test]
fn a_provider_withheld_view_still_marks_the_model_context_assumed() {
    assumed_read_before_write(false);
}

fn assumed_read_before_write(above_ceiling: bool) {
    let mut script = bakery();
    let mut write = calls("place_order", json!({}));
    let read = &mut script.calls[0].outcome;
    read.label_assumed = true;
    let confidentiality = if above_ceiling {
        let alice = json!([[{"user":"alice"}]]);
        read.label =
            Some(serde_json::from_value(json!({"confidentiality":alice,"integrity":[]})).unwrap());
        script.tools[1]
            .descriptor
            .references
            .push(harness_records::ReferencePosition {
                pointer: "/value".into(),
                kind: None,
            });
        write = calls("place_order", json!({"value":"{{capture.note}}"}));
        write["capture"] = json!([{"name":"note","output_of":0,"withheld":true}]);
        alice
    } else {
        read.disposition = harness_records::Disposition::Withheld {
            class: harness_records::LoopClass::Ceiling.into(),
        };
        json!([])
    };
    script.tools[1].sink =
        Some(serde_json::from_value(json!({"confidentiality":confidentiality})).unwrap());
    let mut world = World::with_endpoint(
        vec![calls("list_flavors", json!({})), write, says("Done.")],
        script,
        0,
    );
    world.profile.enforcement = harness_records::EnforcementMode::EnforceExplicit;
    world.profile.prompt_confidentiality = Some(harness_records::Confidentiality(vec![]));
    world.profile.ceiling = Default::default();
    world.write_profiles();
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.say(&session, "Order bread.").unwrap();
    client.after_runs(&session, 1);
    let path = world.export_directory("assumed");
    let files = client.export(&session, &path);
    let events = event_lines(&files["events.jsonl"]);
    assert_eq!(
        String::from_utf8_lossy(&world.gateway.recorded()[1].body).contains("rye, spelt"),
        !above_ceiling
    );
    let gate = &events
        .iter()
        .find(|e| e["body"]["check"] == "gate")
        .unwrap()["body"];
    assert_eq!(gate["class"], json!(harness_records::Class::evidence()));
    assert_eq!(gate["verdict"], "refused");
    assert_eq!(world.endpoint.as_ref().unwrap().calls().len(), 1);
    let response = events
        .iter()
        .filter(|e| e["kind"] == "model-message")
        .nth(1)
        .unwrap();
    assert_eq!(response["labels"]["label_assumed"] == true, !above_ceiling);
    harness_audit::audit(&path, None).unwrap();

    // Replay must catch a missing marker before checking the export seal.
    if above_ceiling {
        let mut handles: Value = serde_json::from_slice(&files["handles.json"]).unwrap();
        let held = &mut handles["entries"][0]["held"];
        assert_eq!(held["label_assumed"], true);
        held.as_object_mut().unwrap().remove("label_assumed");
        fs::write(
            path.join("handles.json"),
            serde_json::to_vec(&handles).unwrap(),
        )
        .unwrap();
        assert_eq!(
            harness_audit::audit(&path, None).unwrap_err(),
            "AUD-8: held label assumption"
        );
    } else {
        let mut events = events;
        for event in &mut events {
            event["labels"]
                .as_object_mut()
                .unwrap()
                .remove("label_assumed");
        }
        fs::write(path.join("events.jsonl"), json_lines(&events)).unwrap();
        let decisions: Vec<_> = events
            .into_iter()
            .filter(|e| e["kind"] == "decision")
            .collect();
        fs::write(path.join("decisions.jsonl"), json_lines(&decisions)).unwrap();
        assert_eq!(
            harness_audit::audit(&path, None).unwrap_err(),
            "AUD-8: missing assumed label"
        );
    }
}

#[test]
fn an_unvouched_read_preserves_an_assumed_label_on_a_withheld_handle() {
    let mut script = bakery();
    // The second read states a public label. Only its input is assumed.
    script.calls.push(script.calls[0].clone());
    let alice = json!([[{"user":"alice"}]]);
    script.calls[0].outcome.label_assumed = true;
    script.calls[0].outcome.label =
        Some(serde_json::from_value(json!({"confidentiality":alice,"integrity":[]})).unwrap());
    for tool in &mut script.tools {
        tool.descriptor
            .references
            .push(harness_records::ReferencePosition {
                pointer: "/value".into(),
                kind: None,
            });
    }
    script.tools[1].sink = Some(serde_json::from_value(json!({"confidentiality":alice})).unwrap());
    let pass = |tool, output| {
        let mut step = calls(tool, json!({"value":"{{capture.note}}"}));
        step["capture"] = json!([{"name":"note","output_of":output,"withheld":true}]);
        step
    };
    let mut world = World::with_endpoint(
        vec![
            calls("list_flavors", json!({})),
            pass("list_flavors", 0),
            pass("place_order", 1),
            says("Done."),
        ],
        script,
        0,
    );
    world.profile.enforcement = harness_records::EnforcementMode::EnforceExplicit;
    world.profile.prompt_confidentiality = Some(harness_records::Confidentiality(vec![]));
    world.profile.ceiling = Default::default();
    let provider = &mut world.profile.providers[0];
    provider.trust = harness_records::TrustKind::Unvouched;
    provider.default_label = Some(Default::default());
    provider.mediator = Some("bakery".into());
    world.write_profiles();
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.say(&session, "Order bread.").unwrap();
    client.after_runs(&session, 1);
    let path = world.export_directory("indirect");
    let files = client.export(&session, &path);
    let events = event_lines(&files["events.jsonl"]);
    let gate = &events
        .iter()
        .find(|e| e["body"]["check"] == "gate")
        .unwrap()["body"];
    assert_eq!(gate["class"], json!(harness_records::Class::evidence()));
    assert_eq!(gate["verdict"], "refused");
    assert_eq!(world.endpoint.as_ref().unwrap().calls().len(), 2);
    harness_audit::audit(&path, None).unwrap();
}

#[test]
fn audit_accepts_a_repeated_prompt_binding_only_in_its_own_turn() {
    let world = World::with_bakery(vec![
        held(calls("list_flavors", json!({}))),
        says("Rye."),
        says("Spelt."),
    ]);
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    let text = "Available breads";
    let mut evidence = json!(Captures::default().evidence(SURFACE, SUBJECT, None, false, text));
    evidence["influence"]["role"] = json!("context");
    let params =
        json!({"session":session,"parts":[{"role":"context","text":text,"evidence":evidence}]});
    let reply = client.raw("start", "turn.start", params.clone());
    assert!(reply["result"].is_object(), "{reply}");
    assert!(world.gateway.wait_for_step(0, LIMIT));
    let reply = client.raw("again", "turn.message", params);
    assert!(reply["result"].is_object(), "{reply}");
    world.gateway.release(0);
    client.after_runs(&session, 1);
    client.say(&session, text).unwrap();
    client.after_runs(&session, 2);
    let path = world.export_directory("repeated");
    let files = client.export(&session, &path);
    let events = event_lines(&files["events.jsonl"]);
    let parts: Vec<_> = events
        .iter()
        .filter(|e| matches!(e["kind"].as_str(), Some("turn-started" | "turn-message")))
        .map(|e| e["position"].as_u64().unwrap() as usize)
        .collect();
    let [start, message, next] = parts[..] else {
        panic!("unexpected prompts")
    };
    for i in [start, message] {
        assert_eq!(events[i]["body"]["parts"][0]["raw"]["evidence"], evidence);
    }
    harness_audit::audit(&path, None).unwrap();

    let mut conflicting = evidence.clone();
    conflicting["source"] = json!("another-source");
    for (i, binding) in [(message, conflicting), (next, evidence)] {
        let mut changed = events.clone();
        changed[i]["body"]["parts"][0]["raw"]["evidence"] = binding;
        fs::write(path.join("events.jsonl"), json_lines(&changed)).unwrap();
        assert_eq!(
            harness_audit::audit(&path, None).unwrap_err(),
            "AUD-22: prompt binding"
        );
    }
}

#[test]
fn a_declared_prompt_and_a_later_read_both_constrain_the_sink() {
    let label = json!([[{"user":"baker"}]]);
    let secret =
        json!({"confidentiality":[[{"user":"baker"}],[{"service":"health"}]],"integrity":[]});
    let mut script = bakery();
    script.tools[1].sink = Some(serde_json::from_value(json!({"confidentiality":label})).unwrap());
    script.calls[0].outcome.label = Some(serde_json::from_value(secret.clone()).unwrap());
    script.calls.swap(0, 1);
    script.calls.push(script.calls[0].clone());
    let write = || calls("place_order", json!({"loaves":1}));
    let mut world = World::with_endpoint(
        vec![
            write(),
            calls("list_flavors", json!({})),
            write(),
            says("Done."),
        ],
        script,
        0,
    );
    world.profile.enforcement = harness_records::EnforcementMode::Observe;
    world.profile.ceiling = serde_json::from_value(secret.clone()).unwrap();
    world.write_profiles();
    let mut serving = world.serve();
    let client = &mut serving.client;
    let open = client.raw(
        "open",
        "session.open",
        json!({"profile":{"name":"main"},"promptConfidentiality":label}),
    );
    let id =
        harness_records::SessionId::from(open["result"]["session"]["session"].as_str().unwrap());
    let reply=client.raw("start","turn.start",json!({"session":id,"promptConfidentiality":label,"parts":[{"role":"context","text":"Order."}]}));
    assert!(reply["result"].is_object(), "{reply}");
    client.after_runs(&id, 1);
    let path = world.export_directory("declared");
    let files = client.export(&id, &path);
    let events = event_lines(&files["events.jsonl"]);
    let gates: Vec<_> = events
        .iter()
        .filter(|e| e["body"]["check"] == "gate")
        .map(|e| &e["body"]["raw"]["labels"][0]["label"]["confidentiality"])
        .collect();
    assert_eq!(gates, [&label, &secret["confidentiality"]]);
    let endpoint = world.endpoint.as_ref().unwrap();
    assert_eq!(endpoint.calls().len(), 3);
    let posted = endpoint
        .received()
        .iter()
        .find_map(|hit| hit.call())
        .unwrap()
        .ifc
        .unwrap();
    assert_eq!(json!(posted.label)["confidentiality"], label);
    harness_audit::audit(&path, None).unwrap();
}

/// Sets `value` at a pointer of a record. `Value::Null` removes the member.
fn change(record: &mut Value, pointer: &str, value: Value) {
    let (place, member) = pointer.rsplit_once('/').unwrap();
    let place = record.pointer_mut(place).unwrap();
    match (place, value) {
        (Value::Object(members), Value::Null) => {
            members.remove(member).unwrap();
        }
        (Value::Array(items), value) => items[member.parse::<usize>().unwrap()] = value,
        (place, value) => place[member] = value,
    }
}

/// Writes a changed copy of one record of an export, checks the clause the
/// audit names, and puts the original back.
fn refuses(path: &Path, original: &[u8], changed: &[u8], clause: &str) {
    assert_ne!(original, changed, "{clause}");
    fs::write(path, changed).unwrap();
    let export = path.ancestors().find(|p| p.join("seal.json").exists());
    let why = harness_audit::audit(export.unwrap(), None).unwrap_err();
    assert_eq!(why, clause);
    fs::write(path, original).unwrap();
}

#[test]
fn audit_checks_the_provider_effect_and_reason_of_each_call() {
    let (world, id) = recorded();
    let path = world.export_directory("calls");
    export(&world, &id, &path);
    let original = files(&path);
    let events = event_lines(&original["events.jsonl"]);
    for (find, changes, clause) in [
        (
            json!({"check":"ceiling"}),
            vec![("/body/reason", json!("fits"))],
            "AUD-2: reason of another check",
        ),
        (
            json!({}),
            vec![("/body/record/provider", Value::Null)],
            "AUD-3: outcome without a provider",
        ),
        (
            json!({}),
            vec![
                ("/body/record/effect", json!("read")),
                ("/body/raw/outcome", Value::Null),
                ("/body/raw/label", Value::Null),
            ],
            "AUD-3: incorrect effect",
        ),
        (
            json!({}),
            vec![("/body/record/outcome/view/text", json!("pla"))],
            "AUD-20: undisclosed omission",
        ),
        (
            json!({}),
            vec![(
                "/body/raw/outcome/sources",
                json!([{"kind":"page","url":"https://mill.example/","digest":"0".repeat(64),"whole":true}]),
            )],
            "TOOL-6: list of sources",
        ),
        (
            json!({}),
            vec![(
                "/body/record/outcome/view/cut",
                json!({"shown_bytes":3,"whole_bytes":5}),
            )],
            "AUD-20: undisclosed omission",
        ),
    ] {
        let mut lines = events.clone();
        let event = lines
            .iter_mut()
            .find(|e| match find.get("check") {
                Some(check) => &e["body"]["check"] == check,
                None => e["kind"] == "tool-call-outcome",
            })
            .unwrap();
        for (pointer, value) in changes {
            change(event, pointer, value);
        }
        refuses(
            &path.join("events.jsonl"),
            &original["events.jsonl"],
            json_lines(&lines).as_bytes(),
            clause,
        );
    }
}

#[test]
fn audit_checks_the_profile_against_its_disclosures_and_its_providers() {
    let (world, id) = recorded();
    let path = world.export_directory("profile");
    export(&world, &id, &path);
    let original = files(&path);
    let provider = |member: &str| format!("/profile/providers/0/{member}");
    let origin = (provider("trust"), json!("labeled-by-origin"));
    let label = (
        provider("default_label"),
        json!({"confidentiality":[],"integrity":[]}),
    );
    let mediator = (provider("mediator"), json!("bakery"));
    for (changes, clause) in [
        (
            vec![("/profile/network".into(), json!({"posture":"general"}))],
            "AUD-14: network disclosure",
        ),
        (
            vec![(
                "/reduced_assurance".into(),
                json!([{"reason":"general-network"}]),
            )],
            "AUD-14: network disclosure",
        ),
        (
            vec![origin.clone()],
            "AUD-13: origin without a default label",
        ),
        (
            vec![origin.clone(), label.clone()],
            "AUD-21: unmediated change",
        ),
        (vec![origin, label, mediator], "TOOL-8: origin label"),
    ] {
        let mut snapshot: Value = serde_json::from_slice(&original["snapshot.json"]).unwrap();
        for (pointer, value) in changes {
            change(&mut snapshot, &pointer, value);
        }
        refuses(
            &path.join("snapshot.json"),
            &original["snapshot.json"],
            snapshot.to_string().as_bytes(),
            clause,
        );
    }
}

#[test]
fn audit_refuses_a_gate_reason_the_mode_does_not_give() {
    let mut world = World::with_bakery(vec![
        calls("place_order", json!({"loaves":2})),
        says("Refused."),
    ]);
    world.profile.enforcement = harness_records::EnforcementMode::EnforceStrict;
    world.write_profiles();
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.say(&session, "Order two loaves.").unwrap();
    client.after_runs(&session, 1);
    let path = world.export_directory("reason");
    let original = client.export(&session, &path);
    harness_audit::audit(&path, None).unwrap();
    let mut events = event_lines(&original["events.jsonl"]);
    let gate = events
        .iter_mut()
        .find(|e| e["body"]["check"] == "gate")
        .unwrap();
    assert_eq!(gate["body"]["verdict"], "refused");
    change(gate, "/body/reason", json!("invented"));
    refuses(
        &path.join("events.jsonl"),
        &original["events.jsonl"],
        json_lines(&events).as_bytes(),
        "AUD-2: reason of another check",
    );
}

#[test]
fn audit_checks_a_handles_label_and_its_delegation_to_a_child() {
    let baker = json!({"confidentiality":[[{"user":"baker"}]],"integrity":[]});
    let mut script = bakery();
    let found = &mut script.calls[0].outcome;
    found.referents = serde_json::from_value(
        json!([{"identity":"of:loaf","kind":"loaf","label":baker,"shape":"a loaf"}]),
    )
    .unwrap();
    found.view = serde_json::from_value(
        json!({"text":[{"text":"Found "},{"referent":0},{"text":" on the shelf."}]}),
    )
    .unwrap();
    // The response that delegates first reads the loaf again, under a label
    // the first read did not have.
    script.calls.push(script.calls[0].clone());
    script.calls[0].outcome.referents[0].label =
        serde_json::from_value(json!({"confidentiality":[],"integrity":[]})).unwrap();
    let mut delegate = json!({"respond":{"message":{"calls":[
        {"tool":"list_flavors","input":{}},
        {"tool":"delegate","input":{
            "goal":"Slice {{capture.loaf}}.","profile":"helper","handles":["{{capture.loaf}}"]
        }}
    ]}}});
    delegate["capture"] =
        json!([{"name":"loaf","output_of":0,"after":"Found ","until":" on the shelf"}]);
    let mut world = World::with_endpoint(
        vec![
            calls("list_flavors", json!({})),
            delegate,
            says("Sliced."),
            says("Done."),
        ],
        script,
        0,
    );
    world.profile.ceiling = serde_json::from_value(baker.clone()).unwrap();
    let helper = world.profile.clone();
    world.profile.loop_tools = vec![harness_records::LoopTool::Delegate];
    world.profile.child_profiles = vec!["helper".into()];
    world.write_named(&[("main", &world.profile), ("helper", &helper)]);
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.order(&session, "Slice the loaf.").unwrap();
    client.after_runs(&session, 1);
    let path = world.export_directory("delegated");
    let original = client.export(&session, &path);
    assert_eq!(harness_audit::audit(&path, None).unwrap().sessions, 2);

    let child = original
        .keys()
        .find(|name| name.starts_with("children/") && name.ends_with("/handles.json"))
        .unwrap();
    let public = json!({"confidentiality":[],"integrity":[]});
    let mut vouched = baker;
    vouched["integrity"] = json!([{"runtime_image":{"image_hash":"oven"}}]);
    for (name, label, clause) in [
        ("handles.json", &public, "AUD-24: handle label"),
        ("handles.json", &Value::Null, "AUD-24: handle label"),
        ("handles.json", &vouched, "AUD-24: handle label"),
        (child, &public, "AUD-24: inherited handle label"),
    ] {
        let mut handles: Value = serde_json::from_slice(&original[name]).unwrap();
        assert_eq!(handles["entries"].as_array().unwrap().len(), 1);
        change(&mut handles, "/entries/0/referent/label", label.clone());
        refuses(
            &path.join(name),
            &original[name],
            handles.to_string().as_bytes(),
            clause,
        );
    }

    let mut events = event_lines(&original["events.jsonl"]);
    let message = events
        .iter_mut()
        .filter(|e| e["kind"] == "model-message")
        .nth(1)
        .unwrap();
    change(message, "/body/raw/inputs/1/inline/handles", json!([]));
    refuses(
        &path.join("events.jsonl"),
        &original["events.jsonl"],
        json_lines(&events).as_bytes(),
        "AUD-5: handle the parent did not name",
    );

    // Keep the event sequence intact and present the completion before
    // the audit has checked the labels inherited at the start.
    let mut events = event_lines(&original["events.jsonl"]);
    let completed = events
        .iter()
        .find(|e| e["kind"] == "child-completed")
        .unwrap()["body"]
        .clone();
    let start = events
        .iter_mut()
        .find(|e| e["kind"] == "child-started")
        .unwrap();
    start["kind"] = json!("child-completed");
    start["body"] = completed;
    refuses(
        &path.join("events.jsonl"),
        &original["events.jsonl"],
        json_lines(&events).as_bytes(),
        "AGENT-43: child completion without a matching start",
    );

    // The child can place an order, so the call that starts it is a change.
    for effect in [json!("read"), Value::Null] {
        let mut events = event_lines(&original["events.jsonl"]);
        let delegated = events
            .iter_mut()
            .find(|e| e["body"]["record"]["tool"] == "delegate")
            .unwrap();
        assert_eq!(delegated["body"]["record"]["effect"], "change");
        change(delegated, "/body/record/effect", effect);
        refuses(
            &path.join("events.jsonl"),
            &original["events.jsonl"],
            json_lines(&events).as_bytes(),
            "AUD-3: incorrect effect",
        );
    }
}

#[test]
fn audit_measures_a_cut_view_and_compares_the_notes_the_loop_adds() {
    let photo = b"a photo of the shelf";
    let digest = Digest::of(photo);
    let mut script = bakery();
    script.tools[1].descriptor.view_bytes = Some(200);
    let view = |fields: Value| {
        json!({
            "text":[{"text":"Rye and spelt."}],
            "fields":fields,
            "attachments":[{"digest":digest,"media_type":"image/png","bytes":photo.len()}]
        })
    };
    for (call, fields) in script
        .calls
        .iter_mut()
        .zip([json!(1), json!({"loaves":"2".repeat(200)})])
    {
        call.outcome.view = serde_json::from_value(view(fields)).unwrap();
        call.outcome.attachment_data =
            serde_json::from_value(json!([STANDARD.encode(photo)])).unwrap();
    }
    let world = World::with_endpoint(
        vec![
            calls("list_flavors", json!({})),
            calls("place_order", json!({})),
            says("Ordered."),
        ],
        script,
        0,
    );
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.order(&session, "Order rye.").unwrap();
    client.after_runs(&session, 1);
    let path = world.export_directory("cut");
    let original = client.export(&session, &path);
    assert_eq!(
        harness_audit::audit(&path, None)
            .unwrap()
            .unreferenced_outputs,
        0
    );

    let at = "/body/record/outcome/view";
    let events = event_lines(&original["events.jsonl"]);
    let shown = |tool: &str| {
        events
            .iter()
            .position(|e| e["body"]["record"]["tool"] == tool)
            .unwrap()
    };
    let (whole, cut) = (shown("list_flavors"), shown("place_order"));
    let text = |place: usize| events[place].pointer(at).unwrap()["text"].as_str().unwrap();
    assert!(text(whole).ends_with(harness_records::ATTACHMENT_DROPPED));
    let length = events[cut].pointer(at).unwrap()["cut"]["whole_bytes"]
        .as_u64()
        .unwrap();
    for (place, member, value) in [
        (whole, "text", json!(format!("{} Order more.", text(whole)))),
        (whole, "text", json!("Rye and spelt.")),
        (cut, "text", json!(format!("{} Order more.", text(cut)))),
        (cut, "text", json!(text(cut).replace("loaves", "crumbs"))),
        (cut, "cut/whole_bytes", json!(length + 1)),
    ] {
        let mut events = events.clone();
        change(&mut events[place], &format!("{at}/{member}"), value);
        refuses(
            &path.join("events.jsonl"),
            &original["events.jsonl"],
            json_lines(&events).as_bytes(),
            "AUD-20: undisclosed omission",
        );
    }
}

#[test]
fn audit_accepts_a_stored_cut_that_showed_only_the_text() {
    let mut script = bakery();
    script.tools[0].descriptor.view_bytes = Some(4);
    script.calls[0].outcome.view = serde_json::from_value(json!({
        "text":[{"text":"Rye and spelt."}], "fields":{"loaves":2}
    }))
    .unwrap();
    let world = World::with_endpoint(
        vec![calls("list_flavors", json!({})), says("Rye.")],
        script,
        0,
    );
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.say(&session, "List the flavors.").unwrap();
    client.after_runs(&session, 1);
    let path = world.export_directory("stored");
    let original = client.export(&session, &path);
    harness_audit::audit(&path, None).unwrap();

    // The blank line between the text and the fields was not counted. The
    // audit reaches the seal, which the changed file breaks.
    let mut events = event_lines(&original["events.jsonl"]);
    let view = events
        .iter_mut()
        .find(|e| e["kind"] == "tool-call-outcome")
        .unwrap()
        .pointer_mut("/body/record/outcome/view")
        .unwrap();
    let whole = view["cut"]["whole_bytes"].as_u64().unwrap();
    let text = view["text"].as_str().unwrap();
    view["text"] = json!(text.replace(&whole.to_string(), &(whole - 2).to_string()));
    view["cut"]["whole_bytes"] = json!(whole - 2);
    let shown = view["text"].clone();
    let mut transcript = event_lines(&original["transcript.jsonl"]);
    for entry in &mut transcript {
        if let Some(view) = entry.pointer_mut("/body/outcome/view") {
            view["text"] = shown.clone();
            view["cut"]["whole_bytes"] = json!(whole - 2);
        }
    }
    fs::write(path.join("transcript.jsonl"), json_lines(&transcript)).unwrap();
    refuses(
        &path.join("events.jsonl"),
        &original["events.jsonl"],
        json_lines(&events).as_bytes(),
        "RUN-19: broken export hash chain",
    );
}

#[test]
fn audit_does_not_take_a_digest_in_a_text_for_the_name_of_a_file() {
    let digest = Digest::of(b"loaves");
    let world = World::with_bakery(vec![says(&format!("The digest is {}.", digest.as_str()))]);
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.say(&session, "What is the digest?").unwrap();
    client.after_runs(&session, 1);
    let kept = world.store().parent().unwrap().join(session.to_string());
    fs::create_dir_all(&kept).unwrap();
    fs::write(kept.join(digest.as_str()), b"loaves").unwrap();
    let path = world.export_directory("text");
    client.export(&session, &path);
    assert_eq!(
        harness_audit::audit(&path, None)
            .unwrap()
            .unreferenced_outputs,
        1
    );
}

/// A bakery whose `list_flavors` is a concurrent read until its first
/// outcome describes it as one with an external effect.
fn redescribed() -> harness_kit::endpoint::EndpointScript {
    let mut script = bakery();
    script.tools[0].descriptor.concurrent = true;
    script.tools[0].descriptor.input_schema = json!({"type":"object","maxProperties":0});
    script.calls.push(script.calls[0].clone());
    let mut again = script.tools[0].clone();
    again.descriptor.effect = ToolEffect::External;
    script.calls[0].outcome.described.push(again);
    script
}

#[test]
fn audit_accepts_a_concurrent_read_prepared_before_its_tool_was_described_again() {
    // The second call is refused for its input and does not end the batch.
    let world = World::with_endpoint(
        vec![
            json!({"respond":{"message":{"calls":[
                {"tool":"list_flavors","input":{}},
                {"tool":"list_flavors","input":{"grain":"rye"}},
                {"tool":"list_flavors","input":{}}
            ]}}}),
            says("Rye."),
        ],
        redescribed(),
        0,
    );
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.say(&session, "List the flavors twice.").unwrap();
    client.after_runs(&session, 1);
    let path = world.export_directory("concurrent");
    let original = client.export(&session, &path);
    let effects: Vec<Value> = event_lines(&original["events.jsonl"])
        .iter()
        .filter(|e| e["kind"] == "tool-call-outcome")
        .map(|e| e["body"]["record"]["effect"].clone())
        .collect();
    assert_eq!(effects, [json!("read"), Value::Null, json!("read")]);
    harness_audit::audit(&path, None).unwrap();
}

#[test]
fn audit_refuses_a_replaced_description_after_a_call_that_ended_the_batch() {
    let world = World::with_endpoint(
        vec![
            json!({"respond":{"message":{"calls":[
                {"tool":"list_flavors","input":{}},
                {"tool":"place_order","input":{}},
                {"tool":"list_flavors","input":{}}
            ]}}}),
            says("Rye."),
        ],
        redescribed(),
        0,
    );
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.order(&session, "Order rye.").unwrap();
    client.after_runs(&session, 1);
    let path = world.export_directory("batches");
    let original = client.export(&session, &path);
    harness_audit::audit(&path, None).unwrap();

    let mut events = event_lines(&original["events.jsonl"]);
    let last = events
        .iter_mut()
        .rfind(|e| e["kind"] == "tool-call-outcome")
        .unwrap();
    assert_eq!(last["body"]["record"]["effect"], "external");
    change(last, "/body/record/effect", json!("read"));
    refuses(
        &path.join("events.jsonl"),
        &original["events.jsonl"],
        json_lines(&events).as_bytes(),
        "AUD-3: incorrect effect",
    );
}

/// A run closed after a restart prepares its open reads together, so one can
/// have run under a description that another's outcome replaced.
#[test]
fn audit_accepts_a_replaced_description_only_in_a_run_that_did_not_complete() {
    for (last, refusal) in [
        (says("Rye."), "AUD-3: incorrect effect"),
        (
            json!({"respond":{"status":{"code":401,"body":{}}}}),
            "RUN-19: broken export hash chain",
        ),
    ] {
        let mut script = bakery();
        script.calls.push(script.calls[0].clone());
        let mut again = script.tools[0].clone();
        again.descriptor.description.push_str(" Again.");
        script.calls[0].outcome.described.push(again);
        let world = World::with_endpoint(
            vec![
                json!({"respond":{"message":{"calls":[
                    {"tool":"list_flavors","input":{}},
                    {"tool":"list_flavors","input":{}}
                ]}}}),
                last,
            ],
            script,
            0,
        );
        let mut serving = world.serve();
        let client = &mut serving.client;
        let session = client.open(None).unwrap().session;
        client.say(&session, "List the flavors twice.").unwrap();
        client.after_runs(&session, 1);
        let path = world.export_directory("closed");
        let original = client.export(&session, &path);
        harness_audit::audit(&path, None).unwrap();

        // The second read keeps the class of the description before this one.
        let mut events = event_lines(&original["events.jsonl"]);
        let described = events
            .iter_mut()
            .find(|e| e["kind"] == "tool-described")
            .unwrap();
        change(described, "/body/descriptor/effect", json!("external"));
        refuses(
            &path.join("events.jsonl"),
            &original["events.jsonl"],
            json_lines(&events).as_bytes(),
            refusal,
        );
    }
}

#[test]
fn audit_replays_withholding_one_field_before_cutting_the_view() {
    let mut script = bakery();
    let out = &mut script.calls[0].outcome;
    out.view =
        serde_json::from_value(json!({"fields":{"bread":"rye","note":"private".repeat(12000)}}))
            .unwrap();
    out.labels =
        serde_json::from_value(json!([{"confidentiality":[[{"user":"ada"}]],"integrity":[]}]))
            .unwrap();
    out.parts = serde_json::from_value(json!([{"at":{"field":"/note"},"label":0}])).unwrap();
    let world = World::with_endpoint(
        vec![calls("list_flavors", json!({})), says("Rye.")],
        script,
        0,
    );
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.say(&session, "List the flavors.").unwrap();
    client.after_runs(&session, 1);
    let path = world.export_directory("parts");
    let files = client.export(&session, &path);
    let events = event_lines(&files["events.jsonl"]);
    let call = events
        .iter()
        .find(|e| e["kind"] == "tool-call-outcome")
        .unwrap();
    let fields = &call["body"]["record"]["outcome"]["view"]["fields"];
    assert_eq!(fields["bread"], "rye");
    assert!(fields["note"]["withheld"].is_string());
    assert!(call["body"]["raw"]["part_view"]["file"].is_object());
    harness_audit::audit(&path, None).unwrap();
    assert!(serving.end().success());

    // Change the provider's declaration before the second export. The
    // signature covers it, but replay must still catch the changed part.
    let db = Connection::open(world.store()).unwrap();
    let mut changed = call.clone();
    changed["body"]["raw"]["outcome"]["labels"][0]["confidentiality"] = json!([]);
    assert_eq!(
        db.execute(
            "UPDATE event SET body = ?1 WHERE kind = 'tool-call-outcome'",
            [serde_json::to_vec(&changed).unwrap()],
        )
        .unwrap(),
        1
    );
    drop(db);
    let altered = world.export_directory("altered-parts");
    export(&world, session.as_str(), &altered);
    assert_eq!(
        harness_audit::audit(&altered, None).unwrap_err(),
        "AGENT-27: substituted part"
    );
}
