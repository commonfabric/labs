//! Counts the files in `plan-changes/`, which raise the compiler's version.
#![forbid(unsafe_code)]

use std::fs;

const FOLDER: &str = "plan-changes";

fn main() {
    // Cargo looks at every file of a folder, so a new one builds this again.
    println!("cargo:rerun-if-changed={FOLDER}");
    println!("cargo:rerun-if-changed=build.rs");
    let count = fs::read_dir(FOLDER)
        .expect("the folder of plan changes")
        .map(|entry| entry.expect("an entry of the folder").file_name())
        .filter(|name| {
            let name = name.to_string_lossy();
            // An editor or a file manager can leave a hidden file here.
            name.ends_with(".txt") && !name.starts_with('.')
        })
        .count();
    println!("cargo:rustc-env=PLAN_CHANGE_FILES={count}");
}
