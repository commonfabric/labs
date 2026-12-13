//! Explicit LIFE-61 recompilation and LIFE-62 installation history.
//! Only authenticated statements can carry trust across installations.

mod history;
mod trust;

use std::ops::Deref;

use commonfabric_core_store::binding::{SourceBundleRecord, SourceFiles, SourcePlan};

use super::*;
pub use history::Installation;
pub use trust::*;

/// LIFE-59 and LIFE-60. The authenticated space supplies the membership.
/// Add the proof for a published successor version here once specified.
/// DATA-72 instantiation is admitted by its creating write.
pub fn can_upgrade_plan(
    members: &Members,
    actor: PrincipalId,
    _space_id: [u8; 32],
    _lineage: LineageId,
    _candidate: &VerifiedPlan<'_>,
) -> bool {
    role(members, actor, false) == Some(Role::Owner)
}

/// The declaration and complete compile inputs of a manifest-backed save.
pub struct Declaration<'a> {
    pub files: &'a SourceFiles,
    pub entry: &'a str,
    pub export: &'a str,
    pub debug: Option<&'a [u8]>,
}

// The migration engine passes this event to the staging factory and the
// original event to publication. Both see the same source record.
struct UpgradeEvent<'a> {
    event: super::UpgradeEvent<'a>,
    declaration: Option<Declaration<'a>>,
}

impl<'a> Deref for UpgradeEvent<'a> {
    type Target = super::UpgradeEvent<'a>;

    fn deref(&self) -> &Self::Target {
        &self.event
    }
}

#[path = "../migration.rs"]
mod migration;

mod cutover {
    use super::super::cutover as generation;
    use super::*;
    pub(in crate::upgrade) use generation::{Background, Version};

    pub(super) struct Stage;

    impl Stage {
        pub(super) fn create(
            home: &Store,
            event: &UpgradeEvent<'_>,
            plan: &VerifiedPlan<'_>,
        ) -> Result<generation::Stage> {
            let Some(declaration) = &event.declaration else {
                return generation::Stage::create(home, event, plan);
            };
            let source = event.source.ok_or(Error::MissingSource)?;
            let plain = super::super::UpgradeEvent {
                source: None,
                ..event.event
            };
            let mut stage = generation::Stage::create(home, &plain, plan)?;
            stage.store.install_plans_with_source(
                &[SourcePlan {
                    plan,
                    entry: declaration.entry,
                    export: declaration.export,
                    debug: declaration.debug,
                }],
                source,
                Some(declaration.files),
            )?;
            Ok(stage)
        }
    }
}

/// A migration with its publication metadata. The engine holds the exclusive
/// writer from admission through the last live batch and cutover.
pub struct UpgradeEngine<'a, 's> {
    engine: migration::UpgradeEngine<'a, 's>,
    ingress: u64,
    source: Option<&'a SourceBundleRecord>,
}

impl<'a, 's> UpgradeEngine<'a, 's> {
    pub fn begin(
        space: &'a mut UpgradeSpace<'s>,
        input: UpgradeCheckInput<'a>,
        event: super::UpgradeEvent<'a>,
        budget: MigrationTurnBudget,
    ) -> Result<Self> {
        Self::stage(space, input, event, None, budget)
    }

    /// Installs a manifest and every file it references before publication.
    pub fn begin_with_files(
        space: &'a mut UpgradeSpace<'s>,
        input: UpgradeCheckInput<'a>,
        event: super::UpgradeEvent<'a>,
        declaration: Declaration<'a>,
        budget: MigrationTurnBudget,
    ) -> Result<Self> {
        Self::stage(space, input, event, Some(declaration), budget)
    }

    fn stage(
        space: &'a mut UpgradeSpace<'s>,
        input: UpgradeCheckInput<'a>,
        event: super::UpgradeEvent<'a>,
        declaration: Option<Declaration<'a>>,
        budget: MigrationTurnBudget,
    ) -> Result<Self> {
        let ingress = event.ingress;
        let source = event.source;
        let engine = migration::UpgradeEngine::begin(
            space,
            input,
            UpgradeEvent { event, declaration },
            budget,
        )?;
        Ok(Self {
            engine,
            ingress,
            source,
        })
    }

    pub fn space(&self) -> &UpgradeSpace<'s> {
        self.engine.space()
    }

    pub fn submit(
        &mut self,
        relation: RelationId,
        events: Vec<QueuedEvent>,
        handler: &mut impl BatchHandler,
        options: BatchOptions<'_>,
    ) -> Result<BatchReport> {
        self.engine.submit(relation, events, handler, options)
    }

    pub fn ready(&self) -> bool {
        self.engine.ready()
    }

    pub fn wait_for_batch(&mut self) -> Result<()> {
        self.engine.wait_for_batch()
    }

    pub fn turn(&mut self) -> Result<()> {
        self.engine.turn()
    }

    pub fn turns_run(&self) -> usize {
        self.engine.turns_run()
    }

    pub fn dirty_rows(&self) -> usize {
        self.engine.dirty_rows()
    }

    pub fn cutover(self) -> Result<UpgradeReport> {
        if self.engine.ready() {
            history::prepare(self.engine.space(), self.ingress, self.source)?;
        }
        self.engine.cutover()
    }
}

/// Host inputs for an explicit compile event. Both plans use the same lock.
pub struct Recompile<'a> {
    pub actor: PrincipalId,
    pub ingress: u64,
    pub now_ms: i64,
    pub lock: &'a LockSnapshot<'a>,
    pub consumers: &'a [ConsumerContract<'a>],
}

impl UpgradeSpace<'_> {
    /// Reads only the active generation. Opening a space has no compiler.
    pub fn recompile_from_stored_bundle(
        &mut self,
        request: Recompile<'_>,
        compile: impl FnOnce(&SourceBundleRecord, &SourceFiles) -> Result<(ExecutablePlan, String)>,
    ) -> Result<UpgradeReport> {
        let current = self.plan().clone();
        let current = verify_plan(&current).map_err(|_| Error::StalePlan)?;
        if !can_upgrade_plan(
            self.home.members(),
            request.actor,
            self.space_id,
            current.header.lineage,
            &current,
        ) {
            return Err(Error::Unauthorized);
        }
        let stored = self
            .installed()
            .source_bundle(self.hash())?
            .ok_or(Error::MissingSource)?;
        let files = stored.files.ok_or(Error::MissingSource)?;
        let mut source = files.record(stored.compiler_version)?;
        if source.bundle_hash != stored.bundle_hash || source.bytes != stored.bytes {
            return Err(Error::InvalidSource);
        }
        let (candidate, version) = compile(&source, &files)?;
        if version.is_empty() || version == source.compiler_version {
            return Err(Error::InvalidSource);
        }
        source.compiler_version = version;
        let candidate = verify_plan(&candidate).map_err(|_| Error::StalePlan)?;
        let mut input = UpgradeCheckInput::new(
            &current,
            &candidate,
            LockUpgradeInput {
                current: request.lock,
                candidate: request.lock,
            },
        );
        input.consumers = request.consumers;
        let mut engine = UpgradeEngine::begin_with_files(
            self,
            input,
            super::UpgradeEvent {
                actor: request.actor,
                ingress: request.ingress,
                now_ms: request.now_ms,
                source: Some(&source),
            },
            Declaration {
                files: &files,
                entry: &stored.entry,
                export: &stored.export,
                debug: None,
            },
            Default::default(),
        )?;
        while !engine.ready() {
            engine.wait_for_batch()?;
            engine.turn()?;
        }
        engine.cutover()
    }
}
