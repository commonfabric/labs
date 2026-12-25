//! Executes a stored view or equality prefix at the source's durable head.

use std::{collections::BTreeMap, rc::Rc};

use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityPattern, LabelDictionary, TimedLabel, make_principal,
};
use commonfabric_core_store::{
    binding::{Row, Snapshot, Window, Work},
    image::FieldKind,
    labels::{GrantId, LabelPosition, LabelStore},
    schema::{Index, RelationKey, key::Kind},
    sequencer::SpacePositions,
    two_commit::{Space, SpaceId},
};

use super::{bind, transfer, translate};
use crate::{
    Datum, Refusal, Value, VerifiedPlan, World,
    availability::{Outcome, Reason, Unavailable},
    cfc, client,
    eval::{Evaluator, OutputRow, QueryOutput},
    instances::{FieldMap, Shape},
    runtime::QueryOrder,
};

/// A verified exported view and the optional equality prefix of its index.
/// The host binds the grant resource and space when installing the export.
pub struct Export<'a> {
    pub space: SpaceId,
    pub resource: [u8; 32],
    pub plan: &'a VerifiedPlan<'a>,
    pub view: ViewId,
    pub index: SearchIndexId,
    pub parameters: Vec<ParameterId>,
}

/// Authenticated identity and evidence supplied by the host on each read.
pub struct Viewer<'a> {
    pub user: &'a str,
    pub grant: GrantId,
    pub facts: &'a [Atom],
    pub now: u64,
    pub required: &'a BTreeMap<FieldId, Vec<IntegrityPattern>>,
}

/// The field map and index argument types survive for the installed plan's lifetime.
pub struct Binding<'a> {
    export: Export<'a>,
    fields: FieldMap,
    shape: Shape,
    relation: RelationId,
    columns: commonfabric_core_store::image::RelationColumnSpec,
    keys: Vec<(ParameterId, TypeId)>,
}

/// The result retains header and reference evidence apart from each field.
pub struct Read {
    pub output: QueryOutput,
    pub evidence: BTreeMap<Id, Evidence>,
    pub work: Work,
}

/// Source provenance and the separately translated label slots of one row.
pub struct Evidence {
    pub owner: [u8; 32],
    pub issuer: Option<[u8; 32]>,
    pub header: [TimedLabel; 5],
    pub references: BTreeMap<FieldId, [TimedLabel; 3]>,
}

impl<'a> Export<'a> {
    /// Checks the lock against the verified layout. An unindexed binding fails
    /// here, before any read could fall back to a table scan.
    pub fn bind(self, reader: &Shape) -> Result<Binding<'a>, Refusal> {
        let invalid = Refusal::InvalidInput;
        let plan = self.plan.executable();
        let output = plan.interface.outputs.get(&self.view).ok_or(invalid)?;
        let view = &plan.views[&self.view];
        let query = &plan.queries[&view.query];
        if !query.parameters.is_empty() || !query.guards.is_empty() {
            return Err(invalid);
        }
        // Only push a range into a materialized result or a verified direct
        // scan. A filter or projection can never be bypassed by naming its input.
        let relation = match view.kept {
            Some(relation) if !query.viewer_dependent => relation,
            None => match query.nodes.as_slice() {
                [
                    QueryNode {
                        operator: Operator::Scan { relation },
                        ..
                    },
                ] => *relation,
                _ => return Err(invalid),
            },
            _ => return Err(invalid),
        };
        let def = plan.relations.get(&relation).ok_or(invalid)?;
        let mut shape = Shape {
            allow_skip: query.row_set_mode == RowSetMode::Skip,
            ..Default::default()
        };
        let Some(IndexDef::Ordered { keys }) = def.indexes.get(&self.index) else {
            return Err(invalid);
        };
        let columns = client::storage_columns(plan, relation)?;
        let kind = |field: FieldId| match columns.fields.get(&field.0) {
            Some(FieldKind::Value(k)) => Ok(*k),
            Some(_) => Ok(Kind::Ref),
            None => Err(invalid),
        };
        if def.scope != Scope::PerSpace
            || (shape.allow_skip && !def.allow_skip)
            || self.parameters.len() > keys.len()
        {
            return Err(invalid);
        }
        for f in output.fields.values() {
            let column = crate::instances::Field {
                kind: kind(f.field)?,
                optional: f.ty.optional
                    || matches!(plan.types[f.ty.ty.0 as usize], TypeDef::Optional { .. }),
                name: Some(f.name.clone()),
            };
            if shape.fields.insert(f.field, column).is_some() {
                return Err(invalid);
            }
        }
        let keys = self
            .parameters
            .iter()
            .zip(keys)
            .map(|(&arg, k)| {
                let OrderColumn::Field { field } = k.column else {
                    return Err(invalid);
                };
                if !shape.fields.contains_key(&field)
                    || shape.parameters.insert(arg, kind(field)?).is_some()
                {
                    return Err(invalid);
                }
                Ok((arg, def.fields[&field].ty.ty))
            })
            .collect::<Result<_, _>>()?;
        let fields = bind(reader, &shape)?;
        Ok(Binding {
            export: self,
            shape,
            relation,
            columns,
            fields,
            keys,
        })
    }
}

