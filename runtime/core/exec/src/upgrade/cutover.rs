//! A generation is a private Store with the candidate's actual schema.
//! Its durable descriptor links to the previous generation. Only the
//! sequenced head in the home Store makes a generation reachable.

use std::{fs, path::PathBuf};

use commonfabric_core_store::{
    log::EventOutcome,
    sequencer::{EventOverlay, OverlayView},
};

use super::*;

const HEAD_PARTITION: &[u8] = b"CF/upgrade/head/1";

fn head(lineage: LineageId) -> StateKey<'static> {
    StateKey {
        site: SiteId(lineage.0),
        lineage,
        partition: HEAD_PARTITION,
    }
}

fn deletion(key: RelationKey) -> StateKey<'static> {
    let mut site = [0; 32];
    site[..4].copy_from_slice(&key.relation.0.to_be_bytes());
    StateKey {
        site: SiteId(site),
        lineage: key.lineage,
        partition: b"CF/upgrade/deleted/1",
    }
}

fn directory(home: &Store, ingress: u64) -> PathBuf {
    let mut name = home.path().as_os_str().to_owned();
    name.push(format!(".upgrade-{ingress:016x}"));
    PathBuf::from(name)
}

/// Unpublished stores are disposable until the commit outcome can be uncertain.
pub(super) struct Stage {
    pub store: Store,
    pub state: SequencerState,
    cleanup: Cleanup,
}

impl Stage {
    pub fn create(home: &Store, event: &UpgradeEvent<'_>, plan: &VerifiedPlan<'_>) -> Result<Self> {
        if event.ingress == 0 {
            return Err(Error::InvalidGeneration);
        }
        let dir = directory(home, event.ingress);
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir).map_err(binding::Error::from)?;
        let opened = (|| -> Result<_> {
            let mut store = Store::open(dir.join("rows"))?;
            store.prepare_instances()?;
            store.install_plan_with_source(plan, event.source)?;
            let state = SequencerState::open(&mut store, BatchLimits::default())?;
            Ok(Self {
                store,
                state,
                cleanup: Cleanup(Some(dir.clone())),
            })
        })();
        if opened.is_err() {
            let _ = fs::remove_dir_all(dir);
        }
        opened
    }
}

