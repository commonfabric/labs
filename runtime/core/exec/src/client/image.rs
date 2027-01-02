//! Confirmed rows in the portable memory image.

use crate::runtime::{RowTable, SnapshotTable};
use crate::try_map;
use std::{collections::BTreeMap, rc::Rc};

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::{
    image,
    schema::{self, RelationKey, Value as Stored},
};

use crate::{Datum, Reference, Refusal, Row, RowKey, Value, World};

/// One confirmed row in a plan-local stored relation.
#[derive(Clone, Debug)]
pub struct ConfirmedRow {
    pub relation: RelationId,
    pub row: image::Row,
}

impl ConfirmedRow {
    /// Whether the row has expired and no longer belongs to its collection.
    pub fn expired(&self, time: u64) -> bool {
        self.row.expiry.is_some_and(|end| expired(end, time))
    }

    /// Whether [`update_rows`] states a place for the row in its collection.
    /// Without one, a caller takes the row's earlier place away.
    pub fn placed(&self, time: u64) -> bool {
        self.row.occurrence.is_some() && !self.expired(time)
    }
}

fn expired(end: i64, time: u64) -> bool {
    end < 0 || (end as u64) < time
}

/// Checks a session field supplied by a client against its declared type.
pub fn valid_input(plan: &ExecutablePlan, field: &FieldType, value: &Datum) -> bool {
    (field.optional && matches!(*value.value, Value::Undefined))
        || crate::eval::types::check(plan, field.ty, value).is_ok()
}

/// Encodes a value using the verified field type and the durable storage tags.
pub fn encode_field(plan: &ExecutablePlan, ty: TypeId, datum: &Datum) -> Result<Stored, Refusal> {
    let datum = match &*datum.value {
        Value::Some(inner)
            if !matches!(
                plan.types.get(ty.0 as usize),
                Some(TypeDef::Optional { .. })
            ) =>
        {
            inner
        }
        _ => datum,
    };
    crate::eval::types::check(plan, ty, datum)?;
    stored(plan, ty, datum)?.ok_or(Refusal::InvalidInput)
}

/// Encodes what a handler returned. A result that is absent has the form of the
/// result of a handler that returns nothing. A present one can lack the wrapper
/// that `encode_field` expects.
pub fn encode_result(plan: &ExecutablePlan, ty: TypeId, datum: &Datum) -> Result<Stored, Refusal> {
    let optional = matches!(
        plan.types.get(ty.0 as usize),
        Some(TypeDef::Optional { .. })
    );
    if optional && matches!(*datum.value, Value::Undefined) {
        return Ok(Stored::Unit);
    }
    let wrapped = crate::eval::types::wrapped(plan, ty, datum, 0);
    encode_field(plan, ty, wrapped.as_ref().unwrap_or(datum))
}

// An absent optional has no storage tag. Its parent carries the absence as
// a missing record member, array slot or union payload.
fn stored(plan: &ExecutablePlan, ty: TypeId, datum: &Datum) -> Result<Option<Stored>, Refusal> {
    let child = |ty, value| stored(plan, ty, value);
    let ty = &plan.types[ty.0 as usize];
    Ok(Some(match (ty, &*datum.value) {
        (TypeDef::Unit, Value::Undefined) | (TypeDef::Null, Value::Null) => Stored::Unit,
        (TypeDef::Optional { .. }, Value::Undefined) => return Ok(None),
        (TypeDef::Optional { value }, Value::Some(inner)) => return child(*value, inner),
        (TypeDef::Bool, Value::Bool(v)) => Stored::Bool(*v),
        (TypeDef::Int, Value::Int(v))
        | (TypeDef::Time, Value::Time(v))
        | (TypeDef::Date, Value::Date(v)) => Stored::Int(*v),
        (TypeDef::Number, Value::Number(v)) => Stored::Number(v.bits()),
        (TypeDef::Decimal { .. }, Value::Decimal { coefficient, scale }) => Stored::Decimal {
            coefficient: *coefficient,
            scale: *scale,
        },
        (TypeDef::Principal, Value::Principal(v)) => Stored::Opaque(v.index_key().to_vec()),
        (TypeDef::String, Value::Text(v)) => Stored::text(v),
        (TypeDef::Enum { .. }, Value::Enum(v)) => Stored::Enum(*v),
        (TypeDef::Reference { .. }, Value::Reference(r)) => Stored::Ref(*match r {
            Reference::Row(key) | Reference::Field { row: key, .. } => key.id.as_bytes(),
            Reference::Handle(id) => id.as_bytes(),
            _ => return Err(Refusal::InvalidInput),
        }),
        (TypeDef::Record { fields }, Value::Record(values)) => {
            let mut record = BTreeMap::new();
            for (&id, value) in values {
                let field = &fields[&id];
                if field.optional && matches!(*value.value, Value::Undefined) {
                    continue;
                }
                if let Some(v) = child(field.ty, value)? {
                    record.insert(id, v);
                }
            }
            Stored::Record(record)
        }
        (TypeDef::Array { element }, Value::Array(items)) => {
            Stored::Array(crate::try_map(items, |v| child(*element, v))?)
        }
        (TypeDef::Bytes, Value::Bytes(v)) => Stored::Bytes(v.0.clone()),
        (TypeDef::Opaque, Value::Opaque(v)) => Stored::Opaque(v.0.clone()),
        (TypeDef::Blob, Value::Blob(v)) => Stored::Blob(v.clone()),
        (TypeDef::Union { cases }, Value::Union { tag, payload }) => {
            Stored::Union(*tag, child(cases[tag], payload)?.map(Box::new))
        }
        (
            TypeDef::Vector { .. },
            Value::Vector {
                origin: VectorOrigin::Numbers,
                components,
            },
        ) => Stored::Vector(crate::map_vec(components, |c| c.bits())),
        _ => return Err(Refusal::InvalidInput),
    }))
}

/// Column layout for an installed durable relation.
pub fn storage_columns(
    plan: &ExecutablePlan,
    relation: RelationId,
) -> Result<image::RelationColumnSpec, Refusal> {
    let mut spec = image::RelationColumnSpec::default();
    let definition = plan.relations.get(&relation).ok_or(Refusal::InvalidInput)?;
    for (&field, def) in &definition.fields {
        let kind = column(plan, def.ty.ty);
        spec.fields.insert(field.0, kind);
    }
    Ok(spec)
}

/// Replacement or removal of one confirmed row.
#[derive(Clone, Debug)]
pub enum RowEdit {
    Put(Box<ConfirmedRow>),
    PutSupport(Box<ConfirmedRow>),
    Remove { relation: RelationId, id: [u8; 32] },
}

pub(super) struct Confirmed {
    image: image::SubscriptionImage,
    relations: Vec<RelationId>,
    principals: PlanSet<(RelationId, u32)>,
    lineage: LineageId,
}

fn row_edits(edits: &[RowEdit]) -> PlanMap<(RelationId, [u8; 32]), Option<&ConfirmedRow>> {
    PlanMap::from_entries(crate::map_vec(edits, |edit| match edit {
        RowEdit::Put(row) | RowEdit::PutSupport(row) => {
            ((row.relation, row.row.id), Some(row.as_ref()))
        }
        RowEdit::Remove { relation, id } => ((*relation, *id), None),
    }))
}

impl Confirmed {
    pub fn new(
        plan: &ExecutablePlan,
        rows: impl IntoIterator<Item = ConfirmedRow>,
    ) -> Result<Self, Refusal> {
        let mut loaded = Vec::with_capacity(plan.relations.len());
        let mut grouped = PlanMap::<_, Vec<_>>::new();
        let mut principals = PlanSet::new();
        for ConfirmedRow { relation, row } in rows {
            if !plan.relations.contains_key(&relation) {
                return Err(Refusal::InvalidInput);
            }
            grouped.entry(relation).or_default().push(row);
        }
        let relations = crate::map_vec(plan.relations.keys(), |&id| id);
        for (&relation, definition) in &plan.relations {
            let relation_key = RelationKey {
                relation,
                lineage: plan.header.lineage,
            };
            let spec = storage_columns(plan, relation)?;
            for (field, def) in &definition.fields {
                let mut ty = def.ty.ty;
                while let TypeDef::Optional { value } = plan.types[ty.0 as usize] {
                    ty = value;
                }
                if matches!(plan.types[ty.0 as usize], TypeDef::Principal) {
                    principals.insert((relation, field.0));
                }
            }
            let mut rows = grouped.remove(&relation).unwrap_or_default();
            for row in &mut rows {
                pack_principals(&principals, relation, row);
            }
            loaded.push((relation_key, spec, rows));
        }
        Ok(Self {
            image: image::SubscriptionImage::load(loaded).map_err(|_| Refusal::InvalidInput)?,
            relations,
            principals,
            lineage: plan.header.lineage,
        })
    }

