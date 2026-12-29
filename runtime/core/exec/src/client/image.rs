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

/// The confirmed image owns the bytes. Only the current subscription keeps
/// decoded values, never a clearance, a policy decision or a speculative write.
pub(super) struct Decoded {
    pub index: RowIndex,
    rows: SnapshotTable<Row>,
    order: SnapshotTable<(u64, TimedLabel)>,
    partitions: RowTable<Vec<u8>>,
    gone: crate::runtime::Versioned<RowTable<()>>,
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

/// A deletion can invalidate a reference anywhere, including a nested field.
/// Validate that complete image again. Otherwise existing references keep
/// their targets and the changed rows can refer to any new row in this batch.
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
        world.gone = self.gone.clone();
    }

    pub fn world(
        &self,
        policy: &super::BrowserPolicy,
        plan: &ExecutablePlan,
        dictionary: &mut LabelDictionary,
        classes: &PlanTable<u32, TimedLabel>,
    ) -> Result<World, Refusal> {
        let mut world = World::default();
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
        if let Some(previous) = self.previous {
            previous.copy_into(&mut world);
            for row in &self.rows {
                // A replacement can drop its occurrence or already be expired.
                let key = RowKey {
                    relation: row.relation,
                    id: parse_id(&row.row.id),
                };
                if world.row_order.contains_key(&key) {
                    world.row_order.remove(&key);
                }
            }
            self.index.expire(&mut world, policy.time);
        }
        let public = dictionary.public();
        update_rows(
            &mut world,
            policy,
            plan,
            self.rows,
            classes,
            &public,
            &self.index.references,
        )?;
        let decoded = Decoded {
            index: self.index,
            rows: world.rows.clone(),
            order: world.row_order.clone(),
            partitions: world.partitions.clone(),
            gone: world.gone.clone(),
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
    let mut world = World::default();
    let public = dictionary.public();
    crate::cfc::resolve(plan, policy, classes, dictionary, &mut world)?;
    let rows: Vec<_> = rows.into_iter().collect();
    let references = reference_map(&rows)?;
    update_rows(
        &mut world,
        policy,
        plan,
        rows,
        classes,
        &public,
        &references,
    )?;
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
    let label = |class: u32| {
        if class == 0 {
            Ok(public.clone())
        } else {
            classes.get(&class).cloned().ok_or(Refusal::Refused)
        }
    };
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
            world
                .row_order
                .insert(key.clone(), (u64::from_be_bytes(bytes), existence.clone()));
        }
        let mut fields = Vec::with_capacity(row.fields.len());
        for (id, mut value) in row.fields {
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
            let mut marked = Default::default();
            super::gone::marked(plan, field.ty.ty, &mut value, &mut marked, &mut world.gone)?;
            let mut value = decode(plan, field.ty.ty, value, &field_label, references, 0)?;
            if !marked.is_empty() {
                // The image can have the row and the reader may still not know it.
                let mut gone = |key: &RowKey| marked.contains(key.id.as_bytes());
                super::gone::forget(plan, &field.ty, &mut value, &mut gone, &mut world.gone);
            }
            fields.push((id, value));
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
    Ok(())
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

pub(super) fn decode(
    plan: &ExecutablePlan,
    ty: TypeId,
    value: schema::Value,
    label: &TimedLabel,
    references: &PlanTable<[u8; 32], RelationId>,
    depth: usize,
) -> Result<Datum, Refusal> {
    if depth >= 32 {
        return Err(Refusal::Limit);
    }
    use schema::Value as S;
    let ty = plan.types.get(ty.0 as usize).ok_or(Refusal::InvalidInput)?;
    let child = |ty, value| decode(plan, ty, value, label, references, depth + 1);
    let value = match (ty, value) {
        (TypeDef::Unit, S::Unit) => Value::Undefined,
        (TypeDef::Null, S::Unit) => Value::Null,
        (TypeDef::Bool, S::Bool(value)) => Value::Bool(value),
        (TypeDef::Int, S::Int(value)) => Value::Int(value),
        (TypeDef::Number, S::Number(value)) => Value::Number(Number::new(f64::from_bits(value))),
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
        ) => {
            let relation = *references.get(&id).ok_or(Refusal::Refused)?;
            if plan
                .relations
                .get(&relation)
                .is_none_or(|def| def.row_type != *row_type)
            {
                return Err(Refusal::Refused);
            }
            Value::Reference(Reference::Row(RowKey {
                relation,
                id: parse_id(&id),
            }))
        }
        // The host found no row for this reference (`mark_gone`). It still
        // equals only itself, and nothing can be read through it.
        (
            TypeDef::Reference {
                kind:
                    kind @ (RefKind::RowRef { row_type }
                    | RefKind::Writable { row_type, .. }
                    | RefKind::FieldRef { row_type, .. }),
            },
            S::Opaque(id),
        ) => {
            let id = id.try_into().map_err(|_| Refusal::InvalidInput)?;
            let row = RowKey {
                relation: super::gone::relation(plan, *row_type).ok_or(Refusal::InvalidInput)?,
                id: Id::from_bytes(id),
            };
            Value::Reference(match kind {
                RefKind::Writable { field, .. } | RefKind::FieldRef { field, .. } => {
                    Reference::Field {
                        row,
                        field: *field,
                        writable: matches!(kind, RefKind::Writable { .. }),
                    }
                }
                _ => Reference::Row(row),
            })
        }
        (
            TypeDef::Reference {
                kind: RefKind::Verb { .. } | RefKind::Instance { .. },
            },
            S::Ref(id),
        ) => Value::Reference(Reference::Handle(parse_id(&id))),
        (TypeDef::Reference { kind }, S::Ref(id)) => {
            let (RefKind::Writable { field, row_type } | RefKind::FieldRef { field, row_type }) =
                kind
            else {
                return Err(Refusal::Refused);
            };
            let relation = *references.get(&id).ok_or(Refusal::Refused)?;
            if plan
                .relations
                .get(&relation)
                .is_none_or(|def| def.row_type != *row_type)
            {
                return Err(Refusal::Refused);
            }
            Value::Reference(Reference::Field {
                row: RowKey {
                    relation,
                    id: parse_id(&id),
                },
                field: *field,
                writable: matches!(kind, RefKind::Writable { .. }),
            })
        }
        (TypeDef::Array { element }, S::Array(items)) => Value::Array(try_map(items, |item| {
            item.map(|item| child(*element, item))
                .unwrap_or_else(|| Ok(Datum::new(Value::Undefined, label.clone())))
        })?),
        (TypeDef::Record { fields }, S::Record(values)) => {
            let mut record = try_map(values, |(id, value)| {
                Ok((
                    id,
                    child(fields.get(&id).ok_or(Refusal::InvalidInput)?.ty, value)?,
                ))
            })?;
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
        (TypeDef::Optional { value: inner }, value) => Value::Some(child(*inner, value)?),
        (TypeDef::Union { cases }, S::Union(tag, value)) => {
            let ty = *cases.get(&tag).ok_or(Refusal::InvalidInput)?;
            let payload = value
                .map(|value| child(ty, *value))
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
fn removing_a_target_revalidates_unchanged_references() {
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
    let result =
        next.refresh(&confirmed, &[remove])
            .unwrap()
            .decode(&policy, &plan, &mut labels, &classes);
    assert!(matches!(result, Err(Refusal::Refused)));
    assert_eq!(next.rows.len(), 2);
}

/// The host sends a row again if a row that it names goes or comes back.
#[test]
fn a_row_that_comes_back_is_not_absent_any_more() {
    use crate::browser_fixture as fixture;

    let mut plan = fixture::fixture();
    let relation = plan.relations.get_mut(&fixture::REL).unwrap();
    relation.fields.get_mut(&fixture::KEY).unwrap().ty.ty = fixture::REF;
    let naming = |version, target: Stored| {
        let mut row = fixture::confirmed(1, version);
        row.row.fields.insert(0, target);
        row
    };
    let mut target = fixture::confirmed(2, 1);
    target.row.fields.insert(0, Stored::Ref([2; 32]));
    let put = |row| RowEdit::Put(Box::new(row));
    let mut labels = LabelDictionary::new();
    let (policy, classes) = (super::BrowserPolicy::default(), PlanTable::new());
    let initial = vec![naming(1, Stored::Opaque(vec![2; 32]))];
    let first = Refresh::first(&initial).unwrap();
    let first = first.decode(&policy, &plan, &mut labels, &classes).unwrap();
    assert_eq!(first.gone.len(), 1);
    let confirmed = Confirmed::new(&plan, initial).unwrap();
    let edits = [put(target), put(naming(2, Stored::Ref([2; 32])))];
    let next = first.refresh(&confirmed, &edits).unwrap();
    let next = next.decode(&policy, &plan, &mut labels, &classes).unwrap();
    assert_eq!((next.rows.len(), next.gone.len()), (2, 0));
}

/// A value of another type can have the bytes of a row's identifier.
#[test]
fn only_a_reference_marks_a_row_as_absent() {
    use crate::browser_fixture as fixture;
    use commonfabric_core_ir::plan::TypeId;

    const ROW: [u8; 32] = [2; 32];
    let mut plan = fixture::fixture();
    let mut add = |ty| {
        plan.types.push(ty);
        TypeId(plan.types.len() as u32 - 1)
    };
    let opaque = add(TypeDef::Opaque);
    let record = add(TypeDef::Record {
        fields: [
            (1, fixture::field(opaque)),
            (2, fixture::field(fixture::REF)),
        ]
        .into(),
    });
    let relation = plan.relations.get_mut(&fixture::REL).unwrap();
    relation.fields.get_mut(&fixture::KEY).unwrap().ty.ty = record;
    for (reference, gone) in [(Stored::Ref(ROW), 0), (Stored::Opaque(ROW.to_vec()), 1)] {
        let mut row = fixture::confirmed(1, 1);
        let pair = [(1, Stored::Opaque(ROW.to_vec())), (2, reference)];
        row.row.fields.insert(0, Stored::Record(pair.into()));
        let references = [(ROW, fixture::REL)].into_iter().collect();
        let mut world = World::default();
        update_rows(
            &mut world,
            &Default::default(),
            &plan,
            vec![row],
            &PlanTable::new(),
            &LabelDictionary::new().public(),
            &references,
        )
        .unwrap();
        assert_eq!(world.gone.len(), gone);
    }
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
