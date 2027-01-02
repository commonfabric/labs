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
    Window(usize, RowKey),
    Reader(usize),
    Instance(Id),
    Subscription(SessionId, u32),
}

pub(super) type Dependencies = Mutex<Handles<Owner, Target>>;

/// A single immutable cut. The root includes generation, batch, space and
/// user positions. Readers can retain this cut across subsequent commits.
#[derive(Clone)]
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
    /// A watched Home can outlive its idle writer. Keep its last immutable
    /// cut until the next wake or the last watcher disconnects.
    pub(crate) fn park_home(&self, homes: &roots::Homes) {
        if let Some(home) = self.home()
            && self.roles.role(PrincipalId(self.space)) == Some(Role::Owner)
        {
            homes.park(self.space, home.clone());
        } else {
            homes.remove(self.space);
        }
    }

    /// The cut as a consumer's receipt records it.
    pub(crate) fn basis(&self) -> commonfabric_core_store::log::RemoteBasisEntry {
        let positions = self.root.positions();
        commonfabric_core_store::log::RemoteBasisEntry {
            space_id: self.space,
            generation: positions.generation,
            position: positions.batch,
        }
    }

    pub(crate) fn has_home(&self) -> bool {
        self.home().is_some()
    }

    pub(crate) fn home(&self) -> Option<&Arc<roots::Snapshot>> {
        self.local.get(&self.space)
    }

    /// Every reader of this root shares the same per-export revision.
    pub fn export_revision(&self, name: &Text) -> Option<u64> {
        self.export_positions
            .get(name)
            .map(|position| position.revision)
            .or_else(|| self.home()?.revisions.get(name).copied())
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
struct Slots<T> {
    current: AtomicUsize,
    heads: [RwLock<Option<Arc<T>>>; 2],
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Self {
            current: Default::default(),
            heads: Default::default(),
        }
    }
}

impl<T> Slots<T> {
    fn load(&self) -> Option<Arc<T>> {
        loop {
            let index = self.current.load(Ordering::Acquire);
            if let Ok(head) = self.heads[index].try_read()
                && index == self.current.load(Ordering::Acquire)
            {
                return head.clone();
            }
        }
    }

    fn publish(&self, head: Option<T>) {
        let next = self.current.load(Ordering::Relaxed) ^ 1;
        *self.heads[next].write().expect("inactive head") = head.map(Arc::new);
        self.current.store(next, Ordering::Release);
        // Readers pin an Arc under the guard. Once it drains, the retired
        // slot must release its copy even if no further publication occurs.
        self.heads[next ^ 1].write().expect("retired head").take();
    }
}

#[derive(Clone, Default)]
pub struct HeadReader(Arc<Slots<PublishedSpaceHead>>);

impl HeadReader {
    /// Pins the latest complete head without entering the space turn.
    pub fn load(&self) -> Option<Arc<PublishedSpaceHead>> {
        self.0.load()
    }

    fn publish(&self, head: Option<PublishedSpaceHead>) {
        self.0.publish(head)
    }
}

/// Registration and parking serialize changes to the directory. Batch
/// publication writes just one slot and lookup takes neither writer lock.
#[derive(Default)]
pub(crate) struct HeadTable {
    registration: Mutex<()>,
    readers: Slots<BTreeMap<[u8; 32], HeadReader>>,
}

impl HeadTable {
    pub fn get(&self, id: [u8; 32]) -> Option<Arc<PublishedSpaceHead>> {
        self.readers.load()?.get(&id)?.load()
    }

    pub fn insert(&self, id: [u8; 32], reader: HeadReader) {
        let _writing = self.registration.lock().expect("head registration");
        let current = self.readers.load();
        if current
            .as_ref()
            .and_then(|t| t.get(&id))
            .is_some_and(|old| Arc::ptr_eq(&old.0, &reader.0))
        {
            return;
        }
        let mut next = current.as_deref().cloned().unwrap_or_default();
        next.insert(id, reader);
        self.readers.publish(Some(next));
    }

