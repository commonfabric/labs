//! What `cf` says when it cannot use a key file: a usage message that names
//! the file and the format it needs, without any of the file's content.

#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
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
    chmod(&path, 0o600);
    path.to_str().unwrap().to_owned()
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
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
fn a_key_another_user_can_access_is_refused_until_its_mode_is_fixed() {
    let dir = TempDir::new().unwrap();
    let key = write(&dir, "owner.key", &[7; 32]);
    for mode in [0o640, 0o604, 0o620, 0o602, 0o644] {
        chmod(Path::new(&key), mode);
        let message = refusal(Some(&key), None);
        assert!(
            message.starts_with(&format!("Other users can access the key file {key}.")),
            "{mode:o}: {message}"
        );
        assert!(message.contains(&format!("chmod 600 '{key}'")));
    }
    let quoted = write(&dir, "o'wner $(id).key", &[7; 32]);
    chmod(Path::new(&quoted), 0o644);
    let message = refusal(Some(&quoted), None);
    let command = message.split('`').nth(1).unwrap();
    assert!(
        Command::new("sh")
            .args(["-c", command])
            .status()
            .unwrap()
            .success()
    );
    assert!(identity(Some(&quoted), None).0.status.success());
    for mode in [0o600, 0o400] {
        chmod(Path::new(&key), mode);
        assert!(
            identity(Some(&key), None).0.status.success(),
            "{mode:o} was refused"
        );
    }
}

#[test]
fn a_key_another_user_can_replace_is_refused() {
    let dir = TempDir::new().unwrap();
    let shared = dir.path().join("shared");
    fs::create_dir(&shared).unwrap();
    let key = write(&dir, "shared/owner.key", &[7; 32]);
    let link = dir.path().join("link.key");
    symlink(&key, &link).unwrap();
    for mode in [0o770, 0o707] {
        chmod(&shared, mode);
        for path in [key.as_str(), link.to_str().unwrap()] {
            let message = refusal(Some(path), None);
            assert!(
                message.starts_with(&format!("Other users can replace the key file {path},")),
                "{mode:o}: {message}"
            );
        }
    }
    // Only a file's owner can replace it in a sticky directory, such as /tmp.
    for mode in [0o1777, 0o755, 0o700] {
        chmod(&shared, mode);
        assert!(
            identity(Some(&key), None).0.status.success(),
            "{mode:o} was refused"
        );
    }
}

#[test]
fn a_key_is_refused_when_another_user_can_change_the_way_to_it() {
    let dir = TempDir::new().unwrap();
    let shared = dir.path().join("shared");
    fs::create_dir_all(shared.join("private")).unwrap();
    chmod(&shared.join("private"), 0o700);
    let nested = write(&dir, "shared/private/owner.key", &[7; 32]);
    // A link that another user can point at a key of their own.
    let safe = write(&dir, "owner.key", &[7; 32]);
    let link = shared.join("link.key");
    symlink(&safe, &link).unwrap();
    // A link to the shared directory, followed by a way back out of it.
    let indirect = dir.path().join("indirect");
    symlink("shared/private", &indirect).unwrap();
    let paths = [
        nested,
        link.to_str().unwrap().to_owned(),
        indirect.join("owner.key").to_str().unwrap().to_owned(),
        indirect
            .join("../../owner.key")
            .to_str()
            .unwrap()
            .to_owned(),
    ];
    for (mode, accepted) in [(0o777, false), (0o1777, true), (0o755, true)] {
        chmod(&shared, mode);
        for path in &paths {
            assert_eq!(
                identity(Some(path), None).0.status.success(),
                accepted,
                "{mode:o}: {path}"
            );
        }
        assert!(identity(Some(&safe), None).0.status.success());
    }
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
