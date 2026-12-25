//! Atomic publication of a verified release generation. The reserved
//! instance keeps executable bytes and lock independently of source consent.

use super::*;
use crate::space_instance::Saved;
use commonfabric_core_ir::{
    bundle::SourceBundle,
    identity::Id,
    plan::{ExecutablePlan, PlanHash, decode_executable, encode_executable},
};
use commonfabric_core_store::{
    binding::{Snapshot, SourceFiles, Store, StoredSourceBundle},
    instances::Instance,
};
use commonfabric_core_verify::VerifiedPlan;
use std::{collections::BTreeMap, sync::Arc};

const GENERATIONS: u32 = 7;
const MAPS: u32 = 9;
const RELEASE_LINKS: u32 = 8;
/// For a release's plan, a compiler that gave it and the bundle it came from.
const COMPILERS: u32 = 10;
const INTERNAL: u32 = 28;
const INVALID: Error = Error::Format("Invalid release generation");

pub struct Cutover<'a> {
    pub follow: Follow,
    pub ingress: Hash,
    pub number: u64,
    pub evidence: Option<commonfabric_core_kernel::succession::Evidence>,
    pub migration: Option<binding::ReleaseMigration>,
    pub previous: Option<&'a commonfabric_core_verify::PlanSchema<'a>>,
    pub plan: &'a VerifiedPlan<'a>,
    pub imports: &'a [(Hash, Vec<u8>)],
    pub lock: &'a [u8],
    pub bundle: Option<&'a SourceBundle>,
    pub replacement: Option<Vec<u8>>,
    pub input: Vec<u8>,
    pub restored_position: Option<u64>,
    pub restored_admission: Option<&'a commonfabric_core_store::space::follow::ReleaseAdmission>,
    pub now_ms: i64,
}

/// What a release brought beside its plan.
pub(in crate::space_instance) struct ReleaseFiles {
    pub lock: Arc<[u8]>,
    /// The hashes of the plans that it links.
    pub imports: Vec<Hash>,
}

/// The files of the version that a lineage runs. A later save or release has
/// another position, also if it brings the same plan.
pub(in crate::space_instance) struct RunningFiles {
    plan: PlanHash,
    position: u64,
    /// `None` if a save installed the version, and not a release.
    files: Option<Arc<ReleaseFiles>>,
}

fn generation(
    store: &Store,
    hash: PlanHash,
) -> binding::Result<Option<commonfabric_core_store::kept::Element>> {
    projection::get(store, GENERATIONS, hash.0)
}

/// Returns canonical release bytes to the executor and offline inspector.
pub fn release_bytes(store: &Store, hash: PlanHash) -> binding::Result<Option<Vec<u8>>> {
    store.read(|s| release_bytes_in(s, hash))
}

fn release_bytes_in(s: &Snapshot<'_>, hash: PlanHash) -> binding::Result<Option<Vec<u8>>> {
    let Some(mut row) = projection::get_in(s, GENERATIONS, hash.0)? else {
        return Ok(None);
    };
    match row.fields.remove(&1) {
        Some(Value::Bytes(bytes)) if content_hash(&bytes) == hash.0 => Ok(Some(bytes)),
        _ => Err(INVALID),
    }
}

/// The bytes of a plan that the space holds. A part of a release can be stored
/// with the release alone.
pub fn executable_bytes(s: &Snapshot<'_>, hash: PlanHash) -> binding::Result<Option<Vec<u8>>> {
    match s.plan_bytes(hash)? {
        Some(bytes) => Ok(Some(bytes)),
        None => release_bytes_in(s, hash),
    }
}

/// A configured or released child can live only in the generation
/// projection. Fetch just the dependencies of the actual destination.
pub(super) fn installed_declaration(
    writer: &binding::Writer<'_>,
    hash: PlanHash,
) -> binding::Result<ExecutablePlan> {
    if let Some(plan) = writer.retained_plan(hash)? {
        return Ok(plan);
    }
    let row = writer
        .kept_get(&projection::definition(GENERATIONS), Id::from_bytes(hash.0))?
        .ok_or(INVALID)?;
    match row.fields.get(&1) {
        Some(Value::Bytes(bytes)) if content_hash(bytes) == hash.0 => Ok(decode_executable(bytes)?),
        _ => Err(INVALID),
    }
}

/// Returns the retained lock for an installed release, including releases
/// whose followers declined the source bundle.
pub fn release_lock(store: &Store, hash: PlanHash) -> binding::Result<Option<Vec<u8>>> {
    let Some(mut row) = generation(store, hash)?.filter(|row| row.position != 0) else {
        return Ok(None);
    };
    match row.fields.remove(&2) {
        Some(Value::Bytes(lock)) => Ok(Some(lock)),
        _ => Err(INVALID),
    }
}

