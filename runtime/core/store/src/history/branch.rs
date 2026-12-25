//! A branch journals only its changes. Reopening reconstructs the immutable
//! base from retained history and reapplies its private log in order.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::plan::PolicyDef;
use commonfabric_core_kernel::Clearance;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{
    LabelClassId,
    binding::{self, DatabaseIdentity, Row, Store},
    events::PrincipalId,
    labels::{self, ConsumedClaim, LabelStore, PolicyKey, PolicySet},
    log::{self, EventOutcome, LoggedEvent, PriorRowChange, RebuiltState, RefusalReason},
    members::Role,
    schema::{
        RelationKey,
        outcome::{ReasonClass, Unsupported},
    },
    sequencer::{EventOverlay, QueuedEvent, RowId},
    space::Provenance,
};

use super::{
    Error, Input, Result, at_batch, authorize, commit, encode,
    policy::{Action, Policy},
    role,
};

/// A private input and its verdict, with the authenticated writer's attribution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BranchEvent {
    pub logged: LoggedEvent,
    pub provenance: Option<Provenance>,
}

impl std::ops::Deref for BranchEvent {
    type Target = LoggedEvent;

    fn deref(&self) -> &LoggedEvent {
        &self.logged
    }
}

/// Overrides indexed by the same lineage and permanent policy ID as main.
pub type BranchPolicyOverrides = PolicySet;

/// An effect has no dispatch state or entry in the main outbox.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RecordedBranchEffect {
    pub ingress: u64,
    pub key: [u8; 32],
    pub sink: Vec<u8>,
    pub payload: Vec<u8>,
    pub label: LabelClassId,
    pub principal: [u8; 32],
    pub expires_at_ms: i64,
}

#[derive(Serialize, Deserialize)]
enum Entry {
    Base {
        generation: u64,
        batch: u64,
    },
    Policy(Vec<u8>),
    Event {
        event: Box<LoggedEvent>,
        changes: Vec<PriorRowChange>,
        effects: Vec<RecordedBranchEffect>,
        #[serde(default)]
        external: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provenance: Option<Provenance>,
    },
}

impl Entry {
    /// Each use owns a reference, even when the row and input share a blob.
    fn blob_hashes(&mut self) -> binding::Result<Vec<[u8; 32]>> {
        let Self::Event {
            event,
            changes,
            external,
            ..
        } = self
        else {
            return Ok(vec![]);
        };
        let mut hashes = if *external {
            log::arguments::restore(None, std::slice::from_mut(event.as_mut()))?
        } else {
            vec![]
        };
        for change in changes {
            if let log::PriorRowState::Existed(prior) = &change.prior {
                for field in prior.changed_fields.values() {
                    if let log::PriorFieldValue::BlobHash { hash, .. } = field {
                        hashes.push(*hash);
                    }
                }
            }
        }
        Ok(hashes)
    }
}

/// A recovery step holds one reference per distinct address in its entry.
/// Discard may retire the branch while a snapshot still needs the step.
pub(crate) fn step_blobs(bytes: &[u8]) -> binding::Result<BTreeSet<[u8; 32]>> {
    let mut entry: Entry =
        rmp_serde::from_slice(bytes).map_err(|_| binding::Error::Format("Invalid branch entry"))?;
    Ok(entry.blob_hashes()?.into_iter().collect())
}

/// Restores the branch's private references before publishing its entry.
pub(crate) fn replay_branch_inputs(
    writer: &binding::Writer<'_>,
    source: &binding::Snapshot<'_>,
    bytes: &[u8],
    embedded: Option<&[serde_bytes::ByteBuf]>,
) -> binding::Result<u64> {
    let mut entry: Entry =
        rmp_serde::from_slice(bytes).map_err(|_| binding::Error::Format("Invalid branch entry"))?;
    let blobs = embedded
        .unwrap_or_default()
        .iter()
        .map(|bytes| {
            let hash = binding::external_hash(bytes)
                .ok_or(binding::Error::Format("Invalid branch blob"))?;
            Ok((hash, bytes))
        })
        .collect::<binding::Result<BTreeMap<_, _>>>()?;
    let mut restored = BTreeSet::new();
    for hash in entry.blob_hashes()? {
        let missing = binding::Error::Format("Missing branch blob");
        if embedded.is_some() {
            binding::retain_blob(writer.db(), &hash, blobs.get(&hash).ok_or(missing)?)?;
        } else if restored.insert(hash) {
            let data = binding::fetch_blob(source.db(), &hash)?.ok_or(missing)?;
            binding::retain_blob(writer.db(), &hash, &data)?;
            retain_existing(writer.db(), &hash)?;
        } else {
            retain_existing(writer.db(), &hash)?;
        }
    }
    let Entry::Event { event, .. } = entry else {
        return Ok(0);
    };
    if let Some(id) = event.signer_id {
        let key = crate::signers::by_id(source, id)?
            .ok_or(binding::Error::Format("Missing branch signer"))?;
        if crate::signers::intern(writer, &key)? != id {
            return Err(binding::Error::Format("Branch signer identifier mismatch"));
        }
    }
    Ok(event.ingress)
}