    pub fn retain(&self, keep: impl Fn(&[u8; 32]) -> bool) {
        let _writing = self.registration.lock().expect("head registration");
        if let Some(current) = self.readers.load()
            && current.keys().any(|id| !keep(id))
        {
            let mut next = (*current).clone();
            next.retain(|id, _| keep(id));
            self.readers.publish(Some(next));
        }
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
    pub dependencies: Arc<Dependencies>,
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
            .lock()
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
        let mut handles = self.dependencies.lock().expect("handle table");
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

pub(crate) type WindowTargets = BTreeMap<RowKey, BTreeSet<Target>>;

/// An indexed window may load a row before full relation promotion. Keep
/// its references alive until the last such window drops or retargets it.
#[derive(Default)]
pub(crate) struct WindowLease {
    table: std::sync::Weak<Dependencies>,
    id: usize,
    rows: WindowTargets,
    targets: BTreeSet<Target>,
}

impl Drop for WindowLease {
    fn drop(&mut self) {
        if let Some(table) = self.table.upgrade() {
            let mut handles = table.lock().expect("handle table");
            handles.replace(Owner::Reader(self.id), Default::default());
            for &key in self.rows.keys() {
                handles.replace(Owner::Window(self.id, key), Default::default());
            }
        }
    }
}

impl WindowLease {
    pub(crate) fn reattach(&mut self, engine: &ExecSpaceCore) {
        let previous = std::mem::take(self);
        self.update(engine, &previous.rows, previous.targets.clone());
    }

    pub(crate) fn targets(&self) -> &BTreeSet<Target> {
        &self.targets
    }

    pub fn update(
        &mut self,
        engine: &ExecSpaceCore,
        rows: &WindowTargets,
        targets: BTreeSet<Target>,
    ) {
        let table = &engine.bindings.publication.dependencies;
        if !self.table.ptr_eq(&Arc::downgrade(table)) {
            static NEXT: AtomicUsize = AtomicUsize::new(1);
            *self = Self {
                table: Arc::downgrade(table),
                id: NEXT.fetch_add(1, Ordering::Relaxed),
                rows: Default::default(),
                targets: Default::default(),
            };
        }
        if self.targets != targets {
            table
                .lock()
                .expect("handle table")
                .replace(Owner::Reader(self.id), targets.clone());
            self.targets = targets;
        }
        if self.rows == *rows {
            return;
        }
        let mut handles = table.lock().expect("handle table");
        for &key in self.rows.keys() {
            if !rows.contains_key(&key) {
                handles.replace(Owner::Window(self.id, key), Default::default());
            }
        }
        for (&key, targets) in rows {
            if self.rows.get(&key) != Some(targets) {
                handles.replace(Owner::Window(self.id, key), targets.clone());
            }
        }
        self.rows.clone_from(rows);
    }
}

pub(crate) fn targets(fields: &BTreeMap<u32, Stored>) -> BTreeSet<Target> {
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
    pub(crate) fn pages(&self) -> Arc<super::cursor::Pages> {
        self.bindings.pages.clone()
    }

    /// The application verifies dynamic instance plans outside the configured
    /// installation. Share the same leases for their authenticated bindings.
    pub(crate) fn track_directory_instance(
        &mut self,
        instance: instances::Instance,
        bindings: &BTreeMap<InputId, instances::Binding>,
    ) {
        let state = &mut self.bindings.publication;
        let id = instance.id;
        if state
            .instances
            .get(&id)
            .is_some_and(|old| old.instance == instance && old.bindings == *bindings)
        {
            return;
        }
        let loaded = Arc::new(LoadedInstance {
            instance,
            bindings: bindings.clone(),
        });
        state
            .dependencies
            .lock()
            .expect("handle table")
            .replace(Owner::Instance(id), loaded.targets());
        state.instances.insert(id, loaded);
    }

    /// Stage a directory root with its owning image before exposing it to
    /// wish readers. A dynamic instance has no configured installation.
    pub(crate) fn directory_home(
        &mut self,
        core: &mut commonfabric_core_exec::space_instance::SpaceInstance,
        homes: &roots::Homes,
        plans: &SpacePlans,
    ) -> HostResult<()> {
        let space = core.space_id();
        let root = core.store().read(|s| s.root_instance())?;
        self.refresh_home(core, root, plans)?;
        let image = self.image.as_ref().ok_or("Missing directory image")?;
        self.bindings.publish(image.sequenced());
        homes.mount(space, self.head_reader());
        Ok(())
    }

    fn refresh_home(
        &mut self,
        core: &mut commonfabric_core_exec::space_instance::SpaceInstance,
        root: Option<instances::Instance>,
        plans: &SpacePlans,
    ) -> HostResult<()> {
        let space = core.space_id();
        let store = core.store();
        let Some(root) = root else {
            self.bindings.roots.local = Default::default();
            return Ok(());
        };
        let descriptor = store.installation(root.lineage)?;
        if self
            .bindings
            .roots
            .local
            .get(&space)
            .is_some_and(|s| s.matches(&root))
            && match &descriptor {
                Some(current) => {
                    self.assets.root(root.plan).is_some()
                        && self
                            .bindings
                            .installations
                            .get(root.id.as_bytes())
                            .is_some_and(|state| {
                                &state.descriptor == current && state.owner == *root.id.as_bytes()
                            })
                }
                None => !self.bindings.installations.contains_key(root.id.as_bytes()),
            }
        {
            return Ok(());
        }
        let assets = if plans.refusal(root.plan).is_some() {
            Default::default()
        } else if descriptor.is_some() {
            PlanAssets::directory(core, Some(root), plans)?
        } else {
            match plans.imports(store, root.plan) {
                Err(_) if plans.refusal(root.plan).is_some() => Default::default(),
                assets => assets?,
            }
        };
        if !assets.entries.contains_key(&root.plan) {
            self.bindings.roots.local = Default::default();
            return Ok(());
        }
        if descriptor.is_some() {
            let seed = install::bindings(
                store,
                assets.entries[&root.plan].installed.verified().executable(),
                root.plan,
            )?;
            let owner = [PrincipalId(space)];
            self.configure_directory(assets, owner.to_vec(), seed);
            self.bind_directory_instances(core)?;
            self.bindings.preflight(store)?;
            // No browser may have opened this plan yet, so the store can lack
            // the classes of its policies. A new plan arrives here before the
            // write permit of its commit finishes.
            core.reserve_classes(&self.bindings.principal_classes(&owner, &owner)?)?;
            self.image = self.bindings.load(core.store())?;
        } else {
            let snapshot = roots::Snapshot::dynamic(
                core,
                root,
                assets,
                self.image.as_mut().ok_or("Missing directory image")?,
                &self.bindings.publication.dependencies,
            )?;
            self.bindings.roots.local =
                Arc::new(snapshot.map(|s| (space, s)).into_iter().collect());
        }
        Ok(())
    }

    /// Opens the shared image before any configured browser queue is needed.
    pub(crate) fn open_directory(&mut self, store: &Store, space: [u8; 32]) -> HostResult<()> {
        self.bindings.roots.space = space;
        self.bindings.roots.roles = SpaceRoles::new(store.members());
        self.image = self.bindings.load(store)?;
        self.bindings.publish(
            self.image
                .as_ref()
                .ok_or("Missing directory image")?
                .sequenced(),
        );
        Ok(())
    }

    /// Adds configured plans to the directory engine. The publication slot
    /// stays attached to the space across the queue handoff.
    pub(crate) fn configure_directory(
        &mut self,
        assets: Arc<PlanAssets>,
        principals: Vec<PrincipalId>,
        seed: Bootstrap,
    ) {
        self.bindings.directory_image = self.image.take();
        self.assets = assets.clone();
        self.bindings.replace_assets(assets);
        self.bindings.principals = principals;
        self.bindings.seed = seed;
    }

    /// Promotes a relation once on the read that needs its complete contents.
    /// An index-only demand leaves the relation in the durable index. Of the
    /// relations that its rows can reference, the ones that `scans` accepts are
    /// loaded with it, because several can load at the same time.
    pub(crate) fn directory_root(
        &mut self,
        store: &Store,
        plan: &ExecutablePlan,
        relation: RelationId,
        scans: impl Fn(RelationId) -> bool,
        at: &image::Positions,
    ) -> HostResult<(image::Root, commonfabric_core_store::binding::Work)> {
        // Administrative commits and source replacement have no row report.
        // Never serve a projection from a different cut than its dictionary.
        if self
            .image
            .as_ref()
            .is_none_or(|i| i.sequenced().positions() != at)
        {
            if store.read(|s| s.image_positions())? != *at {
                return Err("Stale directory reader".into());
            }
            self.open_directory(store, self.bindings.roots.space)?;
        }
        let image = self.image.as_mut().ok_or("Missing directory image")?;
        let mut work = commonfabric_core_store::binding::Work::default();
        if image.sequenced().relation(key(plan, relation)).is_none() {
            let mut relations = [relation].into();
            demand::include_targets(plan, &mut relations);
            relations.retain(|&r| r == relation || scans(r));
            work = world::promote_counted(
                &self.bindings.publication.dependencies,
                image,
                store,
                plan,
                relations,
            )?;
            self.bindings.publish(image.sequenced());
        }
        Ok((image.sequenced().clone(), work))
    }

    /// Recovers the net keys from batches committed outside the row queue.
    /// Only the final cut has readable row values in the store.
    pub(crate) fn external_report(&mut self, store: &Store) -> HostResult<Option<BatchReport>> {
        let image = self.image.as_mut().ok_or("Missing directory image")?;
        let before = image.sequenced().positions().clone();
        let head = store.read(|s| s.image_positions())?;
        if before == head {
            return Ok(None);
        }
        if head.generation != before.generation || head.batch <= before.batch {
            return Err("Invalid external batch position".into());
        }
        let mut changed = BTreeSet::new();
        for batch in before.batch + 1..=head.batch {
            let record = store
                .read(|s| commonfabric_core_store::log::read_batch(s, head.generation, batch))?
                .ok_or("Missing external batch")?;
            changed.extend(record.space_row_keys()?);
            changed.extend(
                record
                    .prior_rows
                    .into_iter()
                    .map(|row| (row.relation, row.id)),
            );
            if batch < head.batch {
                let mut partitions = record.header.partition_positions;
                partitions.remove(&0);
                image.sequence(image::DeltaBatch {
                    positions: image::PositionDelta {
                        generation: head.generation,
                        batch,
                        space_position: record.header.space_position,
                        partitions,
                    },
                    changes: vec![],
                })?;
                // Advance the private image between durable records. Readers
                // see only the final cut with all changed keys installed.
                image.publish_durable();
            }
        }
        let changed: Vec<_> = changed.into_iter().collect();
        self.bindings
            .advance_root(image.sequenced(), head.batch, &changed);
        Ok(Some(BatchReport {
            durable: commonfabric_core_store::sequencer::SpacePositions {
                generation: head.generation,
                batch: head.batch,
                space_position: head.space_position,
                partition_positions: head
                    .partitions
                    .iter()
                    .map(|(&id, &position)| (id, position))
                    .collect(),
            },
            // The records do not tell which rows were made or removed.
            reshaped: changed.iter().map(|&(relation, _)| relation).collect(),
            changed,
            ..Default::default()
        }))
    }

    /// Advances a directory writer with no attached queue sessions.
    pub(crate) fn directory_committed(
        &mut self,
        store: &Store,
        labels: &LabelStore,
        report: &BatchReport,
    ) -> HostResult<()> {
        self.bindings.pages.advance(report);
        let image = self.image.as_mut().ok_or("Missing directory image")?;
        let before = image.sequenced().positions().batch;
        if before.checked_add(1) != Some(report.durable.batch) && before != report.durable.batch {
            // Plane writers can advance the durable head outside row admission.
            return self.open_directory(store, self.bindings.roots.space);
        }
        self.bindings.publication.position = labels.position();
        self.bindings.publication.reconcile_instances(store)?;
        if report.changed.is_empty()
            && before != report.durable.batch
            && !self.bindings.root_required()
        {
            let head = &report.durable;
            image.sequence(image::DeltaBatch {
                positions: image::PositionDelta {
                    generation: head.generation,
                    batch: head.batch,
                    space_position: head.space_position,
                    partitions: head.partition_positions.clone(),
                },
                changes: vec![],
            })?;
            image.publish_durable();
            self.bindings.publish(image.sequenced());
            return Ok(());
        }
        install_synced(image, store, report)?;
        let state = &mut self.bindings.publication;
        state.changed(image.sequenced(), &report.changed);

        self.bindings
            .advance_root(image.sequenced(), report.durable.batch, &report.changed);
        self.bindings
            .revisions
            .commit(report.durable.batch, &report.changed);
        for &key in &report.reshaped {
            self.bindings.reshaped.insert(key, report.durable.batch);
        }
        let space = self.bindings.roots.space;
        if let Some(snapshot) = self.bindings.roots.local.get(&space)
            && let Some(next) =
                snapshot.advance(space, store, image.sequenced(), labels, &report.changed)?
        {
            Arc::make_mut(&mut self.bindings.roots.local).insert(space, Arc::new(next));
        } else {
            self.bindings
                .publish_roots(store, labels, image, Some(&report.changed))?;
        }
        self.bindings.publish(image.sequenced());
        Ok(())
    }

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
            .lock()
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
        let image = self.image.as_mut().ok_or("Missing image")?;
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
            .publish_roots(store, labels, image, Some(&[]))?;
        self.bindings.publication.authority_unavailable = false;
        self.bindings
            .publication
            .publish(&self.bindings.roots, image.sequenced());
        Ok(())
    }

    pub(crate) fn session_targets(&self, id: SessionId) -> impl Iterator<Item = &Target> {
        self.bindings
            .peers
            .get(&id)
            .into_iter()
            .flat_map(|p| p.demand.values())
            .flat_map(|d| &d.targets_read)
    }

    /// The last second for which the session's last projections are current.
    pub(crate) fn session_expiry(&self, id: SessionId) -> ProviderExpiry {
        let mut expiry = ProviderExpiry::default();
        for demand in self
            .bindings
            .peers
            .get(&id)
            .iter()
            .flat_map(|p| p.demand.values())
        {
            expiry.include(demand.next_expiry());
        }
        expiry
    }

    /// Drains coalesced first-acquire and last-release transitions for the directory.
    pub fn take_dependency_changes(&mut self) -> BTreeMap<Target, bool> {
        self.bindings
            .publication
            .dependencies
            .lock()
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

    /// Sequences authenticated exports against the same image as UI events.
    /// The row protocol keeps the original invocation target for redelivery.
    pub(crate) fn submit_verbs(
        &mut self,
        sequencer: &mut Sequencer<'_>,
        events: Vec<QueuedEvent>,
        handler: &mut dyn commonfabric_core_store::sequencer::BatchHandler,
        options: BatchOptions<'_>,
    ) -> binding::Result<BatchReport> {
        let image = self
            .image
            .as_mut()
            .ok_or(binding::Error::Format("Missing verb image"))?;
        let count = events.len();
        let report = sequencer.submit_with_image(events, handler, options, image)?;
        if let Some(observer) = &self.observer {
            observer(count, sequencer.store().take_work());
        }
        Ok(report)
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
        let report = self.submit_verbs(resources.sequencer, events, handler, options)?;
        let delivery = self.row_committed(resources, &report, Default::default())?;
        Ok((report, delivery))
    }

    /// Accepts the report of an authenticated row-client turn on this
    /// sequencer. Its caller retains the row protocol outcomes. Browser
    /// recipients advance through the ordinary incremental release path.
    pub fn row_committed(
        &mut self,
        mut resources: SpaceResources,
        report: &BatchReport,
        exports: BTreeMap<Text, PublishedExport>,
    ) -> HostResult<BatchDelivery> {
        self.bindings.pages.advance(report);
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
        // If the commit edited one row of a list that pages show in part, every
        // reader of this release can use the page that one of them read.
        let edited = match report.changed.as_slice() {
            &[key] if advance => resources.worlds.window_row(image.sequenced(), None, key),
            _ => None,
        };
        let edited = edited.map(|row| (report.changed[0].0, row.clone()));
        install_report(image, resources.sequencer, report)?;
        // A directory event can write through an index without loading
        // the list. The parallel readers of a release have no local worlds.
        // Give them one image of each complete list that an open page used.
        if advance && self.bindings.peers.len() > 1 {
            let store = resources.sequencer.store();
            let changed = report
                .changed
                .iter()
                .map(|(key, _)| *key)
                .collect::<BTreeSet<_>>();
            for relation in changed {
                if image.sequenced().relation(relation).is_some() {
                    continue;
                }
                let Some(hash) = resources.worlds.activated(relation) else {
                    continue;
                };
                let Some(asset) = self.bindings.assets.installed_plan(hash) else {
                    continue;
                };
                let plan = asset.installed.verified();
                let mut required = BTreeSet::from([relation.relation]);
                demand::include_targets(&plan, &mut required);
                // A viewer's collection covers only that person's partition.
                // The same restriction applies to referenced collections.
                if required
                    .iter()
                    .any(|id| plan.relations[id].scope != Scope::PerSpace)
                {
                    continue;
                }
                // A page can run an earlier version of the table's plan.
                if store.read(|s| {
                    Ok(required
                        .iter()
                        .all(|&id| s.follows(key(&plan, id), &plan.relations[&id])))
                })? {
                    world::promote(
                        &self.bindings.publication.dependencies,
                        image,
                        store,
                        &plan,
                        required,
                    )?;
                }
            }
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
            resources.worlds.committed(report);
        }
        let report = BatchReport {
            durable: head.clone(),
            parts: if advance {
                report.parts.clone()
            } else {
                Default::default()
            },
            changed: if advance {
                report.changed.clone()
            } else {
                Vec::new()
            },
            reshaped: if advance {
                report.reshaped.clone()
            } else {
                BTreeSet::new()
            },
            ..Default::default()
        };
        self.bindings
            .stage_release(&mut resources, image, &report)?;
        self.bindings.released_page = edited.and_then(|(relation, before)| {
            let store = resources.sequencer.store();
            resources.worlds.refresh_pages(store, relation, before)
        });
        let delivery = self
            .bindings
            .release_batch(resources, &[], report, exports_changed);
        self.bindings.released_page = None;
        delivery
    }
}

/// Applies a post-sync report from a writer that committed through the
/// sequencer without staging its changes in the open image.
fn install_report(
    image: &mut MemoryImage,
    sequencer: &Sequencer,
    report: &BatchReport,
) -> HostResult<()> {
    install_synced(image, sequencer.store(), report)
}

fn install_synced(image: &mut MemoryImage, store: &Store, report: &BatchReport) -> HostResult<()> {
    let head = &report.durable;
    if head.generation != image.sequenced().positions().generation {
        return Err("Report belongs to another generation".into());
    }
    if image.sequenced().positions().batch != head.batch {
        let changes = store.read(|snapshot| {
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
