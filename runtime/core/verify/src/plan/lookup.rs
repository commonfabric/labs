//! The stored field reads that determine a PLAN-101 index. The compiler,
//! verifier and evaluator use the same proof about the query's data flow.

use super::*;

mod filter;

pub use filter::{Filter, Operand, Test};

pub struct Lookup {
    pub relation: RelationId,
    /// The tests that every selected row passes. They have the first columns of
    /// the index key.
    pub filter: Filter,
    pub sort: Option<(FieldId, Direction)>,
    group_keys: Vec<OrderKey>,
    pub grouped: Option<SearchIndexId>,
    pub window: Option<Window>,
}

/// The one test of a provider's method.
pub struct Equality {
    pub field: FieldId,
    pub argument: QueryArgument,
    pub member: Option<u32>,
}

impl Lookup {
    /// Whether the plan's interface names the index of this lookup, or `None` if no
    /// index serves the query.
    pub fn declares_read(&self, plan: &ExecutablePlan, query: QueryId) -> Option<bool> {
        let relation = &plan.relations[&self.relation];
        let nodes = &plan.queries[&query].nodes;
        let projects = matches!(
            nodes.last().map(|n| &n.operator),
            Some(Operator::Project { filter: false, .. })
        );
        if declared_lookup(plan, query).is_none() {
            // An older verifier refuses a declared read of these forms. The server
            // finds the index without the entry, but only for such a list.
            let served = matches!(relation.scope, Scope::PerSpace | Scope::PerUser)
                && plain_columns(plan, relation);
            return served.then_some(false);
        }
        // The same holds for a window whose rows are mapped before the view draws
        // them.
        let mapped = matches!(nodes.as_slice(), [.., before, _]
        if matches!(before.operator, Operator::Map { .. }));
        Some(!(mapped && projects))
    }

    pub fn keys(&self) -> Vec<OrderKey> {
        if self.grouped.is_some() && self.sort.is_none() {
            return self.group_keys.clone();
        }
        let asc = |column| OrderKey {
            column,
            direction: Direction::Ascending,
        };
        let mut keys = Vec::new();
        for test in &self.filter.tests {
            keys.push(asc(OrderColumn::Field { field: test.field }));
        }
        if let Some((field, direction)) = &self.sort {
            keys.extend(sorted_window_key(*field, direction.clone()));
        } else {
            if self.window.is_some() {
                keys.push(asc(OrderColumn::InputOrder));
            }
            keys.push(asc(OrderColumn::RowIdentity));
        }
        keys
    }

    /// A longer key can serve a full equal range only when its additional
    /// columns cannot restrict visibility (PLAN-101).
    pub fn accepts(&self, def: &RelationDef, keys: &[OrderKey]) -> bool {
        let expected = self.keys();
        if keys == expected {
            return true;
        }
        let tests = self.filter.tests.len();
        self.sort.is_none()
            && self.window.is_none()
            && tests > 0
            && keys.get(..tests) == expected.get(..tests)
            && keys.iter().skip(tests).all(|k| match k.column {
                OrderColumn::Field { field } => def.fields.get(&field).is_some_and(|f| {
                    f.floor.is_none()
                        && f.write_ceiling.is_none()
                        && def.policies.write_ceiling.is_none()
                }),
                _ => true,
            })
    }
}

/// Recognizes one chain of row-preserving operators and a final projection.
pub fn row_lookup(plan: &ExecutablePlan, id: QueryId) -> Option<Lookup> {
    lookup::<true>(plan, id)
}

/// The plan format declares at most one equality. The compiler and server
/// can also infer a compound lookup from the ordered keys. Checking a
/// declaration in the browser needs only the grammar of a declared read.
pub fn declared_lookup(plan: &ExecutablePlan, id: QueryId) -> Option<Lookup> {
    lookup::<false>(plan, id)
}

