//! Converts CRAB source requests to the compiler and durable bundle formats.

use commonfabric_core_abi::source::{self as crab, SourceResult};

use super::*;

/// Captures the authorized source and its chain at one queue position.
pub(crate) struct Fetched {
    pub record: StoredSourceBundle,
    pub history: Vec<crab::Installation>,
}

impl Fetched {
    pub(crate) fn read(store: &Store, hash: PlanHash) -> Result<Self, SaveError> {
        let record = super::read(store, hash)?;
        let mut prior = None;
        let history = store
            .source_history(hash)?
            .into_iter()
            .map(|(plan, bundle_hash)| crab::Installation {
                plan_hash: plan.0,
                bundle_hash,
                same_bundle: prior.replace(bundle_hash) == Some(bundle_hash),
            })
            .collect();
        Ok(Self { record, history })
    }
}

/// Preserves the exact module and lock bytes of a file-backed manifest.
pub(crate) fn fetched(
    Fetched { record, history }: Fetched,
    has_declaration: bool,
) -> Result<SourceResult, SaveError> {
    let bundle = if let Some(files) = record.files {
        crab::SourceBundle {
            entry: files.entry,
            modules: files
                .modules
                .into_iter()
                .map(|(path, text)| {
                    Ok((
                        path.clone(),
                        commonfabric_core_ir::bundle::source_text(&path, &text)
                            .map_err(|_| SaveError::InvalidSource)?,
                    ))
                })
                .collect::<Result<_, SaveError>>()?,
            lock: Some(files.lock),
        }
    } else {
        let bundle = decode_bundle(&record)?;
        crab::SourceBundle {
            entry: bundle.entry,
            modules: bundle.modules,
            lock: bundle
                .lock
                .map(|l| l.to_json().map(String::into_bytes))
                .transpose()
                .map_err(|_| SaveError::InvalidSource)?,
        }
    };
    // A shared import may only have the root record in this revision.
    // Its declaration and debug positions describe the root.
    let declaration = has_declaration.then_some(crab::Declaration {
        module: record.entry,
        export: record.export,
    });
    let bundle_hash = record.bundle_hash;
    let compiler_version = record.compiler_version;
    let debug = if has_declaration { record.debug } else { None };
    Ok(if history.len() > 1 {
        SourceResult::FoundWithHistory {
            bundle_hash,
            bundle,
            compiler_version,
            declaration,
            debug,
            history,
        }
    } else {
        SourceResult::Found {
            bundle_hash,
            bundle,
            compiler_version,
            declaration,
            debug,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linked_plan_does_not_get_the_root_declaration_or_its_debug_positions() {
        let files = SourceFiles {
            entry: "main.ts".into(),
            modules: [("main.ts".into(), b"root".to_vec())].into(),
            lock: b"lock".to_vec(),
        };
        let root = files.record("compiler").unwrap();
        let record = StoredSourceBundle {
            bundle_hash: root.bundle_hash,
            entry: root.entry,
            compiler_version: root.compiler_version,
            bytes: root.bytes,
            export: "Page".into(),
            debug: Some(vec![1]),
            files: Some(files),
        };
        let reply = fetched(
            Fetched {
                record,
                history: vec![],
            },
            false,
        )
        .unwrap();
        let SourceResult::Found {
            bundle,
            declaration,
            debug,
            ..
        } = reply
        else {
            panic!()
        };
        assert_eq!(bundle.modules["main.ts"], "root");
        assert_eq!(declaration, None);
        assert_eq!(debug, None);
    }
}
