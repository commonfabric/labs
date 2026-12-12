//! Recomputing query graph, with per-read work accounting.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;
use std::{cmp::Ordering, collections::HashMap, rc::Rc};

use crate::runtime::{ExecutionOrigin, QueryCursor, QueryOrder};
use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, mint},
    plan::*,
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_oplib::{
    Fuel,
    collections::{MAX_ELEMENTS, MAX_VALUE_BYTES},
    text::relative_index,
};

use super::{
    EvalCounters, Evaluator,
    order::{self, Key},
};
use crate::{Datum, Reference, Refusal, RowKey, Value, cfc};

mod aggregate;
#[cfg(not(target_arch = "wasm32"))]
mod lookup;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use lookup::LookupCache;
#[cfg(not(target_arch = "wasm32"))]
pub mod postings;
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
    pub fn fields(&self) -> Result<&PlanTable<u32, Datum>, Refusal> {
        record(&self.record)
    }
}

pub(super) fn record(value: &Datum) -> Result<&PlanTable<u32, Datum>, Refusal> {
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
    pub cursors: PlanTable<Id, QueryCursor>,
}

pub(super) fn recompute(
    evaluator: &Evaluator<'_>,
    query: QueryId,
    arguments: &[Datum],
    branch: TimedLabel,
    labels: &mut LabelDictionary,
    budget: u64,
    counts: &mut EvalCounters,
) -> Result<QueryOutput, Refusal> {
    evaluate(
        evaluator,
        (query, arguments),
        branch,
        labels,
        budget,
        counts,
        #[cfg(not(target_arch = "wasm32"))]
        None,
    )
}

/// Each selected group carries its first source row for identity and cursor
/// construction. Its count comes from the same snapshot's durable partials.
pub(super) fn evaluate(
    evaluator: &Evaluator<'_>,
    (query, arguments): (QueryId, &[Datum]),
    branch: TimedLabel,
    labels: &mut LabelDictionary,
    budget: u64,
    counts: &mut EvalCounters,
    #[cfg(not(target_arch = "wasm32"))] grouped_counts: Option<BTreeMap<Id, i64>>,
) -> Result<QueryOutput, Refusal> {
    counts.query_evaluations += 1;
    counts.unavailable = None;
    let mut read = Read {
        evaluator,
        observation: branch,
        labels,
        counts,
        fuel: Fuel::new(budget),
        queries: Vec::new(),
        #[cfg(not(target_arch = "wasm32"))]
        grouped_counts,
        row_bytes: 0,
        unavailable: Vec::new(),
    };
    let result = read.query(query, arguments);
    read.counts.fuel_used += budget - read.fuel.remaining();
    if let Some(outcome) = &mut read.counts.unavailable {
        read.observation = read
            .labels
            .join_ids(&read.observation, &outcome.label)
            .map_err(|_| Refusal::Refused)?;
        outcome.label = read.observation.clone();
    }
    read.counts.query_fault_label = result.is_err().then(|| read.observation.clone());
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
type Params<'a> = PlanTable<ParameterId, (&'a Parameter, Datum)>;
type GraphOutput = (Rows, PlanTable<Id, QueryCursor>);

struct Read<'a, 'b> {
    evaluator: &'a Evaluator<'a>,
    labels: &'b mut LabelDictionary,
    counts: &'b mut EvalCounters,
    observation: TimedLabel,
    fuel: Fuel,
    queries: Vec<QueryId>,
    #[cfg(not(target_arch = "wasm32"))]
    grouped_counts: Option<BTreeMap<Id, i64>>,
    row_bytes: usize,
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

    // Window inputs may exceed the array length limit. Bound intermediate
    // storage as rows are produced, including fan-out from joins and flat maps.
    fn push_row(&mut self, rows: &mut Rows, row: OutputRow) -> Result<(), Refusal> {
        self.reserve_rows(&row, 1)?;
        rows.push(row);
        Ok(())
    }

    fn reserve_rows(&mut self, row: &OutputRow, count: usize) -> Result<(), Refusal> {
        const ROW_BYTES: usize = 256;
        const _: () = assert!(ROW_BYTES >= core::mem::size_of::<OutputRow>());
        self.row_bytes = self.row_bytes.saturating_add(
            ROW_BYTES
                .saturating_add(row.record.value.allocation_bytes())
                .saturating_mul(count),
        );
        if self.row_bytes > MAX_VALUE_BYTES {
            return Err(Refusal::Limit);
        }
        Ok(())
    }

