//! Runs a verified index binding against one durable SQLite snapshot.

use commonfabric_core_store::{
    binding::Work,
    labels::LabelStore,
    schema::{Index, RelationKey},
    sequencer::{ChangeWindow, index_change_floor, read_change_range},
    two_commit::Space,
};

use crate::{
    across::{Binding, Export, Viewer},
    availability::Reason,
    instances::Shape,
    mirror::{Delta, Edit, Lease, RepairRequest, Scope as Peer},
};

use super::*;

/// The source resolves these limits from the grant before issuing any lease.
/// The authenticated peer is supplied separately on every call.
pub struct LeasePolicy {
    pub id: Key,
    pub scope: Peer,
    pub ceiling: Evidence,
    pub lifetime_ms: u64,
    pub skew_allowance_ms: u64,
}

/// One authenticated subscription at the source's current clock reading.
#[derive(Clone, Copy)]
pub struct Subscription<'a> {
    pub policy: &'a LeasePolicy,
    pub peer: Key,
    pub now_ms: u64,
}

/// A provider's installed projection with the permanent identifiers from binding.
pub struct Stage<'a> {
    binding: Binding<'a>,
    space: Key,
    resource: Key,
    view: ViewId,
    relation: RelationKey,
    index: Index,
    plan: &'a ExecutablePlan,
    parameters: BTreeMap<ParameterId, FieldType>,
    fields: BTreeMap<FieldId, FieldType>,
}

impl<'a> Stage<'a> {
    /// Binds the requested projection once. A missing ordered index fails here.
    pub fn bind(export: Export<'a>, projection: &Shape) -> Outcome<Self> {
        let plan = export.plan.executable();
        let view = export.view;
        let space = export.space;
        let resource = export.resource;
        let index = export.index;
        let args = export.parameters.clone();
        let binding = export.bind(projection).map_err(|_| Failure::Refusal)?;
        let def = &plan.views[&view];
        let relation = match def.kept {
            Some(id) => id,
            None => match plan.queries[&def.query].nodes[0].operator {
                Operator::Scan { relation } => relation,
                _ => return Err(Failure::Refusal),
            },
        };
        let key = RelationKey {
            lineage: plan.header.lineage,
            relation,
        };
        let relation = &plan.relations[&relation];
        let IndexDef::Ordered { keys } = &relation.indexes[&index] else {
            return Err(Failure::Refusal);
        };
        let parameters = args
            .into_iter()
            .zip(keys)
            .map(|(id, key)| {
                let OrderColumn::Field { field } = key.column else {
                    return Err(Failure::Refusal);
                };
                Ok((id, relation.fields[&field].ty.clone()))
            })
            .collect::<Outcome<_>>()?;
        let fields = binding
            .fields()
            .iter()
            .map(|(&id, remote)| (id, relation.fields[remote].ty.clone()))
            .collect();
        Ok(Self {
            binding,
            space,
            resource,
            view,
            plan,
            parameters,
            fields,
            relation: key,
            index: Index::Declared(index.0),
        })
    }

    /// Checks the proof-derived viewer independently of the requested handle.
    /// Work counts stay at the source. Only the bounded result is encoded.
    pub fn execute(
        stage: Option<&Self>,
        source: Option<&Space<'_>>,
        request: &RemoteStageRequest,
        viewer: &Viewer<'_>,
    ) -> Outcome<(RemoteStageResponse, Work)> {
        let stage = stage
            .filter(|s| s.space == request.source_space && s.view == request.export_view)
            .ok_or(Failure::Unavailable(Missing::Binding))?;
        let source = source
            .filter(|s| s.id() == stage.space)
            .ok_or(Failure::Refusal)?;
        let pos = source.durable();
        if request.generation != pos.generation {
            return Err(Failure::Unavailable(Missing::Generation));
        }
        if viewer.grant != request.viewer_clearance
            || !stage.fields.keys().eq(request.projected_fields.iter())
            || !stage.parameters.keys().eq(request.parameters.keys())
        {
            return Err(Failure::Refusal);
        }
        let mut labels = LabelDictionary::new();
        let args = request
            .parameters
            .iter()
            .map(|(&id, field)| {
                Ok((
                    id,
                    field.restore(stage.plan, &stage.parameters[&id], &mut labels)?,
                ))
            })
            .collect::<Outcome<_>>()?;
        let read = stage
            .binding
            .read(Some(source), pos, viewer, &args, &mut labels)
            .map_err(|err| match err.reason {
                Reason::Syncing => Failure::Unavailable(Missing::Unreachable),
                _ => Failure::Refusal,
            })?;
        let label = |l: &TimedLabel| resolve(&labels, l);
        let mut rows = Vec::new();
        // Strict row-set checks cover the entire predicate, including matches
        // outside the requested window. Windowing precedes transfer.
        for row in read.output.rows.into_iter().take(request.window as usize) {
            let meta = &read.evidence[&row.id];
            let mut fields = BTreeMap::new();
            for (&id, ty) in &stage.fields {
                fields.insert(
                    id,
                    RemoteField::pack(
                        stage.plan,
                        ty,
                        row.field(id).map_err(|_| Failure::Refusal)?,
                        &labels,
                    )?,
                );
            }
            let [a, b, c, d, e] = &meta.header;
            rows.push(RemoteRow {
                id: row.id,
                owner: meta.owner,
                issuer: meta.issuer,
                header: [label(a)?, label(b)?, label(c)?, label(d)?, label(e)?],
                label: label(&row.record.label)?,
                references: meta
                    .references
                    .iter()
                    .map(|(&id, [a, b, c])| Ok((id, [label(a)?, label(b)?, label(c)?])))
                    .collect::<Outcome<_>>()?,
                fields,
            });
        }
        Ok((
            RemoteStageResponse {
                projection: commonfabric_core_ir::bundle::content_hash(&request.encode()?),
                source_space: stage.space,
                resource: stage.resource,
                viewer_clearance: viewer.grant,
                rows,
                labels: label(&read.output.existence)?,
                source_position: pos.space_position,
                generation: pos.generation,
            },
            read.work,
        ))
    }
}

