//! Keeps source reads on demand and admits a completed compile as one
//! operation on the space's exclusive writer.

pub(crate) mod created;
mod lower;
pub(crate) mod wire;

pub use lower::NativeEmitter;
#[doc(hidden)]
#[cfg(feature = "measure")]
pub use lower::other_compiler;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use commonfabric_core_abi::outcome::{Disposition, Outcome, Positions, Shown, Value};
use commonfabric_core_compiler::{
    Analysis, CompileRequest, CompileResponse, CompiledPlan, Diagnostic, LockMode, PlanLock,
    Severity, SourceBundle, lock::Namespace,
};
use commonfabric_core_exec::{
    roles::SpaceRoles,
    space_instance::{CompiledSave, CreatedPlans, CreatedSources, SaveRefusal, SpaceInstance},
    upgrade::record_writer_changes,
};
use commonfabric_core_ir::plan::{PlanHash, SubPlanTarget, decode_plan, executable_hash};
use commonfabric_core_store::space::writer_audit::WriterChanges;
use commonfabric_core_store::{
    binding::{self, SourceBundleRecord, SourceFiles, SourcePlan, Store, StoredSourceBundle},
    events::{AdmittedEvent, PrincipalId},
    members::Members,
    sequencer::Sequencer,
};
use commonfabric_core_verify::{InstalledPlan, PlanSource};
use tokio::sync::oneshot;

use crate::{
    compile::{CompileError, CompilePool},
    exec_core::PatternSpace,
    queue::{Queue, Space, SpaceCore},
};

/// Supplies the complete compilation for independent graph verification.
pub trait PlanEmitter: Send + Sync + 'static {
    /// Receives no executable for a source-only module.
    fn emit(
        &self,
        request: &CompileRequest,
        lineage: &str,
        analysis: &Analysis,
        executable: Option<Box<CompiledPlan>>,
    ) -> Result<Box<CompiledPlan>, Vec<Diagnostic>>;
}

/// Result of installing a verified offer. A recompilation identifies the
/// predecessor and keeps its bundle hash (LIFE-61).
#[derive(Debug)]
pub struct Saved<T = Outcome> {
    pub outcome: T,
    pub source: PlanSource,
    pub sub_plan_hashes: Vec<PlanHash>,
    pub recompiled_from: Option<PlanHash>,
    pub lock: PlanLock,
    /// Source notices for the owner who requested this installation.
    pub diagnostics: Vec<Diagnostic>,
}

/// A failed save leaves the installed plan and its source intact.
#[derive(Debug)]
pub enum SaveError {
    Refused,
    NoSource,
    Busy,
    Compile(CompileError),
    Diagnostics(Vec<Diagnostic>),
    InvalidOutput,
    Mismatch(PlanHash, String),
    InvalidSource,
    LockConflict,
    SourceChanged,
    /// The installation did not fit in one commit (STORE-83).
    TooLarge,
    Store(binding::Error),
}

impl From<binding::Error> for SaveError {
    fn from(error: binding::Error) -> Self {
        Self::Store(error)
    }
}

type Reply<T> = oneshot::Sender<Result<T, SaveError>>;

/// Binds a compiler to one running space.
/// Callers pass the authenticated actor, never an owner or artifact from the wire.
pub struct PatternService<'a> {
    space: PatternSpace,
    queue: Arc<Queue>,
    pool: &'a CompilePool,
    notify: Option<&'a (dyn Fn() + Sync)>,
    expected: Option<PlanHash>,
    pub(crate) receipt: Option<&'a std::sync::OnceLock<Outcome>>,
    emitter: Arc<dyn PlanEmitter>,
}

impl<'a> PatternService<'a> {
    /// Uses the worker's own space ID for the LIFE-59 decision.
    pub fn new(
        worker: &Space,
        pool: &'a CompilePool,
        emitter: Arc<dyn PlanEmitter>,
    ) -> crate::HostResult<Self> {
        let id = worker.queue.id.as_slice().try_into()?;
        Ok(Self::from_queue(
            worker.queue.clone(),
            PatternSpace {
                id,
                roles: SpaceRoles::default(),
            },
            pool,
            emitter,
        ))
    }