    fn observe(&mut self, label: &TimedLabel) -> Result<(), Refusal> {
        let clearance = self.evaluator.session.clearance();
        self.observation = self
            .labels
            .join_ids(&self.observation, label)
            .map_err(|_| Refusal::Refused)?;
        // RULING-NEEDED: LABEL-92
        if !self
            .labels
            .can_access_id(clearance, label)
            .map_err(|_| Refusal::Refused)?
        {
            return Err(Refusal::Refused);
        }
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
        let mut params = Vec::new();
        for parameter in &query.parameters {
            self.charge(1)?;
            let value = match parameter.source {
                ParameterSource::Caller => caller.next().cloned(),
                ParameterSource::Input { input }
                    if self.evaluator.world.inputs.contains_key(&input) =>
                {
                    Some(self.evaluator.input(input, self.labels)?)
                }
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
            params.push((parameter.id, (parameter, value)));
        }
        let params: Params = params.into_iter().collect();
        if caller.next().is_some() {
            return Err(Refusal::InvalidInput);
        }
        let reasons = self
            .unavailable
            .iter()
            .filter(|input| {
                !query
                    .guards
                    .iter()
                    .any(|g| g.parameter == input.parameter && g.path == input.path)
            })
            .filter_map(|input| crate::availability::Unavailable::from_datum(&input.reason));
        if let Some(reason) = crate::availability::Unavailable::first(reasons) {
            self.counts.unavailable = Some(reason);
            return Err(Refusal::Refused);
        }
        let end = query.output.node.0 as usize;
        self.charge(end + 1)?;
        let mut needed = vec![false; end + 1];
        let mut uses = vec![0usize; end + 1];
        let mut windowed = vec![true; end + 1];
        windowed[end] = false;
        needed[end] = true;
        for index in (0..=end).rev() {
            if needed[index] {
                for edge in inputs(&query.nodes[index].operator) {
                    let source = edge.node.0 as usize;
                    needed[source] = true;
                    uses[source] += 1;
                    windowed[source] &= windowed[index]
                        || matches!(query.nodes[index].operator, Operator::Window { .. });
                }
            }
        }
        self.scope_legacy_guards(query, &needed)?;
        let mut results: Vec<Rows> = Vec::with_capacity(end + 1);
        // Only a single consumer can take ownership of a sort's order.
        let mut fused = vec![None; end + 1];
        for (i, node) in query.nodes.iter().take(end + 1).enumerate() {
            if let Operator::Window { from, spec } = &node.operator {
                let source = from.node.0 as usize;
                if needed[i]
                    && uses[source] == 1
                    && let Operator::Sort { from, compare } = &query.nodes[source].operator
                    && let Some(key) = commonfabric_core_verify::numeric_window_sort(
                        self.evaluator.plan(),
                        *compare,
                        spec,
                    )
                {
                    needed[source] = false;
                    fused[i] = Some((from.node.0 as usize, key));
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if needed.get(1) == Some(&true)
            && let Some(source) = self.evaluator.postings
            && let Some(site) = source.sites.get(&id)
            && !source.expired.contains(&site.relation)
        {
            needed[0] = false;
            needed[1] = false;
            results.push(vec![]);
            results.push(self.postings(source, site, query, &params)?);
        }
        let mut filtered: Option<Rows> = None;
        for (i, (node, required)) in query
            .nodes
            .iter()
            .zip(needed.iter().copied())
            .enumerate()
            .skip(results.len())
        {
            let rows = if let Some(rows) = filtered.take() {
                rows
            } else if let Some((source, key)) = fused[i].take() {
                let Operator::Window { spec, .. } = &node.operator else {
                    unreachable!()
                };
                self.charge(2)?;
                self.window(&results[source], spec, &params, Some(key))?
            } else if required {
                self.charge(1)?;
                #[cfg(not(target_arch = "wasm32"))]
                if uses[i] == 1
                    && needed.get(i + 1) == Some(&true)
                    && let Operator::Scan { relation } = node.operator
                    && let Some(rows) =
                        self.indexed_filter(query, i, relation, windowed[i], &params)
                {
                    // The lookup charges both nodes and the full scan output.
                    // The filter output still passes the graph's size checks.
                    results.push(Vec::new());
                    filtered = Some(rows);
                    continue;
                }
                self.node(id, query, node, &results, &params)?
            } else {
                Vec::new()
            };
            if !windowed[i] && rows.len() > MAX_ELEMENTS {
                return Err(Refusal::Limit);
            }
            self.charge(rows.len())?;
            results.push(rows);
        }
        let mut cursors = Vec::new();
        let rows = results.pop().ok_or(Refusal::InvalidInput)?;
        if let Operator::Window { spec, .. } = &query.nodes[end].operator {
            for row in &rows {
                let QueryOrder::Tuple { keys, .. } = &*row.order else {
                    return Err(Refusal::InvalidInput);
                };
                let [fields @ .., input_order, _] = keys.as_slice() else {
                    return Err(Refusal::InvalidInput);
                };
                cursors.push((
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
                ));
            }
        }
        Ok((rows, cursors.into_iter().collect()))
    }

    /// Keeps host reason scopes for verified consumers without explicit guard operands.
    fn scope_legacy_guards(&mut self, query: &QueryDef, needed: &[bool]) -> Result<(), Refusal> {
        if self.unavailable.is_empty() {
            return Ok(());
        }
        let mut explicit = Vec::new();
        for (node, needed) in query.nodes.iter().zip(needed) {
            if *needed
                && let Operator::ApplyWithArguments {
                    arguments,
                    function,
                    ..
                } = &node.operator
            {
                self.charge(arguments.len())?;
                for argument in arguments {
                    if let QueryArgument::GuardedParameter { id, path, .. } = argument {
                        self.charge(path.len())?;
                        explicit.push((*function, *id, path.as_slice()));
                    }
                }
            }
        }
        self.charge(query.guards.len())?;
        let explicit: PlanKeys<_> = explicit.into_iter().collect();
        let legacy = query
            .guards
            .iter()
            .filter(|g| !explicit.contains(&(g.consumer, g.parameter, g.path.as_slice())))
            .map(|g| (g.parameter, g.path.as_slice()))
            .collect::<PlanKeys<_>>();
        self.unavailable
            .retain(|input| legacy.contains(&(input.parameter, input.path.as_slice())));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn node(
        &mut self,
        id: QueryId,
        query: &QueryDef,
        node: &QueryNode,
        graph: &[Rows],
        params: &Params<'_>,
    ) -> Result<Rows, Refusal> {
        let rows = |from: &QueryEdge| graph[from.node.0 as usize].as_slice();
        match &node.operator {
            Operator::Project {
                from,
                sources,
                arguments,
                function,
                filter,
                first,
            } => {
                let (args, guarded) = self.query_arguments(sources, graph, arguments, params)?;
                let mut output = Vec::new();
                for row in rows(from) {
                    let Some(record) =
                        self.project_row(*function, &args, &guarded, *filter, row)?
                    else {
                        continue;
                    };
                    self.push_row(
                        &mut output,
                        OutputRow {
                            record,
                            ..row.clone()
                        },
                    )?;
                    if *first {
                        break;
                    }
                }
                Ok(output)
            }
            Operator::Sort { from, compare } => {
                // Keep the comparator's merge schedule and fuel charges,
                // moving indices instead of cloning labeled rows each pass.
                let input = rows(from);
                let mut sorted: Vec<_> = (0..input.len()).collect();
                let mut merged = Vec::with_capacity(input.len());
                let mut width = 1;
                while width < sorted.len() {
                    self.charge(sorted.len())?;
                    merged.clear();
                    for pair in sorted.chunks(width * 2) {
                        let split = width.min(pair.len());
                        let mut left = pair[..split].iter().peekable();
                        let mut right = pair[split..].iter().peekable();
                        while let (Some(&&i), Some(&&j)) = (left.peek(), right.peek()) {
                            let (a, b) = (&input[i], &input[j]);
                            self.observe(&a.record.label)?;
                            self.observe(&b.record.label)?;
                            let after = match (&*a.record.value, &*b.record.value) {
                                (_, Value::Undefined) => false,
                                (Value::Undefined, _) => true,
                                _ => {
                                    let result = self.function(
                                        *compare,
                                        vec![a.record.clone(), b.record.clone()],
                                    )?;
                                    self.observe(&result.label)?;
                                    crate::runtime::numeric::as_number(&result.value)
                                        .map_err(|_| Refusal::InvalidInput)?
                                        > 0.0
                                }
                            };
                            merged.extend(if after { right.next() } else { left.next() }.copied());
                        }
                        merged.extend(left.copied());
                        merged.extend(right.copied());
                    }
                    std::mem::swap(&mut sorted, &mut merged);
                    width *= 2;
                }
                Ok(sorted
                    .into_iter()
                    .enumerate()
                    .map(|(i, source)| OutputRow {
                        id: input[source].id,
                        record: input[source].record.clone(),
                        order: Rc::new(QueryOrder::Ordinal(i as u64)),
                    })
                    .collect())
            }
            Operator::Scan { relation } => self.scan(
                *relation,
                matches!(
                    self.evaluator.plan.types[node.row_type.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::RowRef { .. }
                    }
                ),
            ),
            Operator::Input { input, arguments } => {
                if arguments.is_empty() && self.evaluator.bindings.contains_key(input) {
                    return self.binding(*input);
                }
                let mut values = PlanTable::new();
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
                    self.push_row(
                        &mut output,
                        OutputRow {
                            record,
                            ..source.clone()
                        },
                    )?;
                }
                Ok(output)
            }
            Operator::Filter { from, predicate } => {
                let mut output = Vec::new();
                for row in rows(from) {
                    if self.predicate(*predicate, row)? {
                        self.push_row(&mut output, row.clone())?;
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
                            self.push_row(
                                &mut output,
                                OutputRow {
                                    id,
                                    record: item.clone(),
                                    order: tuple(
                                        vec![
                                            row.order.clone(),
                                            Rc::new(QueryOrder::Ordinal(index as u64)),
                                        ],
                                        Direction::Ascending,
                                    ),
                                },
                            )?;
                        }
                    } else {
                        self.push_row(
                            &mut output,
                            OutputRow {
                                record,
                                ..row.clone()
                            },
                        )?;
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
            Operator::Window { from, spec } => self.window(rows(from), spec, params, None),
            Operator::Union { sources } => {
                let mut output = Vec::new();
                for (index, from) in sources.iter().enumerate() {
                    let position = Rc::new(QueryOrder::Ordinal(index as u64));
                    self.charge(rows(from).len())?;
                    for row in rows(from) {
                        self.push_row(
                            &mut output,
                            OutputRow {
                                order: tuple(
                                    vec![position.clone(), row.order.clone()],
                                    Direction::Ascending,
                                ),
                                ..row.clone()
                            },
                        )?;
                    }
                }
                Ok(output)
            }
            Operator::Apply { sources, function } => {
                let args = self.query_arrays(sources, graph)?;
                let result = self.function(*function, args)?;
                let mut site = self.evaluator.plan().header.lineage.0;
                let ordinal = (graph.len() as u32).to_le_bytes();
                for (index, byte) in id.0.to_le_bytes().into_iter().chain(ordinal).enumerate() {
                    site[index] ^= byte;
                }
                self.applied_rows(result, SiteId(site), false)
            }
            Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                site,
            } => {
                let (args, guarded) = self.query_arguments(sources, graph, arguments, params)?;
                let result = self.call(*function, args, &guarded)?;
                self.applied_rows(result, *site, true)
            }
            Operator::IndexedSearch {
                sources,
                target,
                function,
                ..
            } => self.indexed_search(query, graph, params, sources, target, *function),
            Operator::RecomputedSearch {
                from,
                target,
                function,
                direction,
            } => self.recomputed_search(graph, params, from, target, *function, direction),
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

    fn project_row(
        &mut self,
        function: FunctionId,
        args: &[Datum],
        guarded: &[usize],
        filter: bool,
        row: &OutputRow,
    ) -> Result<Option<Datum>, Refusal> {
        self.charge(args.len() + 1)?;
        let mut bound = args.to_vec();
        bound.push(row.record.clone());
        let result = self.call(function, bound, guarded)?;
        let record = if filter {
            self.observe(&result.label)?;
            match *result.value {
                Value::Bool(false) => return Ok(None),
                Value::Bool(true) => row.record.clone(),
                _ => return Err(Refusal::InvalidInput),
            }
        } else {
            result
        };
        Ok(Some(record))
    }

    /// Preserves the two positional identity schemes for untraced apply output.
    fn applied_rows(
        &mut self,
        result: Datum,
        site: SiteId,
        distinct: bool,
    ) -> Result<Rows, Refusal> {
        self.observe(&result.label)?;
        let Value::Array(items) = &*result.value else {
            return Err(Refusal::InvalidInput);
        };
        self.charge(items.len())?;
        Ok(items
            .iter()
            .enumerate()
            .map(|(index, record)| {
                let key = commonfabric_core_ir::identity::IdentityKey::Integer(index as i64);
                let from = if distinct {
                    Derivation::Distinct(key)
                } else {
                    Derivation::SubKey {
                        input: Id::from_bytes([0; 32]),
                        key,
                    }
                };
                OutputRow {
                    id: mint(self.evaluator.identity, &Cause::Derived { site, from }),
                    record: record.clone(),
                    order: Rc::new(QueryOrder::Ordinal(index as u64)),
                }
            })
            .collect())
    }

    /// Records guarded argument positions after the leading source arrays.
    fn query_arguments(
        &mut self,
        sources: &[QueryEdge],
        graph: &[Rows],
        arguments: &[QueryArgument],
        params: &Params<'_>,
    ) -> Result<(Vec<Datum>, Vec<usize>), Refusal> {
        let mut args = self.query_arrays(sources, graph)?;
        let mut guarded = Vec::new();
        for argument in arguments {
            if matches!(argument, QueryArgument::GuardedParameter { .. }) {
                guarded.push(args.len());
            }
            args.push(self.argument(argument, params)?);
        }
        Ok((args, guarded))
    }

    /// Packs source rows in their current order and labels the array shape.
    fn query_arrays(
        &mut self,
        sources: &[QueryEdge],
        graph: &[Rows],
    ) -> Result<Vec<Datum>, Refusal> {
        self.charge(sources.len())?;
        sources
            .iter()
            .map(|source| {
                let rows = &graph[source.node.0 as usize];
                if rows.len() > MAX_ELEMENTS {
                    return Err(Refusal::Limit);
                }
                self.charge(rows.len())?;
                Ok(Datum::new(
                    Value::Array(rows.iter().map(|row| row.record.clone()).collect()),
                    self.observation.clone(),
                ))
            })
            .collect()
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

    fn scan(&mut self, relation: RelationId, references: bool) -> Result<Rows, Refusal> {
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
            .range(RowKey::start(relation)..)
            .take_while(|(key, _)| key.relation == relation)
        {
            if !self.evaluator.in_scope(key) {
                continue;
            }
            self.counts.rows_scanned += 1;
            self.charge(1)?;
            if skip {
                let before = self.observation.clone();
                match self.scan_row(key, row, references) {
                    Ok(item)
                        if cfc::readable(
                            &item.record,
                            self.evaluator.session.clearance(),
                            self.labels,
                        )
                        .map_err(|_| Refusal::Refused)? =>
                    {
                        self.push_row(&mut output, item)?;
                    }
                    Err(Refusal::Refused) if self.counts.unavailable.is_some() => {
                        if self
                            .counts
                            .unavailable
                            .as_ref()
                            .is_some_and(|r| r.reason == crate::availability::Reason::Refused)
                        {
                            self.counts.unavailable = None;
                            self.observation = before;
                            self.evaluator.audit.ok_or(Refusal::Refused)?(key)?;
                        } else {
                            return Err(Refusal::Refused);
                        }
                    }
                    Ok(_) | Err(Refusal::Refused) => {
                        self.observation = before;
                        self.evaluator.audit.ok_or(Refusal::Refused)?(key)?;
                    }
                    Err(error) => return Err(error),
                }
            } else {
                let next = self.scan_row(key, row, references)?;
                self.push_row(&mut output, next)?;
            }
        }
        sort_rows(&mut output, &mut self.fuel)?;
        Ok(output)
    }

    fn scan_row(
        &mut self,
        key: &RowKey,
        row: &crate::Row,
        references: bool,
    ) -> Result<OutputRow, Refusal> {
        if !references {
            return self.row(key, row);
        }
        self.observe(&row.existence)?;
        let order = self.evaluator.world.row_order.get(key);
        if let Some((_, label)) = order {
            self.observe(label)?
        }
        Ok(OutputRow {
            id: key.id,
            record: Datum::new(
                Value::Reference(Reference::Row(key.clone())),
                self.observation.clone(),
            ),
            order: Rc::new(QueryOrder::Scan {
                occurrence: order.map(|o| o.0),
                id: key.id,
            }),
        })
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
        let mut fields = PlanTable::new();
        for field in definition.fields.keys() {
            self.charge(1)?;
            let value = cfc::project_field(
                self.evaluator.world,
                (key.relation, *field),
                &definition.fields[field].ty,
                row.fields.get(field),
                self.labels,
            )?;
            let mut remaining = self.fuel.remaining();
            let reason = crate::availability::nested(&value, self.labels, &mut remaining, 0)?;
            self.charge((self.fuel.remaining() - remaining).saturating_sub(1) as usize)?;
            if let Some(reason) = reason {
                self.counts.unavailable = crate::availability::Unavailable::first(
                    self.counts.unavailable.take().into_iter().chain([reason]),
                );
            }
            fields.insert(field.0, value);
        }
        if self.counts.unavailable.is_some() {
            return Err(Refusal::Refused);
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
            record: Datum::new(Value::Record(fields), self.observation.clone()),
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

    fn argument(
        &mut self,
        argument: &QueryArgument,
        params: &Params<'_>,
    ) -> Result<Datum, Refusal> {
        match argument {
            QueryArgument::Parameter { id } => self.parameter(*id, params),
            QueryArgument::GuardedParameter { id, path, .. } => {
                self.guarded_parameter(*id, path, params)
            }
            QueryArgument::Constant { id } => {
                self.evaluator.constant_with_label(*id, &self.observation)
            }
            QueryArgument::Compute { function } => self.function(*function, Vec::new()),
            QueryArgument::ComputeWithParameter { id, function } => {
                let value = self.parameter(*id, params)?;
                self.function(*function, vec![value])
            }
            QueryArgument::Column { .. } => Err(Refusal::InvalidInput),
        }
    }

    fn parameter(&mut self, id: ParameterId, params: &Params<'_>) -> Result<Datum, Refusal> {
        let (declaration, value) = params.get(&id).ok_or(Refusal::InvalidInput)?;
        if self.evaluator.world.reasons.contains_key(&id)
            || !self.meets_integrity(self.parameter_integrity(declaration)?, value)?
        {
            return Err(Refusal::Refused);
        }
        Ok(value.clone())
    }

    fn parameter_integrity(&self, declaration: &Parameter) -> Result<Option<PolicyId>, Refusal> {
        let ParameterSource::Input { input } = declaration.source else {
            return Ok(None);
        };
        Ok(self
            .evaluator
            .plan()
            .inputs
            .get(&input)
            .ok_or(Refusal::InvalidInput)?
            .requires_integrity)
    }

    fn meets_integrity(
        &mut self,
        requirement: Option<PolicyId>,
        value: &Datum,
    ) -> Result<bool, Refusal> {
        let Some(requirement) = requirement else {
            return Ok(true);
        };
        let floor = self
            .evaluator
            .world
            .integrity
            .get(&requirement)
            .ok_or(Refusal::Refused)?;
        self.observe(&value.label)?;
        self.labels
            .can_access_id(floor, &value.label)
            .map_err(|_| Refusal::Refused)
    }

    fn guarded_integrity(
        &mut self,
        requirement: Option<PolicyId>,
        value: Datum,
    ) -> Result<Datum, Refusal> {
        if self.meets_integrity(requirement, &value)? {
            Ok(value)
        } else {
            Ok(Datum::new(
                Value::Reason(UnavailableReason::Refused),
                self.observation.clone(),
            ))
        }
    }

    /// Projects the verified path and passes its unavailable reason to the consumer.
    fn guarded_parameter(
        &mut self,
        id: ParameterId,
        path: &[FieldId],
        params: &Params<'_>,
    ) -> Result<Datum, Refusal> {
        let (declaration, value) = params.get(&id).ok_or(Refusal::InvalidInput)?;
        let mut ty = declaration.ty;
        let mut value = match self.evaluator.world.reasons.get(&id) {
            Some(reason) => reason.clone(),
            None => {
                self.guarded_integrity(self.parameter_integrity(declaration)?, value.clone())?
            }
        };
        for field in path {
            self.charge(1)?;
            self.observe(&value.label)?;
            if let Value::Some(child) = &*value.value {
                value = child.clone();
                self.observe(&value.label)?;
            }
            if matches!(*value.value, Value::Reason(_) | Value::Undefined) {
                break;
            }
            let fields = record(&value)?;
            let declared = match self.evaluator.plan().types.get(ty.0 as usize) {
                Some(TypeDef::Row { fields }) => fields.get(field),
                Some(TypeDef::Record { fields }) => fields.get(&field.0),
                _ => None,
            }
            .ok_or(Refusal::InvalidInput)?;
            ty = declared.ty;
            value = match fields.get(&field.0) {
                Some(value) => value.clone(),
                None if declared.optional => Datum::new(Value::Undefined, value.label),
                None => return Err(Refusal::InvalidInput),
            };
            if let Value::Some(child) = &*value.value {
                self.observe(&value.label)?;
                value = child.clone();
            }
            value = self.guarded_integrity(declared.requires_integrity, value)?;
        }
        value.label = self
            .labels
            .join_ids(&self.observation, &value.label)
            .map_err(|_| Refusal::Refused)?;
        Ok(value)
    }

    fn availability(
        &mut self,
        parameter: ParameterId,
        path: &mut Vec<FieldId>,
        ty: TypeId,
        value: &Datum,
    ) -> Result<(), Refusal> {
        let first = self.unavailable.len();
        match (&self.evaluator.plan().types[ty.0 as usize], &*value.value) {
            (
                TypeDef::Optional { value: inner } | TypeDef::Available { value: inner },
                Value::Some(child),
            ) => self.availability(parameter, path, *inner, child)?,
            (TypeDef::Record { fields }, Value::Record(values)) => {
                for (key, child) in values {
                    path.push(FieldId(*key));
                    self.availability(parameter, path, fields[key].ty, child)?;
                    path.pop();
                }
            }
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
        for entry in &mut self.unavailable[first..] {
            entry.reason.label = self
                .labels
                .join_ids(&value.label, &entry.reason.label)
                .map_err(|_| Refusal::Refused)?;
        }
        Ok(())
    }

    fn function(&mut self, id: FunctionId, args: Vec<Datum>) -> Result<Datum, Refusal> {
        self.call(id, args, &[])
    }

    fn call(
        &mut self,
        id: FunctionId,
        args: Vec<Datum>,
        guarded: &[usize],
    ) -> Result<Datum, Refusal> {
        self.call_observed(id, args, guarded)
            .map(|(value, _)| value)
    }

    fn call_observed(
        &mut self,
        id: FunctionId,
        args: Vec<Datum>,
        guarded: &[usize],
    ) -> Result<(Datum, Option<FunctionId>), Refusal> {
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
        let (run, shared) = evaluator.as_ref().unwrap_or(self.evaluator).function_in(
            id,
            args,
            guarded,
            ExecutionOrigin::Query {
                branch: self.observation.clone(),
                legacy_reasons: !self.unavailable.is_empty(),
            },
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
        Ok((value, shared))
    }

    fn predicate(&mut self, function: FunctionId, row: &OutputRow) -> Result<bool, Refusal> {
        let (value, shared) = self.call_observed(function, vec![row.record.clone()], &[])?;
        if let Some(source) = shared {
            self.evaluator.record_reuse(source);
        } else {
            self.observe(&value.label)?;
        }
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
        params: &Params<'_>,
        sort: Option<(FieldId, Direction)>,
    ) -> Result<Rows, Refusal> {
        let (offset, count) = if spec.anchor == WindowAnchor::Slice {
            let length = rows.len();
            let offset = match &spec.offset {
                Some(start) => self.slice_bound(start, params, length, 0)?,
                None => 0,
            };
            let end = self.slice_bound(&spec.count, params, length, length)?;
            (offset, end.saturating_sub(offset))
        } else {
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
            (offset, count)
        };
        let limit = offset.saturating_add(count).min(rows.len());
        if let Some((field, direction)) = sort {
            // Extract each key once, including keys outside the returned prefix:
            // every candidate can affect order and therefore the result label.
            self.charge(rows.len())?;
            let ranked = commonfabric_core_oplib::collections::sorted_prefix(
                self,
                rows.len(),
                limit,
                |this, i| {
                    // A singleton never invokes the authored comparator.
                    if rows.len() == 1 {
                        return Ok((Some(0.0), i));
                    }
                    let row = &rows[i];
                    this.observe(&row.record.label)?;
                    let number = numeric_key(row, field, |key| this.value(key))?;
                    Ok((number, i))
                },
                |this, (a, _), (b, _)| {
                    this.charge(1)?;
                    Ok(numeric_order(*a, *b, &direction))
                },
            )?;
            return ranked
                .into_iter()
                .enumerate()
                .skip(offset)
                .map(|(position, (_, i))| {
                    let row = &rows[i];
                    let input = Rc::new(QueryOrder::Ordinal(position as u64));
                    let order =
                        self.window_order(spec, row.id, input, |field| row.field(field).cloned())?;
                    Ok(OutputRow {
                        order,
                        ..row.clone()
                    })
                })
                .collect();
        }
        let prefix = if matches!(spec.anchor, WindowAnchor::Start | WindowAnchor::Slice) {
            limit
        } else {
            rows.len()
        };
        self.charge(rows.len())?;
        let mut sorted = commonfabric_core_oplib::collections::sorted_prefix(
            self,
            rows.len(),
            prefix,
            |this, i| {
                let row = &rows[i];
                Ok(OutputRow {
                    order: this.window_order(spec, row.id, row.order.clone(), |field| {
                        row.field(field).cloned()
                    })?,
                    ..row.clone()
                })
            },
            |this, a, b| order::compare(&a.order, &b.order, &mut this.fuel),
        )?;
        let start = match &spec.anchor {
            WindowAnchor::Start | WindowAnchor::Slice => 0,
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

    /// Normalizes an authored slice endpoint against the current input length.
    fn slice_bound(
        &mut self,
        argument: &QueryArgument,
        params: &Params<'_>,
        length: usize,
        missing: usize,
    ) -> Result<usize, Refusal> {
        let bound = self.argument(argument, params)?;
        self.observe(&bound.label)?;
        let value = match &*bound.value {
            Value::Undefined => return Ok(missing),
            Value::Some(value) => {
                self.observe(&value.label)?;
                &value.value
            }
            value => value,
        };
        let index = crate::runtime::numeric::index(value).map_err(|_| Refusal::InvalidInput)?;
        Ok(relative_index(index, length))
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
        let index = JoinIndex::build(left, right, on);
        for (i, l) in left.iter().enumerate() {
            let mut matched = false;
            let mut emit = |read: &mut Self, r: &OutputRow| {
                matched = true;
                read.charge(1)?;
                let next = read.join_row(l, Some(r), right_type, kind, site)?;
                read.push_row(&mut output, next)
            };
            if let Some((matches, cost)) = index
                .as_ref()
                .and_then(|index| index.probe(i, self.fuel.remaining()))
            {
                let before = self.fuel.remaining();
                self.fuel.charge(cost).map_err(|_| Refusal::Limit)?;
                for &j in matches {
                    if let Err(error) = emit(self, &right[j]) {
                        // A fan-out can hit the intermediate byte bound partway
                        // through a bucket. Charge only through the failing pair.
                        self.fuel = Fuel::new(before);
                        for r in &right[..=j] {
                            if join_equal(l, r, on, &mut self.fuel)? {
                                self.charge(1)?;
                            }
                        }
                        return Err(error);
                    }
                }
            } else {
                // Replay a partial final probe or ill-typed host input in pair
                // order so short-circuiting and the first refusal stay exact.
                for r in right {
                    if join_equal(l, r, on, &mut self.fuel)? {
                        emit(self, r)?;
                    }
                }
            }
            if !matched && matches!(kind, JoinKind::Left { .. }) {
                let next = self.join_row(l, None, right_type, kind, site)?;
                self.push_row(&mut output, next)?;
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
            fields.extend(right.fields()?.iter().map(|(&id, v)| (id, v.clone())));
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

/// Runs the reference comparison, including its short-circuit fuel charges.
fn join_equal(
    l: &OutputRow,
    r: &OutputRow,
    on: &[JoinKey],
    fuel: &mut Fuel,
) -> Result<bool, Refusal> {
    fuel.charge(1).map_err(|_| Refusal::Limit)?;
    for key in on {
        if order::values(&l.field(key.left)?.value, &r.field(key.right)?.value, fuel)?
            != Ordering::Equal
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Borrowed equality keys for the scalar types admitted by the verifier.
#[derive(Hash, Eq, PartialEq)]
enum Atom<'a> {
    Absent,
    Integer(i64),
    Number(u64),
    Bytes(&'a [u8]),
    Row(u32, Id),
}

/// Returns the key and the operand's variable comparison cost. The verifier
/// fixes one type per key. Validate host values against the first present one.
fn atom<'a>(value: &'a Value, sample: &mut Option<&'a Value>) -> Option<(Atom<'a>, u64)> {
    if matches!(value, Value::Undefined) {
        return Some((Atom::Absent, 0));
    }
    let mut fuel = Fuel::new(u64::MAX);
    order::values(sample.get_or_insert(value), value, &mut fuel).ok()?;
    let key = match value {
        Value::Bool(v) => Atom::Integer(i64::from(*v)),
        Value::Int(v) | Value::Time(v) | Value::Date(v) => Atom::Integer(*v),
        Value::Decimal { coefficient, .. } => Atom::Integer(*coefficient),
        Value::Enum(v) => Atom::Integer(i64::from(*v)),
        Value::Number(v) => Atom::Number(if f64::from_bits(v.bits()) == 0.0 {
            0
        } else {
            v.bits()
        }),
        Value::Reference(Reference::Row(row)) => Atom::Row(row.relation.0, row.id),
        Value::Text(v) | Value::Principal(v) => {
            let bytes = v.index_key();
            return Some((Atom::Bytes(bytes), bytes.len().max(1) as u64));
        }
        Value::Bytes(v) | Value::Opaque(v) => return Some((Atom::Bytes(&v.0), v.0.len() as u64)),
        _ => return None,
    };
    Some((key, 0))
}

/// Pair comparisons reaching one key after all earlier keys matched.
#[derive(Clone, Default)]
struct Prefix {
    rows: u64,
    present: u64,
    bytes: u64,
}

/// Right input positions in encounter order, with one bucket and fuel cost
/// per left row. Bucket zero denotes an absent prefix.
struct JoinIndex {
    matches: Vec<Vec<usize>>,
    probes: Vec<(usize, u64)>,
}

impl JoinIndex {
    /// Returns a whole probe only when both comparisons and emissions fit.
    /// A partial probe must charge them in their original interleaved order.
    fn probe(&self, i: usize, remaining: u64) -> Option<(&[usize], u64)> {
        let (group, cost) = self.probes[i];
        let matches = &self.matches[group];
        (cost.checked_add(matches.len() as u64)? <= remaining).then_some((matches, cost))
    }

    /// Refines equal prefixes one column at a time. Only positions survive
    /// refinement, so temporary storage is linear even for composite keys.
    fn build(left: &[OutputRow], right: &[OutputRow], on: &[JoinKey]) -> Option<Self> {
        let mut probes = vec![(1, right.len() as u64); left.len()];
        let mut groups = vec![1; right.len()];
        let mut size = 2;
        for key in on {
            let mut costs = vec![Prefix::default(); size];
            let mut buckets = HashMap::with_capacity(right.len());
            let mut sample = None;
            for (row, group) in right.iter().zip(&mut groups) {
                let (part, bytes) = atom(&row.field(key.right).ok()?.value, &mut sample)?;
                let cost = &mut costs[*group];
                cost.rows += 1;
                cost.present += u64::from(part != Atom::Absent);
                cost.bytes += bytes;
                let next = buckets.len() + 1;
                *group = *buckets.entry((*group, part)).or_insert(next);
            }
            for (row, (group, cost)) in left.iter().zip(&mut probes) {
                if *group == 0 {
                    continue;
                }
                let (part, bytes) = atom(&row.field(key.left).ok()?.value, &mut sample)?;
                let prefix = &costs[*group];
                *cost += prefix.rows;
                if part != Atom::Absent {
                    *cost += prefix.present * bytes + prefix.bytes;
                }
                *group = buckets.get(&(*group, part)).copied().unwrap_or(0);
            }
            size = buckets.len() + 1;
        }
        let mut matches = vec![Vec::new(); size];
        for (i, group) in groups.into_iter().enumerate() {
            matches[group].push(i);
        }
        Some(Self { matches, probes })
    }
}

/// Sorts scan positions using the reference merge order and comparison budget.
fn sorted_positions<T>(
    rows: &[T],
    fuel: &mut Fuel,
    key: fn(&T) -> &QueryOrder,
) -> Result<Vec<usize>, Refusal> {
    fn merge<T>(
        rows: &[T],
        key: fn(&T) -> &QueryOrder,
        indices: &mut [usize],
        scratch: &mut [usize],
        fuel: &mut Fuel,
    ) -> Result<(), Refusal> {
        if indices.len() < 2 {
            return Ok(());
        }
        let (left, right) = indices.split_at_mut(indices.len() / 2);
        merge(rows, key, left, scratch, fuel)?;
        merge(rows, key, right, scratch, fuel)?;
        let (mut l, mut r) = (0, 0);
        for slot in &mut scratch[..left.len() + right.len()] {
            if r == right.len()
                || (l < left.len()
                    && order::compare(key(&rows[left[l]]), key(&rows[right[r]]), fuel)?
                        != Ordering::Greater)
            {
                *slot = left[l];
                l += 1;
            } else {
                *slot = right[r];
                r += 1;
            }
        }
        indices.copy_from_slice(&scratch[..indices.len()]);
        Ok(())
    }
    let mut indices = (0..rows.len()).collect::<Vec<_>>();
    merge(rows, key, &mut indices, &mut vec![0; rows.len()], fuel)?;
    Ok(indices)
}

/// Permutes records once so labels stay shared throughout the merge.
fn sort_rows(rows: &mut [OutputRow], fuel: &mut Fuel) -> Result<(), Refusal> {
    let indices = sorted_positions(rows, fuel, |row| &row.order)?;
    let mut destinations = vec![0; rows.len()];
    for (to, from) in indices.into_iter().enumerate() {
        destinations[from] = to;
    }
    for i in 0..rows.len() {
        while destinations[i] != i {
            let to = destinations[i];
            rows.swap(i, to);
            destinations.swap(i, to);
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

pub(super) fn size(value: &Datum) -> Result<usize, Refusal> {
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

fn columns(plan: &ExecutablePlan, ty: TypeId) -> Result<PlanTable<u32, TypeId>, Refusal> {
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
        Operator::Project { from, sources, .. } => std::iter::once(from).chain(sources).collect(),
        Operator::Sort { from, .. }
        | Operator::Lookup { from, .. }
        | Operator::Filter { from, .. }
        | Operator::Map { from, .. }
        | Operator::Group { from, .. }
        | Operator::Window { from, .. }
        | Operator::Distinct { from, .. }
        | Operator::PerRow { from, .. }
        | Operator::PerRowRef { from, .. }
        | Operator::Members { from, .. }
        | Operator::TextSearch { from, .. }
        | Operator::Nearest { from, .. }
        | Operator::RecomputedSearch { from, .. } => vec![from],
        Operator::Join { left, right, .. } => vec![left, right],
        Operator::Union { sources }
        | Operator::Apply { sources, .. }
        | Operator::ApplyWithArguments { sources, .. } => sources.iter().collect(),
        Operator::IndexedSearch { sources, .. } => {
            sources.iter().map(|source| &source.from).collect()
        }
        _ => Vec::new(),
    }
}

impl Evaluator<'_> {
    #[allow(clippy::too_many_arguments)]
    pub fn template_window(
        &self,
        query: QueryId,
        window: &Window,
        caller: &[Datum],
        output: &QueryOutput,
        labels: &mut LabelDictionary,
        fuel: u64,
        counters: &mut EvalCounters,
    ) -> Result<QueryOutput, Refusal> {
        if let Some(delivered) = self.delivered
            && !delivered.is_empty()
            && let Some(rows) =
                delivered.get(&(query, crate::client::views::window_id(self.plan(), window)?))
        {
            return Ok(rows.clone());
        }
        let mut args = caller.iter();
        let mut params = Vec::new();
        for parameter in &self.plan().queries[&query].parameters {
            let value = match parameter.source {
                ParameterSource::Caller => args.next().cloned(),
                ParameterSource::Input { input } if self.world.inputs.contains_key(&input) => {
                    Some(self.input(input, labels)?)
                }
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
            params.push((parameter.id, (parameter, value)));
        }
        let params: Params = params.into_iter().collect();
        let mut read = Read {
            evaluator: self,
            observation: output.existence.clone(),
            labels,
            counts: counters,
            fuel: Fuel::new(fuel),
            queries: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            grouped_counts: None,
            row_bytes: 0,
            unavailable: Vec::new(),
        };
        let rows = read.window(&output.rows, window, &params, None)?;
        Ok(QueryOutput {
            rows,
            existence: read.observation,
            cursors: PlanTable::new(),
        })
    }
}

fn numeric_key(
    row: &OutputRow,
    field: FieldId,
    observe: impl FnOnce(&Datum) -> Result<(), Refusal>,
) -> Result<Option<f64>, Refusal> {
    if matches!(*row.record.value, Value::Undefined) {
        return Ok(None);
    }
    let value = row.field(field)?;
    observe(value)?;
    if matches!(*value.value, Value::Undefined) {
        return Ok(None);
    }
    crate::runtime::numeric::as_number(&value.value)
        .map(Some)
        .map_err(|_| Refusal::InvalidInput)
}

fn numeric_order(a: Option<f64>, b: Option<f64>, direction: &Direction) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            let order = a.partial_cmp(&b).unwrap_or(Ordering::Equal);
            if *direction == Direction::Descending {
                order.reverse()
            } else {
                order
            }
        }
        _ => a.is_none().cmp(&b.is_none()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_buckets_match_pair_order_and_short_circuit_fuel() {
        use commonfabric_core_oplib::text::Text;
        let label = LabelDictionary::new().public();
        let row = |n: u8, text: Option<&str>, number: f64| {
            let id = Id::from_bytes([n; 32]);
            let a = text.map_or(Value::Undefined, |s| {
                Value::Text(Text::from_utf16(&s.encode_utf16().collect::<Vec<_>>()))
            });
            let b = Value::Number(Number::new(number));
            OutputRow {
                id,
                order: Rc::new(QueryOrder::Identity(id)),
                record: Datum::new(
                    Value::Record(
                        [
                            (0, Datum::new(a, label.clone())),
                            (1, Datum::new(b, label.clone())),
                        ]
                        .into(),
                    ),
                    label.clone(),
                ),
            }
        };
        let rows = [
            row(8, Some("one"), 0.0),
            row(4, None, f64::NAN),
            row(1, Some("one"), -0.0),
            row(2, Some(""), 0.0),
            row(9, Some("one"), 3.0),
            row(5, None, f64::NAN),
        ];
        let keys = [0, 1].map(|field| JoinKey {
            left: FieldId(field),
            right: FieldId(field),
        });
        let index = JoinIndex::build(&rows, &rows, &keys).unwrap();
        for (i, l) in rows.iter().enumerate() {
            let (group, cost) = index.probes[i];
            let mut fuel = Fuel::new(1000);
            let pairs = rows
                .iter()
                .enumerate()
                .filter_map(|(i, r)| join_equal(l, r, &keys, &mut fuel).unwrap().then_some(i))
                .collect::<Vec<_>>();
            assert_eq!(index.matches[group], pairs);
            assert_eq!(cost, 1000 - fuel.remaining());
            let total = cost + pairs.len() as u64;
            assert_eq!(index.probe(i, total), Some((pairs.as_slice(), cost)));
            assert!(index.probe(i, total - 1).is_none());
        }
    }

    #[test]
    fn unmatched_point_reads_sort_last_in_both_directions() {
        let id = format!("cfrow1:{:064x}", 1).parse().unwrap();
        let row = OutputRow {
            id,
            order: Rc::new(QueryOrder::Identity(id)),
            record: Datum::new(Value::Undefined, LabelDictionary::new().public()),
        };
        let missing = numeric_key(&row, FieldId(1), |_| panic!()).unwrap();
        for direction in [Direction::Ascending, Direction::Descending] {
            assert_eq!(
                numeric_order(missing, Some(1.), &direction),
                Ordering::Greater
            );
            assert_eq!(numeric_order(Some(1.), missing, &direction), Ordering::Less);
            assert_eq!(numeric_order(missing, missing, &direction), Ordering::Equal);
        }
    }
}
