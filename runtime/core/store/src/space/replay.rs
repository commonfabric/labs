//! Space verbs retain sanitized inputs. Their committed mutations and receipt
//! supply replay without executing a client request a second time.

use super::*;
use crate::{
    binding::Snapshot,
    instances::{Binding, Instance},
    log::{BatchRecord, PlaneRecord},
};
use commonfabric_core_ir::{
    bundle::content_hash,
    identity::Id,
    plan::{InputId, LineageId, PlanHash},
};

type Key = [u8; 32];

#[derive(Serialize, Deserialize)]
pub(crate) struct Changes {
    space: SpaceId,
    signer: Option<Key>,
    provenance: Option<Provenance>,
    review_nonce: Option<Key>,
    mutations: Vec<Mutation>,
    labels: [i64; 2],
    firings: Vec<crate::sequencer::RuleFiring>,
    outbox: Vec<crate::sequencer::OutboxEntry>,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Mutation {
    Authority(
        u64,
        Option<crate::members::Change>,
        Option<Box<invitations::journal::Event>>,
    ),
    Admin(PrincipalId, AdminChange),
    Name(PrincipalId, Role, String, Option<Key>),
    PrivateName(PrincipalId, String, Option<Key>, u32),
    Create(Key, Key, Option<Key>, Key, Vec<(u32, Binding)>),
    Bind(Key, u32, Binding),
    Remove(Key),
    Fork(u64, u64),
    Merge(u64, u64, EventOutcome),
    Discard(u64),
    Delegation(DelegationId, Vec<u8>),
    Revocation(Vec<u8>, Vec<u8>),
    Follow(Box<follow::Change>),
    Label(Key, u32),
    Installation(Key, Vec<u8>),
    Row(Key, u32, Box<crate::binding::Row>),
    Founder(Option<PrincipalId>),
    Root(Option<Key>),
    Designate(PrincipalId, Vec<u8>, Option<Key>),
    Candidate(Key, Key, Key),
    Pattern(Key, Option<Key>, Key),
    Projection(
        Key,
        u32,
        std::collections::BTreeMap<u32, usize>,
        Vec<(Key, Vec<u8>)>,
    ),
    Publication(Option<follow::Audience>, Vec<u8>, Option<Vec<u8>>, i64),
    Release(
        Vec<u8>,
        Option<Key>,
        Option<Vec<crate::binding::MigrationImage>>,
    ),
    // Older logs carry a release link here. Replay needs only the release.
    Succession(Box<[Key; 8]>),
    Save(crate::kept::SaveReceipt),
    Child(Vec<u8>),
    Admission(u64, Option<i64>),
    Interface(Key, Key, Vec<u8>, Vec<u32>),
    RemoveInterface(Key, Key),
    ExternalInstance(Key, Key),
    Lease(PrincipalId, Key, leases::Step, i64),
}

impl BatchRecord {
    /// The rows that a space verb wrote directly, such as the singleton
    /// changed by rebinding an input. The sequencer records the rows of a
    /// handler in `prior_rows`, but these writes are in the space record.
    pub fn space_row_keys(&self) -> Result<Vec<crate::sequencer::RowKey>> {
        let Some(PlaneRecord::Space { record, .. }) = self.plane_records.last() else {
            return Ok(Vec::new());
        };
        verify(self)?;
        let changes: Changes = rmp_serde::from_slice(record)
            .map_err(|_| Error::Format("Invalid space replay record"))?;
        Ok(changes
            .mutations
            .into_iter()
            .filter_map(|change| {
                let Mutation::Row(lineage, relation, row) = change else {
                    return None;
                };
                let key = crate::schema::RelationKey {
                    lineage: LineageId(lineage),
                    relation: commonfabric_core_ir::plan::RelationId(relation),
                };
                Some((key, row.id))
            })
            .collect())
    }
}

impl Snapshot<'_> {
    /// Only a verified creation without this input establishes absence.
    /// A missing or trimmed record cannot stand in for that creation.
    pub fn binding_change(&self, batch: u64, id: Id, input: InputId) -> Result<Option<Binding>> {
        let generation = self.image_positions()?.generation;
        let Some(batch) = crate::log::read_batch(self, generation, batch)? else {
            return Err(Error::Format("Missing instance binding history"));
        };
        verify(&batch)?;
        let Some(PlaneRecord::Space { record, .. }) = batch.plane_records.last() else {
            return Err(Error::Format("Missing instance binding history"));
        };
        let changes: Changes = rmp_serde::from_slice(record)
            .map_err(|_| Error::Format("Invalid space replay record"))?;
        changes
            .mutations
            .into_iter()
            .rev()
            .find_map(|change| match change {
                Mutation::Bind(child, slot, binding)
                    if child == *id.as_bytes() && slot == input.0 =>
                {
                    Some(Some(binding))
                }
                Mutation::Create(child, _, _, _, bindings) if child == *id.as_bytes() => Some(
                    bindings
                        .into_iter()
                        .find_map(|(slot, binding)| (slot == input.0).then_some(binding)),
                ),
                _ => None,
            })
            .ok_or(Error::Format("Missing instance binding change"))
    }
}

