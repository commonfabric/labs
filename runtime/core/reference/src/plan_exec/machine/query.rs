//! Recomputes local query graphs from labeled rows at the event snapshot.

mod aggregate;
mod keys;

use std::{cmp::Ordering, collections::BTreeMap, rc::Rc};

use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, mint},
    plan::*,
};

use commonfabric_core_oplib::text::relative_index;

use super::{Datum, MAX_ELEMENTS, Machine, RunFault, Slot, Step, TimedLabel, Value};
use crate::plan_exec::{
    QueryCursor, QueryOrder, Row, RowKey, numeric, value::btree_allocation_bytes,
};

/// The authenticated value and declaration of one argument at the query boundary.
struct BoundParameter<'a> {
    declaration: &'a Parameter,
    value: Datum,
}

/// A query element keeps its identity separate from its record and field labels.
#[derive(Clone)]
struct QueryRow {
    id: Id,
    record: Datum,
    order: Rc<QueryOrder>,
}

impl QueryRow {
    fn fields(&self) -> Step<&BTreeMap<u32, Datum>> {
        match &*self.record.value {
            Value::Record(fields) => Ok(fields),
            _ => Err(RunFault::InvalidValue.into()),
        }
    }

    fn field(&self, field: FieldId) -> Step<Datum> {
        self.fields()?
            .get(&field.0)
            .cloned()
            .ok_or(RunFault::InvalidPlan.into())
    }
}

/// Whether an operator works on one row at a time (LABEL-118). The first match
/// of a projection depends on every row before it.
fn by_row(operator: &Operator) -> bool {
    matches!(
        operator,
        Operator::Scan { .. }
            | Operator::Project { first: false, .. }
            | Operator::Lookup { .. }
            | Operator::Filter { .. }
            | Operator::Map { .. }
    )
}

impl<'p> Machine<'p, '_, '_> {
    /// Evaluates a query for a function. Reading the list there reads all of
    /// it, so each row has the label of the whole result.
    pub(super) fn query(
        &mut self,
        id: QueryId,
        arguments: Vec<Datum>,
        cardinality: &Cardinality,
        calls: usize,
    ) -> Step<Datum> {
        let (mut rows, label) = self.query_rows(id, arguments, calls)?;
        for row in &mut rows {
            row.label = self.labels.observe(&row.label, &label)?;
        }
        let value = match cardinality {
            Cardinality::Many => return self.query_array(rows, label),
            Cardinality::OptionalRow => match rows.len() {
                0 => Value::Undefined,
                1 => Value::Some(rows.pop().expect("one row")),
                _ => return Err(RunFault::InvalidValue.into()),
            },
        };
        Ok(Datum::new(value, label))
    }

    /// Charges the array of a query's rows and gives it the label of the result.
    pub(super) fn query_array(&mut self, rows: Vec<Datum>, label: TimedLabel) -> Step<Datum> {
        self.reserve_query_values(rows.len(), 32)?;
        Ok(Datum::new(Value::Array(rows), label))
    }

    /// Evaluates the output's dependencies in graph order and observes its
    /// final shape. Returns the rows, each with its own label, and the label
    /// of the result as a whole (LABEL-118).
    pub(super) fn query_rows(
        &mut self,
        id: QueryId,
        arguments: Vec<Datum>,
        calls: usize,
    ) -> Step<(Vec<Datum>, TimedLabel)> {
        self.branch_on()?;
        let query = self.plan.queries.get(&id).ok_or(RunFault::InvalidPlan)?;
        // Skip reads require an audited host transaction.
        if query.row_set_mode == RowSetMode::Skip {
            return Err(RunFault::PolicyUnavailable.into());
        }
        let mut arguments = arguments.into_iter();
        let mut parameters = BTreeMap::new();
        for parameter in &query.parameters {
            self.charge(1)?;
            let value = match parameter.source {
                ParameterSource::Caller => arguments.next().ok_or(RunFault::InvalidPlan)?,
                _ => self
                    .environment
                    .world
                    .query_parameters
                    .get(&(id, parameter.id))
                    .cloned()
                    .ok_or(RunFault::PolicyUnavailable)?,
            };
            parameters.insert(
                parameter.id,
                BoundParameter {
                    declaration: parameter,
                    value,
                },
            );
        }
        if arguments.next().is_some() {
            return Err(RunFault::InvalidPlan.into());
        }

        let end = query.output.node.0 as usize;
        let output = query.nodes.get(end).ok_or(RunFault::InvalidPlan)?;
        self.charge((end + 1) as u64)?;
        self.allocate((end + 1).saturating_mul(32))?;
        let mut needed = vec![false; end + 1];
        let mut uses = vec![0usize; end + 1];
        let mut windowed = vec![true; end + 1];
        windowed[end] = false;
        needed[end] = true;
        for (index, node) in query.nodes.iter().take(end + 1).enumerate().rev() {
            if needed[index] {
                for edge in inputs(&node.operator) {
                    let source = edge.node.0 as usize;
                    if source >= index {
                        return Err(RunFault::InvalidPlan.into());
                    }
                    needed[source] = true;
                    uses[source] += 1;
                    windowed[source] &= windowed[index]
                        || matches!(node.operator, Operator::Window { .. })
                        || self.counts(&node.operator);
                }
            }
        }
        let mut nodes: Vec<Vec<QueryRow>> = Vec::with_capacity(end + 1);
        // Only a single consumer can take ownership of a sort's order.
        let mut fused = vec![None; end + 1];
        for (i, node) in query.nodes.iter().take(end + 1).enumerate() {
            if let Operator::Window { from, spec } = &node.operator {
                let source = from.node.0 as usize;
                if needed[i]
                    && *uses.get(source).ok_or(RunFault::InvalidPlan)? == 1
                    && let Operator::Sort { from, compare } = &query
                        .nodes
                        .get(source)
                        .ok_or(RunFault::InvalidPlan)?
                        .operator
                    && let Some(key) =
                        commonfabric_core_verify::numeric_window_sort(self.plan, *compare, spec)
                {
                    needed[source] = false;
                    fused[i] = Some((from.node.0 as usize, key));
                }
            }
        }
        // The branch holds what every later row of the node depends on.
        let before = self.operation_label()?;
        let mut whole = before.clone();
        let mut seen = before.clone();
        let mut depends = Vec::with_capacity(end + 1);
        let run = || -> Step<()> {
            for (i, (node, needed)) in query.nodes.iter().zip(needed).enumerate() {
                let mut shared = before.clone();
                whole = before.clone();
                for edge in feeds(&node.operator) {
                    let [all, each] = depends
                        .get(edge.node.0 as usize)
                        .ok_or(RunFault::InvalidPlan)?;
                    whole = self.labels.join_ids(&whole, all)?;
                    shared = self.labels.join_ids(&shared, each)?;
                }
                self.branch = Some(shared);
                self.operands = None;
                let by_row = fused[i].is_none() && (!needed || by_row(&node.operator));
                if !by_row {
                    self.share(&mut whole)?;
                }
                let rows = if let Some((source, key)) = fused[i].take() {
                    let Operator::Window { spec, .. } = &node.operator else {
                        unreachable!()
                    };
                    self.charge(2)?;
                    self.window(
                        nodes.get(source).ok_or(RunFault::InvalidPlan)?,
                        spec,
                        &parameters,
                        calls,
                        Some(key),
                    )?
                } else if needed {
                    self.charge(1)?;
                    let lists = (&nodes[..], &depends[..], &before);
                    self.query_node(node, &query.nodes, lists, &parameters, calls, &mut whole)?
                } else {
                    Vec::new()
                };
                if by_row {
                    self.observe_whole(&mut whole)?;
                } else {
                    self.share(&mut whole)?;
                }
                if !windowed[i] && rows.len() > MAX_ELEMENTS {
                    return Err(RunFault::ResourceLimit.into());
                }
                nodes.push(rows);
                seen = self.labels.join_ids(&seen, &whole)?;
                depends.push([whole.clone(), self.operation_label()?]);
            }
            Ok(())
        };
        let result = run();
        if result.is_err() {
            // A fault ends the query, so it depends on everything read so far.
            seen = self.labels.join_ids(&seen, &whole)?;
            self.share(&mut seen)?;
        }
        result?;

        let mut rows = nodes.pop().ok_or(RunFault::InvalidPlan)?;
        let shared = self.operation_label()?;
        self.share(&mut seen)?;
        self.use_read_label(&seen)?;
        for row in &mut rows {
            row.record.label = self.labels.observe(&row.record.label, &shared)?;
            if let Operator::Window { spec, .. } = &output.operator {
                row.record.query_cursor = Some(self.capture_window_cursor(row, spec)?);
            }
        }
        Ok((rows.into_iter().map(|row| row.record).collect(), seen))
    }

