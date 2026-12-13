//! Exercises the native test command without a deployment or client identity.

#![cfg(not(target_arch = "wasm32"))]

use std::{fs, path::Path, process::Command};

use commonfabric_core_store::{binding::Store, log};
use serde_json::Value;
use tempfile::TempDir;

const TEST: &str = include_str!("../../compiler/tests/fixtures/pattern-test/main.test.ts");
const PATTERN: &str = include_str!("../../compiler/tests/fixtures/pattern-test/main.tsx");

fn fixture() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.tsx"), PATTERN).unwrap();
    fs::write(dir.path().join("main.test.ts"), TEST).unwrap();
    dir
}

fn run(dir: &Path, args: &[&str], code: i32) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_cf-row"))
        .current_dir(dir)
        // A regular file as the temp root makes even short-lived stores fail.
        .env("TMPDIR", dir.join("main.tsx"))
        .env_remove("HOME")
        .env_remove("CF_ROW_JOURNAL")
        .env("CF_ROW_SERVER", "invalid")
        .arg("test")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn prints_the_default_seed_without_a_writable_temp_directory() {
    let dir = fixture();
    let output = run(dir.path(), &["main.test.ts"], 0);
    assert_eq!(output, "seed 0\nPASS a vote is counted once\n");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn reports_the_failed_step_and_continues_with_the_next_file() {
    let dir = fixture();
    fs::write(
        dir.path().join("mismatch.test.tsx"),
        TEST.replace("votes: 1", "votes: 2"),
    )
    .unwrap();
    let output = run(
        dir.path(),
        &["--seed", "42", "mismatch.test.tsx", "main.test.ts"],
        1,
    );
    assert!(output.contains("seed 42\nFAIL a vote is counted once\n"));
    assert!(output.contains(
        r#"mismatch.test.tsx:17:5 ada.sees(tasting.tally, [{ name: "plum", votes: 2 }])"#
    ));
    assert!(output.contains("[0].votes: stated 2, read 1\nPASS a vote is counted once"));
}

#[test]
fn json_reports_the_failure_and_keeps_distinct_stores_for_both_files() {
    let dir = fixture();
    fs::write(
        dir.path().join("mismatch.test.ts"),
        TEST.replace("votes: 1", "votes: 2"),
    )
    .unwrap();
    let args = [
        "--json",
        "--store-dir",
        "kept",
        "main.test.ts",
        "mismatch.test.ts",
    ];
    let report: Value = serde_json::from_str(&run(dir.path(), &args, 1)).unwrap();
    assert_eq!(report["kind"], "TestFailed");
    assert_eq!(report["seed"], 0);
    let tests = report["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 2);
    assert_eq!(tests[0]["passed"], true);
    assert_eq!(tests[1]["passed"], false);
    let failure = &tests[1]["failure"];
    assert_eq!(failure["file"], "mismatch.test.ts");
    assert_eq!(failure["line"], 17);
    assert!(
        failure["detail"]
            .as_str()
            .unwrap()
            .contains("[0].votes: stated 2, read 1")
    );
    assert_ne!(tests[0]["store"], tests[1]["store"]);
    for test in tests {
        assert!(Path::new(test["store"].as_str().unwrap()).is_file());
    }
}

#[test]
fn compile_errors_prevent_every_file_from_running() {
    let dir = fixture();
    fs::write(
        dir.path().join("typo.test.ts"),
        TEST.replace("tasting.vote,", "tasting.vtoe,"),
    )
    .unwrap();
    let args = ["--store-dir", "kept", "main.test.ts", "typo.test.ts"];
    let output = run(dir.path(), &args, 2);
    assert!(output.contains("typo.test.ts:13:23 unknown export or verb `vtoe`"));
    let report: Value =
        serde_json::from_str(&run(dir.path(), &["--json", "typo.test.ts"], 2)).unwrap();
    assert_eq!(report["kind"], "CompileFailed");
    assert_eq!(report["diagnostics"][0]["line"], 13);
    assert!(report["tests"].as_array().unwrap().is_empty());
    assert!(!dir.path().join("kept").exists());
    run(dir.path(), &[], 2);
    run(dir.path(), &["main.test.ts", "--seed", "-1"], 2);
}

#[test]
fn kept_stores_reopen_and_reproduce_the_batch_log_by_seed() {
    let dir = fixture();
    let batches = |seed: u64| {
        let output = run(
            dir.path(),
            &[
                "main.test.ts",
                "--json",
                "--seed",
                &seed.to_string(),
                "--store-dir",
                "kept",
            ],
            0,
        );
        let report: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(report["seed"], seed);
        assert_eq!(report["kind"], "Passed");
        assert_eq!(report["tests"][0]["passed"], true);
        let path = Path::new(report["tests"][0]["store"].as_str().unwrap());
        assert!(path.starts_with(dir.path().join("kept").canonicalize().unwrap()));
        let store = Store::open(path).unwrap();
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                let head = snapshot.image_positions()?;
                assert!(head.batch > 0);
                (1..=head.batch)
                    .map(|n| {
                        Ok(log::read_batch(snapshot, head.generation, n)?
                            .unwrap()
                            .encode()?)
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap()
    };
    let first = batches(u64::MAX);
    assert!(first == batches(u64::MAX));
    assert!(first != batches(0));
    assert_eq!(fs::read_dir(dir.path().join("kept")).unwrap().count(), 3);
}
