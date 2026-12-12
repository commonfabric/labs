//! Keeps source reads on demand and admits a completed compile as one
//! operation on the space's exclusive writer.

mod lower;
pub mod succession;
pub(crate) mod wire;

pub use lower::NativeEmitter;
use std::sync::Arc;

use commonfabric_core_compiler::{
    Analysis, CompileRequest, CompileResponse, CompiledPlan, Diagnostic, LockMode, PlanLock,
    SourceBundle, emit::Artifact, lock::Namespace,
};
use commonfabric_core_ir::plan::{ExecutablePlan, PlanHash, decode_executable, executable_hash};
use commonfabric_core_store::{
    binding::{self, SourceBundleRecord, SourceFiles, SourcePlan, Store, StoredSourceBundle},
    events::PrincipalId,
};
use commonfabric_core_verify::{succession::PlanSource, verify_plan};
use tokio::sync::oneshot;

use crate::{
    compile::{CompileError, CompilePool},
    exec_core::PatternSpace,
    queue::{Queue, Space, SpaceCore},
    session::Session,
};

/// Selects the executable and lock to verify from a compile worker's result.
pub trait PlanEmitter: Send + Sync + 'static {
    /// Receives no executable for a source-only module.
    fn emit(
        &self,
        request: &CompileRequest,
        lineage: &str,
        analysis: &Analysis,
        executable: Option<Box<CompiledPlan>>,
    ) -> Result<(Artifact, PlanLock), Vec<Diagnostic>>;

    /// Identifies the compiler build recorded alongside its output.
    fn version(&self) -> &str;
}

/// Result of installing a verified offer. A recompilation identifies the
/// predecessor and keeps its bundle hash (LIFE-61).
#[derive(Debug)]
pub struct Saved {
    pub source: PlanSource,
    pub recompiled_from: Option<PlanHash>,
    pub lock: PlanLock,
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
    Mismatch(PlanHash),
    InvalidSource,
    LockConflict,
    SourceChanged,
    Store(binding::Error),
}

impl From<binding::Error> for SaveError {
    fn from(error: binding::Error) -> Self {
        Self::Store(error)
    }
}

type Reply<T> = oneshot::Sender<Result<T, SaveError>>;

/// Binds an operator-provisioned owner and compiler to one running space.
/// Callers pass the authenticated actor, never an owner or artifact from the wire.
pub struct PatternService<'a> {
    space: PatternSpace,
    queue: Arc<Queue>,
    pool: &'a CompilePool,
    notify: Option<&'a (dyn Fn() + Sync)>,
    expected: Option<PlanHash>,
    emitter: Arc<dyn PlanEmitter>,
}