    /// Adds everything observed so far to the label of the whole result.
    fn observe_whole(&mut self, whole: &mut TimedLabel) -> Step<()> {
        let observed = self.operation_label()?;
        *whole = self.labels.join_ids(whole, &observed)?;
        Ok(())
    }

    /// Makes every later row depend on everything observed so far.
    fn share(&mut self, whole: &mut TimedLabel) -> Step<()> {
        self.observe_whole(whole)?;
        self.branch = Some(whole.clone());
        Ok(())
    }

    /// Runs `read` for one row. What it observes is in the label of the whole
    /// result, and no other row depends on it.
    fn for_row<T>(
        &mut self,
        whole: &mut TimedLabel,
        read: impl FnOnce(&mut Self) -> Step<T>,
    ) -> Step<T> {
        let shared = (self.branch.clone(), self.operands.clone());
        let result = read(self)?;
        self.observe_whole(whole)?;
        (self.branch, self.operands) = shared;
        Ok(result)
    }

    /// Makes the current row depend on what `row` is in its list for.
    fn depend(&mut self, row: &QueryRow) -> Step<()> {
        self.operand(&row.record.label)?;
        self.branch_on()
    }

    fn capture_window_cursor(&mut self, row: &QueryRow, spec: &Window) -> Step<Rc<QueryCursor>> {
        let QueryOrder::Tuple { keys, .. } = &*row.order else {
            return Err(RunFault::InvalidPlan.into());
        };
        // The total order ends with the input's position and the row identifier.
        let [keys @ .., input_order, _] = keys.as_slice() else {
            return Err(RunFault::InvalidPlan.into());
        };
        let fields =
            spec.order
                .iter()
                .zip(keys)
                .filter_map(|(key, part)| match (&key.column, &**part) {
                    (OrderColumn::Field { field }, QueryOrder::Field { value, .. }) => {
                        Some((*field, value))
                    }
                    _ => None,
                });
        const CURSOR_ACCOUNTED_BYTES: usize = 128;
        const _: () = assert!(
            CURSOR_ACCOUNTED_BYTES
                >= core::mem::size_of::<QueryCursor>() + 2 * core::mem::size_of::<usize>()
        );
        let field_count = fields.clone().count();
        self.charge(field_count as u64)?;
        self.allocate(CURSOR_ACCOUNTED_BYTES.saturating_add(btree_allocation_bytes(field_count)))?;
        Ok(Rc::new(QueryCursor {
            fields: fields
                .map(|(field, value)| (field, value.clone()))
                .collect(),
            input_order: Rc::clone(input_order),
            id: row.id,
        }))
    }