struct Cleanup(Option<PathBuf>);

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(dir) = &self.0 {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

pub(super) struct Version {
    pub previous: u64,
    pub link: Succession,
    pub relations: BTreeSet<RelationId>,
    pub sites: BTreeSet<SiteId>,
    pub inherited: BTreeSet<RelationId>,
    pub maintenance: Vec<Target>,
}

// Each immutable descriptor names just the relations this generation
// materializes. Other relations retain their existing physical rows.
impl Version {
    fn encode(&self) -> Vec<u8> {
        let mut bytes = b"CFUP\x01".to_vec();
        bytes.extend(self.previous.to_be_bytes());
        bytes.extend(self.link.predecessor.0);
        bytes.extend(self.link.successor.0);
        bytes.push(self.link.same_bundle.into());
        bytes.extend((self.relations.len() as u32).to_be_bytes());
        for r in &self.relations {
            bytes.extend(r.0.to_be_bytes());
        }
        bytes.extend((self.inherited.len() as u32).to_be_bytes());
        for r in &self.inherited {
            bytes.extend(r.0.to_be_bytes());
        }
        bytes.extend((self.maintenance.len() as u32).to_be_bytes());
        for target in &self.maintenance {
            let (kind, r, id) = match *target {
                Target::Relation(r) => (0, r, 0),
                Target::Field(r, f) => (1, r, f.0),
                Target::Index(r, i) => (2, r, i.0),
                Target::Existence(r) => (3, r, 0),
            };
            bytes.push(kind);
            bytes.extend(r.0.to_be_bytes());
            bytes.extend(id.to_be_bytes());
        }
        for site in &self.sites {
            bytes.extend(site.0);
        }
        bytes
    }

    fn decode(mut bytes: &[u8]) -> Result<Self> {
        fn take<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N]> {
            let (head, tail) = bytes.split_first_chunk().ok_or(Error::InvalidGeneration)?;
            *bytes = tail;
            Ok(*head)
        }
        if take::<5>(&mut bytes)? != *b"CFUP\x01" {
            return Err(Error::InvalidGeneration);
        }
        let previous = u64::from_be_bytes(take(&mut bytes)?);
        let link = Succession {
            predecessor: PlanHash(take(&mut bytes)?),
            successor: PlanHash(take(&mut bytes)?),
            same_bundle: match take::<1>(&mut bytes)? {
                [0] => false,
                [1] => true,
                _ => return Err(Error::InvalidGeneration),
            },
        };
        let mut relations = BTreeSet::new();
        for _ in 0..u32::from_be_bytes(take(&mut bytes)?) {
            relations.insert(RelationId(u32::from_be_bytes(take(&mut bytes)?)));
        }
        let mut inherited = BTreeSet::new();
        for _ in 0..u32::from_be_bytes(take(&mut bytes)?) {
            inherited.insert(RelationId(u32::from_be_bytes(take(&mut bytes)?)));
        }
        let mut maintenance = vec![];
        for _ in 0..u32::from_be_bytes(take(&mut bytes)?) {
            let tag = take::<1>(&mut bytes)?;
            let r = RelationId(u32::from_be_bytes(take(&mut bytes)?));
            let id = u32::from_be_bytes(take(&mut bytes)?);
            maintenance.push(match tag {
                [0] => Target::Relation(r),
                [1] => Target::Field(r, FieldId(id)),
                [2] => Target::Index(r, SearchIndexId(id)),
                [3] => Target::Existence(r),
                _ => return Err(Error::InvalidGeneration),
            });
        }
        let mut sites = BTreeSet::new();
        while !bytes.is_empty() {
            sites.insert(SiteId(take(&mut bytes)?));
        }
        Ok(Self {
            previous,
            link,
            relations,
            inherited,
            maintenance,
            sites,
        })
    }
}

/// Only the published head and its predecessors can supply live rows.
struct GenerationChain {
    anchor: Instance,
    generation: u64,
    generations: BTreeMap<u64, Store>,
    locations: BTreeMap<RelationId, u64>,
    layers: BTreeMap<RelationId, Vec<u64>>,
    maintenance: Vec<Target>,
    sites: BTreeSet<SiteId>,
    history: Vec<Succession>,
}

impl GenerationChain {
    fn open(home: &Store, lineage: LineageId) -> Result<Self> {
        let id = home.configured_instance(lineage)?;
        let (anchor, pointer) = home.reader()?.read(|s| {
            let anchor = s
                .instance(id)?
                .or(s.root_instance()?)
                .filter(|a| a.lineage == lineage && a.owner.is_none())
                .ok_or(binding::Error::Format("Missing lineage root"))?;
            Ok((anchor, s.owned_state(head(lineage), &[id])?.remove(&id)))
        })?;
        let generation = match pointer {
            Some(Labeled {
                value: Stored::Bytes(bytes),
                label: 0,
            }) => u64::from_be_bytes(bytes.try_into().map_err(|_| Error::InvalidGeneration)?),
            None => 0,
            _ => return Err(Error::InvalidGeneration),
        };
        let mut generations = BTreeMap::new();
        let mut locations = BTreeMap::new();
        let mut layers = BTreeMap::<RelationId, Vec<u64>>::new();
        let mut maintenance = vec![];
        let mut history = Vec::new();
        let mut sites = BTreeSet::new();
        let mut cursor = generation;
        let mut hash = anchor.plan;
        while cursor != 0 {
            let path = directory(home, cursor).join("rows");
            if !path.is_file() || generations.contains_key(&cursor) {
                return Err(Error::InvalidGeneration);
            }
            let store = Store::open(path)?;
            let version = Version::decode(
                &store
                    .installation(lineage)?
                    .ok_or(Error::InvalidGeneration)?,
            )?;
            if version.link.successor != hash {
                return Err(Error::InvalidGeneration);
            }
            if cursor == generation {
                sites = version.sites;
            }
            for relation in version.inherited {
                if !locations.contains_key(&relation) {
                    layers.entry(relation).or_default().push(cursor);
                }
            }
            maintenance.extend(version.maintenance);
            for relation in version.relations {
                locations.entry(relation).or_insert(cursor);
            }
            generations.insert(cursor, store);
            history.push(version.link);
            cursor = version.previous;
            hash = version.link.predecessor;
        }
        history.reverse();
        let sources = home.succession_history(lineage)?;
        if sources.last().is_some_and(|(h, _)| *h != hash) {
            return Err(Error::StalePlan);
        }
        let mut links: Vec<_> = sources
            .windows(2)
            .map(|pair| Succession {
                predecessor: pair[0].0,
                successor: pair[1].0,
                same_bundle: pair[0].1 == pair[1].1,
            })
            .collect();
        links.extend(history);
        Ok(Self {
            anchor,
            generation,
            generations,
            locations,
            layers,
            maintenance,
            sites,
            history: links,
        })
    }