/// The lock of a plan that the space holds, or `None` if neither a save nor a
/// release installed it. An open space answers faster
/// ([`SpaceInstance::plan_lock`]).
pub fn plan_lock(store: &Store, plan: PlanHash) -> binding::Result<Option<Vec<u8>>> {
    stored_lock(store, plan, || {
        let own = generation(store, plan)?.filter(|row| row.position != 0);
        match own {
            Some(_) => Ok(Some(plan)),
            None => Ok(releases(store)?.get(&plan).copied()),
        }
    })
}

/// Reads the lock that came with the last save of `plan`, or else with its last
/// release.
fn stored_lock(
    store: &Store,
    plan: PlanHash,
    last_release: impl FnOnce() -> binding::Result<Option<PlanHash>>,
) -> binding::Result<Option<Vec<u8>>> {
    if let Some(lock) = store.source_lock(plan)? {
        return Ok(Some(lock));
    }
    match last_release()? {
        Some(release) => release_lock(store, release),
        None => Ok(None),
    }
}

/// Finds, for each plan that a release brought, the plan of the last release that
/// did. The rows hold whole programs, so a space reads all of them only once.
fn releases(store: &Store) -> binding::Result<BTreeMap<PlanHash, PlanHash>> {
    let mut rows: Vec<_> = projection::load(store, GENERATIONS)?
        .into_values()
        .filter(|row| row.position != 0)
        .collect();
    rows.sort_by_key(|row| row.position);
    let mut last = BTreeMap::new();
    for row in rows {
        let release = PlanHash(*row.id.as_bytes());
        let Some(Value::Bytes(imports)) = row.fields.get(&3) else {
            return Err(INVALID);
        };
        last.insert(release, release);
        for import in imports.as_chunks::<32>().0 {
            last.insert(PlanHash(*import), release);
        }
    }
    Ok(last)
}

/// Returns the version of a compiler that gave `plan` from `bundle` (LIFE-97).
fn release_compiler(
    store: &Store,
    plan: PlanHash,
    bundle: Hash,
) -> binding::Result<Option<String>> {
    let Some(mut row) = projection::get(store, COMPILERS, plan.0)? else {
        return Ok(None);
    };
    let (Some(Value::Text(version)), Some(Value::Bytes(source))) =
        (row.fields.remove(&1), row.fields.remove(&2))
    else {
        return Err(INVALID);
    };
    if source != bundle {
        return Ok(None);
    }
    String::from_utf8(version).map(Some).map_err(|_| INVALID)
}

/// The admin install and its audit digest are committed in the same batch.
pub struct ReleaseLink {
    /// Explicit apply and automatic admission can have the same principal.
    /// A retained link without this field leaves the mode unknown.
    pub owner_applied: Option<bool>,
    pub batch: u64,
    pub position: u64,
    pub plan: Hash,
    pub prior: Hash,
    pub record: Hash,
}

/// The same executable may be published with a different lock or bundle.
pub fn has_release_link(store: &Store, digest: Hash) -> binding::Result<bool> {
    Ok(projection::get(store, RELEASE_LINKS, digest)?.is_some())
}

pub fn release_links(store: &Store) -> binding::Result<Vec<ReleaseLink>> {
    projection::load(store, RELEASE_LINKS)?
        .into_values()
        .map(|row| {
            let field = |id| match row.fields.get(&id) {
                Some(Value::Bytes(b)) => b.as_slice().try_into().map_err(|_| INVALID),
                _ => Err(INVALID),
            };
            let Some(Value::Bytes(position)) = row.fields.get(&3) else {
                return Err(INVALID);
            };
            Ok(ReleaseLink {
                owner_applied: match row.fields.get(&4) {
                    None => None,
                    Some(Value::Bool(applied)) => Some(*applied),
                    _ => return Err(INVALID),
                },
                batch: row.position,
                plan: field(1)?,
                prior: field(2)?,
                record: *row.id.as_bytes(),
                position: u64::from_le_bytes(position.as_slice().try_into().map_err(|_| INVALID)?),
            })
        })
        .collect()
}

/// A plan import supplies executable bytes without installing a second
/// schema for a declaration from the root compilation. Writes nothing if the
/// space holds every import.
pub fn retain_imports(store: &mut Store, imports: Vec<(PlanHash, Vec<u8>)>) -> binding::Result<()> {
    let mut lacking = Vec::new();
    for (hash, bytes) in imports {
        if content_hash(&bytes) != hash.0 {
            return Err(INVALID);
        }
        if projection::get(store, GENERATIONS, hash.0)?.is_none() {
            let row = projection::row(hash.0, 0, Value::Bytes(bytes));
            lacking.push((hash.0, row));
        }
    }
    if lacking.is_empty() {
        return Ok(());
    }
    let mut rows = projection::load(store, GENERATIONS)?;
    rows.extend(lacking);
    store.write(|writer| projection::publish(writer, GENERATIONS, rows))
}

