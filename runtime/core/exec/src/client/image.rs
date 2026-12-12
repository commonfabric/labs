//! Confirmed rows in the portable memory image.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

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
    Remove { relation: RelationId, id: [u8; 32] },
}

pub(super) struct Confirmed {
    image: image::MemoryImage,
    relations: BTreeSet<RelationId>,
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
        for ConfirmedRow { relation, mut row } in rows {
            if !plan.relations.contains_key(&relation) {
                return Err(Refusal::InvalidInput);
            }
            pack_fields(&mut row);
            grouped.entry(relation).or_default().push(row);
        }
        let relations = plan.relations.keys().copied().collect();
        for (&relation, definition) in &plan.relations {
            let relation_key = RelationKey {
                relation,
                lineage: plan.header.lineage,
            };
            let spec = image::RelationColumnSpec {
                fields: definition
                    .fields
                    .keys()
                    .map(|field| {
                        (
                            field.0,
                            image::FieldKind::Value(schema::key::Kind::Compound),
                        )
                    })
                    .collect(),
                indexes: BTreeMap::new(),
            };
            let relation_image = image
                .accounting()
                .build_relation(
                    relation_key,
                    &spec,
                    grouped.remove(&relation).unwrap_or_default(),
                )
                .map_err(|_| Refusal::InvalidInput)?;
            image
                .install_relation(relation_image, &positions, &[])
                .map_err(|_| Refusal::InvalidInput)?;
        }
        Ok(Self {
            image,
            relations,
            lineage: plan.header.lineage,
        })
    }

    pub fn stage(&mut self, edits: Vec<RowEdit>) -> Result<(), Refusal> {
        let positions = self.image.sequenced().positions();
        let changes = edits
            .into_iter()
            .map(|edit| match edit {
                RowEdit::Put(row) => {
                    let ConfirmedRow { relation, mut row } = *row;
                    pack_fields(&mut row);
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
                        for value in row.fields.values_mut() {
                            if let schema::Value::Record(wrapper) = value {
                                *value = wrapper.remove(&0).expect("packed field");
                            }
                        }
                        rows.insert((relation, row.id), ConfirmedRow { relation, row });
                    }
                }
            }
        }
        for edit in edits {
            match edit {
                RowEdit::Put(row) => {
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

fn pack_fields(row: &mut image::Row) {
    for value in row.fields.values_mut() {
        let field = std::mem::replace(value, schema::Value::Unit);
        *value = schema::Value::Record(BTreeMap::from([(0, field)]));
    }
}

pub(super) fn materialize(
    plan: &ExecutablePlan,
    rows: impl IntoIterator<Item = ConfirmedRow>,
    dictionary: &LabelDictionary,
    classes: &BTreeMap<u32, TimedLabel>,
) -> Result<World, Refusal> {
    let mut world = World::default();
    let public = dictionary.public();
    for (&relation, definition) in &plan.relations {
        use commonfabric_core_reference::plan_exec::{Destination, WritePolicy};
        let declared = definition.policies.existence.is_some();
        if !declared {
            world.existence.insert(relation, public.clone());
        }
        if !declared && definition.policies == RelationPolicies::default() {
            world.destinations.insert(
                Destination::Membership(relation),
                WritePolicy {
                    ceiling: public.clone(),
                    integrity: None,
                },
            );
        }
        for (&field, definition) in &definition.fields {
            if definition.floor.is_none() && definition.write_ceiling.is_none() {
                world.field_labels.insert((relation, field), public.clone());
                world.destinations.insert(
                    Destination::Field(relation, field),
                    WritePolicy {
                        ceiling: public.clone(),
                        integrity: None,
                    },
                );
            }
        }
    }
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
        let definition = plan.relations.get(&relation).ok_or(Refusal::InvalidInput)?;
        let existence = label(row.labels.existence)?;
        let key = RowKey {
            relation,
            id: parse_id(&row.id),
        };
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
    Ok(world)
}

pub(crate) fn parse_id(bytes: &[u8; 32]) -> Id {
    let mut id = String::with_capacity(71);
    id.push_str("cfrow1:");
    for byte in bytes {
        write!(id, "{byte:02x}").expect("string write");
    }
    id.parse().expect("canonical identifier")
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
                kind: RefKind::RowRef { .. },
            },
            S::Ref(id),
        ) => {
            let relation = *references.get(&id).ok_or(Refusal::Refused)?;
            Value::Reference(Reference::Row(RowKey {
                relation,
                id: parse_id(&id),
            }))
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
