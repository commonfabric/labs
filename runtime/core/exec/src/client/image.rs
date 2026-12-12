//! Confirmed rows in the portable memory image.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::{
    image,
    schema::{self, RelationKey},
};

use crate::{Datum, Reference, Refusal, Row, RowKey, Value, World};

/// One confirmed row in a plan-local stored relation.
#[derive(Clone, Debug)]
pub struct ConfirmedRow {
    pub relation: RelationId,
    pub row: image::Row,
}

/// Replacement or removal of one confirmed row.
#[derive(Clone, Debug)]
pub enum RowEdit {
    Put(Box<ConfirmedRow>),
    PutSupport(Box<ConfirmedRow>),
    Remove { relation: RelationId, id: [u8; 32] },
}

pub(super) struct Confirmed {
    image: image::MemoryImage,
    relations: Vec<RelationId>,
    handles: BTreeSet<(RelationId, u32)>,
    lineage: LineageId,
}

impl Confirmed {
    pub fn new(
        plan: &ExecutablePlan,
        rows: impl IntoIterator<Item = ConfirmedRow>,
    ) -> Result<Self, Refusal> {
        let positions = image::Positions::default();
        let mut image = image::MemoryImage::new(positions.clone());
        let mut grouped = BTreeMap::<_, Vec<_>>::new();
        let mut handles = BTreeSet::new();
        for ConfirmedRow { relation, row } in rows {
            if !plan.relations.contains_key(&relation) {
                return Err(Refusal::InvalidInput);
            }
            grouped.entry(relation).or_default().push(row);
        }
        let relations = plan.relations.keys().copied().collect();
        for (&relation, definition) in &plan.relations {
            let relation_key = RelationKey {
                relation,
                lineage: plan.header.lineage,
            };
            let mut fields = BTreeMap::new();
            for (field, def) in &definition.fields {
                let kind = column(plan, def.ty.ty).unwrap_or_else(|| {
                    handles.insert((relation, field.0));
                    image::FieldKind::Value(schema::key::Kind::Opaque)
                });
                fields.insert(field.0, kind);
            }
            let spec = image::RelationColumnSpec {
                fields,
                indexes: BTreeMap::new(),
            };
            let mut rows = grouped.remove(&relation).unwrap_or_default();
            for row in &mut rows {
                pack_handles(&handles, relation, row);
            }
            let relation_image = image
                .accounting()
                .build_relation(relation_key, &spec, rows)
                .map_err(|_| Refusal::InvalidInput)?;
            image
                .install_relation(relation_image, &positions, &[])
                .map_err(|_| Refusal::InvalidInput)?;
        }
        Ok(Self {
            image,
            relations,
            handles,
            lineage: plan.header.lineage,
        })
    }

