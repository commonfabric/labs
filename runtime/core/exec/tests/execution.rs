use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_exec::runtime::{Destination, WritePolicy};
use commonfabric_core_exec::{
    Datum, Refusal, Row, RowKey, Value, World,
    cfc::Session,
    client::*,
    eval::{EvalCounters, Evaluator},
    render::{Change, InstanceRef},
    subs::{Delta, FrameSnapshot, Subscription, SubscriptionManager, ViewWindow},
};
use commonfabric_core_ir::{
    identity::{Cause, SpaceIdentity, mint},
    plan::*,
};
use commonfabric_core_kernel::{
    Atom, Clearance, Label, LabelDictionary, MemoPosition, make_principal,
};
use commonfabric_core_reference::plan_exec::{self as oracle, Environment, interpret};

fn oracle_world(world: &World) -> oracle::World {
    let mut result = oracle::World {
        existence: world.existence.clone(),
        field_labels: world.field_labels.clone(),
        ..Default::default()
    };
    for (key, row) in &world.rows {
        result.rows.insert(
            oracle::RowKey {
                relation: key.relation,
                id: key.id,
            },
            oracle::Row {
                existence: row.existence.clone(),
                fields: row
                    .fields
                    .iter()
                    .map(|(field, datum)| {
                        let Value::Int(value) = *datum.value else {
                            panic!("expected integer fixture")
                        };
                        (
                            *field,
                            oracle::Datum::new(oracle::Value::Int(value), datum.label.clone()),
                        )
                    })
                    .collect(),
            },
        );
    }
    result
}
use commonfabric_core_verify::verify_plan;
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
use fixture::*;

fn session(labels: &LabelDictionary, name: &str, partition: u8) -> Session {
    let facts = [Atom::User(name.into())];
    Session::authenticated(
        name.into(),
        labels.public(),
        Clearance::new(&make_principal(0, &facts), &[], MemoPosition::default()),
        vec![partition],
        Vec::new(),
        0,
    )
}

fn world(labels: &LabelDictionary) -> World {
    let public = labels.public();
    let write = WritePolicy {
        ceiling: public.clone(),
        integrity: None,
    };
    World {
        existence: [(REL, public.clone())].into(),
        field_labels: [((REL, KEY), public)].into(),
        destinations: [
            (Destination::Membership(REL), write.clone()),
            (Destination::Field(REL, KEY), write),
        ]
        .into(),
        ..Default::default()
    }
}

#[test]
fn recomputation_matches_reference_for_generated_groups_and_exact_read_counts() {
    let plan = fixture();
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[7; 32]);
    for size in 0..32 {
        let mut world = world(&labels);
        for index in 0..size {
            let id = mint(
                &identity,
                &Cause::Created {
                    ingress: index,
                    ordinal: 0,
                    site: SiteId([4; 32]),
                },
            );
            world.rows.insert(
                RowKey { relation: REL, id },
                Row {
                    existence: labels.public(),
                    fields: [(
                        KEY,
                        Datum::new(Value::Int((index % 5) as i64), labels.public()),
                    )]
                    .into(),
                },
            );
        }
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let evaluator =
            Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        let mut counters = EvalCounters::default();
        let output = evaluator
            .query(QUERY, &[], &mut labels, 65_536, &mut counters)
            .unwrap();
        let reference = interpret(
            &plan,
            FunctionId(2),
            Vec::new(),
            &Environment {
                world: &oracle_world(&world),
                clearance: viewer.clearance(),
                reader: None,
                library: &BTreeMap::new(),
                identity: &identity,
                ingress: 0,
            },
            &mut labels,
            65_536,
        )
        .unwrap();
        let actual = Datum::new(
            Value::Array(output.rows.into_iter().map(|row| row.record).collect()),
            output.existence,
        );
        assert_eq!(
            format!("{:?}", reference.result.unwrap()),
            format!("{actual:?}")
        );
        assert_eq!(counters.rows_scanned, size);
        assert_eq!(counters.rows_returned, size.min(5));
    }
}

#[test]
fn one_frame_shares_recomputation_within_a_viewer_class() {
    let plan = fixture();
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[8; 32]);
    let mut world = world(&labels);
    let mut subscriptions = SubscriptionManager::default();
    let mut counters = EvalCounters::default();
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    for (id, name, partition) in [(1, "a", 1), (2, "b", 1), (3, "c", 2)] {
        let viewer = session(&labels, name, partition);
        let evaluator =
            Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        let delivery = subscriptions
            .subscribe(
                id,
                Subscription {
                    space: vec![1],
                    instance: vec![2],
                    plan: verified.hash(),
                    view: VIEW,
                    session: viewer.clone(),
                    display: viewer.clearance().clone(),
                    parameters: vec![],
                    window: ViewWindow::default(),
                },
                &evaluator,
                &mut labels,
                &mut counters,
                65_536,
            )
            .unwrap();
        assert!(delivery.deltas.is_empty());
    }
    for version in 1..=4 {
        let id = mint(
            &identity,
            &Cause::Created {
                ingress: version,
                site: SiteId([4; 32]),
                ordinal: 0,
            },
        );
        world.rows.insert(
            RowKey { id, relation: REL },
            Row {
                existence: labels.public(),
                fields: [(KEY, Datum::new(Value::Int(7), labels.public()))].into(),
            },
        );
        counters = EvalCounters::default();
        let deliveries = subscriptions
            .tick(
                FrameSnapshot {
                    audit: None,
                    time: 0,
                    position: Default::default(),
                    access: &|_| Ok(Default::default()),
                    plan: verify_plan(&plan).unwrap(),
                    world: &world,
                    space: &[1],
                    instance: &[2],
                    identity: &identity,
                    bindings: None,
                    policies: None,
                },
                &mut labels,
                &mut counters,
                65_536,
            )
            .unwrap();
        assert_eq!(counters.query_evaluations, 2);
        assert_eq!(deliveries.len(), 3);
        for delivery in deliveries.values() {
            let [delta] = delivery.deltas.as_slice() else {
                panic!("one changed aggregate");
            };
            let count = match delta {
                Delta::Insert { record, .. } => {
                    let Value::Record(fields) = &*record.value else {
                        panic!("record");
                    };
                    &fields[&COUNT.0]
                }
                Delta::Update { fields, .. } => fields[&COUNT.0].as_ref().unwrap(),
                other => panic!("unexpected delta {other:?}"),
            };
            assert_eq!(*count.value, Value::Int(version as i64));
        }
    }
}

fn hole(batch: &commonfabric_core_exec::render::RenderBatch, expected: i64) -> u32 {
    batch
        .changes
        .iter()
        .find_map(|change| match change {
            Change::SetHole {
                instance: InstanceRef::Explicit(id),
                value,
                ..
            } if *value.value == Value::Int(expected) => Some(*id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no value {expected} in {batch:?}"))
}

#[test]
fn browser_predicts_commits_and_rolls_back_refused_events() {
    let plan = fixture();
    let hash = executable_hash(&plan).unwrap();
    let mut core = BrowserCore::default();
    core.first(First {
        policy: Default::default(),
        request_id: 1,
        sequence: 1,
        session: BrowserSession {
            id: vec![1],
            principal: "reader".into(),
        },
        subscription: BrowserSubscription {
            id: 7,
            space: vec![1],
            instance: vec![2],
            plan: hash,
            view: VIEW,
            params: vec![],
            window: ViewWindow::default(),
        },
        space_position: 1,
        user_position: None,
        rows: vec![confirmed(1, 1)],
        plans: vec![PlanBytes {
            hash,
            bytes: encode_executable(&plan).unwrap(),
        }],
    })
    .unwrap();
    let initial = core.tick(1000.0).unwrap();
    let instance = hole(&initial, 1);
    assert_eq!(initial.templates.len(), 1);
    let gesture = || Gesture {
        instance: InstanceRef::Explicit(instance),
        binding: 0,
        event_type: "click".into(),
        handles: BTreeMap::new(),
        payload: BTreeMap::new(),
    };
    let prediction = core.submit(gesture(), 1500.0).unwrap();
    assert_eq!(hole(&prediction.render, 2), instance);
    let event = prediction.event.unwrap();
    core.frame(Frame {
        sequence: 2,
        plans: vec![],
        settlements: vec![Settlement {
            id: event.id,
            outcome: Outcome::Committed,
            allocations: vec![],
        }],
        deltas: vec![ConfirmedDelta {
            policy: None,
            request_id: None,
            subscription: 7,
            space_position: 2,
            user_position: None,
            edits: vec![RowEdit::Put(Box::new(confirmed(2, 2)))],
        }],
    })
    .unwrap();
    assert!(core.tick(1600.0).unwrap().changes.is_empty());
    let prediction = core.submit(gesture(), 1700.0).unwrap();
    assert_eq!(hole(&prediction.render, 3), instance);
    let event = prediction.event.unwrap();
    core.frame(Frame {
        sequence: 3,
        plans: vec![],
        deltas: vec![],
        settlements: vec![Settlement {
            id: event.id.clone(),
            outcome: Outcome::Refused,
            allocations: vec![],
        }],
    })
    .unwrap();
    let rollback = core.tick(1800.0).unwrap();
    assert_eq!(hole(&rollback, 2), instance);
    assert!(rollback.changes.contains(&Change::Refused {
        event: Some(event.id)
    }));
    assert_eq!(
        core.unsubscribe(7).changes,
        vec![Change::Unmount {
            instance: InstanceRef::Explicit(instance)
        }]
    );
}

#[test]
fn withheld_group_contributions_produce_the_same_refusal() {
    let plan = fixture();
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let hidden = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("other".into())]],
            ..Default::default()
        })
        .unwrap();
    let identity = SpaceIdentity::new(&[0; 32]);
    let mut world = world(&labels);
    let id = mint(
        &identity,
        &Cause::Created {
            ingress: 0,
            ordinal: 0,
            site: SiteId([4; 32]),
        },
    );
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    for value in [17, 29] {
        world.rows.insert(
            RowKey { relation: REL, id },
            Row {
                existence: labels.public(),
                fields: [(KEY, Datum::new(Value::Int(value), hidden.clone()))].into(),
            },
        );
        let evaluator =
            Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        let result = evaluator.query(
            QUERY,
            &[],
            &mut labels,
            65_536,
            &mut EvalCounters::default(),
        );
        assert!(matches!(result, Err(Refusal::Refused)));
    }
}