fn lookup<const INFER: bool>(plan: &ExecutablePlan, id: QueryId) -> Option<Lookup> {
    let q = plan.queries.get(&id)?;
    let [scan, rest @ ..] = q.nodes.as_slice() else {
        return None;
    };
    let Operator::Scan { relation } = scan.operator else {
        return None;
    };
    let def = plan.relations.get(&relation)?;
    if !matches!(def.source, RelationSource::Stored)
        || !q.guards.is_empty()
        || q.output.node.0 as usize != rest.len()
        || rest.len() > 5
    {
        return None;
    }
    let mut read = Lookup {
        relation,
        filter: Filter::default(),
        sort: None,
        group_keys: vec![],
        grouped: None,
        window: None,
    };
    let mut filtering = true;
    for (i, node) in rest.iter().enumerate() {
        let filters = matches!(node.operator, Operator::Project { filter: true, .. });
        let from = match &node.operator {
            Operator::FirstRows {
                from,
                key,
                compare: inner,
                ..
            } if i == 0 => {
                let sort = inner.map(|id| row_field_sort(plan, id)).unwrap_or(None);
                if inner.is_some() && !matches!(sort,Some((r,_,_)) if r==relation) {
                    return None;
                }
                if let Some(QueryNode {
                    operator: Operator::Sort { compare, .. },
                    ..
                }) = rest.get(1)
                {
                    if sort.is_none()
                        || row_field_sort(plan, *compare) != sort
                        || !matches!(rest.get(2)?.operator, Operator::Window { .. })
                    {
                        return None;
                    }
                } else if !rest[1..]
                    .iter()
                    .all(|n| matches!(n.operator, Operator::Map { .. }))
                {
                    return None;
                }
                let body = &plan.functions.get(key.0 as usize)?.body;
                let [resolve, column] = body.instructions.as_slice() else {
                    return None;
                };
                let Operation::RowResolve {
                    relation: r,
                    row: ValueId(0),
                } = resolve.operation
                else {
                    return None;
                };
                let Operation::RowGet {
                    row: ValueId(1),
                    field,
                } = column.operation
                else {
                    return None;
                };
                if r != relation
                    || !matches!(
                        body.exit,
                        Exit::Return {
                            value: Some(ValueId(2))
                        }
                    )
                    || def.fields.get(&field)?.ty.optional
                {
                    return None;
                }
                let mut expected = vec![OrderKey {
                    column: OrderColumn::Field { field },
                    direction: Direction::Ascending,
                }];
                if let Some((_, rank, direction)) = sort {
                    expected.extend(sorted_window_key(rank, direction));
                } else {
                    expected.extend([OrderColumn::InputOrder, OrderColumn::RowIdentity].map(
                        |column| OrderKey {
                            column,
                            direction: Direction::Ascending,
                        },
                    ));
                }
                read.group_keys = expected.clone();
                read.grouped = Some(def.indexes.iter().find_map(|(&id, index)| {
                    matches!(index,IndexDef::Ordered{keys} if *keys==expected).then_some(id)
                })?);
                from
            }
            Operator::Project {
                from,
                sources,
                arguments,
                function,
                filter: true,
                first: false,
            } if filtering && sources.is_empty() => {
                if INFER {
                    let next = Filter::new(plan, relation, *function, arguments)?;
                    read.filter = std::mem::take(&mut read.filter).and(next)?;
                } else {
                    if i != 0 {
                        return None;
                    }
                    let eq = equality(plan, relation, *function, arguments)?;
                    read.filter.tests.push(Test {
                        field: eq.field,
                        value: Operand::Argument {
                            argument: eq.argument,
                            member: eq.member,
                        },
                    });
                    read.filter.unconditional = 1;
                }
                from
            }
            Operator::Sort { from, compare } if read.sort.is_none() && read.window.is_none() => {
                let (source, field, direction) = row_field_sort(plan, *compare)?;
                if source != relation {
                    return None;
                }
                read.sort = Some((field, direction));
                from
            }
            Operator::Window { from, spec }
                if read.window.is_none()
                    && spec.anchor == WindowAnchor::Slice
                    && spec.direction == Direction::Ascending
                    && matches!(
                        spec.order.as_slice(),
                        [
                            OrderKey {
                                column: OrderColumn::InputOrder,
                                direction: Direction::Ascending
                            },
                            OrderKey {
                                column: OrderColumn::RowIdentity,
                                direction: Direction::Ascending
                            }
                        ]
                    ) =>
            {
                read.window = Some(spec.clone());
                from
            }
            // A terminal list projection cannot change which rows the
            // window needs. Captures are evaluated on the selected rows.
            Operator::Project {
                from,
                sources,
                first: false,
                ..
            } if read.window.is_some()
                && sources.is_empty()
                && matches!(
                    rest.last()?.operator,
                    Operator::Project { filter: false, .. }
                ) =>
            {
                from
            }
            // The same holds for all rows of a filter without a window, as long
            // as the projection does not list the rows itself.
            Operator::Project {
                from,
                sources,
                first: false,
                filter: false,
                function,
                ..
            } if INFER
                && !read.filter.tests.is_empty()
                && i + 1 == rest.len()
                && sources.is_empty()
                && !filter::lists_rows(plan, *function)? =>
            {
                from
            }
            Operator::Map {
                from,
                function,
                sub_key: None,
            } => {
                // Only the terminal projection can follow the maps of a window.
                let mut suffix = &rest[i + 1..];
                if let [maps @ .., last] = suffix
                    && matches!(last.operator, Operator::Project { filter: false, .. })
                {
                    suffix = maps;
                }
                if !suffix
                    .iter()
                    .all(|n| matches!(n.operator, Operator::Map { .. }))
                {
                    return None;
                }
                let reads = &plan.functions.get(function.0 as usize)?.effects.reads;
                // A declaration describes the index. Actually substituting
                // its rows also requires the map to leave the list alone.
                if (INFER && !read.filter.tests.is_empty() && filter::lists_rows(plan, *function)?)
                    || reads.relations.iter().any(|r| *r != relation)
                    || reads.fields.iter().any(|r| r.relation != relation)
                    || !reads.queries.is_empty()
                    || !reads.inputs.is_empty()
                {
                    return None;
                }
                from
            }
            _ => return None,
        };
        if from.node.0 as usize != i {
            return None;
        }
        filtering &= filters;
    }
    (read.grouped.is_some()
        || !read.filter.tests.is_empty()
        || (read.window.is_some()
            && (read.sort.is_some()
                || matches!(
                    rest.last()?.operator,
                    Operator::Project { filter: false, .. }
                ))))
    .then_some(read)
}

