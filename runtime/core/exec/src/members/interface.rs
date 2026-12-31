//! Maintains viewer-independent projections and reads their ordered windows.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Clearance, LabelDictionary, TimedLabel};
use commonfabric_core_store::{
    binding::{Error, Reader, Result, Snapshot, Store, Writer},
    instances::{InterfaceCell, InterfaceRow, Labeled, Terminal},
};

use super::{Collection, Member};
use crate::{
    InstalledPlan, VerifiedPlan,
    availability::{Outcome, Reason, Unavailable},
    eval::invalidation::Interest,
    instances::{FieldMap, Shape},
    pattern_refs::output_shape,
};

#[derive(Default, Debug, Clone, Copy, Eq, PartialEq)]
pub struct Work {
    pub plans_loaded: usize,
    pub plan_evals: usize,
    pub rows_read: usize,
}

/// A space-local bounded cache. Only execution and explicit mounts look up code.
pub struct Plans<F> {
    fetch: F,
    capacity: usize,
    cache: BTreeMap<PlanHash, InstalledPlan>,
    pub work: Work,
}

pub type ReaderPlans = Plans<Box<dyn FnMut(PlanHash) -> Result<Option<Vec<u8>>>>>;

pub fn from_reader(mut reader: Reader, capacity: usize) -> ReaderPlans {
    Plans::new(
        capacity,
        Box::new(move |hash| reader.read(|s| s.plan_bytes(hash))),
    )
}

impl<F: FnMut(PlanHash) -> Result<Option<Vec<u8>>>> Plans<F> {
    pub fn new(capacity: usize, fetch: F) -> Self {
        Self {
            fetch,
            capacity: capacity.max(1),
            cache: BTreeMap::new(),
            work: Work::default(),
        }
    }

    pub fn available(&mut self, hash: PlanHash) -> Result<bool> {
        if !self.cache.contains_key(&hash) {
            self.work.plans_loaded += 1;
            let Some(bytes) = (self.fetch)(hash)? else {
                return Ok(false);
            };
            let plan = InstalledPlan::install(&bytes, hash)
                .map_err(|_| Error::Format("Invalid member plan"))?;
            if self.cache.len() == self.capacity {
                self.cache.pop_first();
            }
            self.cache.insert(hash, plan);
        }
        Ok(true)
    }

    pub fn load(&mut self, hash: PlanHash) -> Result<&InstalledPlan> {
        if !self.available(hash)? {
            return Err(Error::Format("Missing member plan"));
        }
        Ok(&self.cache[&hash])
    }

    pub fn run<T>(
        &mut self,
        hash: PlanHash,
        eval: impl FnOnce(&VerifiedPlan<'_>) -> Result<T>,
    ) -> Result<T> {
        self.load(hash)?;
        self.work.plan_evals += 1;
        eval(&self.cache[&hash].verified())
    }
}

/// A verified member's export at the writer's current position.
pub struct Projection {
    pub existence: u32,
    pub fields: BTreeMap<FieldId, ResultField>,
}

pub type ResultField = std::result::Result<Labeled, (u32, Reason)>;

/// The reader declares the union of its minimum and its shared view columns.
pub struct Interface {
    collection: Id,
    view: ViewId,
    shape: Shape,
    pending: BTreeSet<(Id, FieldId)>,
    searches: Vec<super::SearchSite>,
}

/// A successful transaction publishes transient reasons to the active space.
#[must_use]
pub struct Refresh {
    occurrence: Id,
    pending: Vec<FieldId>,
}

impl Interface {
    pub fn new(collection: Id, view: ViewId, mut minimum: Shape, selected: Shape) -> Result<Self> {
        minimum.allow_skip |= selected.allow_skip;
        for (id, field) in selected.fields {
            if let Some(previous) = minimum.fields.insert(id, field.clone())
                && field != previous
            {
                return Err(Error::Format("Conflicting interface columns"));
            }
        }
        if minimum.fields.is_empty()
            || !selected.parameters.is_empty()
            || !minimum.parameters.is_empty()
        {
            return Err(Error::Format("Expected a nonempty member projection"));
        }
        Ok(Self {
            collection,
            view,
            shape: minimum,
            pending: BTreeSet::new(),
            searches: vec![],
        })
    }

