//! Counts the files in `plan-changes/`, which raise the compiler's version.

use std::{ffi::OsStr, fs, path::Path};

const FOLDER: &str = "plan-changes";

fn main() {
    // Cargo looks at every file of a folder, so a new one builds this again.
    println!("cargo:rerun-if-changed={FOLDER}");
    println!("cargo:rerun-if-changed=build.rs");
    let count = fs::read_dir(FOLDER)
        .expect("the folder of plan changes")
        .map(|entry| entry.expect("an entry of the folder").file_name())
        .filter(|name| Path::new(name).extension() == Some(OsStr::new("txt")))
        .count();
    println!("cargo:rustc-env=PLAN_CHANGE_FILES={count}");
}
