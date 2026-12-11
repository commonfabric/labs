//! Reference query results and observations over labeled snapshot rows.

use super::*;

const RIGHT_RELATION: RelationId = RelationId(1);
const RIGHT: FieldId = FieldId(1);
const COUNT: FieldId = FieldId(2);
const SUM: FieldId = FieldId(3);
const AMOUNT: FieldId = FieldId(4);

fn required(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

fn field_reader(
    plan: &mut ExecutablePlan,
    row: TypeId,
    relation: Option<RelationId>,
    field: FieldId,
) -> FunctionId {
    let mut body = Body::new(&[row]);
    let value = body.add(Operation::RowGet { row: v(0), field }, Some(INT));
    let mut effects = EffectSummary::default();
    if let Some(relation) = relation {
        effects.reads.relations.insert(relation);
        effects.reads.fields.insert(FieldUse { relation, field });
    }
    typed_function(
        plan,
        body.finish(ret(value.0)),
        INT,
        &[],
        FunctionKind::Pure,
        effects,
        BTreeSet::new(),
    )
}

fn edge(node: u32, row_type: TypeId) -> QueryEdge {
    QueryEdge {
        node: NodeId(node),
        row_type,
    }
}

fn query_fixture(fixture: &mut Fixture) -> (ExecutablePlan, Vec<HandlerId>) {
    let mut plan = plan();
    let mut right = plan.relations[&RELATION].clone();
    let left = plan.relations.get_mut(&RELATION).unwrap();
    left.fields.get_mut(&FIELD).unwrap().ty = required(INT);
    plan.types[ROW.0 as usize] = TypeDef::Row {
        fields: BTreeMap::from([(FIELD, required(INT))]),
    };
    let left_field = left.fields[&FIELD].clone();
    let right_type = add_type(
        &mut plan,
        TypeDef::Row {
            fields: BTreeMap::from([(RIGHT, required(INT)), (AMOUNT, required(INT))]),
        },
    );
    right.row_type = right_type;
    right.fields = BTreeMap::from([(RIGHT, left_field.clone()), (AMOUNT, left_field)]);
    plan.relations.insert(RIGHT_RELATION, right);
    let joined = add_type(
        &mut plan,
        TypeDef::Row {
            fields: BTreeMap::from([
                (FIELD, required(INT)),
                (RIGHT, required(INT)),
                (AMOUNT, required(INT)),
            ]),
        },
    );
    let grouped = add_type(
        &mut plan,
        TypeDef::Row {
            fields: BTreeMap::from([
                (FIELD, required(INT)),
                (COUNT, required(INT)),
                (SUM, required(INT)),
            ]),
        },
    );

    let zero = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 0 },
    });
    let one = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 1 },
    });

    let mut body = Body::new(&[ROW]);
    let field = body.add(
        Operation::RowGet {
            row: v(0),
            field: FIELD,
        },
        Some(INT),
    );
    let zero_value = body.add(Operation::Constant { constant: zero }, Some(INT));
    let positive = body.add(
        Operation::IntCompare {
            op: Comparison::Greater,
            left: field,
            right: zero_value,
        },
        Some(BOOL),
    );
    let left_read = EffectSummary {
        reads: ReadSummary {
            relations: BTreeSet::from([RELATION]),
            fields: BTreeSet::from([FieldUse {
                relation: RELATION,
                field: FIELD,
            }]),
            ..ReadSummary::default()
        },
        ..EffectSummary::default()
    };
    let predicate = typed_function(
        &mut plan,
        body.finish(ret(positive.0)),
        BOOL,
        &[],
        FunctionKind::Pure,
        left_read.clone(),
        BTreeSet::new(),
    );

    let mut body = Body::new(&[ROW]);
    let value = body.add(
        Operation::RowGet {
            row: v(0),
            field: FIELD,
        },
        Some(INT),
    );
    let projected = body.add(
        Operation::RecordNew {
            fields: vec![RecordEntry {
                field: FIELD.0,
                value,
            }],
        },
        Some(ROW),
    );
    let project = typed_function(
        &mut plan,
        body.finish(ret(projected.0)),
        ROW,
        &[],
        FunctionKind::Pure,
        left_read,
        BTreeSet::new(),
    );
    let left_key = field_reader(&mut plan, ROW, Some(RELATION), FIELD);
    let group = field_reader(&mut plan, joined, None, FIELD);
    let amount = field_reader(&mut plan, joined, None, AMOUNT);
    let mut nodes = Vec::new();
    for (row_type, operator) in [
        (ROW, Operator::Scan { relation: RELATION }),
        (
            right_type,
            Operator::Scan {
                relation: RIGHT_RELATION,
            },
        ),
        (
            ROW,
            Operator::Filter {
                from: edge(0, ROW),
                predicate,
            },
        ),
        (
            ROW,
            Operator::Map {
                from: edge(2, ROW),
                function: project,
                sub_key: None,
            },
        ),
        (
            joined,
            Operator::Join {
                left: edge(3, ROW),
                right: edge(1, right_type),
                on: vec![JoinKey {
                    left: FIELD,
                    right: RIGHT,
                }],
                kind: JoinKind::Inner,
                site: SiteId([1; 32]),
            },
        ),
        (
            grouped,
            Operator::Group {
                from: edge(4, joined),
                key: group,
                aggregates: BTreeMap::from([
                    (
                        COUNT,
                        Aggregate {
                            kind: AggregateKind::Count,
                            value: None,
                            predicate: None,
                            empty: None,
                        },
                    ),
                    (
                        SUM,
                        Aggregate {
                            kind: AggregateKind::Sum,
                            value: Some(amount),
                            predicate: None,
                            empty: Some(zero),
                        },
                    ),
                ]),
                site: SiteId([2; 32]),
            },
        ),
        (
            grouped,
            Operator::Window {
                from: edge(5, grouped),
                spec: Window {
                    order: vec![
                        OrderKey {
                            column: OrderColumn::Field { field: COUNT },
                            direction: Direction::Descending,
                        },
                        OrderKey {
                            column: OrderColumn::RowIdentity,
                            direction: Direction::Ascending,
                        },
                    ],
                    anchor: WindowAnchor::Start,
                    direction: Direction::Ascending,
                    offset: None,
                    count: QueryArgument::Constant { id: one },
                },
            },
        ),
        (
            ROW,
            Operator::Distinct {
                from: edge(3, ROW),
                key: left_key,
                site: SiteId([3; 32]),
            },
        ),
        (
            ROW,
            Operator::Map {
                from: edge(0, ROW),
                function: project,
                sub_key: None,
            },
        ),
        (
            ROW,
            Operator::Window {
                from: edge(0, ROW),
                spec: Window {
                    order: vec![
                        OrderKey {
                            column: OrderColumn::Field { field: FIELD },
                            direction: Direction::Ascending,
                        },
                        OrderKey {
                            column: OrderColumn::RowIdentity,
                            direction: Direction::Ascending,
                        },
                    ],
                    anchor: WindowAnchor::End,
                    direction: Direction::Descending,
                    offset: Some(QueryArgument::Constant { id: one }),
                    count: QueryArgument::Constant { id: one },
                },
            },
        ),
    ] {
        nodes.push(QueryNode { row_type, operator });
    }
    let mut handlers = Vec::new();
    for index in 0..nodes.len() {
        let query = QueryId(index as u32);
        let row_type = nodes[index].row_type;
        plan.queries.insert(
            query,
            QueryDef {
                parameters: vec![],
                nodes: nodes[..=index].to_vec(),
                output: edge(index as u32, row_type),
                viewer_dependent: false,
                inputs: BTreeSet::from([
                    ViewInput::Relation { relation: RELATION },
                    ViewInput::Relation {
                        relation: RIGHT_RELATION,
                    },
                ]),
                identity: ElementIdentity::Untraced,
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: vec![],
            },
        );
        let result_type = add_type(&mut plan, TypeDef::Array { element: row_type });
        let mut body = Body::new(&[ROW]);
        let result = body.add(
            Operation::Query {
                query,
                arguments: vec![],
                cardinality: Cardinality::Many,
            },
            Some(result_type),
        );
        let effects = EffectSummary {
            reads: ReadSummary {
                queries: BTreeSet::from([query]),
                ..ReadSummary::default()
            },
            ..EffectSummary::default()
        };
        let function = typed_function(
            &mut plan,
            body.finish(ret(result.0)),
            result_type,
            &[],
            FunctionKind::Handler,
            effects,
            BTreeSet::new(),
        );
        handlers.push(typed_handler(&mut plan, function, result_type));
    }

    fixture.world.rows.clear();
    fixture
        .world
        .existence
        .insert(RIGHT_RELATION, fixture.public.clone());
    fixture
        .world
        .field_labels
        .insert((RIGHT_RELATION, RIGHT), fixture.public.clone());
    fixture
        .world
        .field_labels
        .insert((RIGHT_RELATION, AMOUNT), fixture.public.clone());
    for (relation, column, values) in [
        (RELATION, FIELD, &[1, 2, -1, 2][..]),
        (RIGHT_RELATION, RIGHT, &[2, 1][..]),
    ] {
        for (index, &value) in values.iter().enumerate() {
            let row = RowKey {
                relation,
                id: mint(
                    &fixture.identity,
                    &Cause::Created {
                        ingress: 3,
                        site: SiteId([0; 32]),
                        ordinal: index as u64,
                    },
                ),
            };
            fixture
                .world
                .row_order
                .insert(row.clone(), (index as u64, fixture.public.clone()));
            let mut fields = BTreeMap::from([(column, fixture.public(Value::Int(value)))]);
            if relation == RIGHT_RELATION {
                fields.insert(AMOUNT, fixture.public(Value::Int(value)));
            }
            fixture.world.rows.insert(
                row,
                Row {
                    existence: fixture.public.clone(),
                    fields,
                },
            );
        }
    }
    assert!(encode_executable(&plan).is_ok());
    (plan, handlers)
}