    pub(crate) fn from_queue(
        queue: Arc<Queue>,
        space: PatternSpace,
        pool: &'a CompilePool,
        emitter: Arc<dyn PlanEmitter>,
    ) -> Self {
        debug_assert_eq!(queue.id, space.id);
        Self {
            space,
            queue,
            notify: None,
            expected: None,
            receipt: None,
            pool,
            emitter,
        }
    }

    /// Compiles a canonical request and queues only a verified result.
    pub async fn save(&self, actor: PrincipalId, frame: &[u8]) -> Result<Saved, SaveError> {
        let mut space = self.space.clone();
        space.roles = space
            .roles
            .with_members(&membership(&self.queue, self.notify).await?);
        space
            .authorize(actor, None)
            .map_err(|_| SaveError::Refused)?;
        self.compile_and_install(actor, frame, None).await
    }

    /// Explicitly recompiles a stored entry with its exact lock. A concurrent
    /// replacement of its source invalidates the offer before installation.
    pub async fn recompile_plan(
        &self,
        actor: PrincipalId,
        hash: PlanHash,
    ) -> Result<Saved, SaveError> {
        let (reply, source) = oneshot::channel();
        self.queue.pattern(
            PatternCommand::Recompile {
                hash,
                actor,
                space: self.space.clone(),
                reply,
            },
            32,
        )?;
        let stored = source.await.map_err(|_| SaveError::Busy)??;
        let request = stored_request(&stored)?;
        let frame = request.encode().map_err(|_| SaveError::InvalidSource)?;
        self.compile_and_install(actor, &frame, Some((hash, stored.bundle_hash)))
            .await
    }

    async fn compile_and_install(
        &self,
        actor: PrincipalId,
        frame: &[u8],
        previous: Option<(PlanHash, [u8; 32])>,
    ) -> Result<Saved, SaveError> {
        let emitter = self.emitter.clone();
        let compiled = self
            .pool
            .submit_with(actor, frame, true, move |request, response| {
                Ok(Offer::verify(request, response, emitter.as_ref(), previous))
            })
            .map_err(SaveError::Compile)?;
        let offer = compiled
            .await
            .map_err(|_| SaveError::Busy)?
            .map_err(SaveError::Compile)??;
        if self
            .expected
            .is_some_and(|hash| hash != offer.saved.source.plan_hash)
        {
            return Err(SaveError::Mismatch(
                offer.saved.source.plan_hash,
                offer.source.compiler_version,
            ));
        }
        let size = offer.size;
        let (reply, saved) = oneshot::channel();
        self.queue
            .install(actor, size, |admission, time| PatternCommand::Install {
                admission,
                time,
                space: self.space.clone(),
                offer: Box::new(offer),
                reply,
            })?;
        if let Some(notify) = self.notify {
            notify();
        }
        let saved = saved.await.map_err(|_| SaveError::Busy)??;
        if let Some(receipt) = self.receipt {
            let _ = receipt.set(saved.outcome.clone());
        }
        Ok(saved)
    }
}

/// Obtains the writer's shared relation without opening another store.
pub(crate) async fn membership(
    queue: &Queue,
    notify: Option<&(dyn Fn() + Sync)>,
) -> Result<Members, SaveError> {
    let (reply, receiver) = oneshot::channel();
    queue.pattern(PatternCommand::Membership(reply), 0)?;
    if let Some(notify) = notify {
        notify();
    }
    receiver.await.map_err(|_| SaveError::Busy)
}

pub(crate) enum PatternCommand {
    Membership(oneshot::Sender<Members>),
    Recompile {
        actor: PrincipalId,
        space: PatternSpace,
        hash: PlanHash,
        reply: Reply<StoredSourceBundle>,
    },
    Install {
        admission: AdmittedEvent,
        time: i64,
        space: PatternSpace,
        offer: Box<Offer>,
        reply: Reply<Saved>,
    },
}

