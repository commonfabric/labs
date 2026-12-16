//! No release holds a defect or a fault (HTEST-8). The test builds a
//! release, so it is ignored in a plain `cargo test`:
//!
//! ```sh
//! cargo test --locked -p harness-binary --test release -- --ignored
//! ```

#![cfg(not(target_arch = "wasm32"))]

use std::{path::Path, process::Command};

/// Cargo, for this package, with a directory of its own for what it builds.
fn cargo(arguments: &[&str]) -> std::process::Output {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("release");
    Command::new(env!("CARGO"))
        .args(arguments)
        .args([
            "--locked",
            "--release",
            "--bin",
            "cf-harness",
            "--target-dir",
        ])
        .arg(&directory)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap()
}

#[test]
#[ignore = "builds a release: run with `-- --ignored`"]
fn htest_8_a_release_has_no_defect_and_none_can_be_built_into_one() {
    let refused = cargo(&["check", "--features", "faults"]);
    assert!(!refused.status.success());
    let said = String::from_utf8_lossy(&refused.stderr).into_owned();
    assert!(said.contains("no release has it"), "{said}");

    let built = cargo(&["build"]);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("release/release/cf-harness");
    let binary = std::fs::read(&path).unwrap();
    for name in [
        "halt-after-events=",
        "label-check-skipped",
        "evidence-from-anyone",
        "is no fault of this build",
    ] {
        assert!(
            !binary
                .windows(name.len())
                .any(|window| window == name.as_bytes()),
            "the release holds `{name}`"
        );
    }
    let option = Command::new(&path)
        .args(["serve", "--stdio", "--fault", "label-check-skipped"])
        .output()
        .unwrap();
    assert_eq!(option.status.code(), Some(2));
}
