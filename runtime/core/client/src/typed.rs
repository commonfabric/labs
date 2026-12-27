//! Decoded projections preserve edit order, missing fields and all nested labels.

use crate::{
    Edit, Id, Label, Result,
    read::{FAILED_LIST, Packet},
};
use commonfabric_core_protocol::{
    describe::{Export, ExportKind, Type},
    outcome::Value,
    payload::decode_projection,
};

/// Native scalar and composite values. Absent array entries differ from unit.
#[derive(Debug, Clone, PartialEq)]
pub enum TypedValue {
    Unit,
    Bool(bool),
    Number(f64),
    Int(i64),
    Decimal {
        coefficient: i64,
        scale: u32,
    },
    Text(String),
    /// Text containing at least one unpaired UTF-16 surrogate (CORE-79).
    Utf16(Vec<u16>),
    Bytes(Vec<u8>),
    Ref(Id),
    Enum(u32),
    Record(std::collections::BTreeMap<u32, Self>),
    Union(u32, Option<Box<Self>>),
    Array(Vec<Option<Self>>),
    Vector(Vec<f32>),
    Blob {
        hash: Id,
        size: u64,
        media_type: String,
    },
    Opaque(Vec<u8>),
}

impl TryFrom<Value> for TypedValue {
    type Error = Box<dyn std::error::Error + Send + Sync>;
    fn try_from(value: Value) -> Result<Self> {
        Ok(match value {
            Value::Unit => Self::Unit,
            Value::Bool(v) => Self::Bool(v),
            Value::Number(n) => Self::Number(f64::from_bits(n)),
            Value::Int(n) => Self::Int(n),
            Value::Decimal { coefficient, scale } => Self::Decimal { coefficient, scale },
            Value::Text(v) => match String::from_utf8(v) {
                Ok(s) => Self::Text(s),
                Err(e) => Self::Utf16(crate::values::unpaired_units(e.as_bytes())?),
            },
            Value::Bytes(v) => Self::Bytes(v),
            Value::Ref(v) => Self::Ref(v),
            Value::Enum(v) => Self::Enum(v),
            Value::Record(v) => Self::Record(
                v.into_iter()
                    .map(|(k, v)| Ok((k, v.try_into()?)))
                    .collect::<Result<_>>()?,
            ),
            Value::Union(k, v) => {
                Self::Union(k, v.map(|v| Self::try_from(*v).map(Box::new)).transpose()?)
            }
            Value::Array(v) => Self::Array(
                v.into_iter()
                    .map(|v| v.map(Self::try_from).transpose())
                    .collect::<Result<_>>()?,
            ),
            Value::Vector(v) => Self::Vector(v.into_iter().map(f32::from_bits).collect()),
            Value::Blob(v) => Self::Blob {
                hash: v.hash,
                size: v.size,
                media_type: v.media_type,
            },
            Value::Opaque(v) => Self::Opaque(v),
        })
    }
}

/// A present column. Its optional value can be absent without removing the column.
#[derive(Debug, Clone, PartialEq)]
pub struct TypedField {
    pub field_id: u32,
    pub field_name: Option<String>,
    pub value: Option<TypedValue>,
    pub labels: Vec<Label>,
    pub wrapped: bool,
    /// Why the column has no value.
    pub reason: Option<commonfabric_core_ir::plan::UnavailableReason>,
    pub references: std::collections::BTreeMap<Id, u32>,
}

/// A partial row update. A missing row label retains the prior label.
#[derive(Debug, Clone, PartialEq)]
pub struct TypedRow {
    pub id: Id,
    pub row_label: Option<Label>,
    pub support: Option<u32>,
    pub fields: Vec<TypedField>,
    pub removed: Vec<u32>,
}

/// A change to view existence, row order, or row contents.
#[derive(Debug, Clone, PartialEq)]
pub enum TypedEdit {
    Existence(Label),
    Place { id: Id, at: u32 },
    Remove(Id),
    Update(TypedRow),
}

/// A baseline or delta with the positions released to this reader.
#[derive(Debug, Clone, PartialEq)]
pub struct TypedDelivery {
    pub delta: bool,
    pub position: u64,
    pub user_position: Option<u64>,
    pub generation: Option<u64>,
    /// Each group is keyed by view and slot, in projection order.
    pub changes: std::collections::BTreeMap<(u32, u32), Vec<TypedEdit>>,
}

/// Only the root group uses the export's schema. A query can project
/// a backing view whose ID differs from its public query ID.
pub(crate) fn row_schema(export: Option<&Export>, view: u32, group_slot: u32) -> Option<&Type> {
    export
        .filter(|e| group_slot == 0 && (e.id == view || e.kind == ExportKind::Query))
        .and_then(|e| e.rows.as_ref())
}

impl TypedDelivery {
    pub(crate) fn decode(packet: Packet, export: Option<&Export>) -> Result<Self> {
        let projection =
            decode_projection(&packet.rows, packet.delta).ok_or("Invalid view projection")?;
        let mut changes = std::collections::BTreeMap::new();
        for ((view, group_slot), edits) in projection {
            let schema = row_schema(export, view.0, group_slot);
            let mut group = Vec::new();
            for edit in edits {
                group.push(match edit {
                    Edit::Existence(label) => TypedEdit::Existence(label),
                    // Without rows the list would look empty.
                    Edit::Reason(_) => return Err(FAILED_LIST.into()),
                    Edit::Place { id, at } => TypedEdit::Place {
                        id: *id.as_bytes(),
                        at,
                    },
                    Edit::Remove(id) => TypedEdit::Remove(*id.as_bytes()),
                    Edit::Update {
                        id,
                        label,
                        fields,
                        support,
                    } => {
                        let mut row = TypedRow {
                            id: *id.as_bytes(),
                            row_label: label,
                            support: support.map(|r| r.0),
                            fields: Vec::new(),
                            removed: Vec::new(),
                        };
                        for (field_id, field) in fields {
                            let Some(field) = field else {
                                row.removed.push(field_id);
                                continue;
                            };
                            let field_name = match schema {
                                Some(Type::Record(fields)) if support.is_none() => fields
                                    .iter()
                                    .find(|f| f.id == field_id)
                                    .map(|f| f.name.clone()),
                                _ => None,
                            };
                            row.fields.push(TypedField {
                                field_id,
                                field_name,
                                value: field.value.map(TypedValue::try_from).transpose()?,
                                labels: field.labels,
                                wrapped: field.wrapped,
                                reason: field.reason,
                                references: field
                                    .references
                                    .into_iter()
                                    .map(|(k, r)| (k, r.0))
                                    .collect(),
                            });
                        }
                        TypedEdit::Update(row)
                    }
                });
            }
            changes.insert((view.0, group_slot), group);
        }
        Ok(Self {
            changes,
            delta: packet.delta,
            position: packet.positions.space,
            user_position: packet.positions.user,
            generation: packet.generation,
        })
    }
}

#[test]
fn typed_text_preserves_lone_surrogates_and_rejects_invalid_storage() {
    use commonfabric_core_ir::plan::Text;
    let units = [0xd800, 0x61, 0xdc00, 0xd83d, 0xde00];
    let text = Value::text(&Text::from_utf16(&units));
    assert_eq!(
        TypedValue::try_from(text).unwrap(),
        TypedValue::Utf16(units.to_vec())
    );
    let scalar = Value::text(&"�a�😀".into());
    assert_eq!(
        TypedValue::try_from(scalar).unwrap(),
        TypedValue::Text("�a�😀".into())
    );
    assert!(TypedValue::try_from(Value::Text(vec![0xff])).is_err());
}