/// Source resolution distinguishes an authoritative refusal from an offline host.
pub enum Source<'a> {
    Loaded(&'a Space<'a>),
    Refused,
    Syncing,
}

impl Binding<'_> {
    /// Returns the permanent identifiers resolved across the two locks.
    pub fn fields(&self) -> &FieldMap {
        &self.fields
    }

    /// Projects one stored reference for this reader at the source's durable head.
    /// The local key is kept out of scans and grants no authority to write.
    pub fn project_reference(
        &self,
        source: Source<'_>,
        viewer: &Viewer<'_>,
        target: Id,
        local: crate::RowKey,
        world: &mut World,
        labels: &mut LabelDictionary,
    ) -> Result<(), Refusal> {
        if world.rows.contains_key(&local) {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        let refusal = Unavailable {
            reason: Reason::Refused,
            label: labels.public(),
        };
        let outcome = match source {
            Source::Refused => Err(refusal),
            Source::Syncing => Err(Unavailable {
                reason: Reason::Syncing,
                label: labels.public(),
            }),
            Source::Loaded(space) => self
                .read_at(
                    Some(space),
                    space.durable(),
                    viewer,
                    &BTreeMap::new(),
                    Some(target),
                    labels,
                )
                .and_then(|read| {
                    let output = read
                        .output
                        .rows
                        .into_iter()
                        .find(|row| row.id == target)
                        .ok_or_else(|| refusal.clone())?;
                    let fields = output
                        .fields()
                        .map_err(|_| refusal.clone())?
                        .iter()
                        .map(|(&id, v)| (FieldId(id), v.clone()))
                        .collect();
                    let header = &read.evidence[&target].header;
                    let existence = labels
                        .join_ids(&output.record.label, &header[4])
                        .map_err(|_| refusal)?;
                    Ok(crate::Row { fields, existence })
                }),
        };
        let mut read = crate::runtime::ReferenceRead::new(viewer.user.into(), outcome);
        if let Source::Loaded(space) = source
            && space.id() == self.export.space
            && space
                .store()
                .space_genesis()
                .is_ok_and(|genesis| genesis.is_none_or(|g| g.space_id == self.export.space))
            && space.store().admin_changes(0).is_ok_and(|changes| {
                !changes.iter().any(|(_, _, change)| {
                    matches!(change, commonfabric_core_store::space::AdminChange::Delete)
                })
            })
            && let Ok(principal) = commonfabric_core_identity::parse_mldsa65_did(viewer.user)
        {
            read.role = crate::space_instance::role(
                space.store().members(),
                crate::space_instance::PrincipalId(principal),
                true,
            );
            if read.role.is_some_and(|r| r.can_read()) {
                read.members =
                    crate::runtime::MemberSnapshot::project(space.store(), viewer.user, labels)
                        .ok();
            }
        }
        world.references.insert(local, read);
        Ok(())
    }

    /// Borrows the single writer immutably through the entire snapshot.
    /// A different generation or position requires a new request.
    pub fn read(
        &self,
        source: Option<&Space<'_>>,
        position: &SpacePositions,
        viewer: &Viewer<'_>,
        args: &BTreeMap<ParameterId, Datum>,
        reader: &mut LabelDictionary,
    ) -> Outcome<Read> {
        self.read_at(source, position, viewer, args, None, reader)
    }

    fn read_at(
        &self,
        source: Option<&Space<'_>>,
        position: &SpacePositions,
        viewer: &Viewer<'_>,
        args: &BTreeMap<ParameterId, Datum>,
        target: Option<Id>,
        reader: &mut LabelDictionary,
    ) -> Outcome<Read> {
        let syncing = Unavailable {
            reason: Reason::Syncing,
            label: reader.public(),
        };
        let refused = Unavailable {
            reason: Reason::Refused,
            label: reader.public(),
        };
        let source = source
            .filter(|s| s.id() == self.export.space && s.durable() == position)
            .ok_or(syncing.clone())?;
        let store = source.store();
        if let Some(genesis) = store.space_genesis().map_err(|_| refused.clone())? {
            let principal = commonfabric_core_identity::parse_mldsa65_did(viewer.user)
                .map_err(|_| refused.clone())?;
            if genesis.space_id != self.export.space
                || !crate::space_instance::role(
                    store.members(),
                    crate::space_instance::PrincipalId(principal),
                    false,
                )
                .is_some_and(|role| role.can_read())
                || store
                    .admin_changes(0)
                    .map_err(|_| refused.clone())?
                    .iter()
                    .any(|(_, _, change)| {
                        matches!(change, commonfabric_core_store::space::AdminChange::Delete)
                    })
            {
                return Err(refused);
            }
        }
        source
            .store()
            .check_layout(self.export.plan.executable())
            .map_err(|_| refused.clone())?;
        let identity = source
            .store()
            .space_identity()
            .map_err(|_| syncing.clone())?;
        let mut connection = source.store().reader().map_err(|_| syncing.clone())?;
        let (output, evidence) = connection
            .read(|snapshot| Ok(self.execute(snapshot, &identity, viewer, args, target, reader)))
            .map_err(|_| syncing)?
            .map_err(|_| refused)?;
        Ok(Read {
            output,
            evidence,
            work: connection.take_work(),
        })
    }

    fn execute(
        &self,
        snapshot: &Snapshot<'_>,
        identity: &SpaceIdentity,
        viewer: &Viewer<'_>,
        args: &BTreeMap<ParameterId, Datum>,
        target: Option<Id>,
        reader: &mut LabelDictionary,
    ) -> Result<(QueryOutput, BTreeMap<Id, Evidence>), Refusal> {
        let denied = Refusal::Refused;
        let mut labels = LabelStore::load(snapshot).map_err(|_| denied)?;
        let user = Atom::User(viewer.user.into());
        let grant = labels.grant(&viewer.grant).ok_or(denied)?;
        if grant.grantee != user
            || grant.kind != "read"
            || grant.resource != self.export.resource
            || grant.deadline.is_some_and(|t| viewer.now >= t.0)
            || args.len() != self.keys.len()
        {
            return Err(denied);
        }
        let mut facts = viewer.facts.to_vec();
        facts.push(user);
        let principal = make_principal(viewer.now, &facts);
        let clearance = Clearance::new(&principal, &[], labels.position());
        let mut local = LabelDictionary::new();
        let plan = self.export.plan.executable();
        let relation = RelationKey {
            lineage: plan.header.lineage,
            relation: self.relation,
        };
        let index = Index::Declared(self.export.index.0);
        let now = i64::try_from(viewer.now).map_err(|_| denied)?;
        local
            .advance_positions(labels.position())
            .map_err(|_| denied)?;
        let mut policy = client::BrowserPolicy {
            time: viewer.now,
            position: labels.position(),
            ..Default::default()
        };
        policy.access.facts = facts.clone();
        let mut world = World::default();
        cfc::resolve(plan, &policy, &BTreeMap::new(), &mut local, &mut world)?;
        let mut existence = cfc::membership(&world, relation.relation, &mut local)?;
        let session = cfc::Session::authenticated(
            viewer.user.into(),
            local.public(),
            clearance.clone(),
            vec![],
            vec![],
            now,
        );
        let inputs = BTreeMap::new();
        let authority = BTreeMap::new();
        let evaluator = Evaluator::new(
            self.export.plan,
            &world,
            &session,
            identity,
            &inputs,
            &authority,
        );
        let view = &plan.views[&self.export.view];
        let output = &plan.interface.outputs[&self.export.view];
        for expr in [&view.label, &output.label] {
            let label = evaluator.view_label(expr, view.query, &[], &mut local)?;
            existence = local.join_ids(&existence, &label).map_err(|_| denied)?;
        }
        // Index membership and order are observable even if the reader
        // leaves the filter or sort key out of its projection.
        let IndexDef::Ordered { keys } =
            &plan.relations[&self.relation].indexes[&self.export.index]
        else {
            return Err(denied);
        };
        for key in keys {
            if let OrderColumn::Field { field } = key.column {
                let declared = world
                    .field_labels
                    .get(&(self.relation, field))
                    .ok_or(denied)?;
                existence = local.join_ids(&existence, declared).map_err(|_| denied)?;
            }
        }
        let mut prefix = Vec::new();
        for &(id, ty) in &self.keys {
            let value = transfer(args.get(&id).ok_or(denied)?, reader, &mut local)?;
            let mut parts = vec![&value];
            while let Some(part) = parts.pop() {
                existence = local
                    .join_ids(&existence, &part.label)
                    .map_err(|_| denied)?;
                parts.extend(part.children());
            }
            prefix.push(Some(client::encode_field(plan, ty, &value)?));
        }
        if local.can_access_id(&clearance, &existence) != Ok(true) {
            return Err(denied);
        }
        // A reference observes one target. A strict export over a range
        // also observes the membership of every class in that range.
        let selected = if let Some(id) = target {
            let row = snapshot
                .get(relation, id.as_bytes())
                .map_err(|_| denied)?
                .ok_or(denied)?;
            let class = *row.visibility.get(&index).ok_or(denied)?;
            let visibility = class_label(&labels, class, &mut local)?;
            if local.can_access_id(&clearance, &visibility) != Ok(true) {
                return Err(denied);
            }
            existence = local
                .join_ids(&existence, &visibility)
                .map_err(|_| denied)?;
            vec![row]
        } else {
            let mut matches = Vec::new();
            for class in snapshot
                .live_classes(relation, index, now)
                .map_err(|_| denied)?
            {
                let label = class_label(&labels, class, &mut local)?;
                if local.can_access_id(&clearance, &label) != Ok(true) {
                    if self.shape.allow_skip {
                        continue;
                    }
                    return Err(denied);
                }
                existence = local.join_ids(&existence, &label).map_err(|_| denied)?;
                let window = Window {
                    index,
                    class,
                    prefix: &prefix,
                    reverse: false,
                    limit: u32::MAX,
                };
                matches.extend(
                    snapshot
                        .ordered_page(relation, window, None)
                        .map_err(|_| denied)?,
                );
            }
            matches.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.id.cmp(&b.2.id)));
            matches.into_iter().map(|(_, _, row)| row).collect()
        };
        let mut rows = Vec::new();
        let mut evidence = BTreeMap::new();
        let existence = translate(&existence, &local, reader)?;
        for row in selected {
            if row.expiry.is_some_and(|t| t.0 < now) {
                continue;
            }
            let id = Id::from_bytes(row.id);
            let mut context = Projection {
                snapshot,
                relation,
                labels: &mut labels,
                reader: &mut local,
                clearance: &clearance,
                policy: &world,
            };
            let (fields, mut meta) = match context.project(self, row, viewer, &facts) {
                Err(Refusal::Refused) if self.shape.allow_skip => continue,
                other => other?,
            };
            for handle in meta
                .header
                .iter_mut()
                .chain(meta.references.values_mut().flatten())
            {
                *handle = translate(handle, &local, reader)?;
            }
            let fields = fields
                .into_iter()
                .map(|(id, value)| Ok((id, transfer(&value, &local, reader)?)))
                .collect::<Result<_, Refusal>>()?;
            let label = reader
                .join_ids(&existence, &meta.header[3])
                .map_err(|_| denied)?;
            evidence.insert(id, meta);
            rows.push(OutputRow {
                id,
                record: Datum::new(Value::Record(fields), label),
                order: Rc::new(QueryOrder::Ordinal(rows.len() as u64)),
            });
        }
        Ok((
            QueryOutput {
                rows,
                existence,
                cursors: BTreeMap::new(),
            },
            evidence,
        ))
    }
}

