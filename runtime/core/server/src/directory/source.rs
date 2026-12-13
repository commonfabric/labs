//! LIFE-63..72. The directory owns the writer across the retry lookup,
//! compiler admission and the conditional install.

use super::{
    Peer,
    create::{Live, replace},
};
use crate::{
    HostResult,
    auth::hex,
    compile::{CompileError, CompilePool},
    lifecycle::now,
    protocol::{Disposition, Shown, call},
    source::{
        NativeEmitter, PlanEmitter,
        wire::{Fetched, fetched},
    },
};
use commonfabric_core_abi::{
    administration::{Condition, Options, Report},
    source::{self as wire, SaveResult, SourceMessage},
};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, PlanLock};
use commonfabric_core_exec::space_instance::{
    self as core, AdminError, CompiledSave, SaveCondition, SaveRefusal, SaveRequest, Saved,
};
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{PlanHash, decode_plan, executable_hash},
};
use commonfabric_core_store::binding::{SourceFiles, SourcePlan};
use std::{fs, path::Path};

struct Reply {
    id: u32,
    options: Options,
    generation: u64,
}

impl Reply {
    fn encode(&self, result: SaveResult, outcome: Option<call::Outcome>) -> Option<Vec<u8>> {
        SourceMessage::SavePatternResult {
            seq: 1,
            request_id: self.id,
            result,
            outcome: outcome.map(Box::new),
        }
        .encode_with(&self.options)
    }

    fn refusal(&mut self, reason: SaveRefusal) -> Option<Vec<u8>> {
        if let SaveRefusal::Condition { present_revision } = reason {
            self.options.revision = present_revision;
        }
        self.options
            .report
            .get_or_insert_with(Default::default)
            .refusal = Some(match reason {
            SaveRefusal::Condition { .. } => "guard".into(),
            SaveRefusal::Claim { .. } => "claim".into(),
            SaveRefusal::Compile => "compile".into(),
            SaveRefusal::MigrationRequired => "migration-required".into(),
            SaveRefusal::Downgrade => "downgrade".into(),
            SaveRefusal::Upgrade(e) => format!("upgrade/{e:?}"),
        });
        self.encode(SaveResult::Refused, None)
    }

    fn accepted(
        &mut self,
        saved: Saved,
        lock: Vec<u8>,
        sub_plan_hashes: Vec<[u8; 32]>,
    ) -> Option<Vec<u8>> {
        self.options.revision = Some(saved.revision);
        self.options.bundle_id = saved.bundle_id;
        let outcome = call::Outcome {
            event: None,
            request: Some(self.id),
            generation: self.generation,
            disposition: Disposition::Committed {
                positions: call::Positions {
                    space: saved.position,
                    user: None,
                },
                result: Shown::Value(call::Value::Bytes(saved.plan_hash.0.to_vec())),
                minted: vec![],
            },
        };
        self.encode(
            SaveResult::Accepted {
                plan_hash: saved.plan_hash.0,
                lock,
                sub_plan_hashes,
                diagnostics: vec![],
            },
            Some(outcome),
        )
    }
}

fn compile(
    pool: &CompilePool,
    peer: &Peer,
    bundle: &wire::SourceBundle,
    mode: wire::LockMode,
) -> Result<(CompileRequest, CompileResponse), CompileError> {
    let lock = bundle
        .lock
        .as_deref()
        .map(|b| {
            std::str::from_utf8(b)
                .ok()
                .and_then(|s| PlanLock::parse(s).ok())
                .ok_or(CompileError::InvalidRequest)
        })
        .transpose()?;
    let request = CompileRequest {
        entry: bundle.entry.clone(),
        modules: bundle.modules.clone(),
        lock,
        lock_mode: match mode {
            wire::LockMode::Check => LockMode::Check,
            wire::LockMode::Init => LockMode::Init,
            wire::LockMode::Update => LockMode::Update,
        },
        limits: Default::default(),
    };
    let bytes = request.encode().map_err(|_| CompileError::InvalidRequest)?;
    pool.submit_with(peer.session.principal, &bytes, true, |request, result| {
        Ok((request, result))
    })?
    .blocking_recv()
    .map_err(|_| CompileError::CompilerFailed)?
}

fn rejected(errors: Vec<commonfabric_core_compiler::Diagnostic>) -> SaveResult {
    SaveResult::Rejected {
        diagnostics: errors
            .into_iter()
            .map(|d| wire::Diagnostic {
                file: d.file,
                line: d.line as u32,
                column: d.column as u32,
                rule: d.rule,
                message: d.message,
                severity: wire::Severity::Error,
            })
            .collect(),
    }
}