/// Acquires another reference without copying a known blob into the journal.
fn retain_existing(db: &binding::Database, hash: &[u8; 32]) -> binding::Result<()> {
    if db.execute(
        "UPDATE blobs SET refs = refs + 1 WHERE hash = ? AND refs < 9223372036854775807",
        [hash],
    )? != 1
    {
        return Err(binding::Error::Format(
            "Missing branch blob or reference count overflow",
        ));
    }
    Ok(())
}

// LIFE-21. A tombstone shadows the base even when the main row reappears.
pub struct Branch {
    identity: DatabaseIdentity,
    id: u64,
    next: u64,
    base_batch: u64,
    base: RebuiltState,
    overlay: BTreeMap<RelationKey, BTreeMap<RowId, Option<Row>>>,
    events: Vec<BranchEvent>,
    effects: Vec<RecordedBranchEffect>,
    overrides: BranchPolicyOverrides,
}

fn key(id: u64, sequence: u64) -> String {
    format!("branch/{id:016x}/{sequence:016x}")
}

impl Branch {
    /// Creates an independent branch. The host pins its base for retention
    /// while the branch must remain reopenable.
    pub fn fork(store: &mut Store, actor: PrincipalId, id: u64, base_batch: u64) -> Result<Self> {
        authorize(store, actor, Role::Writer)?;
        let mut branch = Self::base(store, id, base_batch)?;
        store.write(|writer| {
            writer.fork_branch(id, base_batch)?;
            binding::steps::Step::Fork(id, base_batch).record(writer.db())
        })?;
        branch.next = 1;
        Ok(branch)
    }

    fn base(store: &Store, id: u64, base_batch: u64) -> Result<Self> {
        let base = at_batch(store, base_batch, |s, generation, _| {
            Ok(log::rebuild_at_batch(
                s,
                generation,
                base_batch,
                &s.relations(),
            )?)
        })?;
        Ok(Self {
            identity: store.db().identity()?,
            id,
            next: 0,
            base_batch,
            base,
            overlay: Default::default(),
            events: vec![],
            effects: vec![],
            overrides: Default::default(),
        })
    }

    /// Loads a branch in this space and restore generation.
    pub fn open(store: &Store, actor: PrincipalId, id: u64) -> Result<Self> {
        Self::open_current(store, actor, id)?.ok_or(Error::StaleBranch)
    }

    /// Returns no branch for a journal retained from an earlier restore generation.
    pub fn open_current(store: &Store, actor: PrincipalId, id: u64) -> Result<Option<Self>> {
        authorize(store, actor, Role::Writer)?;
        let Some((batch, entries)) = Self::entries(store.db(), id)? else {
            return Ok(None);
        };
        let mut branch = Self::base(store, id, batch)?;
        branch.next = 1;
        for entry in entries {
            branch.apply(store, entry?)?;
        }
        Ok(Some(branch))
    }

