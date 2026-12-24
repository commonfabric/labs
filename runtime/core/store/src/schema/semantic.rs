//! Resolves plan-local type IDs into durable field types and checks row values.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::{
    ExecutablePlan, FieldType, RefKind, TypeDef, TypeId, VectorSource,
};
use serde::{Deserialize, Serialize};

use super::{Value, key::Kind};

const MAX_TYPE_DEPTH: usize = 64;
const MAX_TYPE_NODES: usize = 65_536;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct FieldTypeShape {
    pub(super) ty: SemanticType,
    pub(super) optional: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) enum SemanticType {
    Unit,
    Null,
    Bool,
    Number,
    Int,
    Decimal(u32),
    Text,
    Bytes,
    Time,
    Date,
    Principal,
    Opaque,
    Blob,
    Enum(BTreeMap<u32, Vec<u8>>),
    UnavailableReason,
    Vector(VectorKind),
    Record(BTreeMap<u32, FieldTypeShape>),
    Row(BTreeMap<u32, FieldTypeShape>),
    Union(BTreeMap<u32, SemanticType>),
    Array(Box<SemanticType>),
    Optional(Box<SemanticType>),
    Reference(ReferenceShape),
    NamedRow(Vec<u32>),
    Signature(Vec<SemanticType>, Box<SemanticType>),
    Map(Box<SemanticType>, Box<SemanticType>),
    Set(Box<SemanticType>),
    Available(Box<SemanticType>),
    // A recursive edge is relative to its ancestor in the canonical tree.
    Recursive(usize),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) enum VectorKind {
    Numbers,
    Effect(u32),
    Embedding(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) enum ReferenceShape {
    Row(Box<SemanticType>),
    Field(Box<SemanticType>, u32),
    Writable(Box<SemanticType>, u32),
    Collection(Box<SemanticType>),
    Output(Box<SemanticType>),
    Query(Box<SemanticType>),
    Members(u32),
    PerRow(u32, Box<SemanticType>),
    Pattern(u32),
    Verb(Box<SemanticType>),
    Instance(u32),
}

/// The number of the contract of an instance or a pattern does not count. What is
/// stored is only the reference.
impl PartialEq for ReferenceShape {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Instance(_), Self::Instance(_)) | (Self::Pattern(_), Self::Pattern(_)) => true,
            (Self::Row(a), Self::Row(b))
            | (Self::Collection(a), Self::Collection(b))
            | (Self::Output(a), Self::Output(b))
            | (Self::Query(a), Self::Query(b))
            | (Self::Verb(a), Self::Verb(b)) => a == b,
            (Self::Field(a, x), Self::Field(b, y))
            | (Self::Writable(a, x), Self::Writable(b, y)) => a == b && x == y,
            (Self::Members(x), Self::Members(y)) => x == y,
            (Self::PerRow(x, a), Self::PerRow(y, b)) => x == y && a == b,
            _ => false,
        }
    }
}

impl Eq for ReferenceShape {}

impl FieldTypeShape {
    pub(super) fn derive(plan: &ExecutablePlan, field: &FieldType) -> Result<Self, &'static str> {
        let mut remaining = MAX_TYPE_NODES;
        Self::resolve(plan, field, &mut Vec::new(), &mut remaining)
    }

    fn resolve(
        plan: &ExecutablePlan,
        field: &FieldType,
        ancestors: &mut Vec<TypeId>,
        remaining: &mut usize,
    ) -> Result<Self, &'static str> {
        Ok(Self {
            ty: SemanticType::resolve(plan, field.ty, ancestors, remaining)?,
            optional: field.optional,
        })
    }
}

impl SemanticType {
    pub(super) fn can_hold_files(&self) -> bool {
        match self {
            Self::Blob => true,
            Self::Array(ty) | Self::Optional(ty) => ty.can_hold_files(),
            Self::Record(fields) | Self::Row(fields) => {
                fields.values().any(|f| f.ty.can_hold_files())
            }
            Self::Union(cases) => cases.values().any(Self::can_hold_files),
            _ => false,
        }
    }

