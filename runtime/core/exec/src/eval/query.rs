//! Recomputing query graph, with per-read work accounting.

use std::{cmp::Ordering, collections::BTreeMap, rc::Rc};

use crate::runtime::{QueryCursor, QueryOrder};
use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, mint},
    plan::*,
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_oplib::{Fuel, collections::MAX_ELEMENTS};

use super::{
    EvalCounters, Evaluator,
    order::{self, Key},
};
use crate::{Datum, Reference, Refusal, RowKey, Value, cfc};

mod aggregate;
mod search;

enum DerivedKey {
    Group,
    Distinct,
    SubKey(Id),
}

/// A row of a query's output, with its stable identity, values, and order.
#[derive(Clone)]
pub struct OutputRow {
    pub id: Id,
    pub record: Datum,
    pub order: Rc<QueryOrder>,
}

impl OutputRow {
    /// Looks up a projected column.
    pub fn field(&self, field: FieldId) -> Result<&Datum, Refusal> {
        self.fields()?.get(&field.0).ok_or(Refusal::Missing)
    }

    /// The columns of the result row.
    pub fn fields(&self) -> Result<&BTreeMap<u32, Datum>, Refusal> {
        record(&self.record)
    }
}

pub(super) fn record(value: &Datum) -> Result<&BTreeMap<u32, Datum>, Refusal> {
    match &*value.value {
        Value::Record(fields) => Ok(fields),
        _ => Err(Refusal::InvalidInput),
    }
}

/// A single fresh read at the host snapshot's position.
#[derive(Clone)]
pub struct QueryOutput {
    pub rows: Vec<OutputRow>,
    pub existence: TimedLabel,
    pub cursors: BTreeMap<Id, QueryCursor>,
}

pub(super) fn recompute(
    evaluator: &Evaluator<'_>,
    query: QueryId,
    arguments: &[Datum],
    labels: &mut LabelDictionary,
    budget: u64,
    counts: &mut EvalCounters,
) -> Result<QueryOutput, Refusal> {
    counts.query_evaluations += 1;
    let mut read = Read {
        evaluator,
        observation: labels.public(),
        labels,
        counts,
        fuel: Fuel::new(budget),
        queries: Vec::new(),
        unavailable: Vec::new(),
    };
    let result = read.query(query, arguments);
    read.counts.fuel_used += budget - read.fuel.remaining();
    let (mut rows, cursors) = result?;
    for row in &mut rows {
        row.record.label = read
            .labels
            .join_ids(&read.observation, &row.record.label)
            .map_err(|_| Refusal::Refused)?;
    }
    read.counts.rows_returned += rows.len() as u64;
    Ok(QueryOutput {
        rows,
        existence: read.observation,
        cursors,
    })
}

type Rows = Vec<OutputRow>;
type Params = BTreeMap<ParameterId, Datum>;
type GraphOutput = (Rows, BTreeMap<Id, QueryCursor>);

struct Read<'a, 'b> {
    evaluator: &'a Evaluator<'a>,
    labels: &'b mut LabelDictionary,
    counts: &'b mut EvalCounters,
    observation: TimedLabel,
    fuel: Fuel,
    queries: Vec<QueryId>,
    unavailable: Vec<Unavailable>,
}

struct Unavailable {
    parameter: ParameterId,
    path: Vec<FieldId>,
    ty: TypeId,
    reason: Datum,
}

impl Read<'_, '_> {
    fn charge(&mut self, amount: usize) -> Result<(), Refusal> {
        self.fuel.charge(amount as u64).map_err(|_| Refusal::Limit)
    }

    fn observe(&mut self, label: &TimedLabel) -> Result<(), Refusal> {
        let clearance = self.evaluator.session.clearance();
        // RULING-NEEDED: LABEL-92
        if !self
            .labels
            .can_access_id(clearance, label)
            .map_err(|_| Refusal::Refused)?
        {
            return Err(Refusal::Refused);
        }
        self.observation = self
            .labels
            .join_ids(&self.observation, label)
            .map_err(|_| Refusal::Refused)?;
        Ok(())
    }

    fn value(&mut self, value: &Datum) -> Result<(), Refusal> {
        if !cfc::readable(value, self.evaluator.session.clearance(), self.labels)
            .map_err(|_| Refusal::Refused)?
        {
            return Err(Refusal::Refused);
        }
        self.observe(&value.label)
    }