impl Writer<'_> {
    pub(crate) fn record_space_change(&self, change: impl FnOnce() -> Mutation) {
        if let Some(changes) = self.space_changes.borrow_mut().as_mut() {
            changes.mutations.push(change());
        }
    }
}

impl Changes {
    /// The first membership transition in a space turn bounds the relation
    /// visible before the turn, even when it changed several subjects.
    pub(crate) fn first_member_change(record: &[u8]) -> Result<Option<u64>> {
        let changes: Self = rmp_serde::from_slice(record)
            .map_err(|_| Error::Format("Invalid space replay record"))?;
        Ok(changes
            .mutations
            .iter()
            .find_map(|mutation| match mutation {
                Mutation::Authority(position, Some(_), _) => Some(*position),
                _ => None,
            }))
    }

    pub(super) fn new(event: &SpaceEvent<'_>, applied: bool) -> Self {
        Self {
            space: event.space,
            signer: event
                .signer
                .map(|proof| commonfabric_core_identity::key_thumbprint(&proof.key)),
            provenance: event.provenance.cloned(),
            review_nonce: event.review.filter(|_| applied).map(|r| r.nonce),
            mutations: vec![],
            labels: [-1; 2],
            firings: vec![],
            outbox: vec![],
        }
    }

    pub(crate) fn seal(
        mut self,
        writer: &Writer<'_>,
        batch: &mut BatchRecord,
        firings: &[crate::sequencer::RuleFiring],
        outbox: &[crate::sequencer::OutboxEntry],
    ) -> Result<()> {
        self.labels = label_heads(&writer.db().read_only())?;
        self.firings = firings.to_vec();
        self.outbox = outbox.to_vec();
        let record =
            rmp_serde::to_vec(&self).map_err(|_| Error::Format("Invalid space changes"))?;
        batch.plane_records.push(PlaneRecord::Space {
            record,
            digest: [0; 32],
        });
        let hash = content_hash(&batch.encode()?);
        if let Some(PlaneRecord::Space { digest, .. }) = batch.plane_records.last_mut() {
            *digest = hash;
        }
        Ok(())
    }

