//! PLAN-101. What an index proves about a filter, independently of the
//! compiler that picks an index and the reader that consumes its rows.

use super::*;

const ROOM: FieldId = FieldId(1);
const OPEN: FieldId = FieldId(2);
const TAG: FieldId = FieldId(3);
const RANK: FieldId = FieldId(4);
const CALLER: ParameterId = ParameterId(0);

fn items() -> ExecutablePlan {
    let mut plan = query_fixture();
    let fields = &mut plan.relations.get_mut(&RELATION).unwrap().fields;
    for (id, ty) in [(ROOM, STRING), (OPEN, BOOL), (TAG, STRING), (RANK, NUMBER)] {
        let mut column = fields[&FIELD].clone();
        column.ty = field(ty);
        column.ty.optional = id == TAG;
        column.default = None;
        fields.insert(id, column);
    }
    let query = plan.queries.get_mut(&QUERY).unwrap();
    query.nodes.truncate(1);
    query.nodes[0].row_type = ROW_REF;
    query.output = QueryEdge {
        node: NodeId(0),
        row_type: ROW_REF,
    };
    query.parameters.push(Parameter {
        id: CALLER,
        ty: STRING,
        source: ParameterSource::Caller,
    });
    plan
}

/// Builds just the function and query edges the recognition pass reads.
fn expression(
    plan: &mut ExecutablePlan,
    parameters: Vec<TypeId>,
    instructions: Vec<Instruction>,
) -> FunctionId {
    let id = FunctionId(plan.functions.len() as u32);
    let result = instructions.last().unwrap().result.unwrap();
    let signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: parameters.clone(),
        result,
    });
    let mut f = function(signature, parameters, FunctionKind::Pure);
    f.effects.reads.relations.insert(RELATION);
    for step in &instructions {
        if let Operation::RowGet { field, .. } = step.operation {
            f.effects.reads.fields.insert(FieldUse {
                relation: RELATION,
                field,
            });
        }
    }
    f.body.exit = Exit::Return {
        value: Some(ValueId(
            (f.body.parameters.len() + instructions.len() - 1) as u32,
        )),
    };
    f.body.instructions = instructions;
    plan.functions.push(f);
    id
}

fn append(plan: &mut ExecutablePlan, op: impl FnOnce(QueryEdge) -> Operator) {
    let query = plan.queries.get_mut(&QUERY).unwrap();
    let operator = op(query.output.clone());
    query.output.node = NodeId(query.nodes.len() as u32);
    query.nodes.push(QueryNode {
        row_type: ROW_REF,
        operator,
    });
}

fn project(
    plan: &mut ExecutablePlan,
    function: FunctionId,
    arguments: Vec<QueryArgument>,
    filter: bool,
) {
    append(plan, |from| Operator::Project {
        from,
        function,
        arguments,
        sources: vec![],
        filter,
        first: false,
    });
}

fn resolve(row: u32) -> Instruction {
    instruction(
        Some(ROW_REF),
        Operation::RowResolve {
            relation: RELATION,
            row: ValueId(row),
        },
    )
}

fn get(row: u32, field: FieldId, ty: TypeId) -> Instruction {
    instruction(
        Some(ty),
        Operation::RowGet {
            row: ValueId(row),
            field,
        },
    )
}

fn asc(column: OrderColumn) -> OrderKey {
    OrderKey {
        column,
        direction: Direction::Ascending,
    }
}

fn key(field: FieldId) -> OrderKey {
    asc(OrderColumn::Field { field })
}

fn room(plan: &mut ExecutablePlan) {
    let compare = |op: BootstrapLibraryOp| {
        instruction(
            Some(BOOL),
            Operation::Library {
                op: LibraryOpId(op as u32),
                arguments: vec![ValueId(3), ValueId(0)],
                regex: None,
            },
        )
    };
    let id = expression(
        plan,
        vec![STRING, ROW_REF],
        vec![
            resolve(1),
            get(2, ROOM, STRING),
            compare(BootstrapLibraryOp::StringLess),
            compare(BootstrapLibraryOp::StringGreater),
            instruction(
                Some(BOOL),
                Operation::BoolEq {
                    left: ValueId(4),
                    right: ValueId(5),
                },
            ),
        ],
    );
    project(
        plan,
        id,
        vec![QueryArgument::Parameter { id: CALLER }],
        true,
    );
}

#[test]
fn the_declared_room_lookup_and_the_provider_agree_on_the_callers_key() {
    let mut plan = items();
    room(&mut plan);
    let inferred = row_lookup(&plan, QUERY).unwrap();
    let declared = declared_lookup(&plan, QUERY).unwrap();
    let (relation, bound) = member_lookup(&plan, QUERY).unwrap();
    assert_eq!(relation, RELATION);
    assert_eq!(bound.field, ROOM);
    assert_eq!(bound.argument, QueryArgument::Parameter { id: CALLER });
    assert_eq!(inferred.declares_read(&plan, QUERY), Some(true));
    assert_eq!(declared.keys(), inferred.keys());
    assert_eq!(declared.keys(), [key(ROOM), asc(OrderColumn::RowIdentity)]);

    // A second comparison in the same direction is not text equality.
    let f = plan.functions.last_mut().unwrap();
    f.body.instructions[3] = f.body.instructions[2].clone();
    assert!(row_lookup(&plan, QUERY).is_none());
    assert!(declared_lookup(&plan, QUERY).is_none());
    assert!(member_lookup(&plan, QUERY).is_none());
}

