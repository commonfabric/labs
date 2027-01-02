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
    let TypeDef::Row { fields } = &plan.types[row.0 as usize] else {
        panic!("expected a row")
    };
    let ty = fields[&field].ty;
    let mut body = Body::new(&[row]);
    let value = body.add(Operation::RowGet { row: v(0), field }, Some(ty));
    let mut effects = EffectSummary::default();
    if let Some(relation) = relation {
        effects.reads.relations.insert(relation);
        effects.reads.fields.insert(FieldUse { relation, field });
    }
    typed_function(
        plan,
        body.finish(ret(value.0)),
        ty,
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
    let event = add_type(
        &mut plan,
        TypeDef::Row {
            fields: BTreeMap::new(),
        },
    );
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
        let mut body = Body::new(&[event]);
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
    let mut distinct = integers(&read(&mut fixture, &plan, handlers[7]), FIELD);
    distinct.sort_unstable();
    assert_eq!(distinct, [1, 2]);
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
            let mut actual = integers(&run, field);
            if index == 7 {
                actual.sort_unstable();
            }
            assert_eq!(actual, expected, "operator {index}");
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

/// Evaluates a query on its own, where each row keeps its own label.
fn evaluate(fixture: &mut Fixture, plan: &ExecutablePlan, query: QueryId, fuel: u64) -> Run {
    let library = BTreeMap::new();
    let environment = Environment {
        origin: Default::default(),
        delegate: None,
        world: &fixture.world,
        clearance: &fixture.reader,
        reader: None,
        library: &library,
        identity: &fixture.identity,
        ingress: 1,
    };
    interpret_query(plan, query, vec![], &environment, &mut fixture.labels, fuel).unwrap()
}

/// Gives the first left row a hidden number, which decides whether the filter
/// keeps the row.
fn hide_first(fixture: &mut Fixture, number: i64) {
    let mut order = fixture.world.row_order.iter();
    let first = order.find(|(key, order)| key.relation == RELATION && order.0 == 0);
    let key = first.unwrap().0.clone();
    let value = fixture.hidden(Value::Int(number));
    let row = fixture.world.rows.get_mut(&key).unwrap();
    row.fields.insert(FIELD, value);
}

// T-LABEL-44
#[test]
fn a_query_gives_each_row_the_label_of_its_own_reads() {
    let mut fixture = Fixture::new();
    let (mut plan, _) = query_fixture(&mut fixture);
    let Operator::Filter { predicate, .. } = plan.queries[&QueryId(2)].nodes[2].operator else {
        panic!("expected a filter")
    };
    let mut projections = vec![];
    for first in [false, true] {
        let id = QueryId(plan.queries.len() as u32);
        let mut query = plan.queries[&QueryId(2)].clone();
        let project = Operator::Project {
            from: edge(2, ROW),
            sources: vec![],
            arguments: vec![],
            function: predicate,
            filter: true,
            first,
        };
        query.nodes.push(QueryNode {
            row_type: ROW,
            operator: project,
        });
        query.output = edge(3, ROW);
        plan.queries.insert(id, query);
        projections.push(id);
    }
    assert!(encode_executable(&plan).is_ok());
    // Which rows are secret when the filter keeps the first row, and when it
    // rejects it. The label of the whole result is the join of all rows read.
    let own = [vec![true, false, false], vec![false, false]];
    for (query, expected) in [
        (QueryId(2), own.clone()),
        (QueryId(3), own.clone()),
        (projections[0], own),
        // A later row depends on the rows before it.
        (projections[1], [vec![true], vec![true]]),
        // These steps look at all rows at once.
        (QueryId(4), [vec![true; 2], vec![true; 2]]),
        (QueryId(5), [vec![true], vec![true]]),
        (QueryId(9), [vec![true], vec![true]]),
    ] {
        for (number, expected) in [5, -5].into_iter().zip(expected) {
            hide_first(&mut fixture, number);
            let result = evaluate(&mut fixture, &plan, query, 4096).result.unwrap();
            let Value::Array(rows) = &*result.value else {
                panic!("expected a row set")
            };
            let secret = |row: &Datum| row.label == fixture.secret;
            let found: Vec<_> = rows.iter().map(secret).collect();
            assert_eq!(found, expected, "{query:?} with {number}");
            assert_eq!(result.label, fixture.secret, "{query:?} with {number}");
        }
    }
}

/// Adds what a function reads of all left rows, given as `rows`: the number of
/// the first row, and how many rows there are.
fn summarize(body: &mut Body, index: ConstantId, rows: ValueId) -> [ValueId; 2] {
    let index = body.add(Operation::Constant { constant: index }, Some(NUMBER));
    let get = Operation::ArrayGet {
        array: rows,
        index,
        out_of_range: OutOfRange::Fault,
    };
    let row = body.add(get, Some(ROW));
    let first = body.add(Operation::RowGet { row, field: FIELD }, Some(INT));
    let count = body.add(Operation::ArrayLen { array: rows }, Some(INT));
    [first, count]
}

fn demand_rule(plan: &mut ExecutablePlan) -> RuleId {
    let rule = RuleId(0);
    plan.rules.insert(
        rule,
        RuleDef {
            query: QueryId(2),
            trigger: RuleTrigger::Demand { view: ViewId(0) },
            handler: HandlerId(0),
            principal: RulePrincipal::InstalledBy,
            mode: RuleMode::LatestState,
            budget: RuleBudget {
                fuel: 100,
                effects: 1,
                interval_seconds: 1,
            },
        },
    );
    rule
}

#[test]
fn a_request_for_an_embedding_reads_the_service_answer_and_its_label() {
    let mut fixture = Fixture::new();
    let (mut plan, _) = query_fixture(&mut fixture);
    let rule = demand_rule(&mut plan);
    let bytes = add_type(&mut plan, TypeDef::Bytes);
    plan.queries.get_mut(&QueryId(2)).unwrap().parameters = [TEXT, bytes]
        .into_iter()
        .enumerate()
        .map(|(i, ty)| Parameter {
            id: ParameterId(i as u32),
            ty,
            source: ParameterSource::Caller,
        })
        .collect();
    let mut body = Body::new(&[TEXT]);
    let asked = body.add(
        Operation::Request {
            rule,
            arguments: vec![v(0)],
            owner: None,
        },
        Some(ROW),
    );
    let main = handler(&mut plan, body.finish(ret(asked.0)), &[]);
    for sink in ["pending", "failed", "embedder"] {
        plan.effects.insert(
            EffectId(rule.0),
            EffectDef {
                sink: text(sink),
                request: FunctionId(0),
                response: ROW,
                repeatable: true,
                receiver: HandlerId(0),
                request_label: LabelExpr::Dynamic,
            },
        );
        fixture.world.embeddings.insert(
            sink.into(),
            EmbeddingBinding {
                model: [1; 32],
                dimension: 2,
                recipient: Recipient::Service,
                response: fixture.secret.clone(),
            },
        );
        let input = fixture.public(Value::Text(text("query")));
        let result = fixture.run(&plan, main, vec![input], 256).result.unwrap();
        let Value::Record(fields) = &*result.value else {
            panic!()
        };
        assert_eq!(*fields[&1].value, Value::Bool(sink == "pending"));
        assert_eq!(fields[&1].label, fixture.secret);
        match sink {
            "pending" => assert_eq!(fields.len(), 1),
            "failed" => assert_eq!(*fields[&0].value, Value::Text(text("unavailable"))),
            _ => {
                assert_eq!(fields[&2].label, fixture.secret);
                assert!(
                    matches!(&*fields[&2].value, Value::Vector { components, .. } if components.len() == 2)
                );
            }
        }
    }
}

// T-EFFECT-23
/// No response is stored for the reference, so each request is pending. What
/// the request holds decides which one it is.
#[test]
fn a_request_is_pending_with_the_label_of_everything_that_it_holds() {
    let mut fixture = Fixture::new();
    let (mut plan, _) = query_fixture(&mut fixture);
    let rule = demand_rule(&mut plan);
    let pending = FieldType {
        ty: BOOL,
        optional: false,
        requires_integrity: None,
    };
    let reply = add_type(
        &mut plan,
        TypeDef::Record {
            fields: BTreeMap::from([(1, pending)]),
        },
    );
    let mut body = Body::new(&[ROW]);
    let asked = body.add(
        Operation::Request {
            rule,
            arguments: vec![],
            owner: Some(v(0)),
        },
        Some(reply),
    );
    let function = typed_function(
        &mut plan,
        body.finish(ret(asked.0)),
        reply,
        &[],
        FunctionKind::Pure,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    let mut query = plan.queries[&QueryId(2)].clone();
    query.nodes.truncate(1);
    query.nodes.push(QueryNode {
        row_type: reply,
        operator: Operator::Map {
            from: edge(0, ROW),
            function,
            sub_key: None,
        },
    });
    query.output = edge(1, reply);
    let asks = QueryId(plan.queries.len() as u32);
    plan.queries.insert(asks, query);

    let mut labels = vec![];
    for hidden in [false, true] {
        if hidden {
            hide_first(&mut fixture, 5);
        }
        let run = evaluate(&mut fixture, &plan, asks, 4096);
        let result = run.result.unwrap();
        let Value::Array(rows) = &*result.value else {
            panic!("expected a row set")
        };
        for row in rows.iter() {
            let Value::Record(fields) = &*row.value else {
                panic!("expected a reply")
            };
            assert_eq!(fields.keys().copied().collect::<Vec<_>>(), [1]);
            assert_eq!(*fields[&1].value, Value::Bool(true));
            labels.push((hidden, row.label == fixture.secret));
        }
    }
    // The request reads all rows, so one hidden number hides each of them.
    assert!(!labels.is_empty());
    assert!(labels.iter().all(|(hidden, secret)| hidden == secret));
}

fn new_record(body: &mut Body, ty: TypeId, fields: &[(FieldId, ValueId)]) -> ValueId {
    let field = |&(field, value): &(FieldId, ValueId)| RecordEntry {
        field: field.0,
        value,
    };
    let fields = fields.iter().map(field).collect();
    body.add(Operation::RecordNew { fields }, Some(ty))
}

/// Adds a query over the left rows. Each row shows its own number beside what
/// `summarize` reads. The arguments decide where the function gets that from.
fn summarized(
    plan: &mut ExecutablePlan,
    row_type: TypeId,
    function: FunctionId,
    arguments: Vec<QueryArgument>,
) -> QueryId {
    let id = QueryId(plan.queries.len() as u32);
    let mut query = plan.queries[&QueryId(2)].clone();
    let output = query.nodes.len() as u32;
    query.nodes.push(QueryNode {
        row_type,
        operator: Operator::Project {
            from: edge(0, ROW),
            sources: vec![edge(0, ROW)],
            arguments,
            function,
            filter: false,
            first: false,
        },
    });
    query.output = edge(output, row_type);
    plan.queries.insert(id, query);
    id
}

/// A count reads how many rows there are and none of their values. A hidden
/// number hides it only if a filter has read the number.
#[test]
fn a_query_counts_its_rows() {
    let mut fixture = Fixture::new();
    let (mut plan, _) = query_fixture(&mut fixture);
    let rows = add_type(&mut plan, TypeDef::Array { element: ROW });
    let mut body = Body::new(&[rows]);
    let count = body.add(Operation::ArrayLen { array: v(0) }, Some(INT));
    let record = new_record(&mut body, ROW, &[(FIELD, count)]);
    let elements = vec![record];
    let counted = body.add(Operation::ArrayNew { elements }, Some(rows));
    let function = typed_function(
        &mut plan,
        body.finish(ret(counted.0)),
        rows,
        &[],
        FunctionKind::Pure,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    // The rows of the first scan, and those that the filter keeps.
    let mut queries = vec![];
    for (node, expected) in [(0, 4), (2, 3)] {
        let sources = vec![edge(node, ROW)];
        let apply = Operator::Apply {
            sources: sources.clone(),
            function,
        };
        let with_arguments = Operator::ApplyWithArguments {
            sources,
            arguments: vec![],
            function,
            site: SiteId([7; 32]),
        };
        for operator in [apply, with_arguments] {
            let id = QueryId(plan.queries.len() as u32);
            let mut query = plan.queries[&QueryId(2)].clone();
            query.nodes.truncate(node as usize + 1);
            query.nodes.push(QueryNode {
                row_type: ROW,
                operator,
            });
            query.output = edge(node + 1, ROW);
            plan.queries.insert(id, query);
            queries.push((id, node == 2, expected));
        }
    }
    for hidden in [false, true] {
        if hidden {
            hide_first(&mut fixture, 5);
        }
        for &(query, filtered, expected) in &queries {
            let run = evaluate(&mut fixture, &plan, query, 4096);
            assert_eq!(integers(&run, FIELD), [expected]);
            let label = run.result.unwrap().label;
            assert_eq!(label == fixture.secret, hidden && filtered, "{query:?}");
        }
    }
}

#[test]
fn a_shared_value_equals_the_value_that_a_row_calculates() {
    let mut fixture = Fixture::new();
    let (mut plan, _) = query_fixture(&mut fixture);
    let pure = |plan: &mut ExecutablePlan, body: Body, value: ValueId, result| {
        let body = body.finish(ret(value.0));
        let kind = FunctionKind::Pure;
        let effects = EffectSummary::default();
        typed_function(plan, body, result, &[], kind, effects, BTreeSet::new())
    };
    let index = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: NUMBER,
        value: Literal::Number {
            value: Number::new(0.0),
        },
    });
    let rows = add_type(&mut plan, TypeDef::Array { element: ROW });
    let fields = [FIELD, COUNT, AMOUNT].map(|field| (field, required(INT)));
    let row_type = TypeDef::Row {
        fields: fields.into(),
    };
    let row_type = add_type(&mut plan, row_type);

    // Each row calculates the values itself.
    let mut body = Body::new(&[rows, ROW]);
    let [first, count] = summarize(&mut body, index, v(0));
    let get = |row| Operation::RowGet { row, field: FIELD };
    let own = body.add(get(v(1)), Some(INT));
    let fields = [(FIELD, first), (COUNT, count), (AMOUNT, own)];
    let record = new_record(&mut body, row_type, &fields);
    let function = pure(&mut plan, body, record, row_type);
    let repeated = summarized(&mut plan, row_type, function, vec![]);

    // One function calculates them, and each row receives them.
    let mut body = Body::new(&[rows]);
    let [first, count] = summarize(&mut body, index, v(0));
    let fields = [(FIELD, first), (COUNT, count)];
    let record = new_record(&mut body, row_type, &fields);
    let function = pure(&mut plan, body, record, row_type);
    let field = |field: FieldId| QueryArgument::Shared {
        function,
        field: field.0,
    };
    let mut body = Body::new(&[rows, INT, INT, ROW]);
    let own = body.add(get(v(3)), Some(INT));
    let fields = [(FIELD, v(1)), (COUNT, v(2)), (AMOUNT, own)];
    let record = new_record(&mut body, row_type, &fields);
    let row = pure(&mut plan, body, record, row_type);
    let shared = summarized(&mut plan, row_type, row, vec![field(FIELD), field(COUNT)]);

    hide_first(&mut fixture, 5);
    let mut results = [repeated, shared].map(|query| {
        let result = evaluate(&mut fixture, &plan, query, 4096).result.unwrap();
        let Value::Array(rows) = &*result.value else {
            panic!("expected a row set")
        };
        let rows = rows.iter().map(|row| {
            let Value::Record(fields) = &*row.value else {
                panic!("expected a record")
            };
            fields.clone()
        });
        rows.collect::<Vec<_>>()
    });
    let [repeated, shared] = &mut results;
    assert_eq!(shared, repeated);
    assert!(shared.len() > 1);
    for row in shared {
        assert_eq!(*row[&FIELD.0].value, Value::Int(5));
        assert_eq!(row[&FIELD.0].label, fixture.secret);
    }

    // The interpreter refuses what the verifier does not let through.
    let mut body = Body::new(&[rows]);
    let [first, _] = summarize(&mut body, index, v(0));
    let number = pure(&mut plan, body, first, INT);
    let not_a_record = QueryArgument::Shared {
        function: number,
        field: 0,
    };
    let constant = QueryArgument::Constant { id: ConstantId(0) };
    for arguments in [
        vec![field(FIELD), field(FieldId(99))],
        vec![field(FIELD), constant],
        vec![not_a_record],
    ] {
        let query = summarized(&mut plan, row_type, row, arguments);
        let result = evaluate(&mut fixture, &plan, query, 4096).result;
        assert_eq!(result.unwrap_err().fault, RunFault::InvalidPlan);
    }
    let window = plan.queries.get_mut(&QueryId(9)).unwrap();
    let Operator::Window { spec, .. } = &mut window.nodes[9].operator else {
        panic!("expected a window")
    };
    spec.count = field(FIELD);
    let result = evaluate(&mut fixture, &plan, QueryId(9), 4096).result;
    assert_eq!(result.unwrap_err().fault, RunFault::InvalidPlan);
}

#[test]
fn a_query_that_stops_has_the_label_of_the_rows_read_before() {
    let mut fixture = Fixture::new();
    let (plan, _) = query_fixture(&mut fixture);
    hide_first(&mut fixture, 5);
    // The hidden number decided which rows the filter passes on, so a fault in
    // the projection that follows is secret for the public rows as well.
    let filtered = evaluate(&mut fixture, &plan, QueryId(2), 4096).fuel_used;
    let projected = evaluate(&mut fixture, &plan, QueryId(3), 4096).fuel_used;
    assert!(filtered < projected);
    for fuel in filtered..projected {
        let error = evaluate(&mut fixture, &plan, QueryId(3), fuel).result;
        let error = error.unwrap_err();
        assert_eq!(error.fault, RunFault::FuelExhausted);
        assert_eq!(error.label, fixture.secret, "{fuel} of {projected}");
    }
}

fn authored_by(labels: &mut LabelDictionary, sender: &str) -> TimedLabel {
    labels
        .intern(Label {
            integrity: vec![IntegrityAtom::AuthoredBy {
                sender: sender.into(),
                message_id: None,
            }],
            ..Default::default()
        })
        .unwrap()
}

/// The minimum has one writer, and the maximum has two. The second copy of
/// the maximum must count even if the first copy is the first row of the group.
#[test]
fn extrema_keep_what_the_matching_values_have_in_common() {
    for ty in [INT, NUMBER] {
        let mut fixture = Fixture::new();
        let (mut plan, _) = query_fixture(&mut fixture);
        let alice = authored_by(&mut fixture.labels, "alice");
        let bob = authored_by(&mut fixture.labels, "bob");
        let value = |n: i64| {
            if ty == INT {
                Value::Int(n)
            } else {
                Value::Number(Number::new(n as f64))
            }
        };
        let ordered = fixture
            .world
            .rows
            .iter_mut()
            .filter(|(key, _)| key.relation == RELATION);
        for ((_, row), (n, label)) in
            ordered.zip([(2, &alice), (1, &alice), (2, &bob), (1, &alice)])
        {
            row.fields
                .insert(FIELD, Datum::new(value(n), label.clone()));
        }

        plan.relations
            .get_mut(&RELATION)
            .unwrap()
            .fields
            .get_mut(&FIELD)
            .unwrap()
            .ty = required(ty);
        plan.types[ROW.0 as usize] = TypeDef::Row {
            fields: [(FIELD, required(ty))].into(),
        };
        let measure = field_reader(&mut plan, ROW, Some(RELATION), FIELD);
        let mut body = Body::new(&[ROW]);
        let zero = ConstantId(plan.constants.len() as u32);
        plan.constants.push(Constant::Value {
            ty: INT,
            value: Literal::Int { value: 0 },
        });
        let key = body.add(Operation::Constant { constant: zero }, Some(INT));
        let key = typed_function(
            &mut plan,
            body.finish(ret(key.0)),
            INT,
            &[],
            FunctionKind::Pure,
            EffectSummary::default(),
            BTreeSet::new(),
        );
        let (low, high) = (FieldId(1), FieldId(2));
        let row_type = add_type(
            &mut plan,
            TypeDef::Row {
                fields: [
                    (FIELD, required(INT)),
                    (low, required(ty)),
                    (high, required(ty)),
                ]
                .into(),
            },
        );
        let pick = |kind| Aggregate {
            kind,
            value: Some(measure),
            predicate: None,
            empty: None,
        };
        let query = plan.queries.get_mut(&QueryId(0)).unwrap();
        query.nodes.push(QueryNode {
            row_type,
            operator: Operator::Group {
                from: edge(0, ROW),
                key,
                aggregates: [
                    (low, pick(AggregateKind::Min)),
                    (high, pick(AggregateKind::Max)),
                ]
                .into(),
                site: SiteId([2; 32]),
            },
        });
        query.output = edge(1, row_type);
        let result = evaluate(&mut fixture, &plan, QueryId(0), 4096);
        let rows = records(&result);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][&low.0], Datum::new(value(1), alice));
        assert_eq!(rows[0][&high.0], fixture.public(value(2)));
    }
}