impl Live {
    pub(super) fn source_request(
        &mut self,
        peer: &Peer,
        message: &SourceMessage,
        o: &Options,
        pool: &CompilePool,
        path: &Path,
    ) -> HostResult<(Option<Vec<u8>>, bool)> {
        let actor = peer.session.principal;
        let denied = (None, false);
        if peer.verified.bounded() {
            return Ok(denied);
        }
        if let SourceMessage::FetchSource {
            request_id,
            plan_hash,
            ..
        } = message
        {
            let Some(v) = self
                .core
                .lineages(actor)
                .ok()
                .and_then(|vs| vs.into_iter().find(|v| v.plan_hash.0 == *plan_hash))
            else {
                return Ok(denied);
            };
            let result = if !v.has_bundle {
                wire::SourceResult::NoSource
            } else {
                let Ok((_, record)) = self.core.source(actor, v.lineage) else {
                    return Ok(denied);
                };
                fetched(Fetched {
                    record,
                    history: vec![],
                })
                .map_err(|_| "Invalid source record")?
            };
            return Ok((
                SourceMessage::SourceReply {
                    seq: 1,
                    request_id: *request_id,
                    plan_hash: *plan_hash,
                    result,
                }
                .encode_with(&Options {
                    revision: Some(v.revision),
                    ..Default::default()
                }),
                false,
            ));
        }
        let SourceMessage::SavePattern {
            request_id,
            bundle,
            lock_mode,
            expected_plan_hash,
            ..
        } = message
        else {
            return Ok(denied);
        };
        if !peer.verified.permits(super::views::LINEAGE.0, "save") {
            return Ok(denied);
        }
        let mut reply = Reply {
            id: *request_id,
            options: Options {
                client_event_id: o.client_event_id.clone(),
                check: o.check,
                ..Default::default()
            },
            generation: self.generation,
        };
        let key = content_hash(&[peer.id.as_slice(), &request_id.to_le_bytes()].concat());
        let event = o.client_event_id.as_deref().unwrap_or(&key);
        let file = path.join(format!(
            "saved-{}",
            hex(&content_hash(
                &[
                    actor.0.as_slice(),
                    &o.branch.unwrap_or(0).to_le_bytes(),
                    event
                ]
                .concat()
            ))
        ));
        if !o.check {
            let receipt = if o.branch.is_none() {
                match self.core.saved_receipt(actor, event) {
                    Ok(receipt) => receipt,
                    Err(AdminError::Save(reason)) => return Ok((reply.refusal(reason), false)),
                    Err(_) => return Ok(denied),
                }
            } else {
                None
            };
            if receipt.is_some() || o.branch.is_some() {
                match fs::read(&file) {
                    Ok(bytes) => {
                        let Some((
                            SourceMessage::SavePatternResult {
                                result, outcome, ..
                            },
                            options,
                        )) = SourceMessage::decode_with(&bytes)
                        else {
                            return Err("Invalid save receipt".into());
                        };
                        reply.options = options;
                        let outcome = outcome.map(|mut r| {
                            r.request = Some(*request_id);
                            *r
                        });
                        return Ok((reply.encode(result, outcome), false));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
            }
            if let Some(saved) = receipt {
                let (_, source) = self
                    .core
                    .source(actor, saved.lineage)
                    .map_err(|_| "Missing saved bundle")?;
                if Some(source.bundle_hash) != saved.bundle_id {
                    return Err("Mismatched saved bundle".into());
                }
                return Ok((
                    reply.accepted(
                        saved,
                        source.files.ok_or("Missing source files")?.lock,
                        vec![],
                    ),
                    false,
                ));
            }
        }
        let (request, response) = match compile(pool, peer, bundle, *lock_mode) {
            Ok(result) => result,
            Err(CompileError::Busy { retry_after_ms }) => {
                return Ok((
                    reply.encode(
                        SaveResult::Busy {
                            retry_after_ms: retry_after_ms as u32,
                        },
                        None,
                    ),
                    false,
                ));
            }
            Err(CompileError::InvalidRequest | CompileError::SizeLimit) => {
                return Ok((reply.refusal(SaveRefusal::Compile), false));
            }
            Err(_) => return Ok((reply.encode(SaveResult::Fault, None), false)),
        };
        let compiled = match response {
            CompileResponse::Rejected(diagnostics) => Err(diagnostics),
            CompileResponse::Analyzed {
                lineage,
                bundle_hash,
                analysis,
                executable,
            } => {
                if request.bundle_hash().ok() != Some(bundle_hash) {
                    return Err("Compiler returned another bundle".into());
                }
                NativeEmitter.emit(&request, &lineage, &analysis, executable)
            }
        };
        let compiled = match compiled {
            Ok(c) => c,
            Err(errors) => {
                reply.options.report = Some(Report {
                    refusal: Some("compile".into()),
                    ..Default::default()
                });
                return Ok((reply.encode(rejected(errors), None), false));
            }
        };
        let prepared = Prepared::new(&request, compiled)?;
        let plans = prepared.plans()?;
        let lineage = plans.last().ok_or("No compiled root")?.plan.header.lineage;
        let mut image = o
            .branch
            .map(|id| {
                let view = self.branch(peer, id).ok_or("Missing branch")?;
                super::branch::Image::load(self, view).map_err(|_| "Missing branch projection")
            })
            .transpose()?;
        let (current, prior) = if let Some(branch) = &image {
            let v = branch.version(lineage);
            let lock = v
                .and_then(|v| v.lock.as_deref())
                .map(|b| {
                    PlanLock::parse(std::str::from_utf8(b).map_err(|_| "Invalid lock")?)
                        .map_err(|_| "Invalid lock")
                })
                .transpose()?;
            (v.map(|v| (v.revision, v.hash, v.bundle)), lock)
        } else {
            let v = self
                .core
                .lineages(actor)
                .map_err(|_| "Missing owner")?
                .into_iter()
                .find(|v| v.lineage == lineage);
            let lock = if v.as_ref().is_some_and(|v| v.has_bundle) {
                let (_, source) = self
                    .core
                    .source(actor, lineage)
                    .map_err(|_| "Missing previous source")?;
                crate::source::decode_bundle(&source)
                    .map_err(|_| "Invalid previous bundle")?
                    .lock
            } else if v.as_ref().is_some_and(|v| v.plan_hash.0 == prepared.hash) {
                // A source-free installation has no previous lock. Only the
                // identical verified executable can establish its first lock.
                Some(prepared.lock.clone())
            } else {
                None
            };
            (v.map(|v| (v.revision, v.plan_hash.0, v.bundle_id)), lock)
        };
        let lock = prepared
            .lock
            .upgrade_snapshot()
            .map_err(|_| "Invalid lock")?;
        let previous = prior
            .as_ref()
            .map(PlanLock::upgrade_snapshot)
            .transpose()
            .map_err(|_| "Invalid previous lock")?;
        let files = SourceFiles {
            entry: request.entry,
            modules: request
                .modules
                .into_iter()
                .map(|(k, v)| (k, v.into_bytes()))
                .collect(),
            lock: prepared
                .lock
                .to_json()
                .map_err(|_| "Invalid compiler lock")?
                .into_bytes(),
        };
        let condition = match o.condition {
            None => SaveCondition::None,
            Some(Condition::First) => SaveCondition::Absent,
            Some(Condition::ExpectedRevision(n)) => SaveCondition::Revision(n),
            // Installed revisions start at one. Submit a mismatch to the
            // writer too, so it journals exactly the same guard receipt.
            Some(Condition::ExpectedPlan(hash)) => {
                SaveCondition::Revision(current.filter(|v| v.1 == hash).map_or(0, |v| v.0))
            }
        };
        let version = prepared.version.clone();
        if peer.access(self) != Some(core::Role::Owner) {
            return Ok(denied);
        }
        let result = self.core.save(
            peer.session,
            SaveRequest {
                client_event_id: event,
                condition,
                check: o.check,
                branch: o.branch,
                now_ms: now() as i64,
                expected_plan_hash: expected_plan_hash.map(PlanHash),
            },
            || {
                Ok(CompiledSave {
                    plans: &plans,
                    files: &files,
                    compiler_version: &version,
                    lock: &lock,
                    previous_lock: previous.as_ref().map(|p| (current.and_then(|v| v.2), p)),
                    consumers: &[],
                    diagnostics: vec![],
                })
            },
        );
        let report = |changes: Vec<commonfabric_core_verify::upgrade::SchemaChange>| Report {
            plan_hash: Some(prepared.hash),
            changes: changes
                .iter()
                .map(|c| format!("{:?} {:?}", c.target, c.change))
                .collect(),
            refusal: None,
        };
        let saved = match result {
            Ok(core::SaveResult::Checked(check)) => {
                reply.options.report = Some(report(check.changes));
                let bytes = if let Some(r) = check.refusal {
                    reply.refusal(r)
                } else {
                    reply.encode(SaveResult::Refused, None)
                };
                return Ok((bytes, false));
            }
            Ok(core::SaveResult::Rehearsed(saved, changes)) => {
                reply.options.report = Some(report(changes));
                saved
            }
            Ok(core::SaveResult::Saved(s)) => s,
            Err(AdminError::Save(SaveRefusal::Claim { actual })) => {
                return Ok((
                    reply.encode(
                        SaveResult::Mismatch {
                            expected_plan_hash: expected_plan_hash.ok_or("Missing plan claim")?,
                            plan_hash: actual.0,
                            compiler_version: version,
                        },
                        None,
                    ),
                    false,
                ));
            }
            Err(AdminError::Save(r)) => return Ok((reply.refusal(r), false)),
            Err(AdminError::Refused(_)) => return Ok(denied),
            Err(e) => return Err(format!("Save failed: {e:?}").into()),
        };
        if let (Some(id), Some(image)) = (o.branch, &mut image) {
            let bytes = commonfabric_core_ir::plan::encode_executable(
                plans.last().ok_or("Missing root")?.plan,
            )?;
            image.install(saved, files.lock.clone(), bytes);
            image
                .save(self, id)
                .map_err(|_| "Failed to index branch save")?;
        }
        let links = prepared.declarations[..prepared.declarations.len() - 1]
            .iter()
            .map(|d| d.3)
            .collect();
        let bytes = reply
            .accepted(saved, files.lock, links)
            .ok_or("Invalid save receipt")?;
        super::receipts::provenance(peer, &file, saved.position)?;
        if o.client_event_id.is_some() {
            replace(&file, &bytes)?;
        }
        if o.branch.is_none() {
            self.position = self.position.max(saved.position);
            super::receipts::checkpoint(path, self.position)?;
        }
        Ok((Some(bytes), true))
    }
}

type Declaration = (
    String,
    commonfabric_core_ir::plan::ExecutablePlan,
    Vec<u8>,
    [u8; 32],
);
struct Prepared {
    declarations: Vec<Declaration>,
    version: String,
    entry: String,
    hash: [u8; 32],
    lock: PlanLock,
}
impl Prepared {
    fn new(
        request: &CompileRequest,
        compiled: Box<commonfabric_core_compiler::CompiledPlan>,
    ) -> HostResult<Self> {
        if request.lock_mode == LockMode::Check
            && request.lock.as_ref() != Some(&compiled.updated_lock)
        {
            return Err("Compiler changed a checked lock".into());
        }
        let mut installed = std::collections::BTreeMap::new();
        let mut declarations = vec![];
        let mut version = None;
        for (name, mut bytes, hash, debug) in compiled
            .links
            .into_iter()
            .map(|p| (p.root, p.plan_bytes, p.plan_hash, p.debug_frame))
            .chain([(
                compiled.root,
                compiled.plan_bytes,
                compiled.plan_hash,
                compiled.debug_frame,
            )])
        {
            let prefix = bytes.len();
            bytes.extend(&debug);
            let decoded = decode_plan(&bytes).map_err(|_| "Invalid compiler plan")?;
            let build = decoded
                .debug
                .ok_or("Missing compiler version")?
                .compiler_version;
            if version.replace(build.clone()).is_some_and(|v| v != build)
                || executable_hash(&decoded.executable).ok() != Some(PlanHash(hash))
                || hex(&decoded.executable.header.lineage.0) != compiled.updated_lock.lineage
            {
                return Err("Compiler output mismatch".into());
            }
            let targets = decoded
                .executable
                .sub_plans
                .values()
                .filter_map(|item| match item.target {
                    commonfabric_core_ir::plan::SubPlanTarget::Plan { hash } => Some(hash),
                    commonfabric_core_ir::plan::SubPlanTarget::Reference { .. } => None,
                })
                .collect::<std::collections::BTreeSet<_>>();
            let imports = targets
                .iter()
                .map(|id| installed.get(id))
                .collect::<Option<Vec<_>>>()
                .ok_or("Unverified compiler import")?;
            let plan = commonfabric_core_verify::InstalledPlan::install_with_imports(
                &bytes[..prefix],
                PlanHash(hash),
                &imports,
            )
            .map_err(|_| "Invalid compiler declaration")?;
            if installed.insert(PlanHash(hash), plan).is_some() {
                return Err("Duplicate compiler declaration".into());
            }
            declarations.push((name, decoded.executable, debug, hash));
        }

        Ok(Self {
            declarations,
            version: version.ok_or("No compiler version")?,
            entry: request.entry.clone(),
            hash: compiled.plan_hash,
            lock: compiled.updated_lock,
        })
    }
    fn plans(&self) -> HostResult<Vec<SourcePlan<'_>>> {
        let plans = self
            .declarations
            .iter()
            .map(|(name, plan, debug, _)| {
                let (module, export) = name.split_once('#')?;
                Some(SourcePlan {
                    plan,
                    entry: if module == "entry" {
                        &self.entry
                    } else {
                        module
                    },
                    export,
                    debug: Some(debug),
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("Invalid declaration")?;

        Ok(plans)
    }
}

type Previous =
    std::collections::BTreeMap<commonfabric_core_ir::plan::LineageId, ([u8; 32], PlanLock)>;
impl Live {
    pub(super) fn previous_locks(&self, actor: core::PrincipalId) -> Result<Previous, AdminError> {
        let mut locks = Previous::new();
        for v in self.core.lineages(actor)? {
            if let Some(hash) = v.bundle_id {
                let (_, record) = self.core.source(actor, v.lineage)?;
                let lock = crate::source::decode_bundle(&record)
                    .ok()
                    .and_then(|b| b.lock)
                    .ok_or(call::ReasonClass::Invalid)?;
                locks.insert(v.lineage, (hash, lock));
            }
        }
        Ok(locks)
    }
}

pub(super) fn replay(
    save: Box<core::ReplaySave<'_>>,
    pool: &CompilePool,
    peer: &Peer,
    previous: &mut Previous,
) -> Result<commonfabric_core_store::log::EventOutcome, AdminError> {
    let invalid = |_| AdminError::Save(SaveRefusal::Compile);
    let bundle = save.bundle();
    let source = wire::SourceBundle {
        entry: bundle.entry.clone(),
        modules: bundle.modules.clone(),
        lock: bundle.lock.clone(),
    };
    let (req, response) = compile(pool, peer, &source, wire::LockMode::Check)
        .map_err(|_| SaveRefusal::Compile)
        .map_err(AdminError::Save)?;
    let CompileResponse::Analyzed {
        lineage,
        analysis,
        executable,
        bundle_hash,
    } = response
    else {
        return Err(AdminError::Save(SaveRefusal::Compile));
    };
    if req.bundle_hash().ok() != Some(bundle_hash) || peer.verified.live(now()).is_err() {
        return Err(call::ReasonClass::Policy.into());
    }
    let compiled = NativeEmitter
        .emit(&req, &lineage, &analysis, executable)
        .map_err(|_| AdminError::Save(SaveRefusal::Compile))?;
    let compiled = Prepared::new(&req, compiled).map_err(invalid)?;
    let plans = compiled.plans().map_err(invalid)?;
    let lineage = plans
        .last()
        .ok_or(call::ReasonClass::Invalid)?
        .plan
        .header
        .lineage;
    let files = SourceFiles {
        entry: req.entry,
        modules: req
            .modules
            .into_iter()
            .map(|(k, v)| (k, v.into_bytes()))
            .collect(),
        lock: source.lock.ok_or(call::ReasonClass::Invalid)?,
    };
    let hash = files.record(&compiled.version)?.bundle_hash;
    let lock = compiled
        .lock
        .upgrade_snapshot()
        .map_err(|_| call::ReasonClass::Invalid)?;
    let previous_lock = previous
        .get(&lineage)
        .map(|(hash, lock)| lock.upgrade_snapshot().map(|v| (*hash, v)))
        .transpose()
        .map_err(|_| call::ReasonClass::Invalid)?;
    let result = save.install(|| {
        Ok(CompiledSave {
            plans: &plans,
            files: &files,
            compiler_version: &compiled.version,
            lock: &lock,
            previous_lock: previous_lock.as_ref().map(|(h, v)| (Some(*h), v)),
            consumers: &[],
            diagnostics: vec![],
        })
    })?;
    previous.insert(lineage, (hash, compiled.lock));
    Ok(result)
}