    fn query(&mut self, id: QueryId, arguments: &[Datum]) -> Result<GraphOutput, Refusal> {
        if self.queries.len() >= 16 || self.queries.contains(&id) {
            return Err(Refusal::Limit);
        }
        self.queries.push(id);
        let parent = std::mem::take(&mut self.unavailable);
        let result = self.graph(id, arguments);
        self.unavailable = parent;
        self.queries.pop();
        result
    }

    fn graph(&mut self, id: QueryId, arguments: &[Datum]) -> Result<GraphOutput, Refusal> {
        let query = self
            .evaluator
            .plan()
            .queries
            .get(&id)
            .ok_or(Refusal::Missing)?;

        let mut caller = arguments.iter();
        let mut params = Params::new();
        for parameter in &query.parameters {
            self.charge(1)?;
            let value = match parameter.source {
                ParameterSource::Caller => caller.next().cloned(),
                _ => self
                    .evaluator
                    .session
                    .parameter(&parameter.source, self.labels)
                    .or_else(|| {
                        self.evaluator
                            .world
                            .query_parameters
                            .get(&(id, parameter.id))
                            .cloned()
                    }),
            }
            .ok_or(Refusal::InvalidInput)?;
            super::types::check(self.evaluator.plan(), parameter.ty, &value)?;
            if let Some(reason) = self.evaluator.world.reasons.get(&parameter.id) {
                if !matches!(*reason.value, Value::Reason(_)) {
                    return Err(Refusal::Refused);
                }
                self.unavailable.push(Unavailable {
                    parameter: parameter.id,
                    path: vec![],
                    ty: parameter.ty,
                    reason: reason.clone(),
                });
            } else {
                self.availability(parameter.id, &mut Vec::new(), parameter.ty, &value)?;
            }
            params.insert(parameter.id, value);
        }
        if caller.next().is_some() {
            return Err(Refusal::InvalidInput);
        }
        for input in &self.unavailable {
            if !query
                .guards
                .iter()
                .any(|g| g.parameter == input.parameter && g.path == input.path)
            {
                return Err(Refusal::Refused);
            }
        }
        let end = query.output.node.0 as usize;
        self.charge(end + 1)?;
        let mut needed = vec![false; end + 1];
        needed[end] = true;
        for index in (0..=end).rev() {
            if needed[index] {
                for edge in inputs(&query.nodes[index].operator) {
                    needed[edge.node.0 as usize] = true;
                }
            }
        }
        let mut results: Vec<Rows> = Vec::with_capacity(end + 1);
        for (node, needed) in query.nodes.iter().zip(needed) {
            let rows = if needed {
                self.charge(1)?;
                self.node(id, query, node, &results, &params)?
            } else {
                Vec::new()
            };
            if rows.len() > MAX_ELEMENTS {
                return Err(Refusal::Limit);
            }
            self.charge(rows.len())?;
            results.push(rows);
        }
        let mut cursors = BTreeMap::new();
        let rows = results.pop().ok_or(Refusal::InvalidInput)?;
        if let Operator::Window { spec, .. } = &query.nodes[end].operator {
            for row in &rows {
                let QueryOrder::Tuple { keys, .. } = &*row.order else {
                    return Err(Refusal::InvalidInput);
                };
                let [fields @ .., input_order, _] = keys.as_slice() else {
                    return Err(Refusal::InvalidInput);
                };
                cursors.insert(
                    row.id,
                    QueryCursor {
                        id: row.id,
                        input_order: Rc::clone(input_order),
                        fields: spec
                            .order
                            .iter()
                            .zip(fields)
                            .filter_map(|(key, part)| match (&key.column, &**part) {
                                (OrderColumn::Field { field }, QueryOrder::Field { value, .. }) => {
                                    Some((*field, value.clone()))
                                }
                                _ => None,
                            })
                            .collect(),
                    },
                );
            }
        }
        Ok((rows, cursors))
    }