/// A scalar distinct key is returned in first occurrence order. A key that
/// two people supplied loses the first person's evidence.
#[test]
fn distinct_scalar_choices_keep_only_their_common_evidence() {
    let mut fixture = Fixture::new();
    let (mut plan, _) = query_fixture(&mut fixture);
    let mark = authored_by(&mut fixture.labels, "alice");
    let other = authored_by(&mut fixture.labels, "bob");
    for (key, row) in &mut fixture.world.rows {
        if key.relation == RELATION {
            let slot = fixture.world.row_order[key].0;
            row.fields.get_mut(&FIELD).unwrap().label = match slot {
                0 | 1 => mark.clone(),
                3 => other.clone(),
                _ => fixture.public.clone(),
            };
        }
    }
    let reader = field_reader(&mut plan, ROW, Some(RELATION), FIELD);
    let query = plan.queries.get_mut(&QueryId(0)).unwrap();
    query.nodes.push(QueryNode {
        row_type: INT,
        operator: Operator::Distinct {
            from: edge(0, ROW),
            key: reader,
            site: SiteId([3; 32]),
        },
    });
    query.output = edge(1, INT);
    let result = evaluate(&mut fixture, &plan, QueryId(0), 4096);
    let values = &*result.result.unwrap().value;
    assert_eq!(
        *values,
        Value::Array(vec![
            Datum::new(Value::Int(1), mark),
            fixture.public(Value::Int(2)),
            fixture.public(Value::Int(-1)),
        ])
    );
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
    let before = fixture.world.clone();
    let mut equal_keys: Vec<_> = before
        .rows
        .iter()
        .filter_map(|(key, row)| {
            (key.relation == RELATION && *row.fields[&FIELD].value == Value::Int(2))
                .then_some(key.clone())
        })
        .collect();
    equal_keys.sort_unstable();
    let cursor = Bytes(vec![4]);
    let opaque = add_type(&mut plan, TypeDef::Opaque);
    let constant = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: opaque,
        value: Literal::Opaque {
            value: cursor.clone(),
        },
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

    for by_occurrence in [false, true] {
        fixture.world = before.clone();
        let anchor = &equal_keys[usize::from(by_occurrence)];
        let successor = &equal_keys[usize::from(!by_occurrence)];
        for (row, position) in [(anchor, 9), (successor, 10)] {
            fixture
                .world
                .row_order
                .insert(row.clone(), (position, fixture.public.clone()));
        }
        fixture.world.cursors.insert(
            cursor.clone(),
            QueryCursor {
                fields: BTreeMap::from([(FIELD, fixture.public(Value::Int(2)))]),
                input_order: QueryOrder::Scan {
                    occurrence: Some(9),
                    id: anchor.id,
                }
                .into(),
                id: anchor.id,
            },
        );
        let Operator::Window { spec, .. } =
            &mut plan.queries.get_mut(&QueryId(9)).unwrap().nodes[9].operator
        else {
            unreachable!()
        };
        spec.order[1].column = if by_occurrence {
            OrderColumn::InputOrder
        } else {
            OrderColumn::RowIdentity
        };
        assert_eq!(
            integers(&read(&mut fixture, &plan, handlers[9]), FIELD),
            [2]
        );
        fixture.world.rows.remove(anchor);
        fixture.world.row_order.remove(anchor);
        assert_eq!(
            integers(&read(&mut fixture, &plan, handlers[9]), FIELD),
            [2]
        );
    }
}