/// Whether every field of the relation holds only scalars, possibly inside
/// records, arrays, optional values and unions. A row of such a relation is
/// decoded without any other row, so the index's reader materializes it as the
/// loader of the whole relation does.
pub fn plain_columns(plan: &ExecutablePlan, definition: &RelationDef) -> bool {
    definition.fields.values().all(|f| {
        f.ty.requires_integrity.is_none()
            && f.nested_path.is_none()
            && f.storage != StorageClass::CollaborativeText
            && plain_type(plan, f.ty.ty)
    })
}

/// Whether a capture can be decoded without looking up another row.
pub fn plain_type(plan: &ExecutablePlan, ty: TypeId) -> bool {
    // An interface can contain an array of itself.
    let mut seen = std::collections::BTreeSet::new();
    let mut types = vec![ty];
    while let Some(ty) = types.pop() {
        if !seen.insert(ty) {
            continue;
        }
        match &plan.types[ty.0 as usize] {
            TypeDef::Int
            | TypeDef::Unit
            | TypeDef::Null
            | TypeDef::Decimal { .. }
            | TypeDef::Number
            | TypeDef::Bool
            | TypeDef::Time
            | TypeDef::Date
            | TypeDef::String
            | TypeDef::Bytes
            | TypeDef::Enum { .. }
            | TypeDef::Opaque
            | TypeDef::Principal => {}
            TypeDef::Union { cases } => types.extend(cases.values()),
            TypeDef::Optional { value } => types.push(*value),
            TypeDef::Array { element } => types.push(*element),
            TypeDef::Record { fields } => {
                if fields.values().any(|f| f.requires_integrity.is_some()) {
                    return false;
                }
                types.extend(fields.values().map(|f| f.ty));
            }
            _ => return false,
        }
    }
    true
}