    pub fn stage(&mut self, edits: Vec<RowEdit>) -> Result<(), Refusal> {
        if self.image.batch() == u64::MAX {
            return Err(Refusal::Limit);
        }
        let changes = crate::map_vec(edits, |edit| match edit {
            RowEdit::Put(row) | RowEdit::PutSupport(row) => {
                let ConfirmedRow { relation, mut row } = *row;
                pack_principals(&self.principals, relation, &mut row);
                image::RowChange::Upsert {
                    relation: RelationKey {
                        relation,
                        lineage: self.lineage,
                    },
                    row: Box::new(row),
                }
            }
            RowEdit::Remove { relation, id } => image::RowChange::Delete {
                relation: RelationKey {
                    relation,
                    lineage: self.lineage,
                },
                id,
            },
        });
        self.image.stage(changes).map_err(|_| Refusal::InvalidInput)
    }

    pub fn finish(&mut self, committed: bool) {
        self.image.finish(committed);
    }

    #[cfg(test)]
    pub(super) fn contains_row(&self, relation: RelationId, id: &Id) -> bool {
        let key = RelationKey {
            relation,
            lineage: self.lineage,
        };
        self.image
            .relation(key)
            .is_some_and(|r| r.slot(id.as_bytes()).is_some())
    }

    pub fn rows(&self, edits: &[RowEdit]) -> Vec<ConfirmedRow> {
        // Relations and their live slots are already in key order. Sort only
        // edits, keeping the last one for each key, then merge the two streams.
        let changes = row_edits(edits);
        let mut changes = changes.into_iter().peekable();
        let mut rows = Vec::new();
        for &relation in &self.relations {
            let key = RelationKey {
                relation,
                lineage: self.lineage,
            };
            if let Some(image) = self.image.relation(key) {
                for slot in image.slots() {
                    let Some(row) = image.row(slot) else { continue };
                    let key = (relation, row.id);
                    while let Some((_, edit)) = changes.next_if(|(id, _)| *id < key) {
                        if let Some(row) = edit {
                            rows.push(row.clone());
                        }
                    }
                    if let Some((_, edit)) = changes.next_if(|(id, _)| *id == key) {
                        if let Some(row) = edit {
                            rows.push(row.clone());
                        }
                    } else {
                        rows.push(ConfirmedRow { relation, row });
                    }
                }
            }
        }
        for (_, edit) in changes {
            if let Some(row) = edit {
                rows.push(row.clone());
            }
        }
        rows
    }
}

// Older baselines represent principal columns with the text storage tag.
fn pack_principals(
    principals: &PlanSet<(RelationId, u32)>,
    relation: RelationId,
    row: &mut image::Row,
) {
    for (&field, value) in row.fields.iter_mut() {
        if principals.contains(&(relation, field))
            && let schema::Value::Text(bytes) = value
        {
            *value = schema::Value::Opaque(std::mem::take(bytes));
        }
    }
}

fn column(plan: &ExecutablePlan, ty: TypeId) -> image::FieldKind {
    use schema::key::Kind as K;
    image::FieldKind::Value(match &plan.types[ty.0 as usize] {
        TypeDef::Unit | TypeDef::Null => K::Unit,
        TypeDef::Bool => K::Bool,
        TypeDef::Number => K::Number,
        TypeDef::Int | TypeDef::Time | TypeDef::Date => K::Int,
        TypeDef::Decimal { scale } => K::Decimal(*scale),
        TypeDef::String => K::Text,
        TypeDef::Principal => K::Opaque,
        TypeDef::Bytes => K::Bytes,
        TypeDef::Reference {
            kind:
                RefKind::RowRef { row_type }
                | RefKind::Writable { row_type, .. }
                | RefKind::FieldRef { row_type, .. },
        } => {
            // The store's reference column requires a single target relation.
            let mut targets = plan
                .relations
                .iter()
                .filter(|(_, def)| def.row_type == *row_type);
            if let Some((&relation, _)) = targets.next()
                && targets.next().is_none()
            {
                return image::FieldKind::Ref(RelationKey {
                    relation,
                    lineage: plan.header.lineage,
                });
            }
            return image::FieldKind::Handle;
        }
        TypeDef::Reference { .. } => return image::FieldKind::Handle,
        TypeDef::Enum { .. } => K::Enum,
        TypeDef::Opaque => K::Opaque,
        TypeDef::Optional { value } => return column(plan, *value),
        _ => K::Compound,
    })
}

/// What it means that an image lacks the row that a stored reference names.
#[derive(Clone, Copy)]
pub enum MissingTarget<'a> {
    /// The image has to be loaded again.
    Refused,
    /// The row can exist. A computation that needs it cannot run on this image.
    Unknown,
    /// The row is gone (DATA-15) if the image has every relation of its type.
    Gone {
        /// Tells whether a relation was loaded.
        loaded: &'a dyn Fn(RelationId) -> bool,
        /// The person whom the image is for. A row that this person may not
        /// know of counts as missing.
        reader: &'a commonfabric_core_kernel::Clearance,
    },
}

/// Where an image finds the rows that its stored references name.
#[derive(Clone, Copy)]
pub struct Targets<'a> {
    pub held: &'a PlanTable<[u8; 32], RelationId>,
    pub missing: MissingTarget<'a>,
}

/// The confirmed image owns the bytes. Only the current subscription keeps
/// decoded values, never a clearance, a policy decision or a speculative write.
pub(super) struct Decoded {
    pub index: RowIndex,
    rows: SnapshotTable<Row>,
    order: SnapshotTable<(u64, TimedLabel)>,
    partitions: RowTable<Vec<u8>>,
    pub referring: Referring,
}

/// The rows of an image that name a row that the policy calls removed.
#[derive(Clone, Default)]
pub(super) struct Referring {
    removed: Rc<Vec<Id>>,
    rows: Rc<Vec<RowKey>>,
}

impl Referring {
    /// Finds them in `world`. Only the rows in `changed` differ from the image
    /// of `previous`.
    fn new(
        removed: &[Id],
        world: &World,
        previous: Option<&Self>,
        changed: &PlanSet<RowKey>,
    ) -> Self {
        if removed.is_empty() {
            return Self::default();
        }
        let refers = |row: &Row| row.fields.values().any(|value| names(value, removed));
        let previous = previous.filter(|previous| *previous.removed == removed);
        if let Some(previous) = previous
            && changed.is_empty()
        {
            return previous.clone();
        }
        let now = |key: &&RowKey| world.rows.get(key).is_some_and(refers);
        let rows = if let Some(previous) = previous {
            let kept = previous.rows.iter().filter(|key| !changed.contains(*key));
            kept.chain(changed.iter().filter(now)).cloned().collect()
        } else {
            world.rows.keys().filter(now).cloned().collect()
        };
        Self {
            removed: previous.map_or_else(|| Rc::new(removed.to_vec()), |p| p.removed.clone()),
            rows: Rc::new(rows),
        }
    }
}