impl SpaceInstance {
    /// Each call borrows the writer for one bounded migration turn.
    pub fn begin_release<'a>(
        &mut self,
        input: &'a commonfabric_core_verify::upgrade::UpgradeCheckInput<'a>,
    ) -> crate::upgrade::Result<Option<crate::upgrade::follow::Migration<'a>>> {
        crate::upgrade::follow::Migration::begin(&mut self.store, input)
    }

    pub fn migrate_release(
        &mut self,
        job: &mut crate::upgrade::follow::Migration<'_>,
    ) -> crate::upgrade::Result<bool> {
        job.turn(&mut self.store)
    }

    pub fn refuse_release(&mut self, id: Hash, digest: Hash, stage: &Stage) -> binding::Result<()> {
        self.store.refuse_release(
            id,
            digest,
            commonfabric_core_store::space::follow::Refusal {
                reason: stage.refusal.clone().ok_or(INVALID)?,
                changes: stage.changes.clone(),
                difference: stage.difference.clone(),
            },
        )
    }

    pub fn reclaim_release(&mut self, lineage: LineageId) -> binding::Result<bool> {
        self.store.reclaim_release(
            lineage,
            crate::upgrade::MigrationTurnBudget::default().max_rows,
        )
    }

    /// The directory supplies the home lookup for DATA-72 registrations.
    pub fn set_reference_publisher(
        &mut self,
        resolver: std::sync::Arc<commonfabric_core_store::space::follow::ReferencePublisher>,
    ) {
        self.store.set_reference_publisher(resolver);
    }

    pub fn replacement_map(&self, lineage: LineageId) -> binding::Result<Option<Vec<u8>>> {
        Ok(
            match projection::get(&self.store, MAPS, lineage.0)?
                .and_then(|mut r| r.fields.remove(&1))
            {
                Some(Value::Bytes(bytes)) => Some(bytes),
                _ => None,
            },
        )
    }

    pub fn running(&self, lineage: LineageId) -> Option<Saved> {
        self.admin.current(lineage)
    }

    /// The running plan of each lineage whose source the space holds.
    pub fn running_with_source(&self) -> impl Iterator<Item = Saved> + '_ {
        self.admin.running().filter(|s| s.bundle_id.is_some())
    }

    pub fn executable_bytes(&self, hash: PlanHash) -> binding::Result<Option<Vec<u8>>> {
        self.store.read(|s| executable_bytes(s, hash))
    }

    /// The files of the release that installed `saved`, or `None` if a save did.
    /// The space keeps those of the version that each lineage runs.
    pub(in crate::space_instance) fn release_files(
        &self,
        saved: Saved,
    ) -> binding::Result<Option<Arc<ReleaseFiles>>> {
        // A batch has a later position than 0, so a record there can still change.
        if self.running(saved.lineage) != Some(saved) || saved.position == 0 {
            return self.read_release_files(saved);
        }
        if let Some(kept) = self.running_files.borrow().get(&saved.lineage)
            && (kept.plan, kept.position) == (saved.plan_hash, saved.position)
        {
            return Ok(kept.files.clone());
        }
        let files = self.read_release_files(saved)?;
        let kept = RunningFiles {
            plan: saved.plan_hash,
            position: saved.position,
            files: files.clone(),
        };
        self.running_files.borrow_mut().insert(saved.lineage, kept);
        Ok(files)
    }

    fn read_release_files(&self, saved: Saved) -> binding::Result<Option<Arc<ReleaseFiles>>> {
        let Some(row) =
            generation(&self.store, saved.plan_hash)?.filter(|r| r.position == saved.position)
        else {
            return Ok(None);
        };
        let (Some(Value::Bytes(lock)), Some(Value::Bytes(imports))) =
            (row.fields.get(&2), row.fields.get(&3))
        else {
            return Err(INVALID);
        };
        Ok(Some(Arc::new(ReleaseFiles {
            lock: lock.as_slice().into(),
            imports: imports.as_chunks::<32>().0.to_vec(),
        })))
    }

    /// As [`release_lock`], for a plan of `lineage`. It reads nothing for the
    /// release that the lineage runs, once the space has read its files.
    pub fn release_lock(
        &self,
        lineage: LineageId,
        plan: PlanHash,
    ) -> binding::Result<Option<Arc<[u8]>>> {
        if let Some(saved) = self
            .running(lineage)
            .filter(|saved| saved.plan_hash == plan)
            && let Some(files) = self.release_files(saved)?
        {
            return Ok(Some(files.lock.clone()));
        }
        Ok(release_lock(&self.store, plan)?.map(Arc::from))
    }

    pub fn lineage_imports(&self, saved: Saved) -> binding::Result<Vec<Hash>> {
        if let Some(files) = self.release_files(saved)? {
            return Ok(files.imports.clone());
        }
        let Some(row) = projection::get(
            &self.store,
            projection::SAVES,
            content_hash(&saved.position.to_le_bytes()),
        )?
        else {
            return Ok(vec![]);
        };
        let Some(Value::Bytes(hashes)) = row.fields.get(&3) else {
            return Err(INVALID);
        };
        if hashes.len() % 32 != 0 {
            return Err(INVALID);
        }
        Ok(hashes.as_chunks::<32>().0.to_vec())
    }

    pub fn lineage_lock(&self, lineage: LineageId) -> binding::Result<Option<Arc<[u8]>>> {
        let Some(saved) = self.running(lineage) else {
            return Ok(None);
        };
        if let Some(files) = self.release_files(saved)? {
            return Ok(Some(files.lock.clone()));
        }
        Ok(self.store.source_lock(saved.plan_hash)?.map(Arc::from))
    }

    /// The lock that names the parts of an instance's version. An instance that
    /// stays on an earlier version of its pattern lacks the names that a later
    /// save added, and has some that it retired.
    pub fn instance_lock(
        &self,
        lineage: LineageId,
        plan: PlanHash,
    ) -> binding::Result<Option<Arc<[u8]>>> {
        let running = self.running(lineage);
        if running.is_some_and(|saved| saved.plan_hash == plan) {
            return self.lineage_lock(lineage);
        }
        // A pattern that the running release brought has the lock of that release.
        if let Some(saved) = running
            && let Some(files) = self.release_files(saved)?
            && files.imports.contains(&plan.0)
        {
            return Ok(Some(files.lock.clone()));
        }
        match self.plan_lock(plan)? {
            Some(lock) => Ok(Some(lock.into())),
            None => self.lineage_lock(lineage),
        }
    }

    /// The lock of a plan that the space holds, or `None` if neither a save nor
    /// a release installed it.
    pub fn plan_lock(&self, plan: PlanHash) -> binding::Result<Option<Vec<u8>>> {
        stored_lock(&self.store, plan, || self.last_release(plan))
    }

    /// Returns the plan of the last release that installed `plan`, as its own
    /// or as one of the patterns that it brought.
    fn last_release(&self, plan: PlanHash) -> binding::Result<Option<PlanHash>> {
        if let Some(releases) = self.releases.get() {
            return Ok(releases.get(&plan).copied());
        }
        let releases = releases(&self.store)?;
        Ok(self.releases.get_or_init(|| releases).get(&plan).copied())
    }

    /// The source record of an installed plan. The record of a release names a
    /// compiler only after [`Self::record_compiler`], and "release" before.
    pub fn installed_source(&self, hash: PlanHash) -> binding::Result<Option<StoredSourceBundle>> {
        let Some(Value::Bytes(bytes)) =
            generation(&self.store, hash)?.and_then(|mut r| r.fields.remove(&4))
        else {
            return self.store.source_bundle(hash);
        };
        let bundle = SourceBundle::decode(&bytes)?;
        let files = SourceFiles {
            entry: bundle.entry,
            modules: bundle
                .modules
                .into_iter()
                .map(commonfabric_core_ir::bundle::file_bytes)
                .collect::<std::result::Result<_, _>>()?,
            lock: bundle.lock.ok_or(INVALID)?,
        };
        let record = files.record("release")?;
        let compiler = release_compiler(&self.store, hash, record.bundle_hash)?;
        Ok(Some(StoredSourceBundle {
            bundle_hash: record.bundle_hash,
            entry: record.entry,
            compiler_version: compiler.unwrap_or(record.compiler_version),
            bytes: record.bytes,
            export: "default".into(),
            debug: None,
            files: Some(files),
        }))
    }

    /// Returns true if `running` is an installed release whose bundle was kept,
    /// and no compiler is recorded that gives its plan from it (LIFE-97).
    pub fn uncompared_release(&self, running: &Saved) -> binding::Result<bool> {
        let Some(bundle) = running.bundle_id else {
            return Ok(false);
        };
        Ok(
            release_compiler(&self.store, running.plan_hash, bundle)?.is_none()
                && generation(&self.store, running.plan_hash)?
                    .is_some_and(|row| row.position == running.position),
        )
    }

    /// Returns true if a compiler is recorded that gives the plan of this
    /// version from its bundle (LIFE-97).
    pub(in crate::space_instance) fn compared_release(
        &self,
        saved: &Saved,
    ) -> binding::Result<bool> {
        let Some(bundle) = saved.bundle_id else {
            return Ok(false);
        };
        Ok(release_compiler(&self.store, saved.plan_hash, bundle)?.is_some())
    }

    /// Records that compiler `version` gave `plan` from `bundle` (LIFE-97).
    /// Only a server that compiled the bundle itself can know this. It stays
    /// true for every release with this plan and bundle, and no other.
    pub fn record_compiler(
        &mut self,
        plan: PlanHash,
        bundle: Hash,
        version: &str,
    ) -> binding::Result<()> {
        let mut rows = projection::load(&self.store, COMPILERS)?;
        let mut row = projection::row(plan.0, 0, Value::Text(version.as_bytes().to_vec()));
        row.fields.insert(2, Value::Bytes(bundle.to_vec()));
        rows.insert(plan.0, row);
        self.store
            .write(|writer| projection::publish(writer, COMPILERS, rows))
    }

    /// Returns an instance that a release of its lineage moves to the new plan.
    /// An instance that a handler created keeps the plan it has.
    fn anchor(&self, lineage: LineageId) -> binding::Result<Option<Id>> {
        let moving = self.store.read(|s| s.moving_instances(lineage))?;
        let mut views = self.admin.instances.values();
        let anchor = views.find(|i| {
            i.lineage == lineage && i.owning_row.is_none() && moving.contains(&i.instance_id)
        });
        Ok(anchor.map(|view| view.instance_id))
    }

    /// The owner uses a distinct ingress and receipt even if the automatic
    /// installation of this release already settled as refused.
    pub fn cutover_release(
        &mut self,
        offer: Cutover<'_>,
        owner: Option<(Event<'_>, PrincipalId)>,
        advance: impl FnOnce(&SpaceTransaction<'_, '_>, u64) -> Result<Hash, Failure>,
    ) -> binding::Result<Outcome> {
        let f = offer.follow;
        if self.active_follow(LineageId(f.target.lineage))? != Some(f) {
            return Err(INVALID);
        }
        let (actor, call) = if let Some((event, approver)) = owner {
            if self.role(approver) != Some(super::super::Role::Owner) {
                return Err(INVALID);
            }
            let call = match self.start(event, Verb::Apply, offer.ingress)? {
                Start::Settled(out) => return Ok(out),
                Start::Fresh(call) => *call,
            };
            (approver, call)
        } else {
            let target = EventTarget {
                instance: content_hash(SPACE_INSTANCE.as_bytes()),
                handler: INTERNAL,
                owning_row: None,
            };
            if let Some(receipt) =
                self.store
                    .space_receipt(f.origin.owner, target, &offer.ingress)?
            {
                return Ok(receipt);
            }
            (
                f.origin.owner,
                self.handler_invocation(
                    f.origin.owner,
                    INTERNAL,
                    Some(&offer.ingress),
                    offer.ingress,
                    offer.now_ms,
                )?,
            )
        };
        let hash = offer.plan.hash();
        let lineage = offer.plan.header.lineage;
        let executable = encode_executable(offer.plan.executable())?;
        let mut rows = projection::load(&self.store, GENERATIONS)?;
        let mut row = projection::row(hash.0, 0, Value::Bytes(executable.clone()));
        row.fields.insert(2, Value::Bytes(offer.lock.to_vec()));
        let mut imports = vec![];
        for (key, bytes) in offer.imports {
            if content_hash(bytes) != *key {
                return Err(INVALID);
            }
            imports.extend(key);
            rows.entry(*key)
                .or_insert_with(|| projection::row(*key, 0, Value::Bytes(bytes.clone())));
        }
        row.fields.insert(3, Value::Bytes(imports));
        let bundle = if let Some(source) = offer.bundle {
            let bytes = source.encode()?;
            row.fields.insert(4, Value::Bytes(bytes));
            Some(source.hash()?.0)
        } else {
            None
        };
        let anchor = self.anchor(lineage)?;
        let mut maps = if offer.replacement.is_some() {
            Some(projection::load(&self.store, MAPS)?)
        } else {
            None
        };
        let mut links = projection::load(&self.store, RELEASE_LINKS)?;
        // The final directory turn holds the writer through settlement.
        let prior = match (self.running(lineage), offer.previous) {
            (None, None) => [0; 32],
            (Some(saved), Some(previous))
                if saved.plan_hash == previous.hash()
                    && crate::upgrade::broken_binding(&self.store, previous, offer.plan)?
                        .is_none() =>
            {
                saved.plan_hash.0
            }
            _ => return self.refuse_follow(&call, ReasonClass::Guard),
        };
        let revision = self.admin.next_revision(lineage)?;
        // A restore uses the internal invocation above. The historical
        // approver is attribution only and receives no role or authority.
        let (actor, owner_applied) = match (offer.restored_position, offer.restored_admission) {
            (None, None) => (actor, Some(owner.is_some())),
            (Some(_), None) => (actor, None),
            // A backup can predate intervening local saves of the same
            // executable. The signed transition pins the artifact pair.
            (Some(_), Some(record)) => (record.actor, Some(record.owner_applied)),
            _ => return Err(INVALID),
        };
        let mut batch = None;
        let result = self.settle(call, |tx, admin| {
            if let (Some(mut rows), Some(bytes)) = (maps.take(), offer.replacement) {
                rows.insert(
                    lineage.0,
                    projection::row(lineage.0, tx.positions.batch, Value::Bytes(bytes)),
                );
                projection::publish(tx.writer, MAPS, rows)?;
            }
            let digest = advance(tx, revision)?;
            if links.contains_key(&digest)
                || offer
                    .restored_admission
                    .is_some_and(|record| record.record != digest)
            {
                return Err(Failure::Store(INVALID));
            }
            tx.install_release(
                offer.plan,
                commonfabric_core_store::space::follow::ReleaseInstall {
                    number: offer.number,
                    prior,
                    digest,
                    restored_position: offer.restored_position,
                    migration: offer.migration.as_ref(),
                    evidence: offer.evidence,
                },
            )?;
            if let Some(previous) = offer.previous
                && previous.hash() != hash
                && tx.writer.registered_pattern(lineage)?
            {
                crate::pattern_refs::upgrade(tx.writer, previous, offer.plan)?;
            }
            let mut link =
                projection::row(digest, tx.positions.batch, Value::Bytes(hash.0.to_vec()));
            link.fields.insert(2, Value::Bytes(prior.to_vec()));
            link.fields.insert(
                3,
                Value::Bytes(
                    offer
                        .restored_position
                        .unwrap_or(tx.positions.space_position)
                        .to_le_bytes()
                        .to_vec(),
                ),
            );
            if let Some(applied) = owner_applied {
                link.fields.insert(4, Value::Bool(applied));
            }
            admin.retain_configured(tx.writer, lineage)?;
            links.insert(digest, link);
            projection::publish(tx.writer, RELEASE_LINKS, links)?;
            row.position = tx.positions.batch;
            rows.insert(hash.0, row);
            projection::publish(tx.writer, GENERATIONS, rows)?;
            if let Some(id) = anchor {
                tx.writer.install_root_candidate(Instance {
                    id,
                    lineage,
                    plan: hash,
                    owner: None,
                })?;
            }
            // The event retains the rehearsal signer and retry identity.
            // The installation names the owner who authorized the merge.
            tx.writer.record_admin(
                tx.positions.batch,
                actor,
                AdminChange::Install {
                    lineage: lineage.0,
                    plan: hash.0,
                    bundle,
                    writer_changes: None,
                },
            )?;
            batch = Some(tx.positions.batch);
            Ok(if owner.is_none() {
                Value::Bytes(offer.input)
            } else {
                Value::Unit
            })
        })?;
        if let Some(batch) = batch
            && matches!(result.disposition, Disposition::Committed { .. })
        {
            self.releases.take();
            self.admin
                .applied_release(actor, lineage, hash, bundle, batch)?;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: PrincipalId = PrincipalId([1; 32]);

    fn space() -> SpaceInstance {
        let genesis = crate::space_instance::Genesis {
            space_id: [2; 32],
            first_owner: OWNER,
            root_lineage: None,
            created_at_ms: 1,
        };
        SpaceInstance::create(Store::open_in_memory().unwrap(), genesis, false).unwrap()
    }

    #[test]
    fn a_plan_has_the_lock_of_the_last_release_that_brought_it() {
        let mut space = space();
        let lineage = LineageId([3; 32]);
        let [card, first, second, third] = [4, 5, 6, 7].map(|n| PlanHash([n; 32]));
        let mut release = |batch: u64, plan: PlanHash, imports: &[PlanHash]| {
            let mut rows = projection::load(&space.store, GENERATIONS).unwrap();
            let mut row = projection::row(plan.0, batch, Value::Bytes(vec![]));
            row.fields.insert(2, Value::Bytes(vec![batch as u8]));
            let bytes = imports.iter().flat_map(|hash| hash.0).collect();
            row.fields.insert(3, Value::Bytes(bytes));
            rows.insert(plan.0, row);
            for hash in imports {
                rows.entry(hash.0)
                    .or_insert_with(|| projection::row(hash.0, 0, Value::Bytes(vec![])));
            }
            let publish = |w: &binding::Writer<'_>| projection::publish(w, GENERATIONS, rows);
            space.store.write(publish).unwrap();
            space.releases.take();
            space
                .admin
                .applied_release(OWNER, lineage, plan, None, batch)
                .unwrap();
            [card, first, second, third].map(|plan| space.instance_lock(lineage, plan).unwrap())
        };
        // An unknown plan has the lock of the release that runs.
        let lock = |batch: u8| Some(Arc::from([batch]));
        let after = release(1, first, &[card]);
        assert_eq!(after, [1, 1, 1, 1].map(lock));
        let after = release(2, second, &[card]);
        assert_eq!(after, [2, 1, 2, 2].map(lock));
        // The third release no longer has the card.
        let after = release(3, third, &[]);
        assert_eq!(after, [2, 1, 2, 3].map(lock));
    }

    #[test]
    fn a_release_moves_no_instance_that_a_handler_created() {
        let mut space = space();
        let lineage = LineageId([3; 32]);
        let [card, app] = [4, 5].map(|n| Id::from_bytes([n; 32]));
        for instance_id in [card, app] {
            assert_eq!(space.anchor(lineage).unwrap(), None);
            let instance = Instance {
                id: instance_id,
                plan: PlanHash([6; 32]),
                owner: None,
                lineage,
            };
            let create = |w: &binding::Writer<'_>| {
                if instance_id == card {
                    w.create_linked(instance, &BTreeMap::new())
                } else {
                    w.create_instance(instance, &BTreeMap::new())
                }
            };
            space.store.write(create).unwrap();
            let view = crate::space_instance::InstanceView {
                instance_id,
                lineage,
                owning_row: None,
                created_by: OWNER,
                delegate: None,
                created_at_position: 1,
                is_root: false,
            };
            space.admin.instances.insert(instance_id, view);
        }
        assert_eq!(space.anchor(lineage).unwrap(), Some(app));
    }

    #[test]
    fn an_instance_on_an_earlier_release_keeps_the_lock_of_that_release() {
        let mut space = space();
        let lineage = LineageId([3; 32]);
        let [first, second, unknown] = [4, 5, 6].map(|n| PlanHash([n; 32]));
        for (batch, plan) in [(1, first), (2, second)] {
            let mut rows = projection::load(&space.store, GENERATIONS).unwrap();
            let mut row = projection::row(plan.0, batch, Value::Bytes(vec![]));
            row.fields.insert(2, Value::Bytes(vec![batch as u8]));
            row.fields.insert(3, Value::Bytes(vec![]));
            rows.insert(plan.0, row);
            space
                .store
                .write(|w| projection::publish(w, GENERATIONS, rows))
                .unwrap();
            // The follower declined the source, so there is no bundle.
            space
                .admin
                .applied_release(OWNER, lineage, plan, None, batch)
                .unwrap();
        }
        let lock = |plan| space.instance_lock(lineage, plan).unwrap();
        assert_eq!(lock(first), Some(Arc::from([1])));
        assert_eq!(lock(second), Some(Arc::from([2])));
        // The space holds no lock for this plan.
        assert_eq!(lock(unknown), Some(Arc::from([2])));
    }

    /// The hash of a plan leaves out the names of the fields of a list, so a
    /// release that renames one can carry the plan that already runs.
    /// This reads the names. The test writes the record of each release itself.
    #[test]
    fn a_plan_that_comes_again_has_the_names_of_the_later_release() {
        let mut space = space();
        let lineage = LineageId([3; 32]);
        let [page, card, next] = [4, 5, 6].map(|n| PlanHash([n; 32]));
        for (batch, plan) in [(1, page), (2, page), (3, next)] {
            let mut row = projection::row(plan.0, batch, Value::Bytes(vec![]));
            row.fields.insert(2, Value::Bytes(vec![batch as u8]));
            let imports = if plan == page {
                card.0.to_vec()
            } else {
                vec![]
            };
            row.fields.insert(3, Value::Bytes(imports));
            let mut rows = projection::load(&space.store, GENERATIONS).unwrap();
            rows.insert(plan.0, row);
            space
                .store
                .write(|w| projection::publish(w, GENERATIONS, rows))
                .unwrap();
            space.releases.take();
            space
                .admin
                .applied_release(OWNER, lineage, plan, None, batch)
                .unwrap();
            // The third release brings neither plan, so both keep their names.
            let names = Some(Arc::from([batch.min(2) as u8]));
            for plan in [page, card] {
                assert_eq!(space.instance_lock(lineage, plan).unwrap(), names);
            }
        }
    }

    /// The record of a release holds its whole program, so a page that opens must
    /// not read it again. The test writes the record of each release itself.
    #[test]
    fn a_space_reads_the_record_of_a_running_release_once() {
        let mut space = space();
        let lineage = LineageId([3; 32]);
        let [first, second] = [4, 5].map(|n| PlanHash([n; 32]));
        let mut before: Option<Arc<[u8]>> = None;
        // The third release brings the plan of the second one again.
        for (batch, plan) in [(1, first), (2, second), (3, second)] {
            let mut row = projection::row(plan.0, batch, Value::Bytes(vec![]));
            row.fields.insert(2, Value::Bytes(vec![batch as u8]));
            row.fields.insert(3, Value::Bytes(vec![]));
            let mut rows = projection::load(&space.store, GENERATIONS).unwrap();
            rows.insert(plan.0, row);
            space
                .store
                .write(|w| projection::publish(w, GENERATIONS, rows))
                .unwrap();
            space
                .admin
                .applied_release(OWNER, lineage, plan, None, batch)
                .unwrap();
            let lock = space.lineage_lock(lineage).unwrap().unwrap();
            assert_eq!(*lock, [batch as u8]);
            assert_ne!(before, Some(lock.clone()));
            for again in [
                space.lineage_lock(lineage),
                space.instance_lock(lineage, plan),
                space.release_lock(lineage, plan),
            ] {
                assert!(Arc::ptr_eq(&lock, &again.unwrap().unwrap()));
            }
            before = Some(lock);
        }
        // The version before is read from the store.
        let earlier = space.release_lock(lineage, first).unwrap();
        assert_eq!(earlier.as_deref(), Some(&[1][..]));
    }

    #[test]
    fn only_an_import_that_the_space_lacks_is_written() {
        let mut store = space().store;
        let import = |bytes: &[u8]| (PlanHash(content_hash(bytes)), bytes.to_vec());
        let (first, second) = (import(b"first"), import(b"second"));
        retain_imports(&mut store, vec![first.clone()]).unwrap();
        let kept = projection::load(&store, GENERATIONS).unwrap();

        let unchanged = store.unchanged();
        retain_imports(&mut store, vec![first.clone()]).unwrap();
        assert!(unchanged(&store));

        retain_imports(&mut store, vec![first.clone(), second.clone()]).unwrap();
        let rows = projection::load(&store, GENERATIONS).unwrap();
        assert!(
            rows.keys().eq([first.0.0, second.0.0]
                .iter()
                .collect::<std::collections::BTreeSet<_>>())
        );
        assert!(rows[&first.0.0] == kept[&first.0.0]);
        let mismatched = vec![(first.0, second.1)];
        assert!(retain_imports(&mut store, mismatched).is_err());
    }

    #[test]
    fn a_release_names_a_compiler_only_for_the_bundle_it_was_compiled_from() {
        let mut space = space();
        let (lineage, plan) = (LineageId([3; 32]), PlanHash([4; 32]));
        let source = |text: &str| SourceBundle {
            entry: "main.ts".into(),
            modules: [("main.ts".into(), text.into())].into(),
            lock: Some(b"lock".to_vec()),
            debug_hash: None,
        };
        let install = |space: &mut SpaceInstance, batch, source: Option<SourceBundle>| {
            let mut row = projection::row(plan.0, batch, Value::Bytes(vec![]));
            let bundle = source.as_ref().map(|source| source.hash().unwrap().0);
            if let Some(source) = source {
                row.fields.insert(4, Value::Bytes(source.encode().unwrap()));
            }
            space
                .store
                .write(|w| projection::publish(w, GENERATIONS, [(plan.0, row)].into()))
                .unwrap();
            space
                .admin
                .applied_release(OWNER, lineage, plan, bundle, batch)
                .unwrap();
            space.running(lineage).unwrap()
        };
        let version = |space: &SpaceInstance| {
            let source = space.installed_source(plan).unwrap().unwrap();
            source.compiler_version
        };

        let release = install(&mut space, 1, None);
        assert!(!space.uncompared_release(&release).unwrap());
        assert_eq!(space.running_with_source().count(), 0);

        let release = install(&mut space, 2, Some(source("first")));
        assert!(space.running_with_source().eq([release]));
        assert!(space.uncompared_release(&release).unwrap());
        assert_eq!(version(&space), "release");
        let first = release.bundle_id.unwrap();
        space.record_compiler(plan, first, "7").unwrap();
        assert!(!space.uncompared_release(&release).unwrap());
        assert_eq!(version(&space), "7");

        // Another source can come with the same plan. Nobody has compiled it.
        let release = install(&mut space, 3, Some(source("second")));
        assert!(space.uncompared_release(&release).unwrap());
        assert_eq!(version(&space), "release");
        space.record_compiler(plan, first, "7").unwrap();
        assert_eq!(version(&space), "release");

        let release = install(&mut space, 4, Some(source("first")));
        assert!(!space.uncompared_release(&release).unwrap());
        assert_eq!(version(&space), "7");
    }
}
