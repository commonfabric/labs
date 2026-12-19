//! Stamp the floor artifacts and build the probes against SQLite's pinned headers.

use std::{path::Path, process::Command};

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then_some(output.stdout)
        .and_then(|stdout| String::from_utf8(stdout).ok())
        .map(|stdout| stdout.trim_end().to_owned())
}

fn stamp() {
    for path in [
        "src",
        "Cargo.toml",
        "../Cargo.toml",
        "../Cargo.lock",
        "../.cargo/config.toml",
        "../rust-toolchain.toml",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    // Resolve the per-worktree HEAD and index as well as the shared branch ref.
    let branch = git(&["symbolic-ref", "-q", "HEAD"]);
    for name in ["HEAD", "index", "packed-refs"]
        .into_iter()
        .chain(branch.as_deref())
    {
        let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", name]) else {
            continue;
        };
        let path = Path::new(&path);
        if path.is_file() {
            println!("cargo:rerun-if-changed={}", path.display());
        } else if name.starts_with("refs/") {
            // A packed branch can acquire a loose ref on its next commit.
            if let Some(parent) = path.ancestors().find(|parent| parent.is_dir()) {
                println!("cargo:rerun-if-changed={}", parent.display());
            }
        }
    }
    let revision = git(&["rev-parse", "HEAD"]).unwrap_or_default();
    let status = git(&[
        "--no-optional-locks",
        "status",
        "--porcelain",
        "--untracked-files=normal",
    ]);
    let dirty = revision.is_empty() || status.is_none_or(|status| !status.is_empty());
    println!("cargo:rustc-env=CF_FLOORS_REVISION={revision}");
    println!("cargo:rustc-env=CF_FLOORS_DIRTY={dirty}");
}

fn main() {
    stamp();
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("wasm32") {
        cc::Build::new()
            .include(std::env::var_os("DEP_SQLITE3_INCLUDE").expect("SQLite header path"))
            .file("src/native/probes.c")
            .compile("floor_sqlite_probes");
    }
}