    #[allow(clippy::too_many_arguments)]
    fn node(
        &mut self,
        id: QueryId,
        query: &QueryDef,
        node: &QueryNode,
        graph: &[Rows],
        params: &Params,
    ) -> Result<Rows, Refusal> {
        let rows = |from: &QueryEdge| graph[from.node.0 as usize].as_slice();
        match &node.operator {
            Operator::Scan { relation } => self.scan(*relation),
            Operator::Input { input, arguments } => {
                if arguments.is_empty() && self.evaluator.bindings.contains_key(input) {
                    return self.binding(*input);
                }
                let mut values = BTreeMap::new();
                for (id, argument) in arguments {
                    let value = self.argument(argument, params)?;
                    self.value(&value)?;
                    values.insert(*id, value);
                }
                let provider = self.evaluator.query_bindings.ok_or(Refusal::Missing)?;
                self.bound_output(provider.input(*input, &values)?)
            }
            Operator::PointRead {
                relation,
                reference,
            } => {
                let key = self.argument(reference, params)?;
                let row = self.lookup(&key, Some(*relation))?;
                let id = row_key(&key)?.id;
                Ok(vec![row.unwrap_or_else(|| self.no_match(id))])
            }
            Operator::CollectionPointRead {
                collection,
                reference,
            } => {
                let key = self.argument(reference, params)?;
                if let CollectionSource::Relation { relation } = collection {
                    let id = row_key(&key)?.id;
                    return Ok(vec![
                        self.lookup(&key, Some(*relation))?
                            .unwrap_or_else(|| self.no_match(id)),
                    ]);
                }
                self.value(&key)?;
                self.counts.lookups += 1;
                let id = row_key(&key)?.id;
                let collection = match collection {
                    CollectionSource::Binding { input } => self.binding(*input)?,
                    CollectionSource::Query { query } => self.query(*query, &[])?.0,
                    CollectionSource::Field { field } => {
                        let provider = self.evaluator.query_bindings.ok_or(Refusal::Missing)?;
                        self.bound_output(provider.collection_point(field, &key)?)?
                    }
                    CollectionSource::Relation { .. } => unreachable!("direct point read"),
                };
                Ok(vec![
                    collection
                        .into_iter()
                        .find(|row| row.id == id)
                        .unwrap_or_else(|| self.no_match(id)),
                ])
            }
            Operator::Lookup { from, field } => {
                let mut output = Vec::new();
                for source in rows(from) {
                    let reference = source.field(*field)?;
                    let record = self
                        .lookup(reference, None)?
                        .unwrap_or_else(|| self.no_match(source.id))
                        .record;
                    output.push(OutputRow {
                        record,
                        ..source.clone()
                    });
                }
                Ok(output)
            }
            Operator::Filter { from, predicate } => {
                let mut output = Vec::new();
                for row in rows(from) {
                    if self.predicate(*predicate, row)? {
                        output.push(row.clone());
                    }
                }
                Ok(output)
            }
            Operator::Map {
                from,
                function,
                sub_key,
            } => {
                let mut output = Vec::new();
                for row in rows(from) {
                    let record = self.function(*function, vec![row.record.clone()])?;
                    if let Some(key) = sub_key {
                        self.observe(&record.label)?;
                        let Value::Array(items) = &*record.value else {
                            return Err(Refusal::InvalidInput);
                        };
                        self.charge(items.len())?;
                        for (index, item) in items.iter().enumerate() {
                            let value = self.function(key.key, vec![item.clone()])?;
                            let id = self.derive(key.site, &value, DerivedKey::SubKey(row.id))?;
                            output.push(OutputRow {
                                id,
                                record: item.clone(),
                                order: tuple(
                                    vec![
                                        row.order.clone(),
                                        Rc::new(QueryOrder::Ordinal(index as u64)),
                                    ],
                                    Direction::Ascending,
                                ),
                            });
                        }
                    } else {
                        output.push(OutputRow {
                            record,
                            ..row.clone()
                        });
                    }
                    if output.len() > MAX_ELEMENTS {
                        return Err(Refusal::Limit);
                    }
                }
                Ok(output)
            }
            Operator::Join {
                left,
                right,
                on,
                kind,
                site,
            } => self.join(rows(left), rows(right), right.row_type, on, kind, *site),
            Operator::Group {
                from,
                key,
                aggregates,
                site,
            } => self.group(rows(from), *key, aggregates, (*site, node.row_type)),
            Operator::Distinct { from, key, site } => {
                self.distinct(rows(from), *key, *site, node.row_type)
            }
            Operator::Window { from, spec } => self.window(rows(from), spec, params),
            Operator::Union { sources } => {
                let mut output = Vec::new();
                for (index, from) in sources.iter().enumerate() {
                    let position = Rc::new(QueryOrder::Ordinal(index as u64));
                    self.charge(rows(from).len())?;
                    for row in rows(from) {
                        output.push(OutputRow {
                            order: tuple(
                                vec![position.clone(), row.order.clone()],
                                Direction::Ascending,
                            ),
                            ..row.clone()
                        });
                    }
                }
                Ok(output)
            }
            Operator::Apply { sources, function } => {
                let args = sources
                    .iter()
                    .map(|source| {
                        Datum::new(
                            Value::Array(
                                rows(source).iter().map(|row| row.record.clone()).collect(),
                            ),
                            self.observation.clone(),
                        )
                    })
                    .collect();
                let result = self.function(*function, args)?;
                self.observe(&result.label)?;
                let Value::Array(items) = &*result.value else {
                    return Err(Refusal::InvalidInput);
                };
                self.charge(items.len())?;
                let mut site = self.evaluator.plan().header.lineage.0;
                let ordinal = (graph.len() as u32).to_le_bytes();
                for (index, byte) in id.0.to_le_bytes().into_iter().chain(ordinal).enumerate() {
                    site[index] ^= byte;
                }
                // Apply has untraced output. These keys address positions in
                // this recomputation's output and are never allocation causes.
                Ok(items.iter().enumerate().map(|(index, record)| {
                    let id = mint(self.evaluator.identity, &Cause::Derived {
                        site: SiteId(site),
                        from: Derivation::SubKey {
                            input: "cfrow1:0000000000000000000000000000000000000000000000000000000000000000".parse().expect("zero identifier"),
                            key: commonfabric_core_ir::identity::IdentityKey::Integer(index as i64),
                        },
                    });
                    OutputRow { id, record: record.clone(), order: Rc::new(QueryOrder::Ordinal(index as u64)) }
                }).collect())
            }
            Operator::TextSearch {
                from,
                index,
                text,
                mode,
                prefix,
            } => {
                let text = self.argument(text, params)?;
                self.text_search(
                    rows(from),
                    search::index(query, from, *index, self.evaluator.plan())?,
                    &text,
                    mode,
                    *prefix,
                )
            }
            Operator::Nearest {
                from,
                index,
                target,
            } => {
                let target = self.argument(target, params)?;
                self.nearest(
                    rows(from),
                    search::index(query, from, *index, self.evaluator.plan())?,
                    &target,
                )
            }
            Operator::PerRow { from, .. }
            | Operator::PerRowRef { from, .. }
            | Operator::Members { from, .. } => {
                let provider = self.evaluator.query_bindings.ok_or(Refusal::Missing)?;
                self.bound_output(provider.project(&node.operator, rows(from))?)
            }
        }
    }