#[test]
fn branching_on_withheld_data_cannot_expose_outcome_writes_or_fuel() {
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let hidden = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("other".into())]],
            ..Default::default()
        })
        .unwrap();
    let identity = SpaceIdentity::new(&[0; 32]);
    let world = world(&labels);
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    for variant in 0..4 {
        let mut plan = fixture();
        let boolean = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Bool);
        let text = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::String);
        plan.constants.push(Constant::Value {
            ty: text,
            value: Literal::String {
                value: "declined".into(),
            },
        });
        let function = &mut plan.functions[1];
        function.effects.reads.relations.insert(REL);
        function.effects.reads.fields.insert(FieldUse {
            relation: REL,
            field: KEY,
        });
        plan.handlers.get_mut(&HANDLER).unwrap().effects = function.effects.clone();
        plan.interface.verbs.get_mut(&VerbId(0)).unwrap().effects = function.effects.clone();
        let arm = |instructions, exit| {
            Box::new(Arm {
                arguments: vec![],
                body: Block {
                    parameters: vec![],
                    result: None,
                    instructions,
                    exit,
                },
            })
        };
        let yield_ = || Exit::Yield { value: None };
        let yes = match variant {
            0 => arm(vec![], Exit::Return { value: None }),
            1 => {
                function.locals.push(INT);
                arm(
                    vec![
                        instruction(
                            Some(INT),
                            Operation::Constant {
                                constant: ConstantId(0),
                            },
                        ),
                        instruction(
                            None,
                            Operation::LocalSet {
                                local: LocalId(0),
                                value: ValueId(0),
                            },
                        ),
                    ],
                    yield_(),
                )
            }
            2 => arm(
                vec![instruction(
                    Some(text),
                    Operation::Constant {
                        constant: ConstantId(1),
                    },
                )],
                Exit::Fault { reason: ValueId(0) },
            ),
            _ => arm(
                vec![instruction(
                    None,
                    Operation::Loop {
                        initial: vec![],
                        body: Box::new(Block {
                            parameters: vec![],
                            result: None,
                            instructions: vec![],
                            exit: Exit::Branch {
                                target: Branch {
                                    depth: 0,
                                    kind: BranchKind::Continue,
                                    arguments: vec![],
                                },
                            },
                        }),
                    },
                )],
                yield_(),
            ),
        };
        let mut instructions = vec![
            instruction(
                Some(INT),
                Operation::RowGet {
                    row: ValueId(0),
                    field: KEY,
                },
            ),
            instruction(
                Some(INT),
                Operation::Constant {
                    constant: ConstantId(0),
                },
            ),
            instruction(
                Some(boolean),
                Operation::IntCompare {
                    op: Comparison::Equal,
                    left: ValueId(1),
                    right: ValueId(2),
                },
            ),
            instruction(
                None,
                Operation::If {
                    condition: ValueId(3),
                    yes,
                    no: arm(vec![], yield_()),
                },
            ),
        ];
        instructions.append(&mut function.body.instructions);
        function.body.instructions = instructions;
        let verified = verify_plan(&plan).unwrap();
        let evaluator =
            Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        for secret in [7, 8] {
            let event = Datum::new(
                Value::Record([(KEY.0, Datum::new(Value::Int(secret), hidden.clone()))].into()),
                labels.public(),
            );
            assert_eq!(
                evaluator.handler(HANDLER, vec![event], 1, &mut labels, 256),
                Err(Refusal::Refused),
                "variant {variant}"
            );
            assert!(world.rows.is_empty());
        }
    }
}

#[test]
fn viewer_parameters_isolate_own_rows_inside_the_same_class() {
    use commonfabric_core_exec::eval::{OutputRow, QueryBindings, QueryOutput};
    use commonfabric_core_exec::runtime::QueryOrder;
    use std::rc::Rc;

    struct OwnMarks {
        rows: BTreeMap<Text, OutputRow>,
        label: commonfabric_core_kernel::TimedLabel,
    }

    impl QueryBindings for OwnMarks {
        fn input(
            &self,
            _: InputId,
            params: &BTreeMap<ParameterId, Datum>,
        ) -> Result<QueryOutput, Refusal> {
            let Value::Principal(principal) = &*params[&ParameterId(0)].value else {
                return Err(Refusal::InvalidInput);
            };
            Ok(QueryOutput {
                rows: vec![self.rows.get(principal).ok_or(Refusal::Missing)?.clone()],
                existence: self.label.clone(),
                cursors: BTreeMap::new(),
            })
        }

        fn collection_point(&self, _: &FieldUse, _: &Datum) -> Result<QueryOutput, Refusal> {
            Err(Refusal::Missing)
        }

        fn project(&self, _: &Operator, _: &[OutputRow]) -> Result<QueryOutput, Refusal> {
            Err(Refusal::Missing)
        }
    }

    let mut plan = fixture();
    let principal = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Principal);
    let signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: vec![principal],
        result: GROUP,
    });
    let binding = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Reference {
        kind: RefKind::Query { signature },
    });
    let input = InputId(0);
    plan.inputs.insert(
        input,
        InputDef {
            ty: binding,
            kind: InputKind::Query {
                parameters: vec![Parameter {
                    id: ParameterId(0),
                    ty: principal,
                    source: ParameterSource::Caller,
                }],
            },
            default: None,
            requires_integrity: None,
        },
    );
    let view = ViewId(1);
    let query = QueryId(1);
    let inputs = BTreeSet::from([ViewInput::Viewer, ViewInput::Binding { input }]);
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![Parameter {
                id: ParameterId(0),
                ty: principal,
                source: ParameterSource::Viewer,
            }],
            nodes: vec![QueryNode {
                row_type: GROUP,
                operator: Operator::Input {
                    input,
                    arguments: [(
                        ParameterId(0),
                        QueryArgument::Parameter { id: ParameterId(0) },
                    )]
                    .into(),
                },
            }],
            output: QueryEdge {
                node: NodeId(0),
                row_type: GROUP,
            },
            viewer_dependent: true,
            inputs: inputs.clone(),
            identity: ElementIdentity::Untraced,
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        },
    );
    plan.views.insert(
        view,
        ViewDef {
            query,
            row_type: GROUP,
            demand: Demand::Maintained,
            inputs,
            kept: None,
            template: None,
            label: LabelExpr::Dynamic,
        },
    );
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let mut counters = EvalCounters::default();
    let world = world(&labels);
    let identity = SpaceIdentity::new(&[9; 32]);
    let row = |mark| {
        let id = mint(
            &identity,
            &Cause::Created {
                ingress: mark,
                ordinal: 0,
                site: SiteId([1; 32]),
            },
        );
        OutputRow {
            id,
            order: Rc::new(QueryOrder::Identity(id)),
            record: Datum::new(
                Value::Record(
                    [
                        (KEY.0, Datum::new(Value::Int(7), labels.public())),
                        (
                            COUNT.0,
                            Datum::new(Value::Int(mark as i64), labels.public()),
                        ),
                    ]
                    .into(),
                ),
                labels.public(),
            ),
        }
    };
    let mut marks = OwnMarks {
        rows: [
            ("a".into(), row(1)),
            ("b".into(), row(2)),
            ("c".into(), row(3)),
        ]
        .into(),
        label: labels.public(),
    };
    let revisions = [row(4), row(5), row(6)];
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let mut subscriptions = SubscriptionManager::default();
    for (id, principal) in [(1, "a"), (2, "b"), (3, "c")] {
        let viewer = session(&labels, principal, 0);
        let mut evaluator =
            Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        evaluator.query_bindings = Some(&marks);
        subscriptions
            .subscribe(
                id + 10,
                Subscription {
                    space: vec![1],
                    instance: vec![1],
                    plan: verified.hash(),
                    view: VIEW,
                    session: viewer.clone(),
                    display: viewer.clearance().clone(),
                    parameters: vec![],
                    window: Default::default(),
                },
                &evaluator,
                &mut labels,
                &mut counters,
                65_536,
            )
            .unwrap();
        let result = subscriptions
            .subscribe(
                id,
                Subscription {
                    space: vec![1],
                    instance: vec![1],
                    plan: verified.hash(),
                    view,
                    session: viewer.clone(),
                    display: viewer.clearance().clone(),
                    parameters: Vec::new(),
                    window: ViewWindow::default(),
                },
                &evaluator,
                &mut labels,
                &mut counters,
                65_536,
            )
            .unwrap();
        let [Delta::Insert { record, .. }] = result.deltas.as_slice() else {
            panic!("one own row");
        };
        let Value::Record(fields) = &*record.value else {
            panic!("record");
        };
        assert_eq!(*fields[&COUNT.0].value, Value::Int(i64::from(id)));
    }
    for (row, revision) in marks.rows.values_mut().zip(revisions) {
        row.record = revision.record;
    }
    counters = EvalCounters::default();
    let updates = subscriptions
        .tick(
            FrameSnapshot {
                audit: None,
                time: 0,
                position: Default::default(),
                access: &|_| Ok(Default::default()),
                plan: verified,
                world: &world,
                space: &[1],
                instance: &[1],
                identity: &identity,
                bindings: Some(&marks),
                policies: None,
            },
            &mut labels,
            &mut counters,
            65_536,
        )
        .unwrap();
    assert_eq!(counters.query_evaluations, 4);
    assert_eq!(updates.len(), 3);
    for (id, delivery) in updates {
        let [Delta::Update { fields, .. }] = delivery.deltas.as_slice() else {
            panic!("one own-row update");
        };
        assert_eq!(
            *fields[&COUNT.0].as_ref().unwrap().value,
            Value::Int(i64::from(id) + 3)
        );
    }
}