    pub fn stage(&mut self, edits: Vec<RowEdit>) -> Result<(), Refusal> {
        let positions = self.image.sequenced().positions();
        let changes = edits
            .into_iter()
            .map(|edit| match edit {
                RowEdit::Put(row) | RowEdit::PutSupport(row) => {
                    let ConfirmedRow { relation, mut row } = *row;
                    pack_handles(&self.handles, relation, &mut row);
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
            })
            .collect();
        self.image
            .sequence(image::DeltaBatch {
                positions: image::PositionDelta {
                    generation: positions.generation,
                    batch: positions.batch.checked_add(1).ok_or(Refusal::Limit)?,
                    space_position: positions.space_position,
                    partitions: BTreeMap::new(),
                },
                changes,
            })
            .map_err(|_| Refusal::InvalidInput)
    }

    pub fn finish(&mut self, committed: bool) {
        if committed {
            self.image.publish_durable();
        } else {
            self.image.abort_sequenced();
        }
    }

    pub fn rows(&self, edits: Vec<RowEdit>) -> Vec<ConfirmedRow> {
        let mut rows = BTreeMap::new();
        for &relation in &self.relations {
            let key = RelationKey {
                relation,
                lineage: self.lineage,
            };
            if let Some(image) = self.image.sequenced().relation(key) {
                for slot in image.slots() {
                    if let Some(mut row) = image.row(slot) {
                        for (&field, value) in &mut row.fields {
                            if self.handles.contains(&(relation, field))
                                && let schema::Value::Opaque(bytes) = value
                            {
                                *value = schema::Value::Ref(
                                    bytes.as_slice().try_into().expect("packed identifier"),
                                );
                            }
                        }
                        rows.insert((relation, row.id), ConfirmedRow { relation, row });
                    }
                }
            }
        }
        for edit in edits {
            match edit {
                RowEdit::Put(row) | RowEdit::PutSupport(row) => {
                    rows.insert((row.relation, row.row.id), *row);
                }
                RowEdit::Remove { relation, id } => {
                    rows.remove(&(relation, id));
                }
            }
        }
        rows.into_values().collect()
    }
}

// Verb handles and references with multiple possible target relations are
// opaque identities in the image. A typed inverse index would require one target.
fn pack_handles(handles: &BTreeSet<(RelationId, u32)>, relation: RelationId, row: &mut image::Row) {
    for (&field, value) in &mut row.fields {
        if handles.contains(&(relation, field))
            && let schema::Value::Ref(id) = value
        {
            *value = schema::Value::Opaque(id.to_vec());
        }
    }
}

fn column(plan: &ExecutablePlan, ty: TypeId) -> Option<image::FieldKind> {
    use schema::key::Kind as K;
    Some(image::FieldKind::Value(match &plan.types[ty.0 as usize] {
        TypeDef::Unit => K::Unit,
        TypeDef::Bool => K::Bool,
        TypeDef::Number => K::Number,
        TypeDef::Int | TypeDef::Time | TypeDef::Date => K::Int,
        TypeDef::Decimal { scale } => K::Decimal(*scale),
        TypeDef::String | TypeDef::Principal => K::Text,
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
                return Some(image::FieldKind::Ref(RelationKey {
                    relation,
                    lineage: plan.header.lineage,
                }));
            }
            return None;
        }
        TypeDef::Reference { .. } => return None,
        TypeDef::Enum { .. } => K::Enum,
        TypeDef::Opaque => K::Opaque,
        TypeDef::Optional { value } => return column(plan, *value),
        _ => K::Compound,
    }))
}

