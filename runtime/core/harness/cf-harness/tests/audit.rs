//! Offline audit and retention of real exports (T-RUN-9).
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

mod support;

use std::{fs, os::unix::fs::symlink, path::Path, process::Command};

use harness_records::{Digest, SessionRemoval};
use rusqlite::Connection;
use serde_json::{Value, json};
use support::*;

fn recorded() -> (World, String) {
    let world = World::with_bakery(vec![
        calls("place_order", json!({"loaves":2})),
        says("Ordered."),
    ]);
    world.configure(
        &json!({"command_line":{"surface":"kit","subject":harness_kit::binary::SUBJECT}}),
    );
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
    for (file, field, clause) in [
        ("seal.json", "proof", "RUN-19"),
        ("snapshot.json", "workspace", "RUN-19"),
    ] {
        let mut document: Value = serde_json::from_slice(&original[file]).unwrap();
        document[field] = json!("aa");
        reject(file, &serde_json::to_vec(&document).unwrap(), clause);
    }
    let events = String::from_utf8(original["events.jsonl"].clone()).unwrap();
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
        let mut lines: Vec<Value> = events
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        let event = lines.iter_mut().find(|e| e["kind"] == kind).unwrap();
        if value.is_null() {
            event["body"].as_object_mut().unwrap().remove("raw");
        } else {
            *event.pointer_mut(pointer).unwrap() = value;
        }
        let changed: String = lines.iter().map(|e| format!("{e}\n")).collect();
        reject("events.jsonl", changed.as_bytes(), clause);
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
    assert!(!world.output("serve", &["--stdio"]).status.success());
    assert!(source.exists());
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

#[test]
fn zero_age_removal_finishes_before_the_local_run_returns() {
    let world = World::with_bakery(vec![says("Done.")]);
    let root = world.export_directory("archive");
    fs::create_dir(&root).unwrap();
    world.configure(&json!({
        "command_line":{"surface":"kit","subject":harness_kit::binary::SUBJECT},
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
