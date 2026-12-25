//! Input-order slices over rows with identical predicate operands. The
//! index owns no authority. Each read executes the predicate with the
//! current parameters and clearance before selecting the slice.

use super::*;
use std::collections::BTreeSet;

type Position = (bool, u64, Id);

#[derive(Default)]
pub(crate) struct Slices {
    owner: Rc<()>,
    entries: BTreeMap<(RelationId, Vec<FieldId>), Range>,
}

#[derive(Default)]
struct Range {
    order: Rc<()>,
    dirty: BTreeSet<RowKey>,
    positions: BTreeSet<Position>,
    previous: BTreeMap<Id, Position>,
    sample: Option<Operands>,
    different: BTreeSet<Id>,
}

#[derive(Clone, PartialEq)]
struct Operands {
    existence: TimedLabel,
    order: Option<TimedLabel>,
    fields: Vec<Option<Datum>>,
}

impl Slices {
    pub(crate) fn changed(&mut self, key: &RowKey) {
        for ((relation, _), range) in &mut self.entries {
            if *relation == key.relation {
                range.dirty.insert(key.clone());
            }
        }
    }

    pub(crate) fn bytes(&self) -> usize {
        self.entries
            .values()
            .map(|r| 512 * (r.previous.len() + r.dirty.len()) + 16384)
            .sum()
    }

    fn range(
        &mut self,
        world: &crate::World,
        relation: RelationId,
        fields: Vec<FieldId>,
        counts: &mut EvalCounters,
    ) -> Option<&Range> {
        let (order, moves) = world.row_order.slice_moves(relation, &self.owner);
        for key in moves {
            self.changed(&key);
        }
        if self.entries.len() >= 8 && !self.entries.contains_key(&(relation, fields.clone())) {
            self.entries.pop_first();
        }
        let range = self.entries.entry((relation, fields.clone())).or_default();
        if !Rc::ptr_eq(&order, &range.order) {
            *range = Range {
                order,
                ..Default::default()
            };
            for (key, row) in world
                .rows
                .range(RowKey::start(relation)..)
                .take_while(|(k, _)| k.relation == relation)
            {
                range.insert(world, &fields, key, row);
                counts.index_rows += 1;
            }
        }
        for key in std::mem::take(&mut range.dirty) {
            range.different.remove(&key.id);
            if let Some(position) = range.previous.remove(&key.id) {
                range.positions.remove(&position);
            }
            if let Some(row) = world.rows.get(&key) {
                range.insert(world, &fields, &key, row);
                counts.index_rows += 1;
            }
        }
        (range.different.is_empty() && !range.positions.is_empty()).then_some(range)
    }
}

impl Range {
    fn insert(&mut self, world: &crate::World, fields: &[FieldId], key: &RowKey, row: &crate::Row) {
        let order = world.row_order.get(key);
        let position = (order.is_none(), order.map_or(0, |v| v.0), key.id);
        self.previous.insert(key.id, position);
        self.positions.insert(position);
        let values = Operands {
            existence: row.existence.clone(),
            order: order.map(|v| v.1.clone()),
            fields: fields
                .iter()
                .map(|field| row.fields.get(field).cloned())
                .collect(),
        };
        if !values.fields.iter().flatten().all(|v| {
            matches!(&*v.value, Value::Undefined | Value::Bool(_))
                || matches!(&*v.value, Value::Text(s) if s.index_key().len() <= 4096)
        }) || self.sample.get_or_insert_with(|| values.clone()) != &values
        {
            self.different.insert(key.id);
        }
    }
}

