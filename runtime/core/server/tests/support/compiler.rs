//! Builds the actual child for server-only Cargo test runs.

use std::{path::PathBuf, process::Command, sync::OnceLock};

use commonfabric_core_compiler::{CompileRequest, LockMode};

pub fn artifacts() -> &'static std::collections::HashMap<String, PathBuf> {
    static FILES: OnceLock<std::collections::HashMap<String, PathBuf>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut cargo = Command::new(env!("CARGO"));
        cargo.args([
            "build",
            "--message-format=json",
            "--locked",
            "--offline",
            "--bin",
            "commonfabric-compiler",
            "-p",
            "commonfabric-core-compiler",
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

pub fn binary() -> PathBuf {
    artifacts()["commonfabric-compiler"].clone()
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