    // A writer hook commits beside its rows. Inherited relations can
    // still have live bindings in both the base and the overlay.
    fn active(&self) -> BTreeSet<u64> {
        self.locations
            .values()
            .chain(self.layers.values().flatten())
            .copied()
            .collect()
    }
}

/// A validated chain of cutovers. Inspect the published bytes independently
/// of whether the current verifier can admit their schema for execution.
pub struct PublishedGeneration<'a> {
    home: &'a Store,
    chain: GenerationChain,
}

impl<'a> PublishedGeneration<'a> {
    pub fn open(home: &'a Store, lineage: LineageId) -> Result<Self> {
        Ok(Self {
            home,
            chain: GenerationChain::open(home, lineage)?,
        })
    }

    pub fn hash(&self) -> PlanHash {
        self.chain.anchor.plan
    }

    /// Only the selected generation can supply the root. Dependencies
    /// can also live in the home store or an inherited generation.
    pub fn plan_bytes(&self, hash: PlanHash) -> binding::Result<Option<Vec<u8>>> {
        let current = self
            .chain
            .generations
            .get(&self.chain.generation)
            .unwrap_or(self.home);
        let bytes = current.read(|s| s.plan_bytes(hash))?;
        if bytes.is_some() || hash == self.hash() {
            return Ok(bytes);
        }
        for store in self.chain.generations.values().chain([self.home]) {
            if !std::ptr::eq(store, current)
                && let Some(bytes) = store.read(|s| s.plan_bytes(hash))?
            {
                return Ok(Some(bytes));
            }
        }
        crate::space_instance::following::release_bytes(self.home, hash)
    }

    pub fn succession_chain(&self) -> Result<Vec<succession::Installation>> {
        UpgradeSpace::read_chain(
            self.home,
            self.chain.anchor.lineage,
            self.chain.generation,
            &self.chain.history,
        )
    }
}

/// Exclusive lineage view. The host keeps the generation directories with
/// the home database and routes plan, relation and site reads through here.
pub struct UpgradeSpace<'s> {
    pub(super) home: &'s mut Store,
    pub(super) space_id: [u8; 32],
    chain: GenerationChain,
    plan: ExecutablePlan,
    executable: bool,
    pub(super) classes: labels::Classes,
    live: BTreeMap<u64, SequencerState>,
}