fn read(fixture: &mut Fixture, plan: &ExecutablePlan, handler: HandlerId) -> Run {
    fixture.run(
        plan,
        handler,
        vec![fixture.public(Value::Record(BTreeMap::new()))],
        4096,
    )
}

fn records(run: &Run) -> Vec<&BTreeMap<u32, Datum>> {
    let datum = run.result.as_ref().unwrap();
    let Value::Array(rows) = &*datum.value else {
        panic!("expected a row set")
    };
    rows.iter()
        .map(|row| match &*row.value {
            Value::Record(fields) => fields,
            _ => panic!("expected a row"),
        })
        .collect()
}

fn integers(run: &Run, field: FieldId) -> Vec<i64> {
    records(run)
        .into_iter()
        .map(|row| match &*row[&field.0].value {
            Value::Int(number) => *number,
            _ => panic!("expected an integer field"),
        })
        .collect()
}

#[test]
fn a_query_recomputes_filter_map_join_group_window_and_distinct() {
    let mut fixture = Fixture::new();
    let (plan, handlers) = query_fixture(&mut fixture);
    assert_eq!(
        integers(&read(&mut fixture, &plan, handlers[0]), FIELD),
        [1, 2, -1, 2]
    );
    assert_eq!(
        integers(&read(&mut fixture, &plan, handlers[3]), FIELD),
        [1, 2, 2]
    );
    assert_eq!(
        integers(&read(&mut fixture, &plan, handlers[4]), RIGHT),
        [1, 2, 2]
    );
    let groups = read(&mut fixture, &plan, handlers[5]);
    assert_eq!(integers(&groups, FIELD), [1, 2]);
    assert_eq!(integers(&groups, COUNT), [1, 2]);
    assert_eq!(integers(&groups, SUM), [1, 4]);
    let window = read(&mut fixture, &plan, handlers[6]);
    assert_eq!(integers(&window, FIELD), [2]);
    assert_eq!(integers(&window, SUM), [4]);
    assert_eq!(
        integers(&read(&mut fixture, &plan, handlers[7]), FIELD),
        [1, 2]
    );
    assert_eq!(
        integers(&read(&mut fixture, &plan, handlers[9]), FIELD),
        [2]
    );
}