pub fn materialize(
    policy: &super::BrowserPolicy,
    plan: &ExecutablePlan,
    rows: impl IntoIterator<Item = ConfirmedRow>,
    dictionary: &mut LabelDictionary,
    classes: &BTreeMap<u32, TimedLabel>,
) -> Result<World, Refusal> {
    let mut world = World::default();
    let public = dictionary.public();
    crate::cfc::resolve(plan, policy, classes, dictionary, &mut world)?;
    let rows: Vec<_> = rows.into_iter().collect();
    let mut references = BTreeMap::new();
    for ConfirmedRow { relation, row } in &rows {
        if references.insert(row.id, *relation).is_some() {
            return Err(Refusal::InvalidInput);
        }
    }
    let label = |class: u32| {
        if class == 0 {
            Ok(public.clone())
        } else {
            classes.get(&class).cloned().ok_or(Refusal::Refused)
        }
    };
    for ConfirmedRow { relation, row } in rows {
        if row
            .expiry
            .is_some_and(|end| end <= 0 || end as u64 <= policy.time)
        {
            continue;
        }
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
        let mut fields = BTreeMap::new();
        for (id, value) in row.fields {
            let id = FieldId(id);
            let field = definition.fields.get(&id).ok_or(Refusal::InvalidInput)?;
            let field_label = label(
                row.field_labels
                    .get(&id.0)
                    .copied()
                    .unwrap_or(row.labels.derived),
            )?;
            fields.insert(
                id,
                decode(plan, field.ty.ty, value, &field_label, &references, 0)?,
            );
        }
        for (id, class) in row.field_labels {
            if !definition.fields.contains_key(&FieldId(id)) {
                return Err(Refusal::InvalidInput);
            }
            if let std::collections::btree_map::Entry::Vacant(entry) = fields.entry(FieldId(id)) {
                entry.insert(Datum::new(Value::Undefined, label(class)?));
            }
        }
        world.rows.insert(key, Row { existence, fields });
    }
    for (&input, field) in &policy.inputs {
        let relation = plan
            .relations
            .get(&field.relation)
            .ok_or(Refusal::Missing)?;
        if !relation.fields.contains_key(&field.field) || !plan.inputs.contains_key(&input) {
            return Err(Refusal::InvalidInput);
        }
        if relation.scope == Scope::PerSession
            && !world.rows.keys().any(|key| key.relation == field.relation)
        {
            // Session state starts at its declared defaults and never travels in a release.
            use commonfabric_core_ir::identity::{Cause, Partition, SpaceIdentity, mint};
            // These IDs are local to one browser image and never confer authority.
            let mut site = plan.header.lineage.0;
            site[..4].copy_from_slice(&field.relation.0.to_le_bytes());
            let partition = policy
                .partition
                .to_string()
                .encode_utf16()
                .collect::<Vec<_>>();
            let key = RowKey {
                relation: field.relation,
                id: mint(
                    &SpaceIdentity::new(&plan.header.lineage.0),
                    &Cause::State {
                        owner: Id::from_bytes(plan.header.lineage.0),
                        site: SiteId(site),
                        partition: Partition::Session(&partition),
                    },
                ),
            };
            let mut fields = BTreeMap::new();
            for (&column, def) in &relation.fields {
                if let Some(c) = def.default {
                    let Constant::Value { value, .. } = &plan.constants[c.0 as usize] else {
                        return Err(Refusal::InvalidInput);
                    };
                    fields.insert(
                        column,
                        crate::eval::constant_datum(
                            value,
                            &world.field_labels[&(field.relation, column)],
                        ),
                    );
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
                .insert(key, policy.partition.to_le_bytes().to_vec());
        }
        let mut rows = world.rows.keys().filter(|k| k.relation == field.relation);
        let row = rows.next().ok_or(Refusal::Missing)?;
        if rows.next().is_some() {
            return Err(Refusal::InvalidInput);
        }
        world.inputs.insert(input, (row.clone(), field.field));
    }
    Ok(world)
}

pub(crate) fn parse_id(bytes: &[u8; 32]) -> Id {
    Id::from_bytes(*bytes)
}

fn decode(
    plan: &ExecutablePlan,
    ty: TypeId,
    value: schema::Value,
    label: &TimedLabel,
    references: &BTreeMap<[u8; 32], RelationId>,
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
        (TypeDef::Principal, S::Text(value)) => {
            Value::Principal(Text::from_index_key(&value).map_err(|_| Refusal::InvalidInput)?)
        }
        (TypeDef::Bytes, S::Bytes(value)) => Value::Bytes(Bytes(value)),
        (TypeDef::Opaque, S::Opaque(value)) => Value::Opaque(Bytes(value)),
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
        (
            TypeDef::Reference {
                kind: RefKind::Verb { .. },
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
        (TypeDef::Array { element }, S::Array(items)) => Value::Array(
            items
                .into_iter()
                .map(|item| {
                    item.map(|item| child(*element, item))
                        .unwrap_or_else(|| Ok(Datum::new(Value::Undefined, label.clone())))
                })
                .collect::<Result<_, Refusal>>()?,
        ),
        (TypeDef::Record { fields }, S::Record(values)) => Value::Record(
            values
                .into_iter()
                .map(|(id, value)| {
                    Ok((
                        id,
                        child(fields.get(&id).ok_or(Refusal::InvalidInput)?.ty, value)?,
                    ))
                })
                .collect::<Result<_, Refusal>>()?,
        ),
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
            components: values
                .into_iter()
                .map(|value| {
                    Component::new(f32::from_bits(value)).map_err(|_| Refusal::InvalidInput)
                })
                .collect::<Result<_, _>>()?,
        },
        _ => return Err(Refusal::InvalidInput),
    };
    Ok(Datum::new(value, label.clone()))
}
