//! Builds the actual child for server-only Cargo test runs.

use std::{path::PathBuf, process::Command, sync::OnceLock};

use commonfabric_core_compiler::{CompileRequest, LockMode};

/// The first file Cargo reports for each artifact of the compiler build, in
/// build order. A crate built twice, such as for a build script, appears twice.
pub fn artifacts() -> &'static [(String, PathBuf)] {
    static FILES: OnceLock<Vec<(String, PathBuf)>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut cargo = Command::new(env!("CARGO"));
        cargo.args([
            "build",
            "--message-format=json",
            "--locked",
            "--offline",
            "--workspace",
            "--bin",
            "commonfabric-compiler",
        ]);
        if !cfg!(debug_assertions) {
            cargo.arg("--release");
        }
        let output = cargo.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| {
                let record: serde_json::Value = serde_json::from_str(line).unwrap();
                let name = record["target"]["name"].as_str()?;
                let file = record["filenames"][0].as_str()?;
                Some((name.to_owned(), PathBuf::from(file)))
            })
            .collect()
    })
}

/// The first file of the last artifact Cargo reported for `name`.
pub fn artifact(name: &str) -> &'static PathBuf {
    &artifacts()
        .iter()
        .rfind(|(target, _)| target == name)
        .unwrap_or_else(|| panic!("Cargo reported no artifact named {name}"))
        .1
}

pub fn binary() -> PathBuf {
    artifact("commonfabric-compiler").clone()
}

pub fn request(source: &str) -> CompileRequest {
    CompileRequest {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    }
}
