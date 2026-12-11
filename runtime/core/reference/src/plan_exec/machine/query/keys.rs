//! Query comparisons and identities for group, distinct, and sub-key rows.

use std::{cmp::Ordering, collections::BTreeMap};

use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, IdentityKey, mint},
    plan::{FunctionId, SiteId},
};

use super::{Datum, Machine, QueryRow, RunFault, Step, Value, numeric};

/// The operator tag in a key-derived identity.
pub(super) enum DeriveKey {
    Group,
    Distinct,
    SubKey(Id),
}

impl Machine<'_, '_, '_> {
    /// Observes all labels and the work of reading a key, including tuple fields.
    pub(super) fn query_key(&mut self, key: &Datum) -> Step<()> {
        self.inspect(key, true)?;
        let label = self.operation_label()?;
        self.use_read_label(&label)
    }

    /// Mints identities with the same key encoding used for durable rows.
    pub(super) fn query_key_id(
        &mut self,
        site: SiteId,
        key: &Datum,
        derivation: DeriveKey,
    ) -> Step<Id> {
        self.query_key(key)?;
        let mut run = |key: IdentityKey<'_>| {
            mint(
                self.environment.identity,
                &Cause::Derived {
                    site,
                    from: match derivation {
                        DeriveKey::Group => Derivation::Group(key),
                        DeriveKey::Distinct => Derivation::Distinct(key),
                        DeriveKey::SubKey(input) => Derivation::SubKey { input, key },
                    },
                },
            )
        };
        let key = Key::new(&key.value)?;
        Ok(key.with_key(&mut run))
    }

    /// Uses the least witness identity to preserve the input row type for each key.
    pub(super) fn distinct(
        &mut self,
        rows: &[QueryRow],
        function: FunctionId,
        site: SiteId,
        calls: usize,
    ) -> Step<Vec<QueryRow>> {
        let mut witnesses: BTreeMap<Id, &QueryRow> = BTreeMap::new();
        for row in rows {
            let key = self.query_function(function, vec![row.record.clone()], calls)?;
            let id = self.query_key_id(site, &key, DeriveKey::Distinct)?;
            match witnesses.entry(id) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    self.reserve_query_values(1, 64)?;
                    entry.insert(row);
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    if row.id < entry.get().id {
                        entry.insert(row);
                    }
                }
            }
        }
        let mut output = Vec::new();
        for (id, witness) in witnesses {
            self.push_query_row(
                &mut output,
                QueryRow {
                    id,
                    record: witness.record.clone(),
                    occurrence: None,
                },
            )?;
        }
        Ok(output)
    }

    /// Compares like-typed ordered fields, including same-value-zero numeric keys.
    pub(super) fn compare_query_values(&mut self, left: &Value, right: &Value) -> Step<Ordering> {
        self.charge(1)?;
        Ok(match (left, right) {
            (Value::Undefined, Value::Undefined) => Ordering::Equal,
            (Value::Undefined, _) => Ordering::Greater,
            (_, Value::Undefined) => Ordering::Less,
            (Value::Bool(l), Value::Bool(r)) => l.cmp(r),
            (Value::Int(l), Value::Int(r))
            | (Value::Time(l), Value::Time(r))
            | (Value::Date(l), Value::Date(r)) => l.cmp(r),
            (Value::Enum(l), Value::Enum(r)) => l.cmp(r),
            (Value::Text(l), Value::Text(r)) | (Value::Principal(l), Value::Principal(r)) => {
                l.compare(r, &mut self.fuel).map_err(numeric::fault)?
            }
            (Value::Bytes(l), Value::Bytes(r)) | (Value::Opaque(l), Value::Opaque(r)) => {
                self.charge(l.0.len().saturating_add(r.0.len()) as u64)?;
                l.cmp(r)
            }
            (Value::Number(l), Value::Number(r)) => {
                let (l, r) = (f64::from_bits(l.bits()), f64::from_bits(r.bits()));
                l.partial_cmp(&r)
                    .unwrap_or_else(|| l.is_nan().cmp(&r.is_nan()))
            }
            (Value::Decimal { .. }, Value::Decimal { .. }) => {
                let (l, r, _) = numeric::align(left, right)?;
                l.cmp(&r)
            }
            _ => return Err(RunFault::InvalidValue.into()),
        })
    }
}

