//! Native administration of the reserved space instance (LIFE-63 through LIFE-72).
//! The space writer serializes the condition, the installing batch and publication
//! of its receipt. A pending journal entry is resolved from that batch on reopen.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap, HashSet};

use commonfabric_core_ir::{
    bundle::{SourceBundle, content_hash},
    identity::Id,
    plan::{
        ExecutablePlan, InputDef, InputId, InputKind, LineageId, PlanHash, RefKind, SiteId,
        TypeDef, decode_executable, encode_executable, executable_hash,
    },
};
use commonfabric_core_kernel::{Clearance, trusted::SessionCrypto};
use commonfabric_core_store::{
    binding::{
        self, Error, Row, SourceFiles, SourceInstall, SourcePlan, Store, StoredSourceBundle, Writer,
    },
    events::{
        Admission, AdmissionConfig, AdmittedEvent, EventTarget, IngressReservations, ReadAdmission,
    },
    history::{self, Branch, BranchEvent, MergeReport, RecoveryReport, UndoReport},
    instances::{Binding, Instance, Labeled, Source, mint_instance},
    log::{self, EventOutcome, LoggedArgument, RefusalReason},
    schema::{
        RelationKey, Value,
        key::Kind,
        outcome::{Disposition, ReasonClass},
        packed::Layout,
    },
    sequencer::{
        BatchLimits, BatchOptions, EventOverlay, OverlayView, QueuedEvent, RowId, Sequencer,
    },
};
use commonfabric_core_verify::{
    upgrade::{
        ConsumerContract, LockSnapshot, LockUpgradeInput, RowWork, SchemaChange, UpgradeCheckInput,
        UpgradeRejection, verify_upgrade,
    },
    verify_plan,
};

use super::{
    PrincipalId, Record, ReviewEvidence, Role, Session, SpaceInstance, SpaceVerbId, VerifiedReview,
    journal::{byte, read_proof, take, write_proof},
};
use crate::upgrade::{Succession, can_upgrade_plan};

type Hash = [u8; 32];
const INVALID: Error = Error::Format("Inconsistent space administration journal");
const REHEARSAL: &[u8] = b"CF/branch/save/1";

#[derive(Debug)]
pub enum AdminError {
    Refused(ReasonClass),
    Save(SaveRefusal),
    Store(Error),
    History(history::Error),
}

impl From<ReasonClass> for AdminError {
    fn from(reason: ReasonClass) -> Self {
        Self::Refused(reason)
    }
}

impl From<Error> for AdminError {
    fn from(error: Error) -> Self {
        Self::Store(error)
    }
}

impl From<history::Error> for AdminError {
    fn from(error: history::Error) -> Self {
        Self::History(error)
    }
}

type Result<T> = std::result::Result<T, AdminError>;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SaveCondition {
    #[default]
    None,
    Absent,
    Revision(u64),
}

#[derive(Clone, Copy, Debug)]
pub struct SaveRequest<'a> {
    pub client_event_id: &'a [u8],
    pub expected_plan_hash: Option<PlanHash>,
    pub condition: SaveCondition,
    pub check: bool,
    pub branch: Option<u64>,
    pub now_ms: i64,
}

/// Verified compiler output in dependency order, with the root last.
/// The host decodes the previous lock from the named bundle. A stale
/// snapshot cannot stand in for the current lock at the writer.
pub struct CompiledSave<'a> {
    pub plans: &'a [SourcePlan<'a>],
    pub files: &'a SourceFiles,
    pub compiler_version: &'a str,
    pub lock: &'a LockSnapshot<'a>,
    pub previous_lock: Option<(Option<Hash>, &'a LockSnapshot<'a>)>,
    pub consumers: &'a [ConsumerContract<'a>],
    pub diagnostics: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SaveRefusal {
    Compile,
    Claim { actual: PlanHash },
    Condition { present_revision: Option<u64> },
    Upgrade(UpgradeRejection),
    Downgrade,
    MigrationRequired,
}