impl PatternCommand {
    /// Executes at the same queue position as the permission and lock checks.
    pub(crate) fn run(
        self,
        sequencer: &mut Sequencer<'_>,
        core: &mut (impl SpaceCore + 'static),
        max_bytes: usize,
    ) -> crate::HostResult<()> {
        let store = sequencer.store();
        match self {
            Self::Membership(reply) => {
                let _ = reply.send(store.members().clone());
            }
            Self::Recompile {
                hash,
                actor,
                mut space,
                reply,
            } => {
                space.roles = space.roles.with_members(store.members());
                let result = space
                    .authorize(actor, None)
                    .map_err(|_| SaveError::Refused)
                    .and_then(|_| read(store, hash))
                    .and_then(|stored| {
                        let history = store.source_history(hash)?;
                        if !history.is_empty() && !history.iter().any(|(plan, _)| *plan == hash) {
                            return Err(SaveError::InvalidSource);
                        }
                        Ok(stored)
                    });
                let _ = reply.send(result);
            }
            Self::Install {
                admission,
                time,
                space,
                offer,
                reply,
            } => {
                let mut offer = *offer;
                let (changes, upgrades) = match offer.prepare(store, space, admission.principal()) {
                    Ok(changes) => changes,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return Ok(());
                    }
                };
                let plans = offer.source_plans();
                let install = SpaceInstance::worker_save_receipt(
                    store,
                    &admission,
                    &plans,
                    &offer.files,
                    &offer.source,
                    changes,
                )
                .and_then(|receipt| {
                    binding::SourceInstall::with_receipt(
                        admission,
                        time,
                        &plans,
                        &offer.source,
                        &offer.files,
                        Some(receipt),
                    )
                    .map(|install| install.with_created(upgrades))
                });
                let install = match install {
                    Ok(install) if install.byte_len() <= max_bytes => install,
                    Ok(_) => {
                        let _ = reply.send(Err(SaveError::Compile(CompileError::SizeLimit)));
                        return Ok(());
                    }
                    Err(error) => {
                        let _ = reply.send(Err(SaveError::Store(error)));
                        return Ok(());
                    }
                };
                match sequencer.save_source(install, core.pattern_image()) {
                    Ok(report) if report.refused > 0 => {
                        // The refused event is still a batch of its own.
                        core.pattern_committed();
                        let _ = reply.send(Err(SaveError::TooLarge));
                    }
                    Ok(report) => {
                        core.pattern_committed();
                        let [(_, commonfabric_core_store::log::EventOutcome::Accepted(digest))] =
                            report.outcomes.as_slice()
                        else {
                            return Err("Missing source installation receipt".into());
                        };
                        let outcome = Outcome {
                            not_kept: vec![],
                            observation: None,
                            event: None,
                            request: None,
                            generation: report.durable.generation,
                            disposition: Disposition::Committed {
                                positions: Positions {
                                    space: report.durable.space_position,
                                    user: None,
                                },
                                result: Shown::Value(Value::Bytes(digest.clone())),
                                minted: Vec::new(),
                            },
                        };
                        if !offer.saved.sub_plan_hashes.is_empty() {
                            // The commit stands even if a notice cannot be made.
                            match offer.held_back(sequencer.store()) {
                                Ok(notices) => offer.saved.diagnostics.extend(notices),
                                Err(error) => eprintln!(
                                    "Created instances of a save were not compared: {error:?}"
                                ),
                            }
                        }
                        let saved = offer.saved;
                        let _ = reply.send(Ok(Saved {
                            outcome,
                            source: saved.source,
                            sub_plan_hashes: saved.sub_plan_hashes,
                            recompiled_from: saved.recompiled_from,
                            lock: saved.lock,
                            diagnostics: saved.diagnostics,
                        }));
                    }
                    Err(error) => {
                        // The sequencer fences further submissions after a failed write.
                        let message = error.to_string();
                        let _ = reply.send(Err(SaveError::Store(error)));
                        return Err(message.into());
                    }
                }
            }
        }
        Ok(())
    }
}

fn read(store: &Store, hash: PlanHash) -> Result<StoredSourceBundle, SaveError> {
    store.source_bundle(hash)?.ok_or(SaveError::NoSource)
}

/// The request that compiles a stored bundle again with its stored lock
/// (LIFE-61). A bundle without a lock is refused, because a fresh lock would
/// give its declarations other identifiers.
pub(crate) fn stored_request(stored: &StoredSourceBundle) -> Result<CompileRequest, SaveError> {
    let bundle = decode_bundle(stored)?;
    if bundle.lock.is_none() {
        return Err(SaveError::InvalidSource);
    }
    Ok(CompileRequest {
        entry: bundle.entry,
        modules: bundle.modules,
        lock: bundle.lock,
        edits: Default::default(),
        lock_mode: LockMode::Stored,
        limits: Default::default(),
    })
}