/// Whether the value holds a reference to one of these rows, which ascend.
fn names(value: &Datum, rows: &[Id]) -> bool {
    match &*value.value {
        Value::Reference(Reference::Row(key) | Reference::Field { row: key, .. }) => {
            rows.binary_search(&key.id).is_ok()
        }
        _ => {
            let mut children = value.children();
            children.any(|value| names(value, rows))
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct RowIndex {
    references: Rc<PlanTable<[u8; 32], RelationId>>,
    // Count uses so replacing the last field releases its pinned class.
    pub classes: PlanTable<u32, usize>,
    pub expiry: Rc<Vec<(Id, i64)>>,
}

fn row_classes(row: &image::Row) -> impl Iterator<Item = u32> + '_ {
    [row.labels.existence, row.labels.derived]
        .into_iter()
        .chain(row.field_labels.values().copied())
        .filter(|&id| id != 0)
}

fn reference_map(rows: &[ConfirmedRow]) -> Result<PlanTable<[u8; 32], RelationId>, Refusal> {
    let references = crate::table(crate::map_vec(rows, |r| (r.row.id, r.relation)));
    if references.len() != rows.len() {
        return Err(Refusal::InvalidInput);
    }
    Ok(references)
}

impl RowIndex {
    fn include(&mut self, row: &image::Row) {
        for id in row_classes(row) {
            *self.classes.entry(id).or_default() += 1;
        }
        if let Some(end) = row.expiry {
            Rc::make_mut(&mut self.expiry).push((parse_id(&row.id), end));
        }
    }

    fn new(rows: &[ConfirmedRow]) -> Result<Self, Refusal> {
        let mut index = Self {
            references: Rc::new(reference_map(rows)?),
            ..Default::default()
        };
        for row in rows {
            index.include(&row.row);
        }
        Ok(index)
    }
}

/// A deletion can leave a reference without a target anywhere, including in a
/// nested field, so that image is decoded again. Otherwise existing references
/// keep their targets and the changed rows can refer to any new row in this
/// batch.
pub(super) struct Refresh<'a> {
    pub index: RowIndex,
    previous: Option<&'a Decoded>,
    rows: Vec<ConfirmedRow>,
}

impl Decoded {
    pub(super) fn row(&self, key: &RowKey) -> Option<&Row> {
        self.rows.get(key)
    }

    pub fn refresh(
        &self,
        confirmed: &Confirmed,
        edits: &[RowEdit],
    ) -> Result<Refresh<'_>, Refusal> {
        let mut removed = false;
        for edit in edits {
            let relation = match edit {
                RowEdit::Put(row) | RowEdit::PutSupport(row) => row.relation,
                RowEdit::Remove { relation, .. } => {
                    removed = true;
                    *relation
                }
            };
            // The store ignores unloaded relations. Even an expired row
            // would otherwise reserve its ID in the reference map.
            if confirmed.relations.binary_search(&relation).is_err() {
                return Err(Refusal::InvalidInput);
            }
        }
        if removed {
            let rows = confirmed.rows(edits);
            if rows.len() > super::MAX_ROWS {
                return Err(Refusal::Limit);
            }
            return Ok(Refresh {
                index: RowIndex::new(&rows)?,
                rows,
                previous: None,
            });
        }
        let changes = row_edits(edits);
        let mut index = self.index.clone();
        if !changes.is_empty() && !index.expiry.is_empty() {
            Rc::make_mut(&mut index.expiry).retain(|(id, _)| {
                let relation = index.references[id.as_bytes()];
                !changes.contains_key(&(relation, *id.as_bytes()))
            });
        }
        let mut added = Vec::new();
        let mut rows = Vec::with_capacity(changes.len());
        for ((relation, id), row) in changes {
            let row = row.ok_or(Refusal::InvalidInput)?;
            if let Some(&old) = self.index.references.get(&id) {
                if old != relation {
                    return Err(Refusal::InvalidInput);
                }
                if !self.index.classes.is_empty() {
                    let key = RelationKey {
                        relation,
                        lineage: confirmed.lineage,
                    };
                    let image = confirmed.image.relation(key).ok_or(Refusal::InvalidInput)?;
                    let old = image
                        .slot(&id)
                        .and_then(|s| image.row(s))
                        .ok_or(Refusal::InvalidInput)?;
                    for class in row_classes(&old) {
                        let count = index.classes.get_mut(&class).ok_or(Refusal::InvalidInput)?;
                        *count -= 1;
                        if *count == 0 {
                            index.classes.remove(&class);
                        }
                    }
                }
            } else {
                added.push((id, relation));
            }
            index.include(&row.row);
            rows.push(row.clone());
        }
        if !added.is_empty() {
            let count = index.references.len() + added.len();
            if count > super::MAX_ROWS {
                return Err(Refusal::Limit);
            }
            added.extend(
                index
                    .references
                    .iter()
                    .map(|(&id, &relation)| (id, relation)),
            );
            index.references = Rc::new(crate::table(added));
            if index.references.len() != count {
                return Err(Refusal::InvalidInput);
            }
        }
        Ok(Refresh {
            index,
            rows,
            previous: Some(self),
        })
    }

    fn copy_into(&self, world: &mut World) {
        world.rows = self.rows.clone();
        world.row_order = self.order.clone();
        world.partitions = self.partitions.clone();
    }

    pub fn world(
        &self,
        policy: &super::BrowserPolicy,
        plan: &ExecutablePlan,
        dictionary: &mut LabelDictionary,
        classes: &PlanTable<u32, TimedLabel>,
    ) -> Result<World, Refusal> {
        let mut world = World {
            partial: true,
            ..Default::default()
        };
        crate::cfc::resolve(plan, policy, classes, dictionary, &mut world)?;
        self.copy_into(&mut world);
        self.index.expire(&mut world, policy.time);
        bind_inputs(&mut world, policy, plan, &dictionary.public())?;
        Ok(world)
    }
}

impl RowIndex {
    fn expire(&self, world: &mut World, time: u64) {
        for &(id, end) in self.expiry.iter() {
            if expired(end, time) {
                let key = RowKey {
                    relation: self.references[id.as_bytes()],
                    id,
                };
                if world.rows.contains_key(&key) {
                    world.rows.remove(&key);
                    if world.row_order.contains_key(&key) {
                        world.row_order.remove(&key);
                    }
                    world.partitions.remove(&key);
                }
            }
        }
    }
}

impl Refresh<'_> {
    pub fn first(rows: &[ConfirmedRow]) -> Result<Self, Refusal> {
        Ok(Self {
            index: RowIndex::new(rows)?,
            rows: rows.to_vec(),
            previous: None,
        })
    }

    pub fn decode(
        self,
        policy: &super::BrowserPolicy,
        plan: &ExecutablePlan,
        dictionary: &mut LabelDictionary,
        classes: &PlanTable<u32, TimedLabel>,
    ) -> Result<Decoded, Refusal> {
        let mut world = World::default();
        crate::cfc::resolve(plan, policy, classes, dictionary, &mut world)?;
        let changed = self.rows.iter().map(|row| RowKey {
            relation: row.relation,
            id: parse_id(&row.row.id),
        });
        let changed = changed.collect();
        if let Some(previous) = self.previous {
            previous.copy_into(&mut world);
            for row in &self.rows {
                // A replacement can drop its occurrence or already be expired.
                let key = RowKey {
                    relation: row.relation,
                    id: parse_id(&row.row.id),
                };
                if !row.placed(policy.time) {
                    world.row_order.remove(&key);
                }
            }
            self.index.expire(&mut world, policy.time);
        }
        let public = dictionary.public();
        update_image(
            &mut world,
            policy,
            plan,
            self.rows,
            classes,
            dictionary,
            Targets {
                held: &self.index.references,
                missing: MissingTarget::Unknown,
            },
        )?;
        let previous = self.previous.map(|previous| &previous.referring);
        let decoded = Decoded {
            referring: Referring::new(&policy.removed, &world, previous, &changed),
            index: self.index,
            rows: world.rows.clone(),
            order: world.row_order.clone(),
            partitions: world.partitions.clone(),
        };
        // Default session singletons belong to this invocation only.
        bind_inputs(&mut world, policy, plan, &public)?;
        Ok(decoded)
    }
}

pub fn materialize(
    policy: &super::BrowserPolicy,
    plan: &ExecutablePlan,
    rows: impl IntoIterator<Item = ConfirmedRow>,
    dictionary: &mut LabelDictionary,
    classes: &PlanTable<u32, TimedLabel>,
) -> Result<World, Refusal> {
    let missing = MissingTarget::Refused;
    materialize_with(policy, plan, rows, dictionary, classes, missing)
}

/// Decodes the rows of an image that can lack the targets of its references.
pub fn materialize_with(
    policy: &super::BrowserPolicy,
    plan: &ExecutablePlan,
    rows: impl IntoIterator<Item = ConfirmedRow>,
    dictionary: &mut LabelDictionary,
    classes: &PlanTable<u32, TimedLabel>,
    missing: MissingTarget,
) -> Result<World, Refusal> {
    materialize_restricted(policy, plan, rows, dictionary, classes, missing, |_, _| {
        Some(())
    })
}

/// Applies the owner's rules before deciding whether a reference can reveal
/// the absence of a row. The plan that reads a collection can predate its rules.
pub fn materialize_restricted(
    policy: &super::BrowserPolicy,
    plan: &ExecutablePlan,
    rows: impl IntoIterator<Item = ConfirmedRow>,
    dictionary: &mut LabelDictionary,
    classes: &PlanTable<u32, TimedLabel>,
    missing: MissingTarget,
    restrict: impl FnOnce(&mut World, &mut LabelDictionary) -> Option<()>,
) -> Result<World, Refusal> {
    let mut world = World::default();
    let public = dictionary.public();
    crate::cfc::resolve(plan, policy, classes, dictionary, &mut world)?;
    restrict(&mut world, dictionary).ok_or(Refusal::Refused)?;
    let rows: Vec<_> = rows.into_iter().collect();
    let held = &reference_map(&rows)?;
    let targets = Targets { held, missing };
    update_image(&mut world, policy, plan, rows, classes, dictionary, targets)?;
    bind_inputs(&mut world, policy, plan, &public)?;
    Ok(world)
}