    // A restore retains the journal but advances the space generation.
    // Only a prior generation has a base that is present yet unusable.
    fn entries(
        db: binding::ReadOnlyDb<'_>,
        id: u64,
    ) -> Result<Option<(u64, impl Iterator<Item = Result<Entry>> + use<>)>> {
        let entries = db.query(
            "SELECT k,v FROM meta WHERE k BETWEEN ? AND ? ORDER BY k",
            params![key(id, 0), key(id, u64::MAX)],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )?;
        if entries.is_empty() {
            return Err(Error::StaleBranch);
        }
        let mut entries = entries.into_iter().enumerate().map(move |(i, (k, v))| {
            if k != key(id, i as u64) {
                return Err(Error::InvalidBranch);
            }
            rmp_serde::from_slice::<Entry>(&v).map_err(|_| Error::InvalidBranch)
        });
        let Some(Entry::Base { generation, batch }) = entries.next().transpose()? else {
            return Err(Error::InvalidBranch);
        };
        let current = db.identity()?.generation;
        if generation > current {
            return Err(Error::StaleBranch);
        }
        Ok((generation == current).then_some((batch, entries)))
    }

    /// Reads the private journal for receipt matching without rebuilding
    /// the branch overlay. A prior generation has no eligible receipts.
    /// Returns `None` if the selected owner or branch disappeared.
    pub fn receipt_events(
        snapshot: &binding::Snapshot<'_>,
        actor: PrincipalId,
        id: u64,
    ) -> binding::Result<Option<Vec<BranchEvent>>> {
        if !snapshot
            .me(actor)?
            .and_then(|m| m.personal)
            .is_some_and(|e| e.member.role.is_owner())
        {
            return Ok(None);
        }
        let invalid = binding::Error::Format("Invalid branch journal");
        let (_, entries) = match Self::entries(snapshot.db().read_only(), id) {
            Ok(Some(entries)) => entries,
            Ok(None) => return Ok(Some(Vec::new())),
            Err(Error::StaleBranch) => return Ok(None),
            Err(Error::Store(error)) => return Err(error),
            Err(_) => return Err(invalid),
        };
        let mut events = Vec::new();
        for entry in entries {
            match entry {
                Ok(Entry::Event {
                    mut event,
                    external,
                    provenance,
                    ..
                }) => {
                    if external {
                        log::arguments::restore(
                            Some(snapshot.db()),
                            std::slice::from_mut(event.as_mut()),
                        )?;
                    }
                    events.push(BranchEvent {
                        logged: *event,
                        provenance,
                    });
                }
                Ok(Entry::Policy(_)) => {}
                _ => return Err(invalid),
            }
        }
        Ok(Some(events))
    }

    fn current(&self, store: &Store) -> Result<()> {
        if store.db().identity()? != self.identity
            || store
                .db()
                .query(
                    "SELECT 1 FROM meta WHERE k=?",
                    [key(self.id, 0)],
                    |_| Ok(()),
                )?
                .is_empty()
            || !store
                .db()
                .query(
                    "SELECT 1 FROM meta WHERE k=?",
                    [key(self.id, self.next)],
                    |_| Ok(()),
                )?
                .is_empty()
        {
            return Err(Error::StaleBranch);
        }
        Ok(())
    }