#[test]
fn a_compound_key_preserves_predicate_order_and_checks_the_visibility_of_extra_columns() {
    let mut plan = items();
    room(&mut plan);
    let closed = expression(
        &mut plan,
        vec![ROW_REF],
        vec![
            resolve(0),
            get(1, OPEN, BOOL),
            instruction(Some(BOOL), Operation::Not { value: ValueId(2) }),
        ],
    );
    project(&mut plan, closed, vec![], true);
    let tag = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Optional { value: STRING });
    let absent = expression(
        &mut plan,
        vec![ROW_REF],
        vec![
            resolve(0),
            get(1, TAG, tag),
            instruction(Some(BOOL), Operation::OptionalIsSome { value: ValueId(2) }),
            instruction(Some(BOOL), Operation::Not { value: ValueId(3) }),
        ],
    );
    project(&mut plan, absent, vec![], true);
    let read = row_lookup(&plan, QUERY).unwrap();
    assert!(declared_lookup(&plan, QUERY).is_none());
    for (scope, expected) in [
        (Scope::PerSession, None),
        (Scope::PerUser, Some(false)),
        (Scope::PerSpace, Some(false)),
    ] {
        plan.relations.get_mut(&RELATION).unwrap().scope = scope;
        assert_eq!(read.declares_read(&plan, QUERY), expected);
    }
    assert_eq!(read.filter.unconditional, 3);
    assert_eq!(read.filter.tests[1].value, Operand::Flag(false));
    assert_eq!(read.filter.tests[2].value, Operand::Absent);
    assert_eq!(
        read.keys(),
        [
            key(ROOM),
            key(OPEN),
            key(TAG),
            asc(OrderColumn::RowIdentity)
        ]
    );
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    assert!(read.accepts(relation, &read.keys()));
    let mut longer = [
        key(ROOM),
        key(OPEN),
        key(TAG),
        key(RANK),
        asc(OrderColumn::RowIdentity),
    ];
    assert!(read.accepts(relation, &longer));
    relation.fields.get_mut(&RANK).unwrap().floor = Some(POLICY);
    assert!(!read.accepts(relation, &longer));
    longer.swap(0, 1);
    assert!(!read.accepts(relation, &longer[..3]));
    project(&mut plan, closed, vec![], true);
    assert!(row_lookup(&plan, QUERY).is_none());
}

#[test]
fn an_input_between_two_tests_stops_the_unconditional_prefix() {
    let mut plan = items();
    room(&mut plan);
    // enabled && item.open. The false arm yields the condition itself.
    let arm = |arg, ty, instructions: Vec<Instruction>| {
        let yielded = ValueId(instructions.len() as u32);
        Box::new(Arm {
            arguments: vec![ValueId(arg)],
            body: Block {
                parameters: vec![ty],
                result: Some(BOOL),
                instructions,
                exit: Exit::Yield {
                    value: Some(yielded),
                },
            },
        })
    };
    let condition = expression(
        &mut plan,
        vec![BOOL, ROW_REF],
        vec![instruction(
            Some(BOOL),
            Operation::If {
                condition: ValueId(0),
                yes: arm(1, ROW_REF, vec![resolve(0), get(1, OPEN, BOOL)]),
                no: arm(0, BOOL, vec![]),
            },
        )],
    );
    plan.functions[condition.0 as usize]
        .effects
        .reads
        .fields
        .insert(FieldUse {
            relation: RELATION,
            field: OPEN,
        });
    let enabled = ParameterId(1);
    plan.queries
        .get_mut(&QUERY)
        .unwrap()
        .parameters
        .push(Parameter {
            id: enabled,
            ty: BOOL,
            source: ParameterSource::Caller,
        });
    project(
        &mut plan,
        condition,
        vec![QueryArgument::Parameter { id: enabled }],
        true,
    );
    let read = row_lookup(&plan, QUERY).unwrap();
    assert!(read.filter.conditional);
    assert_eq!(read.filter.unconditional, 1);
    assert_eq!(read.filter.tests[1].value, Operand::Flag(true));

    // Even an unused read can contribute a label outside the candidate key.
    plan.functions[condition.0 as usize]
        .effects
        .reads
        .fields
        .insert(FieldUse {
            relation: RELATION,
            field: TAG,
        });
    assert!(row_lookup(&plan, QUERY).is_none());
}

