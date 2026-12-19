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
pub(crate) fn fetched(Fetched { record, history }: Fetched) -> Result<SourceResult, SaveError> {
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
    let declaration = Some(crab::Declaration {
        module: record.entry,
        export: record.export,
    });
    let bundle_hash = record.bundle_hash;
    let compiler_version = record.compiler_version;
    let debug = record.debug;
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