    fn bound_output(&mut self, output: QueryOutput) -> Result<Rows, Refusal> {
        self.observe(&output.existence)?;
        self.charge(output.rows.len())?;
        for row in &output.rows {
            self.observe(&row.record.label)?;
        }
        Ok(output.rows)
    }

    fn binding(&mut self, input: InputId) -> Result<Rows, Refusal> {
        let rows = self
            .evaluator
            .bindings
            .get(&input)
            .ok_or(Refusal::Missing)?;
        self.charge(rows.len())?;
        for row in rows {
            self.observe(&row.record.label)?;
        }
        Ok(rows.clone())
    }

    fn existence(&mut self, relation: RelationId) -> Result<(), Refusal> {
        let label = cfc::membership(self.evaluator.world, relation, self.labels)?;
        self.observe(&label)
    }

    fn scan(&mut self, relation: RelationId) -> Result<Rows, Refusal> {
        let skip = self
            .queries
            .last()
            .is_some_and(|id| self.evaluator.plan().queries[id].row_set_mode == RowSetMode::Skip);
        if skip {
            if !self.evaluator.plan().relations[&relation].allow_skip {
                return Err(Refusal::Refused);
            }
            self.observe(
                self.evaluator
                    .world
                    .existence
                    .get(&relation)
                    .ok_or(Refusal::Refused)?,
            )?;
        } else {
            self.existence(relation)?;
        }
        if let Some(trace) = &mut self.counts.observations {
            trace.scans.insert(relation);
        }
        let mut output = Vec::new();
        let world = self.evaluator.world;
        for (key, row) in world
            .rows
            .range(
                RowKey {
                    relation,
                    id: "cfrow1:0000000000000000000000000000000000000000000000000000000000000000"
                        .parse()
                        .expect("zero identifier"),
                }..,
            )
            .take_while(|(key, _)| key.relation == relation)
        {
            if !self.evaluator.in_scope(key) {
                continue;
            }
            self.counts.rows_scanned += 1;
            self.charge(1)?;
            if skip {
                let before = self.observation.clone();
                match self.row(key, row) {
                    Ok(item)
                        if cfc::readable(
                            &item.record,
                            self.evaluator.session.clearance(),
                            self.labels,
                        )
                        .map_err(|_| Refusal::Refused)? =>
                    {
                        output.push(item)
                    }
                    Ok(_) | Err(Refusal::Refused) => {
                        self.observation = before;
                        self.evaluator.audit.ok_or(Refusal::Refused)?(key)?;
                    }
                    Err(error) => return Err(error),
                }
            } else {
                output.push(self.row(key, row)?);
            }
        }
        sort_rows(&mut output, &mut self.fuel)?;
        Ok(output)
    }

