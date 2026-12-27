//! `cf recovery-phrase` and `cf keygen --from-recovery-phrase`: a key file
//! becomes 24 words and back, and the words travel only on standard output
//! and standard input.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output, Stdio},
};

use serde_json::Value;
use tempfile::TempDir;

const VECTORS: &[u8] = include_bytes!("../../identity/tests/vectors/recovery-phrases.json");

fn cf(args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cf"))
        .args(args)
        .env_remove("CF_KEY_FILE")
        .env_remove("CF_SEED")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    child.wait_with_output().unwrap()
}

fn answer(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

fn path(dir: &TempDir, name: &str) -> String {
    dir.path().join(name).to_str().unwrap().to_owned()
}

#[test]
fn a_key_file_and_its_phrase_restore_the_same_key() {
    let dir = TempDir::new().unwrap();
    let key = path(&dir, "owner.key");
    let made = answer(&cf(&["keygen", &key], b""));
    let shown = cf(&["recovery-phrase", "--key", &key], b"");
    assert!(shown.status.success());
    let shown = answer(&shown);
    assert_eq!(shown["did"], made["did"]);
    let phrase = shown["phrase"].as_str().unwrap();
    assert_eq!(phrase.split(' ').count(), 24);

    let restored = path(&dir, "restored.key");
    let output = cf(
        &["keygen", &restored, "--from-recovery-phrase"],
        format!("{phrase}\n").as_bytes(),
    );
    assert!(output.status.success(), "{output:?}");
    let restored_answer = answer(&output);
    assert_eq!(restored_answer["did"], made["did"]);
    assert_eq!(restored_answer.as_object().unwrap().len(), 2);
    assert_eq!(fs::read(&restored).unwrap(), fs::read(&key).unwrap());
    // The answer names the key and nothing of the words.
    for text in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(text);
        assert!(
            !phrase
                .split(' ')
                .any(|word| text.contains(&format!(" {word} ")))
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&restored).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn the_command_line_gives_the_shared_vectors_phrases() {
    let vectors: Value = serde_json::from_slice(VECTORS).unwrap();
    let dir = TempDir::new().unwrap();
    for (n, encoding) in vectors["encodings"].as_array().unwrap().iter().enumerate() {
        let key = dir.path().join(format!("{n}.key"));
        fs::write(
            &key,
            hex::decode(encoding["seed"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
        let shown = answer(&cf(
            &["recovery-phrase", "--key", key.to_str().unwrap()],
            b"",
        ));
        assert_eq!(shown["phrase"], encoding["phrase"]);
        assert_eq!(shown["did"], encoding["did"]);
    }
}

#[test]
fn every_phrase_the_shell_accepts_restores_its_seed() {
    let vectors: Value = serde_json::from_slice(VECTORS).unwrap();
    let dir = TempDir::new().unwrap();
    let encodings = vectors["encodings"].as_array().unwrap();
    let accepted = vectors["accepted"].as_array().unwrap();
    for (n, case) in encodings.iter().chain(accepted).enumerate() {
        let target = path(&dir, &format!("restored-{n}.key"));
        let output = cf(
            &["keygen", &target, "--from-recovery-phrase"],
            case["phrase"].as_str().unwrap().as_bytes(),
        );
        assert!(output.status.success(), "case {n}: {output:?}");
        assert_eq!(
            hex::encode(fs::read(&target).unwrap()),
            case["seed"].as_str().unwrap(),
            "case {n}"
        );
    }
}

#[test]
fn a_refused_phrase_or_an_existing_file_writes_nothing() {
    let vectors: Value = serde_json::from_slice(VECTORS).unwrap();
    let dir = TempDir::new().unwrap();
    for (n, case) in vectors["refused"].as_array().unwrap().iter().enumerate() {
        let target = path(&dir, &format!("refused-{n}.key"));
        let output = cf(
            &["keygen", &target, "--from-recovery-phrase"],
            case["phrase"].as_str().unwrap().as_bytes(),
        );
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let refusal = answer(&output);
        assert_eq!(refusal["status"], "usage");
        // The shell's messages, each fixed so that it quotes no word given.
        let message = match case["reason"].as_str().unwrap() {
            "word-count" => "Enter all 24 recovery words.",
            "invalid" => "Invalid recovery phrase. Check the words and their order.",
            other => panic!("unknown reason {other}"),
        };
        assert_eq!(refusal["message"], message, "case {n}");
        assert!(!Path::new(&target).exists());
    }
    let phrase = vectors["encodings"][0]["phrase"].as_str().unwrap();
    // A whole phrase followed by more than any phrase could hold is refused,
    // not read as its first part.
    let padded = format!("{phrase}{}extra", " ".repeat(4096));
    let target = path(&dir, "padded.key");
    let output = cf(
        &["keygen", &target, "--from-recovery-phrase"],
        padded.as_bytes(),
    );
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(!Path::new(&target).exists());
    let existing = path(&dir, "existing.key");
    fs::write(&existing, b"kept").unwrap();
    let output = cf(
        &["keygen", &existing, "--from-recovery-phrase"],
        phrase.as_bytes(),
    );
    assert!(!output.status.success());
    assert_eq!(fs::read(&existing).unwrap(), b"kept");
}

#[test]
fn the_words_are_never_taken_as_an_argument() {
    let dir = TempDir::new().unwrap();
    let target = path(&dir, "argued.key");
    let output = cf(
        &[
            "keygen",
            &target,
            "--from-recovery-phrase",
            "abandon abandon art",
        ],
        b"",
    );
    assert!(!output.status.success());
    assert!(!Path::new(&target).exists());
    let output = cf(&["keygen", &target, "--recovery-phrase=abandon"], b"");
    assert!(!output.status.success());
    assert!(!Path::new(&target).exists());
}