#[test]
fn a_window_preserves_equal_key_input_order_when_its_high_id_anchor_is_deleted() {
    let mut fixture = Fixture::new();
    let (mut plan, handlers) = query_fixture(&mut fixture);
    let witness_type = add_witness_field(&mut fixture, &mut plan);
    plan.types[ROW.0 as usize] = plan.types[witness_type.0 as usize].clone();
    let keys: Vec<_> = fixture
        .world
        .rows
        .iter()
        .filter(|(key, row)| key.relation == RELATION && *row.fields[&FIELD].value == Value::Int(2))
        .map(|(key, _)| key.clone())
        .collect();
    let [a, b] = &keys[..] else {
        panic!("expected two equal keys")
    };
    assert!(a.id < b.id);
    fixture.world.rows.retain(|key, _| key == a || key == b);
    for (key, position, witness) in [(b, 9, 2), (a, 10, 1)] {
        fixture
            .world
            .row_order
            .insert(key.clone(), (position, fixture.public.clone()));
        let witness = fixture.public(Value::Int(witness));
        fixture
            .world
            .rows
            .get_mut(key)
            .unwrap()
            .fields
            .insert(AMOUNT, witness);
    }
    let cursor = Bytes(vec![4]);
    let opaque = add_type(&mut plan, TypeDef::Opaque);
    let cursor_constant = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: opaque,
        value: Literal::Opaque {
            value: cursor.clone(),
        },
    });
    let count = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 2 },
    });
    let Operator::Window { spec, .. } =
        &mut plan.queries.get_mut(&QueryId(9)).unwrap().nodes[9].operator
    else {
        panic!("expected a window")
    };
    spec.order.truncate(1);
    spec.anchor = WindowAnchor::Start;
    spec.direction = Direction::Ascending;
    spec.offset = None;
    spec.count = QueryArgument::Constant { id: count };

    let before = fixture.world.clone();
    for input_is_sorted_window in [false, true] {
        fixture.world = before.clone();
        let mut plan = plan.clone();
        let query = plan.queries.get_mut(&QueryId(9)).unwrap();
        if input_is_sorted_window {
            // The upstream window produces [b, a] even though the scan is [a, b].
            fixture.world.row_order.get_mut(a).unwrap().0 = 9;
            fixture.world.row_order.get_mut(b).unwrap().0 = 10;
            query.nodes[8].operator = Operator::Window {
                from: edge(0, ROW),
                spec: Window {
                    order: vec![OrderKey {
                        column: OrderColumn::Field { field: AMOUNT },
                        direction: Direction::Descending,
                    }],
                    anchor: WindowAnchor::Start,
                    direction: Direction::Ascending,
                    offset: None,
                    count: QueryArgument::Constant { id: count },
                },
            };
            let Operator::Window { from, .. } = &mut query.nodes[9].operator else {
                unreachable!()
            };
            *from = edge(8, ROW);
        }
        let first = read(&mut fixture, &plan, handlers[9]);
        assert_eq!(integers(&first, AMOUNT), [2, 1]);
        let Value::Array(rows) = &*first.result.as_ref().unwrap().value else {
            panic!("expected a window result")
        };
        let captured = rows[0].query_cursor().expect("a cursor for the first row");
        assert_eq!(captured.id, b.id);
        assert_eq!(rows[0].label, fixture.public);

        fixture
            .world
            .cursors
            .insert(cursor.clone(), captured.clone());
        let Operator::Window { spec, .. } =
            &mut plan.queries.get_mut(&QueryId(9)).unwrap().nodes[9].operator
        else {
            unreachable!()
        };
        spec.anchor = WindowAnchor::Cursor {
            value: QueryArgument::Constant {
                id: cursor_constant,
            },
        };
        for delete_anchor in [false, true] {
            if delete_anchor {
                fixture.world.rows.remove(b);
                fixture.world.row_order.remove(b);
            }
            assert_eq!(
                integers(&read(&mut fixture, &plan, handlers[9]), AMOUNT),
                [1]
            );
        }
    }
}