/// Recognizes just the leading predicate of a provider method. The caller
/// must check that the scan has a single use and run every later stage,
/// including any custom comparator, on the matches in original scan order.
pub fn member_lookup(plan: &ExecutablePlan, id: QueryId) -> Option<(RelationId, Equality)> {
    let q = plan.queries.get(&id)?;
    let [scan, filter, ..] = q.nodes.as_slice() else {
        return None;
    };
    let Operator::Scan { relation } = scan.operator else {
        return None;
    };
    let Operator::Project {
        from,
        sources,
        arguments,
        function,
        filter: true,
        first: false,
    } = &filter.operator
    else {
        return None;
    };
    if from.node.0 != 0
        || !sources.is_empty()
        || !q.guards.is_empty()
        || q.row_set_mode != RowSetMode::Strict
        || plan.interface.listing_reads.contains_key(&id)
        || !matches!(
            plan.types[scan.row_type.0 as usize],
            TypeDef::Reference {
                kind: RefKind::RowRef { .. }
            }
        )
        || !matches!(
            plan.relations.get(&relation)?.source,
            RelationSource::Stored
        )
        || plan.functions.get(function.0 as usize)?.kind != FunctionKind::Pure
    {
        return None;
    }
    let key = equality(plan, relation, *function, arguments)?;
    let QueryArgument::Parameter { id } = key.argument else {
        return None;
    };
    if !q
        .parameters
        .iter()
        .any(|p| p.id == id && p.source == ParameterSource::Caller)
    {
        return None;
    }
    Some((relation, key))
}

// The complete body must compute the equality. A residual condition could
// discard a row after the index has already stopped at the window boundary.
fn equality(
    plan: &ExecutablePlan,
    relation: RelationId,
    function: FunctionId,
    args: &[QueryArgument],
) -> Option<Equality> {
    let body = &plan.functions.get(function.0 as usize)?.body;
    let n = body.parameters.len();
    // A shared value is only calculated once a row reaches the projection.
    if n != args.len() + 1
        || n > 2
        || body.instructions.len() > 7
        || matches!(args, [QueryArgument::Shared { .. }])
    {
        return None;
    }
    let (last, prefix) = body.instructions.split_last()?;
    let result = (n + prefix.len()) as u32;
    if !matches!(body.exit,Exit::Return{value:Some(ValueId(id))} if id==result) {
        return None;
    }
    let (left, right, prefix) = match last.operation {
        Operation::BoolEq { left, right }
            if matches!(prefix.last()?.operation, Operation::Library { .. }) =>
        {
            let [before @ .., less, greater] = prefix else {
                return None;
            };
            let (
                Operation::Library {
                    op: a,
                    arguments,
                    regex: None,
                },
                Operation::Library {
                    op: b,
                    arguments: other,
                    regex: None,
                },
            ) = (&less.operation, &greater.operation)
            else {
                return None;
            };
            if a.0 != BootstrapLibraryOp::StringLess as u32
                || b.0 != BootstrapLibraryOp::StringGreater as u32
                || arguments != other
                || left.0 != result - 2
                || right.0 != result - 1
            {
                return None;
            }
            let [a, b] = arguments.as_slice() else {
                return None;
            };
            (*a, *b, before)
        }
        Operation::IntCompare {
            op: Comparison::Equal,
            left,
            right,
        }
        | Operation::NumberCompare {
            op: Comparison::Equal,
            left,
            right,
        }
        | Operation::BoolEq { left, right }
        | Operation::EnumEq { left, right } => (left, right, prefix),
        _ => return None,
    };
    let mut resolved = None;
    let mut column = None;
    let mut bound = args.first().cloned().map(|arg| (ValueId(0), arg, None));
    for (i, ins) in prefix.iter().enumerate() {
        let id = ValueId((n + i) as u32);
        match ins.operation {
            Operation::RowResolve { relation: r, row }
                if r == relation && row.0 as usize == n - 1 && resolved.is_none() =>
            {
                resolved = Some(id)
            }
            Operation::RowGet { row, field } if Some(row) == resolved && column.is_none() => {
                column = Some((id, field))
            }
            Operation::Constant { constant } if bound.is_none() => {
                bound = Some((id, QueryArgument::Constant { id: constant }, None))
            }
            Operation::RecordGet {
                record: ValueId(0),
                field,
            } if n == 2 && bound.as_ref()?.2.is_none() => {
                bound = Some((id, args[0].clone(), Some(field)))
            }
            _ => return None,
        }
    }
    let (value, argument, member) = bound?;
    let (row, field) = column?;
    let def = plan.relations.get(&relation)?.fields.get(&field)?;
    (!def.ty.optional
        && def.nested_path.is_none()
        && def.ty.requires_integrity.is_none()
        && ((left, right) == (row, value) || (right, left) == (row, value)))
        .then_some(Equality {
            field,
            argument,
            member,
        })
}

