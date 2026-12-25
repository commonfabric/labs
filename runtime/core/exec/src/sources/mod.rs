//! Column planning and current-snapshot reference reads for composed queries.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::{
    identity::Id,
    plan::{ExecutablePlan, FieldId, InputId},
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};

use crate::{
    Datum, Reference, Refusal, RowKey, Value, World,
    availability::{Outcome, Reason, Unavailable},
    cfc::{self, Session},
};

#[cfg(not(target_arch = "wasm32"))]
mod redirects;
#[cfg(not(target_arch = "wasm32"))]
pub use redirects::*;

/// Reads a field using the viewer's current grants, including the label of
/// the location from which the viewer obtained the link.
pub struct Access<'a> {
    pub world: &'a World,
    pub session: &'a Session,
    pub plan: &'a ExecutablePlan,
    pub labels: &'a mut LabelDictionary,
}

impl Access<'_> {
    fn check(&mut self, value: &Datum) -> Result<(), Refusal> {
        if cfc::readable(value, self.session.clearance(), self.labels) == Ok(true) {
            Ok(())
        } else {
            Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })
        }
    }

    /// Resolves a field reference for a handler or view at this snapshot.
    /// A missing row and a present row with an absent field stay distinct.
    pub fn dereference(&mut self, link: &Datum) -> Result<Option<Datum>, Refusal> {
        self.observe(link).map(|(value, _)| value)
    }

    fn observe(&mut self, link: &Datum) -> Result<(Option<Datum>, TimedLabel), Refusal> {
        self.check(link)?;
        let Value::Reference(Reference::Field { row, field, .. }) = &*link.value else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        let definition = self.plan.relations.get(&row.relation).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Missing
        })?;
        if definition.scope != commonfabric_core_ir::plan::Scope::PerSpace
            && self.world.partitions.get(row).map(Vec::as_slice) != Some(self.session.partition())
        {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        let ty = &definition
            .fields
            .get(field)
            .ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            })?
            .ty;
        let mut observation = cfc::row_membership(self.world, row, self.labels)?;
        let data = match self.world.references.get(row) {
            Some(read) => Some(read.get(self.session).map_err(|reason| match reason {
                commonfabric_core_ir::plan::UnavailableReason::Syncing => Refusal::Missing,
                _ => Refusal::Refused,
            })?),
            None => self.world.rows.get(row),
        };
        if let Some((source, column)) = self.world.positions.get(&(row.clone(), *field)) {
            let text = self
                .world
                .rows
                .get(source)
                .and_then(|r| r.fields.get(column))
                .ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?;
            observation = self
                .labels
                .join_ids(&observation, &text.label)
                .map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?;
        }
        for label in std::iter::once(&link.label)
            .chain(data.map(|r| &r.existence))
            .chain(self.world.tombstones.get(row))
        {
            observation = self.labels.join_ids(&observation, label).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
        }
        if self
            .labels
            .can_access_id(self.session.clearance(), &observation)
            != Ok(true)
        {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        let Some(data) = data else {
            return Ok((None, observation));
        };
        let mut value = cfc::project_field(
            self.world,
            (row.relation, *field),
            ty,
            data.fields.get(field),
            self.labels,
        )?;
        if let Some((source, column)) = self.world.positions.get(&(row.clone(), *field)) {
            let relation = self.plan.relations.get(&source.relation).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            if relation.scope != commonfabric_core_ir::plan::Scope::PerSpace
                && self.world.partitions.get(source).map(Vec::as_slice)
                    != Some(self.session.partition())
            {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            let membership = cfc::row_membership(self.world, source, self.labels)?;
            observation = cfc::join(self.labels, &observation, &membership)?;
            let text = self.world.rows.get(source).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            let source_value = text.fields.get(column).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
            for label in [
                &text.existence,
                &source_value.label,
                self.world
                    .field_labels
                    .get(&(source.relation, *column))
                    .ok_or_else(|| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Refused
                    })?,
            ] {
                observation = cfc::join(self.labels, &observation, label)?;
            }
        }
        value.label = cfc::observe(self.labels, &value.label, &observation)?;
        self.check(&value)?;
        Ok((Some(value), observation))
    }

    /// Resolves a bound source without conflating a missing source with empty data.
    pub fn binding(&mut self, source: Option<&Datum>) -> Outcome<Option<Datum>> {
        let result = source
            .ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })
            .and_then(|link| self.dereference(link));
        result.map_err(|fault| self.unavailable(fault))
    }

    fn unavailable(&self, fault: Refusal) -> Unavailable {
        Unavailable {
            reason: if fault == Refusal::Missing {
                Reason::Syncing
            } else {
                Reason::Refused
            },
            label: self.labels.public(),
        }
    }

    /// Checks the label of the value and each component against the write ceiling.
    pub fn copy(&mut self, value: &Datum, ceiling: &TimedLabel) -> Result<Datum, Refusal> {
        self.check(value)?;
        let mut remaining = vec![value];
        while let Some(item) = remaining.pop() {
            if self.labels.can_write_ids(&item.label, ceiling) != Ok(true) {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            remaining.extend(item.children());
        }
        Ok(value.clone())
    }
}