impl<'s> UpgradeSpace<'s> {
    /// Opens the configured instance or the designated root of a lineage.
    /// The anchor is a witness to the current hash, never a cutover selector.
    pub fn open(home: &'s mut Store, space_id: [u8; 32], lineage: LineageId) -> Result<Self> {
        let chain = GenerationChain::open(home, lineage)?;
        let anchor = chain.anchor;
        let current = chain.generations.get(&chain.generation).unwrap_or(home);
        let bytes = current
            .reader()?
            .read(|s| s.plan_bytes(anchor.plan))?
            .ok_or(Error::StalePlan)?;
        let plan = decode_executable(&bytes).map_err(binding::Error::from)?;
        if plan.header.lineage != lineage {
            return Err(Error::StalePlan);
        }
        let executable = match verify_plan(&plan) {
            Ok(verified) if verified.hash() == anchor.plan => true,
            // A retained schema may supply rows for an upgrade even when
            // its event or writer declarations no longer admit execution.
            Err(_) => {
                commonfabric_core_verify::PlanSchema::stored(&plan, anchor.plan)
                    .map_err(|_| Error::StalePlan)?;
                false
            }
            _ => return Err(Error::StalePlan),
        };
        let classes = labels::Classes::open(home)?;
        Ok(Self {
            home,
            space_id,
            chain,
            executable,
            plan,
            classes,
            live: BTreeMap::new(),
        })
    }

    pub fn plan(&self) -> &ExecutablePlan {
        &self.plan
    }
    pub fn hash(&self) -> PlanHash {
        self.chain.anchor.plan
    }
    pub fn history(&self) -> &[Succession] {
        &self.chain.history
    }
    pub fn home(&self) -> &Store {
        self.home
    }

    pub fn installed(&self) -> &Store {
        self.chain
            .generations
            .get(&self.chain.generation)
            .unwrap_or(self.home)
    }

    pub(super) fn key(&self, relation: RelationId) -> RelationKey {
        RelationKey {
            lineage: self.chain.anchor.lineage,
            relation,
        }
    }

    /// Returns the full base for an active relation. Use row for a logical
    /// read including defaults, edits and deletions in inherited layouts.
    pub fn storage(&self, relation: RelationId) -> Result<&Store> {
        if !self.plan.relations.contains_key(&relation) {
            return Err(Error::Evaluation(Refusal::Missing));
        }
        Ok(self
            .chain
            .locations
            .get(&relation)
            .map_or(&*self.home, |id| &self.chain.generations[id]))
    }

    pub(super) fn require_bindings(&self, input: &UpgradeCheckInput<'_>) -> Result<()> {
        let lineage = self.chain.anchor.lineage;
        let mut peers = Vec::new();
        let mut heads = BTreeMap::new();
        for other in self.home.read(|s| s.state_lineages(HEAD_PARTITION))? {
            if other != lineage {
                let mut chain = GenerationChain::open(self.home, other)?;
                heads.insert(other, chain.anchor.plan);
                for id in chain.active() {
                    peers.push(
                        chain
                            .generations
                            .remove(&id)
                            .ok_or(Error::InvalidGeneration)?,
                    );
                }
            }
        }
        let stores: Vec<_> = self
            .chain
            .active()
            .iter()
            .map(|id| &self.chain.generations[id])
            .chain(&peers)
            .collect();
        bindings::require_generation_bindings(self.home, &stores, &heads, input)
    }

    pub(super) fn generation(&self) -> u64 {
        self.chain.generation
    }

    pub fn maintenance(&self) -> &[Target] {
        &self.chain.maintenance
    }

    pub(super) fn layers(&self, relation: RelationId) -> impl Iterator<Item = &Store> {
        self.chain
            .layers
            .get(&relation)
            .into_iter()
            .flatten()
            .map(|id| &self.chain.generations[id])
    }