    /// Binds a declared site before populating or reopening the relation.
    pub fn search(&mut self, site: super::SearchSite) -> Result<()> {
        if !self.shape.fields.contains_key(&site.field) {
            return Err(Error::Format("Unmaterialized search field"));
        }
        self.searches.push(site);
        Ok(())
    }

    fn index(
        &self,
        writer: &Writer<'_>,
        occurrence: Id,
        next: Option<&InterfaceRow>,
    ) -> Result<()> {
        if !self.searches.is_empty() {
            let old = writer.interface_row(self.collection, occurrence)?;
            for site in &self.searches {
                site.change(writer, occurrence, old.as_ref(), next)?;
            }
        }
        Ok(())
    }

    /// Evaluates only the edited member, after its source writes and before commit.
    pub fn maintain<F: FnMut(PlanHash) -> Result<Option<Vec<u8>>>>(
        &self,
        writer: &Writer<'_>,
        occurrence: Id,
        member: Member,
        plans: &mut Plans<F>,
        evaluate: impl FnOnce(&VerifiedPlan<'_>, ViewId, Id, &FieldMap) -> Result<Projection>,
    ) -> Result<Refresh> {
        plans.run(member.plan, |verified| {
            let plan = verified.executable();
            let exports = output_shape(plan, self.view)?;
            let map = self
                .shape
                .bind(&exports)
                .map_err(|_| Error::Format("Incompatible member"))?;
            let view = &plan.views[&self.view];
            let query = &plan.queries[&view.query];
            let mut inputs = BTreeSet::new();
            for input in view.inputs.iter().chain(&query.inputs) {
                match input {
                    ViewInput::Relation { relation }
                    | ViewInput::BindingRelation { relation, .. }
                    | ViewInput::NextExpiry { relation } => {
                        inputs.insert(*relation);
                    }
                    ViewInput::ThroughField { field, target } => {
                        inputs.extend([field.relation, *target]);
                    }
                    ViewInput::Override { field } => {
                        inputs.insert(field.relation);
                    }
                    ViewInput::Viewer => return Err(Error::Format("Viewer-dependent interface")),
                    _ => {}
                }
            }
            if query.viewer_dependent
                || inputs.iter().any(|r| {
                    plan.relations
                        .get(r)
                        .is_some_and(|d| d.scope != Scope::PerSpace)
                })
            {
                return Err(Error::Format("Viewer-dependent interface"));
            }
            let mut projection = evaluate(verified, self.view, member.instance, &map)?;
            let mut pending = vec![];
            let mut fields = BTreeMap::new();
            for (&local, remote) in &map {
                let cell = match projection
                    .fields
                    .remove(remote)
                    .ok_or(Error::Format("Incomplete member projection"))?
                {
                    Ok(value) => InterfaceCell::Value(value),
                    Err((label, reason)) => InterfaceCell::Mark {
                        label,
                        terminal: match reason {
                            Reason::Refused => Some(Terminal::Refused),
                            Reason::Error { kind, message } => {
                                Some(Terminal::Error { kind, message })
                            }
                            Reason::Obsolete { guidance } => Some(Terminal::Obsolete { guidance }),
                            Reason::Pending => {
                                pending.push(local);
                                None
                            }
                            Reason::Syncing => None,
                        },
                    },
                };
                fields.insert(local.0, cell);
            }
            let row = InterfaceRow {
                instance: *member.instance.as_bytes(),
                plan: member.plan.0,
                existence: projection.existence,
                allow_skip: exports.allow_skip,
                fields,
            };
            let kinds = self
                .shape
                .fields
                .iter()
                .map(|(&id, f)| (id, f.kind))
                .collect();
            self.index(writer, occurrence, Some(&row))?;
            let binding = commonfabric_core_store::instances::InterfaceBinding::View {
                view: self.view.0,
                columns: map
                    .iter()
                    .map(|(local, remote)| (local.0, remote.0))
                    .collect(),
            };
            writer.write_interface(
                self.collection,
                occurrence,
                &row,
                &kinds,
                &Vec::from_iter(inputs),
                (None, binding),
            )?;
            Ok(Refresh {
                occurrence,
                pending,
            })
        })
    }

    pub fn remove(&self, writer: &Writer<'_>, occurrence: Id) -> Result<Refresh> {
        self.index(writer, occurrence, None)?;
        writer.delete_interface(self.collection, occurrence)?;
        Ok(Refresh {
            occurrence,
            pending: vec![],
        })
    }

    /// Applies only changes returned from a successful space transaction.
    pub fn publish(&mut self, refresh: Refresh) {
        for field in self.shape.fields.keys() {
            self.pending.remove(&(refresh.occurrence, *field));
        }
        self.pending.extend(
            refresh
                .pending
                .into_iter()
                .map(|field| (refresh.occurrence, field)),
        );
    }

    pub fn commit<T>(
        &mut self,
        store: &mut Store,
        write: impl FnOnce(&Self, &Writer<'_>) -> Result<(T, Refresh)>,
    ) -> Result<T> {
        let (result, refresh) = store.write(|w| write(self, w))?;
        self.publish(refresh);
        Ok(result)
    }

    /// Extends the reader's own registration from the durable provider declarations.
    pub fn interests(
        &self,
        snapshot: &Snapshot<'_>,
        mut inputs: BTreeSet<ViewInput>,
    ) -> Result<Vec<Interest>> {
        inputs.extend(
            snapshot
                .interface_inputs(self.collection)?
                .into_iter()
                .map(|relation| ViewInput::Relation { relation }),
        );
        Ok(inputs.into_iter().map(Interest::Input).collect())
    }
}

pub struct Read<'a> {
    pub classes: &'a BTreeMap<u32, TimedLabel>,
    pub clearance: &'a Clearance,
    pub labels: &'a mut LabelDictionary,
    pub mode: RowSetMode,
    pub audit: &'a mut dyn FnMut(Id) -> Result<()>,
}

impl Read<'_> {
    fn visible(&mut self, class: u32) -> Result<bool> {
        let label = self
            .classes
            .get(&class)
            .ok_or(Error::Format("Unknown interface label"))?;
        self.labels
            .can_access_id(self.clearance, label)
            .map_err(|_| Error::Format("Invalid interface label"))
    }
}

/// Ordering and predicate columns determine membership before selection.
pub struct Window {
    pub order: FieldId,
    pub descending: bool,
    pub predicates: BTreeSet<FieldId>,
    pub limit: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Listing {
    pub occurrence: Id,
    pub member: Member,
    pub existence: u32,
    pub fields: BTreeMap<FieldId, ResultField>,
}

impl Interface {
    /// Reads the ordered relation alone. A predicate sees only declared keys.
    pub fn window(
        &self,
        snapshot: &Snapshot<'_>,
        access: &mut Read<'_>,
        window: &Window,
        work: &mut Work,
        mut matches: impl FnMut(&BTreeMap<FieldId, ResultField>) -> bool,
    ) -> Result<Vec<Listing>> {
        let mut keys = window.predicates.clone();
        keys.insert(window.order);
        for &field in &keys {
            if !self.shape.fields.contains_key(&field) {
                return Err(Error::Format("Unmaterialized ordering or predicate field"));
            }
            for (existence, label, skip) in snapshot.interface_classes(self.collection, field)? {
                if (!access.visible(existence)? || !access.visible(label)?)
                    && (!skip || access.mode == RowSetMode::Strict)
                {
                    return Err(Error::Format("Interface read refused"));
                }
            }
        }
        let mut rows = vec![];
        if window.limit == 0 {
            return Ok(rows);
        }
        snapshot.scan_interface(
            self.collection,
            window.order,
            window.descending,
            |occurrence, row| {
                work.rows_read += 1;
                let mut allowed = access.visible(row.existence)?;
                for field in &keys {
                    allowed &= access.visible(
                        row.fields
                            .get(&field.0)
                            .ok_or(Error::Format("Missing interface column"))?
                            .label(),
                    )?;
                }
                if !allowed {
                    (access.audit)(occurrence)?;
                    return Ok(true);
                }
                let mut fields = BTreeMap::new();
                for (id, cell) in row.fields {
                    let field = FieldId(id);
                    let value = if !access.visible(cell.label())? {
                        Err((row.existence, Reason::Refused))
                    } else {
                        match cell {
                            InterfaceCell::Value(v) => Ok(v),
                            InterfaceCell::Mark { label, terminal } => Err((
                                label,
                                match terminal {
                                    Some(Terminal::Refused) => Reason::Refused,
                                    Some(Terminal::Error { kind, message }) => {
                                        Reason::Error { kind, message }
                                    }
                                    Some(Terminal::Obsolete { guidance }) => {
                                        Reason::Obsolete { guidance }
                                    }
                                    None if self.pending.contains(&(occurrence, field)) => {
                                        Reason::Pending
                                    }
                                    None => Reason::Syncing,
                                },
                            )),
                        }
                    };
                    fields.insert(field, value);
                }
                if matches(&keys.iter().map(|&k| (k, fields[&k].clone())).collect()) {
                    rows.push(Listing {
                        occurrence,
                        member: Member {
                            instance: Id::from_bytes(row.instance),
                            plan: PlanHash(row.plan),
                        },
                        existence: row.existence,
                        fields,
                    });
                }
                Ok(rows.len() < window.limit)
            },
        )?;
        Ok(rows)
    }