#[test]
fn materialization_enforces_the_same_field_integrity_as_row_get() {
    let mut fixture = Fixture::new();
    let (mut plan, handlers) = query_fixture(&mut fixture);
    let requirement = PolicyId(0);
    plan.relations
        .get_mut(&RELATION)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .ty
        .requires_integrity = Some(requirement);
    let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.get_mut(&FIELD).unwrap().requires_integrity = Some(requirement);
    let certified = fixture
        .labels
        .intern(Label {
            integrity: vec![IntegrityAtom::PolicyCertified {
                policy_id: "field".into(),
                enforcer: None,
            }],
            ..Label::default()
        })
        .unwrap();
    let floor = Clearance::new(
        &make_principal(0, &[]),
        &[IntegrityPattern::PolicyCertified {
            policy_id: Some("field".into()),
            enforcer: None,
        }],
        MemoPosition::default(),
        None,
    );
    fixture.world.integrity.insert(requirement, floor);
    let target = fixture
        .world
        .rows
        .keys()
        .find(|key| key.relation == RELATION)
        .unwrap()
        .clone();
    for (key, row) in &mut fixture.world.rows {
        if key.relation == RELATION {
            row.fields.get_mut(&FIELD).unwrap().label = certified.clone();
        }
    }
    let mut body = Body::new(&[OTHER]);
    let value = body.add(
        Operation::RowGet {
            row: v(0),
            field: FIELD,
        },
        Some(INT),
    );
    let direct = handler(&mut plan, body.finish(ret(value.0)), &[]);
    for (label, expected) in [
        (certified, Ok(())),
        (fixture.public.clone(), Err(RunFault::ReadRefused)),
    ] {
        fixture
            .world
            .rows
            .get_mut(&target)
            .unwrap()
            .fields
            .get_mut(&FIELD)
            .unwrap()
            .label = label;
        let link = fixture.public(Value::Reference(Reference::Row(target.clone())));
        let get = fixture.run(&plan, direct, vec![link], 4096);
        let query = read(&mut fixture, &plan, handlers[0]);
        for run in [get, query] {
            assert_eq!(
                run.result.map(|_| ()).map_err(|fault| fault.fault),
                expected
            );
        }
    }
}

