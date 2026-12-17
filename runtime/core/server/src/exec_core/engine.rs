//! Shared writer turns, foreign demand, and publication after sync (SERVER-60).

use super::*;
use commonfabric_core_exec::{
    cfc, roles::Subject, space_instance::PublishedRoles, subs::handles::Handles,
};
use commonfabric_core_kernel::MemoPosition;
use commonfabric_core_store::{instances, sequencer::RowKey};
use std::sync::{
    Mutex, RwLock,
    atomic::{AtomicUsize, Ordering},
};

/// Both client kinds use the same installed plans, sequencer and subscriptions.
pub type SpaceEngine = ExecSpaceCore<BrowserBindings>;

/// The directory resolves stored handles at the source boundary. A wished
/// export is identified by its actual supplier, including delegated homes.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Target {
    Handle([u8; 32]),
    Wish {
        space: [u8; 32],
        instance: Option<[u8; 32]>,
        name: Text,
    },
}

#[derive(Clone, Ord, PartialOrd, Eq, PartialEq)]
pub(super) enum Owner {
    Row(RowKey),
    Instance(Id),
    Subscription(SessionId, u32),
}

pub(super) type Dependencies = Mutex<Handles<Owner, Target>>;

/// A single immutable cut. The root includes generation, batch, space and
/// user positions. Readers can retain this cut across subsequent commits.
pub struct PublishedSpaceHead {
    pub space: [u8; 32],
    pub root: Arc<image::Root>,
    pub position: MemoPosition,
    pub roles: PublishedRoles,
    pub role_revision: u64,
    local: Arc<BTreeMap<[u8; 32], Arc<roots::Snapshot>>>,
    export_positions: Arc<BTreeMap<Text, ExportPosition>>,
    pub exports: Arc<BTreeMap<Text, PublishedExport>>,
}

/// The store supplies the monotone revision together with the artifact.
/// A refusal is a versioned result, including when no row changed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublishedExport {
    pub export_rev: u64,
    pub output: Result<Arc<views::Output>, UnavailableReason>,
}

impl PublishedSpaceHead {
    pub(super) fn home(&self) -> Option<&Arc<roots::Snapshot>> {
        self.local.get(&self.space)
    }

    /// Every reader of this root shares the same per-export revision.
    pub fn export_revision(&self, name: &Text) -> Option<u64> {
        self.export_positions
            .get(name)
            .map(|position| position.revision)
    }

    /// Pins the current local root for a reader of this space.
    pub fn attach_space(
        &self,
        principal: PrincipalId,
        world: &mut commonfabric_core_exec::World,
    ) -> bool {
        world.wishes.reset(self.space);
        if self.roles.role(principal).is_some_and(Role::can_read)
            && let Some(root) = self.local.get(&principal.0)
        {
            world.wishes.designate(self.space, root.clone());
            true
        } else {
            world.wishes.no_root(self.space);
            false
        }
    }

    /// Attaches a home only for the principal who still owns it. A miss
    /// clears any earlier designation before the next evaluation.
    pub fn attach_home(
        &self,
        principal: PrincipalId,
        world: &mut commonfabric_core_exec::World,
    ) -> bool {
        let address = roots::address(principal);
        if self.space == principal.0
            && self.roles.role(principal) == Some(Role::Owner)
            && let Some(home) = self.home()
        {
            world.wishes.designate(address, home.clone());
            true
        } else {
            world.wishes.no_root(address);
            false
        }
    }

    /// Builds execution and display evidence for the same authenticated reader.
    pub fn reader_fact(&self, principal: PrincipalId) -> Option<Atom> {
        cfc::reader_fact(self.space, &subject(principal), self.roles.role(principal))
    }
}

/// Only the sequencer writes, always into the inactive slot. A reader
/// retries only if publication overtook it, and holds a guard just long
/// enough to pin the immutable head. No reader waits on a writer lock.
#[derive(Default)]
struct Slots {
    current: AtomicUsize,
    heads: [RwLock<Option<Arc<PublishedSpaceHead>>>; 2],
}

#[derive(Clone, Default)]
pub struct HeadReader(Arc<Slots>);