    fn apply(self, writer: &Writer<'_>, batch: u64, event: &LoggedEvent) -> Result<()> {
        genesis::check_space(writer.db(), self.space)?;
        // Challenges expire independently of log retention. Consume the
        // challenge if it is still present in the destination snapshot.
        if let Some(nonce) = self.review_nonce {
            let Some((surface, digest)) = event.evidence.as_deref().and_then(|v| v.split_first())
            else {
                return Err(Error::Format("Missing space review evidence"));
            };
            writer.write_op(|db| {
                db.execute(
                    "UPDATE review_nonces SET consumed=?,evidence=?,surface=?
                    WHERE nonce=? AND space=? AND principal=? AND consumed IS NULL",
                    params![
                        event.ingress as i64,
                        digest,
                        surface,
                        nonce,
                        self.space,
                        event.principal
                    ],
                )?;
                Ok(())
            })?;
        }
        for mutation in self.mutations {
            use Mutation::*;
            match mutation {
                RemoveInterface(c, o) => {
                    writer.delete_interface(Id::from_bytes(c), Id::from_bytes(o))?
                }
                Interface(collection, occurrence, bytes, inputs) => writer.replay_interface(
                    Id::from_bytes(collection),
                    Id::from_bytes(occurrence),
                    &bytes,
                    inputs,
                )?,
                Authority(position, change, event) => {
                    if crate::members::next_position(writer.db())? != position {
                        return Err(Error::Format("Conflicting authority position"));
                    }
                    writer.apply_authority(writer.db(), position, change, event.map(|e| *e))?;
                }
                Admin(actor, change) => writer.record_admin(batch, actor, change)?,
                Name(actor, role, name, target) => {
                    let change = match target {
                        Some(id) => {
                            writer.bind_name(actor, role, &name, Some(Id::from_bytes(id)))?
                        }
                        None => writer.release_name(actor, role, &name)?,
                    };
                    if change != crate::names::Change::Applied {
                        return Err(Error::Format("Conflicting name replay"));
                    }
                }
                PrivateName(actor, name, target, class) => {
                    if writer.private_name(actor, &name, target.map(Id::from_bytes), class)?
                        != crate::names::Change::Applied
                    {
                        return Err(Error::Format("Conflicting private name replay"));
                    }
                }
                Create(id, plan, owner, lineage, bindings) => writer.create_instance(
                    Instance {
                        id: Id::from_bytes(id),
                        plan: PlanHash(plan),
                        owner: owner.map(Id::from_bytes),
                        lineage: LineageId(lineage),
                    },
                    &bindings
                        .into_iter()
                        .map(|(id, b)| (InputId(id), b))
                        .collect(),
                )?,
                Label(id, class) => writer.label_instance(Id::from_bytes(id), class)?,
                Installation(lineage, bytes) => {
                    writer.insert_installation(LineageId(lineage), &bytes)?
                }
                Row(lineage, relation, row) => writer.upsert(
                    crate::schema::RelationKey {
                        lineage: LineageId(lineage),
                        relation: commonfabric_core_ir::plan::RelationId(relation),
                    },
                    &row,
                )?,
                Founder(owner) => {
                    writer.initialize_root(owner)?;
                }
                Root(target) => writer.set_root(target.map(Id::from_bytes))?,
                Designate(actor, key, target) => {
                    if !writer.root_event(actor, &key, target.map(Id::from_bytes))? {
                        return Err(Error::Format("Conflicting root designation"));
                    }
                }
                Candidate(id, plan, lineage) => writer.install_root_candidate(Instance {
                    id: Id::from_bytes(id),
                    plan: PlanHash(plan),
                    lineage: LineageId(lineage),
                    owner: None,
                })?,
                Pattern(lineage, previous, hash) => writer.advance_pattern(
                    LineageId(lineage),
                    previous.map(PlanHash),
                    PlanHash(hash),
                )?,
                Projection(lineage, relation, indexes, rows) => {
                    let def = crate::kept::Definition {
                        key: crate::schema::RelationKey {
                            lineage: LineageId(lineage),
                            relation: commonfabric_core_ir::plan::RelationId(relation),
                        },
                        indexes,
                    };
                    let rows = rows
                        .into_iter()
                        .map(|(id, bytes)| crate::kept::Element::decode(Id::from_bytes(id), &bytes))
                        .collect::<Result<Vec<_>>>()?;
                    writer.publish_projection(&def, &rows)?;
                }
                Publication(audience, bytes, lock, time) => {
                    writer.replay_publication(audience, &bytes, lock.as_deref(), time)?
                }
                Release(bytes, pending, image) => {
                    if let Some(digest) = pending {
                        writer.db().execute(
                            "DELETE FROM pending_release_restore WHERE digest=?",
                            [digest],
                        )?;
                    }
                    let plan = commonfabric_core_ir::plan::decode_executable(&bytes)?;
                    let migration = image
                        .map(|image| {
                            crate::binding::ReleaseMigration::from_image(writer, &plan, image)
                        })
                        .transpose()?;
                    writer.install_release_schema(&plan, migration.as_ref())?;
                }
                Succession(_) => {}
                Save(row) => row.append(writer)?,
                Child(bytes) => {
                    writer.install_child(&commonfabric_core_ir::plan::decode_executable(&bytes)?)?
                }
                Admission(bound, through) => {
                    if crate::log::meta(writer.db(), "ingress_bound")? < bound {
                        writer.db().execute(
                            "INSERT OR REPLACE INTO meta VALUES ('ingress_bound', ?)",
                            [bound.to_le_bytes()],
                        )?;
                    }
                    if let Some(through) = through {
                        crate::events::record_limit(writer, batch, through)?;
                    }
                }
                Lease(person, id, step, time) => writer.replay_lease(person, id, &step, time)?,
                ExternalInstance(space, instance) => {
                    writer.bind_external_instance(crate::instances::ExternalInstance {
                        space,
                        instance: Id::from_bytes(instance),
                    })?
                }
                Bind(id, input, binding) => {
                    writer.rebind(Id::from_bytes(id), InputId(input), &binding)?
                }
                Remove(id) => writer.remove_owned(Id::from_bytes(id))?,
                Fork(id, base) => writer.fork_branch(id, base)?,
                Merge(id, step, outcome) => writer.record_merge_replay(id, step, &outcome)?,
                Discard(id) => writer.discard_branch(id)?,
                Delegation(id, bytes) => writer.store_delegation(self.space, id, bytes)?,
                Revocation(target, bytes) => writer.store_revocation(self.space, target, bytes)?,
                Follow(change) => writer.append_follow(writer.db(), *change)?,
            }
        }
        Ok(())
    }
}