/// What the compiler gives for a stored bundle.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FromSource {
    pub version: String,
    /// The plans that the entry pattern's plan links, directly or not.
    pub linked: Vec<PlanHash>,
}

/// Compiles a stored bundle again and returns the result if the entry
/// pattern's plan is `expected`, and `None` if it is another plan or the bundle
/// does not compile. An error says only that the compile did not finish.
pub(crate) async fn compiled_plan(
    pool: &CompilePool,
    principal: PrincipalId,
    stored: &StoredSourceBundle,
    expected: PlanHash,
) -> Result<Option<FromSource>, CompileError> {
    let Some(frame) = stored_request(stored)
        .ok()
        .and_then(|request| request.encode().ok())
    else {
        return Ok(None);
    };
    let compiled = pool.submit_with(principal, &frame, false, move |request, response| {
        let offer = Offer::verify(request, response, &NativeEmitter, None);
        Ok(offer
            .ok()
            .filter(|offer| offer.saved.source.plan_hash == expected)
            .map(|offer| {
                let plans = offer.plans.iter();
                let hashes = plans.map(|plan| plan.installed.verified().hash());
                FromSource {
                    linked: hashes.filter(|&hash| hash != expected).collect(),
                    version: offer.source.compiler_version,
                }
            }))
    })?;
    compiled.await.map_err(|_| CompileError::CompilerFailed)?
}

/// Decodes both the compiler's canonical bundle and the store's file manifest.
pub(crate) fn decode_bundle(stored: &StoredSourceBundle) -> Result<SourceBundle, SaveError> {
    if let Some(files) = &stored.files {
        let lock = std::str::from_utf8(&files.lock).map_err(|_| SaveError::InvalidSource)?;
        let modules = files
            .modules
            .iter()
            .map(|(path, bytes)| {
                Ok((
                    path.clone(),
                    commonfabric_core_ir::bundle::source_text(path, bytes)
                        .map_err(|_| SaveError::InvalidSource)?,
                ))
            })
            .collect::<Result<_, SaveError>>()?;
        return Ok(SourceBundle {
            entry: files.entry.clone(),
            modules,
            lock: Some(PlanLock::parse(lock).map_err(|_| SaveError::InvalidSource)?),
        });
    }
    SourceBundle::decode(&stored.bytes, stored.bundle_hash).map_err(|_| SaveError::InvalidSource)
}

struct Declaration {
    installed: InstalledPlan,
    entry: String,
    export: String,
    debug: Vec<u8>,
}

pub(crate) struct Offer {
    plans: Vec<Declaration>,
    source: SourceBundleRecord,
    files: SourceFiles,
    saved: Saved<()>,
    size: usize,
}