/// Decodes only the rows changed at a sequenced position. The reference map
/// includes new targets created in the same turn.
pub fn update_rows(
    world: &mut World,
    policy: &super::BrowserPolicy,
    plan: &ExecutablePlan,
    rows: Vec<ConfirmedRow>,
    classes: &PlanTable<u32, TimedLabel>,
    public: &TimedLabel,
    references: &PlanTable<[u8; 32], RelationId>,
) -> Result<(), Refusal> {
    let targets = Targets {
        held: references,
        missing: MissingTarget::Refused,
    };
    decode_rows(world, policy, plan, rows, classes, public, targets)?;
    Ok(())
}

/// Decodes the changed rows of an image that can lack the targets of its
/// references. The targets include new rows created in the same turn.
pub fn update_image(
    world: &mut World,
    policy: &super::BrowserPolicy,
    plan: &ExecutablePlan,
    rows: Vec<ConfirmedRow>,
    classes: &PlanTable<u32, TimedLabel>,
    dictionary: &mut LabelDictionary,
    targets: Targets,
) -> Result<(), Refusal> {
    let public = &dictionary.public();
    let referring = decode_rows(world, policy, plan, rows, classes, public, targets)?;
    let unsettled = referring.unheld.into_iter().chain(referring.held);
    world.partial |= matches!(targets.missing, MissingTarget::Unknown);
    settle_rows(world, policy, plan, unsettled, dictionary, targets)
}

/// The decoded rows that refer to other rows.
#[derive(Default)]
pub struct Unsettled {
    /// Rows with a reference whose target the image did not hold.
    pub unheld: Vec<RowKey>,
    /// The others. Their targets exist, but a reader may not know of them.
    pub held: Vec<RowKey>,
}

/// Decodes the changed rows of an image whose other rows can still follow.
/// Returns the rows that `settle_rows` needs after the last one of them.
pub fn decode_rows(
    world: &mut World,
    policy: &super::BrowserPolicy,
    plan: &ExecutablePlan,
    rows: Vec<ConfirmedRow>,
    classes: &PlanTable<u32, TimedLabel>,
    public: &TimedLabel,
    targets: Targets,
) -> Result<Unsettled, Refusal> {
    let label = |class: u32| {
        if class == 0 {
            Ok(public.clone())
        } else {
            classes.get(&class).cloned().ok_or(Refusal::Refused)
        }
    };
    let mut unsettled = Unsettled::default();
    for confirmed in rows {
        if confirmed.expired(policy.time) {
            continue;
        }
        let ConfirmedRow { relation, row } = confirmed;
        let definition = plan.relations.get(&relation).ok_or(Refusal::InvalidInput)?;
        let existence = label(row.labels.existence)?;
        let key = RowKey {
            relation,
            id: parse_id(&row.id),
        };
        if definition.scope != Scope::PerSpace {
            world
                .partitions
                .insert(key.clone(), policy.partition.to_le_bytes().to_vec());
        }
        if let Some(occurrence) = &row.occurrence {
            let bytes = occurrence
                .as_slice()
                .try_into()
                .map_err(|_| Refusal::InvalidInput)?;
            // A new place makes every filter over the collection start again.
            let order = (u64::from_be_bytes(bytes), existence.clone());
            if world.row_order.get(&key) != Some(&order) {
                world.row_order.insert(key.clone(), order);
            }
        }
        let mut decoder = Decoder {
            plan,
            targets,
            refers: false,
            unheld: false,
        };
        let mut fields = Vec::with_capacity(row.fields.len());
        for (id, value) in row.fields {
            let id = FieldId(id);
            // The table can have fields of a later plan than this one.
            let Some(field) = definition.fields.get(&id) else {
                continue;
            };
            let field_label = label(
                row.field_labels
                    .get(&id.0)
                    .copied()
                    .unwrap_or(row.labels.derived),
            )?;
            fields.push((id, decoder.value(field.ty.ty, value, &field_label, 0)?));
        }
        if decoder.unheld {
            unsettled.unheld.push(key.clone());
        } else if decoder.refers {
            unsettled.held.push(key.clone());
        }
        // The populated prefix is in field order. Append absent slots and
        // merge once, even when all of their IDs precede the populated ones.
        let populated = fields.len();
        for (id, class) in row.field_labels {
            if !definition.fields.contains_key(&FieldId(id)) {
                continue;
            }
            if fields[..populated]
                .binary_search_by_key(&FieldId(id), |(key, _)| *key)
                .is_err()
            {
                fields.push((FieldId(id), Datum::new(Value::Undefined, label(class)?)));
            }
        }
        world.rows.insert(
            key,
            Row {
                existence,
                fields: crate::table(fields),
            },
        );
    }
    Ok(unsettled)
}

/// Applies DATA-15 to the references of these rows. A reference can name a row
/// that is decoded after it, so the image has to have every row that is loaded
/// with them.
pub fn settle_rows(
    world: &mut World,
    policy: &super::BrowserPolicy,
    plan: &ExecutablePlan,
    unsettled: impl IntoIterator<Item = RowKey>,
    labels: &mut LabelDictionary,
    targets: Targets,
) -> Result<(), Refusal> {
    let MissingTarget::Gone { loaded, reader } = targets.missing else {
        return Ok(());
    };
    // The header reserves the identifier even after expiry. In a complete
    // relation only a decoded row can still be present.
    let held = |key: &RowKey| !loaded(key.relation) && targets.held.contains_key(key.id.as_bytes());
    let loaded = |relation| loaded(relation).then_some(true).ok_or(Refusal::Refused);
    for key in unsettled {
        settle_row(world, policy, plan, key, (&held, &loaded), reader, labels)?;
    }
    Ok(())
}

/// Applies DATA-15 to an image of a browser, which cannot tell by itself which
/// rows are gone. `policy` names those that a value of the page refers to.
/// `referring` has the confirmed rows with such a value, if they are known.
pub(super) fn settle_removed(
    world: &mut World,
    policy: &super::BrowserPolicy,
    plan: &ExecutablePlan,
    referring: Option<&Referring>,
    reader: &commonfabric_core_kernel::Clearance,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    if policy.removed.is_empty() && world.omitted.is_empty() {
        return Ok(());
    }
    let held = |key: &RowKey| policy.removed.binary_search(&key.id).is_err();
    let rows: Vec<_> = if let Some(referring) = referring {
        // A row can have expired since. The rows of the tab are not confirmed.
        let confirmed = referring.rows.iter();
        let mut rows: Vec<_> = confirmed
            .filter(|key| world.rows.contains_key(key))
            .cloned()
            .collect();
        for (&relation, definition) in &plan.relations {
            if definition.scope == Scope::PerSession {
                let of_tab = world.rows.range(RowKey::start(relation)..);
                let of_tab = of_tab.map(|(key, _)| key);
                rows.extend(of_tab.take_while(|key| key.relation == relation).cloned());
            }
        }
        rows
    } else {
        world.rows.keys().cloned().collect()
    };
    for key in rows {
        settle_row(
            world,
            policy,
            plan,
            key,
            (&held, &|_| Ok(true)),
            reader,
            labels,
        )?;
    }
    Ok(())
}

type Held<'a> = &'a dyn Fn(&RowKey) -> bool;
type Loaded<'a> = &'a dyn Fn(RelationId) -> Result<bool, Refusal>;

fn settle_row(
    world: &mut World,
    policy: &super::BrowserPolicy,
    plan: &ExecutablePlan,
    key: RowKey,
    (exists, loaded): (Held, Loaded),
    reader: &commonfabric_core_kernel::Clearance,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    let definition = &plan.relations[&key.relation];
    let row = world.rows.get(&key).ok_or(Refusal::Refused)?;
    let mut references = References {
        plan,
        world,
        scope: definition.scope,
        held: exists,
        loaded,
        reader,
        labels,
        gone: Gone::default(),
    };
    // Most references lead to a row that the reader may know of.
    let mut missing = false;
    for value in row.fields.values() {
        missing |= references.any_missing(value)?;
    }
    if !missing {
        return Ok(());
    }
    let of_tab = definition.scope == Scope::PerSession;
    let mut held = Vec::new();
    let mut row = row.clone();
    for (id, value) in row.fields.iter_mut() {
        let before = of_tab.then(|| value.clone());
        let column = FieldUse {
            relation: key.relation,
            field: *id,
        };
        let scope = plan.interface.field_scopes.get(&column);
        references.scope = scope.copied().unwrap_or(definition.scope);
        references.settle(&definition.fields[id].ty, value)?;
        if let Some(before) = before.filter(|before| *before != *value) {
            held.push(((key.clone(), *id), (value.clone(), before)));
        }
    }
    let gone = references.gone;
    world.held.extend(held);
    bury(world, plan, policy, &gone);
    world.rows.insert(key, row);
    Ok(())
}