impl HeadReader {
    /// Pins the latest complete head without entering the space turn.
    pub fn load(&self) -> Option<Arc<PublishedSpaceHead>> {
        loop {
            let index = self.0.current.load(Ordering::Acquire);
            if let Ok(head) = self.0.heads[index].try_read()
                && index == self.0.current.load(Ordering::Acquire)
            {
                return head.clone();
            }
        }
    }

    fn publish(&self, head: Option<PublishedSpaceHead>) {
        let next = self.0.current.load(Ordering::Relaxed) ^ 1;
        *self.0.heads[next].write().expect("inactive head") = head.map(Arc::new);
        self.0.current.store(next, Ordering::Release);
    }
}

#[derive(Clone, Default)]
struct ExportPosition {
    batch: u64,
    revision: u64,
}

#[derive(Default)]
pub(super) struct Publication {
    reader: HeadReader,
    authority_unavailable: bool,
    pub roles: PublishedRoles,
    pub role_revision: u64,
    pub position: MemoPosition,

    pub exports: Arc<BTreeMap<Text, PublishedExport>>,
    export_positions: Arc<BTreeMap<Text, ExportPosition>>,
    pub dependencies: Dependencies,
    pub instances: BTreeMap<Id, Arc<LoadedInstance>>,
}

impl Drop for Publication {
    fn drop(&mut self) {
        self.reader.publish(None);
    }
}

impl Publication {
    pub fn tracks_exports(&self) -> bool {
        !self.export_positions.is_empty()
    }

    pub fn tracks_export(&self, name: &Text) -> bool {
        self.export_positions.contains_key(name)
    }

    // The durable counter and local batch numbers advance independently.
    // Retire a success when its inputs move, but only an explicit supplier
    // decision can lift a refusal.
    pub fn export_revision(&mut self, name: &Text, latest: u64) -> HostResult<u64> {
        if let Some(position) = self.export_positions.get(name)
            && latest <= position.batch
        {
            return Ok(position.revision);
        }
        let position = Arc::make_mut(&mut self.export_positions)
            .entry(name.clone())
            .or_default();
        if latest > position.batch && self.exports.get(name).is_none_or(|e| e.output.is_ok()) {
            position.revision = latest.max(
                position
                    .revision
                    .checked_add(1)
                    .ok_or("Export revision exhausted")?,
            );
            position.batch = latest;
            if self.exports.contains_key(name) {
                Arc::make_mut(&mut self.exports).remove(name);
            }
        }
        Ok(position.revision)
    }

    fn invalidate(&mut self) {
        self.authority_unavailable = true;
        self.reader.publish(None);
        self.roles = PublishedRoles::default();
    }

    fn unload(&mut self, id: Id) {
        self.instances.remove(&id);
        self.dependencies
            .get_mut()
            .expect("handle table")
            .replace(Owner::Instance(id), BTreeSet::new());
    }

    // The batch reports row keys only. Check the demanded instance table
    // against the same commit, including turns with no net row writes.
    pub fn reconcile_instances(&mut self, store: &Store) -> HostResult<()> {
        if self.instances.is_empty() {
            return Ok(());
        }
        let stale = store.read(|snapshot| {
            let mut stale = Vec::new();
            for (&id, loaded) in &self.instances {
                if LoadedInstance::read(snapshot, id)?.as_ref() != Some(loaded.as_ref()) {
                    stale.push(id);
                }
            }
            Ok(stale)
        });
        match stale {
            Ok(ids) => {
                for id in ids {
                    self.unload(id);
                }
                Ok(())
            }
            Err(error) => {
                while let Some(&id) = self.instances.keys().next() {
                    self.unload(id);
                }
                Err(error.into())
            }
        }
    }

    pub fn publish(&self, roots: &roots::Roots, root: &image::Root) {
        if self.authority_unavailable {
            return;
        }
        self.reader.publish(Some(PublishedSpaceHead {
            space: roots.space,
            root: Arc::new(root.clone()),
            position: self.position,
            roles: self.roles.clone(),
            role_revision: self.role_revision,
            local: roots.local.clone(),
            export_positions: self.export_positions.clone(),
            exports: self.exports.clone(),
        }));
    }

