//! Recomputes local query graphs from labeled rows at the event snapshot.

mod aggregate;
mod keys;

use std::{cmp::Ordering, collections::BTreeMap, rc::Rc};

use commonfabric_core_ir::{
    identity::{Cause, Derivation, Id, mint},
    plan::*,
};

use super::{Datum, MAX_ELEMENTS, Machine, RunFault, Slot, Step, Value};
use crate::plan_exec::{
    QueryCursor, QueryOrder, Row, RowKey, numeric, value::btree_allocation_bytes,
};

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

impl<'p> Machine<'p, '_, '_> {
    /// Evaluates the output's dependencies in graph order and observes its final shape.
    pub(super) fn query(
        &mut self,
        id: QueryId,
        arguments: Vec<Datum>,
        cardinality: &Cardinality,
        calls: usize,
    ) -> Step<Datum> {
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
            parameters.insert(parameter.id, value);
        }
        if arguments.next().is_some() {
            return Err(RunFault::InvalidPlan.into());
        }

        let end = query.output.node.0 as usize;
        if end >= query.nodes.len() {
            return Err(RunFault::InvalidPlan.into());
        }
        self.charge((end + 1) as u64)?;
        self.allocate((end + 1).saturating_mul(32))?;
        let mut needed = vec![false; end + 1];
        needed[end] = true;
        for index in (0..=end).rev() {
            if needed[index] {
                for edge in inputs(&query.nodes[index].operator) {
                    let source = edge.node.0 as usize;
                    if source >= index {
                        return Err(RunFault::InvalidPlan.into());
                    }
                    needed[source] = true;
                }
            }
        }
        let mut nodes = Vec::with_capacity(end + 1);
        for (node, needed) in query.nodes.iter().zip(needed) {
            let rows = if needed {
                self.charge(1)?;
                self.query_node(node, &nodes, &parameters, calls)?
            } else {
                Vec::new()
            };
            nodes.push(rows);
        }