    fn row(&mut self, key: &RowKey, row: &crate::Row) -> Result<OutputRow, Refusal> {
        self.observe(&row.existence)?;
        let occurrence = self.evaluator.world.row_order.get(key);
        if let Some((_, label)) = occurrence {
            self.observe(label)?;
        }
        let definition = self
            .evaluator
            .plan()
            .relations
            .get(&key.relation)
            .ok_or(Refusal::InvalidInput)?;
        let mut fields = BTreeMap::new();
        for field in definition.fields.keys() {
            self.charge(1)?;
            let value = cfc::project_field(
                self.evaluator.world,
                (key.relation, *field),
                &definition.fields[field].ty,
                row.fields.get(field),
                self.labels,
            )?;
            fields.insert(field.0, value);
        }
        if let Some(trace) = &mut self.counts.observations {
            for (field, value) in &fields {
                trace
                    .fields
                    .insert((key.clone(), FieldId(*field)), value.clone());
            }
        }
        Ok(OutputRow {
            id: key.id,
            record: Datum::new(Value::Record(fields), row.existence.clone()),
            order: Rc::new(QueryOrder::Scan {
                occurrence: occurrence.map(|x| x.0),
                id: key.id,
            }),
        })
    }

    fn no_match(&self, id: Id) -> OutputRow {
        OutputRow {
            id,
            record: Datum::new(Value::Undefined, self.observation.clone()),
            order: Rc::new(QueryOrder::Identity(id)),
        }
    }

    fn lookup(
        &mut self,
        value: &Datum,
        relation: Option<RelationId>,
    ) -> Result<Option<OutputRow>, Refusal> {
        self.value(value)?;
        if *value.value == Value::Undefined {
            return Ok(None);
        }
        self.charge(1)?;
        self.counts.lookups += 1;
        let key = row_key(value)?;
        if let Some(trace) = &mut self.counts.observations {
            trace.rows.insert(key.clone());
        }
        if relation.is_some_and(|rel| rel != key.relation) {
            return Err(Refusal::InvalidInput);
        }
        self.existence(key.relation)?;
        if !self.evaluator.in_scope(key) {
            return Ok(None);
        }
        if let Some(tombstone) = self.evaluator.world.tombstones.get(key) {
            self.observe(tombstone)?;
        }
        self.evaluator
            .world
            .rows
            .get(key)
            .map(|row| self.row(key, row))
            .transpose()
    }

    fn argument(&mut self, argument: &QueryArgument, params: &Params) -> Result<Datum, Refusal> {
        match argument {
            QueryArgument::Parameter { id } => params.get(id).cloned().ok_or(Refusal::InvalidInput),
            QueryArgument::Constant { id } => self.evaluator.constant(*id, self.labels),
            QueryArgument::Compute { function } => self.function(*function, Vec::new()),
            QueryArgument::Column { .. } => Err(Refusal::InvalidInput),
        }
    }