    /// Net keys come from the sequencer, including derived writes.
    pub fn changed(&mut self, root: &image::Root, changed: &[RowKey]) {
        let handles = self.dependencies.get_mut().expect("handle table");
        for &(key, id) in changed {
            let Some(source) = root.relation(key) else {
                continue;
            };
            let next = source
                .slot(&id)
                .and_then(|slot| source.unindexed_row(slot))
                .map(|row| targets(&row.fields))
                .unwrap_or_default();
            handles.replace(Owner::Row((key, id)), next);
        }
    }
}

pub(super) fn targets(fields: &BTreeMap<u32, Stored>) -> BTreeSet<Target> {
    let mut ids = BTreeSet::new();
    for value in fields.values() {
        demand::collect(value, &mut ids);
    }
    ids.into_iter().map(Target::Handle).collect()
}

/// Durable bindings for one configured, child or dynamic instance. The
/// verified executable is shared by plan hash in the engine's asset table.
#[derive(Eq, PartialEq)]
pub struct LoadedInstance {
    pub instance: instances::Instance,
    pub bindings: BTreeMap<InputId, instances::Binding>,
}

impl LoadedInstance {
    fn read(snapshot: &binding::Snapshot<'_>, id: Id) -> binding::Result<Option<Self>> {
        let Some(instance) = snapshot.instance(id)? else {
            return Ok(None);
        };
        let bindings = snapshot.authenticated_bindings(instance)?;
        Ok(Some(Self { instance, bindings }))
    }

    fn targets(&self) -> BTreeSet<Target> {
        use instances::Source;
        let mut ids = BTreeSet::new();
        for binding in self.bindings.values() {
            match &binding.source {
                Source::Value(value) => demand::collect(&value.value, &mut ids),
                Source::Reference(link) => ids.extend([link.instance, link.row]),
                Source::Instance(source) => {
                    ids.insert(source.instance);
                }
                Source::Verb(verb) => {
                    ids.insert(verb.target.instance);
                }
                Source::Query {
                    target_instance,
                    parameters,
                    ..
                } => {
                    ids.insert(*target_instance);
                    for value in parameters.values() {
                        demand::collect(&value.value, &mut ids);
                    }
                }
            }
        }
        ids.into_iter().map(Target::Handle).collect()
    }
}

impl ExecSpaceCore {
    /// Reuses a demanded instance while its authenticated bindings match. A root
    /// lookup follows the current designation. The caller still authorizes
    /// each use, including the live check for a one-shot verb.
    pub fn load_instance(
        &mut self,
        store: &Store,
        id: Option<Id>,
    ) -> HostResult<Arc<LoadedInstance>> {
        let id = match id {
            Some(id) => id,
            None => store.read(|s| s.root_instance())?.ok_or("Missing root")?.id,
        };
        let state = &mut self.bindings.publication;
        let current = store.read(|snapshot| LoadedInstance::read(snapshot, id));
        if let Some(loaded) = state.instances.get(&id) {
            if matches!(&current, Ok(Some(next)) if next == loaded.as_ref()) {
                return Ok(loaded.clone());
            }
            state.unload(id);
        }
        let loaded = Arc::new(current?.ok_or("Missing instance")?);
        let plan = self
            .assets
            .entries
            .get(&loaded.instance.plan)
            .ok_or("Missing instance plan")?
            .installed
            .verified();
        if plan.header.lineage != loaded.instance.lineage
            || !loaded
                .bindings
                .keys()
                .all(|id| plan.inputs.contains_key(id))
        {
            return Err("Invalid instance bindings".into());
        }
        state
            .dependencies
            .get_mut()
            .expect("handle table")
            .replace(Owner::Instance(id), loaded.targets());
        state.instances.insert(id, loaded.clone());
        Ok(loaded)
    }

    /// Retires an instance after its final demand or before reloading a
    /// committed rebind. The next load coalesces unchanged target leases.
    pub fn unload_instance(&mut self, id: Id) {
        self.bindings.publication.unload(id);
    }