fn add_witness_field(fixture: &mut Fixture, plan: &mut ExecutablePlan) -> TypeId {
    let mut column = plan.relations[&RELATION].fields[&FIELD].clone();
    column.ty.optional = true;
    let TypeDef::Row { mut fields } = plan.types[ROW.0 as usize].clone() else {
        unreachable!()
    };
    fields.insert(AMOUNT, column.ty.clone());
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.fields.insert(AMOUNT, column);
    fixture
        .world
        .field_labels
        .insert((RELATION, AMOUNT), fixture.public.clone());
    add_type(plan, TypeDef::Row { fields })
}

#[test]
fn distinct_projects_the_same_key_row_after_a_witness_is_deleted() {
    let mut fixture = Fixture::new();
    let (mut plan, handlers) = query_fixture(&mut fixture);
    let witness_type = add_witness_field(&mut fixture, &mut plan);
    plan.relations.get_mut(&RELATION).unwrap().row_type = witness_type;
    let key = field_reader(&mut plan, witness_type, Some(RELATION), FIELD);
    let query = plan.queries.get_mut(&QueryId(7)).unwrap();
    query.nodes[0].row_type = witness_type;
    query.nodes[7].operator = Operator::Distinct {
        from: edge(0, witness_type),
        key,
        site: SiteId([3; 32]),
    };
    for (row, stored) in &mut fixture.world.rows {
        if row.relation == RELATION {
            let position = fixture.world.row_order[row].0;
            stored.fields.insert(
                AMOUNT,
                Datum::new(Value::Int(position as i64), fixture.public.clone()),
            );
        }
    }
    let initial = read(&mut fixture, &plan, handlers[7]);
    let former_witness = fixture
        .world
        .rows
        .iter()
        .find_map(|(key, row)| {
            (key.relation == RELATION && *row.fields[&FIELD].value == Value::Int(2))
                .then_some(key.clone())
        })
        .unwrap();
    let duplicate = records(&initial)
        .into_iter()
        .find(|row| *row[&FIELD.0].value == Value::Int(2))
        .unwrap();
    assert_eq!(
        *duplicate,
        BTreeMap::from([(FIELD.0, fixture.public(Value::Int(2)))])
    );
    fixture.world.rows.remove(&former_witness);
    fixture.world.row_order.remove(&former_witness);
    let after = read(&mut fixture, &plan, handlers[7]);
    assert_eq!(initial.result, after.result);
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

#[test]
fn scalar_distinct_projects_the_canonical_key_after_witnesses_reorder() {
    let mut fixture = Fixture::new();
    let (mut plan, _) = query_fixture(&mut fixture);
    let project = field_reader(&mut plan, ROW, Some(RELATION), FIELD);
    let mut key = Body::new(&[INT]);
    let value = key.add(constant(0), Some(INT));
    let key = typed_function(
        &mut plan,
        key.finish(ret(value.0)),
        INT,
        &[],
        FunctionKind::Pure,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    let query = QueryId(plan.queries.len() as u32);
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![],
            nodes: vec![
                QueryNode {
                    row_type: ROW,
                    operator: Operator::Scan { relation: RELATION },
                },
                QueryNode {
                    row_type: INT,
                    operator: Operator::Map {
                        from: edge(0, ROW),
                        function: project,
                        sub_key: None,
                    },
                },
                QueryNode {
                    row_type: INT,
                    operator: Operator::Distinct {
                        from: edge(1, INT),
                        key,
                        site: SiteId([7; 32]),
                    },
                },
            ],
            output: edge(2, INT),
            viewer_dependent: false,
            inputs: BTreeSet::from([ViewInput::Relation { relation: RELATION }]),
            identity: ElementIdentity::Distinct {
                key,
                site: SiteId([7; 32]),
            },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        },
    );
    let result = add_type(&mut plan, TypeDef::Array { element: INT });
    let event = add_type(
        &mut plan,
        TypeDef::Row {
            fields: BTreeMap::new(),
        },
    );
    let mut body = Body::new(&[event]);
    let rows = body.add(
        Operation::Query {
            query,
            arguments: vec![],
            cardinality: Cardinality::Many,
        },
        Some(result),
    );
    let func = typed_function(
        &mut plan,
        body.finish(ret(rows.0)),
        result,
        &[],
        FunctionKind::Handler,
        EffectSummary {
            reads: ReadSummary {
                queries: BTreeSet::from([query]),
                ..ReadSummary::default()
            },
            ..EffectSummary::default()
        },
        BTreeSet::new(),
    );
    let handle = typed_handler(&mut plan, func, result);

    let initial = read(&mut fixture, &plan, handle);
    for (row, (order, _)) in &mut fixture.world.row_order {
        if row.relation == RELATION {
            *order = 3 - *order;
        }
    }
    let reordered = read(&mut fixture, &plan, handle);
    assert_eq!(initial.result, reordered.result);
    assert_eq!(
        *initial.result.unwrap().value,
        Value::Array(vec![fixture.public(Value::Int(17))])
    );
}