#[test]
fn ordered_windows_match_reference_with_ties_and_offset() {
    let mut plan = fixture();
    let query = plan.queries.get_mut(&QUERY).unwrap();
    let limit = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 3 },
    });
    let offset = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 1 },
    });
    query.nodes.push(QueryNode {
        row_type: GROUP,
        operator: Operator::Window {
            from: query.output.clone(),
            spec: Window {
                order: vec![
                    OrderKey {
                        column: OrderColumn::Field { field: COUNT },
                        direction: Direction::Descending,
                    },
                    OrderKey {
                        column: OrderColumn::InputOrder,
                        direction: Direction::Ascending,
                    },
                    OrderKey {
                        column: OrderColumn::RowIdentity,
                        direction: Direction::Ascending,
                    },
                ],
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: Some(QueryArgument::Constant { id: offset }),
                count: QueryArgument::Constant { id: limit },
            },
        },
    });
    query.output = QueryEdge {
        node: NodeId(2),
        row_type: GROUP,
    };
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[6; 32]);
    let mut world = world(&labels);
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    for index in 0..24 {
        let id = mint(
            &identity,
            &Cause::Created {
                ingress: index,
                ordinal: 0,
                site: SiteId([5; 32]),
            },
        );
        world.rows.insert(
            RowKey { relation: REL, id },
            Row {
                existence: labels.public(),
                fields: [(
                    KEY,
                    Datum::new(Value::Int((index % 6) as i64), labels.public()),
                )]
                .into(),
            },
        );
        let evaluator =
            Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        let mut counters = EvalCounters::default();
        let output = evaluator
            .query(QUERY, &[], &mut labels, 65_536, &mut counters)
            .unwrap();
        let reference = interpret(
            &plan,
            FunctionId(2),
            Vec::new(),
            &Environment {
                world: &oracle_world(&world),
                clearance: viewer.clearance(),
                reader: None,
                library: &BTreeMap::new(),
                identity: &identity,
                ingress: 0,
            },
            &mut labels,
            65_536,
        )
        .unwrap();
        assert_eq!(output.cursors.len(), output.rows.len());
        let actual = Datum::new(
            Value::Array(output.rows.into_iter().map(|row| row.record).collect()),
            output.existence,
        );
        assert_eq!(
            format!("{:?}", reference.result.unwrap()),
            format!("{actual:?}")
        );
        assert_eq!(counters.rows_scanned, index + 1);
        assert_eq!(counters.rows_returned, index.min(3));
    }
}

#[test]
fn a_reply_encoding_failure_preserves_pending_and_rendered_state() {
    let plan = fixture();
    let hash = executable_hash(&plan).unwrap();
    let mut core = BrowserCore::default();
    core.first(First {
        policy: Default::default(),
        request_id: 1,
        sequence: 1,
        session: BrowserSession {
            id: vec![1],
            principal: "reader".into(),
        },
        subscription: BrowserSubscription {
            id: 7,
            space: vec![1],
            instance: vec![2],
            plan: hash,
            view: VIEW,
            params: vec![],
            window: ViewWindow::default(),
        },
        space_position: 1,
        user_position: None,
        rows: vec![confirmed(1, 1)],
        plans: vec![PlanBytes {
            hash,
            bytes: encode_executable(&plan).unwrap(),
        }],
    })
    .unwrap();
    assert_eq!(
        core.tick_with(1000.0, |_| Err::<(), _>(Refusal::Limit)),
        Err(Refusal::Limit)
    );
    let instance = hole(&core.tick(1000.0).unwrap(), 1);
    let gesture = || Gesture {
        instance: InstanceRef::Explicit(instance),
        binding: 0,
        event_type: "click".into(),
        handles: BTreeMap::new(),
        payload: BTreeMap::new(),
    };
    assert_eq!(
        core.submit_with(gesture(), 1200.0, |_| Err::<(), _>(Refusal::Limit)),
        Err(Refusal::Limit)
    );
    assert!(core.tick(1250.0).unwrap().changes.is_empty());
    let accepted = core.submit(gesture(), 1300.0).unwrap();
    assert_eq!(hole(&accepted.render, 2), instance);
    assert!(accepted.event.unwrap().dependencies.is_empty());
}

fn click(instance: u32) -> Gesture {
    Gesture {
        instance: InstanceRef::Explicit(instance),
        binding: 0,
        event_type: "click".into(),
        handles: Default::default(),
        payload: Default::default(),
    }
}

#[test]
fn independent_creates_and_empty_prediction_masks() {
    for masked in [false, true] {
        let mut plan = fixture();
        if masked {
            let TemplateNode::Element { events, .. } =
                &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root
            else {
                unreachable!()
            };
            events.get_mut(&"click".into()).unwrap().prediction = Prediction::Predict {
                holes: Default::default(),
            };
        }
        let mut core = BrowserCore::default();
        core.first(baseline(&plan)).unwrap();
        let instance = hole(&core.tick(0.).unwrap(), 1);
        let one = core.submit(click(instance), 1.).unwrap();
        let two = core.submit(click(instance), 2.).unwrap();
        assert!(two.event.unwrap().dependencies.is_empty());
        if masked {
            assert!(two.render.changes.is_empty());
        } else {
            hole(&two.render, 3);
        }
        core.frame(Frame {
            sequence: 2,
            plans: vec![],
            settlements: vec![Settlement {
                id: one.event.unwrap().id,
                outcome: Outcome::Refused,
                allocations: vec![],
            }],
            deltas: vec![],
        })
        .unwrap();
        let batch = core.tick(3.).unwrap();
        if masked {
            assert!(
                !batch
                    .changes
                    .iter()
                    .any(|c| matches!(c, Change::SetHole { .. }))
            );
        } else {
            hole(&batch, 2);
        }
    }
}

#[test]
fn declared_writer_policy_controls_atomic_admission_and_replay() {
    let mut plan = fixture();
    let policy = PolicyId(0);
    plan.policies.insert(
        policy,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: [PolicyClause {
                    alternatives: [PolicyAtom {
                        kind: atom_kind::SERVICE,
                        parameters: vec![AtomParameter::Principal {
                            value: "writer".into(),
                        }],
                        guards: Default::default(),
                        evidence: Default::default(),
                    }]
                    .into(),
                }]
                .into(),
            },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        },
    );
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .policies
        .authorized_writers = Some(policy);
    let verified = verify_plan(&plan).unwrap();
    let mut first = baseline(&plan);
    first
        .policy
        .access
        .facts
        .push(Atom::Service("writer".into()));
    let denied = BrowserPolicy {
        position: MemoPosition {
            policy: 0,
            grants: 1,
        },
        ..Default::default()
    };
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[0; 32]);
    for (policy, allowed) in [(&first.policy, true), (&denied, false)] {
        labels.advance_positions(policy.position).unwrap();
        let (viewer, _) = policy.session(&first.session, 0, &labels).unwrap();
        let world = materialize(
            policy,
            &plan,
            first.rows.clone(),
            &mut labels,
            &Default::default(),
        )
        .unwrap();
        let argument = Datum::new(
            Value::Record([(KEY.0, Datum::new(Value::Int(7), labels.public()))].into()),
            labels.public(),
        );
        let result = Evaluator::new(
            &verified,
            &world,
            &viewer,
            &identity,
            &Default::default(),
            &Default::default(),
        )
        .handler(HANDLER, vec![argument], 1, &mut labels, 65536);
        if allowed {
            assert!(!result.unwrap().is_empty());
        } else {
            assert_eq!(result, Err(Refusal::Refused));
        }
        assert_eq!(world.rows.len(), 1);
    }
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let instance = hole(&core.tick(0.).unwrap(), 1);
    hole(&core.submit(click(instance), 1.).unwrap().render, 2);
    core.frame(Frame {
        sequence: 2,
        plans: vec![],
        settlements: vec![],
        deltas: vec![ConfirmedDelta {
            policy: Some(denied),
            request_id: None,
            subscription: 1,
            space_position: 2,
            user_position: None,
            edits: vec![],
        }],
    })
    .unwrap();
    hole(&core.tick(2.).unwrap(), 1);
    assert!(matches!(
        core.submit(click(instance), 3.),
        Err(Refusal::Refused)
    ));
    assert!(core.tick(4.).unwrap().changes.is_empty());
}

#[test]
fn release_checks_both_images_and_expiry_against_authenticated_access() {
    let plan = fixture();
    let verified = verify_plan(&plan).unwrap();
    for atom in [Atom::User("other".into()), Atom::Expires(30)] {
        let mut first = baseline(&plan);
        first.policy.time = 31;
        let mut support = confirmed(2, 1);
        support.row.labels.existence = 1;
        let table = [(
            1,
            Label {
                confidentiality: vec![vec![atom]],
                ..Default::default()
            },
        )];
        let release = release::Release {
            plan: &verified,
            policy: &first.policy,
            session: &first.session,
        };
        assert!(
            release
                .first(&first, std::slice::from_ref(&support), &table, false)
                .is_err()
        );
        let mut recipient = release::Recipient::new(first.session.clone());
        recipient
            .admit(&release.first(&first, &[], &[], false).unwrap())
            .unwrap();
        first.rows.push(support);
        assert!(release.first(&first, &[], &table, false).is_err());
        let frame = Frame {
            sequence: 2,
            plans: vec![],
            settlements: vec![],
            deltas: vec![ConfirmedDelta {
                subscription: 1,
                space_position: 2,
                user_position: None,
                request_id: None,
                policy: Some(first.policy.clone()),
                edits: vec![RowEdit::Put(Box::new(first.rows[1].clone()))],
            }],
        };
        assert!(
            release::CheckedFrame::check(&frame, &table, &recipient, &[(1, release)].into())
                .is_err()
        );
    }
}

#[test]
fn only_value_producing_instructions_extend_the_block_slots() {
    let mut plan = fixture();
    let function = &mut plan.functions[0];
    function.locals.push(ROW);
    function.body.instructions.insert(
        0,
        instruction(
            None,
            Operation::LocalSet {
                local: LocalId(0),
                value: ValueId(0),
            },
        ),
    );
    function.body.exit = Exit::Return {
        value: Some(ValueId(2)),
    };
    assert!(verify_plan(&plan).is_err());
    plan.functions[0].body.exit = Exit::Return {
        value: Some(ValueId(1)),
    };
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let world = world(&labels);
    let identity = SpaceIdentity::new(&[42; 32]);
    let args = vec![Datum::new(
        Value::Record([(KEY.0, Datum::new(Value::Int(7), labels.public()))].into()),
        labels.public(),
    )];
    let run = Evaluator::new(
        &verified,
        &world,
        &viewer,
        &identity,
        &BTreeMap::new(),
        &BTreeMap::new(),
    )
    .function(FunctionId(0), args, &mut labels, 64)
    .unwrap();
    assert_eq!(*run.result.unwrap().value, Value::Int(7));
    let env = Environment {
        world: &oracle_world(&world),
        clearance: viewer.clearance(),
        reader: None,
        library: &BTreeMap::new(),
        identity: &identity,
        ingress: 0,
    };
    let args = vec![oracle::Datum::new(
        oracle::Value::Record(
            [(
                KEY.0,
                oracle::Datum::new(oracle::Value::Int(7), labels.public()),
            )]
            .into(),
        ),
        labels.public(),
    )];
    let run = interpret(&plan, FunctionId(0), args, &env, &mut labels, 64).unwrap();
    assert_eq!(*run.result.unwrap().value, oracle::Value::Int(7));
}