    pub fn row(&self, relation: RelationId, id: RowId) -> Result<Option<Row>> {
        let base = self.storage(relation)?;
        for layer in self.layers(relation) {
            let key = self.key(relation);
            let (row, deleted) = layer.reader()?.read(|s| {
                let owner = Id::from_bytes(id);
                Ok((
                    s.get(key, &id)?,
                    !s.owned_state(deletion(key), &[owner])?.is_empty(),
                ))
            })?;
            if let Some(mut row) = row {
                labels::project(&self.plan, relation, &mut row)?;
                return Ok(Some(row));
            }
            if deleted {
                return Ok(None);
            }
        }
        let row = base.reader()?.read(|s| s.get(self.key(relation), &id))?;
        row.map(|mut row| {
            labels::project(&self.plan, relation, &mut row)?;
            Ok(row)
        })
        .transpose()
    }

    pub fn label(&self, class: u32) -> Result<&FactoredLabel> {
        self.classes.get(class)
    }

    /// Retired state remains in the owner table for retention. New owners
    /// and sites read the supplied declaration until the first write.
    pub fn site(
        &self,
        site: SiteId,
        partition: &[u8],
        owner: Id,
        default: Labeled,
    ) -> Result<Option<Labeled>> {
        if !self.chain.sites.contains(&site) {
            return Ok(None);
        }
        let key = StateKey {
            lineage: self.chain.anchor.lineage,
            site,
            partition,
        };
        Ok(Some(
            self.home
                .reader()?
                .read(|s| s.owned_state(key, &[owner]))?
                .remove(&owner)
                .unwrap_or(default),
        ))
    }