impl Stage<'_> {
    /// Produces the statement to sign. Both the viewer's grant and the peer
    /// must match. A row expiry or grant deadline can shorten the lease.
    pub fn issue(
        &self,
        source: &Space<'_>,
        request: &RemoteStageRequest,
        viewer: &Viewer<'_>,
        subscription: Subscription<'_>,
    ) -> Outcome<(Lease, RemoteStageResponse)> {
        let Subscription {
            policy,
            peer,
            now_ms,
        } = subscription;
        if policy.scope.grantee != peer
            || policy.scope.resource != self.resource
            || policy.scope.grant != viewer.grant
            || now_ms / 1000 != viewer.now
        {
            return Err(Failure::Refusal);
        }
        let (image, _) = Self::execute(Some(self), Some(source), request, viewer)?;
        let now = i64::try_from(viewer.now).map_err(|_| Failure::Refusal)?;
        let expiry = source
            .store()
            .reader()
            .and_then(|mut connection| {
                connection
                    .read(|snapshot| snapshot.next_expiry(self.relation, now.saturating_sub(1)))
            })
            .map_err(|_| Failure::Unavailable(Missing::Unreachable))?;
        let labels = LabelStore::open(source.store()).map_err(|_| Failure::Refusal)?;
        let grant = labels.grant(&viewer.grant).ok_or(Failure::Refusal)?;
        let mut expires_at_ms = now_ms
            .checked_add(policy.lifetime_ms)
            .ok_or(Failure::Refusal)?;
        for deadline in grant
            .deadline
            .into_iter()
            .chain(expiry.map(|t| commonfabric_core_store::TimestampSecs(t as u64 + 1)))
        {
            expires_at_ms = expires_at_ms.min(deadline.millis());
        }
        if expires_at_ms <= now_ms {
            return Err(Failure::Unavailable(Missing::Lease));
        }
        let lease = Lease {
            id: policy.id,
            source_space: self.space,
            generation: image.generation,
            grantee: peer,
            resource: self.resource,
            grant: grant.id,
            projection: image.projection,
            ceiling: policy.ceiling.clone(),
            issued_at_ms: now_ms,
            expires_at_ms,
            skew_allowance_ms: policy.skew_allowance_ms,
            position: image.source_position,
        };
        lease.check(&image.labels, &image.rows)?;
        Ok((lease, image))
    }

    /// Rechecks the grant at the durable head and uses the change index to
    /// identify replacements. Current membership accounts for departed classes,
    /// removals and rows entering a bounded window. A trimmed index forces a refill.
    pub fn changes(
        &self,
        source: &Space<'_>,
        request: &RemoteStageRequest,
        viewer: &Viewer<'_>,
        gap: &RepairRequest,
        subscription: Subscription<'_>,
    ) -> Outcome<Delta<Lease>> {
        if gap.lease != subscription.policy.id
            || gap.after.source_space != self.space
            || gap.after.generation != request.generation
            || gap.after.mirror_position >= gap.through
            || source.durable().space_position < gap.through
        {
            return Err(Failure::Refusal);
        }
        let (lease, image) = self.issue(source, request, viewer, subscription)?;
        if gap.projection != image.projection {
            return Err(Failure::Refusal);
        }
        let after = gap.after.mirror_position;
        let now = i64::try_from(viewer.now).map_err(|_| Failure::Refusal)?;
        let changed = source
            .store()
            .reader()
            .and_then(|mut connection| {
                connection.read(|snapshot| {
                    if after < index_change_floor(snapshot, self.relation, self.index, 0)? {
                        return Ok(None);
                    }
                    let mut ids = BTreeSet::new();
                    for visibility in snapshot.live_classes(self.relation, self.index, now)? {
                        let window = ChangeWindow {
                            index: self.index,
                            partition: 0,
                            visibility,
                            lower: &[],
                            upper: &[],
                            after,
                        };
                        ids.extend(
                            read_change_range(snapshot, self.relation, window)?
                                .into_iter()
                                .map(|c| Id::from_bytes(c.id)),
                        );
                    }
                    Ok(Some(ids))
                })
            })
            .map_err(|_| Failure::Unavailable(Missing::Unreachable))?;
        let current: BTreeSet<_> = image.rows.iter().map(|row| row.id).collect();
        let mut edits = Vec::new();
        let mut retained = Vec::new();
        for &id in &gap.previous {
            if current.contains(&id) {
                retained.push(id);
            } else {
                edits.push(Edit::Remove(id));
            }
        }
        for (at, row) in image.rows.into_iter().enumerate() {
            if retained.get(at) != Some(&row.id)
                || changed.as_ref().is_none_or(|ids| ids.contains(&row.id))
            {
                if let Some(i) = retained.iter().position(|&id| id == row.id) {
                    retained.remove(i);
                }
                retained.insert(at, row.id);
                edits.push(Edit::Put {
                    at,
                    row: Box::new(row),
                });
            }
        }
        Ok(Delta {
            lease,
            from: after,
            labels: image.labels,
            edits,
        })
    }
}