fn class_label(
    labels: &LabelStore,
    class: u32,
    local: &mut LabelDictionary,
) -> Result<TimedLabel, Refusal> {
    if class == 0 {
        return Ok(local.public());
    }
    translate(
        labels.label(class).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })?,
        labels.dictionary(),
        local,
    )
}

struct Projection<'a> {
    policy: &'a World,
    snapshot: &'a Snapshot<'a>,
    relation: RelationKey,
    labels: &'a mut LabelStore,
    reader: &'a mut LabelDictionary,
    clearance: &'a Clearance,
}

impl Projection<'_> {
    /// Checks all exported label positions in the source before re-interning.
    fn resolve(
        &mut self,
        row: &Row,
        pos: LabelPosition,
        class: u32,
    ) -> Result<TimedLabel, Refusal> {
        if class == 0 {
            return Ok(self.reader.public());
        }
        let label = self
            .labels
            .row_label(self.snapshot, self.relation, row, pos)
            .map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
        let source = self.labels.dictionary();
        if !self.clearance.allows(source.resolve(&label).map_err(|_| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })?) {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        translate(&label, source, self.reader)
    }

    fn project(
        &mut self,
        binding: &Binding<'_>,
        mut row: Row,
        viewer: &Viewer<'_>,
        facts: &[Atom],
    ) -> Result<(BTreeMap<u32, Datum>, Evidence), Refusal> {
        use LabelPosition::*;
        let plan = binding.export.plan.executable();
        let relation = self.relation.relation;
        let l = row.labels;
        let mut meta = Evidence {
            owner: row.owner,
            issuer: row.issuer,
            header: [
                self.resolve(&row, RowDeclared, l.declared)?,
                self.resolve(&row, RowDerived, l.derived)?,
                self.resolve(&row, RowIntegrity, l.integrity)?,
                self.resolve(&row, RowExistence, l.existence)?,
                self.resolve(&row, RowLink, l.link)?,
            ],
            references: BTreeMap::new(),
        };
        let mut classes = BTreeMap::new();
        let mut references = BTreeMap::new();
        let columns = &binding.columns;
        let mut selected = BTreeMap::new();
        for (&local, &remote) in &binding.fields {
            let f = remote.0;
            let label = match row.field_labels.get(&f) {
                Some(&class) => self.resolve(&row, Field(f), class)?,
                None => meta.header[1].clone(),
            };
            if let Some(r) = row.reference_labels.get(&f) {
                meta.references.insert(
                    local,
                    [
                        self.resolve(&row, RefLink(f), r.link)?,
                        self.resolve(&row, RefSupplier(f), r.supplier)?,
                        self.resolve(&row, RefRequirement(f), r.requirement)?,
                    ],
                );
            }
            if let (
                Some(FieldKind::Ref(target)),
                Some(commonfabric_core_store::schema::Value::Ref(id)),
            ) = (columns.fields.get(&f), row.fields.get(&f))
            {
                references.insert(*id, target.relation);
            }
            let required = viewer.required.get(&local).map_or(&[][..], Vec::as_slice);
            let clearance = Clearance::new(
                &make_principal(viewer.now, facts),
                required,
                self.labels.position(),
            );
            if !clearance.allows(self.reader.resolve(&label).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?) {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            // Each slot gets a separate handle even when two deadlines share a class.
            let slot = u32::try_from(classes.len() + 1).map_err(|_| Refusal::Limit)?;
            classes.insert(slot, label);
            selected.insert(f, slot);
        }
        row.fields.retain(|id, _| selected.contains_key(id));
        row.field_labels = selected;
        row.labels = Default::default();
        let mut world = World::default();
        client::update_rows(
            &mut world,
            &client::BrowserPolicy {
                time: viewer.now,
                ..Default::default()
            },
            plan,
            vec![client::ConfirmedRow {
                relation,
                row: row.into(),
            }],
            &classes,
            &self.reader.public(),
            &references,
        )?;
        let mut decoded = world
            .rows
            .pop_first()
            .ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?
            .1
            .fields;
        let fields = binding
            .fields
            .iter()
            .map(|(&local, &remote)| {
                let mut value = decoded.remove(&remote).ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?;
                let ty = &plan.relations[&relation].fields[&remote].ty;
                let projected = cfc::project_field(
                    self.policy,
                    (relation, remote),
                    ty,
                    Some(&value),
                    self.reader,
                )?;
                // A policy floor constrains disclosure. The original field
                // remains the sole source of authorship evidence.
                if projected.label != value.label {
                    let conf = self.reader.resolve(&projected.label).map_err(|_| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    })?;
                    let actual = self.reader.resolve(&value.label).map_err(|_| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    })?;
                    let label = commonfabric_core_kernel::FactoredLabel::new(
                        commonfabric_core_kernel::Label {
                            confidentiality: conf.confidentiality().to_vec(),
                            integrity: actual.integrity().to_vec(),
                        },
                        conf.exchange_units().to_vec(),
                    )
                    .map_err(|_| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    })?;
                    value.label = self.reader.intern(label).map_err(|_| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    })?;
                }
                if (!binding.shape.fields[&remote].optional
                    && matches!(*value.value, Value::Undefined))
                    || !cfc::readable(&value, self.clearance, self.reader)
                        .map_err(|_| Refusal::Refused)?
                {
                    return Err(Refusal::Refused);
                }
                Ok((local.0, value))
            })
            .collect::<Result<_, _>>()?;
        Ok((fields, meta))
    }
}