    /// A shared selection never reaches the loader. Other columns use DATA-44.
    pub fn select<F: FnMut(PlanHash) -> Result<Option<Vec<u8>>>>(
        &self,
        rows: &[Listing],
        field: FieldId,
        access: &mut Read<'_>,
        plans: &mut Plans<F>,
        mut query: impl FnMut(
            &VerifiedPlan<'_>,
            FieldId,
            &[Id],
        ) -> Result<BTreeMap<Id, Outcome<Labeled>>>,
    ) -> Vec<Outcome<Labeled>> {
        let public = access.labels.public();
        let refused = || Unavailable {
            label: public.clone(),
            reason: Reason::Refused,
        };
        let results = if self.shape.fields.contains_key(&field) {
            rows.iter()
                .map(|r| match r.fields.get(&field) {
                    Some(Ok(value)) => Ok(value.clone()),
                    Some(Err((class, reason))) => Err(Unavailable {
                        label: access.classes.get(class).cloned().ok_or_else(refused)?,
                        reason: reason.clone(),
                    }),
                    None => Err(refused()),
                })
                .collect()
        } else {
            let empty = Shape::default();
            let mut group = Collection::new(empty.clone());
            for row in rows {
                if group.add(row.occurrence, row.member, &empty).is_err() {
                    return vec![Err(refused()); rows.len()];
                }
            }
            group.read(access.labels, |hash, _, ids| {
                plans
                    .run(hash, |p| query(p, field, ids))
                    .map_err(|_| refused())
            })
        };
        results
            .into_iter()
            .zip(rows)
            .map(|(result, row)| {
                if !access.visible(row.existence).is_ok_and(|v| v) {
                    return Err(refused());
                }
                match result {
                    Ok(value) if access.visible(value.label).is_ok_and(|v| v) => Ok(value),
                    Ok(_) => Err(refused()),
                    Err(unavailable) => Err(unavailable.deliver(access.clearance, access.labels)),
                }
            })
            .collect()
    }
}

impl Projection {
    /// Runs the verified view on one member's current world. The host interns
    /// the resulting labels in the same space as the derived relation.
    pub fn evaluate(
        evaluator: &crate::eval::Evaluator<'_>,
        view: ViewId,
        labels: &mut LabelDictionary,
        budget: u64,
        counters: &mut crate::eval::EvalCounters,
        mut class: impl FnMut(&TimedLabel) -> Result<u32>,
    ) -> Result<Self> {
        Self::evaluate_with(
            evaluator,
            view,
            labels,
            budget,
            counters,
            false,
            |_, label| class(label),
        )?
        .ok_or(Error::Format("Missing member projection"))
    }