impl Offer {
    /// Binds the analysis, executable identity and returned lock to the same compile.
    fn verify(
        request: CompileRequest,
        response: CompileResponse,
        emitter: &dyn PlanEmitter,
        previous: Option<(PlanHash, [u8; 32])>,
    ) -> Result<Self, SaveError> {
        let (lineage, bundle_hash, analysis, executable, diagnostics) = match response {
            CompileResponse::Rejected(errors) => return Err(SaveError::Diagnostics(errors)),
            CompileResponse::Analyzed {
                lineage,
                bundle_hash,
                analysis,
                executable,
                diagnostics,
            } => (lineage, bundle_hash, analysis, executable, diagnostics),
        };
        if request.bundle_hash().ok() != Some(bundle_hash) {
            return Err(SaveError::InvalidOutput);
        }
        if diagnostics.iter().any(|d| d.severity == Severity::Error) {
            return Err(SaveError::Diagnostics(diagnostics));
        }
        let compiled = emitter
            .emit(&request, &lineage, &analysis, executable)
            .map_err(SaveError::Diagnostics)?;
        let lock = compiled.updated_lock;
        if lock.lineage != lineage {
            return Err(SaveError::InvalidOutput);
        }
        let mut version = None;
        let mut plans = Vec::<Declaration>::new();
        let mut indices = BTreeMap::<PlanHash, usize>::new();
        let mut size = diagnostics.capacity() * size_of::<Diagnostic>();
        for d in &diagnostics {
            size += d.file.capacity() + d.rule.capacity() + d.message.capacity();
        }
        let links = compiled
            .links
            .into_iter()
            .map(|p| (p.root, p.plan_bytes, p.plan_hash, p.debug_frame));
        let root = (
            compiled.root,
            compiled.plan_bytes,
            compiled.plan_hash,
            compiled.debug_frame,
        );
        for (name, mut bytes, hash, debug) in links.chain([root]) {
            let hash = PlanHash(hash);
            let (module, export) = name.split_once('#').ok_or(SaveError::InvalidOutput)?;
            let entry = if module == "entry" {
                &request.entry
            } else {
                module
            };
            if export.is_empty()
                || !request.modules.contains_key(entry)
                || indices.contains_key(&hash)
            {
                return Err(SaveError::InvalidOutput);
            }
            let prefix = bytes.len();
            bytes.extend_from_slice(&debug);
            size += bytes.len();
            let decoded = decode_plan(&bytes).map_err(|_| SaveError::InvalidOutput)?;
            // The isolated compiler identifies its own build in each
            // authenticated debug frame.
            let build = decoded
                .debug
                .ok_or(SaveError::InvalidOutput)?
                .compiler_version;
            if build.is_empty()
                || version
                    .replace(build.clone())
                    .is_some_and(|prior| prior != build)
                || crate::auth::hex(&decoded.executable.header.lineage.0) != lineage
            {
                return Err(SaveError::InvalidOutput);
            }
            // Each static target must have passed admission earlier in this compile.
            let targets = decoded
                .executable
                .sub_plans
                .values()
                .filter_map(|sub| match sub.target {
                    SubPlanTarget::Plan { hash } => Some(hash),
                    SubPlanTarget::Reference { .. } => None,
                })
                .collect::<BTreeSet<_>>();
            let imports = targets
                .iter()
                .map(|id| {
                    let index = indices.get(id).ok_or(SaveError::InvalidOutput)?;
                    Ok(&plans[*index].installed)
                })
                .collect::<Result<Vec<_>, SaveError>>()?;
            let installed = InstalledPlan::install_with_imports(&bytes[..prefix], hash, &imports)
                .map_err(|_| SaveError::InvalidOutput)?;
            indices.insert(hash, plans.len());
            plans.push(Declaration {
                installed,
                entry: entry.into(),
                export: export.into(),
                debug,
            });
        }
        let (root, links) = plans.split_last().ok_or(SaveError::InvalidOutput)?;
        let verified = root.installed.verified();
        if let Some(prior) = &request.lock
            && (!extends(&lock, prior) || (request.lock_mode.keeps_numbers() && &lock != prior))
        {
            return Err(SaveError::LockConflict);
        }
        let lock_bytes = lock
            .to_json()
            .map(String::into_bytes)
            .map_err(|_| SaveError::InvalidOutput)?;
        let files = SourceFiles {
            entry: request.entry,
            modules: request
                .modules
                .into_iter()
                .map(commonfabric_core_ir::bundle::file_bytes)
                .collect::<std::result::Result<_, _>>()
                .map_err(|_| SaveError::InvalidSource)?,
            lock: lock_bytes,
        };
        let source = files
            .record(version.ok_or(SaveError::InvalidOutput)?)
            .map_err(|_| SaveError::InvalidOutput)?;
        let bundle_hash = source.bundle_hash;
        let module_bytes: usize = files.modules.values().map(Vec::len).sum();
        // Recompilation reads an immutable input with LockMode::Stored. Its
        // original store manifest may use a different codec from the compiler.
        let saved = Saved {
            outcome: (),
            source: PlanSource::new(&verified, previous.map_or(bundle_hash, |(_, hash)| hash)),
            sub_plan_hashes: links
                .iter()
                .map(|d| d.installed.verified().hash())
                .collect(),
            recompiled_from: previous.map(|(hash, _)| hash),
            lock,
            diagnostics,
        };
        Ok(Self {
            size: size + source.bytes.len() + module_bytes + files.lock.len(),
            plans,
            saved,
            source,
            files,
        })
    }