    fn append(
        &mut self,
        store: &mut Store,
        make: impl FnOnce(&binding::Writer<'_>) -> binding::Result<Entry>,
    ) -> Result<()> {
        self.current(store)?;
        let entry = store.write_batch(|writer| {
            let mut entry = make(writer)?;
            let bytes = rmp_serde::to_vec(&entry)
                .map_err(|_| binding::Error::Format("Cannot encode branch record"))?;
            if let Entry::Event { event, .. } = &entry {
                binding::steps::advance_ingress(writer.db(), event.ingress)?;
            }
            for hash in entry.blob_hashes()?.into_iter().collect::<BTreeSet<_>>() {
                retain_existing(writer.db(), &hash)?;
            }
            writer.append_branch(self.id, self.next, &bytes)?;
            binding::steps::Step::ReferencedBranch(
                self.id,
                self.next,
                bytes,
                log::meta(writer.db(), "ingress_bound")?,
            )
            .record(writer.db())?;
            Ok(entry)
        })?;
        self.apply(store, entry)
    }

    fn apply(&mut self, store: &Store, entry: Entry) -> Result<()> {
        match entry {
            Entry::Base { .. } => return Err(Error::InvalidBranch),
            Entry::Policy(bytes) => {
                let (key, def) = labels::decode_policy(&bytes)?;
                self.overrides.insert(key, def);
            }
            Entry::Event {
                mut event,
                changes,
                effects,
                external,
                provenance,
            } => {
                store.reader()?.read(|s| {
                    if external {
                        log::arguments::restore(
                            Some(s.db()),
                            std::slice::from_mut(event.as_mut()),
                        )?;
                    }
                    for change in changes {
                        let (relation, id) = (change.relation, change.id);
                        let mut rows = BTreeMap::new();
                        log::apply(s.db(), &mut rows, change)?;
                        self.overlay
                            .entry(relation)
                            .or_default()
                            .insert(id, rows.remove(&id));
                    }
                    Ok(())
                })?;
                self.events.push(BranchEvent {
                    logged: *event,
                    provenance,
                });
                self.effects.extend(effects);
            }
        }
        self.next += 1;
        Ok(())
    }

    /// Returns the immutable snapshot position.
    pub fn base_batch(&self) -> u64 {
        self.base_batch
    }

    /// Returns the restore generation of the base.
    pub fn generation(&self) -> u64 {
        self.identity.generation
    }

    /// Returns all accepted and refused inputs in execution order.
    pub fn events(&self) -> &[BranchEvent] {
        &self.events
    }

    /// Returns private records of unsent effects.
    pub fn effects(&self) -> &[RecordedBranchEffect] {
        &self.effects
    }

    /// Returns the proposed declarations for rehearsal.
    pub fn overrides(&self) -> &BranchPolicyOverrides {
        &self.overrides
    }

    fn lookup(&self, relation: RelationKey, id: &RowId) -> Option<&Row> {
        match self.overlay.get(&relation).and_then(|rows| rows.get(id)) {
            Some(value) => value.as_ref(),
            None => self.base.get(&relation).and_then(|rows| rows.get(id)),
        }
    }

    /// Loads the live declarations and those that the branch proposes.
    /// `actor` can have the first own rows on this branch.
    fn policy(&self, store: &Store, actor: PrincipalId) -> Result<Policy> {
        let people = self.events.iter().map(|event| event.principal);
        Ok(Policy::load(store, &self.overrides)?.with_people(people.chain([actor.0])))
    }

    /// Prepares to read rows for `actor`, subject to live membership. The
    /// store does not change before the last read.
    pub fn reader<'b, 's>(
        &'b self,
        store: &'s Store,
        actor: PrincipalId,
        clearance: &'s Clearance,
    ) -> Result<BranchReader<'b, 's>> {
        self.current(store)?;
        authorize(store, actor, Role::Reader)?;
        Ok(BranchReader {
            branch: self,
            store,
            actor,
            clearance,
            policy: self.policy(store, actor)?,
        })
    }

    /// Reads one row as `BranchReader::get` does.
    pub fn get(
        &self,
        store: &Store,
        actor: PrincipalId,
        clearance: &Clearance,
        relation: RelationKey,
        id: &RowId,
    ) -> Result<Option<&Row>> {
        self.reader(store, actor, clearance)?.get(relation, id)
    }

    /// Resolves a member under live floors. A private column withholds its
    /// value, while the row's own labels still guard the entire occurrence.
    pub fn member_source(
        &self,
        store: &Store,
        actor: PrincipalId,
        clearance: &Clearance,
        relation: RelationKey,
        id: &RowId,
    ) -> Result<Option<Row>> {
        use labels::LabelPosition::*;
        self.current(store)?;
        authorize(store, actor, Role::Reader)?;
        let mut policy = self.policy(store, actor)?;
        let Some(mut row) = self.lookup(relation, id).cloned() else {
            if !policy.public_absence(store, relation, *id)? {
                return Err(Error::Unauthorized(actor));
            }
            return Ok(None);
        };
        policy.prepare(store, relation, &mut row, None, None, Action::Inspect)?;
        if !policy.failures.is_empty() {
            return Err(Error::Floors(policy.failures));
        }
        // Projections construct their own order from the authorized fields.
        row.visibility.clear();
        let mut withheld = Vec::new();
        for (position, class) in labels::row_label_positions(&row) {
            if !policy.readable(class, clearance)? {
                match position {
                    Field(field) | RefLink(field) | RefSupplier(field) | RefRequirement(field) => {
                        withheld.push(field)
                    }
                    _ => return Err(Error::Unauthorized(actor)),
                }
            }
        }
        for field in withheld {
            row.fields.remove(&field);
            row.reference_labels.remove(&field);
            row.field_labels.remove(&field);
        }
        Ok(Some(row))
    }

    // LIFE-22. Authority is never part of the base image.
    // LABEL-52. The authenticated executor resolves the grantee at each use.
    pub fn allows(
        &self,
        store: &Store,
        actor: PrincipalId,
        grantee: impl FnOnce(PrincipalId) -> commonfabric_core_kernel::Atom,
        request: &labels::Grant,
        now_ms: u64,
        claim: Option<&ConsumedClaim>,
    ) -> Result<bool> {
        self.current(store)?;
        if !role(store, actor)?.is_some_and(Role::can_write) {
            return Ok(false);
        }
        let labels = LabelStore::open(store)?;
        Ok(labels.grant(&request.id).is_some_and(|grant| {
            grant.resource == request.resource
                && grant.kind == request.kind
                && grant.grantee == request.grantee
                && grant.grantee == grantee(actor)
                && grant
                    .deadline
                    .is_none_or(|deadline| now_ms < deadline.millis())
        }) && claim.is_none_or(|claim| {
            labels.class_shape(claim.class).is_some() && !labels.is_consumed(claim)
        }))
    }

    /// Rehearses a declaration against both the main and earlier branch versions.
    pub fn tighten(
        &mut self,
        store: &mut Store,
        actor: PrincipalId,
        key: PolicyKey,
        def: PolicyDef,
    ) -> Result<()> {
        // RULING-PENDING(LIFE-22)
        authorize(store, actor, Role::Owner)?;
        Policy::load(store, &self.overrides)?.propose(key, def.clone())?;
        let bytes = labels::encode_policy(key, &def)?;
        self.append(store, |_| Ok(Entry::Policy(bytes)))
    }

    /// Records one trusted executor decision and returns the outcome for the
    /// sender. Authority changes require a separate live turn. Only accepted
    /// rows and unsent effects survive.
    pub fn record(
        &mut self,
        store: &mut Store,
        event: QueuedEvent,
        overlay: EventOverlay,
    ) -> Result<EventOutcome> {
        self.record_with_signer(store, event, overlay, None, None)
    }

    /// Interns the verified key in the same transaction as the private input.
    pub fn record_with_signer(
        &mut self,
        store: &mut Store,
        event: QueuedEvent,
        mut overlay: EventOverlay,
        signed: Option<crate::signers::SignedBy>,
        provenance: Option<Provenance>,
    ) -> Result<EventOutcome> {
        let actor = PrincipalId(event.principal);
        authorize(store, actor, Role::Writer)?;
        let mut policy = self.policy(store, actor)?;
        let mut writes = BTreeMap::new();
        let mut effects = vec![];
        if overlay.commit_decision.applied() {
            if !overlay.plane_records.is_empty()
                || !overlay.rule_firings.is_empty()
                || !overlay.version_guards.is_empty()
            {
                return Err(Error::InvalidBranch);
            }
            for (relation, row) in overlay.upserts {
                policy.prepare(
                    store,
                    relation,
                    &mut row.clone(),
                    None,
                    None,
                    Action::Branch(actor),
                )?;
                writes.insert((relation, row.id), Some(row));
            }
            for (relation, id) in overlay.deletes {
                if let Some(row) = self.lookup(relation, &id) {
                    if row.issuer.is_some_and(|issuer| issuer != actor.0) {
                        authorize(store, actor, Role::Owner)?;
                    }
                    policy.delete(store, relation, row, &[])?;
                }
                writes.insert((relation, id), None);
            }
            let rows = writes
                .iter()
                .filter_map(|(&(relation, _), row)| Some((relation, row.as_ref()?)));
            let refusal = if !policy.failures.is_empty() {
                Some(ReasonClass::Policy)
            } else if store.read(|s| s.holds_foreign_file(rows, []))? {
                Some(ReasonClass::Unsupported(Unsupported::File))
            } else {
                None
            };
            if let Some(class) = refusal {
                overlay.commit_decision.refuse(RefusalReason::class(class));
                writes.clear();
                overlay.outbox.clear();
            }
            effects.extend(
                overlay
                    .outbox
                    .into_iter()
                    .map(|effect| RecordedBranchEffect {
                        ingress: event.ingress,
                        key: effect.idempotency_key,
                        sink: effect.sink,
                        payload: effect.payload,
                        label: effect.label,
                        principal: effect.principal,
                        expires_at_ms: effect.expires_at_ms,
                    }),
            );
        }
        let decision = overlay.commit_decision;
        let recorded = decision.recorded().unwrap_or_else(|| decision.clone());
        self.append(store, |writer| {
            // A complete prior image against absence is a self-contained overlay
            // entry. Capture retains its blobs under the branch log's ownership.
            let changes = writes
                .into_iter()
                .map(|((relation, id), row)| log::capture(writer, relation, id, row, None))
                .collect::<binding::Result<_>>()?;
            let mut event = event.into_logged(recorded);
            if let Some(proof) = signed {
                event.signer_id = Some(crate::signers::intern(writer, &proof.key)?);
                event.signature = Some(proof.signature);
            }
            let external =
                log::arguments::externalize(writer.db(), std::slice::from_mut(&mut event))?
                    .is_some();
            Ok(Entry::Event {
                event: Box::new(event),
                provenance,
                external,
                changes,
                effects,
            })
        })?;
        Ok(decision)
    }
}

/// Reads rows of a branch for one person.
pub struct BranchReader<'b, 's> {
    branch: &'b Branch,
    store: &'s Store,
    actor: PrincipalId,
    clearance: &'s Clearance,
    policy: Policy,
}

impl<'b> BranchReader<'b, '_> {
    /// Returns the executor's row. Its own label and the declarations of its
    /// plan can still withhold it or one of its values, which a projection
    /// decides. Only policies that no projection knows are checked here.
    pub fn get(&mut self, relation: RelationKey, id: &RowId) -> Result<Option<&'b Row>> {
        let row = self.stored(relation, id);
        if let Some(row) = row {
            self.check(relation, row)?;
        }
        Ok(row)
    }

    /// Returns the row without the check of [`Self::check`].
    pub fn stored(&self, relation: RelationKey, id: &RowId) -> Option<&'b Row> {
        self.branch.lookup(relation, id)
    }

    /// Checks a row, which the caller can hold outside the store, against the
    /// policies that no projection knows.
    pub fn check(&mut self, relation: RelationKey, row: &Row) -> Result<()> {
        self.policy
            .check_raised(self.store, relation, row, self.clearance, self.actor)
    }
}