impl<'a> PatternService<'a> {
    /// Uses the worker's own space ID for the LIFE-59 decision.
    pub fn new(
        worker: &Space,
        owner: PrincipalId,
        pool: &'a CompilePool,
        emitter: Arc<dyn PlanEmitter>,
    ) -> crate::HostResult<Self> {
        let id = worker.queue.id.as_slice().try_into()?;
        Ok(Self::from_queue(
            worker.queue.clone(),
            PatternSpace { id, owner },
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
            pool,
            emitter,
        }
    }

    /// Compiles a canonical request and queues only a verified result.
    pub async fn save(&self, actor: PrincipalId, frame: &[u8]) -> Result<Saved, SaveError> {
        self.space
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
        self.space
            .authorize(actor, None)
            .map_err(|_| SaveError::Refused)?;
        let (reply, source) = oneshot::channel();
        self.queue
            .pattern(PatternCommand::Recompile { hash, reply }, 32)?;
        let stored = source.await.map_err(|_| SaveError::Busy)??;
        let bundle = decode_bundle(&stored)?;
        if bundle.lock.is_none() || bundle.entry != stored.entry {
            return Err(SaveError::InvalidSource);
        }
        let request = CompileRequest {
            entry: bundle.entry,
            modules: bundle.modules,
            lock: bundle.lock,
            lock_mode: LockMode::Check,
            limits: Default::default(),
        };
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
            .submit_with(actor, frame, move |request, response| {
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
            return Err(SaveError::Mismatch(offer.saved.source.plan_hash));
        }
        let size = offer.size;
        let (reply, saved) = oneshot::channel();
        self.queue.pattern(
            PatternCommand::Install {
                actor,
                space: self.space,
                offer: Box::new(offer),
                reply,
            },
            size,
        )?;
        if let Some(notify) = self.notify {
            notify();
        }
        saved.await.map_err(|_| SaveError::Busy)?
    }
}

pub(crate) enum PatternCommand {
    Fetch {
        session: Arc<Session>,
        hash: PlanHash,
        reply: Reply<StoredSourceBundle>,
    },
    Recompile {
        hash: PlanHash,
        reply: Reply<StoredSourceBundle>,
    },
    Install {
        actor: PrincipalId,
        space: PatternSpace,
        offer: Box<Offer>,
        reply: Reply<Saved>,
    },
}

impl PatternCommand {
    /// Executes at the same queue position as the permission and lock checks.
    pub(crate) fn run(self, store: &mut Store, core: &impl SpaceCore) {
        match self {
            Self::Fetch {
                session,
                hash,
                reply,
            } => {
                let result = if !session.closed.is_cancelled()
                    && !session.finished.is_cancelled()
                    && core.may_receive_plan(session.acting, hash)
                {
                    read(store, hash)
                } else {
                    Err(SaveError::Refused)
                };
                let _ = reply.send(result);
            }
            Self::Recompile { hash, reply } => {
                let _ = reply.send(read(store, hash));
            }
            Self::Install {
                actor,
                space,
                offer,
                reply,
            } => {
                let _ = reply.send(offer.install(store, space, actor));
            }
        }
    }
}

fn read(store: &Store, hash: PlanHash) -> Result<StoredSourceBundle, SaveError> {
    store.source_bundle(hash)?.ok_or(SaveError::NoSource)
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
                    String::from_utf8(bytes.clone()).map_err(|_| SaveError::InvalidSource)?,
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

pub(crate) struct Offer {
    plan: ExecutablePlan,
    source: SourceBundleRecord,
    files: SourceFiles,
    saved: Saved,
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
        let (lineage, bundle_hash, analysis, executable) = match response {
            CompileResponse::Rejected(errors) => return Err(SaveError::Diagnostics(errors)),
            CompileResponse::Analyzed {
                lineage,
                bundle_hash,
                analysis,
                executable,
            } => (lineage, bundle_hash, analysis, executable),
        };
        if request.bundle_hash().ok() != Some(bundle_hash) {
            return Err(SaveError::InvalidOutput);
        }
        let (artifact, lock) = emitter
            .emit(&request, &lineage, &analysis, executable)
            .map_err(SaveError::Diagnostics)?;
        let plan = decode_executable(&artifact.bytes).map_err(|_| SaveError::InvalidOutput)?;
        let verified = verify_plan(&plan).map_err(|_| SaveError::InvalidOutput)?;
        // A bundle has one lock lineage. Lowering derives a distinct
        // executable lineage for each pattern declared in the bundle.
        if verified.hash() != artifact.hash
            || lock.lineage != lineage
            || emitter.version().is_empty()
        {
            return Err(SaveError::InvalidOutput);
        }
        if let Some(prior) = &request.lock
            && (!extends(&lock, prior) || (request.lock_mode == LockMode::Check && &lock != prior))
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
                .map(|(path, text)| (path, text.into_bytes()))
                .collect(),
            lock: lock_bytes,
        };
        let source = files
            .record(emitter.version())
            .map_err(|_| SaveError::InvalidOutput)?;
        let bundle_hash = source.bundle_hash;
        let module_bytes: usize = files.modules.values().map(Vec::len).sum();
        // Recompilation reads an immutable input with LockMode::Check. Its
        // original store manifest may use a different codec from the compiler.
        let saved = Saved {
            source: PlanSource::new(&verified, previous.map_or(bundle_hash, |(_, hash)| hash)),
            recompiled_from: previous.map(|(hash, _)| hash),
            lock,
        };
        Ok(Self {
            size: artifact.bytes.len() + source.bytes.len() + module_bytes + files.lock.len(),
            plan,
            saved,
            source,
            files,
        })
    }

    fn install(
        self,
        store: &mut Store,
        space: PatternSpace,
        actor: PrincipalId,
    ) -> Result<Saved, SaveError> {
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
        let mut predecessor = None;
        for plan in store
            .retained_plans()?
            .into_iter()
            .filter(|p| p.header.lineage == lineage)
        {
            let hash = executable_hash(&plan).map_err(|_| SaveError::InvalidSource)?;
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
        if store.installation(lineage)?.is_some() {
            store.check_layout(&self.plan)?;
        }
        if self.saved.recompiled_from.is_some() {
            let stored = predecessor
                .filter(|s| s.bundle_hash == bundle_hash)
                .ok_or(SaveError::SourceChanged)?;
            if let Some(files) = stored.files {
                let source = SourceBundleRecord {
                    bytes: stored.bytes,
                    bundle_hash,
                    entry: files.entry.clone(),
                    compiler_version: self.source.compiler_version,
                };
                let item = SourcePlan {
                    plan: &self.plan,
                    entry: &stored.entry,
                    export: &stored.export,
                    debug: None,
                };
                store.install_plans_with_source(&[item], &source, Some(&files))?;
                return Ok(self.saved);
            }
            if self.source.bundle_hash != bundle_hash {
                return Err(SaveError::SourceChanged);
            }
        }
        let item = SourcePlan {
            plan: &self.plan,
            entry: &self.files.entry,
            export: "default",
            debug: None,
        };
        store.install_plans_with_source(&[item], &self.source, Some(&self.files))?;
        Ok(self.saved)
    }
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