    fn resolve(
        plan: &ExecutablePlan,
        id: TypeId,
        ancestors: &mut Vec<TypeId>,
        remaining: &mut usize,
    ) -> Result<Self, &'static str> {
        // A shared plan type can expand at each structural use.
        *remaining = remaining
            .checked_sub(1)
            .ok_or("Stored type exceeds the schema size limit")?;
        if let Some(distance) = ancestors.iter().rev().position(|ancestor| *ancestor == id) {
            return Ok(Self::Recursive(distance + 1));
        }
        if ancestors.len() == MAX_TYPE_DEPTH {
            return Err("Stored type exceeds the schema nesting limit");
        }
        let def = plan
            .types
            .get(id.0 as usize)
            .ok_or("Unknown stored field type")?;
        ancestors.push(id);
        let mut child = |id| Self::resolve(plan, id, ancestors, remaining).map(Box::new);
        let ty = match def {
            TypeDef::Unit => Self::Unit,
            TypeDef::Null => Self::Null,
            TypeDef::Bool => Self::Bool,
            TypeDef::Number => Self::Number,
            TypeDef::Int => Self::Int,
            TypeDef::Decimal { scale } => Self::Decimal(*scale),
            TypeDef::String => Self::Text,
            TypeDef::Bytes => Self::Bytes,
            TypeDef::Time => Self::Time,
            TypeDef::Date => Self::Date,
            TypeDef::Principal => Self::Principal,
            TypeDef::Opaque => Self::Opaque,
            TypeDef::Blob => Self::Blob,
            TypeDef::Enum { cases } => Self::Enum(
                cases
                    .iter()
                    .map(|(&tag, name)| (tag, name.index_key().to_vec()))
                    .collect(),
            ),
            TypeDef::UnavailableReason => Self::UnavailableReason,
            TypeDef::Vector { source } => Self::Vector(match source {
                VectorSource::Numbers => VectorKind::Numbers,
                VectorSource::Effect { sink } => VectorKind::Effect(sink.0),
                VectorSource::Embedding { sink, .. } => VectorKind::Embedding(sink.clone()),
            }),
            TypeDef::Record { fields } => Self::Record(
                fields
                    .iter()
                    .map(|(&slot, field)| {
                        Ok((
                            slot,
                            FieldTypeShape::resolve(plan, field, ancestors, remaining)?,
                        ))
                    })
                    .collect::<Result<_, &'static str>>()?,
            ),
            TypeDef::Row { fields } => Self::Row(
                fields
                    .iter()
                    .map(|(&slot, field)| {
                        Ok((
                            slot.0,
                            FieldTypeShape::resolve(plan, field, ancestors, remaining)?,
                        ))
                    })
                    .collect::<Result<_, &'static str>>()?,
            ),
            TypeDef::Union { cases } => Self::Union(
                cases
                    .iter()
                    .map(|(&tag, &id)| Ok((tag, Self::resolve(plan, id, ancestors, remaining)?)))
                    .collect::<Result<_, &'static str>>()?,
            ),
            TypeDef::Array { element } => Self::Array(child(*element)?),
            TypeDef::Optional { value } => Self::Optional(child(*value)?),
            TypeDef::Reference { kind } => {
                let mut target = |id| {
                    let relations = plan
                        .relations
                        .iter()
                        .filter_map(|(relation, def)| (def.row_type == id).then_some(relation.0))
                        .collect::<Vec<_>>();
                    // A reference to a declared relation follows its permanent ID.
                    if relations.is_empty() {
                        child(id)
                    } else {
                        Ok(Box::new(Self::NamedRow(relations)))
                    }
                };
                Self::Reference(match kind {
                    RefKind::RowRef { row_type } => ReferenceShape::Row(target(*row_type)?),
                    RefKind::FieldRef { row_type, field } => {
                        ReferenceShape::Field(target(*row_type)?, field.0)
                    }
                    RefKind::Writable { row_type, field } => {
                        ReferenceShape::Writable(target(*row_type)?, field.0)
                    }
                    RefKind::Collection { row_type } => {
                        ReferenceShape::Collection(target(*row_type)?)
                    }
                    RefKind::Output { row_type } => ReferenceShape::Output(target(*row_type)?),
                    RefKind::Query { signature } => ReferenceShape::Query(child(*signature)?),
                    RefKind::Members { interface } => ReferenceShape::Members(interface.0),
                    RefKind::PerRowRef { interface, owner } => {
                        ReferenceShape::PerRow(interface.0, child(*owner)?)
                    }
                    RefKind::PatternRef { interface } => ReferenceShape::Pattern(interface.0),
                    RefKind::Verb { signature } => ReferenceShape::Verb(child(*signature)?),
                    RefKind::Instance { interface } => ReferenceShape::Instance(interface.0),
                })
            }
            TypeDef::Signature { parameters, result } => Self::Signature(
                parameters
                    .iter()
                    .map(|&id| child(id).map(|ty| *ty))
                    .collect::<Result<_, _>>()?,
                child(*result)?,
            ),
            TypeDef::Map { key, value } => Self::Map(child(*key)?, child(*value)?),
            TypeDef::Set { element } => Self::Set(child(*element)?),
            TypeDef::Available { value } => Self::Available(child(*value)?),
        };
        ancestors.pop();
        Ok(ty)
    }

    pub(super) fn kind(&self) -> Kind {
        match self {
            Self::Optional(value) => value.kind(),
            Self::Unit | Self::Null => Kind::Unit,
            Self::Bool => Kind::Bool,
            Self::Number => Kind::Number,
            Self::Int | Self::Time | Self::Date => Kind::Int,
            Self::Decimal(scale) => Kind::Decimal(*scale),
            Self::Text => Kind::Text,
            Self::Bytes => Kind::Bytes,
            Self::Enum(_) | Self::UnavailableReason => Kind::Enum,
            Self::Reference(_) => Kind::Ref,
            Self::Principal | Self::Opaque => Kind::Opaque,
            _ => Kind::Compound,
        }
    }

    pub(super) fn accepts(&self, value: &Value) -> bool {
        self.matches_at(Some(value), &mut Vec::new(), 0)
    }

    fn matches_at<'a>(
        &'a self,
        value: Option<&Value>,
        ancestors: &mut Vec<&'a Self>,
        depth: usize,
    ) -> bool {
        if depth >= MAX_TYPE_DEPTH {
            return false;
        }
        ancestors.push(self);
        let matched = match (self, value) {
            (Self::Optional(_), None) => true,
            (Self::Optional(ty), value) => ty.matches_at(value, ancestors, depth + 1),
            (Self::Recursive(distance), value) if *distance < ancestors.len() => {
                let slot = ancestors.len() - 1 - distance;
                let mut scope = ancestors[..slot].to_vec();
                ancestors[slot].matches_at(value, &mut scope, depth + 1)
            }
            (Self::Record(shape) | Self::Row(shape), Some(Value::Record(fields))) => {
                fields.keys().all(|id| shape.contains_key(id))
                    && shape.iter().all(|(id, field)| {
                        let value = fields.get(id);
                        (value.is_none() && field.optional)
                            || field.ty.matches_at(value, ancestors, depth + 1)
                    })
            }
            (Self::Union(cases), Some(Value::Union(tag, payload))) => cases
                .get(tag)
                .is_some_and(|ty| ty.matches_at(payload.as_deref(), ancestors, depth + 1)),
            (Self::Array(ty), Some(Value::Array(items))) => items
                .iter()
                .all(|value| ty.matches_at(value.as_ref(), ancestors, depth + 1)),
            (Self::Enum(cases), Some(Value::Enum(tag))) => cases.contains_key(tag),
            (Self::UnavailableReason, Some(Value::Enum(tag))) => *tag < 5,
            (Self::Blob, Some(Value::Blob(_))) => true,
            (Self::Vector(_), Some(Value::Vector(_))) => true,
            (Self::Decimal(expected), Some(Value::Decimal { scale, .. })) => expected == scale,
            (Self::Unit | Self::Null, Some(Value::Unit))
            | (Self::Bool, Some(Value::Bool(_)))
            | (Self::Number, Some(Value::Number(_)))
            | (Self::Int | Self::Time | Self::Date, Some(Value::Int(_)))
            | (Self::Text, Some(Value::Text(_)))
            | (Self::Bytes, Some(Value::Bytes(_)))
            | (Self::Reference(_), Some(Value::Ref(_)))
            | (Self::Principal | Self::Opaque, Some(Value::Opaque(_))) => true,
            _ => false,
        };
        ancestors.pop();
        matched
    }
}