    fn prepare(
        &mut self,
        store: &Store,
        mut space: PatternSpace,
        actor: PrincipalId,
    ) -> Result<(WriterChanges, Vec<binding::CreatedUpgrade>), SaveError> {
        space.roles = space.roles.with_members(store.members());
        let PlanSource {
            lineage,
            plan_hash,
            bundle_hash,
        } = self.saved.source;
        space
            .authorize(actor, Some((lineage, plan_hash)))
            .map_err(|_| SaveError::Refused)?;
        // The store retains multiple versions without a current-lock index.
        // Check every reservation in this lineage under the exclusive writer.
        let active = store.active_plan(lineage)?;
        let mut retained = BTreeMap::new();
        let mut predecessor = None;
        for plan in store.retained_plans()? {
            let hash = executable_hash(&plan).map_err(|_| SaveError::InvalidSource)?;
            let same = plan.header.lineage == lineage;
            retained.insert(hash, plan);
            if !same {
                continue;
            }
            if let Some(stored) = store.source_bundle(hash)? {
                if let Some(lock) = decode_bundle(&stored)?.lock
                    && !extends(&self.saved.lock, &lock)
                {
                    return Err(SaveError::LockConflict);
                }
                if self.saved.recompiled_from == Some(hash) {
                    predecessor = Some(stored);
                }
            }
        }
        // Running instances need a migration before their layout can change.
        if store.is_lineage_followed(lineage.0)? {
            return Err(SaveError::Refused);
        }
        if store.installation(lineage)?.is_some() {
            store.check_layout(self.plans.last().unwrap().installed.verified().executable())?;
        }
        if self.saved.recompiled_from.is_some() {
            let stored = predecessor
                .filter(|s| s.bundle_hash == bundle_hash)
                .ok_or(SaveError::SourceChanged)?;
            if let Some(files) = stored.files {
                self.source.bytes = stored.bytes;
                self.source.bundle_hash = bundle_hash;
                self.files = files;
            } else if self.source.bundle_hash != bundle_hash {
                return Err(SaveError::SourceChanged);
            }
        }
        let Some(previous) = active else {
            return Ok((record_writer_changes(&[]), vec![]));
        };
        let mut changes = if previous == plan_hash {
            record_writer_changes(&[])
        } else {
            self.check_update(store, previous, retained)?
        };
        let created = CreatedPlans { store };
        if !store.read(|s| s.tracks_instances())?
            || (self.saved.sub_plan_hashes.is_empty()
                && store.read(|s| s.created_plans(lineage))?.is_empty())
        {
            return Ok((changes, vec![]));
        }
        let upgrades = self.with_created(&created, |compiled| {
            let verified = self
                .plans
                .iter()
                .map(|d| d.installed.verified())
                .collect::<Vec<_>>();
            match created.worker_upgrades(compiled, previous, &verified, &mut changes)? {
                Ok(upgrades) => Ok(upgrades),
                Err(SaveRefusal::Created { plan, reason }) => {
                    let message = created::refusal_message(store, plan, reason, &self.saved.lock)?;
                    Err(SaveError::Diagnostics(vec![Diagnostic {
                        file: self.files.entry.clone(),
                        line: 1,
                        column: 1,
                        rule: created::created_rule(reason).into(),
                        severity: Severity::Error,
                        message,
                    }]))
                }
                Err(_) => Err(SaveError::Refused),
            }
        })?;
        Ok((changes, upgrades))
    }