    /// Resolves a direct binding in the authenticated source world. An omitted
    /// occurrence has no output label, so only public absence can be released.
    pub fn stored(
        evaluator: &crate::eval::Evaluator<'_>,
        labels: &mut LabelDictionary,
        classes: &commonfabric_core_store::labels::LabelStore,
        source: &commonfabric_core_store::instances::InterfaceSource,
        current: Option<&commonfabric_core_store::binding::Row>,
        row: &mut InterfaceRow,
    ) -> Result<bool> {
        let denied = || Error::Format("Unavailable stored member");
        let plan = evaluator.plan();
        let relation = RelationId(source.relation);
        let definition = plan.relations.get(&relation).ok_or_else(denied)?;
        if source.lineage != plan.header.lineage.0
            || definition.scope != Scope::PerSpace
            || source.columns.is_empty()
            || source.columns.keys().ne(row.fields.keys())
        {
            return Err(denied());
        }
        let shape = |id| classes.class_shape(id).ok_or_else(denied);
        let world = evaluator.world;
        let key = crate::RowKey {
            relation,
            id: Id::from_bytes(source.row),
        };
        let membership = crate::cfc::row_membership(world, &key, labels).map_err(|_| denied())?;
        let mut existence =
            shape(row.existence)?.join(labels.resolve(&membership).map_err(|_| denied())?);
        let Some(current) = current else {
            return if existence == Default::default() {
                Ok(false)
            } else {
                Err(denied())
            };
        };
        if current.partition != 0 || current.expiry.is_some() || current.id != source.row {
            return Err(denied());
        }
        existence = existence.join(shape(current.labels.existence)?);
        row.existence = classes.find_class(&existence).ok_or_else(denied)?;
        for (&field, &column) in &source.columns {
            let cell = row.fields.get_mut(&field).ok_or_else(denied)?;
            let key = FieldId(column);
            let ty = &definition.fields.get(&key).ok_or_else(denied)?.ty;
            let declared = world
                .field_labels
                .get(&(relation, key))
                .ok_or_else(denied)?;
            let physical = current
                .field_labels
                .get(&column)
                .copied()
                .unwrap_or(current.labels.derived);
            let stored = labels
                .intern(shape(physical)?.clone())
                .map_err(|_| denied())?;
            let effective = crate::cfc::project_label(world, ty, &stored, declared, labels)
                .map_err(|_| denied())?;
            let observed = labels
                .intern(existence.join(shape(cell.label())?))
                .map_err(|_| denied())?;
            let combined =
                crate::cfc::observe(labels, &effective, &observed).map_err(|_| denied())?;
            let label = classes
                .find_class(labels.resolve(&combined).map_err(|_| denied())?)
                .ok_or_else(denied)?;
            *cell = match current.fields.get(&column) {
                Some(value) => InterfaceCell::Value(Labeled {
                    value: value.clone(),
                    label,
                }),
                None => InterfaceCell::Mark {
                    label,
                    terminal: Some(Terminal::Refused),
                },
            };
        }
        Ok(true)
    }