/// One result per input, in branch order, including ordinary refusals.
#[derive(Debug, Default)]
pub struct MergeReport {
    pub policy_batch: Option<u64>,
    pub outcomes: Vec<(u64, EventOutcome)>,
}

/// Revalidates every override before the first main write. The executor
/// re-admits the logged input and commits it with current grants and policy.
/// A business refusal is an outcome. A storage failure stops the replay.
pub fn merge_branch(
    store: &mut Store,
    branch: &Branch,
    input: Input,
    mut execute: impl FnMut(&mut Store, &BranchEvent) -> binding::Result<EventOutcome>,
) -> Result<MergeReport> {
    branch.current(store)?;
    authorize(
        store,
        input.actor,
        if branch.overrides.is_empty() {
            Role::Writer
        } else {
            Role::Owner
        },
    )?;
    let mut report = MergeReport::default();
    if !branch.overrides.is_empty() {
        let mut policy = Policy::load(store, &branch.overrides)?;
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(encode(&branch.id)?));
        let rows = store.reader()?.read(|s| {
            s.relations()
                .into_iter()
                .map(|r| Ok((r, s.scan_relation(r)?)))
                .collect::<binding::Result<Vec<_>>>()
        })?;
        for (relation, rows) in rows {
            for mut row in rows {
                let before = row.clone();
                policy.prepare(store, relation, &mut row, None, None, Action::Inspect)?;
                if before != row {
                    overlay.upserts.push((relation, row));
                }
            }
        }
        if !policy.failures.is_empty() {
            return Err(Error::Floors(policy.failures));
        }
        report.policy_batch = Some(commit(
            store,
            input,
            super::POLICY_TARGET,
            branch.id,
            overlay,
            Some(policy),
        )?);
    }
    // LIFE-23. Replay sees no overlay rows or recorded effects.
    for event in &branch.events {
        let outcome = if role(store, PrincipalId(event.principal))?.is_some_and(Role::can_write) {
            execute(store, event)?
        } else {
            EventOutcome::Refused(RefusalReason::class(ReasonClass::Role(Role::Writer)))
        };
        report.outcomes.push((event.ingress, outcome));
    }
    Ok(report)
}