#[test]
fn negative_zero_is_a_bound_but_negating_an_arbitrary_number_is_not_a_literal() {
    let mut plan = items();
    let zero = ConstantId(plan.constants.len() as u32);
    let number = |n| Constant::Value {
        ty: NUMBER,
        value: Literal::Number {
            value: Number::new(n),
        },
    };
    plan.constants.push(number(0.));
    let id = expression(
        &mut plan,
        vec![ROW_REF],
        vec![
            resolve(0),
            get(1, RANK, NUMBER),
            instruction(Some(NUMBER), Operation::Constant { constant: zero }),
            instruction(Some(NUMBER), Operation::NumberNegate { value: ValueId(3) }),
            instruction(
                Some(BOOL),
                Operation::NumberCompare {
                    op: Comparison::Equal,
                    left: ValueId(2),
                    right: ValueId(4),
                },
            ),
        ],
    );
    project(&mut plan, id, vec![], true);
    let read = row_lookup(&plan, QUERY).unwrap();
    assert_eq!(read.filter.tests[0].value, Operand::NegatedZero);
    assert_eq!(read.declares_read(&plan, QUERY), Some(false));
    plan.constants[zero.0 as usize] = number(1.);
    assert!(row_lookup(&plan, QUERY).is_none());
}

#[test]
fn a_map_or_projection_of_matches_cannot_scan_the_list_again() {
    for map in [false, true] {
        let mut plan = items();
        room(&mut plan);
        let id = expression(
            &mut plan,
            vec![ROW_REF],
            vec![resolve(0), get(1, OPEN, BOOL)],
        );
        if map {
            append(&mut plan, |from| Operator::Map {
                from,
                function: id,
                sub_key: None,
            });
        } else {
            project(&mut plan, id, vec![], false);
        }
        let read = row_lookup(&plan, QUERY).unwrap();
        assert_eq!(read.declares_read(&plan, QUERY), Some(map));
        plan.functions[id.0 as usize]
            .body
            .instructions
            .push(instruction(
                Some(BOOL),
                Operation::RowProbe {
                    relation: RELATION,
                    row: ValueId(0),
                    field: OPEN,
                    reason: None,
                },
            ));
        assert_eq!(declared_lookup(&plan, QUERY).is_some(), map);
        assert!(row_lookup(&plan, QUERY).is_none());
    }
}

#[test]
fn a_grouped_window_needs_the_group_index_and_the_same_ranking_inside_and_out() {
    let mut plan = items();
    let group = expression(
        &mut plan,
        vec![ROW_REF],
        vec![resolve(0), get(1, ROOM, STRING)],
    );
    let rank = expression(
        &mut plan,
        vec![ROW_REF, ROW_REF],
        vec![
            resolve(0),
            get(2, RANK, NUMBER),
            resolve(1),
            get(4, RANK, NUMBER),
            instruction(
                Some(NUMBER),
                Operation::NumberArithmetic {
                    op: Arithmetic::Subtract,
                    left: ValueId(3),
                    right: ValueId(5),
                },
            ),
        ],
    );
    append(&mut plan, |from| Operator::FirstRows {
        from,
        key: group,
        compare: Some(rank),
        site: SITE,
    });
    append(&mut plan, |from| Operator::Sort {
        from,
        compare: rank,
    });
    let order = vec![asc(OrderColumn::InputOrder), asc(OrderColumn::RowIdentity)];
    let spec = Window {
        order,
        anchor: WindowAnchor::Slice,
        direction: Direction::Ascending,
        offset: None,
        count: QueryArgument::Constant { id: ConstantId(0) },
    };
    // A comparator that resolves row references cannot sort whole records.
    assert_eq!(numeric_window_sort(&plan, rank, &spec), None);
    append(&mut plan, |from| Operator::Window { from, spec });
    assert!(row_lookup(&plan, QUERY).is_none());
    let sorted = sorted_window_key(RANK, Direction::Ascending);
    let mut keys = vec![key(ROOM)];
    keys.extend(sorted.clone());
    let index = SearchIndexId(9);
    plan.relations
        .get_mut(&RELATION)
        .unwrap()
        .indexes
        .insert(index, IndexDef::Ordered { keys });
    let read = row_lookup(&plan, QUERY).unwrap();
    assert_eq!(read.grouped, Some(index));
    assert_eq!(read.keys(), sorted);
    assert_eq!(declared_lookup(&plan, QUERY).unwrap().keys(), sorted);
    let mut reverse = plan.functions[rank.0 as usize].clone();
    reverse.body.instructions.swap(0, 2);
    let descending = FunctionId(plan.functions.len() as u32);
    plan.functions.push(reverse);
    assert_eq!(
        row_field_sort(&plan, descending),
        Some((RELATION, RANK, Direction::Descending))
    );
    let op = &mut plan.queries.get_mut(&QUERY).unwrap().nodes[2].operator;
    let Operator::Sort { compare, .. } = op else {
        unreachable!()
    };
    *compare = descending;
    assert!(row_lookup(&plan, QUERY).is_none());
}