pub(crate) struct Replay {
    pub key: Vec<u8>,
    pub overlay: EventOverlay,
    pub settle: Settlement<'static>,
    pub provenance: Option<Provenance>,
}

pub(crate) fn verify(batch: &BatchRecord) -> Result<()> {
    let invalid = || Error::Format("Invalid space replay digest");
    let Some(PlaneRecord::Space { digest, .. }) = batch.plane_records.last() else {
        return Err(invalid());
    };
    let mut checked = batch.clone();
    if let Some(PlaneRecord::Space { digest, .. }) = checked.plane_records.last_mut() {
        *digest = [0; 32];
    }
    if &content_hash(&checked.encode()?) != digest {
        return Err(invalid());
    }
    Ok(())
}

fn label_heads(db: &crate::binding::ReadOnlyDb<'_>) -> Result<[i64; 2]> {
    Ok(db.query("SELECT coalesce((SELECT max(id) FROM label_atoms),-1), coalesce((SELECT max(id) FROM label_dict),-1)", [], |r| Ok([r.get(0)?,r.get(1)?]))?[0])
}

// Class and atom numbers are append-only. A creator may have reserved
// them outside its batch, after the replay snapshot was taken.
pub(crate) fn label_suffix(
    source: &Snapshot<'_>,
    destination: &Store,
    end: [i64; 2],
) -> Result<impl FnOnce(&Writer<'_>) -> Result<()> + use<>> {
    let prior = label_heads(&destination.db())?;
    let mut suffix = Vec::new();
    for (i, table) in ["label_atoms", "label_dict"].into_iter().enumerate() {
        if end[i] <= prior[i] {
            continue;
        }
        let rows = source.db().query(
            &format!("SELECT * FROM {table} WHERE id>? AND id<=? ORDER BY id"),
            params![prior[i], end[i]],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )?;
        if rows.len() as i64 != end[i] - prior[i] {
            return Err(Error::Format("Incomplete replay label dictionary"));
        }
        suffix.push((table, rows));
    }
    Ok(move |writer: &Writer<'_>| {
        for (table, rows) in suffix {
            for (id, bytes) in rows {
                writer.db().execute(
                    &format!("INSERT INTO {table} VALUES (?,?)"),
                    params![id, bytes],
                )?;
            }
        }
        Ok(())
    })
}