#[test]
fn hidden_query_contributors_protect_membership_order_and_aggregates() {
    let mut fixture = Fixture::new();
    let (plan, handlers) = query_fixture(&mut fixture);
    let target = fixture
        .world
        .row_order
        .iter()
        .find(|(key, order)| key.relation == RELATION && order.0 == 3)
        .unwrap()
        .0
        .clone();
    for (index, field, expected) in [
        (2, FIELD, [vec![1, 2], vec![1, 2, 3]]),
        (4, RIGHT, [vec![1, 2], vec![1, 2]]),
        (5, COUNT, [vec![1, 1], vec![1, 1]]),
        (7, FIELD, [vec![1, 2], vec![1, 2, 3]]),
        (9, FIELD, [vec![1], vec![2]]),
    ] {
        let mut views = Vec::new();
        for (value, expected) in [-2, 3].into_iter().zip(expected) {
            let value = fixture.hidden(Value::Int(value));
            fixture
                .world
                .rows
                .get_mut(&target)
                .unwrap()
                .fields
                .insert(FIELD, value);
            let run = read(&mut fixture, &plan, handlers[index]);
            assert_eq!(integers(&run, field), expected, "operator {index}");
            assert_eq!(run.result.as_ref().unwrap().label, fixture.secret);
            let view = fixture.view(&run);
            assert_eq!(view.outcome, Visible::Refused);
            views.push(view);
        }
        assert_eq!(views[0], views[1], "operator {index}");
    }
}

