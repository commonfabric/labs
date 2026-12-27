//! `cf` reports a deployment whose connection ends before it answers with
//! the status `unreachable`, which a caller can tell from its other errors.

#![cfg(unix)]

use std::{
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    process::{Command, Output},
    thread,
};

use serde_json::Value;
use tempfile::TempDir;

fn cf(dir: &TempDir, args: &[&str]) -> (Output, Value) {
    let key = dir.path().join("raw.key");
    std::fs::write(&key, [7u8; 32]).unwrap();
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_cf"))
        .args(args)
        .env("CF_KEY_FILE", &key)
        .env_remove("CF_SEED")
        .env_remove("CF_SERVER")
        .env_remove("CF_DEPLOYMENT")
        .output()
        .unwrap();
    let answer = serde_json::from_slice(&output.stdout).unwrap();
    (output, answer)
}

#[test]
fn a_deployment_that_drops_the_connection_is_unreachable() {
    let dir = TempDir::new().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // Not joined: a `cf` that never connects leaves the thread waiting.
    thread::spawn(move || drop(listener.accept()));
    let address = format!(
        "cf://127.0.0.1:{port}/did:peer:x/cfrow1:{}/view",
        "0".repeat(64)
    );
    let origin = format!("ws://127.0.0.1:{port}");
    let (output, answer) = cf(&dir, &["--server", &origin, "read", &address]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(answer["status"], "unreachable", "{answer}");
}

#[test]
fn an_error_before_any_connection_is_not_unreachable() {
    let dir = TempDir::new().unwrap();
    let (output, answer) = cf(&dir, &["read", "not an address"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(answer["status"], "usage", "{answer}");
}