/// Reads each frontier as a batch. Identity includes the relation so that
/// repeated links and back edges are eliminated before the next lookup.
pub fn recursive<T>(
    roots: impl IntoIterator<Item = RowKey>,
    limit: usize,
    mut lookup: impl FnMut(&[RowKey]) -> Result<Vec<(T, Vec<RowKey>)>, Refusal>,
) -> Result<Vec<T>, Refusal> {
    let mut seen = BTreeSet::new();
    let mut frontier = Vec::new();
    let mut values = Vec::new();
    for key in roots {
        if seen.insert(key.clone()) {
            frontier.push(key);
        }
    }
    while !frontier.is_empty() {
        if seen.len() > limit {
            return Err(Refusal::Limit);
        }
        let rows = lookup(&frontier)?;
        if rows.len() > frontier.len() {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        frontier.clear();
        for (value, links) in rows {
            values.push(value);
            for key in links {
                if seen.insert(key.clone()) {
                    frontier.push(key);
                }
            }
        }
    }
    Ok(values)
}

/// The owner's column declaration. The reader names only its requested field.
#[derive(Clone, Copy, Debug)]
pub enum Origin {
    Stored(FieldId),
    Computed(FieldId),
    Bound(InputId),
    Reference(FieldId),
}

/// Snapshot operations supplied by the owning plan for a single window.
pub trait Columns {
    fn stored(&mut self, field: FieldId, rows: &[Id]) -> Outcome<Vec<Datum>>;
    fn computed(&mut self, field: FieldId, rows: &[Id]) -> Outcome<Vec<Datum>>;
    fn bound(&mut self, input: InputId, rows: &[Id]) -> Outcome<Vec<Datum>>;
    fn references(&mut self, field: FieldId, rows: &[Id]) -> Outcome<Vec<Datum>>;
}

impl Origin {
    /// Dispatches once for the full window.
    pub fn read(self, columns: &mut impl Columns, rows: &[Id]) -> Outcome<Vec<Datum>> {
        match self {
            Self::Stored(field) => columns.stored(field, rows),
            Self::Computed(field) => columns.computed(field, rows),
            Self::Bound(input) => columns.bound(input, rows),
            Self::Reference(field) => columns.references(field, rows),
        }
    }
}

/// Binds reader fields to the source's declared columns before reading rows.
pub fn plan(
    fields: &crate::instances::FieldMap,
    columns: &BTreeMap<FieldId, Origin>,
) -> Result<BTreeMap<FieldId, Origin>, Refusal> {
    fields
        .iter()
        .map(|(&local, remote)| {
            Ok((
                local,
                *columns.get(remote).ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Missing
                })?,
            ))
        })
        .collect()
}

/// A column window on an authenticated world. Computed fields are the
/// projection already supplied by the producing query.
pub struct Window<'a, 'w> {
    pub access: &'a mut Access<'w>,
    pub relation: commonfabric_core_ir::plan::RelationId,
    pub computed: &'a BTreeMap<(Id, FieldId), Datum>,
    pub inputs: &'a BTreeMap<InputId, Datum>,
}

impl Window<'_, '_> {
    /// A guarded listing keeps one outcome per occurrence. Strict consumers
    /// combine the same outcomes before running a filter, order or aggregate.
    pub fn reference_results(&mut self, field: FieldId, rows: &[Id]) -> Vec<Outcome<Datum>> {
        rows.iter()
            .map(|&id| {
                let link = self
                    .field(id, field)
                    .map_err(|fault| self.access.unavailable(fault))?;
                self.follow(&link).map_err(|fault| {
                    let mut result = self.access.unavailable(fault);
                    result.label = link.label;
                    result
                })
            })
            .collect()
    }

    fn project(
        &mut self,
        rows: &[Id],
        mut get: impl FnMut(&mut Self, Id) -> Result<Datum, Refusal>,
    ) -> Outcome<Vec<Datum>> {
        rows.iter()
            .map(|&id| get(self, id).map_err(|fault| self.access.unavailable(fault)))
            .collect()
    }

    fn field(&mut self, id: Id, field: FieldId) -> Result<Datum, Refusal> {
        let link = Datum::new(
            Value::Reference(Reference::Field {
                row: RowKey {
                    relation: self.relation,
                    id,
                },
                field,
                writable: false,
            }),
            self.access.labels.public(),
        );
        self.access.dereference(&link)?.ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Missing
        })
    }

    fn follow(&mut self, link: &Datum) -> Result<Datum, Refusal> {
        let (value, observation) = self.access.observe(link)?;
        Ok(value.unwrap_or_else(|| Datum::new(Value::Undefined, observation)))
    }
}

impl Columns for Window<'_, '_> {
    fn stored(&mut self, field: FieldId, rows: &[Id]) -> Outcome<Vec<Datum>> {
        self.project(rows, |reader, id| reader.field(id, field))
    }

    fn computed(&mut self, field: FieldId, rows: &[Id]) -> Outcome<Vec<Datum>> {
        self.project(rows, |reader, id| {
            let value = reader.computed.get(&(id, field)).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })?;
            reader.access.check(value)?;
            Ok(value.clone())
        })
    }

    fn bound(&mut self, input: InputId, rows: &[Id]) -> Outcome<Vec<Datum>> {
        if rows.is_empty() {
            return Ok(vec![]);
        }
        let link = self.inputs.get(&input).ok_or_else(|| Unavailable {
            label: self.access.labels.public(),
            reason: Reason::Syncing,
        })?;
        let value = if matches!(*link.value, Value::Reference(_)) {
            self.follow(link)
        } else {
            self.access.check(link).map(|()| link.clone())
        }
        .map_err(|fault| self.access.unavailable(fault))?;
        Ok(vec![value; rows.len()])
    }

    fn references(&mut self, field: FieldId, rows: &[Id]) -> Outcome<Vec<Datum>> {
        let results = self.reference_results(field, rows);
        if let Some(reason) =
            Unavailable::first(results.iter().filter_map(|r| r.as_ref().err().cloned()))
        {
            return Err(reason);
        }
        results.into_iter().collect()
    }
}
