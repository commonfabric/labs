//! Builds a server source request using the compiler's own import graph.

use std::{
    fs,
    io::{self, Read},
    path::Path,
};

use commonfabric_core_compiler::{MAX_MODULE_BYTES, collect_modules};
use commonfabric_core_ir::bundle::SourceManifest;

use crate::{Failure, Result, SourceBundle, json, usage};

/// Restricts file reads to TS and TSX modules inside the chosen bundle root.
pub fn bundle(entry: &Path, root: Option<&Path>, lock: Option<Vec<u8>>) -> Result<SourceBundle> {
    let path = entry.canonicalize()?;
    let root = root
        .unwrap_or(path.parent().ok_or("Missing entry directory")?)
        .canonicalize()?;
    let entry = path
        .strip_prefix(&root)
        .ok()
        .and_then(Path::to_str)
        .ok_or_else(|| usage("Entry must be inside the bundle root"))?
        .replace(std::path::MAIN_SEPARATOR, "/");
    let modules = collect_modules(&entry, |name| {
        if !name.ends_with(".ts") && !name.ends_with(".tsx") {
            return Ok(None);
        }
        let file = match root.join(name).canonicalize() {
            Ok(path) => path,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if !file.starts_with(&root) {
            return Err(io::Error::other("Module outside bundle root"));
        }
        if !file.is_file() {
            return Ok(None);
        }
        let mut text = String::new();
        fs::File::open(file)?
            .take(MAX_MODULE_BYTES as u64 + 1)
            .read_to_string(&mut text)?;
        Ok(Some(text))
    })
    .map_err(|error| Failure(json!({"status":"rejected","diagnostics":[error]})))?;
    SourceManifest::from_files(&entry, &modules, lock.as_deref())?;
    Ok(SourceBundle {
        entry,
        modules,
        lock,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_only_reachable_modules_inside_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("entry.tsx");
        fs::write(&file, "export { x } from './lib'; // import './other.ts'").unwrap();
        fs::write(dir.path().join("lib.ts"), "export const x = 1;\r\n").unwrap();
        let result = bundle(&file, None, None).unwrap();
        assert_eq!(result.modules.len(), 2);
        assert_eq!(result.modules["lib.ts"], "export const x = 1;\r\n");
        fs::write(&file, "import '../outside.ts';").unwrap();
        assert!(bundle(&file, None, None).is_err());
    }
}