    /// Runs an admitted batch on its active physical store. For an inherited
    /// layout the host resolves base inputs with row before submitting full
    /// replacements. The sequencer view contains the local edits only.
    pub fn submit(
        &mut self,
        relation: RelationId,
        events: Vec<QueuedEvent>,
        handler: &mut impl BatchHandler,
        options: BatchOptions<'_>,
    ) -> Result<BatchReport> {
        self.storage(relation)?;
        if !self.executable || events.iter().any(|e| e.plan_hash != self.hash().0) {
            return Err(Error::StalePlan);
        }
        let location_for = |r: &RelationId| {
            self.chain
                .layers
                .get(r)
                .and_then(|ids| ids.first())
                .or_else(|| self.chain.locations.get(r))
                .copied()
                .unwrap_or(0)
        };
        let location = location_for(&relation);
        let store = self
            .chain
            .generations
            .get_mut(&location)
            .unwrap_or(self.home);
        let state = match self.live.entry(location) {
            std::collections::btree_map::Entry::Vacant(e) => {
                store.prepare_instances()?;
                e.insert(SequencerState::open(store, BatchLimits::default())?)
            }
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
        };
        let mut run = |event: &QueuedEvent, view: &mut OverlayView<'_>| {
            let overlay = handler.run(event, view)?;
            for key in overlay
                .upserts
                .iter()
                .map(|(k, _)| k)
                .chain(overlay.deletes.iter().map(|(k, _)| k))
            {
                if key.lineage != self.chain.anchor.lineage
                    || !self.plan.relations.contains_key(&key.relation)
                    || location_for(&key.relation) != location
                {
                    return Err(binding::Error::Format("Write crosses physical generations"));
                }
            }
            Ok(overlay)
        };
        let mut sequencer = Sequencer::resume(store, state);
        if !self
            .chain
            .layers
            .values()
            .any(|ids| ids.first() == Some(&location))
        {
            return Ok(sequencer.submit(events, &mut run, options)?);
        }
        // The commit checker sees only handlers whose guards passed. The
        // sequencer can still refuse the later ones when the batch exceeds its
        // page bound, so each event keeps its own deletions. Mark them
        // even when an inherited row has no local copy yet.
        let deletes = std::cell::RefCell::new(Vec::new());
        let mut check = options.check;
        let mut record = |event: &QueuedEvent, view: &OverlayView<'_>, overlay: &EventOverlay| {
            if let Some(previous) = check.as_deref_mut() {
                previous.check(event, view, overlay)?;
            }
            let actor = PrincipalId(event.principal);
            if !overlay.deletes.is_empty() {
                deletes
                    .borrow_mut()
                    .push((event.ingress, actor, overlay.deletes.clone()));
            }
            Ok(())
        };
        let previous = options.write_plane;
        let write = |writer: &binding::Writer<'_>,
                     records: &[commonfabric_core_store::log::PlaneRecord]| {
            if let Some(previous) = previous {
                previous(writer, records)?;
            }
            let marker = Labeled {
                value: Stored::Unit,
                label: 0,
            };
            for (ingress, actor, rows) in deletes.borrow().iter() {
                if writer.applied_batch(*ingress, *actor)?.is_none() {
                    continue;
                }
                for &(key, id) in rows {
                    writer.handle_state(deletion(key), Id::from_bytes(id), &marker, |_, _| {
                        Ok(marker.clone())
                    })?;
                }
            }
            Ok(())
        };
        let options = BatchOptions {
            signer_keys: options.signer_keys,
            signatures: options.signatures,
            call: options.call,
            coarse_time_ms: options.coarse_time_ms,
            remote_basis: options.remote_basis,
            partition_principals: options.partition_principals,
            derive: options
                .derive
                .map(|hook| hook as &mut dyn commonfabric_core_store::sequencer::DeriveHook),
            check: Some(&mut record),
            write_plane: Some(Box::new(write)),
        };
        let mut report = sequencer.submit(events, &mut run, options)?;
        let mut changes: BTreeSet<_> = report.changed.into_iter().collect();
        let applied: BTreeSet<_> = report
            .outcomes
            .iter()
            .filter(|(_, outcome)| outcome.applied())
            .map(|&(ingress, _)| ingress)
            .collect();
        for (ingress, _, rows) in deletes.into_inner() {
            if applied.contains(&ingress) {
                report.reshaped.extend(rows.iter().map(|&(key, _)| key));
                changes.extend(rows);
            }
        }
        report.changed = changes.into_iter().collect();
        Ok(report)
    }

    pub(super) fn publish(
        &mut self,
        mut stage: Stage,
        event: &UpgradeEvent<'_>,
        version: Version,
        candidate: &VerifiedPlan<'_>,
        classes: labels::Classes,
    ) -> Result<u64> {
        let lineage = self.chain.anchor.lineage;
        let descriptor = version.encode();
        stage.store.record_installation(lineage, &descriptor)?;
        let dir = stage.cleanup.0.as_ref().ok_or(Error::Aborted)?;
        for parent in [
            dir.as_path(),
            dir.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new(".")),
        ] {
            fs::File::open(parent)
                .and_then(|f| f.sync_all())
                .map_err(binding::Error::from)?;
        }
        classes.persist(&mut stage.store)?;
        classes.persist(self.home)?;
        let anchor = Instance {
            plan: candidate.hash(),
            ..self.chain.anchor
        };
        let owner = self.home.configured_instance(lineage)?;
        let pointer = Labeled {
            value: Stored::Bytes(event.ingress.to_be_bytes().to_vec()),
            label: 0,
        };
        self.live.remove(&0);
        let mut sequencer = Sequencer::open(self.home, BatchLimits::default())?;
        let now = event.now_ms.max(sequencer.coarse_time_ms());
        let options = BatchOptions {
            coarse_time_ms: now,
            write_plane: Some(Box::new(move |writer, _| {
                let hash = writer.retain_executable(candidate)?;
                writer.advance_instances(candidate, hash, &[])?;
                writer.install_root_candidate(anchor)?;
                writer.handle_state(head(lineage), owner, &pointer, |_, _| Ok(pointer.clone()))
            })),
            ..Default::default()
        };
        let input = QueuedEvent {
            ingress: event.ingress,
            principal: event.actor.0,
            target: b"CF/upgrade/1".to_vec(),
            retry_key: None,
            plan_hash: self.chain.anchor.plan.0,
            arguments: vec![],
            evidence: Some(descriptor),
            admitted_at_ms: now,
            random_seed: [0; 32],
            provenance: None,
        };
        // An indeterminate sync may already have published the pointer.
        let unpublished = stage.cleanup.0.take();
        let report = sequencer.submit(
            vec![input],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                Ok(EventOverlay::new(EventOutcome::Accepted(
                    anchor.plan.0.to_vec(),
                )))
            },
            options,
        )?;
        let report = report.require_accepted().inspect_err(|_| {
            stage.cleanup.0 = unpublished;
        })?;
        self.chain.anchor = anchor;
        self.chain.generation = event.ingress;
        self.chain
            .generations
            .insert(self.chain.generation, stage.store);
        self.chain.sites = version.sites;
        self.chain.history.push(version.link);
        self.classes = classes;
        self.plan = candidate.executable().clone();
        self.executable = true;
        self.chain.maintenance.extend(version.maintenance);
        for r in version.inherited {
            self.chain
                .layers
                .entry(r)
                .or_default()
                .insert(0, self.chain.generation);
        }
        for r in version.relations {
            self.chain.layers.remove(&r);
            self.chain.locations.insert(r, self.chain.generation);
        }
        Ok(report.durable.batch)
    }
}