#[test]
fn a_projection_keeps_a_hidden_value_separate_from_public_membership() {
    let mut fixture = Fixture::new();
    let (plan, handlers) = query_fixture(&mut fixture);
    let target = fixture
        .world
        .row_order
        .iter()
        .find(|(key, order)| key.relation == RELATION && order.0 == 0)
        .unwrap()
        .0
        .clone();
    let mut views = Vec::new();
    for number in [4, 5] {
        let value = fixture.hidden(Value::Int(number));
        fixture
            .world
            .rows
            .get_mut(&target)
            .unwrap()
            .fields
            .insert(FIELD, value);
        let run = read(&mut fixture, &plan, handlers[8]);
        assert_eq!(run.result.as_ref().unwrap().label, fixture.public);
        assert_eq!(records(&run)[0][&FIELD.0].label, fixture.secret);
        let view = fixture.view(&run);
        assert!(matches!(view.outcome, Visible::Readable(Ok(_))));
        views.push(view);
    }
    assert_eq!(views[0], views[1]);
}

#[test]
fn an_aggregate_observes_values_from_its_contributing_rows() {
    let mut fixture = Fixture::new();
    let (plan, handlers) = query_fixture(&mut fixture);
    let target = fixture
        .world
        .row_order
        .iter()
        .find(|(key, order)| key.relation == RIGHT_RELATION && order.0 == 0)
        .unwrap()
        .0
        .clone();
    let mut views = Vec::new();
    for amount in [10, 30] {
        let value = fixture.hidden(Value::Int(amount));
        fixture
            .world
            .rows
            .get_mut(&target)
            .unwrap()
            .fields
            .insert(AMOUNT, value);
        let joined = read(&mut fixture, &plan, handlers[4]);
        assert_eq!(joined.result.as_ref().unwrap().label, fixture.public);
        let grouped = read(&mut fixture, &plan, handlers[5]);
        assert_eq!(integers(&grouped, COUNT), [1, 2]);
        assert_eq!(integers(&grouped, SUM), [1, 2 * amount]);
        assert_eq!(records(&grouped)[1][&SUM.0].label, fixture.secret);
        let view = fixture.view(&grouped);
        assert_eq!(view.outcome, Visible::Refused);
        views.push(view);
    }
    assert_eq!(views[0], views[1]);
}

#[test]
fn a_window_seeks_from_the_full_cursor_key_after_the_anchor_row_is_removed() {
    let mut fixture = Fixture::new();
    let (mut plan, handlers) = query_fixture(&mut fixture);
    let anchor = fixture
        .world
        .row_order
        .iter()
        .find(|(key, order)| key.relation == RELATION && order.0 == 1)
        .unwrap()
        .0
        .clone();
    fixture.world.rows.remove(&anchor);
    fixture.world.row_order.remove(&anchor);
    let cursor = Bytes(vec![4]);
    fixture.world.cursors.insert(
        cursor.clone(),
        QueryCursor {
            fields: BTreeMap::from([(FIELD, fixture.public(Value::Int(2)))]),
            input_order: 1,
            id: anchor.id,
        },
    );
    let opaque = add_type(&mut plan, TypeDef::Opaque);
    let constant = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: opaque,
        value: Literal::Opaque { value: cursor },
    });
    let Operator::Window { spec, .. } =
        &mut plan.queries.get_mut(&QueryId(9)).unwrap().nodes[9].operator
    else {
        panic!("expected a window")
    };
    spec.anchor = WindowAnchor::Cursor {
        value: QueryArgument::Constant { id: constant },
    };
    spec.direction = Direction::Ascending;
    spec.offset = None;
    let result = read(&mut fixture, &plan, handlers[9]);
    assert_eq!(integers(&result, FIELD), [2]);
}

#[test]
fn stored_occurrence_order_contributes_to_scan_order() {
    let mut fixture = Fixture::new();
    let (plan, handlers) = query_fixture(&mut fixture);
    let target = fixture
        .world
        .row_order
        .iter()
        .find(|(key, order)| key.relation == RELATION && order.0 == 0)
        .unwrap()
        .0
        .clone();
    let mut views = Vec::new();
    for (position, expected) in [(0, [1, 2, -1, 2]), (4, [2, -1, 2, 1])] {
        fixture
            .world
            .row_order
            .insert(target.clone(), (position, fixture.secret.clone()));
        let run = read(&mut fixture, &plan, handlers[0]);
        assert_eq!(integers(&run, FIELD), expected);
        let view = fixture.view(&run);
        assert_eq!(view.outcome, Visible::Refused);
        views.push(view);
    }
    assert_eq!(views[0], views[1]);
}