impl binding::Writer<'_> {
    pub(crate) fn append_branch(
        &self,
        id: u64,
        sequence: u64,
        entry: &[u8],
    ) -> binding::Result<()> {
        self.write_op(|db| {
            db.execute(
                "INSERT INTO meta VALUES (?,?)",
                params![key(id, sequence), entry],
            )?;
            Ok(())
        })
    }

    /// Writes a branch base inside the creating event's transaction. The
    /// host pins the base and opens the branch after commit.
    pub fn fork_branch(&self, id: u64, base_batch: u64) -> binding::Result<()> {
        self.record_space_change(|| crate::space::replay::Mutation::Fork(id, base_batch));
        self.write_op(|db| {
            if !(log::meta(db, "history_floor")?..=log::head_batch(db)?).contains(&base_batch) {
                return Err(binding::Error::Format(
                    "Branch base outside retained history",
                ));
            }
            if !db
                .query(
                    "SELECT 1 FROM meta WHERE k=?",
                    [format!("discarded/{id:016x}")],
                    |_| Ok(()),
                )?
                .is_empty()
            {
                return Err(binding::Error::Format("Retired branch identifier"));
            }
            let base = Entry::Base {
                generation: db.identity()?.generation,
                batch: base_batch,
            };
            let bytes = rmp_serde::to_vec(&base)
                .map_err(|_| binding::Error::Format("Cannot encode branch base"))?;
            db.execute("INSERT INTO meta VALUES(?,?)", params![key(id, 0), bytes])?;
            Ok(())
        })
    }

    /// Persists a replay decision with the main batch that applied the step.
    /// A duplicate step aborts that batch.
    pub fn record_merge_replay(
        &self,
        id: u64,
        step: u64,
        outcome: &EventOutcome,
    ) -> binding::Result<()> {
        self.record_space_change(|| {
            let recorded = outcome.recorded().unwrap_or_else(|| outcome.clone());
            crate::space::replay::Mutation::Merge(id, step, recorded)
        });
        self.write_op(|db| {
            if db.execute(
                "INSERT INTO merge_replay SELECT ?,?,? FROM meta WHERE k=?",
                params![id as i64, step, outcome.encode()?, key(id, 0)],
            )? != 1
            {
                return Err(binding::Error::Format("Missing branch"));
            }
            Ok(())
        })
    }

    /// Closes the branch in a discard or final merge transaction. Retires
    /// the branch's private blob references while keeping replay receipts.
    pub fn discard_branch(&self, id: u64) -> binding::Result<()> {
        self.record_space_change(|| crate::space::replay::Mutation::Discard(id));
        self.write_op(|db| {
            // A stale handle or replay receipt must never refer to a new fork.
            db.execute(
                "INSERT INTO meta VALUES(?,x'')",
                [format!("discarded/{id:016x}")],
            )?;
            let range = [key(id, 0), key(id, u64::MAX)];
            db.scan(
                "SELECT v FROM meta WHERE k BETWEEN ? AND ?",
                range.each_ref(),
                |r| {
                    let mut entry: Entry = rmp_serde::from_slice(&r.get::<_, Vec<u8>>(0)?)
                        .map_err(|_| binding::Error::Format("Invalid branch entry"))?;
                    for hash in entry.blob_hashes()? {
                        binding::retire_blob(db, &hash)?;
                    }
                    Ok(true)
                },
            )?;
            if db.execute("DELETE FROM meta WHERE k BETWEEN ? AND ?", range)? == 0 {
                return Err(binding::Error::Format("Missing branch"));
            }
            Ok(())
        })
    }
}

impl Store {
    /// Looks up the exact decision before re-executing a merge step.
    pub fn merge_replay(&self, id: u64, step: u64) -> binding::Result<Option<EventOutcome>> {
        self.db()
            .query(
                "SELECT outcome FROM merge_replay WHERE branch=? AND step=?",
                params![id as i64, step],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .pop()
            .map(|bytes| Ok(EventOutcome::decode(&bytes)?))
            .transpose()
    }
}