    /// Selects the authority used by local policy atoms before opening.
    pub fn with_space(mut self, space: [u8; 32]) -> Self {
        self.bindings.roots.space = space;
        self
    }

    /// Binds a home address to a directory entry. The source identity
    /// and ownership are checked on each attachment.
    pub fn mount_home(&mut self, principal: PrincipalId, reader: HeadReader) {
        self.bindings.roots.homes.mount(principal.0, reader);
    }

    /// A cloneable directory entry that stays live across writer turns.
    pub fn head_reader(&self) -> HeadReader {
        self.bindings.publication.reader.clone()
    }

    /// Applies synced authority deltas under the space turn. The caller
    /// supplies every changed subject, including the Everyone grant.
    pub fn publish_authority(
        &mut self,
        store: &Store,
        labels: &LabelStore,
        changed: &[Subject],
    ) -> HostResult<()> {
        let result = self.rebuild_authority(store, labels, changed);
        if result.is_err() {
            self.bindings.publication.invalidate();
            self.bindings.roots.local = Default::default();
            if self
                .bindings
                .principals
                .contains(&PrincipalId(self.bindings.roots.space))
            {
                self.bindings.roots.homes.remove(self.bindings.roots.space);
            }
        }
        result
    }

    fn rebuild_authority(
        &mut self,
        store: &Store,
        labels: &LabelStore,
        changed: &[Subject],
    ) -> HostResult<()> {
        let image = self.image.as_ref().ok_or("Missing image")?;
        let state = &mut self.bindings.publication;
        let position = labels.position();
        if position.policy < state.position.policy || position.grants < state.position.grants {
            return Err("Stale authority position".into());
        }
        if state.authority_unavailable {
            state.roles =
                PublishedRoles::load(store.members()).ok_or("Unavailable role snapshot")?;
        }
        for &key in changed {
            state
                .roles
                .update(key, store.members().get(key).map(|m| m.role));
        }
        if state.authority_unavailable || !changed.is_empty() {
            state.role_revision = state
                .role_revision
                .checked_add(1)
                .ok_or("Role revision exhausted")?;
        }
        state.position = position;
        self.bindings
            .publish_roots(store, labels, image.sequenced(), Some(&[]))?;
        self.bindings.publication.authority_unavailable = false;
        self.bindings
            .publication
            .publish(&self.bindings.roots, image.sequenced());
        Ok(())
    }

    /// Drains coalesced first-acquire and last-release transitions for the directory.
    pub fn take_dependency_changes(&mut self) -> BTreeMap<Target, bool> {
        self.bindings
            .publication
            .dependencies
            .get_mut()
            .expect("handle table")
            .take_changes()
    }

    /// Returns the number of loaded owners of one target.
    pub fn reference_count(&self, target: &Target) -> usize {
        self.bindings
            .publication
            .dependencies
            .lock()
            .expect("handle table")
            .count(target)
    }

    /// Loads a verified row client's working set into the shared image.
    pub fn load_relations(
        &mut self,
        store: &Store,
        plan: PlanHash,
        relations: BTreeSet<RelationId>,
    ) -> HostResult<()> {
        let plan = self
            .assets
            .installed_plan(plan)
            .ok_or("Unknown plan")?
            .installed
            .verified();
        if !relations.iter().all(|r| plan.relations.contains_key(r)) {
            return Err("Unknown relation".into());
        }
        let image = self.image.as_mut().ok_or("Missing image")?;
        world::promote(
            &self.bindings.publication.dependencies,
            image,
            store,
            &plan,
            relations,
        )?;
        self.bindings.publish(image.sequenced());
        Ok(())
    }

    /// Runs the directory's authenticated handler, including the commit
    /// checker and plane writer for reviewed claims, on the open image.
    /// Callers retain the original signed inputs and row-client outcomes.
    pub fn row_batch(
        &mut self,
        resources: SpaceResources,
        events: Vec<QueuedEvent>,
        handler: &mut impl commonfabric_core_store::sequencer::BatchHandler,
        options: BatchOptions<'_>,
    ) -> HostResult<(BatchReport, BatchDelivery)> {
        let image = self.image.as_mut().ok_or("Missing image")?;
        let report = resources
            .sequencer
            .submit_with_image(events, handler, options, image)?;
        let delivery = self.row_committed(resources, &report, Default::default())?;
        Ok((report, delivery))
    }