pub(crate) fn load(
    source: &Snapshot<'_>,
    destination: &Store,
    batch: &BatchRecord,
) -> Result<Option<Replay>> {
    let mut records = batch
        .plane_records
        .iter()
        .filter(|r| matches!(r, PlaneRecord::Space { .. }));
    let Some(PlaneRecord::Space { record, .. }) = records.next() else {
        return Ok(None);
    };
    let invalid = || Error::Format("Invalid space replay record");
    let [event] = batch.events.as_slice() else {
        return Err(invalid());
    };
    let EventOutcome::Invocation { receipt, applied } = &event.outcome else {
        return Err(invalid());
    };
    if let Disposition::Committed { positions, .. } = &receipt.disposition {
        if !applied || positions.space != batch.header.space_position || positions.user.is_some() {
            return Err(invalid());
        }
    } else if *applied {
        return Err(invalid());
    }
    if records.next().is_some()
        || event.plan_hash != [0; 32]
        || event.target.len() != 36
        || event.random_seed != [0; 32]
        || !matches!(event.arguments.as_slice(), [arg] if arg.label == 0 && arg.value.len() == 32)
        || receipt.generation != batch.header.generation
        || event.signer_id.is_some() != event.signature.is_some()
    {
        return Err(invalid());
    }
    let key = receipt.event.clone().ok_or_else(invalid)?;
    verify(batch)?;
    let mut changes: Changes = rmp_serde::from_slice(record).map_err(|_| invalid())?;
    let signed_by = event
        .signer_id
        .map(|id| crate::signers::by_id(source, id)?.ok_or_else(invalid))
        .transpose()?;
    let signer = signed_by
        .as_ref()
        .map(commonfabric_core_identity::key_thumbprint);
    if signer != changes.signer {
        // An earlier build named the signer by the digest of its key's bytes.
        if signed_by.is_some_and(|key| changes.signer == Some(content_hash(&key))) {
            commonfabric_core_identity::warn_old_style("a replay record");
        }
        return Err(invalid());
    }
    let labels = label_suffix(source, destination, changes.labels)?;
    let mut overlay = EventOverlay::new(event.outcome.clone());
    overlay.rule_firings = std::mem::take(&mut changes.firings);
    overlay.outbox = std::mem::take(&mut changes.outbox);
    if !batch.prior_rows.is_empty() {
        // History operations on the reserved instance also write ordinary rows.
        // Rewind later batches before reading their post-images.
        let keys: std::collections::BTreeSet<_> =
            batch.prior_rows.iter().map(|c| c.relation).collect();
        let mut rows = crate::log::rebuild_at_batch(
            source,
            batch.header.generation,
            batch.header.batch,
            &keys.into_iter().collect::<Vec<_>>(),
        )?;
        for change in &batch.prior_rows {
            if let Some(row) = rows
                .get_mut(&change.relation)
                .and_then(|r| r.remove(&change.id))
            {
                overlay.upserts.push((change.relation, row));
            } else {
                overlay.deletes.push((change.relation, change.id));
            }
        }
    }
    Ok(Some(Replay {
        key,
        overlay,
        provenance: changes.provenance.clone(),
        settle: Box::new(move |writer, event, positions| {
            labels(writer)?;
            changes.apply(writer, positions.batch, event)
        }),
    }))
}
