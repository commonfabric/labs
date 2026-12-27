//! Links a standalone program against workspace libraries that Cargo built.

use std::{collections::BTreeSet, path::Path, process::Command};

/// Builds the workspace's libraries and returns a `rustc` command with an
/// `--extern` for each workspace library Cargo reports. Each library's
/// dependencies sit beside the files Cargo reports for them, so the command
/// also searches the directory of every reported file.
pub fn rustc() -> Command {
    let output = Command::new(env!("CARGO"))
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
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut rustc = Command::new("rustc");
    let mut directories = BTreeSet::new();
    for line in output
        .stdout
        .split(|&b| b == b'\n')
        .filter(|s| !s.is_empty())
    {
        let record: serde_json::Value = serde_json::from_slice(line).unwrap();
        let files: Vec<&str> = record["filenames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| file.as_str())
            .collect();
        directories.extend(
            files
                .iter()
                .filter_map(|file| Path::new(file).parent())
                .map(Path::to_path_buf),
        );
        if let (Some(name), Some(file)) = (record["target"]["name"].as_str(), files.first())
            && name.starts_with("commonfabric_core_")
            && file.ends_with(".rlib")
        {
            rustc.arg("--extern").arg(format!("{name}={file}"));
        }
    }
    for directory in directories {
        rustc
            .arg("-L")
            .arg(format!("dependency={}", directory.display()));
    }
    rustc
}