/// A necessary condition for a filtering projection to keep a reference.
/// The caller must evaluate the original predicate on every candidate.
#[derive(Clone, Copy)]
pub struct ReferenceLookup {
    pub relation: RelationId,
    pub reference: FieldId,
    pub target: RelationId,
    pub key: FieldId,
    pub parameter: ParameterId,
}

/// Recognizes a numeric equality one required reference away from the
/// scanned row. The caller must prove the scan feeds only this filter.
pub fn reference_lookup(plan: &ExecutablePlan, id: QueryId) -> Option<ReferenceLookup> {
    let query = plan.queries.get(&id)?;
    let [scan, filter, ..] = query.nodes.as_slice() else {
        return None;
    };
    let Operator::Scan { relation } = scan.operator else {
        return None;
    };
    let Operator::Project {
        from,
        sources,
        arguments,
        function,
        filter: true,
        ..
    } = &filter.operator
    else {
        return None;
    };
    let [QueryArgument::Parameter { id: parameter }] = arguments.as_slice() else {
        return None;
    };
    if from.node.0 != 0
        || !sources.is_empty()
        || !query.guards.is_empty()
        || query.row_set_mode != RowSetMode::Strict
        || plan.interface.listing_reads.contains_key(&id)
        || !matches!(
            plan.types.get(scan.row_type.0 as usize)?,
            TypeDef::Reference {
                kind: RefKind::RowRef { .. }
            }
        )
    {
        return None;
    }
    let predicate = plan.functions.get(function.0 as usize)?;
    let body = &predicate.body;
    if predicate.kind != FunctionKind::Pure || body.parameters.len() != 2 {
        return None;
    }
    let [resolve, link, follow, get, test, rest @ ..] = body.instructions.as_slice() else {
        return None;
    };
    let Operation::RowResolve {
        relation: source,
        row: ValueId(1),
    } = resolve.operation
    else {
        return None;
    };
    let Operation::RowGet {
        field: reference,
        row: ValueId(2),
    } = link.operation
    else {
        return None;
    };
    let Operation::RowResolve {
        relation: target,
        row: ValueId(3),
    } = follow.operation
    else {
        return None;
    };
    let Operation::RowGet {
        field: key,
        row: ValueId(4),
    } = get.operation
    else {
        return None;
    };
    let Operation::NumberCompare {
        op: Comparison::Equal,
        left,
        right,
    } = test.operation
    else {
        return None;
    };
    if source != relation || !matches!((left.0, right.0), (0, 5) | (5, 0)) {
        return None;
    }
    // A conjunction may compute anything on a hit. A miss must return
    // the failed comparison directly, without any other observation.
    let result = match rest {
        [] => ValueId(6),
        [step]
            if matches!(&step.operation, Operation::If { condition: ValueId(6), no, .. }
            if no.arguments == [ValueId(6)] && no.body.instructions.is_empty()
                && matches!(no.body.exit, Exit::Yield { value: Some(ValueId(0)) })) =>
        {
            ValueId(7)
        }
        _ => return None,
    };
    if !matches!(body.exit, Exit::Return { value: Some(id) } if id == result) {
        return None;
    }
    let column = |relation, field| {
        let def = plan.relations.get(&relation)?;
        let field = def.fields.get(&field)?;
        (matches!(def.source, RelationSource::Stored)
            && def.scope == Scope::PerSpace
            && field.storage == StorageClass::Column
            && field.nested_path.is_none()
            && !field.ty.optional
            && field.ty.requires_integrity.is_none())
        .then_some(field.ty.ty)
    };
    let TypeDef::Reference {
        kind: RefKind::RowRef { row_type },
    } = plan.types.get(column(relation, reference)?.0 as usize)?
    else {
        return None;
    };
    // The stored reference encodes only an ID. Decoding checks its type,
    // so require that type to determine the target relation uniquely.
    if *row_type != plan.relations.get(&target)?.row_type
        || plan
            .relations
            .iter()
            .any(|(&r, d)| r != target && d.row_type == *row_type)
        || !matches!(
            plan.types.get(column(target, key)?.0 as usize)?,
            TypeDef::Number
        )
    {
        return None;
    }
    Some(ReferenceLookup {
        relation,
        reference,
        target,
        key,
        parameter: *parameter,
    })
}