    fn with_created<T>(
        &self,
        created: &CreatedPlans<'_>,
        run: impl FnOnce(&CompiledSave<'_>) -> Result<T, SaveError>,
    ) -> Result<T, SaveError> {
        let locks = created::parse_locks(created.created_locks(self.saved.source.lineage)?);
        let lock = self
            .saved
            .lock
            .upgrade_snapshot()
            .map_err(|_| SaveError::LockConflict)?;
        run(&CompiledSave {
            plans: &self.source_plans(),
            files: &self.files,
            compiler_version: &self.source.compiler_version,
            lock: &lock,
            previous_lock: None,
            recompiled: None,
            created: CreatedSources {
                locks: &created::lock_snapshots(&locks),
                recompiled: &[],
            },
            consumers: &[],
            diagnostics: vec![],
        })
    }

    fn held_back(&self, store: &Store) -> Result<Vec<Diagnostic>, SaveError> {
        if !store.read(|s| s.tracks_instances())? {
            return Ok(vec![]);
        }
        let created = CreatedPlans { store };
        self.with_created(&created, |compiled| {
            let held =
                created.created_held_back(compiled, |i| Ok(self.plans[i].installed.verified()))?;
            held.into_iter()
                .map(|held| {
                    Ok(Diagnostic {
                        file: self.files.entry.clone(),
                        line: 1,
                        column: 1,
                        rule: created::created_rule(held.reason).into(),
                        severity: Severity::Notice,
                        message: created::held_message(store, held, &self.saved.lock)?,
                    })
                })
                .collect()
        })
    }

    fn check_update(
        &self,
        store: &Store,
        hash: PlanHash,
        mut retained: BTreeMap<PlanHash, commonfabric_core_ir::plan::ExecutablePlan>,
    ) -> Result<WriterChanges, SaveError> {
        use commonfabric_core_verify::upgrade::LockUpgradeInput;
        let plan = retained.remove(&hash).ok_or(SaveError::InvalidSource)?;
        let candidate = self.plans.last().unwrap().installed.verified();
        if plan.relations == candidate.relations && plan.policies == candidate.policies {
            return Ok(record_writer_changes(&[]));
        }
        let prior = store.source_bundle(hash)?.ok_or(SaveError::InvalidSource)?;
        let lock = decode_bundle(&prior)?.lock.ok_or(SaveError::LockConflict)?;
        let before = lock
            .upgrade_snapshot()
            .map_err(|_| SaveError::LockConflict)?;
        let after = self
            .saved
            .lock
            .upgrade_snapshot()
            .map_err(|_| SaveError::LockConflict)?;
        commonfabric_core_exec::upgrade::immediate_writer_changes(
            &plan,
            hash,
            &candidate,
            LockUpgradeInput {
                current: &before,
                candidate: &after,
            },
            |id| {
                retained
                    .remove(&id)
                    .ok_or(binding::Error::Format("Missing predecessor import"))
            },
        )?
        .ok_or(SaveError::Refused)
    }

    fn source_plans(&self) -> Vec<SourcePlan<'_>> {
        self.plans
            .iter()
            .map(|d| SourcePlan {
                plan: d.installed.verified().executable(),
                entry: &d.entry,
                export: &d.export,
                debug: Some(&d.debug),
            })
            .collect()
    }
}

#[test]
fn offers_charge_notices_to_the_queue_and_refuse_analyzed_errors() {
    let request = CompileRequest {
        entry: "main.ts".into(),
        modules: [(
            "main.ts".into(),
            r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const App=pattern((s:PatternState<{title:string}>)=>({title:s.title}));"#
                .into(),
        )]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        limits: Default::default(),
        edits: Default::default(),
    };
    let response = commonfabric_core_compiler::compile_in_process(&request);
    let verify = |severity| {
        let mut response = response.clone();
        let CompileResponse::Analyzed { diagnostics, .. } = &mut response else {
            panic!("expected a compiled pattern");
        };
        if let Some(severity) = severity {
            diagnostics.push(Diagnostic {
                file: request.entry.clone(),
                line: 2,
                column: 1,
                rule: "D18".into(),
                severity,
                message: "x".repeat(4096),
            });
        }
        Offer::verify(request.clone(), response, &NativeEmitter, None)
    };
    let base = verify(None).unwrap();
    let with_notice = verify(Some(Severity::Notice)).unwrap();
    assert!(with_notice.size >= base.size + 4096 + size_of::<Diagnostic>());
    assert!(matches!(
        verify(Some(Severity::Error)),
        Err(SaveError::Diagnostics(errors)) if errors[0].rule == "D18"
    ));
}

/// LIFE-56 preserves active names and retired identifiers in their original scopes.
fn extends(next: &PlanLock, old: &PlanLock) -> bool {
    fn contains(next: &Namespace, old: &Namespace) -> bool {
        let retired = next
            .retired
            .iter()
            .collect::<std::collections::BTreeSet<_>>();
        old.active
            .iter()
            .all(|(name, id)| next.active.get(name) == Some(id))
            && old.retired.iter().all(|id| retired.contains(id))
    }
    next.version == old.version
        && next.lineage == old.lineage
        && contains(&next.relations, &old.relations)
        && contains(&next.derived_sites, &old.derived_sites)
        && contains(&next.handlers, &old.handlers)
        && contains(&next.views, &old.views)
        && contains(&next.templates, &old.templates)
        && contains(&next.exports, &old.exports)
        && contains(&next.policies, &old.policies)
        && old
            .fields
            .iter()
            .all(|(id, scope)| next.fields.get(id).is_some_and(|n| contains(n, scope)))
}
