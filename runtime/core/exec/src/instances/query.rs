//! Pushes the caller's keys and projection to an authenticated source index.

use std::{collections::BTreeMap, rc::Rc};

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::schema::Index;

use super::FieldMap;
use crate::{
    Datum, Refusal, RowKey, Value, World,
    cfc::{self, Session},
    client,
    eval::{
        OutputRow, QueryBindings, QueryOutput,
        indexed::{Access, WindowRead},
    },
    runtime::QueryOrder,
};

/// Captures the input's routing decision without retaining any provider rows.
pub struct BoundQuery {
    pub target_instance: Id,
    pub query_id: QueryId,
    pub parameters: BTreeMap<ParameterId, Datum>,
    pub fields: FieldMap,
}

/// Dispatches query inputs to the selected instance at the current snapshot.
pub struct Inputs<'a, F> {
    pub bindings: &'a BTreeMap<InputId, BoundQuery>,
    pub execute: F,
    pub projections: Option<&'a dyn QueryBindings>,
}

impl<F> QueryBindings for Inputs<'_, F>
where
    F: Fn(&BoundQuery, &BTreeMap<ParameterId, Datum>) -> Result<QueryOutput, Refusal>,
{
    fn input(
        &self,
        input: InputId,
        parameters: &BTreeMap<ParameterId, Datum>,
    ) -> Result<QueryOutput, Refusal> {
        let binding = self.bindings.get(&input).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Missing
        })?;
        let mut args = binding.parameters.clone();
        for (&key, value) in parameters {
            if args.insert(key, value.clone()).is_some() {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                });
            }
        }
        (self.execute)(binding, &args)
    }

    fn collection_point(
        &self,
        field: &FieldUse,
        reference: &Datum,
    ) -> Result<QueryOutput, Refusal> {
        self.projections
            .ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })?
            .collection_point(field, reference)
    }

    fn project(&self, operator: &Operator, rows: &[OutputRow]) -> Result<QueryOutput, Refusal> {
        self.projections
            .ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })?
            .project(operator, rows)
    }
}

/// A verified equality range. The host supplies all live visibility classes
/// and the membership bound from the same source snapshot.
pub struct RangeSource<'a> {
    pub plan: &'a ExecutablePlan,
    pub relation: RelationId,
    pub index: Index,
    pub keys: &'a [(ParameterId, TypeId)],
    pub access: Access<'a>,
    pub world: &'a World,
    pub session: &'a Session,
    pub limit: u32,
}

impl RangeSource<'_> {
    /// Reads the matching prefix and returns only the reader's columns.
    pub fn execute(
        self,
        parameters: &BTreeMap<ParameterId, Datum>,
        fields: &FieldMap,
        labels: &mut LabelDictionary,
    ) -> Result<QueryOutput, Refusal> {
        let definition = self.plan.relations.get(&self.relation).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Missing
        })?;
        let relation = match self.access.source {
            crate::eval::indexed::Source::Loaded(image) => image.relation_key(),
            #[cfg(not(target_arch = "wasm32"))]
            crate::eval::indexed::Source::Sqlite(_, key) => key,
        };
        if relation.relation != self.relation
            || relation.lineage != self.plan.header.lineage
            || definition.scope != Scope::PerSpace
            || self.keys.is_empty()
            || parameters.len() != self.keys.len()
        {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        let Index::Declared(index) = self.index else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        let Some(IndexDef::Ordered { keys }) = definition.indexes.get(&SearchIndexId(index)) else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        if keys.len() < self.keys.len()
            || self
                .keys
                .iter()
                .map(|(id, _)| id)
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != self.keys.len()
        {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        let mut existence = cfc::membership(self.world, self.relation, labels)?;
        let mut prefix = Vec::new();
        for ((id, ty), key) in self.keys.iter().zip(keys) {
            let OrderColumn::Field { field } = key.column else {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                });
            };
            if definition.fields.get(&field).map(|f| f.ty.ty) != Some(*ty) {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                });
            }
            let argument = parameters.get(id).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            })?;
            if !cfc::readable(argument, self.session.clearance(), labels).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })? {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            let mut pending = vec![argument];
            while let Some(part) = pending.pop() {
                existence = join(labels, &existence, &part.label)?;
                pending.extend(part.children());
            }
            prefix.push(Some(client::encode_field(self.plan, *ty, argument)?));
        }
        for label in self.access.classes.values() {
            existence = join(labels, &existence, label)?;
        }
        if !labels
            .can_access_id(self.session.clearance(), &existence)
            .map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?
        {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        let mut read = WindowRead::new(self.index, self.limit as usize);
        read.now = self.session.event_time();
        read.prefix = &prefix;
        let classes = Vec::from_iter(self.access.classes.keys().copied());
        let matches = read.read(self.access.source, &classes)?;
        let mut world = World::default();
        let mut keys = Vec::with_capacity(matches.len());
        let selected = fields
            .values()
            .map(|field| field.0)
            .collect::<std::collections::BTreeSet<_>>();
        let confirmed = matches
            .into_iter()
            .map(|mut row| {
                row.fields.retain(|id, _| selected.contains(id));
                row.field_labels.retain(|id, _| selected.contains(id));
                keys.push(RowKey {
                    relation: self.relation,
                    id: Id::from_bytes(row.id),
                });
                client::ConfirmedRow {
                    relation: self.relation,
                    row,
                }
            })
            .collect();
        client::update_rows(
            &mut world,
            &client::BrowserPolicy {
                time: read.now.max(0) as u64,
                ..Default::default()
            },
            self.plan,
            confirmed,
            self.access.classes,
            &labels.public(),
            &Default::default(),
        )?;
        let mut rows = Vec::with_capacity(keys.len());
        for key in keys {
            let row = world.rows.get(&key).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })?;
            let label = join(labels, &existence, &row.existence)?;
            let mut projected = BTreeMap::new();
            for (&local, &remote) in fields {
                let field = definition.fields.get(&remote).ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                })?;
                let value = cfc::project_field(
                    self.world,
                    (self.relation, remote),
                    &field.ty,
                    row.fields.get(&remote),
                    labels,
                )?;
                projected.insert(local.0, value);
            }
            let record = Datum::new(Value::Record(projected), label);
            if !cfc::readable(&record, self.session.clearance(), labels).map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })? {
                return Err({
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                });
            }
            rows.push(OutputRow {
                id: key.id,
                record,
                order: Rc::new(QueryOrder::Ordinal(rows.len() as u64)),
            });
        }
        Ok(QueryOutput {
            rows,
            existence,
            cursors: BTreeMap::new(),
        })
    }
}

fn join(
    labels: &mut LabelDictionary,
    a: &TimedLabel,
    b: &TimedLabel,
) -> Result<TimedLabel, Refusal> {
    labels.join_ids(a, b).map_err(|_| {
        eprintln!("REF {}:{}", file!(), line!());
        Refusal::Refused
    })
}
