//! HTEST-8: the kit links the records crate and no other crate of the
//! harness.

#![cfg(not(target_arch = "wasm32"))]

use std::{fs, path::Path};

#[test]
fn htest_8_the_kit_depends_on_the_records_crate_and_no_other_crate_of_the_tree() {
    let manifest =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let dependencies: Vec<&str> = manifest
        .lines()
        .skip_while(|line| !line.contains("dependencies]"))
        .filter(|line| line.contains('=') && !line.starts_with('['))
        .filter_map(|line| line.split('=').next())
        .map(str::trim)
        .collect();
    assert_eq!(
        dependencies,
        ["harness-records", "base64", "serde", "serde_json", "sha2"]
    );
    let paths: Vec<&str> = manifest
        .lines()
        .filter(|line| line.contains("path = \"../"))
        .collect();
    assert_eq!(paths.len(), 1, "{paths:?}");
    assert!(paths[0].contains("path = \"../records\""));
}