/// The rows that a reader does not find, each with the label of that read.
pub type Gone = RowTable<TimedLabel>;

/// Lets a read of these rows find nothing, under the label of each, also where
/// the world has a row that this reader may not know of. Returns those that were
/// not known to be gone.
fn bury(
    world: &mut World,
    plan: &ExecutablePlan,
    policy: &super::BrowserPolicy,
    gone: &Gone,
) -> Vec<RowKey> {
    let mut buried = vec![];
    for (key, label) in gone {
        if world.tombstones.contains_key(key) {
            continue;
        }
        if plan.relations[&key.relation].scope != Scope::PerSpace && !world.rows.contains_key(key) {
            let partition = policy.partition.to_le_bytes().to_vec();
            world.partitions.insert(key.clone(), partition);
        }
        world.tombstones.insert(key.clone(), label.clone());
        buried.push(key.clone());
    }
    buried
}

/// A value that a tab holds for a field of its session row.
pub struct SessionValue {
    /// The value, whose references to rows that are gone read as absent.
    pub datum: Datum,
    gone: Gone,
}

/// What `SessionValue::store` changed. An image can outlive the values of a tab.
pub struct Replaced {
    pub field: FieldId,
    /// The value that the field had before.
    pub value: Option<Datum>,
    /// The rows that only the value of the tab names.
    pub buried: Vec<RowKey>,
}

impl Replaced {
    /// Forgets the rows that only the value of the tab names.
    pub fn unbury(&self, world: &mut World) {
        for key in &self.buried {
            world.tombstones.remove(key);
            if !world.rows.contains_key(key) {
                world.partitions.remove(key);
            }
        }
    }

    /// Undoes the change of the session row and of the world.
    pub fn restore(self, world: &mut World, session: &RowKey) -> Option<()> {
        self.unbury(world);
        let fields = &mut world.rows.get_mut(session)?.fields;
        match self.value {
            Some(value) => fields.insert(self.field, value),
            None => fields.remove(&self.field),
        };
        Some(())
    }
}

impl SessionValue {
    /// Applies DATA-15 to the value for its only reader. `loaded` tells whether
    /// the image has every row of a relation that the reader can have.
    pub fn new(
        world: &World,
        plan: &ExecutablePlan,
        ty: &FieldType,
        mut datum: Datum,
        reader: &commonfabric_core_kernel::Clearance,
        loaded: &dyn Fn(RelationId) -> bool,
        labels: &mut LabelDictionary,
    ) -> Result<Self, Refusal> {
        let mut references = References {
            plan,
            world,
            scope: Scope::PerSession,
            held: &|_| false,
            loaded: &|relation| Ok(loaded(relation)),
            reader,
            labels,
            gone: Gone::default(),
        };
        references.settle(ty, &mut datum)?;
        let gone = references.gone;
        Ok(Self { datum, gone })
    }

    /// Puts the value into a row of the tab.
    pub fn store(
        self,
        world: &mut World,
        (plan, policy): (&ExecutablePlan, &super::BrowserPolicy),
        row: &RowKey,
        field: FieldId,
    ) -> Result<Replaced, Refusal> {
        let row = world.rows.get_mut(row).ok_or(Refusal::Missing)?;
        Ok(Replaced {
            field,
            value: row.fields.insert(field, self.datum),
            buried: bury(world, plan, policy, &self.gone),
        })
    }
}

/// Applies DATA-15 to the values that a tab sends with an event. Returns the
/// rows that they name and that the event does not find. `world` has the lists
/// that the event states.
#[cfg(not(target_arch = "wasm32"))]
pub fn settle_tab_values(
    world: &World,
    plan: &ExecutablePlan,
    values: &mut super::TabValues,
    reader: &commonfabric_core_kernel::Clearance,
    loaded: &dyn Fn(RelationId) -> bool,
    labels: &mut LabelDictionary,
) -> Result<Gone, Refusal> {
    let mut gone = Gone::default();
    for (slot, value) in values.iter_mut() {
        let ty = &plan.relations[&slot.relation].fields[&slot.field].ty;
        let settled = SessionValue::new(world, plan, ty, value.clone(), reader, loaded, labels)?;
        *value = settled.datum;
        for (key, label) in &settled.gone {
            gone.insert(key.clone(), label.clone());
        }
    }
    Ok(gone)
}

/// Returns the synthetic singleton key shared by session reads and replay.
pub fn session_key(instance: [u8; 32], relation: RelationId, partition: u32) -> RowKey {
    use commonfabric_core_ir::identity::{Cause, Partition, SpaceIdentity, mint};
    // These IDs are local to one browser image and never confer authority.
    let mut site = [0; 32];
    site[..4].copy_from_slice(&relation.0.to_le_bytes());
    let partition = commonfabric_core_oplib::numeric::decimal_name(partition);
    RowKey {
        relation,
        id: mint(
            &SpaceIdentity::new(&instance),
            &Cause::State {
                owner: Id::from_bytes(instance),
                site: SiteId(site),
                partition: Partition::Session(&partition),
            },
        ),
    }
}

/// A checked view can omit the durable singletons a committed handler
/// overwrites. These empty destinations live only in the replay image. The
/// machine discards their writes and admits the session writes under
/// CLIENT-54. The caller drops a run that read a stored row. A stored value
/// that the handler gets as an argument leaves no read behind. No run in the
/// browser repeats what the server draws at random, the key behind the
/// session, or the name of a new instance.
pub(super) fn bind_written(
    world: &mut World,
    policy: &super::BrowserPolicy,
    plan: &crate::VerifiedPlan,
    handler: &HandlerDef,
    public: &TimedLabel,
) -> Result<(), Refusal> {
    let stored_value = |id: &InputId| {
        let by_name = matches!(
            plan.types[plan.inputs[id].ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::Writable { .. }
            }
        );
        let own = world
            .inputs
            .get(id)
            .is_some_and(|(row, _)| plan.relations[&row.relation].scope == Scope::PerSession);
        !by_name && !own
    };
    let effects = &handler.effects;
    if handler.state.values().any(stored_value)
        || effects.context.contains(&ContextValue::Random)
        || effects.context.contains(&ContextValue::SessionKey)
        || !effects.creates_instances.is_empty()
    {
        return Err(Refusal::Missing);
    }
    bind_missing(world, policy, plan, handler, public, Missing::Written)
}

/// A state parameter occupies an argument slot even when no instruction
/// uses it. A verified unused slot can stand in for an omitted default
/// in either durable scope. The placeholder never addresses a user row.
pub(super) fn bind_unused(
    world: &mut World,
    policy: &super::BrowserPolicy,
    plan: &crate::VerifiedPlan,
    handler: &HandlerDef,
    public: &TimedLabel,
) -> Result<(), Refusal> {
    bind_missing(world, policy, plan, handler, public, Missing::Unused)
}

enum Missing {
    Written,
    Unused,
}

fn bind_missing(
    world: &mut World,
    policy: &super::BrowserPolicy,
    plan: &crate::VerifiedPlan,
    handler: &HandlerDef,
    public: &TimedLabel,
    mode: Missing,
) -> Result<(), Refusal> {
    let mut scratch = PlanSet::new();
    for (&param, &id) in &handler.state {
        if world.inputs.contains_key(&id) {
            continue;
        }
        let input = &plan.inputs[&id];
        if matches!(mode, Missing::Unused) && input.default.is_some() && input.wish.is_none() {
            continue;
        }
        let TypeDef::Reference {
            kind: RefKind::Writable { row_type, field },
        } = plan.types[input.ty.0 as usize]
        else {
            return Err(Refusal::Missing);
        };
        let mut matches = plan
            .relations
            .iter()
            .filter(|(_, r)| r.row_type == row_type);
        let (&relation, def) = matches.next().ok_or(Refusal::Missing)?;
        let column = def.fields.get(&field).ok_or(Refusal::Missing)?;
        if matches!(mode, Missing::Unused)
            && (plan.reads_parameter(handler.function, param)
                || (column.default.is_none() && !column.ty.optional))
            || matches.next().is_some()
            || !matches!(def.scope, Scope::PerSpace | Scope::PerUser)
            || def.source != RelationSource::Stored
            || def.policies != RelationPolicies::default()
            || column.floor.is_some()
            || column.write_ceiling.is_some()
            || column.storage != StorageClass::Column
            || input.wish.is_some()
        {
            return Err(Refusal::Missing);
        }
        let key = session_key(policy.instance, relation, policy.partition);
        if scratch.insert(relation) {
            if world.rows.contains_key(&key) {
                return Err(Refusal::Missing);
            }
            // Input resolution checks the partition even for an unused argument.
            if def.scope == Scope::PerUser {
                world
                    .partitions
                    .insert(key.clone(), policy.partition.to_le_bytes().to_vec());
            }
            world.rows.insert(
                key.clone(),
                Row {
                    existence: public.clone(),
                    fields: PlanTable::new(),
                },
            );
        }
        world.inputs.insert(id, (key, field));
    }
    Ok(())
}