/// A key owns UTF-16 storage while borrowing the remaining data from its value.
enum Key<'a> {
    Scalar(IdentityKey<'a>),
    String(Vec<u16>),
    Principal(Vec<u16>),
    Tuple(Vec<Key<'a>>),
}

impl<'a> Key<'a> {
    fn new(value: &'a Value) -> Step<Self> {
        Ok(Self::Scalar(match value {
            Value::Undefined => IdentityKey::Absent,
            Value::Bool(value) => IdentityKey::Boolean(*value),
            Value::Int(value) => IdentityKey::Integer(*value),
            Value::Number(value) => IdentityKey::Number(f64::from_bits(value.bits())),
            Value::Decimal { coefficient, scale } => IdentityKey::Decimal {
                coefficient: *coefficient,
                scale: *scale,
            },
            Value::Text(value) => return Ok(Self::String(value.to_utf16())),
            Value::Principal(value) => return Ok(Self::Principal(value.to_utf16())),
            Value::Bytes(value) | Value::Opaque(value) => IdentityKey::Bytes(&value.0),
            Value::Time(ticks) => IdentityKey::Time(*ticks),
            Value::Date(days) => IdentityKey::Date(*days),
            Value::Enum(tag) => IdentityKey::Integer(i64::from(*tag)),
            Value::Record(fields) => {
                return Ok(Self::Tuple(
                    fields
                        .values()
                        .map(|field| Self::new(&field.value))
                        .collect::<Step<_>>()?,
                ));
            }
            Value::Reference(Reference::Row(key)) => IdentityKey::Identifier(key.id),
            _ => return Err(RunFault::InvalidValue.into()),
        }))
    }

    /// Visits a borrowed identity key while its tuple storage is in scope.
    fn with_key(&self, visit: &mut dyn FnMut(IdentityKey<'_>) -> Id) -> Id {
        match self {
            Self::Scalar(key) => visit(reborrow_scalar(key)),
            Self::String(units) => visit(IdentityKey::String(units)),
            Self::Principal(units) => visit(IdentityKey::Principal(units)),
            Self::Tuple(keys) => visit_tuple(keys, Vec::with_capacity(keys.len()), visit),
        }
    }
}

use crate::plan_exec::Reference;

/// Reborrows keys with no allocation or ownership of their own.
fn reborrow_scalar<'a>(key: &IdentityKey<'a>) -> IdentityKey<'a> {
    match *key {
        IdentityKey::Absent => IdentityKey::Absent,
        IdentityKey::Boolean(value) => IdentityKey::Boolean(value),
        IdentityKey::Integer(value) => IdentityKey::Integer(value),
        IdentityKey::Number(value) => IdentityKey::Number(value),
        IdentityKey::Identifier(value) => IdentityKey::Identifier(value),
        IdentityKey::Decimal { coefficient, scale } => IdentityKey::Decimal { coefficient, scale },
        IdentityKey::Bytes(value) => IdentityKey::Bytes(value),
        IdentityKey::Time(value) => IdentityKey::Time(value),
        IdentityKey::Date(value) => IdentityKey::Date(value),
        IdentityKey::String(_) | IdentityKey::Principal(_) | IdentityKey::Tuple(_) => {
            unreachable!("owned key")
        }
    }
}

/// Borrows each tuple part until the complete key is available for minting.
fn visit_tuple<'a>(
    keys: &[Key<'_>],
    parts: Vec<IdentityKey<'a>>,
    visit: &mut dyn FnMut(IdentityKey<'_>) -> Id,
) -> Id {
    if let Some((first, rest)) = keys.split_first() {
        let mut parts = Some(parts);
        first.with_key(&mut |key| {
            visit_tuple(
                rest,
                append_key(parts.take().expect("one key visit"), key),
                visit,
            )
        })
    } else {
        visit(IdentityKey::Tuple(&parts))
    }
}

/// Appends a part using the lifetime shared by the assembled keys.
fn append_key<'a>(mut parts: Vec<IdentityKey<'a>>, key: IdentityKey<'a>) -> Vec<IdentityKey<'a>> {
    parts.push(key);
    parts
}
