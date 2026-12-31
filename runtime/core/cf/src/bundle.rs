//! Builds a server source request using the compiler's own import graph.

use std::{
    fs,
    io::{self, Read},
    path::Path,
};

use commonfabric_core_compiler::{Diagnostic, MAX_MODULE_BYTES, collect_modules};
use commonfabric_core_ir::bundle::SourceManifest;

use commonfabric_core_client::{Failure, Result, SourceBundle, invalid_bundle, usage};
use serde_json::json;

/// Reads reachable modules and declared guest files inside the bundle root.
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
    let mut modules = collect_modules(&entry, |name| {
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
    .map_err(|error| rejected(vec![error]))?;
    commonfabric_core_compiler::collect_guest_files(&root, &entry, &mut modules, |_| true)
        .map_err(|error| rejected(vec![error]))?;
    SourceManifest::from_sources(&entry, &modules, lock.as_deref())
        .map_err(|e| invalid_bundle(&entry, e))?;
    Ok(SourceBundle {
        entry,
        modules,
        lock,
    })
}

/// A source that the compiler refuses, with the reasons.
pub fn rejected(errors: Vec<Diagnostic>) -> Failure {
    let diagnostics = errors.into_iter().map(|error| {
        let mut diagnostic = json!(error);
        diagnostic["code"] = json!(error.rule);
        diagnostic
    });
    Failure(json!({
        "status":"rejected","class":"invalid","diagnostics":diagnostics.collect::<Vec<_>>()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_files_follow_the_declaring_module() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("main.tsx");
        fs::create_dir_all(dir.path().join("app/images")).unwrap();
        fs::write(&entry, "export { Board } from './app/board';").unwrap();
        fs::write(dir.path().join("app/board.ts"),r#"import {guest as frame} from "@commonfabric/pattern-language";
        export const Board=frame<{}>({document:"./page.html",script:"./guest.js",assets:"./images"});"#).unwrap();
        fs::write(dir.path().join("app/page.html"), "<main/>").unwrap();
        fs::write(dir.path().join("app/images/a.png"), [0, 255, 1]).unwrap();
        assert!(bundle(&entry, None, None).is_err());
        fs::write(dir.path().join("app/guest.js"), "not TypeScript").unwrap();
        let result = bundle(&entry, None, None).unwrap();
        assert_eq!(result.modules.len(), 5);
        let image = "app/images/a.png";
        assert_eq!(
            commonfabric_core_ir::bundle::source_bytes(image, &result.modules[image]).unwrap(),
            [0, 255, 1]
        );
    }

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