impl SaveRefusal {
    pub fn class(self) -> ReasonClass {
        match self {
            Self::Condition { .. } | Self::Downgrade => ReasonClass::Guard,
            _ => ReasonClass::Invalid,
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct SaveCheck {
    pub diagnostics: Vec<String>,
    pub changes: Vec<SchemaChange>,
    pub refusal: Option<SaveRefusal>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Saved {
    pub lineage: LineageId,
    pub plan_hash: PlanHash,
    pub revision: u64,
    pub bundle_id: Option<Hash>,
    /// Main batch, or the one-based position in the branch log.
    pub position: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub enum SaveResult {
    Saved(Saved),
    Checked(SaveCheck),
    Rehearsed(Saved, Vec<SchemaChange>),
}

#[derive(Debug, Eq, PartialEq)]
pub struct LineageView {
    pub lineage: LineageId,
    pub plan_hash: PlanHash,
    pub revision: u64,
    pub has_bundle: bool,
    pub bundle_id: Option<Hash>,
    pub succession: Vec<Succession>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InstanceView {
    pub instance_id: Id,
    pub lineage: LineageId,
    pub owning_row: Option<Id>,
    pub created_by: PrincipalId,
    pub created_at_position: u64,
    pub is_root: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryView {
    pub position: u64,
    pub time_ms: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BranchView {
    pub branch_id: u64,
    pub base_batch: u64,
    pub created_by: PrincipalId,
    pub event_count: usize,
    pub recorded_effects_count: usize,
}

#[derive(Default)]
pub(super) struct Administration {
    bound: u64,
    pending: Option<Pending>,
    versions: BTreeMap<LineageId, Vec<(u64, Option<Saved>)>>,
    receipts: HashMap<(PrincipalId, Hash), std::result::Result<Saved, SaveRefusal>>,
    creations: HashMap<(PrincipalId, Hash), (InstanceView, u64)>,
    instances: BTreeMap<Id, InstanceView>,
    binders: BTreeMap<(Id, InputId), Vec<(u64, PrincipalId)>>,
    removed: HashSet<Id>,
    root_made: bool,
    branches: BTreeMap<u64, PrincipalId>,
    replaying: Option<ReplayStep>,
    progress: BTreeMap<u64, Vec<(u64, EventOutcome)>>,
    // The directory publishes its pending receipt before admitting another
    // merge, so only the latest completion needs an in-memory projection.
    last_merge: Option<CompletedMerge>,
}

#[derive(Clone, Copy)]
pub(super) struct ReplayStep {
    branch: u64,
    ingress: u64,
    batch: u64,
}

struct CompletedMerge {
    actor: PrincipalId,
    key: Hash,
    position: u64,
    outcomes: Vec<(u64, EventOutcome)>,
}

#[derive(Clone, Copy)]
pub(super) enum Change {
    Install(LineageId, PlanHash, Option<Hash>, Option<Hash>),
    Guard(LineageId, Hash),
    Create(Id, LineageId, bool, Option<(Hash, u64)>),
    Bind(Id, InputId),
    Remove(Id),
    Forget(LineageId),
    Recover(VerifiedReview),
}

#[derive(Clone, Copy)]
pub(super) struct Pending {
    actor: PrincipalId,
    batch: u64,
    ingress: u64,
    change: Change,
}

pub(super) enum Entry {
    Bound(u64),
    Prepare(Pending),
    Finish(bool),
    Fork(u64, PrincipalId, u64),
    Discard(u64),
    Replay(ReplayStep),
    Verdict(Vec<u8>),
    Merged(u64, PrincipalId, Hash, u64),
}

impl Entry {
    pub(super) fn encode(&self, data: &mut Vec<u8>) {
        match *self {
            Self::Bound(n) => {
                data.push(0);
                data.extend(n.to_le_bytes());
            }
            Self::Finish(applied) => data.push(1 + u8::from(applied)),
            Self::Fork(id, actor, generation) => {
                data.push(3);
                data.extend(id.to_le_bytes());
                data.extend(actor.0);
                data.extend(generation.to_le_bytes());
            }
            Self::Discard(id) => {
                data.push(4);
                data.extend(id.to_le_bytes());
            }
            Self::Replay(step) => {
                data.push(6);
                data.extend(step.branch.to_le_bytes());
                data.extend(step.ingress.to_le_bytes());
                data.extend(step.batch.to_le_bytes());
            }
            Self::Verdict(ref bytes) => {
                data.push(7);
                data.extend(bytes);
            }
            Self::Merged(id, actor, key, position) => {
                data.push(8);
                data.extend(id.to_le_bytes());
                data.extend(actor.0);
                data.extend(key);
                data.extend(position.to_le_bytes());
            }
            Self::Prepare(p) => {
                data.push(5);
                data.extend(p.actor.0);
                data.extend(p.batch.to_le_bytes());
                data.extend(p.ingress.to_le_bytes());
                match p.change {
                    Change::Install(lineage, plan, bundle, event) => {
                        data.push(0);
                        data.extend(lineage.0);
                        data.extend(plan.0);
                        for value in [bundle, event] {
                            data.push(u8::from(value.is_some()));
                            if let Some(bytes) = value {
                                data.extend(bytes);
                            }
                        }
                    }
                    Change::Guard(lineage, event) => {
                        data.push(1);
                        data.extend(lineage.0);
                        data.extend(event);
                    }
                    Change::Create(id, lineage, root, operation) => {
                        // Tag 2 remains the format for unkeyed and adopted instances.
                        data.push(if operation.is_some() { 7 } else { 2 });
                        data.extend(id.as_bytes());
                        data.extend(lineage.0);
                        data.push(root.into());
                        if let Some((key, position)) = operation {
                            data.extend(key);
                            data.extend(position.to_le_bytes());
                        }
                    }
                    Change::Bind(id, input) => {
                        data.push(3);
                        data.extend(id.as_bytes());
                        data.extend(input.0.to_le_bytes());
                    }
                    Change::Remove(id) => {
                        data.push(4);
                        data.extend(id.as_bytes());
                    }
                    Change::Forget(lineage) => {
                        data.push(5);
                        data.extend(lineage.0);
                    }
                    Change::Recover(proof) => {
                        data.push(6);
                        write_proof(data, Some(proof));
                    }
                }
            }
        }
    }

    pub(super) fn decode(data: &mut &[u8]) -> binding::Result<Self> {
        fn number(data: &mut &[u8]) -> binding::Result<u64> {
            Ok(u64::from_le_bytes(take(data)?))
        }
        fn optional(data: &mut &[u8]) -> binding::Result<Option<Hash>> {
            match byte(data)? {
                0 => Ok(None),
                1 => Ok(Some(take(data)?)),
                _ => Err(INVALID),
            }
        }
        Ok(match byte(data)? {
            0 => Self::Bound(number(data)?),
            1 => Self::Finish(false),
            2 => Self::Finish(true),
            3 => Self::Fork(number(data)?, PrincipalId(take(data)?), number(data)?),
            4 => Self::Discard(number(data)?),
            6 => Self::Replay(ReplayStep {
                branch: number(data)?,
                ingress: number(data)?,
                batch: number(data)?,
            }),
            7 => Self::Verdict(std::mem::take(data).to_vec()),
            8 => Self::Merged(
                number(data)?,
                PrincipalId(take(data)?),
                take(data)?,
                number(data)?,
            ),
            5 => Self::Prepare(Pending {
                actor: PrincipalId(take(data)?),
                batch: number(data)?,
                ingress: number(data)?,
                change: match byte(data)? {
                    0 => Change::Install(
                        LineageId(take(data)?),
                        PlanHash(take(data)?),
                        optional(data)?,
                        optional(data)?,
                    ),
                    1 => Change::Guard(LineageId(take(data)?), take(data)?),
                    tag @ (2 | 7) => Change::Create(
                        Id::from_bytes(take(data)?),
                        LineageId(take(data)?),
                        match byte(data)? {
                            0 => false,
                            1 => true,
                            _ => return Err(INVALID),
                        },
                        if tag == 7 {
                            Some((take(data)?, number(data)?))
                        } else {
                            None
                        },
                    ),
                    3 => Change::Bind(
                        Id::from_bytes(take(data)?),
                        InputId(u32::from_le_bytes(take(data)?)),
                    ),
                    4 => Change::Remove(Id::from_bytes(take(data)?)),
                    5 => Change::Forget(LineageId(take(data)?)),
                    6 => Change::Recover(read_proof(data)?.ok_or(INVALID)?),
                    _ => return Err(INVALID),
                },
            }),
            _ => return Err(INVALID),
        })
    }
}

impl Administration {
    fn current(&self, lineage: LineageId) -> Option<Saved> {
        self.versions.get(&lineage)?.last()?.1
    }

    fn next_revision(&self, lineage: LineageId) -> binding::Result<u64> {
        self.versions
            .get(&lineage)
            .and_then(|versions| versions.iter().rev().find_map(|v| v.1))
            .map_or(0, |s| s.revision)
            .checked_add(1)
            .ok_or(INVALID)
    }

    fn apply(&mut self, p: Pending) -> binding::Result<()> {
        let actor = p.actor;
        match p.change {
            Change::Install(lineage, plan_hash, bundle_id, event) => {
                let saved = Saved {
                    lineage,
                    plan_hash,
                    bundle_id,
                    revision: self.next_revision(lineage)?,
                    position: p.batch,
                };
                self.versions
                    .entry(lineage)
                    .or_default()
                    .push((p.batch, Some(saved)));
                if let Some(key) = event {
                    self.receipts.insert((actor, key), Ok(saved));
                }
            }
            Change::Guard(lineage, event) => {
                let present_revision = self.current(lineage).map(|s| s.revision);
                self.receipts.insert(
                    (actor, event),
                    Err(SaveRefusal::Condition { present_revision }),
                );
            }
            Change::Create(instance_id, lineage, is_root, operation) => {
                if is_root && self.root_made {
                    return Err(INVALID);
                }
                self.root_made |= is_root;
                self.instances.insert(
                    instance_id,
                    InstanceView {
                        instance_id,
                        lineage,
                        owning_row: None,
                        created_by: actor,
                        created_at_position: p.batch,
                        is_root,
                    },
                );
                if let Some((key, position)) = operation {
                    self.creations
                        .insert((actor, key), (self.instances[&instance_id], position));
                }
            }
            Change::Bind(id, input) => {
                self.binders
                    .entry((id, input))
                    .or_default()
                    .push((p.batch, actor));
            }
            Change::Remove(id) => {
                self.instances.remove(&id).ok_or(INVALID)?;
                self.removed.insert(id);
                self.binders.retain(|(key, _), _| *key != id);
            }
            Change::Forget(lineage) => self
                .versions
                .entry(lineage)
                .or_default()
                .push((p.batch, None)),
            Change::Recover(_) => {}
        }
        Ok(())
    }
}

impl SpaceInstance {
    pub(super) fn index_admin(&mut self, entry: Entry) -> binding::Result<()> {
        match entry {
            Entry::Bound(bound) => self.admin.bound = bound,
            Entry::Prepare(p) => {
                if self.admin.pending.replace(p).is_some() {
                    return Err(INVALID);
                }
            }
            Entry::Finish(applied) => {
                let p = self.admin.pending.take().ok_or(INVALID)?;
                if applied {
                    if let Change::Recover(proof) = p.change {
                        self.consume(proof.nonce)?;
                    }
                    self.admin.apply(p)?;
                }
            }
            Entry::Fork(id, actor, generation) => {
                if generation == self.metadata.generation {
                    self.admin.branches.insert(id, actor);
                }
            }
            Entry::Replay(step) => {
                if self.admin.replaying.replace(step).is_some() {
                    return Err(INVALID);
                }
            }
            Entry::Verdict(bytes) => {
                let step = self.admin.replaying.take().ok_or(INVALID)?;
                if !bytes.is_empty() && self.admin.branches.contains_key(&step.branch) {
                    let outcome = EventOutcome::decode(&bytes)?;
                    self.admin
                        .progress
                        .entry(step.branch)
                        .or_default()
                        .push((step.ingress, outcome));
                }
            }
            Entry::Merged(id, actor, key, position) => {
                if self.admin.branches.remove(&id).is_some() {
                    self.admin.last_merge = Some(CompletedMerge {
                        actor,
                        key,
                        position,
                        outcomes: self.admin.progress.remove(&id).unwrap_or_default(),
                    });
                }
            }
            Entry::Discard(id) => {
                self.admin.branches.remove(&id);
                self.admin.progress.remove(&id);
            }
        }
        Ok(())
    }

    pub(super) fn open_admin(&mut self) -> binding::Result<()> {
        if self.deleted() {
            return Ok(());
        }
        if let Some(p) = self.admin.pending {
            let committed = p.batch == 0
                || self.store.reader()?.read(|s| {
                    if s.image_positions()?.batch < p.batch {
                        return Ok(false);
                    }
                    let batch =
                        log::read_batch(s, self.metadata.generation, p.batch)?.ok_or(INVALID)?;
                    Ok(batch.events.iter().any(|e| {
                        e.ingress == p.ingress
                            && e.principal == p.actor.0
                            && (e.outcome.applied() || matches!(p.change, Change::Guard(..)))
                    }))
                })?;
            self.commit(Record::Admin(Entry::Finish(committed)))?;
        }
        // The exclusive writer admits at most one batch per replay step.
        // Resolve the gap between that batch and its verdict before another
        // writer can use the same position. A missing batch leaves the input
        // available for re-admission with a live session.
        if let Some(step) = self.admin.replaying {
            let outcome = self.store.reader()?.read(|s| {
                let head = s.image_positions()?;
                if !self.admin.branches.contains_key(&step.branch) || head.batch < step.batch {
                    return Ok(None);
                }
                if head.batch != step.batch {
                    return Err(INVALID);
                }
                let batch = log::read_batch(s, head.generation, step.batch)?.ok_or(INVALID)?;
                let [event] = batch.events.as_slice() else {
                    return Err(INVALID);
                };
                Ok(Some(MergeVerdict::from(&event.outcome)))
            })?;
            self.record_verdict(outcome)?;
        }
        self.store.prepare_instances()?;
        // Adopt a store populated before its first administration turn.
        let mut held = BTreeMap::new();
        for plan in self.store.retained_plans()? {
            let lineage = plan.header.lineage;
            if !self.admin.versions.contains_key(&lineage) {
                let hash = executable_hash(&plan)?;
                if self.store.source_bundle(hash)?.is_none() {
                    held.entry(lineage).or_insert(vec![(hash, None)]);
                } else {
                    let history = self.store.succession_history(lineage)?;
                    if !history.is_empty() {
                        held.insert(
                            lineage,
                            history.into_iter().map(|(h, b)| (h, Some(b))).collect(),
                        );
                    }
                }
            }
        }
        for (lineage, versions) in held {
            for (hash, bundle) in versions {
                let p = Pending {
                    actor: self.changes[0].by,
                    ingress: 0,
                    batch: 0,
                    change: Change::Install(lineage, hash, bundle, None),
                };
                self.commit(Record::Admin(Entry::Prepare(p)))?;
                self.commit(Record::Admin(Entry::Finish(true)))?;
            }
        }
        // Configured applications and an existing designation are genesis
        // instances. An explicit removal takes precedence on every reopen.
        let founder = self.store.root_founder()?.unwrap_or(self.changes[0].by);
        let configured = self
            .admin
            .versions
            .keys()
            .map(|&lineage| self.store.configured_instance(lineage))
            .collect::<binding::Result<Vec<_>>>()?;
        let (root, mut instances) = self.store.reader()?.read(|s| {
            let mut instances = Vec::new();
            for &id in &configured {
                if let Some(instance) = s.instance(id)? {
                    instances.push(instance);
                }
            }
            Ok((s.root_instance()?, instances))
        })?;
        if let Some(root) = root {
            instances.push(root);
        }
        for instance in instances {
            if self.admin.instances.contains_key(&instance.id)
                || self.admin.removed.contains(&instance.id)
            {
                continue;
            }
            let p = Pending {
                actor: founder,
                ingress: 0,
                batch: 0,
                change: Change::Create(instance.id, instance.lineage, Some(instance) == root, None),
            };
            self.commit(Record::Admin(Entry::Prepare(p)))?;
            self.commit(Record::Admin(Entry::Finish(true)))?;
        }
        Ok(())
    }

    /// The host applies this live directory check before resolving a
    /// top-level instance through a retained physical record.
    pub fn live_instance(&self, id: Id) -> bool {
        !self.fenced && !self.deleted() && self.admin.instances.contains_key(&id)
    }

    fn admission(&mut self, actor: PrincipalId) -> binding::Result<AdmittedEvent> {
        self.admit_admin(actor, None, 0)
    }

    fn admit_admin(
        &mut self,
        actor: PrincipalId,
        event: Option<&[u8]>,
        time: i64,
    ) -> binding::Result<AdmittedEvent> {
        let config = AdmissionConfig {
            block_size: 1.try_into().unwrap(),
            ..Default::default()
        };
        let mut bound = self.admin.bound;
        self.fenced = true;
        let block = {
            let mut reservations =
                IngressReservations::open(&mut self.store, config.block_size, bound, |n| {
                    self.journal.append(&Record::Admin(Entry::Bound(n)))?;
                    bound = n;
                    Ok(())
                })?;
            reservations.take_block(&mut self.store)?
        };
        self.admin.bound = bound;
        self.fenced = false;
        let target = EventTarget {
            instance: content_hash(super::SPACE_INSTANCE.as_bytes()),
            handler: if event.is_some() {
                SpaceVerbId::Instantiate as u32
            } else {
                0
            },
            owning_row: None,
        };
        let mut queue = ReadAdmission::open(&self.store, config, block)?;
        match queue.admit(actor, target, event.map(<[u8]>::to_vec), time, time)? {
            Some(Admission::New(event)) => Ok(event),
            _ => Err(INVALID),
        }
    }

    fn next_batch(&self) -> binding::Result<u64> {
        self.store
            .reader()?
            .read(|s| s.image_positions()?.batch.checked_add(1).ok_or(INVALID))
    }

    // Only the writer can advance the batch between these two frames.
    // A failed sync leaves the writer fenced until reopen resolves it.
    fn transact<T>(
        &mut self,
        pending: Pending,
        run: impl FnOnce(&mut Store) -> Result<T>,
    ) -> Result<T> {
        self.commit(Record::Admin(Entry::Prepare(pending)))?;
        self.fenced = true;
        let result = run(&mut self.store);
        if matches!(
            result,
            Err(AdminError::Store(Error::CommitOutcomeIndeterminate)
                | AdminError::History(history::Error::Store(Error::CommitOutcomeIndeterminate)))
        ) {
            return result;
        }
        self.fenced = false;
        self.commit(Record::Admin(Entry::Finish(result.is_ok())))?;
        result
    }

    fn write_admin(
        &mut self,
        actor: PrincipalId,
        now_ms: i64,
        change: Change,
        write: impl FnOnce(&Writer<'_>) -> binding::Result<()>,
    ) -> Result<()> {
        let admission = self.admission(actor)?;
        self.write_admitted(admission, now_ms, change, vec![], write)
    }

    fn write_admitted(
        &mut self,
        admission: AdmittedEvent,
        now_ms: i64,
        change: Change,
        arguments: Vec<LoggedArgument>,
        write: impl FnOnce(&Writer<'_>) -> binding::Result<()>,
    ) -> Result<()> {
        let pending = Pending {
            actor: admission.principal(),
            batch: self.next_batch()?,
            ingress: admission.ingress(),
            change,
        };
        let mut input = Vec::new();
        Entry::Prepare(pending).encode(&mut input);
        self.transact(pending, |store| {
            let mut sequencer = Sequencer::open(store, BatchLimits::default())?;
            let now = now_ms.max(sequencer.coarse_time_ms());
            let mut event = admission.queue([0; 32], arguments, Some(input), now, [0; 32]);
            if event.retry_key.is_none() {
                event.target = b"CF/admin/1".to_vec();
            }
            let verdict = if matches!(change, Change::Guard(..)) {
                EventOutcome::Refused(RefusalReason::class(ReasonClass::Guard))
            } else if let Change::Create(id, _, _, Some(_)) = change {
                EventOutcome::Accepted(id.as_bytes().to_vec())
            } else {
                EventOutcome::Accepted(vec![])
            };
            let options = BatchOptions {
                coarse_time_ms: now,
                write_plane: Some(Box::new(move |writer, _| write(writer))),
                ..Default::default()
            };
            sequencer.submit(
                vec![event],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    Ok(EventOverlay::new(verdict.clone()))
                },
                options,
            )?;
            Ok(())
        })
    }

    pub fn lineages(&self, actor: PrincipalId) -> Result<Vec<LineageView>> {
        self.owner(actor)?;
        Ok(self
            .admin
            .versions
            .iter()
            .filter_map(|(&lineage, versions)| {
                let s = self.admin.current(lineage)?;
                let mut succession = Vec::new();
                let mut last: Option<Saved> = None;
                for &(_, version) in versions {
                    if let (Some(old), Some(new)) = (last, version) {
                        if old.plan_hash != new.plan_hash {
                            succession.push(Succession {
                                predecessor: old.plan_hash,
                                successor: new.plan_hash,
                                same_bundle: old.bundle_id.is_some()
                                    && old.bundle_id == new.bundle_id,
                            });
                        }
                    } else {
                        succession.clear();
                    }
                    last = version;
                }
                Some(LineageView {
                    lineage,
                    plan_hash: s.plan_hash,
                    revision: s.revision,
                    has_bundle: s.bundle_id.is_some(),
                    bundle_id: s.bundle_id,
                    succession,
                })
            })
            .collect())
    }

    /// RULING-PENDING(LIFE-72). The owner can read an uninstantiated lineage.
    pub fn can_read_lineage_source(&self, role: Role, lineage: LineageId) -> bool {
        !self.fenced
            && !self.deleted()
            && role.is_owner()
            && self
                .admin
                .current(lineage)
                .is_some_and(|s| s.bundle_id.is_some())
    }

    pub fn source(
        &self,
        actor: PrincipalId,
        lineage: LineageId,
    ) -> Result<(Saved, StoredSourceBundle)> {
        if !self.can_read_lineage_source(self.require_role(actor)?, lineage) {
            return Err(ReasonClass::NotFound.into());
        }
        let saved = self.admin.current(lineage).ok_or(INVALID)?;
        let source = self
            .store
            .source_bundle(saved.plan_hash)?
            .filter(|b| Some(b.bundle_hash) == saved.bundle_id)
            .ok_or(INVALID)?;
        Ok((saved, source))
    }

    pub fn instances(&self, actor: PrincipalId) -> Result<Vec<InstanceView>> {
        self.owner(actor)?;
        Ok(self.admin.instances.values().copied().collect())
    }

    pub fn history(&self, actor: PrincipalId) -> Result<Vec<HistoryView>> {
        self.owner(actor)?;
        Ok(self.store.reader()?.read(|s| {
            let head = s.image_positions()?;
            (log::history_floor(s)?.max(1)..=head.batch)
                .map(|position| {
                    let record = log::read_batch(s, head.generation, position)?.ok_or(INVALID)?;
                    Ok(HistoryView {
                        position,
                        time_ms: record.header.coarse_time_ms,
                    })
                })
                .collect()
        })?)
    }

    fn plan(&self, hash: PlanHash) -> binding::Result<ExecutablePlan> {
        let bytes = self
            .store
            .reader()?
            .read(|s| s.plan_bytes(hash))?
            .ok_or(INVALID)?;
        Ok(decode_executable(&bytes)?)
    }
}

impl SpaceInstance {
    /// Lets an asynchronous host answer a retry before scheduling compilation.
    /// The writer repeats the lookup when it receives the finished compile.
    pub fn saved_receipt(&self, actor: PrincipalId, event: &[u8]) -> Result<Option<Saved>> {
        self.owner(actor)?;
        self.admin
            .receipts
            .get(&(actor, content_hash(event)))
            .copied()
            .transpose()
            .map_err(AdminError::Save)
    }

    /// The compile hook runs once for a fresh request. A check never opens
    /// the sequencer, whose writer epoch would itself be a durable change.
    pub fn save<'a>(
        &mut self,
        session: Session,
        request: SaveRequest<'_>,
        compile: impl FnOnce() -> std::result::Result<CompiledSave<'a>, Vec<String>>,
    ) -> Result<SaveResult> {
        self.save_as(session.principal, request, compile)
    }

    /// Drains a queue turn under one exclusive borrow. The store requires
    /// one source installation per durable batch. Each following guard
    /// observes the preceding decision, including source-only edits.
    pub fn save_batch<'a, 'b, F>(
        &mut self,
        requests: impl IntoIterator<Item = (Session, SaveRequest<'b>, F)>,
    ) -> Vec<Result<SaveResult>>
    where
        F: FnOnce() -> std::result::Result<CompiledSave<'a>, Vec<String>>,
    {
        requests
            .into_iter()
            .map(|(actor, request, compile)| self.save(actor, request, compile))
            .collect()
    }

    fn save_as<'a>(
        &mut self,
        actor: PrincipalId,
        request: SaveRequest<'_>,
        compile: impl FnOnce() -> std::result::Result<CompiledSave<'a>, Vec<String>>,
    ) -> Result<SaveResult> {
        self.owner(actor)?;
        if !(16..=crate::client::MAX_IDENTIFIER_BYTES).contains(&request.client_event_id.len()) {
            return Err(ReasonClass::Invalid.into());
        }
        let key = content_hash(request.client_event_id);
        let branch = request
            .branch
            .map(|id| self.open_branch(actor, id))
            .transpose()?;
        if !request.check {
            if let Some(branch) = &branch {
                for (i, e) in branch.events().iter().enumerate() {
                    if e.target == REHEARSAL
                        && e.principal == actor.0
                        && e.arguments
                            .get(3)
                            .is_some_and(|arg| arg.value == request.client_event_id)
                    {
                        return Ok(SaveResult::Saved(rehearsal(e, i)?.0));
                    }
                }
            } else if let Some(saved) = self.saved_receipt(actor, request.client_event_id)? {
                return Ok(SaveResult::Saved(saved));
            }
        }
        let compiled = match compile() {
            Ok(c) => c,
            Err(diagnostics) => {
                return Ok(SaveResult::Checked(SaveCheck {
                    diagnostics,
                    changes: vec![],
                    refusal: Some(SaveRefusal::Compile),
                }));
            }
        };
        let (root, imports) = compiled.plans.split_last().ok_or(ReasonClass::Invalid)?;
        if compiled.compiler_version.is_empty()
            || compiled.plans.iter().any(|item| {
                item.export.is_empty() || !compiled.files.modules.contains_key(item.entry)
            })
            || imports.iter().any(|item| verify_plan(item.plan).is_err())
        {
            return Err(ReasonClass::Invalid.into());
        }
        let candidate = verify_plan(root.plan).map_err(|_| ReasonClass::Invalid)?;
        let lineage = candidate.header.lineage;
        let plan_hash = candidate.hash();
        if !can_upgrade_plan(
            self.store.members(),
            actor,
            self.space_id(),
            lineage,
            &candidate,
        ) {
            return Err(ReasonClass::Policy.into());
        }
        let source = compiled.files.record(compiled.compiler_version)?;
        let claim = request
            .expected_plan_hash
            .filter(|h| *h != plan_hash)
            .map(|_| SaveRefusal::Claim { actual: plan_hash });
        if !request.check
            && let Some(reason) = claim
        {
            return Err(AdminError::Save(reason));
        }

        let base = branch.as_ref().map_or(u64::MAX, Branch::base_batch);
        let mut previous = None;
        let mut downgrade = false;
        let mut revision = 0;
        if let Some(versions) = self.admin.versions.get(&lineage) {
            for &(_, version) in versions
                .iter()
                .take_while(|(position, _)| *position <= base)
            {
                previous = version;
                if let Some(v) = version {
                    revision = v.revision;
                    downgrade |= v.plan_hash == plan_hash;
                } else {
                    downgrade = false;
                }
            }
        }
        let mut private = None;
        if let Some(branch) = &branch {
            for (index, event) in branch
                .events()
                .iter()
                .enumerate()
                .filter(|(_, e)| e.target == REHEARSAL)
            {
                let (saved, plan) = rehearsal(event, index)?;
                if saved.lineage == lineage {
                    previous = Some(saved);
                    revision = saved.revision;
                    downgrade |= saved.plan_hash == plan_hash;
                    private = Some(plan);
                }
            }
        }
        let current = match (private, previous) {
            (Some(plan), _) => Some(plan),
            (_, Some(saved)) => Some(self.plan(saved.plan_hash)?),
            _ => None,
        };
        let prior = current
            .as_ref()
            .map(verify_plan)
            .transpose()
            .map_err(|_| INVALID)?;
        let verified = prior.as_ref().unwrap_or(&candidate);
        let prior_lock = match previous {
            None => Some(compiled.lock),
            Some(saved) => compiled
                .previous_lock
                .filter(|(bundle, _)| *bundle == saved.bundle_id)
                .map(|(_, lock)| lock),
        };
        let comparison = prior_lock
            .ok_or(UpgradeRejection::InvalidLock)
            .and_then(|lock| {
                let mut input = UpgradeCheckInput::new(
                    verified,
                    &candidate,
                    LockUpgradeInput {
                        current: lock,
                        candidate: compiled.lock,
                    },
                );
                input.consumers = compiled.consumers;
                verify_upgrade(&input)
            });
        let (changes, mut refusal) = match comparison {
            Ok(report) => (report.changes, None),
            Err(reason) => {
                // The comparator stops before emitting a missing-default
                // field. Include that declaration in the refused preview.
                use commonfabric_core_verify::upgrade::{Change as SchemaEdit, Target};
                let mut changes = vec![];
                if let UpgradeRejection::MissingDefault(target @ Target::Field(relation, field)) =
                    reason
                {
                    let slot = &candidate.relations[&relation].fields[&field];
                    changes.push(SchemaChange {
                        target,
                        change: SchemaEdit::AddedField {
                            default: slot.default,
                            floor: slot.floor,
                        },
                    });
                }
                (changes, Some(SaveRefusal::Upgrade(reason)))
            }
        };
        // A source installation can only apply changes that need no
        // per-row migration. Never bypass the migration engine's floors.
        if changes
            .iter()
            .any(|c| c.row_work() != RowWork::NoRowRewrite)
        {
            refusal = Some(SaveRefusal::MigrationRequired);
        }
        if downgrade && plan_hash != verified.hash() {
            refusal = Some(SaveRefusal::Downgrade);
        }
        let present_revision = previous.map(|s| s.revision);
        let matches = match request.condition {
            SaveCondition::None => true,
            SaveCondition::Absent => previous.is_none(),
            SaveCondition::Revision(expected) => present_revision == Some(expected),
        };
        if !matches {
            refusal = Some(SaveRefusal::Condition { present_revision });
        }
        if request.check {
            return Ok(SaveResult::Checked(SaveCheck {
                diagnostics: compiled.diagnostics,
                changes,
                refusal: claim.or(refusal),
            }));
        }
        if let Some(reason) = refusal {
            if !matches && branch.is_none() {
                self.write_admin(actor, request.now_ms, Change::Guard(lineage, key), |_| {
                    Ok(())
                })?;
            }
            return Err(AdminError::Save(reason));
        }
        let revision = revision.checked_add(1).ok_or(INVALID)?;
        let admission = self.admission(actor)?;
        if let Some(mut branch) = branch {
            let saved = Saved {
                lineage,
                plan_hash,
                revision,
                bundle_id: Some(source.bundle_hash),
                position: branch.events().len() as u64 + 1,
            };
            let bundle = SourceBundle {
                entry: compiled.files.entry.clone(),
                modules: compiled
                    .files
                    .modules
                    .iter()
                    .map(|(path, text)| {
                        Ok((
                            path.clone(),
                            String::from_utf8(text.clone()).map_err(|_| ReasonClass::Invalid)?,
                        ))
                    })
                    .collect::<Result<_>>()?,
                lock: Some(compiled.files.lock.clone()),
                debug_hash: None,
            };
            let condition = match request.condition {
                SaveCondition::None => vec![],
                SaveCondition::Absent => vec![0],
                SaveCondition::Revision(n) => n.to_le_bytes().to_vec(),
            };
            let args = [
                encode_executable(root.plan).map_err(Error::from)?,
                bundle.encode().map_err(Error::from)?,
                condition,
                request.client_event_id.to_vec(),
            ]
            .into_iter()
            .map(|value| LoggedArgument { value, label: 0 })
            .collect();
            let mut event = admission.queue(plan_hash.0, args, None, request.now_ms, [0; 32]);
            event.target = REHEARSAL.to_vec();
            branch.record(
                &mut self.store,
                event,
                EventOverlay::new(EventOutcome::Accepted(revision.to_le_bytes().to_vec())),
            )?;
            return Ok(SaveResult::Rehearsed(saved, changes));
        }
        let pending = Pending {
            actor,
            batch: self.next_batch()?,
            ingress: admission.ingress(),
            change: Change::Install(lineage, plan_hash, Some(source.bundle_hash), Some(key)),
        };
        self.transact(pending, |store| {
            let mut sequencer = Sequencer::open(store, BatchLimits::default())?;
            let time = request.now_ms.max(sequencer.coarse_time_ms());
            let install =
                SourceInstall::new(admission, time, compiled.plans, &source, compiled.files)?;
            sequencer.save_source(install, None)?;
            Ok(())
        })?;
        Ok(SaveResult::Saved(
            self.admin.current(lineage).ok_or(INVALID)?,
        ))
    }
}

fn rehearsal(event: &BranchEvent, index: usize) -> binding::Result<(Saved, ExecutablePlan)> {
    let [plan, bundle, _, _] = event.arguments.as_slice() else {
        return Err(INVALID);
    };
    let EventOutcome::Accepted(bytes) = &event.outcome else {
        return Err(INVALID);
    };
    let plan = decode_executable(&plan.value)?;
    let bundle = SourceBundle::decode(&bundle.value)?;
    let saved = Saved {
        lineage: plan.header.lineage,
        plan_hash: PlanHash(event.plan_hash),
        revision: u64::from_le_bytes(bytes.as_slice().try_into().map_err(|_| INVALID)?),
        bundle_id: Some(bundle.hash()?.0),
        position: index as u64 + 1,
    };
    Ok((saved, plan))
}

/// Bindings supplied by the executor have passed the source's type, label
/// and capability checks. This entry point verifies the destination slot.
fn compatible(plan: &ExecutablePlan, slot: &InputDef, binding: &Binding) -> bool {
    match (&slot.kind, &binding.source) {
        (InputKind::Value, Source::Value(value)) => {
            let mut ty = &plan.types[slot.ty.0 as usize];
            if let TypeDef::Optional { value } = ty {
                ty = &plan.types[value.0 as usize];
            }
            match (ty, &value.value) {
                (TypeDef::Unit, Value::Unit)
                | (TypeDef::Bool, Value::Bool(_))
                | (TypeDef::Number, Value::Number(_))
                | (TypeDef::Int | TypeDef::Time | TypeDef::Date, Value::Int(_))
                | (TypeDef::String | TypeDef::Principal, Value::Text(_))
                | (TypeDef::Opaque | TypeDef::Principal, Value::Opaque(_))
                | (TypeDef::Bytes, Value::Bytes(_))
                | (TypeDef::Record { .. }, Value::Record(_))
                | (TypeDef::Array { .. }, Value::Array(_))
                | (TypeDef::Union { .. }, Value::Union(..))
                | (TypeDef::Vector { .. }, Value::Vector(_)) => true,
                (TypeDef::Enum { cases }, Value::Enum(case)) => cases.contains_key(case),
                (TypeDef::Decimal { scale }, Value::Decimal { scale: actual, .. }) => {
                    scale == actual
                }
                _ => false,
            }
        }
        (InputKind::Reference { reads, writes }, Source::Reference(link)) => {
            (writes.is_empty() || link.writable)
                && reads
                    .iter()
                    .chain(writes)
                    .all(|f| binding.fields.contains_key(&f.0))
        }
        (InputKind::Query { .. }, Source::Query { .. }) => true,
        _ => false,
    }
}

// The first rebind after a branch base holds the value at that base.
// Keep its class alongside the packed record in the same retained batch.
fn prior_input() -> Layout {
    Layout::new(1, [(0, Kind::Compound)].into())
}

impl SpaceInstance {
    /// Creates a top-level instance with the caller as its recorded creator.
    pub fn instantiate(
        &mut self,
        session: Session,
        lineage: LineageId,
        bindings: &BTreeMap<InputId, Binding>,
        is_root: bool,
        now_ms: i64,
    ) -> Result<InstanceView> {
        self.instantiate_event(session, lineage, bindings, is_root, now_ms, None)
    }

    /// Returns the original creation even if a later turn removed the instance.
    pub fn creation_receipt(
        &self,
        actor: PrincipalId,
        event: &[u8],
    ) -> Option<(InstanceView, u64)> {
        self.admin
            .creations
            .get(&(actor, content_hash(event)))
            .copied()
    }

    /// Couples a directory event and its publication position to the minted ID.
    pub fn instantiate_event(
        &mut self,
        session: Session,
        lineage: LineageId,
        bindings: &BTreeMap<InputId, Binding>,
        is_root: bool,
        now_ms: i64,
        operation: Option<(&[u8], u64)>,
    ) -> Result<InstanceView> {
        let actor = session.principal;
        let role = self.require_role(actor)?;
        if !role.can_write() || is_root && !role.is_owner() {
            return Err(ReasonClass::Policy.into());
        }
        if let Some((event, _)) = operation
            && let Some((instance, _)) = self.creation_receipt(actor, event)
        {
            return Ok(instance);
        }
        if is_root
            && (self.metadata.root_lineage != Some(lineage)
                || self.admin.root_made
                || self.store.reader()?.read(|s| s.root_instance())?.is_some())
        {
            return Err(ReasonClass::Guard.into());
        }
        let saved = self.admin.current(lineage).ok_or(ReasonClass::NotFound)?;
        let plan = self.plan(saved.plan_hash)?;
        if bindings.keys().any(|key| !plan.inputs.contains_key(key))
            || plan.inputs.iter().any(|(id, slot)| match bindings.get(id) {
                Some(value) => !compatible(&plan, slot, value),
                // Compiled singleton state has a private writable handle.
                // The directory binds it to the instance's own column.
                None => {
                    slot.wish.is_none()
                        && slot.default.is_none()
                        && !(operation.is_some()
                            && matches!(
                                plan.types[slot.ty.0 as usize],
                                TypeDef::Reference {
                                    kind: RefKind::Writable { .. }
                                }
                            ))
                }
            })
        {
            return Err(ReasonClass::Invalid.into());
        }
        let admission = self.admit_admin(actor, operation.map(|(event, _)| event), now_ms)?;
        let id = mint_instance(
            &self.store.space_identity()?,
            admission.ingress(),
            SiteId(content_hash(b"CF/admin/instance")),
            0,
        );
        let instance = Instance {
            id,
            owner: None,
            lineage,
            plan: saved.plan_hash,
        };
        let founder = self.changes[0].by;
        self.write_admitted(
            admission,
            now_ms,
            Change::Create(
                id,
                lineage,
                is_root,
                operation.map(|(event, pos)| (content_hash(event), pos)),
            ),
            vec![],
            |writer| {
                writer.create_instance(instance, bindings)?;
                if is_root {
                    writer.initialize_root(Some(founder))?;
                    writer.set_root(Some(id))?;
                }
                Ok(())
            },
        )?;
        Ok(self.admin.instances[&id])
    }

    fn editable(&self, actor: PrincipalId, id: Id) -> Result<InstanceView> {
        let role = self.require_role(actor)?;
        let instance = *self.admin.instances.get(&id).ok_or(ReasonClass::NotFound)?;
        if !role.is_owner() && (instance.created_by != actor || !role.can_write()) {
            return Err(ReasonClass::Policy.into());
        }
        Ok(instance)
    }

    /// Input names are resolved by the host to permanent input identifiers.
    pub fn bind(
        &mut self,
        session: Session,
        id: Id,
        input: InputId,
        binding: &Binding,
        now_ms: i64,
    ) -> Result<()> {
        let actor = session.principal;
        let instance = self.editable(actor, id)?;
        let plan = self.plan(
            self.admin
                .current(instance.lineage)
                .ok_or(INVALID)?
                .plan_hash,
        )?;
        if !plan
            .inputs
            .get(&input)
            .is_some_and(|slot| compatible(&plan, slot, binding))
        {
            return Err(ReasonClass::Invalid.into());
        }
        let prior = self
            .store
            .reader()?
            .read(|s| Ok(s.bindings(id)?.remove(&input)))?
            .ok_or(ReasonClass::Invalid)?;
        let mut arguments = vec![];
        if let Source::Value(value) = prior.source {
            let record = Value::Record([(input.0, value.value)].into());
            arguments.push(LoggedArgument {
                value: prior_input()
                    .encode(&[(0, record)].into(), |_| None)
                    .map_err(|_| INVALID)?,
                label: value.label,
            });
        }
        let admission = self.admission(actor)?;
        self.write_admitted(
            admission,
            now_ms,
            Change::Bind(id, input),
            arguments,
            |writer| writer.rebind(id, input, binding),
        )
    }

    /// Restores the scalar bindings visible at a retained branch base.
    /// Missing prior evidence fails closed instead of substituting main.
    pub fn bindings_at(
        &self,
        actor: PrincipalId,
        id: Id,
        base: u64,
    ) -> Result<BTreeMap<InputId, Binding>> {
        self.owner(actor)?;
        if self
            .admin
            .instances
            .get(&id)
            .is_none_or(|i| i.created_at_position > base)
        {
            return Err(ReasonClass::NotFound.into());
        }
        Ok(self.store.reader()?.read(|snapshot| {
            let mut bindings = snapshot.bindings(id)?;
            for (&input, binding) in &mut bindings {
                let Some(&(batch, _)) = self
                    .admin
                    .binders
                    .get(&(id, input))
                    .and_then(|versions| versions.iter().find(|(n, _)| *n > base))
                else {
                    continue;
                };
                let record =
                    log::read_batch(snapshot, self.metadata.generation, batch)?.ok_or(INVALID)?;
                let [event] = record.events.as_slice() else {
                    return Err(INVALID);
                };
                let [prior] = event.arguments.as_slice() else {
                    return Err(INVALID);
                };
                let Some(Value::Record(mut fields)) = prior_input()
                    .decode(&prior.value, |_| None)
                    .map_err(|_| INVALID)?
                    .remove(&0)
                else {
                    return Err(INVALID);
                };
                binding.source = Source::Value(Labeled {
                    value: fields.remove(&input.0).ok_or(INVALID)?,
                    label: prior.label,
                });
            }
            Ok(bindings)
        })?)
    }

    pub fn bound_by(&self, actor: PrincipalId, id: Id, input: InputId) -> Result<PrincipalId> {
        self.owner(actor)?;
        let instance = self.admin.instances.get(&id).ok_or(ReasonClass::NotFound)?;
        if !self
            .store
            .reader()?
            .read(|s| Ok(s.bindings(id)?.contains_key(&input)))?
        {
            return Err(ReasonClass::NotFound.into());
        }
        Ok(self
            .admin
            .binders
            .get(&(id, input))
            .and_then(|history| history.last())
            .map_or(instance.created_by, |&(_, actor)| actor))
    }

    /// The journal tombstones the top-level identity. The store removes
    /// its owned state and descendants in the same batch as the event.
    pub fn remove(&mut self, session: Session, id: Id, now_ms: i64) -> Result<()> {
        let actor = session.principal;
        let instance = self.editable(actor, id)?;
        self.write_admin(actor, now_ms, Change::Remove(id), |writer| {
            if instance.is_root {
                writer.set_root(None)?;
            }
            writer.remove_owned(id)
        })
    }

    /// Drops the live lineage and source mapping, retaining the revision
    /// high-water mark so a future install cannot satisfy an old guard.
    pub fn forget(&mut self, session: Session, lineage: LineageId, now_ms: i64) -> Result<()> {
        self.owner(session.principal)?;
        self.admin.current(lineage).ok_or(ReasonClass::NotFound)?;
        if self.admin.instances.values().any(|i| i.lineage == lineage) {
            return Err(ReasonClass::Guard.into());
        }
        self.write_admin(session.principal, now_ms, Change::Forget(lineage), |_| {
            Ok(())
        })
    }

    fn open_branch(&self, actor: PrincipalId, id: u64) -> Result<Branch> {
        if !self.require_role(actor)?.can_read() {
            return Err(ReasonClass::Policy.into());
        }
        if !self.admin.branches.contains_key(&id) {
            return Err(ReasonClass::NotFound.into());
        }
        // Opening reconstructs the private store image. Branch::get checks
        // the actual reader's live role and clearance for every row.
        let owner = self.owners().next().ok_or(ReasonClass::Unavailable)?;
        Ok(Branch::open(&self.store, owner, id)?)
    }

    pub fn branches(&self, actor: PrincipalId) -> Result<Vec<BranchView>> {
        self.owner(actor)?;
        self.admin
            .branches
            .iter()
            .map(|(&branch_id, &created_by)| {
                let branch = self.open_branch(actor, branch_id)?;
                Ok(BranchView {
                    branch_id,
                    base_batch: branch.base_batch(),
                    created_by,
                    event_count: branch.events().len(),
                    recorded_effects_count: branch.effects().len(),
                })
            })
            .collect()
    }

    pub fn branch(&mut self, session: Session, base_position: u64) -> Result<u64> {
        let actor = session.principal;
        self.owner(actor)?;
        let id = self.admission(actor)?.ingress();
        Branch::fork(&mut self.store, actor, id, base_position)?;
        self.commit(Record::Admin(Entry::Fork(
            id,
            actor,
            self.metadata.generation,
        )))?;
        Ok(id)
    }

    pub fn branch_row(
        &self,
        actor: PrincipalId,
        id: u64,
        clearance: &Clearance,
        relation: RelationKey,
        row: &RowId,
    ) -> Result<Option<Row>> {
        let branch = self.open_branch(actor, id)?;
        Ok(branch
            .get(&self.store, actor, clearance, relation, row)?
            .cloned())
    }

    /// Resolves candidate keys against one private overlay and its immutable
    /// base. Every returned row passes live membership and policy checks.
    pub fn branch_rows(
        &self,
        actor: PrincipalId,
        id: u64,
        clearance: &Clearance,
        keys: impl IntoIterator<Item = (RelationKey, RowId)>,
    ) -> Result<Vec<(RelationKey, Row)>> {
        let branch = self.open_branch(actor, id)?;
        let mut rows = Vec::new();
        for (relation, key) in keys {
            if let Some(row) = branch.get(&self.store, actor, clearance, relation, &key)? {
                rows.push((relation, row.clone()));
            }
        }
        Ok(rows)
    }

    /// Looks up the caller's original invocation in this branch alone.
    pub fn branch_receipt(
        &self,
        actor: PrincipalId,
        id: u64,
        target: EventTarget,
        key: &[u8],
    ) -> Result<Option<Box<super::Outcome>>> {
        let branch = self.open_branch(actor, id)?;
        let target = target.encode();
        Ok(branch.events().iter().find_map(|event| {
            if event.principal == actor.0
                && event.target == target
                && let EventOutcome::Invocation { receipt, .. } = &event.outcome
                && receipt.event.as_deref() == Some(key)
            {
                Some(receipt.clone())
            } else {
                None
            }
        }))
    }

    /// Records a trusted executor decision. Only the executor may build
    /// the overlay, and the event principal must be the session principal.
    pub fn branch_event(
        &mut self,
        session: Session,
        id: u64,
        event: QueuedEvent,
        overlay: EventOverlay,
    ) -> Result<()> {
        let actor = session.principal;
        if !self.require_role(actor)?.can_write()
            || actor.0 != event.principal
            || event.target == REHEARSAL
        {
            return Err(ReasonClass::Policy.into());
        }
        let mut branch = self.open_branch(actor, id)?;
        branch.record(&mut self.store, event, overlay)?;
        Ok(())
    }

    /// Replays inputs in order through the host's ordinary admission path.
    /// A save re-enters the same writer with the original bundle and guard.
    pub fn merge_branch(
        &mut self,
        session: Session,
        id: u64,
        now_ms: i64,
        execute: impl FnMut(Replay<'_>) -> Result<EventOutcome>,
    ) -> Result<MergeReport> {
        self.merge_branch_event(session, id, now_ms, None, execute)
    }

    /// Returns the last discarded merge while its host index catches up.
    pub fn merge_receipt(
        &self,
        actor: PrincipalId,
        event: &[u8],
    ) -> Option<(u64, &[(u64, EventOutcome)])> {
        let merge = self.admin.last_merge.as_ref()?;
        (merge.actor == actor && merge.key == content_hash(event))
            .then_some((merge.position, &merge.outcomes))
    }

    /// Journals each public verdict and publishes the retry key in the
    /// same frame that discards the branch.
    pub fn merge_branch_event(
        &mut self,
        session: Session,
        id: u64,
        now_ms: i64,
        operation: Option<(&[u8], u64)>,
        mut execute: impl FnMut(Replay<'_>) -> Result<EventOutcome>,
    ) -> Result<MergeReport> {
        let actor = session.principal;
        self.owner(actor)?;
        let branch = self.open_branch(actor, id)?;
        let input = self.history_input(actor, now_ms)?;
        // M11.3 revalidates policy and selects the inputs. Release its store
        // borrow before reentering save and remove through the space writer.
        let mut report = history::merge_branch(&mut self.store, &branch, input, |_, _| {
            Ok(EventOutcome::Accepted(vec![]))
        })?;
        for (index, (event, (ingress, outcome))) in
            branch.events().iter().zip(&mut report.outcomes).enumerate()
        {
            if let Some((prior, verdict)) = self.admin.progress.get(&id).and_then(|v| v.get(index))
            {
                if prior != ingress {
                    return Err(INVALID.into());
                }
                *outcome = verdict.clone();
                continue;
            }
            self.commit(Record::Admin(Entry::Replay(ReplayStep {
                branch: id,
                ingress: *ingress,
                batch: self.next_batch()?,
            })))?;
            if outcome.applied() {
                *outcome = match self.replay_input(session, event, now_ms, &mut execute) {
                    Ok(outcome) => outcome,
                    Err(AdminError::Refused(class)) => {
                        EventOutcome::Refused(RefusalReason::class(class))
                    }
                    Err(AdminError::Save(reason)) => {
                        EventOutcome::Refused(RefusalReason::class(reason.class()))
                    }
                    Err(other) => {
                        self.fenced = true;
                        return Err(other);
                    }
                };
            }
            self.record_verdict(Some(MergeVerdict::from(&*outcome)))?;
        }
        if let Some((event, position)) = operation {
            self.commit(Record::Admin(Entry::Merged(
                id,
                actor,
                content_hash(event),
                position,
            )))?;
        } else {
            self.discard_branch(session, id)?;
        }
        Ok(report)
    }

    fn record_verdict(&mut self, verdict: Option<MergeVerdict>) -> binding::Result<()> {
        let bytes = match verdict {
            None => vec![],
            Some(MergeVerdict::Committed) => EventOutcome::Accepted(vec![]).encode()?,
            Some(MergeVerdict::Refused(class)) => {
                EventOutcome::Refused(RefusalReason::class(class)).encode()?
            }
            Some(MergeVerdict::Undisclosed) => {
                EventOutcome::Refused(RefusalReason::Undisclosed).encode()?
            }
        };
        self.commit(Record::Admin(Entry::Verdict(bytes)))
    }

    fn replay_input(
        &mut self,
        session: Session,
        event: &BranchEvent,
        now_ms: i64,
        execute: &mut impl FnMut(Replay<'_>) -> Result<EventOutcome>,
    ) -> Result<EventOutcome> {
        let sender = PrincipalId(event.principal);
        let role = self.role(sender);
        if !role.is_some_and(Role::can_write)
            || (event.target == REHEARSAL && role != Some(Role::Owner))
        {
            return Err(ReasonClass::Policy.into());
        }
        if event.target == b"cf-space/remove" {
            if sender != session.principal {
                return Err(ReasonClass::Policy.into());
            }
            let [arg] = event.arguments.as_slice() else {
                return Err(ReasonClass::Invalid.into());
            };
            let id = Id::from_bytes(
                arg.value
                    .as_slice()
                    .try_into()
                    .map_err(|_| ReasonClass::Invalid)?,
            );
            self.remove(session, id, now_ms)?;
            return Ok(EventOutcome::Accepted(vec![]));
        }
        let replay = if event.target == REHEARSAL {
            let [_, bundle, guard, key] = event.arguments.as_slice() else {
                return Err(INVALID.into());
            };
            let condition = match guard.value.as_slice() {
                [] => SaveCondition::None,
                [0] => SaveCondition::Absent,
                bytes => SaveCondition::Revision(u64::from_le_bytes(
                    bytes.try_into().map_err(|_| INVALID)?,
                )),
            };
            let request = SaveRequest {
                client_event_id: &key.value,
                condition,
                now_ms,
                expected_plan_hash: Some(PlanHash(event.plan_hash)),
                check: false,
                branch: None,
            };
            Replay::Save(Box::new(ReplaySave {
                space: self,
                actor: sender,
                request,
                bundle: SourceBundle::decode(&bundle.value).map_err(Error::from)?,
            }))
        } else {
            if matches!(event.outcome, EventOutcome::Invocation { .. })
                && !event
                    .target
                    .first_chunk::<32>()
                    .is_some_and(|id| self.live_instance(Id::from_bytes(*id)))
            {
                return Err(ReasonClass::NotFound.into());
            }
            Replay::Event(&mut self.store, event)
        };
        execute(replay)
    }

    pub fn discard_branch(&mut self, session: Session, id: u64) -> Result<()> {
        self.owner(session.principal)?;
        if !self.admin.branches.contains_key(&id) {
            return Err(ReasonClass::NotFound.into());
        }
        self.commit(Record::Admin(Entry::Discard(id)))?;
        Ok(())
    }

    fn history_input(&mut self, actor: PrincipalId, now_ms: i64) -> Result<history::Input> {
        Ok(history::Input {
            actor,
            ingress: self.admission(actor)?.ingress(),
            now_ms,
            plan_hash: [0; 32],
            author: None,
        })
    }

    /// A retained event is individually undoable only when its batch
    /// contains no other event. M11.3 stores prior values per batch.
    pub fn undo(
        &mut self,
        session: Session,
        sender: PrincipalId,
        event_id: &[u8],
        now_ms: i64,
    ) -> Result<UndoReport> {
        let actor = session.principal;
        let role = self.require_role(actor)?;
        if !role.is_owner() && (sender != actor || !role.can_write()) {
            return Err(ReasonClass::Policy.into());
        }
        let target=self.store.reader()?.read(|s|{
            let head=s.image_positions()?;
            for position in (log::history_floor(s)?.max(1)..=head.batch).rev() {
                let record=log::read_batch(s,head.generation,position)?.ok_or(INVALID)?;
                if record.events.iter().any(|e| e.principal==sender.0 && e.outcome.applied() && matches!(&e.outcome,EventOutcome::Invocation{receipt,..} if receipt.event.as_deref()==Some(event_id))) {
                    return Ok(Some((position,record.events.len())));
                }
            }
            Ok(None)
        })?.ok_or(ReasonClass::NotFound)?;
        if target.1 != 1 {
            return Err(ReasonClass::Guard.into());
        }
        let input = self.history_input(actor, now_ms)?;
        Ok(history::undo(&mut self.store, target.0, input)?)
    }

    /// SPACE-25 binds the gesture to the exact little-endian batch number.
    pub fn recover(
        &mut self,
        crypto: &dyn SessionCrypto,
        session: Session,
        target: u64,
        evidence: Option<&ReviewEvidence>,
        now_ms: i64,
    ) -> Result<RecoveryReport> {
        let actor = session.principal;
        self.owner(actor)?;
        let proof = self
            .verify(
                crypto,
                session,
                SpaceVerbId::Recover,
                recovery_digest(target),
                evidence,
                now_ms,
            )
            .map_err(|r| r.class())?;
        let input = self.history_input(actor, now_ms)?;
        let pending = Pending {
            actor,
            ingress: input.ingress,
            batch: self.next_batch()?,
            change: Change::Recover(proof),
        };
        self.transact(pending, |store| Ok(history::recover(store, target, input)?))
    }
}

/// SPACE-25 event record with one bytes field. The fixed eight-byte
/// payload preserves the entire unsigned batch range in the ABI.
pub fn recovery_digest(target: u64) -> Hash {
    let mut arguments = Vec::with_capacity(21);
    arguments.extend(1u32.to_le_bytes());
    arguments.extend(1u32.to_le_bytes());
    arguments.push(5);
    arguments.extend(8u32.to_le_bytes());
    arguments.extend(target.to_le_bytes());
    content_hash(&arguments)
}

/// The public part of a merge outcome. Handler results and the private
/// commit bit of an undisclosed invocation stay in the store.
pub enum MergeVerdict {
    Committed,
    Refused(ReasonClass),
    Undisclosed,
}

impl From<&EventOutcome> for MergeVerdict {
    fn from(outcome: &EventOutcome) -> Self {
        let disposition = match outcome {
            EventOutcome::Accepted(_) => return Self::Committed,
            EventOutcome::Refused(reason) => &reason.clone().disposition(),
            EventOutcome::Invocation { receipt, .. } => &receipt.disposition,
        };
        match disposition {
            Disposition::Committed { .. } => Self::Committed,
            Disposition::Refused { reason } => Self::Refused(reason.class()),
            Disposition::Fault => Self::Refused(ReasonClass::Handler),
            Disposition::PlanChanged => Self::Refused(ReasonClass::Guard),
            Disposition::Undisclosed => Self::Undisclosed,
        }
    }
}

/// The host re-admits the original input. Overlay rows and effects stay private.
pub enum Replay<'a> {
    Event(&'a mut Store, &'a BranchEvent),
    Save(Box<ReplaySave<'a>>),
}

pub struct ReplaySave<'a> {
    space: &'a mut SpaceInstance,
    actor: PrincipalId,
    request: SaveRequest<'a>,
    bundle: SourceBundle,
}

impl ReplaySave<'_> {
    pub fn bundle(&self) -> &SourceBundle {
        &self.bundle
    }

    pub fn install<'a>(
        self,
        compile: impl FnOnce() -> std::result::Result<CompiledSave<'a>, Vec<String>>,
    ) -> Result<EventOutcome> {
        let hash = self.bundle.hash().map_err(Error::from)?.0;
        let result = self.space.save_as(self.actor, self.request, || {
            let compiled = compile()?;
            if compiled
                .files
                .record(compiled.compiler_version)
                .is_ok_and(|record| record.bundle_hash == hash)
            {
                Ok(compiled)
            } else {
                Err(vec![
                    "Replayed source differs from the recorded bundle".into(),
                ])
            }
        })?;
        match result {
            SaveResult::Saved(saved) => Ok(EventOutcome::Accepted(saved.plan_hash.0.to_vec())),
            _ => Err(AdminError::Save(SaveRefusal::Compile)),
        }
    }
}
