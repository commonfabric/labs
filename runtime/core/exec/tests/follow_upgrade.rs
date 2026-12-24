//! Link the executor's native host adapter against the workspace identity
//! service without pulling signing keys into the portable executor.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use std::{fs, path::Path, process::Command};

#[test]
fn signed_follow_upgrades() {
    let build = Command::new(env!("CARGO"))
        .args([
            "build",
            "--locked",
            "--message-format=json",
            "--workspace",
            "--lib",
        ])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let dir = std::env::temp_dir().join(format!("cf-follow-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let binary = dir.join("host");
    let mut rustc = Command::new("rustc");
    rustc
        .args([
            "--test",
            "--edition=2024",
            "-Dwarnings",
            "tests/follow/host.rs",
            "-o",
        ])
        .arg(&binary);
    for line in build
        .stdout
        .split(|&b| b == b'\n')
        .filter(|s| !s.is_empty())
    {
        let record: serde_json::Value = serde_json::from_slice(line).unwrap();
        if let (Some(name), Some(file)) = (
            record["target"]["name"].as_str(),
            record["filenames"][0].as_str(),
        ) && name.starts_with("commonfabric_core_")
            && file.ends_with(".rlib")
        {
            rustc.arg("--extern").arg(format!("{name}={file}"));
            // Cargo lists a library's metadata in `deps`, beside the crates it
            // depends on, and copies its archive elsewhere when asked for it.
            for listed in record["filenames"].as_array().unwrap() {
                let directory = Path::new(listed.as_str().unwrap()).parent().unwrap();
                rustc
                    .arg("-L")
                    .arg(format!("dependency={}", directory.display()));
            }
        }
    }
    assert!(rustc.status().unwrap().success());
    let status = Command::new(binary).current_dir(&dir).status().unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(status.success());
}