    /// Recomputes the export with the same CFC checks as maintenance. Empty
    /// results can disappear only when the caller may observe their absence.
    pub fn reproject(
        evaluator: &crate::eval::Evaluator<'_>,
        view: ViewId,
        labels: &mut LabelDictionary,
        classes: &commonfabric_core_store::labels::LabelStore,
        columns: &BTreeMap<u32, u32>,
        row: &mut InterfaceRow,
    ) -> Result<bool> {
        let unavailable = || Error::Format("Unavailable branch member");
        let Some(mut current) = Self::evaluate_with(
            evaluator,
            view,
            labels,
            1_000_000,
            &mut Default::default(),
            true,
            |dictionary, label| {
                classes
                    .find_class(dictionary.resolve(label).map_err(|_| unavailable())?)
                    .ok_or_else(unavailable)
            },
        )?
        else {
            if classes.class_shape(row.existence) != labels.resolve(&labels.public()).ok() {
                return Err(unavailable());
            }
            return Ok(false);
        };
        let join = |old, new| {
            let a = classes.class_shape(old).ok_or_else(unavailable)?;
            let b = classes.class_shape(new).ok_or_else(unavailable)?;
            classes.find_class(&a.join(b)).ok_or_else(unavailable)
        };
        row.existence = join(row.existence, current.existence)?;
        if columns.is_empty() || columns.keys().ne(row.fields.keys()) {
            return Err(unavailable());
        }
        for (&local, &remote) in columns {
            let cell = row.fields.get_mut(&local).ok_or_else(unavailable)?;
            let mut value = current
                .fields
                .remove(&FieldId(remote))
                .ok_or_else(unavailable)?
                .map_err(|_| unavailable())?;
            let mut lookup = |id| {
                labels
                    .intern(classes.class_shape(id).ok_or_else(unavailable)?.clone())
                    .map_err(|_| unavailable())
            };
            let old = lookup(cell.label())?;
            let current = lookup(value.label)?;
            let label = crate::cfc::observe(labels, &current, &old).map_err(|_| unavailable())?;
            value.label = classes
                .find_class(labels.resolve(&label).map_err(|_| unavailable())?)
                .ok_or_else(unavailable)?;
            *cell = InterfaceCell::Value(value);
        }
        Ok(true)
    }

