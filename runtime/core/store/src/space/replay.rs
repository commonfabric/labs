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
}

impl Writer<'_> {
    pub(crate) fn record_space_change(&self, change: impl FnOnce() -> Mutation) {
        if let Some(changes) = self.space_changes.borrow_mut().as_mut() {
            changes.mutations.push(change());
        }
    }
}

impl Changes {
    pub(super) fn new(event: &SpaceEvent<'_>) -> Self {
        Self {
            space: event.space,
            signer: event.signer.map(|proof| content_hash(&proof.key)),
            provenance: event.provenance.cloned(),
            review_nonce: event.review.map(|r| r.nonce),
            mutations: vec![],
        }
    }

    pub(crate) fn seal(self, batch: &mut BatchRecord) -> Result<()> {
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

pub(crate) fn load(source: &Snapshot<'_>, batch: &BatchRecord) -> Result<Option<Replay>> {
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
    let EventOutcome::Invocation {
        receipt,
        applied: true,
    } = &event.outcome
    else {
        return Err(invalid());
    };
    let Disposition::Committed { positions, .. } = &receipt.disposition else {
        return Err(invalid());
    };
    if records.next().is_some()
        || event.plan_hash != [0; 32]
        || event.target.len() != 36
        || event.random_seed != [0; 32]
        || !matches!(event.arguments.as_slice(), [arg] if arg.label == 0 && arg.value.len() == 32)
        || receipt.generation != batch.header.generation
        || positions.space != batch.header.space_position
        || positions.user.is_some()
        || event.signer_id.is_some() != event.signature.is_some()
    {
        return Err(invalid());
    }
    let key = receipt.event.clone().ok_or_else(invalid)?;
    verify(batch)?;
    let changes: Changes = rmp_serde::from_slice(record).map_err(|_| invalid())?;
    let signer = event
        .signer_id
        .map(|id| {
            crate::signers::by_id(source, id)?
                .map(|key| content_hash(&key))
                .ok_or_else(invalid)
        })
        .transpose()?;
    if signer != changes.signer {
        return Err(invalid());
    }
    let mut overlay = EventOverlay::new(event.outcome.clone());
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
            changes.apply(writer, positions.batch, event)
        }),
    }))
}