        let mut rows = nodes.pop().ok_or(RunFault::InvalidPlan)?;
        let label = self.operation_label()?;
        self.use_read_label(&label)?;
        for row in &mut rows {
            row.record.label = self.labels.join_ids(&label, &row.record.label)?;
            if let Operator::Window { spec, .. } = &query.nodes[end].operator {
                row.record.query_cursor = Some(self.capture_window_cursor(row, spec)?);
            }
        }
        let value = match cardinality {
            Cardinality::Many => {
                self.reserve_query_values(rows.len(), 32)?;
                Value::Array(rows.into_iter().map(|row| row.record).collect())
            }
            Cardinality::OptionalRow => match rows.len() {
                0 => Value::Undefined,
                1 => Value::Some(rows.pop().expect("one row").record),
                _ => return Err(RunFault::InvalidValue.into()),
            },
        };
        Ok(Datum::new(value, label))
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
        nodes: &[Vec<QueryRow>],
        parameters: &BTreeMap<ParameterId, Datum>,
        calls: usize,
    ) -> Step<Vec<QueryRow>> {
        let rows = |edge: &QueryEdge| -> Step<&[QueryRow]> {
            nodes
                .get(edge.node.0 as usize)
                .map(Vec::as_slice)
                .ok_or(RunFault::InvalidPlan.into())
        };
        match &node.operator {
            Operator::Scan { relation } => self.scan(*relation),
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
                    self.charge(1)?;
                    let link = row.field(*field)?;
                    self.use_read_label(&link.label)?;
                    if *link.value != Value::Undefined
                        && let Some(mut target) = self.lookup_row(&link)?
                    {
                        target.id = row.id;
                        target.order = Rc::clone(&row.order);
                        self.push_query_row(&mut output, target)?;
                    }
                }
                Ok(output)
            }
            Operator::Filter { from, predicate } => {
                let mut output = Vec::new();
                for row in rows(from)? {
                    if self.query_predicate(*predicate, row, calls)? {
                        self.push_query_row(&mut output, row.clone())?;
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
                    let record = self.query_function(*function, vec![row.record.clone()], calls)?;
                    if let Some(sub_key) = sub_key {
                        self.use_read_label(&record.label)?;
                        let Value::Array(projected) = &*record.value else {
                            return Err(RunFault::InvalidValue.into());
                        };
                        for (index, record) in projected.iter().enumerate() {
                            let key =
                                self.query_function(sub_key.key, vec![record.clone()], calls)?;
                            let id = self.query_key_id(
                                sub_key.site,
                                &key,
                                keys::DeriveKey::SubKey(row.id),
                            )?;
                            let record = self.with_branch(record.clone())?;
                            let position = self.query_order(QueryOrder::Ordinal(index as u64))?;
                            let order = self.order_tuple(vec![Rc::clone(&row.order), position])?;
                            self.push_query_row(&mut output, QueryRow { id, record, order })?;
                        }
                    } else {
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
            Operator::Window { from, spec } => self.window(rows(from)?, spec, parameters, calls),
            Operator::Union { sources } => {
                let mut output = Vec::new();
                for (index, source) in sources.iter().enumerate() {
                    let position = self.query_order(QueryOrder::Ordinal(index as u64))?;
                    for row in rows(source)? {
                        let order =
                            self.order_tuple(vec![Rc::clone(&position), Rc::clone(&row.order)])?;
                        self.push_query_row(
                            &mut output,
                            QueryRow {
                                order,
                                ..row.clone()
                            },
                        )?;
                    }
                }
                Ok(output)
            }
            Operator::Distinct { from, key, site } => {
                self.distinct(rows(from)?, *key, (*site, node.row_type), calls)
            }
            Operator::Input { .. }
            | Operator::PerRow { .. }
            | Operator::PerRowRef { .. }
            | Operator::Members { .. }
            | Operator::Apply { .. }
            | Operator::TextSearch { .. }
            | Operator::Nearest { .. }
            | Operator::CollectionPointRead { .. } => Err(RunFault::PolicyUnavailable.into()),
        }
    }

    fn query_argument(
        &mut self,
        argument: &QueryArgument,
        parameters: &BTreeMap<ParameterId, Datum>,
        calls: usize,
    ) -> Step<Datum> {
        match argument {
            QueryArgument::Parameter { id } => parameters
                .get(id)
                .cloned()
                .ok_or(RunFault::InvalidPlan.into()),
            QueryArgument::Constant { id } => self.constant(*id),
            QueryArgument::Compute { function } => {
                self.query_function(*function, Vec::new(), calls)
            }
            QueryArgument::Column { .. } => Err(RunFault::InvalidPlan.into()),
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
        if rows.len() >= MAX_ELEMENTS {
            return Err(RunFault::ResourceLimit.into());
        }
        const ROW_ACCOUNTED_BYTES: usize = 128;
        const _: () = assert!(ROW_ACCOUNTED_BYTES >= core::mem::size_of::<QueryRow>());
        self.reserve_query_values(1, ROW_ACCOUNTED_BYTES)?;
        rows.push(row);
        Ok(())
    }

    /// Materializes only this relation's rows, including the run's writes and removals.
    fn scan(&mut self, relation: RelationId) -> Step<Vec<QueryRow>> {
        let label = self.relation_existence(relation)?;
        self.use_read_label(&label)?;
        let world = self.environment.world;
        let start = RowKey {
            relation,
            id: "cfrow1:0000000000000000000000000000000000000000000000000000000000000000"
                .parse()
                .expect("zero row ID"),
        };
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
                let occurrence = self.observe_occurrence_order(key)?;
                let row = self.materialize_row(key, &row, occurrence)?;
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
                let occurrence = self.observe_occurrence_order(&key)?;
                let row = self.materialize_row(&key, &row, occurrence)?;
                self.push_query_row(&mut rows, row)?;
            }
        }
        self.charge_sort(rows.len())?;
        rows.sort_unstable_by_key(|row| match *row.order {
            QueryOrder::Scan { occurrence, id } => scan_order(occurrence, id),
            _ => unreachable!("scan order"),
        });
        Ok(rows)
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
            value.label = self.labels.join_ids(declared, &value.label)?;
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
                    if self.compare_query_values(
                        &left.field(key.left)?.value,
                        &right.field(key.right)?.value,
                    )? != Ordering::Equal
                    {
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
        parameters: &BTreeMap<ParameterId, Datum>,
        calls: usize,
    ) -> Step<Vec<QueryRow>> {
        let count = self.window_bound(&spec.count, parameters, calls)?;
        let offset = match &spec.offset {
            Some(offset) => self.window_bound(offset, parameters, calls)?,
            None => 0,
        };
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
        let mut ordered = Vec::new();
        for row in rows {
            let order = self.window_order(OrderPosition::Row(row), spec)?;
            self.push_query_row(
                &mut ordered,
                QueryRow {
                    order,
                    ..row.clone()
                },
            )?;
        }
        // Insertion sort keeps comparisons fallible.
        for i in 1..ordered.len() {
            let mut j = i;
            while j > 0
                && self
                    .compare_query_order(&ordered[j - 1].order, &ordered[j].order)?
                    .is_gt()
            {
                ordered.swap(j - 1, j);
                j -= 1;
            }
        }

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
        parameters: &BTreeMap<ParameterId, Datum>,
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

/// Returns the edges whose rows a local operator consumes.
fn inputs(operator: &Operator) -> Vec<&QueryEdge> {
    match operator {
        Operator::Lookup { from, .. }
        | Operator::Filter { from, .. }
        | Operator::Map { from, .. }
        | Operator::Group { from, .. }
        | Operator::Window { from, .. }
        | Operator::Distinct { from, .. } => vec![from],
        Operator::Join { left, right, .. } => vec![left, right],
        Operator::Union { sources } => sources.iter().collect(),
        _ => Vec::new(),
    }
}