    fn query_node(
        &mut self,
        node: &QueryNode,
        definitions: &[QueryNode],
        (nodes, depends, before): (&[Vec<QueryRow>], &[[TimedLabel; 2]], &TimedLabel),
        parameters: &BTreeMap<ParameterId, BoundParameter<'_>>,
        calls: usize,
        whole: &mut TimedLabel,
    ) -> Step<Vec<QueryRow>> {
        let rows = |edge: &QueryEdge| -> Step<&[QueryRow]> {
            nodes
                .get(edge.node.0 as usize)
                .map(Vec::as_slice)
                .ok_or(RunFault::InvalidPlan.into())
        };
        match &node.operator {
            Operator::Present { .. } => Ok(Vec::new()),
            Operator::Scan { relation } => self.scan(
                *relation,
                matches!(
                    self.plan
                        .types
                        .get(node.row_type.0 as usize)
                        .ok_or(RunFault::InvalidPlan)?,
                    TypeDef::Reference {
                        kind: RefKind::RowRef { .. }
                    }
                ),
                Some(whole),
            ),
            Operator::FirstRows {
                from,
                key,
                compare,
                site,
            } => {
                let Some(compare) = compare else {
                    return self.distinct(rows(from)?, *key, (*site, node.row_type), calls);
                };
                let mut groups = BTreeMap::<Id, usize>::new();
                let mut output = Vec::<QueryRow>::new();
                for row in rows(from)? {
                    let group = self.query_function(*key, vec![row.record.clone()], calls)?;
                    let id = self.query_key_id(*site, &group, keys::DeriveKey::Distinct)?;
                    if let Some(&i) = groups.get(&id) {
                        let result = self.query_function(
                            *compare,
                            vec![row.record.clone(), output[i].record.clone()],
                            calls,
                        )?;
                        self.use_read_label(&result.label)?;
                        if numeric::as_number(&result.value)? < 0. {
                            output[i].record = row.record.clone();
                        }
                    } else {
                        let i = output.len();
                        let rank = self.query_function(
                            *compare,
                            vec![row.record.clone(), row.record.clone()],
                            calls,
                        )?;
                        self.use_read_label(&rank.label)?;
                        groups.insert(id, i);
                        let order = self.query_order(QueryOrder::Ordinal(i as u64))?;
                        self.push_query_row(
                            &mut output,
                            QueryRow {
                                id,
                                record: row.record.clone(),
                                order,
                            },
                        )?;
                    }
                }
                Ok(output)
            }
            Operator::Sort { from, compare } => {
                let input = rows(from)?;
                self.reserve_query_values(input.len(), 256)?;
                let mut ordered =
                    self.sort(input, *compare, &[], calls, |row| row.record.clone())?;
                for (index, row) in ordered.iter_mut().enumerate() {
                    row.order = self.query_order(QueryOrder::Ordinal(index as u64))?;
                }
                Ok(ordered)
            }
            Operator::Project {
                from,
                sources,
                arguments,
                function,
                filter,
                first,
            } => {
                let mut args = self.query_arrays(sources, nodes, depends, false)?;
                let (fixed, shared) = QueryArgument::split_shared(arguments);
                for argument in fixed {
                    args.push(self.query_argument(argument, parameters, calls)?);
                }
                let mut output = Vec::new();
                let mut calculated = self.labels.public();
                for row in rows(from)? {
                    let mut project = |machine: &mut Self| {
                        machine.charge((args.len() + shared.len()) as u64 + 1)?;
                        let mut bound = args.clone();
                        // Recalculate the shared values for each row, so that
                        // comparison tests check the evaluator that reuses them.
                        if let Some(QueryArgument::Shared { function, .. }) = shared.first() {
                            machine.hands_over = true;
                            let current = (machine.branch.clone(), machine.operands.clone());
                            (machine.branch, machine.operands) = (Some(before.clone()), None);
                            let values = machine.query_function(*function, args.clone(), calls)?;
                            // Each value has the label of what it was computed
                            // from, and not of the row, whose own label says that
                            // it is there. Only the whole result depends on this.
                            machine.observe_whole(&mut calculated)?;
                            (machine.branch, machine.operands) = current;
                            let Value::Record(fields) = &*values.value else {
                                return Err(RunFault::InvalidPlan.into());
                            };
                            for argument in shared {
                                let QueryArgument::Shared { field, .. } = argument else {
                                    return Err(RunFault::InvalidPlan.into());
                                };
                                let value = fields.get(field).ok_or(RunFault::InvalidPlan)?;
                                bound.push(value.clone());
                            }
                        }
                        machine.depend(row)?;
                        bound.push(row.record.clone());
                        let result = machine.query_function(*function, bound, calls)?;
                        let record = if *filter {
                            machine.use_read_label(&result.label)?;
                            match *result.value {
                                Value::Bool(false) => return Ok(None),
                                Value::Bool(true) => row.record.clone(),
                                _ => return Err(RunFault::InvalidValue.into()),
                            }
                        } else {
                            result
                        };
                        machine.with_branch(record).map(Some)
                    };
                    let record = if *first {
                        project(self)?
                    } else {
                        self.for_row(whole, &mut project)?
                    };
                    *whole = self.labels.join_ids(whole, &calculated)?;
                    let Some(record) = record else {
                        continue;
                    };
                    self.push_query_row(
                        &mut output,
                        QueryRow {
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
            Operator::Input { input, arguments } if arguments.is_empty() => {
                let binding = self.plan.inputs.get(input).ok_or(RunFault::InvalidPlan)?;
                if !self.plan.is_list(binding.ty) {
                    return Err(RunFault::PolicyUnavailable.into());
                }
                let value = self
                    .environment
                    .world
                    .inputs
                    .get(input)
                    .ok_or(RunFault::PolicyUnavailable)?;
                self.use_read_label(&value.label)?;
                self.check_integrity(binding.requires_integrity, &value.label)?;
                let value = match &*value.value {
                    Value::Undefined => return Ok(vec![]),
                    Value::Some(value) => value,
                    _ => value,
                };
                let mut site = [0; 32];
                site[..4].copy_from_slice(&input.0.to_le_bytes());
                self.array_query_rows(value, SiteId(site))
            }
            Operator::PointRead {
                relation,
                reference,
            } => {
                let reference = self.query_argument(reference, parameters, calls)?;
                self.use_read_label(&reference.label)?;
                if Self::row_key(&reference)?.relation != *relation {
                    return Err(RunFault::InvalidValue.into());
                }
                Ok(self.lookup_row(&reference)?.into_iter().collect())
            }
            Operator::Lookup { from, field } => {
                let mut output = Vec::new();
                for row in rows(from)? {
                    let target = self.for_row(whole, |machine| {
                        machine.depend(row)?;
                        machine.charge(1)?;
                        let link = row.field(*field)?;
                        machine.use_read_label(&link.label)?;
                        if *link.value == Value::Undefined {
                            return Ok(None);
                        }
                        let target = machine.lookup_row(&link)?;
                        target
                            .map(|target| machine.with_branch(target.record))
                            .transpose()
                    })?;
                    if let Some(record) = target {
                        self.push_query_row(
                            &mut output,
                            QueryRow {
                                record,
                                ..row.clone()
                            },
                        )?;
                    }
                }
                Ok(output)
            }
            Operator::Filter { from, predicate } => {
                let mut output = Vec::new();
                for row in rows(from)? {
                    let record = self.for_row(whole, |machine| {
                        machine.depend(row)?;
                        let keep = machine.query_predicate(*predicate, row, calls)?;
                        keep.then(|| machine.with_branch(row.record.clone()))
                            .transpose()
                    })?;
                    if let Some(record) = record {
                        self.push_query_row(
                            &mut output,
                            QueryRow {
                                record,
                                ..row.clone()
                            },
                        )?;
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
                for row in rows(from)? {
                    self.for_row(whole, |machine| {
                        machine.depend(row)?;
                        let record =
                            machine.query_function(*function, vec![row.record.clone()], calls)?;
                        let Some(sub_key) = sub_key else {
                            let record = machine.with_branch(record)?;
                            return machine.push_query_row(
                                &mut output,
                                QueryRow {
                                    record,
                                    ..row.clone()
                                },
                            );
                        };
                        machine.use_read_label(&record.label)?;
                        let Value::Array(projected) = &*record.value else {
                            return Err(RunFault::InvalidValue.into());
                        };
                        let start = output.len();
                        for (index, record) in projected.iter().enumerate() {
                            let key =
                                machine.query_function(sub_key.key, vec![record.clone()], calls)?;
                            let id = machine.query_key_id(
                                sub_key.site,
                                &key,
                                keys::DeriveKey::SubKey(row.id),
                            )?;
                            let record = record.clone();
                            let position =
                                machine.query_order(QueryOrder::Ordinal(index as u64))?;
                            let order =
                                machine.order_tuple(vec![Rc::clone(&row.order), position])?;
                            machine.push_query_row(&mut output, QueryRow { id, record, order })?;
                        }
                        // Each key was read for this row, and so it decides
                        // the identity of every element.
                        for row in &mut output[start..] {
                            row.record = machine.with_branch(row.record.clone())?;
                        }
                        Ok(())
                    })?;
                }
                Ok(output)
            }
            Operator::Join {
                left,
                right,
                on,
                kind,
                site,
            } => self.join_rows(rows(left)?, rows(right)?, right.row_type, on, kind, *site),
            Operator::Group {
                from,
                key,
                aggregates,
                site,
            } => self.group_rows(rows(from)?, *key, aggregates, (*site, node.row_type), calls),
            Operator::Window { from, spec } => {
                self.window(rows(from)?, spec, parameters, calls, None)
            }
            Operator::Union { sources } => {
                let mut output = Vec::new();
                let mut seen = std::collections::BTreeSet::new();
                let mut branch = 0;
                for input in union_inputs(definitions, sources, None) {
                    self.charge(1)?;
                    let Some(source) = input else { continue };
                    let index = branch;
                    branch += 1;
                    let position = self.query_order(QueryOrder::Ordinal(index as u64))?;
                    for row in rows(source)? {
                        let order =
                            self.order_tuple(vec![Rc::clone(&position), Rc::clone(&row.order)])?;
                        self.push_query_row(
                            &mut output,
                            QueryRow {
                                id: if seen.insert(row.id) {
                                    row.id
                                } else {
                                    commonfabric_core_ir::identity::union_duplicate(
                                        self.environment.identity,
                                        nodes.len(),
                                        row.id,
                                        index,
                                    )
                                },
                                order,
                                record: row.record.clone(),
                            },
                        )?;
                    }
                }
                Ok(output)
            }
            Operator::Distinct { from, key, site } => {
                self.distinct(rows(from)?, *key, (*site, node.row_type), calls)
            }
            Operator::IndexedSearch {
                sources,
                target,
                function,
                ..
            } => {
                let target = self.query_argument(target, parameters, calls)?;
                self.use_read_label(&target.label)?;
                if *target.value == Value::Undefined {
                    return Ok(Vec::new());
                }
                let mut selected = Vec::new();
                let mut origins = Vec::new();
                let mut keys = Vec::new();
                let mut direction = Direction::Ascending;
                for (branch, source) in sources.iter().enumerate() {
                    let Operator::Scan { relation } = definitions
                        .get(source.from.node.0 as usize)
                        .ok_or(RunFault::InvalidPlan)?
                        .operator
                    else {
                        return Err(RunFault::InvalidPlan.into());
                    };
                    let def = self
                        .plan
                        .relations
                        .get(&relation)
                        .and_then(|rel| rel.indexes.get(&source.index))
                        .ok_or(RunFault::InvalidPlan)?;
                    let IndexDef::Search {
                        key,
                        filter,
                        parts,
                        spec,
                        ..
                    } = def
                    else {
                        return Err(RunFault::InvalidPlan.into());
                    };
                    if matches!(spec, SearchSpec::Text { .. }) {
                        direction = Direction::Descending;
                    }
                    let branch_order = self.query_order(QueryOrder::Ordinal(branch as u64))?;
                    self.reserve_query_values(source.parts.len(), 64)?;
                    let parts = parts
                        .iter()
                        .zip(&source.parts)
                        .map(|(&key, argument)| {
                            self.query_argument(argument, parameters, calls)
                                .map(|value| (key, value))
                        })
                        .collect::<Step<Vec<_>>>()?;
                    for row in rows(&source.from)? {
                        if let Some(filter) = filter
                            && !self.query_predicate(*filter, row, calls)?
                        {
                            continue;
                        }
                        let mut matches = true;
                        for (key, value) in &parts {
                            let actual =
                                self.query_function(*key, vec![row.record.clone()], calls)?;
                            self.use_read_label(&actual.label)?;
                            self.use_read_label(&value.label)?;
                            // Strict equality excludes NaN in a parameter comparison.
                            if !self.strict_query_equal(&actual.value, &value.value)? {
                                matches = false;
                                break;
                            }
                        }
                        if matches {
                            self.reserve_query_values(3, 64)?;
                            let order = self.order_tuple(vec![
                                Rc::clone(&branch_order),
                                Rc::clone(&row.order),
                            ])?;
                            origins.push((row.id, order));
                            keys.push(self.query_function(
                                *key,
                                vec![row.record.clone()],
                                calls,
                            )?);
                            selected.push(match source.project {
                                Some(project) => {
                                    self.query_function(project, vec![row.record.clone()], calls)?
                                }
                                None => row.record.clone(),
                            });
                        }
                    }
                }
                let label = self.operation_label()?;
                let result = self.query_function(
                    *function,
                    vec![
                        Datum::new(Value::Array(selected), label.clone()),
                        Datum::new(Value::Array(keys), label),
                        target,
                    ],
                    calls,
                )?;
                self.ranked_search_rows(&result, &origins, &direction)
            }
            Operator::RecomputedSearch {
                from,
                target,
                function,
                direction,
            } => {
                let target = self.query_argument(target, parameters, calls)?;
                self.use_read_label(&target.label)?;
                if *target.value == Value::Undefined {
                    return Ok(Vec::new());
                }
                let input = rows(from)?;
                self.reserve_query_values(input.len(), 64)?;
                let origins = input
                    .iter()
                    .map(|row| (row.id, Rc::clone(&row.order)))
                    .collect::<Vec<_>>();
                let mut args =
                    self.query_arrays(std::slice::from_ref(from), nodes, depends, false)?;
                args.push(target);
                let result = self.query_function(*function, args, calls)?;
                self.ranked_search_rows(&result, &origins, direction)
            }
            Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                site,
            } => {
                let counted = self.counts(&node.operator);
                let mut args = self.query_arrays(sources, nodes, depends, counted)?;
                for argument in arguments {
                    args.push(self.query_argument(argument, parameters, calls)?);
                }
                self.apply_rows(*function, args, *site, calls)
            }
            Operator::Apply { sources, function } => {
                let counted = self.counts(&node.operator);
                let args = self.query_arrays(sources, nodes, depends, counted)?;
                self.apply_rows(*function, args, SiteId([0; 32]), calls)
            }
            Operator::Input { .. }
            | Operator::PerRow { .. }
            | Operator::PerRowRef { .. }
            | Operator::Members { .. }
            | Operator::TextSearch { .. }
            | Operator::Nearest { .. }
            | Operator::CollectionPointRead { .. } => Err(RunFault::PolicyUnavailable.into()),
        }
    }

    /// Attaches each hit to its source row and its reusable search cursor keys.
    fn ranked_search_rows(
        &mut self,
        result: &Datum,
        origins: &[(Id, Rc<QueryOrder>)],
        direction: &Direction,
    ) -> Step<Vec<QueryRow>> {
        self.use_read_label(&result.label)?;
        let Value::Array(hits) = &*result.value else {
            return Err(RunFault::InvalidPlan.into());
        };
        let mut output = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for hit in hits {
            let Value::Record(fields) = &*hit.value else {
                return Err(RunFault::InvalidPlan.into());
            };
            self.use_read_label(&hit.label)?;
            let position = fields.get(&0).ok_or(RunFault::InvalidPlan)?;
            self.use_read_label(&position.label)?;
            let Value::Int(position) = *position.value else {
                return Err(RunFault::InvalidPlan.into());
            };
            let position = usize::try_from(position).map_err(|_| RunFault::InvalidPlan)?;
            let (id, input_order) = origins.get(position).ok_or(RunFault::InvalidPlan)?;
            self.reserve_query_values(1, 32)?;
            if !seen.insert(position) {
                return Err(RunFault::InvalidPlan.into());
            }
            let record = fields.get(&1).ok_or(RunFault::InvalidPlan)?.clone();
            let score = fields.get(&2).ok_or(RunFault::InvalidPlan)?.clone();
            self.query_key(&score)?;
            let score = self.query_order(QueryOrder::Field {
                value: score,
                direction: direction.clone(),
            })?;
            let identity = self.query_order(QueryOrder::Identity(*id))?;
            let order = self.order_tuple(vec![score, Rc::clone(input_order), identity])?;
            self.push_query_row(
                &mut output,
                QueryRow {
                    id: *id,
                    record,
                    order,
                },
            )?;
        }
        Ok(output)
    }

    /// Whether an operator reads only the number of its rows.
    fn counts(&self, operator: &Operator) -> bool {
        matches!(operator, Operator::Apply { sources, function }
            | Operator::ApplyWithArguments { sources, function, .. }
            if commonfabric_core_verify::reads_only_length(self.plan, *function, sources))
    }

    /// The rows of each source as one array. Reading the array reads the whole
    /// list, so it has the label of everything that the list depends on. A
    /// `counted` array can have any length.
    fn query_arrays(
        &mut self,
        sources: &[QueryEdge],
        nodes: &[Vec<QueryRow>],
        depends: &[[TimedLabel; 2]],
        counted: bool,
    ) -> Step<Vec<Datum>> {
        self.reserve_query_values(sources.len(), 64)?;
        sources
            .iter()
            .map(|edge| {
                let rows = nodes
                    .get(edge.node.0 as usize)
                    .ok_or(RunFault::InvalidPlan)?;
                let [all, _] = depends
                    .get(edge.node.0 as usize)
                    .ok_or(RunFault::InvalidPlan)?;
                if !counted && rows.len() > MAX_ELEMENTS {
                    return Err(RunFault::ResourceLimit.into());
                }
                self.reserve_query_values(rows.len(), 64)?;
                Ok(Datum::new(
                    Value::Array(rows.iter().map(|row| row.record.clone()).collect()),
                    all.clone(),
                ))
            })
            .collect()
    }

    fn apply_rows(
        &mut self,
        function: FunctionId,
        args: Vec<Datum>,
        site: SiteId,
        calls: usize,
    ) -> Step<Vec<QueryRow>> {
        let result = self.query_function(function, args, calls)?;
        self.array_query_rows(&result, site)
    }

    fn array_query_rows(&mut self, result: &Datum, site: SiteId) -> Step<Vec<QueryRow>> {
        self.use_read_label(&result.label)?;
        let Value::Array(values) = &*result.value else {
            return Err(RunFault::InvalidPlan.into());
        };
        let mut rows = Vec::new();
        for (index, value) in values.iter().enumerate() {
            let id = mint(
                self.environment.identity,
                &Cause::Derived {
                    site,
                    from: Derivation::Distinct(
                        commonfabric_core_ir::identity::IdentityKey::Integer(index as i64),
                    ),
                },
            );
            let order = self.query_order(QueryOrder::Ordinal(index as u64))?;
            self.push_query_row(
                &mut rows,
                QueryRow {
                    id,
                    record: value.clone(),
                    order,
                },
            )?;
        }
        Ok(rows)
    }

    fn query_argument(
        &mut self,
        argument: &QueryArgument,
        parameters: &BTreeMap<ParameterId, BoundParameter<'_>>,
        calls: usize,
    ) -> Step<Datum> {
        match argument {
            QueryArgument::Parameter { id } => {
                let bound = parameters.get(id).ok_or(RunFault::InvalidPlan)?;
                if let ParameterSource::Input { input } = bound.declaration.source {
                    let policy = self
                        .plan
                        .inputs
                        .get(&input)
                        .ok_or(RunFault::InvalidPlan)?
                        .requires_integrity;
                    self.check_integrity(policy, &bound.value.label)?;
                }
                Ok(bound.value.clone())
            }
            QueryArgument::GuardedParameter { id, path, .. } => {
                let bound = parameters.get(id).ok_or(RunFault::InvalidPlan)?;
                let mut value = bound.value.clone();
                let mut ty = bound.declaration.ty;
                if let ParameterSource::Input { input } = bound.declaration.source {
                    let policy = self
                        .plan
                        .inputs
                        .get(&input)
                        .ok_or(RunFault::InvalidPlan)?
                        .requires_integrity;
                    value = self.guarded_integrity(policy, value)?;
                }
                for field in path {
                    self.charge(1)?;
                    self.use_read_label(&value.label)?;
                    if let Value::Some(child) = &*value.value {
                        value = child.clone();
                        self.use_read_label(&value.label)?;
                    }
                    if matches!(*value.value, Value::Reason(_) | Value::Undefined) {
                        return self.with_branch(value);
                    }
                    let Value::Record(fields) = &*value.value else {
                        return Err(RunFault::InvalidValue.into());
                    };
                    let declared = match self.plan.types.get(ty.0 as usize) {
                        Some(TypeDef::Row { fields }) => fields.get(field),
                        Some(TypeDef::Record { fields }) => fields.get(&field.0),
                        _ => None,
                    }
                    .ok_or(RunFault::InvalidPlan)?;
                    ty = declared.ty;
                    value = match fields.get(&field.0) {
                        Some(value) => value.clone(),
                        None if declared.optional => Datum::new(Value::Undefined, value.label),
                        None => return Err(RunFault::InvalidValue.into()),
                    };
                    if let Value::Some(child) = &*value.value {
                        self.use_read_label(&value.label)?;
                        value = child.clone();
                    }
                    value = self.guarded_integrity(declared.requires_integrity, value)?;
                }
                self.with_branch(value)
            }
            QueryArgument::Constant { id } => self.constant(*id),
            QueryArgument::Compute { function } => {
                self.query_function(*function, Vec::new(), calls)
            }
            QueryArgument::ComputeWithParameter { id, function } => {
                let value =
                    self.query_argument(&QueryArgument::Parameter { id: *id }, parameters, calls)?;
                self.query_function(*function, vec![value], calls)
            }
            QueryArgument::Column { .. } | QueryArgument::Shared { .. } => {
                Err(RunFault::InvalidPlan.into())
            }
        }
    }

    fn query_function(
        &mut self,
        function: FunctionId,
        arguments: Vec<Datum>,
        calls: usize,
    ) -> Step<Datum> {
        if self
            .plan
            .functions
            .get(function.0 as usize)
            .map(|function| &function.kind)
            != Some(&FunctionKind::Pure)
        {
            return Err(RunFault::InvalidPlan.into());
        }
        let result = self.evaluate(
            function,
            arguments.into_iter().map(Slot::immutable).collect(),
            calls,
        )?;
        let result = self.freeze(result, 0)?;
        self.operands = None;
        Ok(result)
    }

    fn query_predicate(
        &mut self,
        function: FunctionId,
        row: &QueryRow,
        calls: usize,
    ) -> Step<bool> {
        let result = self.query_function(function, vec![row.record.clone()], calls)?;
        self.use_read_label(&result.label)?;
        match &*result.value {
            Value::Bool(value) => Ok(*value),
            _ => Err(RunFault::InvalidValue.into()),
        }
    }

    fn reserve_query_values(&mut self, count: usize, bytes: usize) -> Step<()> {
        self.charge(count as u64)?;
        self.allocate(count.saturating_mul(bytes))
    }

    /// Accounts for a shared order key and its component pointers.
    fn query_order(&mut self, key: QueryOrder) -> Step<Rc<QueryOrder>> {
        const ORDER_ACCOUNTED_BYTES: usize = 128;
        const _: () = assert!(
            ORDER_ACCOUNTED_BYTES
                >= core::mem::size_of::<QueryOrder>() + 2 * core::mem::size_of::<usize>()
        );
        let children = match &key {
            QueryOrder::Tuple { keys, .. } => keys.capacity(),
            _ => 0,
        };
        self.allocate(ORDER_ACCOUNTED_BYTES.saturating_add(children.saturating_mul(8)))?;
        Ok(Rc::new(key))
    }

    fn order_tuple(&mut self, keys: Vec<Rc<QueryOrder>>) -> Step<Rc<QueryOrder>> {
        self.query_order(QueryOrder::Tuple {
            keys,
            direction: Direction::Ascending,
        })
    }

    fn push_query_row(&mut self, rows: &mut Vec<QueryRow>, row: QueryRow) -> Step<()> {
        const ROW_ACCOUNTED_BYTES: usize = 128;
        const _: () = assert!(ROW_ACCOUNTED_BYTES >= core::mem::size_of::<QueryRow>());
        self.reserve_query_values(1, ROW_ACCOUNTED_BYTES)?;
        rows.push(row);
        Ok(())
    }

    /// Materializes only this relation's rows, including the run's writes and removals.
    pub(super) fn scan_references(&mut self, relation: RelationId) -> Step<Value> {
        let rows = self.scan(relation, true, None)?;
        if rows.len() > MAX_ELEMENTS {
            return Err(RunFault::ResourceLimit.into());
        }
        Ok(Value::Array(
            rows.into_iter().map(|row| row.record).collect(),
        ))
    }

    /// Recomputes equality in occurrence order. The element and fuel
    /// bounds apply to the returned matches even for a large source.
    pub(super) fn seek_rows(
        &mut self,
        relation: RelationId,
        index: SearchIndexId,
        args: &[Datum],
        first: bool,
    ) -> Step<Slot> {
        use crate::plan_exec::{Change, Reference};
        self.charge(1)?;
        let IndexDef::Ordered { keys } = &self.plan.relations[&relation].indexes[&index] else {
            return Err(RunFault::InvalidPlan.into());
        };
        let fields = keys
            .iter()
            .take(args.len())
            .map(|key| match key.column {
                OrderColumn::Field { field } => Ok(field),
                _ => Err(RunFault::InvalidPlan),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let membership = self.relation_existence(relation)?;
        self.use_read_label(&membership)?;
        for arg in args {
            self.use_read_label(&arg.label)?;
            // A value beside `null` lies inside a union.
            for part in arg.children() {
                self.use_read_label(&part.label)?;
            }
        }
        let world = self.environment.world;
        let mut order = world.ordered_keys(relation);
        for i in 0..self.changes.len() {
            let entry = &self.changes[i];
            if let Change::Create(key, _) | Change::MoveAfter(key, _) = &entry.change
                && key.relation == relation
            {
                entry.change.reorder(&mut order);
                self.use_read_label(&entry.label.clone())?;
            }
        }
        let mut found = Vec::new();
        for key in order {
            if let Some((_, label)) = world.row_order.get(&key) {
                self.use_read_label(label)?;
            }
            // A staged edit shadows the value, but the immutable snapshot
            // still contributes its original classes to the range.
            if self.rows.contains_key(&key)
                && let Some(old) = world.rows.get(&key)
            {
                self.use_read_label(&old.existence)?;
                for field in &fields {
                    self.use_read_label(
                        world
                            .field_labels
                            .get(&(relation, *field))
                            .ok_or(RunFault::PolicyUnavailable)?,
                    )?;
                    if let Some(value) = old.fields.get(field) {
                        self.use_read_label(&value.label)?;
                    }
                }
            }
            let Some(row) = self.row(&key) else { continue };
            let link = Datum::new(
                Value::Reference(Reference::Row(key.clone())),
                row.existence.clone(),
            );
            let mut matches = true;
            for (&field, arg) in fields.iter().zip(args) {
                let value = self.read_field(&key, field, &link)?;
                matches &= value.value.same_key(&arg.value) && !arg.value.is_nan();
            }
            // Observe all compared fields even after the result overflows.
            if matches && found.len() <= MAX_ELEMENTS && (!first || found.is_empty()) {
                found.push(link);
            }
        }
        if found.len() > MAX_ELEMENTS {
            return Err(RunFault::ResourceLimit.into());
        }
        self.reserve_query_values(found.len(), 128)?;
        if first {
            self.result(
                found
                    .first()
                    .map_or(Value::Undefined, |v| (*v.value).clone()),
                false,
            )
        } else {
            let label = self.operation_label()?;
            for row in &mut found {
                row.label = label.clone();
            }
            self.result(Value::Array(found), true)
        }
    }

    /// Reads every row of a relation in its order. Without `whole`, each row
    /// depends on the rows read before it.
    fn scan(
        &mut self,
        relation: RelationId,
        references: bool,
        mut whole: Option<&mut TimedLabel>,
    ) -> Step<Vec<QueryRow>> {
        let label = self.relation_existence(relation)?;
        self.use_read_label(&label)?;
        let world = self.environment.world;
        let start = RowKey::start(relation);
        let mut rows = Vec::new();
        let snapshot = world
            .rows
            .range(start.clone()..)
            .take_while(|(key, _)| key.relation == relation);
        for (key, _) in snapshot {
            self.charge(1)?;
            if let Some(count) = self.row(key).map(|row| row.fields.len()) {
                self.reserve_query_values(count, 64)?;
                let row = self.row(key).expect("current snapshot row").clone();
                let read = |machine: &mut Self| {
                    let occurrence = machine.observe_occurrence_order(key)?;
                    machine.scan_row(key, &row, occurrence, references)
                };
                let row = match &mut whole {
                    Some(whole) => self.for_row(whole, read)?,
                    None => read(self)?,
                };
                self.push_query_row(&mut rows, row)?;
            }
        }
        // Snapshot rows above already took any replacement from the overlay.
        let mut start = std::ops::Bound::Included(start);
        loop {
            let next = self.rows.range((start, std::ops::Bound::Unbounded)).next();
            let Some((key, row)) = next.filter(|(key, _)| key.relation == relation) else {
                break;
            };
            let key = key.clone();
            start = std::ops::Bound::Excluded(key.clone());
            let count = row.as_ref().map(|row| row.fields.len());
            self.charge(1)?;
            if let Some(count) = count
                && !world.rows.contains_key(&key)
            {
                self.reserve_query_values(count, 64)?;
                let row = self.row(&key).expect("current overlay row").clone();
                let read = |machine: &mut Self| {
                    let occurrence = machine.observe_occurrence_order(&key)?;
                    machine.scan_row(&key, &row, occurrence, references)
                };
                let row = match &mut whole {
                    Some(whole) => self.for_row(whole, read)?,
                    None => read(self)?,
                };
                self.push_query_row(&mut rows, row)?;
            }
        }
        self.charge_sort(rows.len())?;
        if let Some(positions) = self.staged_positions(relation)? {
            for row in &mut rows {
                let occurrence = Some(*positions.get(&row.id).ok_or(RunFault::InvalidPlan)?);
                row.order = self.query_order(QueryOrder::Scan {
                    occurrence,
                    id: row.id,
                })?;
            }
        }
        rows.sort_unstable_by_key(|row| match *row.order {
            QueryOrder::Scan { occurrence, id } => scan_order(occurrence, id),
            _ => unreachable!("scan order"),
        });
        Ok(rows)
    }

    fn staged_positions(&mut self, relation: RelationId) -> Step<Option<BTreeMap<Id, u64>>> {
        let mut sequence = None;
        self.charge(self.changes.len() as u64)?;
        for i in 0..self.changes.len() {
            let entry = &self.changes[i];
            if let crate::plan_exec::Change::Create(key, _)
            | crate::plan_exec::Change::MoveAfter(key, _) = &entry.change
                && key.relation == relation
            {
                let label = entry.label.clone();
                self.use_read_label(&label)?;
                if sequence.is_none() {
                    let world = self.environment.world;
                    let count = world
                        .rows
                        .range(RowKey::start(relation)..)
                        .take_while(|(key, _)| key.relation == relation)
                        .count();
                    self.charge_sort(count)?;
                    self.reserve_query_values(count, 128)?;
                    sequence = Some(world.ordered_keys(relation));
                }
                let keys = sequence.as_mut().expect("initialized above");
                if matches!(self.changes[i].change, crate::plan_exec::Change::Create(..)) {
                    self.reserve_query_values(1, 128)?;
                } else {
                    self.charge(keys.len() as u64)?;
                }
                self.changes[i].change.reorder(keys);
            }
        }
        Ok(sequence.map(|keys| {
            keys.into_iter()
                .enumerate()
                .map(|(i, key)| (key.id, i as u64))
                .collect()
        }))
    }

    fn scan_row(
        &mut self,
        key: &RowKey,
        row: &Row,
        occurrence: Option<u64>,
        references: bool,
    ) -> Step<QueryRow> {
        if !references {
            return self.materialize_row(key, row, occurrence);
        }
        self.use_read_label(&row.existence)?;
        Ok(QueryRow {
            id: key.id,
            record: Datum::new(
                Value::Reference(crate::plan_exec::Reference::Row(key.clone())),
                self.operation_label()?,
            ),
            order: self.query_order(QueryOrder::Scan {
                occurrence,
                id: key.id,
            })?,
        })
    }

    fn observe_occurrence_order(&mut self, key: &RowKey) -> Step<Option<u64>> {
        let Some((position, label)) = self.environment.world.row_order.get(key) else {
            return Ok(None);
        };
        self.use_read_label(label)?;
        Ok(Some(*position))
    }

    fn lookup_row(&mut self, reference: &Datum) -> Step<Option<QueryRow>> {
        let key = Self::row_key(reference)?;
        let row = self.existence(key, reference)?;
        row.as_ref()
            .map(|row| self.materialize_row(key, row, None))
            .transpose()
    }

    fn materialize_row(
        &mut self,
        key: &RowKey,
        row: &Row,
        occurrence: Option<u64>,
    ) -> Step<QueryRow> {
        self.use_read_label(&row.existence)?;
        let definition = self
            .plan
            .relations
            .get(&key.relation)
            .ok_or(RunFault::InvalidPlan)?;
        self.reserve_query_values(definition.fields.len(), 64)?;
        let mut fields = BTreeMap::new();
        for (field, definition) in &definition.fields {
            let declared = self
                .environment
                .world
                .field_labels
                .get(&(key.relation, *field))
                .ok_or(RunFault::PolicyUnavailable)?;
            let mut value = row
                .fields
                .get(field)
                .cloned()
                .unwrap_or_else(|| Datum::new(Value::Undefined, declared.clone()));
            self.check_field_integrity(&definition.ty, &value.label)?;
            value.label = self.labels.declare(&value.label, declared)?;
            fields.insert(field.0, value);
        }
        let label = self.operation_label()?;
        Ok(QueryRow {
            id: key.id,
            record: Datum::new(Value::Record(fields), label),
            order: self.query_order(QueryOrder::Scan {
                occurrence,
                id: key.id,
            })?,
        })
    }

    fn join_rows(
        &mut self,
        left: &[QueryRow],
        right: &[QueryRow],
        right_type: TypeId,
        keys: &[JoinKey],
        kind: &JoinKind,
        site: SiteId,
    ) -> Step<Vec<QueryRow>> {
        let right_fields = self.query_fields(right_type)?;
        // Keys on both sides contribute even when there is no matching pair.
        for key in keys {
            for row in left {
                self.query_key(&row.field(key.left)?)?;
            }
            for row in right {
                self.query_key(&row.field(key.right)?)?;
            }
        }
        let mut output = Vec::new();
        for left in left {
            let mut matched = false;
            for right in right {
                self.charge(1)?;
                let mut equal = true;
                for key in keys {
                    let left = left.field(key.left)?;
                    let right = right.field(key.right)?;
                    if !self.strict_query_equal(&left.value, &right.value)? {
                        equal = false;
                        break;
                    }
                }
                if equal {
                    matched = true;
                    let row = self.join_row(left, Some(right), right_fields, kind, site)?;
                    self.push_query_row(&mut output, row)?;
                }
            }
            if !matched && matches!(kind, JoinKind::Left { .. }) {
                let row = self.join_row(left, None, right_fields, kind, site)?;
                self.push_query_row(&mut output, row)?;
            }
        }
        Ok(output)
    }

    fn join_row(
        &mut self,
        left: &QueryRow,
        right: Option<&QueryRow>,
        right_fields: &BTreeMap<FieldId, FieldType>,
        kind: &JoinKind,
        site: SiteId,
    ) -> Step<QueryRow> {
        let label = self.operation_label()?;
        self.reserve_query_values(left.fields()?.len() + right_fields.len() + 1, 64)?;
        let mut fields = left.fields()?.clone();
        match right {
            Some(right) => fields.extend(
                right
                    .fields()?
                    .iter()
                    .map(|(id, value)| (*id, value.clone())),
            ),
            None => fields.extend(
                right_fields
                    .keys()
                    .map(|field| (field.0, Datum::new(Value::Undefined, label.clone()))),
            ),
        }
        if let JoinKind::Left { matched } = kind {
            fields.insert(
                matched.0,
                Datum::new(Value::Bool(right.is_some()), label.clone()),
            );
        }
        let id = mint(
            self.environment.identity,
            &Cause::Derived {
                site,
                from: Derivation::Join {
                    left: left.id,
                    right: right.map(|row| row.id),
                },
            },
        );
        let mut order = vec![Rc::clone(&left.order)];
        if let Some(right) = right {
            order.push(Rc::clone(&right.order));
        }
        Ok(QueryRow {
            id,
            record: Datum::new(Value::Record(fields), label),
            order: self.order_tuple(order)?,
        })
    }

    fn query_fields(&self, ty: TypeId) -> Step<&'p BTreeMap<FieldId, FieldType>> {
        match self.plan.types.get(ty.0 as usize) {
            Some(TypeDef::Row { fields }) => Ok(fields),
            _ => Err(RunFault::InvalidPlan.into()),
        }
    }

    fn charge_sort(&mut self, count: usize) -> Step<()> {
        self.charge((count as u64).saturating_mul(u64::from(usize::BITS - count.leading_zeros())))
    }

    fn window(
        &mut self,
        rows: &[QueryRow],
        spec: &Window,
        parameters: &BTreeMap<ParameterId, BoundParameter<'_>>,
        calls: usize,
        sort: Option<(FieldId, Direction)>,
    ) -> Step<Vec<QueryRow>> {
        let (offset, count) = if spec.anchor == WindowAnchor::Slice {
            let length = rows.len();
            let offset = match &spec.offset {
                Some(offset) => self.slice_bound(offset, parameters, calls, length, 0)?,
                None => 0,
            };
            let end = self.slice_bound(&spec.count, parameters, calls, length, length)?;
            (offset, end.saturating_sub(offset))
        } else {
            let offset = match &spec.offset {
                Some(offset) => self.window_bound(offset, parameters, calls)?,
                None => 0,
            };
            (offset, self.window_bound(&spec.count, parameters, calls)?)
        };
        let limit = offset.saturating_add(count).min(rows.len());
        if let Some((field, direction)) = sort {
            // Extract each key once, including keys outside the returned prefix:
            // every candidate can affect order and therefore the result label.
            self.reserve_query_values(rows.len(), 32)?;
            self.reserve_query_values(limit.saturating_sub(offset), 128)?;
            let ranked = commonfabric_core_oplib::collections::sorted_prefix(
                self,
                rows.len(),
                limit,
                |this, i| {
                    // A singleton never invokes the authored comparator.
                    if rows.len() == 1 {
                        return Ok((0.0, i));
                    }
                    let row = &rows[i];
                    this.use_read_label(&row.record.label)?;
                    let key = row.field(field)?;
                    this.query_key(&key)?;
                    let number = numeric::as_number(&key.value)?;
                    Ok::<_, super::Failure>((number, i))
                },
                |this, (a, _), (b, _)| {
                    this.charge(1)?;
                    let order = a.partial_cmp(b).unwrap_or(Ordering::Equal);
                    Ok(if direction == Direction::Descending {
                        order.reverse()
                    } else {
                        order
                    })
                },
            )?;
            return ranked
                .into_iter()
                .enumerate()
                .skip(offset)
                .map(|(position, (_, i))| {
                    let row = &rows[i];
                    let mut row = row.clone();
                    row.order = self.query_order(QueryOrder::Ordinal(position as u64))?;
                    row.order = self.window_order(OrderPosition::Row(&row), spec)?;
                    Ok(row)
                })
                .collect();
        }
        let world = self.environment.world;
        let cursor = match &spec.anchor {
            WindowAnchor::Cursor { value } => {
                let value = self.query_argument(value, parameters, calls)?;
                self.query_key(&value)?;
                let Value::Opaque(cursor) = &*value.value else {
                    return Err(RunFault::InvalidValue.into());
                };
                Some(world.cursors.get(cursor).ok_or(RunFault::InvalidValue)?)
            }
            _ => None,
        };
        for key in &spec.order {
            if let OrderColumn::Field { field } = key.column {
                if let Some(cursor) = cursor {
                    self.query_key(cursor.fields.get(&field).ok_or(RunFault::InvalidValue)?)?;
                }
                for row in rows {
                    self.query_key(&row.field(field)?)?;
                }
            }
        }
        let cursor = cursor
            .map(|cursor| self.window_order(OrderPosition::Cursor(cursor), spec))
            .transpose()?;
        let prefix = if matches!(spec.anchor, WindowAnchor::Start | WindowAnchor::Slice)
            && spec.direction == Direction::Ascending
        {
            limit
        } else {
            rows.len()
        };
        self.reserve_query_values(rows.len(), 128)?;
        let ordered = commonfabric_core_oplib::collections::sorted_prefix(
            self,
            rows.len(),
            prefix,
            |this, i| {
                let row = &rows[i];
                let order = this.window_order(OrderPosition::Row(row), spec)?;
                Ok(QueryRow {
                    order,
                    ..row.clone()
                })
            },
            |this, a, b| this.compare_query_order(&a.order, &b.order),
        )?;
        let start = match (&cursor, &spec.anchor, &spec.direction) {
            (Some(cursor), _, _) => {
                let mut start = 0;
                for row in &ordered {
                    if self.compare_query_order(&row.order, cursor)?.is_gt() {
                        break;
                    }
                    start += 1;
                }
                start
            }
            (None, WindowAnchor::Start, Direction::Descending)
            | (None, WindowAnchor::End, Direction::Ascending) => ordered.len().saturating_sub(1),
            _ => 0,
        };
        let mut output = Vec::new();
        for row in ordered
            .into_iter()
            .skip(start.saturating_add(offset))
            .take(count)
        {
            self.push_query_row(&mut output, row)?;
        }
        Ok(output)
    }

    fn window_bound(
        &mut self,
        arg: &QueryArgument,
        parameters: &BTreeMap<ParameterId, BoundParameter<'_>>,
        calls: usize,
    ) -> Step<usize> {
        let value = self.query_argument(arg, parameters, calls)?;
        self.use_read_label(&value.label)?;
        let n = numeric::index(&value.value)?;
        if !n.is_finite() || n < 0.0 || n.fract() != 0.0 {
            return Err(RunFault::Range.into());
        }
        Ok(n as usize)
    }

    /// Applies the source language's slice bounds to the current input length.
    fn slice_bound(
        &mut self,
        argument: &QueryArgument,
        parameters: &BTreeMap<ParameterId, BoundParameter<'_>>,
        calls: usize,
        length: usize,
        missing: usize,
    ) -> Step<usize> {
        let value = self.query_argument(argument, parameters, calls)?;
        self.use_read_label(&value.label)?;
        let value = match &*value.value {
            Value::Undefined => return Ok(missing),
            Value::Some(child) => {
                self.use_read_label(&child.label)?;
                &child.value
            }
            _ => &value.value,
        };
        Ok(relative_index(numeric::index(value)?, length))
    }

    /// Saves the window's total sort key for any downstream operator.
    fn window_order(&mut self, position: OrderPosition<'_>, spec: &Window) -> Step<Rc<QueryOrder>> {
        let upstream = position.input_order();
        let mut keys = Vec::with_capacity(spec.order.len().saturating_add(2));
        for key in &spec.order {
            let part = match &key.column {
                OrderColumn::Field { field } => self.query_order(QueryOrder::Field {
                    value: position.field(*field)?,
                    direction: key.direction.clone(),
                })?,
                column => {
                    let part = match column {
                        OrderColumn::InputOrder => Rc::clone(upstream),
                        OrderColumn::RowIdentity => {
                            self.query_order(QueryOrder::Identity(position.id()))?
                        }
                        OrderColumn::Field { .. } => unreachable!(),
                    };
                    if key.direction == Direction::Descending {
                        self.query_order(QueryOrder::Tuple {
                            keys: vec![part],
                            direction: Direction::Descending,
                        })?
                    } else {
                        part
                    }
                }
            };
            keys.push(part);
        }
        keys.push(Rc::clone(upstream));
        keys.push(self.query_order(QueryOrder::Identity(position.id()))?);
        self.query_order(QueryOrder::Tuple {
            keys,
            direction: spec.direction.clone(),
        })
    }

    fn compare_query_order(
        &mut self,
        left: &Rc<QueryOrder>,
        right: &Rc<QueryOrder>,
    ) -> Step<Ordering> {
        let mut pending = vec![(
            std::slice::from_ref(left),
            std::slice::from_ref(right),
            false,
        )];
        while let Some((left, right, reversed)) = pending.last_mut() {
            let reversed = *reversed;
            let Some(((l, remaining_left), (r, remaining_right))) =
                left.split_first().zip(right.split_first())
            else {
                let relative = reverse_if(left.len().cmp(&right.len()), reversed);
                if !relative.is_eq() {
                    return Ok(relative);
                }
                pending.pop();
                continue;
            };
            *left = remaining_left;
            *right = remaining_right;
            self.charge(1)?;
            if let (
                QueryOrder::Tuple {
                    keys: left,
                    direction,
                },
                QueryOrder::Tuple {
                    keys: right,
                    direction: other,
                },
            ) = (&**l, &**r)
            {
                if direction != other {
                    return Err(RunFault::InvalidValue.into());
                }
                pending.push((
                    left,
                    right,
                    reversed ^ (*direction == Direction::Descending),
                ));
                continue;
            }
            let relative = self.compare_order_part(l, r)?;
            if !relative.is_eq() {
                return Ok(reverse_if(relative, reversed));
            }
        }
        Ok(Ordering::Equal)
    }

    /// Compares one component of a position. Missing fields sort last.
    fn compare_order_part(&mut self, left: &QueryOrder, right: &QueryOrder) -> Step<Ordering> {
        Ok(match (left, right) {
            (
                QueryOrder::Scan {
                    occurrence: a,
                    id: left,
                },
                QueryOrder::Scan {
                    occurrence: b,
                    id: right,
                },
            ) => scan_order(*a, *left).cmp(&scan_order(*b, *right)),
            (QueryOrder::Ordinal(left), QueryOrder::Ordinal(right)) => left.cmp(right),
            (QueryOrder::Identity(left), QueryOrder::Identity(right)) => left.cmp(right),
            (
                QueryOrder::Field {
                    value: left,
                    direction,
                },
                QueryOrder::Field {
                    value: right,
                    direction: other,
                },
            ) if direction == other => match (&*left.value, &*right.value) {
                (Value::Undefined, Value::Undefined) => Ordering::Equal,
                (Value::Undefined, _) => Ordering::Greater,
                (_, Value::Undefined) => Ordering::Less,
                (left, right) => reverse_if(
                    self.compare_query_values(left, right)?,
                    *direction == Direction::Descending,
                ),
            },
            _ => return Err(RunFault::InvalidValue.into()),
        })
    }
}

fn reverse_if(order: Ordering, reversed: bool) -> Ordering {
    if reversed { order.reverse() } else { order }
}

fn scan_order(occurrence: Option<u64>, id: Id) -> (bool, Option<u64>, Id) {
    (occurrence.is_none(), occurrence, id)
}

/// An order key taken from the current input or an earlier cursor.
#[derive(Clone, Copy)]
enum OrderPosition<'a> {
    Row(&'a QueryRow),
    Cursor(&'a QueryCursor),
}

impl OrderPosition<'_> {
    fn field(&self, field: FieldId) -> Step<Datum> {
        match self {
            Self::Row(row) => row.field(field),
            Self::Cursor(cursor) => cursor
                .fields
                .get(&field)
                .cloned()
                .ok_or(RunFault::InvalidValue.into()),
        }
    }

    fn input_order(&self) -> &Rc<QueryOrder> {
        match self {
            Self::Row(row) => &row.order,
            Self::Cursor(cursor) => &cursor.input_order,
        }
    }

    fn id(&self) -> Id {
        match self {
            Self::Row(row) => row.id,
            Self::Cursor(cursor) => cursor.id,
        }
    }
}

/// Returns the edges whose labels an operator starts with. A list that only a
/// function reads has a label of its own, and the list that a function gives has
/// the label of what decided it.
fn feeds(operator: &Operator) -> Vec<&QueryEdge> {
    match operator {
        Operator::Project { from, .. } => vec![from],
        Operator::Apply { .. } | Operator::ApplyWithArguments { .. } => Vec::new(),
        operator => inputs(operator),
    }
}

/// Returns the edges whose rows a local operator consumes.
fn inputs(operator: &Operator) -> Vec<&QueryEdge> {
    match operator {
        Operator::Project { from, sources, .. } => std::iter::once(from).chain(sources).collect(),
        Operator::FirstRows { from, .. }
        | Operator::Sort { from, .. }
        | Operator::Lookup { from, .. }
        | Operator::Filter { from, .. }
        | Operator::Map { from, .. }
        | Operator::Group { from, .. }
        | Operator::Window { from, .. }
        | Operator::Distinct { from, .. }
        | Operator::RecomputedSearch { from, .. } => vec![from],
        Operator::Join { left, right, .. } => vec![left, right],
        Operator::IndexedSearch { sources, .. } => {
            sources.iter().map(|source| &source.from).collect()
        }
        Operator::Union { sources }
        | Operator::Apply { sources, .. }
        | Operator::ApplyWithArguments { sources, .. } => sources.iter().collect(),
        _ => Vec::new(),
    }
}
