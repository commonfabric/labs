//! Query comparisons and identities for group, distinct, and sub-key rows.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, btree_map::Entry},
    rc::Rc,
};

use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, IdentityKey, mint},
    plan::{FunctionId, SiteId, TypeId},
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

    /// Projects one row per key, using only values returned by the key function.
    pub(super) fn distinct(
        &mut self,
        rows: &[QueryRow],
        function: FunctionId,
        (site, row_type): (SiteId, TypeId),
        calls: usize,
    ) -> Step<Vec<QueryRow>> {
        if !matches!(
            self.plan.types.get(row_type.0 as usize),
            Some(commonfabric_core_ir::plan::TypeDef::Row { .. })
        ) {
            let mut seen = BTreeMap::new();
            let mut keys: Vec<(Id, Datum, _)> = Vec::new();
            for row in rows {
                let key = self.query_function(function, vec![row.record.clone()], calls)?;
                let id = self.query_key_id(site, &key, DeriveKey::Distinct)?;
                let index = *seen.entry(id).or_insert(keys.len());
                if index == keys.len() {
                    self.reserve_query_values(1, 128)?;
                    keys.push((id, key, Rc::clone(&row.order)));
                } else {
                    self.equal_key(&mut keys[index].1, &key)?;
                }
            }
            let mut output = Vec::new();
            for (id, key, order) in keys {
                let record = self.canonical_distinct_key(key)?;
                self.push_query_row(&mut output, QueryRow { id, record, order })?;
            }
            return Ok(output);
        }
        let columns = self.query_fields(row_type)?;
        let mut keys = BTreeMap::new();
        for row in rows {
            let key = self.query_function(function, vec![row.record.clone()], calls)?;
            let id = self.query_key_id(site, &key, DeriveKey::Distinct)?;
            match keys.entry(id) {
                Entry::Vacant(entry) => {
                    self.reserve_query_values(1, 128)?;
                    entry.insert(key);
                }
                Entry::Occupied(mut entry) => self.equal_key(entry.get_mut(), &key)?,
            }
        }
        let mut output = Vec::new();
        for (id, key) in keys {
            let key = self.canonical_distinct_key(key)?;
            let record = match &*key.value {
                Value::Record(fields)
                    if fields
                        .keys()
                        .copied()
                        .eq(columns.keys().map(|field| field.0)) =>
                {
                    key
                }
                _ if columns.len() == 1 => {
                    let field = columns.keys().next().expect("one key column");
                    self.reserve_query_values(1, 64)?;
                    Datum::new(
                        Value::Record(BTreeMap::from([(field.0, key)])),
                        self.operation_label()?,
                    )
                }
                _ => return Err(RunFault::InvalidPlan.into()),
            };
            let order = self.query_order(crate::plan_exec::QueryOrder::Identity(id))?;
            self.push_query_row(&mut output, QueryRow { id, record, order })?;
        }
        Ok(output)
    }

    /// Intersects the evidence of equal alternatives at each leaf.
    pub(super) fn equal_key(&mut self, key: &mut Datum, other: &Datum) -> Step<()> {
        use commonfabric_core_kernel::{LedBy, Observed};
        self.charge(1)?;
        match (Rc::make_mut(&mut key.value), &*other.value) {
            (Value::Record(fields), Value::Record(rest)) => {
                for (id, field) in fields {
                    self.equal_key(field, rest.get(id).ok_or(RunFault::InvalidPlan)?)?;
                }
            }
            (Value::Some(inner), Value::Some(more)) => self.equal_key(inner, more)?,
            (left, right) if left == right => {
                key.label = self.labels.passed_on(
                    &[&key.label, &other.label],
                    LedBy::Data(&Observed::default()),
                )?;
                return Ok(());
            }
            _ => {}
        }
        key.label = self.labels.join_ids(&key.label, &other.label)?;
        Ok(())
    }

    /// Matches the same-value-zero encoding used to mint a distinct identity.
    fn canonical_distinct_key(&mut self, key: Datum) -> Step<Datum> {
        // All witnesses have contributed to the branch by the time we emit a key.
        let key = self.with_branch(key)?;
        match &*key.value {
            Value::Number(value) if value.bits() == (-0.0_f64).to_bits() => {
                self.allocate_value(&key.value)?;
                Ok(Datum::new(numeric::number(0.0), self.operation_label()?))
            }
            Value::Record(fields) => {
                self.allocate_value(&key.value)?;
                let mut normalized = BTreeMap::new();
                for (&field, value) in fields {
                    self.charge(1)?;
                    normalized.insert(field, self.canonical_distinct_key(value.clone())?);
                }
                Ok(Datum::new(
                    Value::Record(normalized),
                    self.operation_label()?,
                ))
            }
            _ => Ok(key),
        }
    }

    /// Compares like-typed ordered fields, including same-value-zero numeric keys.
    /// Compares typed equality keys with the source language's strict equality.
    pub(super) fn strict_query_equal(&mut self, left: &Value, right: &Value) -> Step<bool> {
        Ok(self.compare_query_values(left, right)?.is_eq()
            && !matches!(left, Value::Number(n) if f64::from_bits(n.bits()).is_nan()))
    }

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
            (Value::Reference(Reference::Row(l)), Value::Reference(Reference::Row(r))) => l.cmp(r),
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
