//! What `cf` says when it cannot use a key file: a usage message that names
//! the file and the format it needs, without any of the file's content.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    fs,
    process::{Command, Output},
};

use serde_json::Value;
use tempfile::TempDir;

/// An Ed25519 PKCS#8 key, as the earlier tools wrote key files.
const PEM: &str = "-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEINTuctv5E1hK1bbY8fdp+K06/nwoy/HU++CXqI9EdVhC
-----END PRIVATE KEY-----
";

fn identity(key: Option<&str>, seed: Option<&str>) -> (Output, Value) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cf"));
    command
        .arg("identity")
        .env_remove("CF_KEY_FILE")
        .env_remove("CF_SEED");
    if let Some(key) = key {
        command.env("CF_KEY_FILE", key);
    }
    if let Some(seed) = seed {
        command.env("CF_SEED", seed);
    }
    let output = command.output().unwrap();
    let answer = serde_json::from_slice(&output.stdout).unwrap();
    (output, answer)
}

/// The usage message `cf identity` refuses with.
fn refusal(key: Option<&str>, seed: Option<&str>) -> String {
    let (output, answer) = identity(key, seed);
    assert_eq!(output.status.code(), Some(2), "{answer}");
    assert_eq!(answer["status"], "usage");
    assert!(output.stderr.is_empty());
    answer["message"].as_str().unwrap().to_owned()
}

fn write(dir: &TempDir, name: &str, contents: &[u8]) -> String {
    let path = dir.path().join(name);
    fs::write(&path, contents).unwrap();
    path.to_str().unwrap().to_owned()
}

#[test]
fn an_earlier_pem_key_is_named_as_such_without_its_contents() {
    let dir = TempDir::new().unwrap();
    let key = write(&dir, "old.key", PEM.as_bytes());
    let message = refusal(Some(&key), None);
    assert!(message.starts_with(&format!("{key} is not a cf key file. It holds a PEM key")));
    assert!(message.contains("32 raw bytes or of 64 hex digits"));
    assert!(!message.contains("MC4CAQAw"));
}

#[test]
fn other_unreadable_keys_are_explained_without_mentioning_pem() {
    let dir = TempDir::new().unwrap();
    let key = write(&dir, "short.key", b"0123");
    let message = refusal(Some(&key), None);
    assert!(message.starts_with(&format!("{key} is not a cf key file. cf reads")));
    assert!(!message.contains("PEM"));

    let missing = dir.path().join("absent.key");
    let message = refusal(Some(missing.to_str().unwrap()), None);
    assert!(message.starts_with(&format!("Cannot read the key file {}:", missing.display())));

    let message = refusal(None, Some("0123"));
    assert_eq!(message, "CF_SEED is not a key: expected 64 hex digits");
}

#[test]
fn hex_and_raw_seeds_sign_as_the_same_principal() {
    let dir = TempDir::new().unwrap();
    let seed = [7u8; 32];
    let raw = write(&dir, "raw.key", &seed);
    let hex = write(
        &dir,
        "hex.key",
        format!("{}\n", hex::encode(seed)).as_bytes(),
    );
    let (output, raw) = identity(Some(&raw), None);
    assert!(output.status.success());
    assert_eq!(raw["status"], "identity");
    let (_, hex) = identity(Some(&hex), None);
    assert_eq!(raw["did"], hex["did"]);
    let (_, seeded) = identity(None, Some(&hex::encode(seed)));
    assert_eq!(raw["did"], seeded["did"]);
}
