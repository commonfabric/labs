//! Canonical derived keys and total query order.

use crate::try_map;
use std::cmp::Ordering;

use crate::runtime::QueryOrder;
use commonfabric_core_ir::identity::IdentityKey;
use commonfabric_core_ir::plan::{Direction, TypeDef, TypeId};
use commonfabric_core_oplib::Fuel;

use crate::{Reference, Refusal, Value};

/// Holds the variable-size data borrowed by the canonical identity codec.
pub(crate) enum Key<'a> {
    Scalar(IdentityKey<'a>),
    Text(Vec<u16>, bool),
    Tuple(Vec<Key<'a>>),
}

impl<'a> Key<'a> {
    pub fn new(value: &'a Value) -> Result<Self, Refusal> {
        Ok(Self::Scalar(match value {
            Value::Undefined => IdentityKey::Absent,
            Value::Bool(value) => IdentityKey::Boolean(*value),
            Value::Int(value) => IdentityKey::Integer(*value),
            Value::Number(value) => IdentityKey::Number(f64::from_bits(value.bits())),
            Value::Decimal { coefficient, scale } => IdentityKey::Decimal {
                coefficient: *coefficient,
                scale: *scale,
            },
            Value::Text(value) => return Ok(Self::Text(value.to_utf16(), false)),
            Value::Principal(value) => return Ok(Self::Text(value.to_utf16(), true)),
            Value::Bytes(value) | Value::Opaque(value) => IdentityKey::Bytes(&value.0),
            Value::Time(value) => IdentityKey::Time(*value),
            Value::Date(value) => IdentityKey::Date(*value),
            Value::Enum(value) => IdentityKey::Integer(i64::from(*value)),
            Value::Record(fields) => {
                return Ok(Self::Tuple(try_map(fields.values(), |field| {
                    Self::new(&field.value)
                })?));
            }
            Value::Reference(Reference::Row(row)) => IdentityKey::Identifier(row.id),
            Value::Reference(Reference::Handle(id)) => IdentityKey::Identifier(*id),
            _ => return Err(Refusal::InvalidInput),
        }))
    }

    /// An author's key (EFFECT-61). A text of a set of fixed texts counts as the
    /// text. The value holds only its place in the set, which another text can
    /// change.
    pub fn of_author(types: &[TypeDef], id: TypeId, value: &'a Value) -> Result<Self, Refusal> {
        match (value, types.get(id.0 as usize)) {
            (Value::Enum(tag), Some(TypeDef::Enum { cases })) => {
                let text = cases.get(tag).ok_or(Refusal::InvalidInput)?;
                Ok(Self::Text(text.to_utf16(), false))
            }
            (Value::Record(fields), Some(TypeDef::Record { fields: parts })) => {
                Ok(Self::Tuple(try_map(fields.iter(), |(field, part)| {
                    let ty = parts.get(field).ok_or(Refusal::InvalidInput)?.ty;
                    Self::of_author(types, ty, &part.value)
                })?))
            }
            _ => Self::new(value),
        }
    }

    /// The key that names a marker from before [`Self::of_author`], which has the
    /// place of a fixed text. It is `None` where both keys are the same.
    pub fn by_place(
        types: &[TypeDef],
        id: TypeId,
        value: &'a Value,
    ) -> Result<Option<Self>, Refusal> {
        let ty = |id: TypeId| types.get(id.0 as usize);
        let is_fixed = |id| matches!(ty(id), Some(TypeDef::Enum { .. }));
        let has_place = match ty(id) {
            Some(TypeDef::Record { fields }) => fields.values().any(|field| is_fixed(field.ty)),
            _ => is_fixed(id),
        };
        has_place.then(|| Self::new(value)).transpose()
    }

    pub fn with<R>(&self, mut call: impl FnMut(IdentityKey<'_>) -> R) -> R {
        self.borrow(&mut call)
    }

    fn borrow<R>(&self, call: &mut dyn FnMut(IdentityKey<'_>) -> R) -> R {
        match self {
            Self::Scalar(key) => call(match *key {
                IdentityKey::Absent => IdentityKey::Absent,
                IdentityKey::Boolean(v) => IdentityKey::Boolean(v),
                IdentityKey::Integer(v) => IdentityKey::Integer(v),
                IdentityKey::Number(v) => IdentityKey::Number(v),
                IdentityKey::String(v) => IdentityKey::String(v),
                IdentityKey::Principal(v) => IdentityKey::Principal(v),
                IdentityKey::Identifier(v) => IdentityKey::Identifier(v),
                IdentityKey::Tuple(v) => IdentityKey::Tuple(v),
                IdentityKey::Decimal { coefficient, scale } => {
                    IdentityKey::Decimal { coefficient, scale }
                }
                IdentityKey::Bytes(v) => IdentityKey::Bytes(v),
                IdentityKey::Time(v) => IdentityKey::Time(v),
                IdentityKey::Date(v) => IdentityKey::Date(v),
            }),
            Self::Text(v, true) => call(IdentityKey::Principal(v)),
            Self::Text(v, false) => call(IdentityKey::String(v)),
            Self::Tuple(keys) => tuple(keys, Vec::with_capacity(keys.len()), call),
        }
    }
}

fn tuple<'a, R>(
    keys: &[Key<'_>],
    mut parts: Vec<IdentityKey<'a>>,
    call: &mut dyn FnMut(IdentityKey<'_>) -> R,
) -> R {
    if let Some((first, rest)) = keys.split_first() {
        let mut parts = Some(parts);
        first.borrow(&mut |part| {
            let mut parts = parts.take().expect("one visit");
            parts.push(part);
            tuple(rest, parts, call)
        })
    } else {
        call(IdentityKey::Tuple(&std::mem::take(&mut parts)))
    }
}

pub(super) fn values(left: &Value, right: &Value, fuel: &mut Fuel) -> Result<Ordering, Refusal> {
    fuel.charge(1).map_err(|_| Refusal::Limit)?;
    Ok(match (left, right) {
        (Value::Undefined, Value::Undefined) => Ordering::Equal,
        (Value::Undefined, _) => Ordering::Greater,
        (_, Value::Undefined) => Ordering::Less,
        (Value::Bool(l), Value::Bool(r)) => l.cmp(r),
        (Value::Int(l), Value::Int(r))
        | (Value::Time(l), Value::Time(r))
        | (Value::Date(l), Value::Date(r)) => l.cmp(r),
        (Value::Enum(l), Value::Enum(r)) => l.cmp(r),
        (
            Value::Decimal {
                coefficient: l,
                scale: ls,
            },
            Value::Decimal {
                coefficient: r,
                scale: rs,
            },
        ) if ls == rs => l.cmp(r),
        (Value::Text(l), Value::Text(r)) | (Value::Principal(l), Value::Principal(r)) => {
            l.compare(r, fuel).map_err(|_| Refusal::Limit)?
        }
        (Value::Bytes(l), Value::Bytes(r)) | (Value::Opaque(l), Value::Opaque(r)) => {
            fuel.charge((l.0.len() + r.0.len()) as u64)
                .map_err(|_| Refusal::Limit)?;
            l.cmp(r)
        }
        (Value::Number(l), Value::Number(r)) => {
            let (l, r) = (f64::from_bits(l.bits()), f64::from_bits(r.bits()));
            l.partial_cmp(&r)
                .unwrap_or_else(|| l.is_nan().cmp(&r.is_nan()))
        }
        (Value::Some(l), Value::Some(r)) => values(&l.value, &r.value, fuel)?,
        (Value::Reference(Reference::Row(l)), Value::Reference(Reference::Row(r))) => l.cmp(r),
        _ => return Err(Refusal::InvalidInput),
    })
}

pub(super) fn compare(
    a: &QueryOrder,
    b: &QueryOrder,
    fuel: &mut Fuel,
) -> Result<Ordering, Refusal> {
    fuel.charge(1).map_err(|_| Refusal::Limit)?;
    Ok(match (a, b) {
        (
            QueryOrder::Scan {
                occurrence: l,
                id: li,
            },
            QueryOrder::Scan {
                occurrence: r,
                id: ri,
            },
        ) => (l.is_none(), l, li).cmp(&(r.is_none(), r, ri)),
        (QueryOrder::Ordinal(l), QueryOrder::Ordinal(r)) => l.cmp(r),
        (QueryOrder::Identity(l), QueryOrder::Identity(r)) => l.cmp(r),
        (
            QueryOrder::Field {
                value: l,
                direction,
            },
            QueryOrder::Field { value: r, .. },
        ) => {
            let order = values(&l.value, &r.value, fuel)?;
            if *l.value == Value::Undefined || *r.value == Value::Undefined {
                order
            } else {
                directed(order, direction)
            }
        }
        (QueryOrder::Tuple { keys: l, direction }, QueryOrder::Tuple { keys: r, .. }) => {
            let mut order = Ordering::Equal;
            for (l, r) in l.iter().zip(r) {
                order = compare(l, r, fuel)?;
                if order != Ordering::Equal {
                    break;
                }
            }
            directed(order.then_with(|| l.len().cmp(&r.len())), direction)
        }
        _ => return Err(Refusal::InvalidInput),
    })
}

pub(super) fn directed(order: Ordering, direction: &Direction) -> Ordering {
    match direction {
        Direction::Ascending => order,
        Direction::Descending => order.reverse(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Datum;
    use commonfabric_core_ir::plan::{FieldType, Number};
    use commonfabric_core_kernel::LabelDictionary;

    /// Only a key with a fixed text has a second name, so no other call looks
    /// for a second marker.
    #[test]
    fn only_a_key_with_a_fixed_text_has_another_name_by_its_place() {
        let field = |id| FieldType {
            ty: TypeId(id),
            optional: false,
            requires_integrity: None,
        };
        let record = |id| TypeDef::Record {
            fields: [(0, field(0)), (1, field(id))].into(),
        };
        let cases = [(0, "open".into()), (1, "sent".into())].into();
        let types = [
            TypeDef::String,
            TypeDef::Number,
            TypeDef::Enum { cases },
            record(1),
            record(2),
        ];
        let public = LabelDictionary::new().public();
        let text = Value::Text("sent".into());
        let number = Value::Number(Number::new(1.0));
        let pair = |value: &Value| {
            let values = [text.clone(), value.clone()];
            let values = values.map(|value| Datum::new(value, public.clone()));
            Value::Record((0..).zip(values).collect())
        };
        let bytes = |key: Key<'_>| key.with(|key| commonfabric_core_ir::identity::key_bytes(&key));
        for (id, value, by_text) in [
            (0, text.clone(), None),
            (1, number.clone(), None),
            (2, Value::Enum(1), Some(text.clone())),
            (3, pair(&number), None),
            (4, pair(&Value::Enum(1)), Some(pair(&text))),
        ] {
            let id = TypeId(id);
            let place = Key::by_place(&types, id, &value).unwrap();
            assert_eq!(place.is_some(), by_text.is_some(), "{id:?}");
            let author = bytes(Key::of_author(&types, id, &value).unwrap());
            let expected = by_text.as_ref().unwrap_or(&value);
            assert_eq!(author, bytes(Key::new(expected).unwrap()), "{id:?}");
            assert!(place.is_none_or(|place| bytes(place) != author), "{id:?}");
        }
    }
}