fn bind_inputs(
    world: &mut World,
    policy: &super::BrowserPolicy,
    plan: &ExecutablePlan,
    public: &TimedLabel,
) -> Result<(), Refusal> {
    // The state of a call is found under this instance (LANG-136).
    world.issue_instance = Some(Id::from_bytes(policy.instance));
    for (&input, field) in &policy.inputs {
        let relation = plan
            .relations
            .get(&field.relation)
            .ok_or(Refusal::Missing)?;
        if !relation.fields.contains_key(&field.field) || !plan.inputs.contains_key(&input) {
            return Err(Refusal::InvalidInput);
        }
        // A singleton is decided by the first two keys of its own range.
        let existing = {
            let mut rows = world
                .rows
                .range(RowKey::start(field.relation)..)
                .map(|(key, _)| key)
                .take_while(|key| key.relation == field.relation);
            let first = rows.next().cloned();
            if rows.next().is_some() {
                return Err(Refusal::InvalidInput);
            }
            first
        };
        let key = if let Some(key) = existing {
            key
        } else if relation.scope == Scope::PerSession {
            // Session state starts at its declared defaults and never travels in a release.
            let key = session_key(policy.instance, field.relation, policy.partition);
            let mut fields = PlanTable::new();
            for (&column, def) in &relation.fields {
                if let Some(c) = def.default {
                    let Constant::Value { value, .. } = &plan.constants[c.0 as usize] else {
                        return Err(Refusal::InvalidInput);
                    };
                    // A plan literal has public provenance. Reads add the
                    // field floor. Storing that floor as prior data would taint
                    // every other write in a blind overwrite's atomic batch.
                    fields.insert(column, crate::eval::constant_datum(value, public));
                }
            }
            world.rows.insert(
                key.clone(),
                Row {
                    existence: public.clone(),
                    fields,
                },
            );
            world
                .partitions
                .insert(key.clone(), policy.partition.to_le_bytes().to_vec());
            key
        } else {
            return Err(Refusal::Missing);
        };
        world.inputs.insert(input, (key, field.field));
    }
    Ok(())
}

pub(crate) fn parse_id(bytes: &[u8; 32]) -> Id {
    Id::from_bytes(*bytes)
}

/// Decodes a self-contained field with its resolved label on every component.
pub fn decode_field(
    plan: &ExecutablePlan,
    ty: TypeId,
    value: Stored,
    label: &TimedLabel,
) -> Result<Datum, Refusal> {
    decode(plan, ty, value, label, &PlanTable::new(), 0)
}

/// Whether a field holds a pattern reference that `decode` could not resolve. A
/// field of another type has other rules for a reason in place of its value. The
/// type of a `Writable<T | undefined>` is optional itself. Each other optional field
/// has a flag for that. A pattern inside any other value is never stored.
pub fn unresolved(plan: &ExecutablePlan, column: &FieldUse, value: &Datum) -> bool {
    let mut ty = plan.relations[&column.relation].fields[&column.field].ty.ty;
    let mut value = value;
    while let TypeDef::Optional { value: inner } = plan.types[ty.0 as usize] {
        ty = inner;
        if let Value::Some(present) = &*value.value {
            value = present;
        }
    }
    let pattern = matches!(
        plan.types[ty.0 as usize],
        TypeDef::Reference {
            kind: RefKind::PatternRef { .. }
        }
    );
    pattern && value.failed()
}

pub(super) fn decode(
    plan: &ExecutablePlan,
    ty: TypeId,
    value: schema::Value,
    label: &TimedLabel,
    references: &PlanTable<[u8; 32], RelationId>,
    depth: usize,
) -> Result<Datum, Refusal> {
    let mut decoder = Decoder {
        plan,
        targets: Targets {
            held: references,
            missing: MissingTarget::Refused,
        },
        refers: false,
        unheld: false,
    };
    decoder.value(ty, value, label, depth)
}

struct Decoder<'a> {
    plan: &'a ExecutablePlan,
    targets: Targets<'a>,
    /// Whether a value refers to a row.
    refers: bool,
    /// Whether it refers to one that `targets` does not hold.
    unheld: bool,
}

/// The stored relations of a type whose rows another row can refer to.
fn homes(
    plan: &ExecutablePlan,
    row_type: TypeId,
) -> impl Iterator<Item = (RelationId, &RelationDef)> {
    let relations = plan.relations.iter().map(|(&id, def)| (id, def));
    relations.filter(move |(_, def)| {
        def.row_type == row_type
            && def.source == RelationSource::Stored
            && def.scope != Scope::PerSession
    })
}

/// The row types that an optional reference in a value of a field can name.
fn optional_references(plan: &ExecutablePlan, field: &FieldType) -> Vec<TypeId> {
    let mut pending = vec![(field.ty, field.optional)];
    let mut seen = PlanKeys::new();
    let mut found = vec![];
    while let Some((ty, optional)) = pending.pop() {
        if !seen.insert((ty, optional)) {
            continue;
        }
        match &plan.types[ty.0 as usize] {
            TypeDef::Reference {
                kind:
                    RefKind::RowRef { row_type }
                    | RefKind::FieldRef { row_type, .. }
                    | RefKind::Writable { row_type, .. },
            } if optional => found.push(*row_type),
            TypeDef::Optional { value } => pending.push((*value, true)),
            TypeDef::Array { element } | TypeDef::Available { value: element } => {
                pending.push((*element, false));
            }
            TypeDef::Row { fields } => {
                pending.extend(fields.values().map(|field| (field.ty, field.optional)));
            }
            TypeDef::Record { fields } => {
                pending.extend(fields.values().map(|field| (field.ty, field.optional)));
            }
            TypeDef::Union { cases } => pending.extend(cases.values().map(|&case| (case, false))),
            _ => {}
        }
    }
    found
}

/// The relations whose rows an optional reference in a row of `relation` can
/// name. The reference reads as absent after the row is removed (DATA-15).
pub fn optional_targets(
    plan: &ExecutablePlan,
    relation: RelationId,
) -> std::collections::BTreeSet<RelationId> {
    let fields = plan.relations[&relation].fields.values();
    let targets = fields.flat_map(|field| optional_field_targets(plan, &field.ty));
    targets.collect()
}

/// The same for an optional reference in one field.
pub fn optional_field_targets(
    plan: &ExecutablePlan,
    field: &FieldType,
) -> impl Iterator<Item = RelationId> {
    let types = optional_references(plan, field).into_iter();
    types.flat_map(|row_type| homes(plan, row_type).map(|(id, _)| id))
}

/// Whether the members of a role may know of a row of the relation.
fn has_readers_by_role(plan: &ExecutablePlan, def: &RelationDef) -> bool {
    let policies = [def.policies.existence, def.policies.write_ceiling];
    let policies = policies.into_iter().flatten().map(|id| &plan.policies[&id]);
    let clauses = policies.flat_map(|policy| &policy.confidentiality.clauses);
    let atoms = clauses.flat_map(|clause| &clause.alternatives);
    let mut parameters = atoms.flat_map(|atom| &atom.parameters);
    parameters.any(|parameter| matches!(parameter, AtomParameter::Input { .. }))
}

/// Applies DATA-15 to the references of a decoded value.
///
/// Nothing in a reference says which relation held a row that is gone, so it is
/// taken for one of the first relation of its type, and a read that finds
/// nothing has the label of all of them.
///
/// A row that this reader may not know of is treated in the same way, also if
/// the image has it. So the reader does not learn that the row exists or that
/// somebody removes it. The label of the row itself decides, because evidence
/// can release a row to somebody who is not a reader of its relation.
///
/// An optional field reads as absent only if whoever reads the reference may know
/// of the rows in those relations. Otherwise the reference stays, and a read
/// through it fails.
struct References<'a> {
    plan: &'a ExecutablePlan,
    world: &'a World,
    /// The scope of the field that holds the reference.
    scope: Scope,
    /// Whether a row exists that `world` can lack.
    held: Held<'a>,
    /// Whether the image has every row of a relation that the reader can have.
    loaded: Loaded<'a>,
    reader: &'a commonfabric_core_kernel::Clearance,
    labels: &'a mut LabelDictionary,
    /// The rows that a read does not find, each with the label of that read.
    gone: Gone,
}

