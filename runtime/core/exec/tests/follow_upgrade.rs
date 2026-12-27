//! Link the executor's native host adapter against the workspace identity
//! service without pulling signing keys into the portable executor.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

mod link;

use std::{fs, process::Command};

#[test]
fn signed_follow_upgrades() {
    let dir = std::env::temp_dir().join(format!("cf-follow-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let binary = dir.join("host");
    let mut rustc = link::rustc();
    rustc
        .args([
            "--test",
            "--edition=2024",
            "-Dwarnings",
            "tests/follow/host.rs",
            "-o",
        ])
        .arg(&binary);
    assert!(rustc.status().unwrap().success());
    let status = Command::new(binary).current_dir(&dir).status().unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(status.success());
}
