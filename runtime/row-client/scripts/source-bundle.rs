//! Reads the same local modules as the native compiler for a directory save.

use serde_json::{Value, json};
use std::{fs, io, path::PathBuf};

/// Collects only the entry's dependencies inside the chosen source root.
pub fn source_bundle(
    path: PathBuf,
    root: Option<PathBuf>,
) -> Result<Value, Box<dyn std::error::Error>> {
    let root = root
        .unwrap_or(path.parent().ok_or("Missing parent")?.to_owned())
        .canonicalize()?;
    let path = path.canonicalize()?;
    let entry = path.strip_prefix(&root)?.to_str().ok_or("Invalid entry")?;
    let modules = commonfabric_core_compiler::collect_modules(entry, |name| {
        let file = root.join(name);
        if !file.is_file() {
            return Ok(None);
        }
        let file = file.canonicalize()?;
        if !file.starts_with(&root) {
            return Err(io::Error::other("Outside source directory"));
        }
        fs::read_to_string(file).map(Some)
    })
    .map_err(|d| format!("{d:?}"))?;
    Ok(json!({"entry":entry,"modules":modules}))
}