    fn evaluate_with(
        evaluator: &crate::eval::Evaluator<'_>,
        view: ViewId,
        labels: &mut LabelDictionary,
        budget: u64,
        counters: &mut crate::eval::EvalCounters,
        branch: bool,
        mut class: impl FnMut(&LabelDictionary, &TimedLabel) -> Result<u32>,
    ) -> Result<Option<Self>> {
        let plan = evaluator.plan();
        let export = plan
            .interface
            .outputs
            .get(&view)
            .ok_or(Error::Format("Missing member export"))?;
        let output =
            evaluator.available_query(plan.views[&view].query, &[], labels, budget, counters);
        let join = |labels: &mut LabelDictionary, left: &TimedLabel, right: &TimedLabel| {
            labels
                .join_ids(left, right)
                .map_err(|_| Error::Format("Invalid member label"))
        };
        let (existence, row) = match output {
            Err(_) if branch => return Err(Error::Format("Branch member query failed")),
            Err(reason) => (reason.label.clone(), Err(reason.reason)),
            Ok(mut output) => match output.rows.len() {
                0 if branch && output.existence == labels.public() => return Ok(None),
                0 => (output.existence, Err(Reason::Syncing)),
                1 => {
                    let row = output.rows.pop().unwrap();
                    (join(labels, &output.existence, &row.record.label)?, Ok(row))
                }
                _ => return Err(Error::Format("Member view returned multiple rows")),
            },
        };
        let mut fields = BTreeMap::new();
        for column in export.fields.values() {
            let field = column.field;
            let result = match &row {
                Err(reason) => Err((class(labels, &existence)?, reason.clone())),
                Ok(row) => {
                    let value = row
                        .field(field)
                        .map_err(|_| Error::Format("Missing exported field"))?;
                    let mut label = existence.clone();
                    let mut pending = value.children().collect::<Vec<_>>();
                    while let Some(part) = pending.pop() {
                        label = join(labels, &label, &part.label)?;
                        pending.extend(part.children());
                    }
                    let label = crate::cfc::observe(labels, &value.label, &label)
                        .map_err(|_| Error::Format("Invalid member label"))?;
                    let label = class(labels, &label)?;
                    if let Some(reason) = value.reason() {
                        Err((label, reason.into()))
                    } else {
                        let value = crate::client::encode_field(plan, column.ty.ty, value)
                            .map_err(|_| Error::Format("Invalid exported field"))?;
                        Ok(Labeled { value, label })
                    }
                }
            };
            fields.insert(field, result);
        }
        Ok(Some(Self {
            existence: class(labels, &existence)?,
            fields,
        }))
    }
}