    fn availability(
        &mut self,
        parameter: ParameterId,
        path: &mut Vec<FieldId>,
        ty: TypeId,
        value: &Datum,
    ) -> Result<(), Refusal> {
        match (&self.evaluator.plan().types[ty.0 as usize], &*value.value) {
            (TypeDef::Available { .. }, Value::Reason(_)) => {
                self.unavailable.push(Unavailable {
                    parameter,
                    path: path.clone(),
                    ty,
                    reason: value.clone(),
                });
            }
            (TypeDef::Row { fields }, Value::Record(values)) => {
                for (key, child) in values {
                    path.push(FieldId(*key));
                    self.availability(parameter, path, fields[&FieldId(*key)].ty, child)?;
                    path.pop();
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn function(&mut self, id: FunctionId, args: Vec<Datum>) -> Result<Datum, Refusal> {
        let mut scoped;
        let evaluator = if self.unavailable.is_empty() {
            if self.evaluator.world.reasons.is_empty() {
                None
            } else {
                scoped = self.evaluator.world.clone();
                scoped.reasons.clear();
                Some(Evaluator {
                    world: &scoped,
                    ..*self.evaluator
                })
            }
        } else {
            let plan = self.evaluator.plan();
            let query = &plan.queries[self.queries.last().ok_or(Refusal::Refused)?];
            let parameters = &plan.functions[id.0 as usize].body.parameters;
            scoped = self.evaluator.world.clone();
            scoped.reasons.clear();
            for input in &self.unavailable {
                if !query.guards.iter().any(|g| {
                    g.consumer == id && g.parameter == input.parameter && g.path == input.path
                }) {
                    return Err(Refusal::Refused);
                }
                let mut slots = parameters
                    .iter()
                    .enumerate()
                    .filter(|(_, ty)| **ty == input.ty);
                let (index, _) = slots.next().ok_or(Refusal::Refused)?;
                if slots.next().is_some()
                    || scoped
                        .reasons
                        .insert(ParameterId(index as u32), input.reason.clone())
                        .is_some()
                {
                    return Err(Refusal::Refused);
                }
            }
            for reason in scoped.reasons.values() {
                self.value(reason)?;
            }
            Some(Evaluator {
                world: &scoped,
                ..*self.evaluator
            })
        };
        let run = evaluator.as_ref().unwrap_or(self.evaluator).function(
            id,
            args,
            self.labels,
            self.fuel.remaining(),
        )?;
        if let Some(trace) = &mut self.counts.observations {
            trace.rows.extend(run.observations.rows);
            trace.fields.extend(run.observations.fields);
            trace.scans.extend(run.observations.scans);
        }
        self.counts.function_steps += run.fuel_used;
        self.fuel
            .charge(run.fuel_used)
            .map_err(|_| Refusal::Limit)?;
        self.observe(&run.fuel_label)?;
        let value = run.result.map_err(|fault| cfc::query_fault(fault.fault))?;
        Ok(value)
    }

    fn predicate(&mut self, function: FunctionId, row: &OutputRow) -> Result<bool, Refusal> {
        let value = self.function(function, vec![row.record.clone()])?;
        self.observe(&value.label)?;
        match *value.value {
            Value::Bool(result) => Ok(result),
            _ => Err(Refusal::InvalidInput),
        }
    }

    fn derive(&mut self, site: SiteId, value: &Datum, derive: DerivedKey) -> Result<Id, Refusal> {
        self.value(value)?;
        Ok(Key::new(&value.value)?.with(|key| {
            let from = match derive {
                DerivedKey::Group => Derivation::Group(key),
                DerivedKey::Distinct => Derivation::Distinct(key),
                DerivedKey::SubKey(input) => Derivation::SubKey { input, key },
            };
            mint(self.evaluator.identity, &Cause::Derived { site, from })
        }))
    }

    fn window(
        &mut self,
        rows: &[OutputRow],
        spec: &Window,
        params: &Params,
    ) -> Result<Rows, Refusal> {
        let count = self.argument(&spec.count, params)?;
        self.value(&count)?;
        let count = size(&count)?;
        let offset = if let Some(offset) = &spec.offset {
            let value = self.argument(offset, params)?;
            self.value(&value)?;
            size(&value)?
        } else {
            0
        };
        let mut sorted = Vec::with_capacity(rows.len());
        for row in rows {
            sorted.push(OutputRow {
                order: self.window_order(spec, row.id, row.order.clone(), |field| {
                    row.field(field).cloned()
                })?,
                ..row.clone()
            });
        }
        sort_rows(&mut sorted, &mut self.fuel)?;
        let start = match &spec.anchor {
            WindowAnchor::Start => 0,
            WindowAnchor::End => {
                sorted.reverse();
                0
            }
            WindowAnchor::Cursor { value } => {
                let value = self.argument(value, params)?;
                self.value(&value)?;
                let token = match &*value.value {
                    Value::Bytes(token) | Value::Opaque(token) => token,
                    _ => return Err(Refusal::InvalidInput),
                };
                let cursor = self
                    .evaluator
                    .world
                    .cursors
                    .get(token)
                    .ok_or(Refusal::Refused)?;
                let position =
                    self.window_order(spec, cursor.id, cursor.input_order.clone(), |field| {
                        cursor.fields.get(&field).cloned().ok_or(Refusal::Refused)
                    })?;
                let mut start = 0;
                let mut end = sorted.len();
                while start < end {
                    let middle = start + (end - start) / 2;
                    if order::compare(&sorted[middle].order, &position, &mut self.fuel)?
                        == Ordering::Greater
                    {
                        end = middle;
                    } else {
                        start = middle + 1;
                    }
                }
                start
            }
        };
        Ok(sorted
            .into_iter()
            .skip(start.saturating_add(offset))
            .take(count)
            .collect())
    }

    fn window_order(
        &mut self,
        spec: &Window,
        id: Id,
        input: Rc<QueryOrder>,
        field_value: impl Fn(FieldId) -> Result<Datum, Refusal>,
    ) -> Result<Rc<QueryOrder>, Refusal> {
        let mut keys = Vec::with_capacity(spec.order.len() + 2);
        for key in &spec.order {
            let part = match key.column {
                OrderColumn::Field { field } => {
                    let value = field_value(field)?;
                    self.value(&value)?;
                    Rc::new(QueryOrder::Field {
                        value,
                        direction: key.direction.clone(),
                    })
                }
                OrderColumn::InputOrder => tuple(vec![input.clone()], key.direction.clone()),
                OrderColumn::RowIdentity => tuple(
                    vec![Rc::new(QueryOrder::Identity(id))],
                    key.direction.clone(),
                ),
            };
            keys.push(part);
        }
        keys.push(input);
        keys.push(Rc::new(QueryOrder::Identity(id)));
        // End reads start at the opposite side of the specified direction.
        Ok(tuple(keys, spec.direction.clone()))
    }

    fn join(
        &mut self,
        left: &[OutputRow],
        right: &[OutputRow],
        right_type: TypeId,
        on: &[JoinKey],
        kind: &JoinKind,
        site: SiteId,
    ) -> Result<Rows, Refusal> {
        for key in on {
            for row in left {
                self.value(row.field(key.left)?)?;
            }
            for row in right {
                self.value(row.field(key.right)?)?;
            }
        }
        let mut output = Vec::new();
        for l in left {
            let mut matched = false;
            for r in right {
                self.charge(1)?;
                let mut equal = true;
                for key in on {
                    let l = l.field(key.left)?;
                    let r = r.field(key.right)?;
                    if order::values(&l.value, &r.value, &mut self.fuel)? != Ordering::Equal {
                        equal = false;
                        break;
                    }
                }
                if equal {
                    matched = true;
                    self.charge(1)?;
                    if output.len() == MAX_ELEMENTS {
                        return Err(Refusal::Limit);
                    }
                    output.push(self.join_row(l, Some(r), right_type, kind, site)?);
                }
            }
            if !matched && matches!(kind, JoinKind::Left { .. }) {
                output.push(self.join_row(l, None, right_type, kind, site)?);
            }
        }
        Ok(output)
    }

    fn join_row(
        &mut self,
        left: &OutputRow,
        right: Option<&OutputRow>,
        right_type: TypeId,
        kind: &JoinKind,
        site: SiteId,
    ) -> Result<OutputRow, Refusal> {
        let id = mint(
            self.evaluator.identity,
            &Cause::Derived {
                site,
                from: Derivation::Join {
                    left: left.id,
                    right: right.map(|row| row.id),
                },
            },
        );
        let mut fields = left.fields()?.clone();
        if let Some(right) = right {
            fields.extend(right.fields()?.clone());
        } else {
            for field in columns(self.evaluator.plan(), right_type)?.keys() {
                fields.insert(
                    *field,
                    Datum::new(Value::Undefined, self.observation.clone()),
                );
            }
        }
        if let JoinKind::Left { matched } = kind {
            fields.insert(
                matched.0,
                Datum::new(Value::Bool(right.is_some()), self.observation.clone()),
            );
        }
        let mut keys = vec![left.order.clone()];
        if let Some(right) = right {
            keys.push(right.order.clone());
        }
        Ok(OutputRow {
            id,
            order: tuple(keys, Direction::Ascending),
            record: Datum::new(Value::Record(fields), self.observation.clone()),
        })
    }
}

fn sort_rows(rows: &mut [OutputRow], fuel: &mut Fuel) -> Result<(), Refusal> {
    if rows.len() < 2 {
        return Ok(());
    }
    let middle = rows.len() / 2;
    sort_rows(&mut rows[..middle], fuel)?;
    sort_rows(&mut rows[middle..], fuel)?;
    let sorted = rows.to_vec();
    let (left, right) = sorted.split_at(middle);
    let (mut l, mut r) = (0, 0);
    for row in rows {
        if r == right.len()
            || (l < left.len()
                && order::compare(&left[l].order, &right[r].order, fuel)? != Ordering::Greater)
        {
            *row = left[l].clone();
            l += 1;
        } else {
            *row = right[r].clone();
            r += 1;
        }
    }
    Ok(())
}

fn row_key(datum: &Datum) -> Result<&RowKey, Refusal> {
    match &*datum.value {
        Value::Reference(Reference::Row(row)) => Ok(row),
        Value::Some(value) => row_key(value),
        _ => Err(Refusal::InvalidInput),
    }
}

fn size(value: &Datum) -> Result<usize, Refusal> {
    match *value.value {
        Value::Int(value) if value >= 0 => Ok((value as u64).min(u64::from(u32::MAX)) as usize),
        Value::Number(value) => {
            let value = f64::from_bits(value.bits());
            if value.is_finite() && value >= 0.0 && value.fract() == 0.0 {
                Ok(value.min(f64::from(u32::MAX)) as usize)
            } else {
                Err(Refusal::InvalidInput)
            }
        }
        _ => Err(Refusal::InvalidInput),
    }
}

fn columns(plan: &ExecutablePlan, ty: TypeId) -> Result<BTreeMap<u32, TypeId>, Refusal> {
    let ty = plan.types.get(ty.0 as usize);
    match ty {
        Some(TypeDef::Row { fields }) => Ok(fields.iter().map(|(id, ty)| (id.0, ty.ty)).collect()),
        Some(TypeDef::Record { fields }) => {
            Ok(fields.iter().map(|(id, ty)| (*id, ty.ty)).collect())
        }
        _ => Err(Refusal::InvalidInput),
    }
}

fn tuple(keys: Vec<Rc<QueryOrder>>, direction: Direction) -> Rc<QueryOrder> {
    Rc::new(QueryOrder::Tuple { keys, direction })
}

fn inputs(operator: &Operator) -> Vec<&QueryEdge> {
    match operator {
        Operator::Lookup { from, .. }
        | Operator::Filter { from, .. }
        | Operator::Map { from, .. }
        | Operator::Group { from, .. }
        | Operator::Window { from, .. }
        | Operator::Distinct { from, .. }
        | Operator::PerRow { from, .. }
        | Operator::PerRowRef { from, .. }
        | Operator::Members { from, .. }
        | Operator::TextSearch { from, .. }
        | Operator::Nearest { from, .. } => vec![from],
        Operator::Join { left, right, .. } => vec![left, right],
        Operator::Union { sources } | Operator::Apply { sources, .. } => sources.iter().collect(),
        _ => Vec::new(),
    }
}

impl Evaluator<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn template_window(
        &self,
        query: QueryId,
        window: &Window,
        caller: &[Datum],
        output: &QueryOutput,
        labels: &mut LabelDictionary,
        fuel: u64,
        counters: &mut EvalCounters,
    ) -> Result<QueryOutput, Refusal> {
        let mut args = caller.iter();
        let mut params = Params::new();
        for parameter in &self.plan().queries[&query].parameters {
            let value = match parameter.source {
                ParameterSource::Caller => args.next().cloned(),
                _ => self
                    .session
                    .parameter(&parameter.source, labels)
                    .or_else(|| {
                        self.world
                            .query_parameters
                            .get(&(query, parameter.id))
                            .cloned()
                    }),
            }
            .ok_or(Refusal::InvalidInput)?;
            params.insert(parameter.id, value);
        }
        let mut read = Read {
            evaluator: self,
            observation: output.existence.clone(),
            labels,
            counts: counters,
            fuel: Fuel::new(fuel),
            queries: Vec::new(),
            unavailable: Vec::new(),
        };
        let rows = read.window(&output.rows, window, &params)?;
        Ok(QueryOutput {
            rows,
            existence: read.observation,
            cursors: BTreeMap::new(),
        })
    }
}