#[test]
fn generated_integer_functions_and_staged_identity_match_the_oracle() {
    let mut plan = fixture();
    let signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: vec![INT, INT],
        result: INT,
    });
    for op in [
        Arithmetic::Add,
        Arithmetic::Subtract,
        Arithmetic::Multiply,
        Arithmetic::Divide,
        Arithmetic::Remainder,
    ] {
        plan.functions.push(Function {
            signature,
            kind: FunctionKind::Pure,
            locals: vec![],
            calls: Default::default(),
            effects: Default::default(),
            result_label: LabelExpr::Dynamic,
            body: Block {
                parameters: vec![INT, INT],
                result: None,
                instructions: vec![instruction(
                    Some(INT),
                    Operation::IntArithmetic {
                        op,
                        left: ValueId(0),
                        right: ValueId(1),
                    },
                )],
                exit: Exit::Return {
                    value: Some(ValueId(2)),
                },
            },
        });
    }
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        })
        .unwrap();
    let viewer = session(&labels, "reader", 0);
    let world = world(&labels);
    let mut reference = oracle_world(&world);
    for key in [
        oracle::Destination::Membership(REL),
        oracle::Destination::Field(REL, KEY),
    ] {
        reference.destinations.insert(
            key,
            oracle::WritePolicy {
                ceiling: labels.public(),
                integrity: None,
            },
        );
    }
    let identity = SpaceIdentity::new(&[42; 32]);
    let bindings = Default::default();
    let writers = Default::default();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    let mut env = Environment {
        world: &reference,
        clearance: viewer.clearance(),
        reader: None,
        library: &BTreeMap::new(),
        identity: &identity,
        ingress: 0,
    };
    let compare = |actual: commonfabric_core_exec::runtime::Run, expected: oracle::Run| {
        assert_eq!(actual.fuel_used, expected.fuel_used);
        assert_eq!(actual.fuel_label, expected.fuel_label);
        assert_eq!(
            format!("{:?}", actual.result),
            format!("{:?}", expected.result)
        );
        assert_eq!(
            format!("{:?}", actual.changes),
            format!("{:?}", expected.changes)
        );
    };
    for (ingress, left) in [i64::MIN, -31, -1, 0, 1, 19, i64::MAX]
        .into_iter()
        .enumerate()
    {
        env.ingress = ingress as u64;
        for right in [-1, 0, 2, 37] {
            for index in 3..plan.functions.len() {
                let id = FunctionId(index as u32);
                for fuel in [0, 1, 2, 64] {
                    let args = vec![
                        Datum::new(Value::Int(left), private.clone()),
                        Datum::new(Value::Int(right), labels.public()),
                    ];
                    let expected = vec![
                        oracle::Datum::new(oracle::Value::Int(left), private.clone()),
                        oracle::Datum::new(oracle::Value::Int(right), labels.public()),
                    ];
                    compare(
                        evaluator.function(id, args, &mut labels, fuel).unwrap(),
                        interpret(&plan, id, expected, &env, &mut labels, fuel).unwrap(),
                    );
                }
            }
        }
        let args = vec![Datum::new(
            Value::Record([(KEY.0, Datum::new(Value::Int(left), labels.public()))].into()),
            labels.public(),
        )];
        let expected = vec![oracle::Datum::new(
            oracle::Value::Record(
                [(
                    KEY.0,
                    oracle::Datum::new(oracle::Value::Int(left), labels.public()),
                )]
                .into(),
            ),
            labels.public(),
        )];
        compare(
            evaluator
                .run_handler(HANDLER, args, env.ingress, &mut labels, 64)
                .unwrap(),
            oracle::interpret_handler(&plan, HANDLER, expected, &env, &mut labels, 64).unwrap(),
        );
    }
}

fn request(verified: &commonfabric_core_exec::VerifiedPlan, viewer: Session) -> Subscription {
    Subscription {
        space: vec![1],
        instance: vec![2],
        plan: verified.hash(),
        view: VIEW,
        display: viewer.clearance().clone(),
        session: viewer,
        parameters: vec![],
        window: Default::default(),
    }
}

fn key(identity: &SpaceIdentity, ingress: u64) -> RowKey {
    RowKey {
        relation: REL,
        id: mint(
            identity,
            &Cause::Created {
                ingress,
                ordinal: 0,
                site: SiteId([4; 32]),
            },
        ),
    }
}

#[test]
fn public_rows_in_distinct_user_partitions_and_release_time_clearance() {
    let mut plan = fixture();
    plan.relations.get_mut(&REL).unwrap().scope = Scope::PerUser;
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[5; 32]);
    let mut world = world(&labels);
    let mut subscriptions = SubscriptionManager::default();
    let mut counters = EvalCounters::default();
    for i in 1..=3 {
        let key = key(&identity, i);
        world.partitions.insert(key.clone(), vec![i as u8]);
        world.rows.insert(
            key,
            Row {
                existence: labels.public(),
                fields: [(KEY, Datum::new(Value::Int(i as i64), labels.public()))].into(),
            },
        );
    }
    for i in 1..=3 {
        let viewer = session(&labels, "reader", i as u8);
        let result = subscriptions
            .subscribe(
                i,
                request(&verified, viewer.clone()),
                &Evaluator::new(
                    &verified,
                    &world,
                    &viewer,
                    &identity,
                    &Default::default(),
                    &Default::default(),
                ),
                &mut labels,
                &mut counters,
                65536,
            )
            .unwrap();
        let [Delta::Insert { record, .. }] = result.deltas.as_slice() else {
            panic!("{:?}", result.deltas)
        };
        let Value::Record(fields) = &*record.value else {
            panic!()
        };
        assert_eq!(*fields[&KEY.0].value, Value::Int(i as i64));
    }
    for (i, atom) in [(1, Atom::Service("reader".into())), (2, Atom::Expires(20))] {
        world.rows.get_mut(&key(&identity, i)).unwrap().existence = labels
            .intern(Label {
                confidentiality: vec![vec![atom]],
                ..Default::default()
            })
            .unwrap();
    }
    for time in [10, 21] {
        let facts = if time == 10 {
            vec![Atom::Service("reader".into())]
        } else {
            vec![]
        };
        let updates = subscriptions
            .tick(
                FrameSnapshot {
                    audit: None,
                    time,
                    position: MemoPosition {
                        policy: 1,
                        grants: time,
                    },
                    access: &|_| {
                        Ok(commonfabric_core_exec::cfc::Access {
                            facts: facts.clone(),
                            display: facts.clone(),
                            ..Default::default()
                        })
                    },
                    plan: verify_plan(&plan).unwrap(),
                    world: &world,
                    space: &[1],
                    instance: &[2],
                    identity: &identity,
                    bindings: None,
                    policies: None,
                },
                &mut labels,
                &mut counters,
                65536,
            )
            .unwrap();
        assert!(!updates.contains_key(&3));
        for id in [1, 2] {
            let changes = &updates[&id].deltas;
            assert!(
                matches!(changes.as_slice(), [Delta::Remove { .. }, Delta::Refused])
                    == (time == 21),
                "{changes:?}"
            );
            if time == 21 {
                assert!(matches!(
                    updates[&id].render.changes.first(),
                    Some(Change::Unmount { .. })
                ));
            }
        }
    }
}

#[derive(Default)]
struct Replica {
    rows: Vec<(commonfabric_core_ir::identity::Id, Datum)>,
    mount: Option<u32>,
    count: Option<Datum>,
}

impl Replica {
    fn deliver(&mut self, delivery: commonfabric_core_exec::subs::Delivery) {
        for delta in delivery.deltas {
            let at = |id| self.rows.iter().position(|(row, _)| *row == id).unwrap();
            match delta {
                Delta::Remove { row } => {
                    self.rows.remove(at(row));
                }
                Delta::Insert {
                    row,
                    before,
                    record,
                } => self
                    .rows
                    .insert(before.map_or(self.rows.len(), at), (row, record)),
                Delta::Move { row, before } => {
                    let item = self.rows.remove(at(row));
                    let pos = before.map_or(self.rows.len(), |id| {
                        self.rows.iter().position(|(key, _)| *key == id).unwrap()
                    });
                    self.rows.insert(pos, item);
                }
                Delta::Update { row, fields } => {
                    let index = at(row);
                    let Value::Record(previous) =
                        std::rc::Rc::make_mut(&mut self.rows[index].1.value)
                    else {
                        panic!()
                    };
                    for (id, change) in fields {
                        if let Some(value) = change {
                            previous.insert(id, value);
                        } else {
                            previous.remove(&id);
                        }
                    }
                }
                Delta::Refused => panic!(),
            }
        }
        for command in delivery.render.changes {
            match command {
                Change::Mount { instance, .. } => assert!(self.mount.replace(instance).is_none()),
                Change::SetHole {
                    instance: InstanceRef::Explicit(instance),
                    hole: HoleId(0),
                    value,
                } => {
                    assert_eq!(self.mount, Some(instance));
                    self.count = (*value.value != Value::Undefined).then_some(value);
                }
                Change::Unmount {
                    instance: InstanceRef::Explicit(instance),
                } => {
                    assert_eq!(self.mount.take(), Some(instance));
                    self.count = None;
                }
                command => panic!("unexpected {command:?}"),
            }
        }
    }
}