// A single outstanding batch bounds memory and preserves commit order. The
// live writer can run its next event while the private writer syncs.
pub(super) struct Background {
    queue: Option<std::sync::mpsc::SyncSender<(QueuedEvent, EventOverlay)>>,
    writer: Option<std::thread::JoinHandle<binding::Result<Stage>>>,
    commits: std::sync::mpsc::Receiver<()>,
    pending: bool,
}

impl Background {
    pub fn start(mut stage: Stage) -> Result<Self> {
        let (queue, inbox) = std::sync::mpsc::sync_channel::<(QueuedEvent, EventOverlay)>(1);
        let (done, commits) = std::sync::mpsc::channel();
        let writer = std::thread::Builder::new()
            .name("migration".into())
            .spawn(move || {
                for (event, overlay) in inbox {
                    let options = BatchOptions {
                        coarse_time_ms: event.admitted_at_ms,
                        ..Default::default()
                    };
                    let mut overlay = Some(overlay);
                    Sequencer::resume(&mut stage.store, &mut stage.state)
                        .submit(
                            vec![event],
                            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                                overlay
                                    .take()
                                    .ok_or(binding::Error::Format("Repeated migration batch"))
                            },
                            options,
                        )?
                        .require_accepted()?;
                    let _ = done.send(());
                }
                Ok(stage)
            })
            .map_err(binding::Error::from)?;
        Ok(Self {
            queue: Some(queue),
            writer: Some(writer),
            commits,
            pending: false,
        })
    }

    pub fn available(&mut self, wait: bool) -> Result<bool> {
        if self.pending {
            if wait {
                if self.commits.recv().is_err() {
                    self.finish()?;
                    return Err(Error::Aborted);
                }
            } else {
                match self.commits.try_recv() {
                    Ok(()) => (),
                    Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(false),
                    Err(_) => {
                        self.finish()?;
                        return Err(Error::Aborted);
                    }
                }
            }
            self.pending = false;
        }
        Ok(true)
    }

    pub fn enqueue(&mut self, event: QueuedEvent, overlay: EventOverlay) -> Result<()> {
        self.available(true)?;
        self.pending = true;
        if self
            .queue
            .as_ref()
            .ok_or(Error::Aborted)?
            .send((event, overlay))
            .is_err()
        {
            self.finish()?;
            return Err(Error::Aborted);
        }
        Ok(())
    }

    pub fn finish(&mut self) -> Result<Stage> {
        self.queue.take();
        Ok(self
            .writer
            .take()
            .ok_or(Error::Aborted)?
            .join()
            .map_err(|_| Error::Aborted)??)
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        if self.writer.is_some() {
            let _ = self.finish();
        }
    }
}