#[test]
fn a_literal_vector_and_a_number_list_have_the_same_distance_as_their_components() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let array = add_type(&mut plan, TypeDef::Array { element: NUMBER });
    let vector = add_type(
        &mut plan,
        TypeDef::Vector {
            source: VectorSource::Numbers,
        },
    );
    let first = plan.constants.len() as u32;
    plan.constants.push(Constant::Value {
        ty: array,
        value: Literal::Array {
            elements: [4.0, 6.0]
                .map(|n| Literal::Number {
                    value: Number::new(n),
                })
                .into(),
        },
    });
    plan.constants.push(Constant::Value {
        ty: vector,
        value: Literal::Vector {
            origin: VectorOrigin::Numbers,
            components: [1.0, 2.0].map(|n| Component::new(n).unwrap()).into(),
        },
    });
    let mut body = Body::new(&[]);
    let numbers = body.add(constant(first), Some(array));
    let left = body.add(Operation::ToVector { numbers }, Some(vector));
    let right = body.add(constant(first + 1), Some(vector));
    let distance = body.add(
        Operation::Distance {
            left,
            right,
            metric: Metric::Euclidean,
        },
        Some(NUMBER),
    );
    let main = handler(&mut plan, body.finish(ret(distance.0)), &[]);
    let result = fixture.run(&plan, main, vec![], 1024).result.unwrap();
    assert_eq!(*result.value, Value::Number(Number::new(5.0)));
}