#[test]
fn every_delta_and_paint_reconstructs_three_fresh_reads() {
    let plan = fixture();
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[6; 32]);
    let mut world = world(&labels);
    let mut subscriptions = SubscriptionManager::default();
    let mut counters = EvalCounters::default();
    let mut replicas = BTreeMap::new();
    for id in 1..=3 {
        let viewer = session(&labels, &id.to_string(), 0);
        let initial = subscriptions
            .subscribe(
                id,
                request(&verified, viewer.clone()),
                &Evaluator::new(
                    &verified,
                    &world,
                    &viewer,
                    &identity,
                    &Default::default(),
                    &Default::default(),
                ),
                &mut labels,
                &mut counters,
                65536,
            )
            .unwrap();
        let mut replica = Replica::default();
        replica.deliver(initial);
        replicas.insert(id, (viewer, replica));
    }
    for step in 0..48 {
        let key = key(&identity, step % 12);
        if step >= 36 || step % 7 == 6 {
            world.rows.remove(&key);
        } else {
            world.rows.insert(
                key,
                Row {
                    existence: labels.public(),
                    fields: [(
                        KEY,
                        Datum::new(
                            Value::Int(((step * 7 + step / 12) % 5) as i64),
                            labels.public(),
                        ),
                    )]
                    .into(),
                },
            );
        }
        let mut deliveries = subscriptions
            .tick(
                FrameSnapshot {
                    audit: None,
                    time: step,
                    position: Default::default(),
                    access: &|_| Ok(Default::default()),
                    plan: verify_plan(&plan).unwrap(),
                    world: &world,
                    space: &[1],
                    instance: &[2],
                    identity: &identity,
                    bindings: None,
                    policies: None,
                },
                &mut labels,
                &mut counters,
                65536,
            )
            .unwrap();
        for (id, (viewer, replica)) in &mut replicas {
            if let Some(delivery) = deliveries.remove(id) {
                replica.deliver(delivery);
            }
            let read = Evaluator::new(
                &verified,
                &world,
                viewer,
                &identity,
                &Default::default(),
                &Default::default(),
            )
            .query(QUERY, &[], &mut labels, 65536, &mut Default::default())
            .unwrap();
            assert_eq!(
                replica.count.as_ref(),
                read.rows.first().map(|row| row.field(COUNT).unwrap())
            );
            assert_eq!(
                replica.rows,
                read.rows
                    .into_iter()
                    .map(|row| (row.id, row.record))
                    .collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn point_absence_and_caller_argument_clearance_match_fresh_reads() {
    let mut plan = fixture();
    let query = QueryId(1);
    let view = ViewId(1);
    let point = point_query();
    plan.views.insert(
        view,
        ViewDef {
            query,
            row_type: ROW,
            demand: Demand::Maintained,
            inputs: point.inputs.clone(),
            kept: None,
            template: None,
            label: LabelExpr::Dynamic,
        },
    );
    plan.queries.insert(query, point);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[55; 32]);
    let mut world = world(&labels);
    let mut subscriptions = SubscriptionManager::default();
    let target = key(&identity, 1);
    let grant = Atom::Service("read".into());
    let label = labels
        .intern(Label {
            confidentiality: vec![vec![grant.clone()]],
            ..Default::default()
        })
        .unwrap();
    let args = [Datum::new(
        Value::Reference(commonfabric_core_exec::Reference::Row(target.clone())),
        label,
    )];
    for id in 1..=3 {
        let viewer = session(&labels, "a", 0);
        let mut sub = request(&verified, viewer.clone());
        sub.view = view;
        sub.parameters = args.to_vec();
        subscriptions
            .subscribe(
                id,
                sub,
                &Evaluator::new(
                    &verified,
                    &world,
                    &viewer,
                    &identity,
                    &Default::default(),
                    &Default::default(),
                ),
                &mut labels,
                &mut Default::default(),
                65536,
            )
            .unwrap();
    }
    for present in [false, true] {
        if present {
            world.rows.insert(
                target.clone(),
                Row {
                    existence: labels.public(),
                    fields: [(KEY, Datum::new(Value::Int(17), labels.public()))].into(),
                },
            );
        }
        let access = |id| {
            let facts = if id == 2 { vec![] } else { vec![grant.clone()] };
            Ok(commonfabric_core_exec::cfc::Access {
                facts: facts.clone(),
                display: facts,
                ..Default::default()
            })
        };
        let mut counts = EvalCounters::default();
        let updates = subscriptions
            .tick(
                FrameSnapshot {
                    audit: None,
                    time: 0,
                    position: Default::default(),
                    access: &access,
                    plan: verify_plan(&plan).unwrap(),
                    world: &world,
                    space: &[1],
                    instance: &[2],
                    identity: &identity,
                    bindings: None,
                    policies: None,
                },
                &mut labels,
                &mut counts,
                65536,
            )
            .unwrap();
        assert_eq!(counts.query_evaluations, 2);
        for id in 1..=3 {
            let (clearance, _) = access(id).unwrap().clearances(0, Default::default());
            let viewer =
                Session::authenticated("a".into(), labels.public(), clearance, vec![0], vec![], 0);
            let read = Evaluator::new(
                &verified,
                &world,
                &viewer,
                &identity,
                &Default::default(),
                &Default::default(),
            )
            .query(query, &args, &mut labels, 65536, &mut Default::default());
            if id == 2 {
                assert!(matches!(read, Err(Refusal::Refused)));
                assert!(!updates.contains_key(&id));
            } else {
                let read = read.unwrap();
                let Some(Delta::Insert { row, record, .. }) = updates[&id].deltas.last() else {
                    panic!()
                };
                assert_eq!(*row, target.id);
                assert_eq!(*record, read.rows[0].record);
                assert_eq!(*record.value == Value::Undefined, !present);
            }
        }
    }
}

#[test]
fn ordinary_lookup_retains_the_source_on_a_miss_and_skip_audits_withheld_rows() {
    let mut plan = fixture();
    let source = RelationId(1);
    let ty = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Row {
        fields: [(KEY, field(REF))].into(),
    });
    let mut def = plan.relations[&REL].clone();
    def.row_type = ty;
    def.fields.get_mut(&KEY).unwrap().ty.ty = REF;
    plan.relations.insert(source, def);
    let lookup = QueryId(1);
    plan.queries.insert(
        lookup,
        QueryDef {
            parameters: vec![],
            nodes: vec![
                QueryNode {
                    row_type: ty,
                    operator: Operator::Scan { relation: source },
                },
                QueryNode {
                    row_type: ROW,
                    operator: Operator::Lookup {
                        from: QueryEdge {
                            node: NodeId(0),
                            row_type: ty,
                        },
                        field: KEY,
                    },
                },
            ],
            output: QueryEdge {
                node: NodeId(1),
                row_type: ROW,
            },
            inputs: [
                ViewInput::Relation { relation: source },
                ViewInput::ThroughField {
                    field: FieldUse {
                        relation: source,
                        field: KEY,
                    },
                    target: REL,
                },
            ]
            .into(),
            ..point_query()
        },
    );
    plan.relations.get_mut(&REL).unwrap().allow_skip = true;
    plan.queries.get_mut(&QUERY).unwrap().row_set_mode = RowSetMode::Skip;
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[55; 32]);
    let mut world = world(&labels);
    world.existence.insert(source, labels.public());
    world.field_labels.insert((source, KEY), labels.public());
    let target = key(&identity, 1);
    let owner = RowKey {
        relation: source,
        ..key(&identity, 2)
    };
    let link = Datum::new(
        Value::Reference(commonfabric_core_exec::Reference::Row(target)),
        labels.public(),
    );
    world.rows.insert(
        owner.clone(),
        Row {
            existence: labels.public(),
            fields: [(KEY, link)].into(),
        },
    );
    let secret = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("b".into())]],
            ..Default::default()
        })
        .unwrap();
    for i in 3..=4 {
        world.rows.insert(
            key(&identity, i),
            Row {
                existence: labels.public(),
                fields: [(
                    KEY,
                    Datum::new(
                        Value::Int(1),
                        if i == 3 {
                            secret.clone()
                        } else {
                            labels.public()
                        },
                    ),
                )]
                .into(),
            },
        );
    }
    let viewer = session(&labels, "a", 0);
    let bindings = Default::default();
    let writers = Default::default();
    let mut evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    let result = evaluator
        .query(lookup, &[], &mut labels, 65536, &mut Default::default())
        .unwrap();
    assert_eq!(result.rows.len(), 1);
    assert_eq!(result.rows[0].id, owner.id);
    assert_eq!(*result.rows[0].record.value, Value::Undefined);
    let skipped = std::cell::RefCell::new(Vec::new());
    let audit = |row: &RowKey| {
        skipped.borrow_mut().push(row.clone());
        Ok(())
    };
    evaluator.audit = Some(&audit);
    let result = evaluator
        .query(QUERY, &[], &mut labels, 65536, &mut Default::default())
        .unwrap();
    assert_eq!(*result.rows[0].field(COUNT).unwrap().value, Value::Int(1));
    assert_eq!(skipped.into_inner(), vec![key(&identity, 3)]);
}

