//! Converts CRAB source requests to the compiler and durable bundle formats.

use commonfabric_core_abi::source::{self as crab, SaveResult, SourceResult};

use super::*;

/// Preserves the exact module and lock bytes of a file-backed manifest.
pub(crate) fn fetched(record: StoredSourceBundle) -> Result<SourceResult, SaveError> {
    let bundle = if let Some(files) = record.files {
        crab::SourceBundle {
            entry: files.entry,
            modules: files
                .modules
                .into_iter()
                .map(|(path, text)| {
                    Ok((
                        path,
                        String::from_utf8(text).map_err(|_| SaveError::InvalidSource)?,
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
    Ok(SourceResult::Found {
        bundle_hash: record.bundle_hash,
        bundle,
        compiler_version: record.compiler_version,
        declaration: Some(crab::Declaration {
            module: record.entry,
            export: record.export,
        }),
        debug: record.debug,
    })
}

fn rejected(file: String, message: &str) -> SaveResult {
    SaveResult::Rejected {
        diagnostics: vec![crab::Diagnostic {
            file,
            line: 1,
            column: 1,
            rule: "PLAN-11".into(),
            severity: crab::Severity::Error,
            message: message.into(),
        }],
    }
}

impl<'a> PatternService<'a> {
    /// The compiler checks the normalized lock and the writer rechecks ownership.
    pub(crate) async fn save_request(
        mut self,
        actor: PrincipalId,
        bundle: crab::SourceBundle,
        mode: crab::LockMode,
        expected: Option<[u8; 32]>,
        notify: &'a (dyn Fn() + Sync),
    ) -> SaveResult {
        let entry = bundle.entry;
        let lock = match bundle.lock {
            None => None,
            Some(bytes) => {
                let Some(lock) = std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(|s| PlanLock::parse(s).ok())
                else {
                    return rejected(entry, "Invalid plan lock");
                };
                Some(lock)
            }
        };
        let request = CompileRequest {
            entry: entry.clone(),
            modules: bundle.modules,
            lock,
            lock_mode: match mode {
                crab::LockMode::Check => LockMode::Check,
                crab::LockMode::Init => LockMode::Init,
                crab::LockMode::Update => LockMode::Update,
            },
            limits: Default::default(),
        };
        let Ok(frame) = request.encode() else {
            return rejected(entry, "Invalid compile request");
        };
        self.expected = expected.map(PlanHash);
        self.notify = Some(notify);
        match self.save(actor, &frame).await {
            Ok(saved) => match saved.lock.to_json() {
                Ok(lock) => SaveResult::Accepted {
                    plan_hash: saved.source.plan_hash.0,
                    sub_plan_hashes: vec![],
                    lock: lock.into_bytes(),
                    diagnostics: vec![],
                },
                Err(_) => SaveResult::Fault,
            },
            Err(SaveError::Mismatch(hash)) => SaveResult::Mismatch {
                expected_plan_hash: expected.expect("comparison requested"),
                plan_hash: hash.0,
                compiler_version: self.emitter.version().into(),
            },
            Err(SaveError::Diagnostics(errors)) if !errors.is_empty() => SaveResult::Rejected {
                diagnostics: errors
                    .into_iter()
                    .map(|d| crab::Diagnostic {
                        file: d.file,
                        line: d.line as u32,
                        column: d.column as u32,
                        rule: d.rule,
                        message: d.message,
                        severity: crab::Severity::Error,
                    })
                    .collect(),
            },
            Err(SaveError::Compile(CompileError::Busy { retry_after_ms })) => SaveResult::Busy {
                retry_after_ms: retry_after_ms as u32,
            },
            Err(SaveError::Busy) => SaveResult::Busy {
                retry_after_ms: 100,
            },
            Err(SaveError::Refused | SaveError::Compile(CompileError::Forbidden)) => {
                SaveResult::Refused
            }
            Err(SaveError::LockConflict) => rejected(entry, "Conflicting plan lock"),
            Err(SaveError::Compile(CompileError::InvalidRequest | CompileError::SizeLimit)) => {
                rejected(entry, "Invalid or oversized compile request")
            }
            Err(_) => SaveResult::Fault,
        }
    }
}