impl References<'_> {
    /// Whether the value names a row that this reader does not find.
    fn any_missing(&mut self, value: &Datum) -> Result<bool, Refusal> {
        if let Value::Reference(Reference::Row(key) | Reference::Field { row: key, .. }) =
            &*value.value
        {
            return self.is_missing(key);
        }
        for value in value.children() {
            if self.any_missing(value)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn settle(&mut self, ty: &FieldType, value: &mut Datum) -> Result<(), Refusal> {
        // An optional column can have a presence wrapper of its own.
        if crate::eval::types::content(self.plan, ty, value).is_some()
            && let Value::Some(inner) = Rc::make_mut(&mut value.value)
        {
            self.visit(ty.ty, true, inner)?;
            return self.unwrap(value);
        }
        self.visit(ty.ty, ty.optional, value)
    }

    fn visit(&mut self, ty: TypeId, optional: bool, value: &mut Datum) -> Result<(), Refusal> {
        let plan = self.plan;
        let label = value.label.clone();
        match (&plan.types[ty.0 as usize], Rc::make_mut(&mut value.value)) {
            (
                TypeDef::Reference {
                    kind:
                        RefKind::RowRef { row_type }
                        | RefKind::FieldRef { row_type, .. }
                        | RefKind::Writable { row_type, .. },
                },
                Value::Reference(Reference::Row(key) | Reference::Field { row: key, .. }),
            ) => {
                let Some((home, bound, known)) = self.missing(*row_type, key, &label)? else {
                    return Ok(());
                };
                if key.relation != home {
                    key.relation = home;
                }
                self.gone.insert(key.clone(), bound.clone());
                if optional && known {
                    // Whoever wrote the reference did not write that the row is gone.
                    let label = crate::cfc::join(self.labels, &label, &bound)?;
                    *value = Datum::new(Value::Undefined, label);
                }
            }
            (TypeDef::Optional { value: ty }, Value::Some(inner)) => {
                self.visit(*ty, true, inner)?;
                self.unwrap(value)?;
            }
            (TypeDef::Available { value: ty }, Value::Some(inner)) => {
                self.visit(*ty, false, inner)?;
            }
            (TypeDef::Row { fields }, Value::Record(values)) => {
                for (id, value) in values.iter_mut() {
                    self.settle(&fields[&FieldId(*id)], value)?;
                }
            }
            (TypeDef::Array { element }, Value::Array(items)) => {
                for item in items {
                    self.visit(*element, false, item)?;
                }
            }
            (TypeDef::Record { fields }, Value::Record(values)) => {
                for (id, value) in values.iter_mut() {
                    self.settle(&fields[id], value)?;
                }
            }
            (TypeDef::Union { cases }, Value::Union { tag, payload }) => {
                self.visit(cases[tag], false, payload)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// An optional value whose content is absent is absent itself.
    fn unwrap(&mut self, value: &mut Datum) -> Result<(), Refusal> {
        if let Value::Some(inner) = &*value.value
            && matches!(*inner.value, Value::Undefined)
        {
            let label = crate::cfc::join(self.labels, &value.label, &inner.label)?;
            *value = Datum::new(Value::Undefined, label);
        }
        Ok(())
    }

    /// The relation that a missing row is taken for, the label of a read that
    /// finds nothing, and whether whoever reads the reference may know that the
    /// row is gone. Nothing if the reader finds the row or the image cannot tell.
    fn missing(
        &mut self,
        row_type: TypeId,
        key: &RowKey,
        label: &TimedLabel,
    ) -> Result<Option<(RelationId, TimedLabel, bool)>, Refusal> {
        if !self.is_missing(key)? {
            return Ok(None);
        }
        let mut home = None;
        let mut known = true;
        let mut bound = self.labels.public();
        for (relation, def) in homes(self.plan, row_type) {
            if !(self.loaded)(relation)? {
                return Ok(None);
            }
            home.get_or_insert(relation);
            // The image has no rows of other people, and their rows are not gone.
            known &= def.scope == Scope::PerSpace || self.scope != Scope::PerSpace;
            known &= !self.world.unlent.contains(&relation);
            // A row keeps the readers of the time at which it was made, and the
            // members of a role can be others now.
            known &= !has_readers_by_role(self.plan, def);
            let membership = crate::cfc::membership_bound(self.world, relation, self.labels)?;
            bound = crate::cfc::join(self.labels, &bound, &membership)?;
        }
        known &= match self.scope {
            Scope::PerSession => self.labels.can_access_id(self.reader, &bound),
            Scope::PerSpace | Scope::PerUser => self.labels.can_write_ids(&bound, label),
        }
        .map_err(|_| Refusal::Refused)?;
        Ok(Some((home.unwrap_or(key.relation), bound, known)))
    }

    /// Whether the row does not exist, or this reader may not know of it.
    fn is_missing(&mut self, key: &RowKey) -> Result<bool, Refusal> {
        if self.world.omitted.contains_key(key) {
            return Ok(true);
        }
        let Some(row) = self.world.rows.get(key) else {
            return Ok(!(self.held)(key));
        };
        let known = self.labels.can_access_id(self.reader, &row.existence);
        Ok(!known.map_err(|_| Refusal::Refused)?)
    }
}

impl Decoder<'_> {
    fn row(&mut self, row_type: TypeId, id: &[u8; 32]) -> Result<RowKey, Refusal> {
        let held = self.targets.held.get(id);
        self.refers = true;
        self.unheld |= held.is_none();
        let relation = match (held, self.targets.missing) {
            (Some(&relation), _) => {
                let def = self.plan.relations.get(&relation);
                def.filter(|def| def.row_type == row_type).map(|_| relation)
            }
            (None, MissingTarget::Refused) => None,
            (None, _) => homes(self.plan, row_type).map(|(id, _)| id).next(),
        };
        Ok(RowKey {
            relation: relation.ok_or(Refusal::Refused)?,
            id: parse_id(id),
        })
    }

    fn value(
        &mut self,
        ty: TypeId,
        value: schema::Value,
        label: &TimedLabel,
        depth: usize,
    ) -> Result<Datum, Refusal> {
        if depth >= 32 {
            return Err(Refusal::Limit);
        }
        use schema::Value as S;
        let plan = self.plan;
        let ty = plan.types.get(ty.0 as usize).ok_or(Refusal::InvalidInput)?;
        let depth = depth + 1;
        let value = match (ty, value) {
            (TypeDef::Unit, S::Unit) => Value::Undefined,
            (TypeDef::Null, S::Unit) => Value::Null,
            (TypeDef::Bool, S::Bool(value)) => Value::Bool(value),
            (TypeDef::Int, S::Int(value)) => Value::Int(value),
            (TypeDef::Number, S::Number(value)) => {
                Value::Number(Number::new(f64::from_bits(value)))
            }
            (TypeDef::Decimal { scale: expected }, S::Decimal { coefficient, scale })
                if expected == &scale =>
            {
                Value::Decimal { coefficient, scale }
            }
            (TypeDef::Time, S::Int(value)) => Value::Time(value),
            (TypeDef::Date, S::Int(value)) => Value::Date(value),
            (TypeDef::String, S::Text(value)) => {
                Value::Text(Text::from_index_key(&value).map_err(|_| Refusal::InvalidInput)?)
            }
            (TypeDef::Principal, S::Text(value) | S::Opaque(value)) => {
                Value::Principal(Text::from_index_key(&value).map_err(|_| Refusal::InvalidInput)?)
            }
            (TypeDef::Bytes, S::Bytes(value)) => Value::Bytes(Bytes(value)),
            (TypeDef::Opaque, S::Opaque(value)) => Value::Opaque(Bytes(value)),
            (TypeDef::Blob, S::Blob(value)) => Value::Blob(value),
            (TypeDef::Enum { cases }, S::Enum(value)) if cases.contains_key(&value) => {
                Value::Enum(value)
            }
            (
                TypeDef::Reference {
                    kind: RefKind::RowRef { row_type },
                },
                S::Ref(id),
            ) => Value::Reference(Reference::Row(self.row(*row_type, &id)?)),
            (
                TypeDef::Reference {
                    kind: RefKind::Verb { .. } | RefKind::Instance { .. },
                },
                S::Ref(id),
            ) => Value::Reference(Reference::Handle(parse_id(&id))),
            // Only the directory resolves a pattern reference (DATA-72). For
            // everything else the value is `unresolved`, and the row is not.
            (
                TypeDef::Reference {
                    kind: RefKind::PatternRef { .. },
                },
                S::Ref(_),
            ) => Value::Reason(UnavailableReason::Error),
            (TypeDef::Reference { kind }, S::Ref(id)) => {
                let (RefKind::Writable { field, row_type } | RefKind::FieldRef { field, row_type }) =
                    kind
                else {
                    return Err(Refusal::Refused);
                };
                Value::Reference(Reference::Field {
                    row: self.row(*row_type, &id)?,
                    field: *field,
                    writable: matches!(kind, RefKind::Writable { .. }),
                })
            }
            (TypeDef::Array { element }, S::Array(items)) => {
                Value::Array(try_map(items, |item| {
                    item.map(|item| self.value(*element, item, label, depth))
                        .unwrap_or_else(|| Ok(Datum::new(Value::Undefined, label.clone())))
                })?)
            }
            (TypeDef::Record { fields }, S::Record(values)) => {
                let mut record = Vec::with_capacity(values.len());
                for (id, value) in values {
                    let field = fields.get(&id).ok_or(Refusal::InvalidInput)?;
                    record.push((id, self.value(field.ty, value, label, depth)?));
                }
                let populated = record.len();
                for (&id, field) in fields {
                    if !field.optional
                        && matches!(plan.types[field.ty.0 as usize], TypeDef::Optional { .. })
                        && record[..populated]
                            .binary_search_by_key(&id, |(key, _)| *key)
                            .is_err()
                    {
                        record.push((id, Datum::new(Value::Undefined, label.clone())));
                    }
                }
                Value::Record(crate::table(record))
            }
            (TypeDef::Optional { value: inner }, value) => {
                Value::Some(self.value(*inner, value, label, depth)?)
            }
            (TypeDef::Union { cases }, S::Union(tag, value)) => {
                let ty = *cases.get(&tag).ok_or(Refusal::InvalidInput)?;
                let payload = value
                    .map(|value| self.value(ty, *value, label, depth))
                    .transpose()?
                    .unwrap_or_else(|| Datum::new(Value::Undefined, label.clone()));
                Value::Union { tag, payload }
            }
            (
                TypeDef::Vector {
                    source: VectorSource::Numbers,
                },
                S::Vector(values),
            ) => Value::Vector {
                origin: VectorOrigin::Numbers,
                components: try_map(values, |value| {
                    Component::new(f32::from_bits(value)).map_err(|_| Refusal::InvalidInput)
                })?,
            },
            _ => return Err(Refusal::InvalidInput),
        };
        Ok(Datum::new(value, label.clone()))
    }
}

#[test]
fn confirmed_rows_merge_last_edits_in_relation_and_id_order() {
    let relation = RelationId(1);
    let lineage = LineageId([0; 32]);
    let row = |id, version| image::Row {
        id: [id; 32],
        version,
        ..Default::default()
    };
    let image = image::SubscriptionImage::load(vec![(
        RelationKey { relation, lineage },
        Default::default(),
        vec![row(4, 1), row(2, 1), row(6, 1)],
    )])
    .unwrap();
    let confirmed = Confirmed {
        image,
        relations: vec![relation],
        principals: Default::default(),
        lineage,
    };
    let put = |relation, id, version| {
        RowEdit::Put(Box::new(ConfirmedRow {
            relation,
            row: row(id, version),
        }))
    };
    let edits = [
        put(relation, 4, 2),
        put(RelationId(2), 2, 1),
        put(relation, 3, 1),
        RowEdit::Remove {
            relation,
            id: [4; 32],
        },
        RowEdit::Remove {
            relation,
            id: [6; 32],
        },
        put(relation, 6, 3),
        put(RelationId(0), 2, 1),
    ];
    let keys = |edits: &[RowEdit]| {
        confirmed
            .rows(edits)
            .into_iter()
            .map(|r| (r.relation.0, r.row.id[0], r.row.version))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        keys(&edits),
        [(0, 2, 1), (1, 2, 1), (1, 3, 1), (1, 6, 3), (2, 2, 1)]
    );
    assert_eq!(keys(&[]), [(1, 2, 1), (1, 4, 1), (1, 6, 1)]);
}

#[test]
fn refreshing_a_value_shares_the_order_until_its_place_changes() {
    use crate::browser_fixture as fixture;

    let plan = fixture::fixture();
    let policy = super::BrowserPolicy::default();
    let mut labels = LabelDictionary::new();
    let classes = PlanTable::new();
    let placed = |version, place: Option<u64>| {
        let mut row = fixture::confirmed(1, version);
        row.row.occurrence = place.map(|p| p.to_be_bytes().to_vec());
        row
    };
    let rows = vec![placed(1, Some(4))];
    let initial = Refresh::first(&rows)
        .unwrap()
        .decode(&policy, &plan, &mut labels, &classes)
        .unwrap();
    let confirmed = Confirmed::new(&plan, rows).unwrap();
    for place in [Some(4), Some(9), None] {
        let edits = [RowEdit::Put(Box::new(placed(2, place)))];
        let next = initial
            .refresh(&confirmed, &edits)
            .unwrap()
            .decode(&policy, &plan, &mut labels, &classes)
            .unwrap();
        assert_eq!(next.order.values().next().map(|p| p.0), place);
        #[cfg(not(target_arch = "wasm32"))]
        assert_eq!(
            std::ptr::eq(&*initial.order, &*next.order),
            place == Some(4)
        );
    }
}

#[test]
fn removing_a_target_keeps_the_rows_that_refer_to_it() {
    use crate::browser_fixture as fixture;

    let mut plan = fixture::fixture();
    plan.relations
        .get_mut(&fixture::REL)
        .unwrap()
        .fields
        .get_mut(&fixture::KEY)
        .unwrap()
        .ty
        .ty = fixture::REF;
    let referenced = |id| {
        let mut row = fixture::confirmed(id, 1);
        row.row.fields.insert(0, Stored::Ref([2; 32]));
        row
    };
    let mut labels = LabelDictionary::new();
    let policy = super::BrowserPolicy::default();
    let classes = PlanTable::new();
    let initial = vec![referenced(2)];
    let first = Refresh::first(&initial)
        .unwrap()
        .decode(&policy, &plan, &mut labels, &classes)
        .unwrap();
    let mut confirmed = Confirmed::new(&plan, initial).unwrap();
    let edits = vec![RowEdit::Put(Box::new(referenced(1)))];
    let next = first
        .refresh(&confirmed, &edits)
        .unwrap()
        .decode(&policy, &plan, &mut labels, &classes)
        .unwrap();
    confirmed.stage(edits).unwrap();
    confirmed.finish(true);
    let remove = RowEdit::Remove {
        relation: fixture::REL,
        id: [2; 32],
    };
    // The browser keeps the other row. It cannot tell whether the target is gone.
    let edits = [remove];
    let refresh = next.refresh(&confirmed, &edits).unwrap();
    let last = refresh
        .decode(&policy, &plan, &mut labels, &classes)
        .unwrap();
    assert_eq!(last.rows.len(), 1);
    let world = last.world(&policy, &plan, &mut labels, &classes).unwrap();
    assert!(world.partial);
    let (_, row) = world.rows.iter().next().unwrap();
    let target = RowKey {
        relation: fixture::REL,
        id: parse_id(&[2; 32]),
    };
    assert_eq!(
        *row.fields[&fixture::KEY].value,
        Value::Reference(Reference::Row(target))
    );
}

#[test]
fn expired_rows_cannot_reserve_ids_in_unloaded_relations() {
    use crate::browser_fixture as fixture;

    let plan = fixture::fixture();
    let mut labels = LabelDictionary::new();
    let decoded = Refresh::first(&[])
        .unwrap()
        .decode(&Default::default(), &plan, &mut labels, &PlanTable::new())
        .unwrap();
    let confirmed = Confirmed::new(&plan, []).unwrap();
    let mut row = fixture::confirmed(1, 1);
    row.row.expiry = Some(-1);
    row.relation = RelationId(9);
    let mut edits = vec![RowEdit::Put(Box::new(row))];
    assert!(matches!(
        decoded.refresh(&confirmed, &edits),
        Err(Refusal::InvalidInput)
    ));
    edits.push(RowEdit::Remove {
        relation: fixture::REL,
        id: [2; 32],
    });
    assert!(matches!(
        decoded.refresh(&confirmed, &edits),
        Err(Refusal::InvalidInput)
    ));
}