#[test]
fn guarded_input_exposes_only_the_reason_at_the_verified_path() {
    use commonfabric_core_exec::{eval::OutputRow, runtime::QueryOrder};
    let mut plan = fixture();
    let available = TypeId(9);
    let reason = TypeId(10);
    let parameter = TypeId(11);
    plan.types.extend([
        TypeDef::Available { value: INT },
        TypeDef::UnavailableReason,
        TypeDef::Row {
            fields: [(KEY, field(available)), (COUNT, field(available))].into(),
        },
        TypeDef::Array { element: available },
        TypeDef::Signature {
            parameters: vec![available],
            result: reason,
        },
    ]);
    let input = InputId(0);
    plan.inputs.insert(
        input,
        InputDef {
            ty: TypeId(12),
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
        },
    );
    let consumer = FunctionId(3);
    plan.functions.push(Function {
        signature: TypeId(13),
        kind: FunctionKind::Pure,
        locals: vec![],
        calls: Default::default(),
        effects: Default::default(),
        result_label: LabelExpr::Dynamic,
        body: Block {
            parameters: vec![available],
            result: None,
            instructions: vec![instruction(
                Some(reason),
                Operation::ReasonOf {
                    input: ParameterId(0),
                },
            )],
            exit: Exit::Return {
                value: Some(ValueId(1)),
            },
        },
    });
    let query = QueryId(1);
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![Parameter {
                id: ParameterId(0),
                ty: parameter,
                source: ParameterSource::Caller,
            }],
            nodes: vec![
                QueryNode {
                    row_type: available,
                    operator: Operator::Input {
                        input,
                        arguments: Default::default(),
                    },
                },
                QueryNode {
                    row_type: reason,
                    operator: Operator::Map {
                        from: QueryEdge {
                            node: NodeId(0),
                            row_type: available,
                        },
                        function: consumer,
                        sub_key: None,
                    },
                },
            ],
            output: QueryEdge {
                node: NodeId(1),
                row_type: reason,
            },
            inputs: [ViewInput::Binding { input }].into(),
            guards: vec![GuardedInput {
                parameter: ParameterId(0),
                path: vec![KEY],
                consumer,
            }],
            identity: ElementIdentity::Untraced,
            ..point_query()
        },
    );
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "a", 0);
    let identity = SpaceIdentity::new(&[5; 32]);
    let world = world(&labels);
    let id = key(&identity, 1).id;
    let pending = Datum::new(Value::Reason(UnavailableReason::Pending), labels.public());
    let held = Datum::new(
        Value::Some(Datum::new(Value::Int(1), labels.public())),
        labels.public(),
    );
    let bindings = [(
        input,
        vec![OutputRow {
            id,
            order: std::rc::Rc::new(QueryOrder::Identity(id)),
            record: pending.clone(),
        }],
    )]
    .into();
    let authority = Default::default();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
    for guarded in [true, false] {
        let mut fields = [pending.clone(), held.clone()];
        if !guarded {
            fields.reverse();
        }
        let [a, b] = fields;
        let arg = Datum::new(
            Value::Record([(KEY.0, a), (COUNT.0, b)].into()),
            labels.public(),
        );
        let result = evaluator.query(query, &[arg], &mut labels, 65536, &mut Default::default());
        if guarded {
            assert_eq!(result.unwrap().rows[0].record, pending);
        } else {
            assert!(matches!(result, Err(Refusal::Refused)));
        }
    }
}

#[test]
fn sink_checks_require_the_destination_and_the_grammar() {
    use commonfabric_core_exec::cfc::sink_allowed;
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let secret = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        })
        .unwrap();
    let mut world = world(&labels);
    world.policies.insert(PolicyId(0), secret.clone());
    let trusted = SinkClass::Trusted {
        policy: PolicyId(0),
    };
    for (sink, text, private, expected) in [
        (SinkClass::Url, "https://example.org/path", false, true),
        (SinkClass::Url, "https://example.org/path", true, false),
        (SinkClass::Url, "https://", false, false),
        (SinkClass::Style, "color: red", false, true),
        (SinkClass::Style, "color: url(x)", false, false),
        (
            SinkClass::ComponentProperty {
                property: "value".into(),
            },
            "example",
            false,
            true,
        ),
        (
            SinkClass::ComponentProperty {
                property: "innerHTML".into(),
            },
            "example",
            false,
            false,
        ),
        (trusted, "example", true, true),
        (
            SinkClass::Trusted {
                policy: PolicyId(1),
            },
            "example",
            false,
            false,
        ),
    ] {
        let value = Datum::new(
            Value::Text(text.into()),
            if private {
                secret.clone()
            } else {
                labels.public()
            },
        );
        assert_eq!(
            sink_allowed(&sink, &value, &world, viewer.clearance(), &mut labels).unwrap(),
            expected
        );
    }
}