    /// Accepts the report of an authenticated row-client turn on this
    /// sequencer. Its caller retains the row protocol outcomes. Browser
    /// recipients advance through the ordinary incremental release path.
    pub fn row_committed(
        &mut self,
        resources: SpaceResources,
        report: &BatchReport,
        exports: BTreeMap<Text, PublishedExport>,
    ) -> HostResult<BatchDelivery> {
        let image = self.image.as_mut().ok_or("Missing image")?;
        let head = &report.durable;
        if head != resources.sequencer.durable() {
            return Err("Row batch does not match the durable head".into());
        }
        let previous = self
            .bindings
            .root
            .as_ref()
            .ok_or("Missing root")?
            .positions();
        let advance = previous.batch != head.batch;
        if previous.generation != head.generation
            || (advance && previous.batch.checked_add(1) != Some(head.batch))
        {
            return Err("Noncontiguous row batch".into());
        }
        let prepare = !exports.is_empty() && !self.bindings.root_required();
        let state = &self.bindings.publication;
        let mut exports_changed = false;
        for (key, next) in &exports {
            if state
                .export_positions
                .get(key)
                .is_some_and(|position| position.revision > next.export_rev)
            {
                return Err("Stale export revision".into());
            }
            if let Some(old) = state.exports.get(key)
                && old.export_rev == next.export_rev
            {
                if old.output != next.output {
                    return Err("Stale export revision".into());
                }
            } else {
                exports_changed = true;
            }
        }
        install_report(image, resources.sequencer, report)?;
        if prepare {
            self.bindings
                .prepare_exports(resources.sequencer.store(), image)?;
        }
        if !exports.is_empty() {
            let state = &mut self.bindings.publication;
            for (name, export) in &exports {
                Arc::make_mut(&mut state.export_positions).insert(
                    name.clone(),
                    ExportPosition {
                        batch: head.batch,
                        revision: export.export_rev,
                    },
                );
            }
            Arc::make_mut(&mut state.exports).extend(exports);
        }
        if advance {
            resources
                .worlds
                .mark_changed(report.changed.iter().copied());
            resources.worlds.committed(head.generation, head.batch);
        }
        self.bindings.root = Some(image.sequenced().clone());
        self.bindings.release_batch(
            resources,
            &[],
            BatchReport {
                durable: head.clone(),
                changed: if advance {
                    report.changed.clone()
                } else {
                    Vec::new()
                },
                ..Default::default()
            },
            exports_changed,
        )
    }
}

/// Applies a post-sync report from a writer that committed through the
/// sequencer without staging its changes in the open image.
pub(super) fn install_report(
    image: &mut MemoryImage,
    sequencer: &Sequencer,
    report: &BatchReport,
) -> HostResult<()> {
    let head = &report.durable;
    if head.generation != image.sequenced().positions().generation {
        return Err("Report belongs to another generation".into());
    }
    if image.sequenced().positions().batch != head.batch {
        let changes = sequencer.store().reader()?.read(|snapshot| {
            report
                .changed
                .iter()
                .filter(|(k, _)| image.sequenced().relation(*k).is_some())
                .map(|&(relation, id)| {
                    Ok(match snapshot.get(relation, &id)? {
                        Some(row) => image::RowChange::Upsert {
                            relation,
                            row: Box::new(row.into()),
                        },
                        None => image::RowChange::Delete { relation, id },
                    })
                })
                .collect::<binding::Result<Vec<_>>>()
        })?;
        image.sequence(image::DeltaBatch {
            positions: image::PositionDelta {
                generation: head.generation,
                batch: head.batch,
                space_position: head.space_position,
                partitions: head.partition_positions.clone(),
            },
            changes,
        })?;
        image.publish_durable();
    }

    Ok(())
}