impl Read<'_, '_> {
    pub(super) fn indexed_slice(&mut self, query: &QueryDef, params: &Params<'_>) -> Option<Rows> {
        use commonfabric_core_oplib::profile::BootstrapLibraryOp;
        let e = self.evaluator;
        let plan = e.plan();
        let world = e.world;
        let [scan, filter, window, ..] = query.nodes.as_slice() else {
            return None;
        };
        let Operator::Scan { relation } = scan.operator else {
            return None;
        };
        let Operator::Project {
            from,
            function,
            arguments,
            sources,
            filter: true,
            first: false,
        } = &filter.operator
        else {
            return None;
        };
        let Operator::Window { from: input, spec } = &window.operator else {
            return None;
        };
        let f = &plan.functions[function.0 as usize];
        if self.queries.len() != 1
            || self.counts.observations.is_some()
            || e.derivations.is_some()
            || !self.unavailable.is_empty()
            || !world.reasons.is_empty()
            || !world.positions.is_empty()
            || !world.deferred.is_empty()
            || world
                .references
                .range(RowKey::start(relation)..)
                .next()
                .is_some_and(|(k, _)| k.relation == relation)
            || query.row_set_mode != RowSetMode::Strict
            || plan.relations[&relation].scope != Scope::PerSpace
            || plan.interface.listing_reads.contains_key(&self.queries[0])
        {
            return None;
        }
        let order = [
            OrderKey {
                column: OrderColumn::InputOrder,
                direction: Direction::Ascending,
            },
            OrderKey {
                column: OrderColumn::RowIdentity,
                direction: Direction::Ascending,
            },
        ];
        if from.node.0 != 0 || input.node.0 != 1 || !sources.is_empty()
            || !matches!(plan.types[scan.row_type.0 as usize], TypeDef::Reference {kind:RefKind::RowRef{..}})
            || spec.anchor != WindowAnchor::Slice || spec.direction != Direction::Ascending
            || spec.order.as_slice() != order
            || !arguments.iter().all(|a| matches!(a,QueryArgument::Parameter{id} if matches!(*params[id].1.value,Value::Text(_))))
            || f.kind != FunctionKind::Pure
        {
            return None;
        }
        // No identity comparison, calls, ambient reads or links into other
        // rows. Equality of these operands proves the same branch is taken
        // and the same labels observed for every row of the range.
        let fields = std::cell::RefCell::new(BTreeSet::new());
        if f.body.contains_op(|op| match op {
            Operation::RowGet { field, .. } => {
                fields.borrow_mut().insert(*field);
                false
            }
            Operation::RowResolve { relation: r, .. } => *r != relation,
            Operation::Library { op, .. } => ![
                BootstrapLibraryOp::StringLess as u32,
                BootstrapLibraryOp::StringGreater as u32,
            ]
            .contains(&op.0),
            Operation::OptionalIsSome { .. }
            | Operation::BoolEq { .. }
            | Operation::Not { .. }
            | Operation::If { .. } => false,
            _ => true,
        }) {
            return None;
        }
        let fields = fields.into_inner();
        if fields.len() > 2
            || fields.iter().any(|field| {
                plan.relations[&relation]
                    .fields
                    .get(field)
                    .is_none_or(|column| column.ty.requires_integrity.is_some())
            })
        {
            return None;
        }
        if world.rows.len() > MAX_VALUE_BYTES / 256
            || world.rows.len() as u64 > self.fuel.remaining()
        {
            return None;
        }
        self.existence(relation).ok()?;
        let mut indexes = world.rows.slices.try_borrow_mut().ok()?;
        let range = indexes.range(world, relation, fields.into_iter().collect(), self.counts)?;
        let n = range.positions.len();
        let key = |id| RowKey { relation, id };
        let sample = key(range.positions.first()?.2);
        let row = self.scan_row(&sample, &world.rows[&sample], true).ok()?;
        self.counts.rows_scanned += 1;
        let mut args = Vec::new();
        self.append_arguments(&mut args, arguments, params).ok()?;
        let fuel = self.fuel.remaining();
        let matched = self
            .project_row(*function, &args, &[], true, &row, Default::default())
            .ok()?
            .is_some();
        let mut spent = fuel - self.fuel.remaining();
        if n > 1 {
            let observed = self.observation.clone();
            let before = self.fuel.remaining();
            let again = self
                .project_row(*function, &args, &[], true, &row, Default::default())
                .ok()?
                .is_some();
            if again != matched || self.observation != observed {
                return None;
            }
            spent = spent.max(before - self.fuel.remaining());
        }
        // Charge the logical filter even when the physical range is short.
        // An uncertain budget reverts to the ordinary graph in the caller.
        let levels = u64::from(n.next_power_of_two().ilog2());
        let per_row = spent + 64 + 64 * levels;
        self.omitted_fuel = per_row.checked_mul(n as u64)?;
        self.reserve_rows(&row, if matched { 2 * n } else { n })
            .ok()?;
        let (offset, count) = self
            .window_bounds(spec, params, if matched { n } else { 0 })
            .ok()?;
        if count > MAX_ELEMENTS || (count != 0 && n - offset - count > MAX_ELEMENTS) {
            return None;
        }
        let mut rows = Vec::with_capacity(count);
        for &(missing, position, id) in range
            .positions
            .iter()
            .rev()
            .skip(n - offset - count)
            .take(count)
        {
            let input = Rc::new(QueryOrder::Scan {
                occurrence: (!missing).then_some(position),
                id,
            });
            let order = self
                .window_order(spec, id, input, &|_| {
                    Err({
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::InvalidInput
                    })
                })
                .ok()?;
            rows.push(OutputRow {
                id,
                order,
                record: Datum::new(
                    Value::Reference(Reference::Row(key(id))),
                    row.record.label.clone(),
                ),
            });
        }
        rows.reverse();
        Some(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::{Atom, Label};

    #[test]
    fn advancing_consumed_claims_only_indexes_the_appended_row() {
        let mut world = crate::World::default();
        let mut labels = LabelDictionary::new();
        let relation = RelationId(1);
        let mut counts = EvalCounters::default();
        let mut append = |start: u64, end, grants| {
            labels
                .advance_positions(commonfabric_core_kernel::MemoPosition { policy: 0, grants })
                .unwrap();
            for i in start..end {
                let mut id = [0; 32];
                id[..8].copy_from_slice(&i.to_be_bytes());
                let key = RowKey {
                    relation,
                    id: Id::from_bytes(id),
                };
                world.rows.insert(
                    key.clone(),
                    crate::Row {
                        existence: labels.public(),
                        fields: Default::default(),
                    },
                );
                world.row_order.insert(key, (i, labels.public()));
            }
            let before = counts.index_rows;
            let mut index = world.rows.slices.borrow_mut();
            let range = index.range(&world, relation, vec![], &mut counts).unwrap();
            assert_eq!(range.positions.len(), end as usize);
            counts.index_rows - before
        };
        assert_eq!(append(0, 1_000, 0), 1_000);
        assert_eq!(append(1_000, 1_001, 1), 1);
        assert_eq!(append(1_001, 1_002, 2), 1);
    }

    #[test]
    fn tail_index_tracks_edits_relabels_and_order_without_a_second_scan() {
        let mut world = crate::World::default();
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let relation = RelationId(1);
        let field = FieldId(7);
        let key = |n: u64| {
            let mut bytes = [0; 32];
            bytes[..8].copy_from_slice(&n.to_be_bytes());
            RowKey {
                relation,
                id: Id::from_bytes(bytes),
            }
        };
        let row = |value, label| crate::Row {
            existence: public.clone(),
            fields: [(field, Datum::new(Value::Bool(value), label))].into(),
        };
        for i in 0..10_000 {
            world.rows.insert(key(i), row(true, public.clone()));
            world.row_order.insert(key(i), (i, public.clone()));
        }
        let mut counts = EvalCounters::default();
        let read = |world: &crate::World, counts: &mut EvalCounters| {
            let mut index = world.rows.slices.borrow_mut();
            let range = index.range(world, relation, vec![field], counts)?;
            Some(
                range
                    .positions
                    .iter()
                    .rev()
                    .take(2)
                    .map(|v| v.2)
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            read(&world, &mut counts),
            Some(vec![key(9999).id, key(9998).id])
        );
        assert_eq!(counts.index_rows, 10_000);
        world.row_order.insert(key(0), (10_000, public.clone()));
        assert_eq!(
            read(&world, &mut counts),
            Some(vec![key(0).id, key(9999).id])
        );
        assert_eq!(counts.index_rows, 10_001);
        world.rows.insert(key(5), row(false, public.clone()));
        assert_eq!(read(&world, &mut counts), None);
        let private = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("other".into())]],
                integrity: vec![],
            })
            .unwrap();
        world.rows.insert(key(5), row(true, private.clone()));
        assert_eq!(read(&world, &mut counts), None);
        world.rows.remove(&key(5));
        assert!(read(&world, &mut counts).is_some());
        assert_eq!(counts.index_rows, 10_003);

        // A temporary row table can consume an order edit while the
        // original index is parked. Restoring it must observe the new label.
        let mut parked = world.rows.clone();
        std::mem::swap(&mut world.rows, &mut parked);
        world.row_order.insert(key(12), (12, private));
        assert_eq!(read(&world, &mut counts), None);
        world.rows = parked;
        assert_eq!(read(&world, &mut counts), None);
    }
}