#[test]
fn mounted_references_route_both_field_and_verb_gestures() {
    use commonfabric_core_store::schema::Value as Stored;
    for verb in [true, false] {
        let mut plan = fixture();
        plan.types.push(TypeDef::Reference {
            kind: RefKind::Verb {
                signature: TypeId(6),
            },
        });
        plan.types.push(TypeDef::Reference {
            kind: RefKind::Writable {
                row_type: ROW,
                field: KEY,
            },
        });
        let ty = TypeId(plan.types.len() as u32);
        let link = if verb { TypeId(9) } else { REF };
        plan.types.push(TypeDef::Row {
            fields: [(KEY, field(INT)), (COUNT, field(link))].into(),
        });
        let rel = RelationId(1);
        let mut def = plan.relations[&REL].clone();
        def.row_type = ty;
        let mut second = def.fields[&KEY].clone();
        second.ty = field(link);
        def.fields.insert(COUNT, second);
        plan.relations.insert(rel, def);
        let binding = scan_template(&mut plan, rel, ty);
        binding.prediction = Prediction::ConfirmedOnly;
        binding.target = if verb {
            EventBindingTarget::VerbRef {
                reference: Binding::Column { field: COUNT },
            }
        } else {
            EventBindingTarget::FieldRef {
                reference: Binding::FieldRef {
                    row: COUNT,
                    field: KEY,
                },
            }
        };
        verify_plan(&plan).unwrap();
        let mut first = baseline(&plan);
        let mut row = confirmed(2, 1);
        row.relation = rel;
        row.row.fields.insert(COUNT.0, Stored::Ref([1; 32]));
        first.rows.push(row);
        let mut core = BrowserCore::default();
        core.first(first).unwrap();
        let instance = hole(&core.tick(0.).unwrap(), 7);
        let event = core.submit(click(instance), 1.).unwrap().event.unwrap();
        match event.target.unwrap() {
            Target::Verb(id) if verb => assert_eq!(*id.as_bytes(), [1; 32]),
            Target::Field(key, KEY) if !verb => {
                assert_eq!(key.relation, REL);
                assert_eq!(*key.id.as_bytes(), [1; 32]);
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn predicted_owner_uses_site_and_ordinal_and_missing_allocations_cancel_dependents() {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    for allocated in [false, true] {
        let mut first = baseline(&plan);
        first.rows.clear();
        let mut core = BrowserCore::default();
        core.first(first).unwrap();
        let [Change::Mount { instance, .. }] = core.tick(0.).unwrap().changes[..] else {
            panic!()
        };
        let create = core.submit(click(instance), 1.).unwrap().event.unwrap();
        let follow = core.submit(click(instance), 2.).unwrap().event.unwrap();
        assert_eq!(follow.dependencies, vec![create.id.clone()]);
        assert_eq!(follow.causes.len(), 1);
        let (provisional, cause) = follow.causes.iter().next().unwrap();
        assert_eq!(follow.owning_row, Some(*provisional.as_bytes()));
        assert_eq!(
            cause,
            &AllocationCause {
                event: create.id.clone(),
                site: SiteId([3; 32]),
                ordinal: 0
            }
        );
        let mut allocations = vec![Allocation {
            site: SiteId([4; 32]),
            ordinal: 0,
            confirmed: [9; 32],
        }];
        if allocated {
            allocations.push(Allocation {
                site: SiteId([3; 32]),
                ordinal: 0,
                confirmed: [8; 32],
            });
        }
        let settlement = Settlement {
            id: create.id,
            outcome: Outcome::Committed,
            allocations,
        };
        for sequence in 2..=3 {
            core.frame(Frame {
                sequence,
                plans: vec![],
                deltas: vec![],
                settlements: vec![settlement.clone()],
            })
            .unwrap();
            let batch = core.tick(3.).unwrap();
            assert_eq!(
                batch.changes.iter().any(
                    |change| matches!(change,Change::Refused{event:Some(id)} if id==&follow.id)
                ),
                !allocated && sequence == 2
            );
        }
    }
}

#[test]
fn mixed_scope_commits_finalize_session_rows_and_refusals_discard_them() {
    let mut plan = fixture();
    let local = RelationId(1);
    let mut def = plan.relations[&REL].clone();
    def.scope = Scope::PerSession;
    plan.relations.insert(local, def);
    plan.functions[0].effects.reads.relations.insert(local);
    plan.functions[0].effects.reads.fields.insert(FieldUse {
        relation: local,
        field: KEY,
    });
    plan.queries
        .get_mut(&QUERY)
        .unwrap()
        .inputs
        .insert(ViewInput::Relation { relation: local });
    plan.functions[2].effects.reads.relations.insert(local);
    let handler = &mut plan.functions[1];
    handler.body.instructions.push(instruction(
        Some(REF),
        Operation::RowCreate {
            relation: local,
            site: SiteId([4; 32]),
            record: ValueId(0),
        },
    ));
    handler.effects.creates.insert(local);
    plan.handlers.get_mut(&HANDLER).unwrap().effects = handler.effects.clone();
    plan.interface.verbs.get_mut(&VerbId(0)).unwrap().effects = handler.effects.clone();
    scan_template(&mut plan, local, ROW);
    verify_plan(&plan).unwrap();
    for outcome in [Outcome::Refused, Outcome::Committed] {
        let mut core = BrowserCore::default();
        core.first(baseline(&plan)).unwrap();
        let [Change::Mount { instance, .. }] = core.tick(0.).unwrap().changes[..] else {
            panic!()
        };
        let result = core.submit(click(instance), 1.).unwrap();
        hole(&result.render, 7);
        core.frame(Frame {
            sequence: 2,
            plans: vec![],
            deltas: vec![],
            settlements: vec![Settlement {
                id: result.event.unwrap().id,
                outcome,
                allocations: vec![],
            }],
        })
        .unwrap();
        let batch = core.tick(2.).unwrap();
        assert_eq!(batch.changes.iter().any(|change|matches!(change,Change::SetHole{value,..} if *value.value==Value::Undefined)),outcome==Outcome::Refused);
        let mut sibling = baseline(&plan);
        sibling.subscription.id = 2;
        sibling.sequence = 3;
        core.first(sibling).unwrap();
        let sibling = core.tick(3.).unwrap();
        assert_eq!(
            sibling.changes.iter().any(
                |change| matches!(change,Change::SetHole{value,..} if *value.value==Value::Int(7))
            ),
            outcome == Outcome::Committed
        );
        core.unsubscribe(1);
        assert!(core.tick(4.).unwrap().changes.is_empty());
    }
}

fn delta(sequence: u64, edits: Vec<RowEdit>) -> Frame {
    Frame {
        sequence,
        plans: vec![],
        settlements: vec![],
        deltas: vec![ConfirmedDelta {
            subscription: 1,
            space_position: sequence,
            user_position: None,
            request_id: None,
            policy: Some(Default::default()),
            edits,
        }],
    }
}

fn settled(sequence: u64, id: Vec<u8>, outcome: Outcome) -> Frame {
    Frame {
        sequence,
        plans: vec![],
        settlements: vec![Settlement {
            id,
            outcome,
            allocations: vec![],
        }],
        deltas: vec![],
    }
}

#[test]
fn retiring_the_newest_grant_or_policy_never_reopens_a_sibling() {
    let plan = fixture();
    for grants in [true, false] {
        let mut core = BrowserCore::default();
        core.first(baseline(&plan)).unwrap();
        let old = hole(&core.tick(0.).unwrap(), 1);
        let mut newer = baseline(&plan);
        newer.sequence = 2;
        newer.subscription.id = 2;
        core.first(newer).unwrap();
        core.tick(0.).unwrap();
        let mut frame = delta(3, vec![]);
        frame.deltas[0].subscription = 2;
        let position = &mut frame.deltas[0].policy.as_mut().unwrap().position;
        if grants {
            position.grants = 1;
        } else {
            position.policy = 1;
        }
        core.frame(frame).unwrap();
        assert!(
            core.tick(1.).unwrap().changes.iter().any(
                |c| matches!(c,Change::Unmount{instance:InstanceRef::Explicit(id)} if *id==old)
            )
        );
        core.unsubscribe(2);
        assert!(core.tick(2.).unwrap().changes.is_empty());
        assert!(core.submit(click(old), 2.).is_err());
        let mut independent = baseline(&plan);
        independent.subscription.id = 3;
        independent.subscription.space = vec![2];
        independent.sequence = 4;
        core.first(independent).unwrap();
        let batch = core.tick(3.).unwrap();
        assert_eq!(
            batch
                .changes
                .iter()
                .filter(|c| matches!(c, Change::Mount { .. }))
                .count(),
            1
        );
    }
}

#[test]
fn stored_expiry_is_exclusive_and_support_never_contributes_to_a_group() {
    let plan = fixture();
    let mut first = baseline(&plan);
    first.rows[0].row.expiry = Some(2);
    let verified = verify_plan(&plan).unwrap();
    first.policy.time = 2;
    let release = release::Release {
        plan: &verified,
        policy: &first.policy,
        session: &first.session,
    };
    assert!(release.first(&first, &[], &[], false).is_err());
    first.policy.time = 1;
    let mut core = BrowserCore::default();
    core.first_with_support(first, vec![confirmed(2, 1)], vec![])
        .unwrap();
    hole(&core.tick(1000.).unwrap(), 1);
    assert_eq!(core.next_deadline(1000.), Some(2));
    assert!(core.tick(1999.).unwrap().changes.is_empty());
    let batch = core.tick(2000.).unwrap();
    assert!(
        batch
            .changes
            .iter()
            .any(|c| matches!(c,Change::SetHole{value,..} if *value.value==Value::Undefined))
    );
    assert_eq!(core.next_deadline(2000.), None);
}

#[test]
fn release_checks_the_subscribed_projection_even_when_its_field_is_derived() {
    let mut plan = fixture();
    let mut unrelated = plan.templates[&TemplateId(0)].clone();
    unrelated.holes.get_mut(&HoleId(0)).unwrap().sink = SinkClass::Url;
    unrelated.root = TemplateNode::Element {
        tag: "a".into(),
        attributes: [("href".into(), Attribute::Hole { hole: HoleId(0) })].into(),
        children: vec![],
        events: BTreeMap::new(),
    };
    plan.templates.insert(TemplateId(1), unrelated);
    for active in [false, true] {
        // The inactive template collides with a stored column. The active
        // template routes the derived count, which has no stored column.
        plan.templates
            .get_mut(&TemplateId(1))
            .unwrap()
            .holes
            .get_mut(&HoleId(0))
            .unwrap()
            .field = if active { COUNT } else { KEY };
        plan.views.get_mut(&VIEW).unwrap().template = Some(TemplateId(active as u32));
        let verified = verify_plan(&plan).unwrap();
        let first = baseline(&plan);
        let release = release::Release {
            plan: &verified,
            policy: &first.policy,
            session: &first.session,
        };
        assert_eq!(release.first(&first, &[], &[], false).is_ok(), !active);
        let mut only_support = first.clone();
        only_support.rows.clear();
        assert_eq!(
            release
                .first(&only_support, &first.rows, &[], false)
                .is_ok(),
            !active
        );
    }
}

fn linked_plan() -> ExecutablePlan {
    let mut plan = fixture();
    let ty = TypeId(9);
    plan.types.extend([
        TypeDef::Row {
            fields: [(KEY, field(INT)), (COUNT, field(TypeId(10)))].into(),
        },
        TypeDef::Reference {
            kind: RefKind::RowRef { row_type: ty },
        },
    ]);
    let mut relation = plan.relations[&REL].clone();
    relation.row_type = ty;
    let mut link = relation.fields[&KEY].clone();
    link.ty = field(TypeId(10));
    relation.fields.insert(COUNT, link);
    plan.relations.insert(RelationId(1), relation);
    scan_template(&mut plan, RelationId(1), ty);
    plan
}

fn linked(id: u8, target: u8) -> ConfirmedRow {
    let mut row = confirmed(id, 1);
    row.relation = RelationId(1);
    row.row.fields.insert(
        COUNT.0,
        commonfabric_core_store::schema::Value::Ref([target; 32]),
    );
    row
}

#[test]
fn checked_frames_require_this_recipients_prior_rows_and_event() {
    use release::*;
    let plan = linked_plan();
    let verified = verify_plan(&plan).unwrap();
    let mut first = baseline(&plan);
    first.rows = vec![linked(1, 1)];
    let release = Release {
        plan: &verified,
        policy: &first.policy,
        session: &first.session,
    };
    let mut state = Recipient::new(first.session.clone());
    state
        .admit(&release.first(&first, &[], &[], false).unwrap())
        .unwrap();
    state.pending(1, vec![1]).unwrap();
    let other = BrowserSession {
        id: vec![2],
        principal: "someone else".into(),
    };
    let foreign = [(
        1,
        Release {
            plan: &verified,
            policy: &first.policy,
            session: &other,
        },
    )]
    .into();
    let releases = [(1, release)].into();
    let valid = delta(2, vec![RowEdit::Put(Box::new(linked(2, 1)))]);
    assert!(CheckedFrame::check(&valid, &[], &state, &foreign).is_err());
    let state = CheckedFrame::check(&valid, &[], &state, &releases)
        .unwrap()
        .into_recipient();
    for edit in [
        RowEdit::Remove {
            relation: REL,
            id: [2; 32],
        },
        RowEdit::Remove {
            relation: RelationId(1),
            id: [3; 32],
        },
        RowEdit::Put(Box::new(linked(2, 3))),
    ] {
        assert!(CheckedFrame::check(&delta(3, vec![edit]), &[], &state, &releases).is_err());
    }
    let remove = delta(
        3,
        vec![RowEdit::Remove {
            relation: RelationId(1),
            id: [2; 32],
        }],
    );
    let removed = CheckedFrame::check(&remove, &[], &state, &releases)
        .unwrap()
        .into_recipient();
    let mut commit = settled(4, vec![1], Outcome::Committed);
    commit.settlements[0].allocations.push(Allocation {
        site: SiteId([3; 32]),
        ordinal: 0,
        confirmed: [2; 32],
    });
    assert!(CheckedFrame::check(&commit, &[], &state, &releases).is_ok());
    assert!(CheckedFrame::check(&commit, &[], &removed, &releases).is_err());
    commit.settlements[0].id = vec![2];
    assert!(CheckedFrame::check(&commit, &[], &state, &releases).is_err());
}

#[test]
fn the_author_represented_principal_and_writer_have_independent_requirements() {
    let mut plan = fixture();
    let roles = ["author", "subject", "writer"];
    for (i, role) in roles.iter().enumerate() {
        plan.policies.insert(
            PolicyId(i as u32),
            PolicyDef {
                confidentiality: Confidentiality {
                    clauses: [PolicyClause {
                        alternatives: [PolicyAtom {
                            kind: atom_kind::SERVICE,
                            parameters: vec![AtomParameter::Principal {
                                value: (*role).into(),
                            }],
                            guards: Default::default(),
                            evidence: Default::default(),
                        }]
                        .into(),
                    }]
                    .into(),
                },
                integrity: IntegrityExpr::None,
                authorship: None,
                represented_principal: None,
                authorized_writers: None,
            },
        );
    }
    let policies = &mut plan.relations.get_mut(&REL).unwrap().policies;
    policies.authorship = Some(PolicyId(0));
    policies.represented_principal = Some(PolicyId(1));
    policies.authorized_writers = Some(PolicyId(2));
    for omit in 0..=roles.len() {
        let mut core = BrowserCore::default();
        let mut first = baseline(&plan);
        for (i, role) in roles.iter().enumerate() {
            if i != omit {
                first
                    .policy
                    .access
                    .facts
                    .push(Atom::Service((*role).into()));
            }
        }
        core.first(first).unwrap();
        let instance = hole(&core.tick(0.).unwrap(), 1);
        assert_eq!(
            core.submit(click(instance), 1.).is_ok(),
            omit == roles.len()
        );
    }
}

// The visible row supplies a scalar argument and a reference to the session
// row to edit. The handler also creates a durable row in the same transaction.
fn mixed_editor() -> ExecutablePlan {
    let mut plan = linked_plan();
    let local = RelationId(1);
    plan.relations.get_mut(&local).unwrap().scope = Scope::PerSession;
    let param = ParameterId(1);
    let input = InputId(0);
    plan.inputs.insert(
        input,
        InputDef {
            ty: TypeId(10),
            kind: InputKind::Reference {
                reads: [KEY].into(),
                writes: [KEY].into(),
            },
            default: None,
            requires_integrity: None,
        },
    );
    plan.types.extend([
        TypeDef::Signature {
            parameters: vec![ROW, TypeId(10)],
            result: UNIT,
        },
        TypeDef::Reference {
            kind: RefKind::Verb {
                signature: TypeId(6),
            },
        },
    ]);
    let function = &mut plan.functions[1];
    function.signature = TypeId(11);
    function.body.parameters.push(TypeId(10));
    function
        .effects
        .writes_through_parameters
        .insert(param, [KEY].into());
    function.effects.writes.insert(FieldUse {
        relation: local,
        field: KEY,
    });
    function.body.instructions.extend([
        instruction(
            Some(INT),
            Operation::Constant {
                constant: ConstantId(0),
            },
        ),
        instruction(
            None,
            Operation::RowSet {
                row: ValueId(1),
                field: KEY,
                value: ValueId(3),
            },
        ),
    ]);
    let handler = plan.handlers.get_mut(&HANDLER).unwrap();
    handler.state.insert(param, input);
    handler.effects = function.effects.clone();
    plan.interface.verbs.get_mut(&VerbId(0)).unwrap().effects = function.effects.clone();
    let binding = scan_template(&mut plan, local, TypeId(9));
    binding
        .arguments
        .insert(KEY, EventArgument::Column { field: KEY });
    binding.target = EventBindingTarget::VerbRef {
        reference: Binding::Verb {
            handler: HANDLER,
            state: [(param, Binding::Column { field: COUNT })].into(),
        },
    };
    binding.prediction = Prediction::ConfirmedOnly;
    plan
}

#[test]
fn refusing_a_scalar_source_cancels_follow_up_gestures() {
    let plan = mixed_editor();
    verify_plan(&plan).unwrap();
    let mut first = baseline(&plan);
    first.rows = vec![linked(1, 1)];
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let instance = hole(&core.tick(0.).unwrap(), 7);
    let a = core.submit(click(instance), 1.).unwrap().event.unwrap();
    let b = core.submit(click(instance), 2.).unwrap().event.unwrap();
    assert_eq!(b.dependencies, vec![a.id.clone()]);
    core.frame(settled(2, a.id, Outcome::Refused)).unwrap();
    assert!(
        core.tick(3.)
            .unwrap()
            .changes
            .iter()
            .any(|c| matches!(c,Change::Refused{event:Some(id)} if *id==b.id))
    );
}

#[test]
fn a_missing_support_row_sends_the_event_without_partial_prediction() {
    let plan = mixed_editor();
    let mut first = baseline(&plan);
    first.rows = vec![linked(1, 2)];
    let mut support = linked(2, 2);
    support.row.expiry = Some(1);
    let mut core = BrowserCore::default();
    core.first_with_support(first, vec![support], vec![])
        .unwrap();
    let instance = hole(&core.tick(0.).unwrap(), 7);
    let submission = core.submit(click(instance), 1000.).unwrap();
    let event = submission.event.unwrap();
    assert!(submission.render.changes.is_empty());
    assert!(event.causes.is_empty());
    assert_eq!(*event.arguments[&KEY.0].value, Value::Int(7));
    core.frame(settled(2, event.id, Outcome::Committed))
        .unwrap();
    assert!(core.tick(1001.).unwrap().changes.is_empty());
}

#[test]
fn repeatedly_finalizing_one_session_field_does_not_consume_pending_capacity() {
    let plan = mixed_editor();
    let mut first = baseline(&plan);
    let mut row = linked(1, 1);
    row.row
        .fields
        .insert(KEY.0, commonfabric_core_store::schema::Value::Int(4));
    first.rows = vec![row];
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let instance = hole(&core.tick(0.).unwrap(), 4);
    for i in 1..=1026 {
        let event = core
            .submit(click(instance), i as f64)
            .unwrap()
            .event
            .unwrap();
        assert_eq!(
            *event.arguments[&0].value,
            Value::Int(if i == 1 { 4 } else { 7 })
        );
        core.frame(settled(i + 1, event.id, Outcome::Committed))
            .unwrap();
        let batch = core.tick(i as f64).unwrap();
        if i == 1 {
            hole(&batch, 7);
        } else {
            assert!(batch.changes.is_empty());
        }
    }
}

#[test]
fn a_new_allocation_on_replay_can_be_named_then_settled() {
    let mut plan = fixture();
    let binding = scan_template(&mut plan, REL, ROW);
    binding.lookups.push(EventLookup {
        query: QUERY,
        parameters: Default::default(),
    });
    plan.types.push(TypeDef::Bool);
    plan.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 0 },
    });
    let function = &mut plan.functions[1];
    function.effects.reads.queries.insert(QUERY);
    function.effects.reads.relations.insert(REL);
    let arm = |exit| {
        Box::new(Arm {
            arguments: vec![],
            body: Block {
                parameters: vec![],
                result: None,
                instructions: vec![],
                exit,
            },
        })
    };
    function.body.instructions.splice(
        0..0,
        [
            instruction(
                Some(TypeId(7)),
                Operation::Query {
                    query: QUERY,
                    arguments: vec![],
                    cardinality: Cardinality::Many,
                },
            ),
            instruction(Some(INT), Operation::ArrayLen { array: ValueId(1) }),
            instruction(
                Some(INT),
                Operation::Constant {
                    constant: ConstantId(1),
                },
            ),
            instruction(
                Some(TypeId(9)),
                Operation::IntCompare {
                    op: Comparison::Equal,
                    left: ValueId(2),
                    right: ValueId(3),
                },
            ),
            instruction(
                None,
                Operation::If {
                    condition: ValueId(4),
                    yes: arm(Exit::Yield { value: None }),
                    no: arm(Exit::Return { value: None }),
                },
            ),
        ],
    );
    plan.handlers.get_mut(&HANDLER).unwrap().effects = function.effects.clone();
    plan.interface.verbs.get_mut(&VerbId(0)).unwrap().effects = function.effects.clone();
    verify_plan(&plan).unwrap();
    let mut core = BrowserCore::default();
    core.first(baseline(&plan)).unwrap();
    let instance = hole(&core.tick(0.).unwrap(), 7);
    let creator = core.submit(click(instance), 1.).unwrap().event.unwrap();
    core.frame(delta(
        2,
        vec![RowEdit::Remove {
            relation: REL,
            id: [1; 32],
        }],
    ))
    .unwrap();
    core.tick(2.).unwrap();
    let follow = core.submit(click(instance), 3.).unwrap().event.unwrap();
    assert_eq!(follow.dependencies, vec![creator.id.clone()]);
    assert_eq!(follow.causes.len(), 1);
    let mut commit = settled(3, creator.id, Outcome::Committed);
    commit.settlements[0].allocations.push(Allocation {
        site: SiteId([3; 32]),
        ordinal: 0,
        confirmed: [8; 32],
    });
    core.frame(commit).unwrap();
    assert!(
        !core
            .tick(4.)
            .unwrap()
            .changes
            .iter()
            .any(|c| matches!(c, Change::Refused { .. }))
    );
    core.frame(settled(4, follow.id.clone(), Outcome::Refused))
        .unwrap();
    assert!(
        core.tick(5.)
            .unwrap()
            .changes
            .iter()
            .any(|c| matches!(c,Change::Refused{event:Some(id)} if *id==follow.id))
    );
}

#[test]
fn a_commit_between_paints_finalizes_the_replayed_value_at_the_original_event_time() {
    let mut plan = mixed_editor();
    let stamp = FieldId(2);
    let time = TypeId(13);
    plan.types.push(TypeDef::Time);
    let TypeDef::Row { fields } = &mut plan.types[9] else {
        unreachable!()
    };
    fields.insert(stamp, field(time));
    let local = RelationId(1);
    let def = plan.relations.get_mut(&local).unwrap();
    let mut column = def.fields[&KEY].clone();
    column.ty = field(time);
    def.fields.insert(stamp, column);
    let InputKind::Reference { writes, .. } = &mut plan.inputs.get_mut(&InputId(0)).unwrap().kind
    else {
        unreachable!()
    };
    writes.insert(stamp);
    let function = &mut plan.functions[1];
    function
        .effects
        .reads
        .through_parameters
        .insert(ParameterId(1), [KEY].into());
    function
        .effects
        .writes_through_parameters
        .get_mut(&ParameterId(1))
        .unwrap()
        .insert(stamp);
    function.effects.context.insert(ContextValue::Time);
    function.body.instructions[1] = instruction(
        Some(INT),
        Operation::RowGet {
            row: ValueId(1),
            field: KEY,
        },
    );
    function.body.instructions.extend([
        instruction(
            Some(time),
            Operation::Context {
                value: ContextValue::Time,
            },
        ),
        instruction(
            None,
            Operation::RowSet {
                row: ValueId(1),
                field: stamp,
                value: ValueId(4),
            },
        ),
    ]);
    plan.handlers.get_mut(&HANDLER).unwrap().effects = function.effects.clone();
    plan.interface.verbs.get_mut(&VerbId(0)).unwrap().effects = function.effects.clone();
    let template = plan.templates.get_mut(&TemplateId(0)).unwrap();
    template.holes.insert(
        HoleId(1),
        Hole {
            field: stamp,
            ty: time,
            sink: SinkClass::Text,
        },
    );
    let TemplateNode::Element { children, .. } = &mut template.root else {
        unreachable!()
    };
    children.push(TemplateNode::Hole { hole: HoleId(1) });
    verify_plan(&plan).unwrap();
    let mut first = baseline(&plan);
    let mut row = linked(1, 1);
    row.row
        .fields
        .insert(stamp.0, commonfabric_core_store::schema::Value::Int(0));
    first.rows = vec![row.clone()];
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let instance = hole(&core.tick(0.).unwrap(), 7);
    let event = core.submit(click(instance), 3000.).unwrap().event.unwrap();
    row.row.version = 2;
    row.row
        .fields
        .insert(KEY.0, commonfabric_core_store::schema::Value::Int(11));
    let mut update = delta(2, vec![RowEdit::Put(Box::new(row))]);
    update.deltas[0].policy.as_mut().unwrap().time = 10;
    core.frame(update).unwrap();
    core.frame(settled(3, event.id, Outcome::Committed))
        .unwrap();
    let batch = core.tick(12000.).unwrap();
    hole(&batch, 11);
    assert!(
        batch
            .changes
            .iter()
            .any(|c| matches!(c,Change::SetHole{value,..} if *value.value==Value::Time(3)))
    );
}
