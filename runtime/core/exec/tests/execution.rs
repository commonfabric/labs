use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_exec::runtime::{Destination, RunFault, WritePolicy};
use commonfabric_core_exec::{
    Datum, Refusal, Row, RowKey, Value, World,
    cfc::Session,
    client::*,
    eval::{EvalCounters, Evaluator},
    render::{Change, InstanceRef},
    subs::{Delta, FrameSnapshot, Subscription, SubscriptionManager, ViewWindow},
};
use commonfabric_core_ir::{
    identity::{Cause, SpaceIdentity, mint, mint_in_event},
    plan::*,
};
use commonfabric_core_kernel::{
    Atom, Clearance, Label, LabelDictionary, MemoPosition, make_principal,
};
use commonfabric_core_reference::plan_exec::{
    self as oracle, Environment, LibraryOp, interpret, interpret_query,
};

fn ended_session() -> commonfabric_core_store::schema::outcome::ReceivedReason {
    use commonfabric_core_store::schema::outcome::Reason;
    Reason::session(commonfabric_core_store::schema::outcome::SessionReason::Ended).into()
}

fn refusal_outcome() -> Outcome {
    Outcome::Refused(ended_session())
}

fn oracle_world(world: &World) -> oracle::World {
    let public = LabelDictionary::new().public();
    let time = oracle::Datum::new(oracle::Value::Time(0), public);
    let mut result = oracle::World {
        context: [(ContextValue::Time, time)].into(),
        existence: BTreeMap::clone(&world.existence),
        policies: world
            .policies
            .iter()
            .map(|(&id, label)| (id, label.clone()))
            .collect(),
        field_labels: BTreeMap::clone(&world.field_labels),
        integrity: BTreeMap::clone(&world.integrity),
        existence_ceilings: world
            .existence_ceilings
            .iter()
            .map(|(&id, label)| (id, label.clone()))
            .collect(),
        query_parameters: world
            .query_parameters
            .iter()
            .map(|(key, value)| (*key, oracle_value(value)))
            .collect(),
        ..Default::default()
    };
    result
        .row_order
        .extend(world.row_order.iter().map(|(key, value)| {
            (
                oracle::RowKey {
                    relation: key.relation,
                    id: key.id,
                },
                value.clone(),
            )
        }));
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
                    .map(|(field, datum)| (*field, oracle_value(datum)))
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
        Clearance::new(
            &make_principal(0, &facts),
            &[],
            MemoPosition::default(),
            None,
        ),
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
                delegate: None,
                origin: Default::default(),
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
fn session_admission_distinguishes_handler_ids_from_verb_ids() {
    let mut plan = fixture();
    let exported = HandlerId(3);
    let internal = HandlerId(17);
    let verb = VerbId(internal.0);
    let mut export = plan.interface.verbs.remove(&VerbId(0)).unwrap();
    export.handler = exported;
    plan.interface.verbs.insert(verb, export);
    plan.handlers.get_mut(&HANDLER).unwrap().exported_verb = None;
    let mut def = plan.handlers[&HANDLER].clone();
    def.bound = false;
    plan.handlers.insert(internal, def.clone());
    def.exported_verb = Some(verb);
    plan.handlers.insert(exported, def);
    let checked = verify_plan(&plan).unwrap();
    assert!(checked.session_handler(HANDLER).is_some());
    assert!(checked.session_handler(exported).is_some());
    assert!(checked.session_handler(internal).is_none());
    assert!(checked.session_handler(HandlerId(99)).is_none());
}

#[test]
fn only_a_refused_subscription_ends_the_view_and_neither_reply_refuses_an_action() {
    let mut core = BrowserCore::default();
    core.first(baseline(&fixture())).unwrap();
    core.tick(1.).unwrap();
    core.refusal(2, 1, 2, false, true).unwrap();
    assert!(core.tick(2.).unwrap().changes.is_empty());
    core.refusal(3, 1, 3, false, false).unwrap();
    let changes = core.tick(3.).unwrap().changes;
    assert!(changes.contains(&Change::Ended { subscription: 1 }));
    assert!(changes.iter().any(|c| matches!(c, Change::Unmount { .. })));
    assert!(!changes.iter().any(|c| matches!(c, Change::Refused { .. })));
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
            session: vec![],
            window: None,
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
            outcome: refusal_outcome(),
            allocations: vec![],
        }],
    })
    .unwrap();
    let rollback = core.tick(1800.0).unwrap();
    assert_eq!(hole(&rollback, 2), instance);
    assert!(rollback.changes.contains(&Change::Refused {
        event: Some(event.id),
        reason: ended_session(),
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
        assert!(matches!(result, Err(Refusal::Denied(_))));
    }
}

/// The compiler makes no such plan. A plan can group by a record that it does
/// not read, and which rows share a group still depends on what is in it.
#[test]
fn a_group_has_the_labels_of_the_values_in_its_key() {
    use commonfabric_core_exec::{eval::OutputRow, runtime::QueryOrder};
    let mut plan = fixture();
    let author = plan_type(
        &mut plan,
        TypeDef::Record {
            fields: [(KEY.0, field(INT))].into(),
        },
    );
    let note = plan_type(
        &mut plan,
        TypeDef::Record {
            fields: [(KEY.0, field(author))].into(),
        },
    );
    let notes = plan_type(&mut plan, TypeDef::Array { element: note });
    let group = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: [(KEY, field(author)), (COUNT, field(INT))].into(),
        },
    );
    let input = InputId(0);
    plan.inputs.insert(
        input,
        InputDef {
            wish: None,
            scope: None,
            ty: notes,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
        },
    );
    let mut by = PureBody::new(vec![note]);
    let value = by.add(
        author,
        Operation::RecordGet {
            record: ValueId(0),
            field: KEY.0,
        },
    );
    let by = by.finish(&mut plan, author, value);
    let count = Aggregate {
        kind: AggregateKind::Count,
        value: None,
        predicate: None,
        empty: None,
    };
    let query = QueryId(1);
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![],
            nodes: vec![
                QueryNode {
                    row_type: note,
                    operator: Operator::Input {
                        input,
                        arguments: Default::default(),
                    },
                },
                QueryNode {
                    row_type: group,
                    operator: Operator::Group {
                        from: edge(0, note),
                        key: by,
                        aggregates: [(COUNT, count)].into(),
                        site: SiteId([35; 32]),
                    },
                },
            ],
            output: edge(1, group),
            inputs: [ViewInput::Binding { input }].into(),
            identity: ElementIdentity::Untraced,
            ..point_query()
        },
    );
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let reader = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[5; 32]);
    let world = world(&labels);
    let authority = Default::default();
    let public = labels.public();
    let mut owned_by = |user: &str| {
        let label = Label {
            confidentiality: vec![vec![Atom::User(user.into())]],
            ..Default::default()
        };
        labels.intern(label).unwrap()
    };
    let (own, other) = (owned_by("reader"), owned_by("other"));
    let record = |value: Datum| Datum::new(Value::Record([(KEY.0, value)].into()), public.clone());
    for (label, authors, counts) in [
        (&public, [7, 7], vec![2]),
        (&own, [7, 7], vec![2]),
        (&own, [7, 8], vec![1, 1]),
        // Nobody learns whether two values are equal that they may not read.
        (&other, [7, 7], vec![]),
        (&other, [7, 8], vec![]),
    ] {
        let rows = authors.iter().enumerate().map(|(i, &author)| {
            let id = key(&identity, i as u64).id;
            OutputRow {
                id,
                order: std::rc::Rc::new(QueryOrder::Ordinal(i as u64)),
                record: record(record(Datum::new(Value::Int(author), label.clone()))),
            }
        });
        let bindings = [(input, rows.collect())].into();
        let evaluator =
            Evaluator::new(&verified, &world, &reader, &identity, &bindings, &authority);
        let result = evaluator.query(query, &[], &mut labels, 65_536, &mut Default::default());
        if counts.is_empty() {
            assert!(matches!(result, Err(Refusal::Denied(_))), "{authors:?}");
            continue;
        }
        let output = result.unwrap();
        let mut found: Vec<_> = output
            .rows
            .iter()
            .map(|row| {
                assert_eq!(row.record.label, *label, "{authors:?}");
                let count = row.field(COUNT).unwrap();
                assert_eq!(count.label, *label, "{authors:?}");
                let Value::Int(count) = *count.value else {
                    panic!("expected a count");
                };
                count
            })
            .collect();
        found.sort_unstable();
        assert_eq!(found, counts, "{authors:?}");
        assert_eq!(output.existence, *label, "{authors:?}");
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
            assert!(
                matches!(
                    evaluator.handler(HANDLER, vec![event], 1, &mut labels, 256),
                    Err(Refusal::Denied(_))
                ),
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
            wish: None,
            scope: None,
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
fn call_29_nested_calls_and_array_construction_report_profile_depths() {
    use commonfabric_core_exec::runtime::Limit;
    use commonfabric_core_oplib::collections::MAX_DEPTH;
    let mut plan = fixture();
    let mut callee = PureBody::new(vec![INT]).finish(&mut plan, INT, ValueId(0));
    for _ in 0..16 {
        let mut body = PureBody::new(vec![INT]);
        let value = body.add(
            INT,
            Operation::Call {
                function: callee,
                arguments: vec![ValueId(0)],
            },
        );
        let caller = body.finish(&mut plan, INT, value);
        plan.functions[caller.0 as usize].calls.insert(callee);
        callee = caller;
    }
    let mut body = PureBody::new(vec![INT]);
    let (mut ty, mut value) = (INT, ValueId(0));
    for _ in 0..=MAX_DEPTH {
        ty = plan_type(&mut plan, TypeDef::Array { element: ty });
        value = body.add(
            ty,
            Operation::ArrayNew {
                elements: vec![value],
            },
        );
    }
    let deep = body.finish(&mut plan, ty, value);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[5; 32]);
    let world = world(&labels);
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let eval = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
    for (function, bound) in [
        (callee, (Limit::CallDepth, 16)),
        (deep, (Limit::ValueDepth, MAX_DEPTH as u64)),
    ] {
        let input = Datum::new(Value::Int(1), labels.public());
        let run = eval
            .function(function, vec![input], &mut labels, 1_000_000)
            .unwrap();
        assert!(run.result.is_err());
        assert_eq!(run.bound, Some(bound));
    }
}

#[test]
fn call_29_nested_query_preserves_value_bytes() {
    use commonfabric_core_exec::runtime::Limit;
    use commonfabric_core_oplib::collections::MAX_VALUE_BYTES;
    let mut plan = fixture();
    let reader = query_reader(&mut plan, QUERY);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[5; 32]);
    let mut w = world(&labels);
    for n in 0..=MAX_VALUE_BYTES / 256 {
        let mut id = [0; 32];
        id[..8].copy_from_slice(&(n as u64).to_le_bytes());
        w.rows.insert(
            RowKey {
                relation: REL,
                id: commonfabric_core_ir::identity::Id::from_bytes(id),
            },
            Row {
                existence: labels.public(),
                fields: [(KEY, Datum::new(Value::Int(1), labels.public()))].into(),
            },
        );
    }
    let run = Evaluator::new(
        &verified,
        &w,
        &viewer,
        &identity,
        &BTreeMap::new(),
        &BTreeMap::new(),
    )
    .function(reader, vec![], &mut labels, 16_777_216)
    .unwrap();
    assert!(run.result.is_err());
    assert_eq!(run.bound, Some((Limit::ValueBytes, MAX_VALUE_BYTES as u64)));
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
        if index == 5 {
            for budget in 0..counters.fuel_used {
                let mut costs = EvalCounters::default();
                assert_eq!(
                    evaluator
                        .query(QUERY, &[], &mut labels, budget, &mut costs)
                        .err(),
                    Some(Refusal::Limit)
                );
                assert_eq!(
                    costs.limit,
                    Some((commonfabric_core_exec::runtime::Limit::Fuel, budget))
                );
            }
        }
        let reference = interpret(
            &plan,
            FunctionId(2),
            Vec::new(),
            &Environment {
                delegate: None,
                origin: Default::default(),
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
fn a_late_row_error_rolls_back_earlier_subscriptions_and_preserves_pending_events() {
    let plan = fixture();
    let mut core = BrowserCore::default();
    core.first(baseline(&plan)).unwrap();
    let mut second = baseline(&plan);
    second.sequence = 2;
    second.subscription.id = 2;
    second.subscription.instance = vec![3];
    core.first(second).unwrap();
    let instance = hole(&core.tick(1000.).unwrap(), 1);
    let submission = core.submit(click(instance), 1100.).unwrap();
    assert_eq!(hole(&submission.render, 2), instance);
    let event = submission.event.unwrap();
    assert_eq!(event.subscription, 1);

    let delta = |subscription, row| ConfirmedDelta {
        session: vec![],
        subscription,
        request_id: None,
        policy: None,
        window: None,
        space_position: 2,
        user_position: None,
        edits: vec![RowEdit::Put(Box::new(row))],
    };
    // The image rejects reference metadata on an integer column at staging.
    let mut invalid = confirmed(3, 2);
    invalid
        .row
        .reference_labels
        .insert(KEY.0, Default::default());
    let mut frame = settled(3, event.id.clone(), refusal_outcome());
    frame.deltas = vec![delta(1, confirmed(2, 2)), delta(2, invalid)];
    assert_eq!(core.frame(frame), Err(Refusal::InvalidInput));
    assert!(core.tick(1200.).unwrap().changes.is_empty());

    core.frame(settled(3, event.id.clone(), refusal_outcome()))
        .unwrap();
    let rollback = core.tick(1300.).unwrap();
    assert_eq!(hole(&rollback, 1), instance);
    assert!(rollback.changes.contains(&Change::Refused {
        event: Some(event.id),
        reason: ended_session(),
    }));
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
    click_on(InstanceRef::Explicit(instance))
}

/// Checks that a press on an element that the page removed sends nothing.
fn assert_gone(core: &mut BrowserCore, instance: u32, now: f64) {
    let submission = core.submit(click(instance), now).unwrap();
    assert_eq!(submission.render.changes, [Change::Outdated]);
    assert!(submission.event.is_none());
}

fn click_on(instance: InstanceRef) -> Gesture {
    Gesture {
        instance,
        binding: 0,
        event_type: "click".into(),
        handles: Default::default(),
        payload: Default::default(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn nested_tuple_regions_display_and_submit_the_value_for_each_item() {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };

    let source = r#"
        import { handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
        const choose = handler<{ title: string }, {}>(() => {});
        export const Cards = pattern((s: PatternState<{}>) => {
            const pick = choose(s);
            return { [UI]: <div>{["Red", "Blue"].map(color =>
                color !== "" && <section>{[1, 2].map(n =>
                    n > 0 ? <button onClick={() => pick({title: `${color}${n}`})}>
                        {`${color}${n}`}
                    </button> : <span>Hidden</span>
                )}</section>
            )}</div> };
        });
    "#;
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let mut first = baseline(&decode_executable(&compiled.plan_bytes).unwrap());
    first.rows.clear();
    first.subscription.view = ViewId(compiled.updated_lock.root_view_id().unwrap());
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let mounted = core.tick(1.).unwrap();
    let buttons: Vec<_> = mounted
        .changes
        .iter()
        .filter_map(|change| match change {
            Change::SetHole {
                instance, value, ..
            } if matches!(*value.value, Value::Text(_)) => {
                Some((instance.clone(), value.value.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(buttons.len(), 4);
    for ((instance, shown), expected) in buttons.into_iter().zip(["Red1", "Red2", "Blue1", "Blue2"])
    {
        let title = Value::Text(expected.into());
        assert_eq!(*shown, title);
        let event = core
            .submit_with(click_on(instance), 2., Ok)
            .unwrap()
            .event
            .unwrap();
        assert_eq!(*event.arguments[&0].value, title);
    }
}

#[test]
fn independent_mounts_in_one_session_cannot_settle_each_others_gestures() {
    let mut first = baseline(&fixture());
    first.session.id = vec![7; 32];
    let mount = |id| {
        let mut core = BrowserCore::default();
        let mut view = first.clone();
        view.subscription.id = id;
        core.first(view).unwrap();
        let instance = hole(&core.tick(0.).unwrap(), 1);
        let event = core.submit(click(instance), 1.).unwrap().event.unwrap();
        (core, instance, event)
    };
    let (_, _, main) = mount(1);
    let (mut inline, instance, own) = mount(2);
    assert_ne!(own.id, main.id);

    // A receipt for an identical gesture in the other mount cannot roll back
    // this prediction. Its own receipt still works after session replacement.
    inline
        .frame(settled(2, main.id, refusal_outcome()))
        .unwrap();
    assert!(inline.tick(2.).unwrap().changes.is_empty());
    inline.reconnect();
    first.session.id = vec![8; 32];
    first.subscription.id = 2;
    first.sequence = 3;
    first.request_id = 2;
    inline.first(first).unwrap();
    inline.tick(3.).unwrap();
    inline.frame(settled(4, own.id, refusal_outcome())).unwrap();
    assert_eq!(hole(&inline.tick(4.).unwrap(), 1), instance);
}

#[test]
fn preview_refuses_an_unreviewed_click_without_consuming_an_ordinal() {
    let mut core = BrowserCore::default();
    core.first(baseline(&fixture())).unwrap();
    let instance = hole(&core.tick(0.).unwrap(), 1);
    assert!(matches!(
        core.gesture_with(click(instance), 0., GestureMode::Preview, Ok),
        Err(Refusal::Unavailable)
    ));
    let event = core.submit(click(instance), 0.).unwrap().event.unwrap();
    assert!(event.id.ends_with(&1u64.to_le_bytes()));
    assert!(event.dependencies.is_empty());
}

fn review_policy(kind: u32) -> PolicyDef {
    let mut parameters = vec![
        AtomParameter::Text {
            value: "Confirm".into(),
        },
        AtomParameter::Text {
            value: "Review".into(),
        },
        AtomParameter::Tuple {
            values: vec![AtomParameter::certified(AtomParameter::Text {
                value: "Review".into(),
            })],
        },
    ];
    if kind == atom_kind::REVIEWED_HANDLER {
        parameters.insert(
            0,
            AtomParameter::Int {
                value: HANDLER.0.into(),
            },
        );
    }
    PolicyDef {
        confidentiality: Confidentiality {
            clauses: Default::default(),
        },
        integrity: IntegrityExpr::None,
        authorship: None,
        represented_principal: None,
        authorized_writers: Some(Confidentiality {
            clauses: [PolicyClause {
                alternatives: [PolicyAtom {
                    kind,
                    parameters,
                    guards: Default::default(),
                    evidence: Default::default(),
                }]
                .into(),
            }]
            .into(),
        }),
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn review_disclosures_match_browser_scalar_strings() {
    use commonfabric_core_exec::cfc::disclosure_text;
    let public = LabelDictionary::new().public();
    let datum = |v| Datum::new(v, public.clone());
    let mut plan = fixture();
    let first = plan.types.len() as u32;
    let ty = |n| TypeId(first + n);
    plan.types.extend([
        TypeDef::Number,
        TypeDef::String,
        TypeDef::Enum {
            cases: [(0, "green".into()), (7, "yellow".into())].into(),
        },
        TypeDef::Record {
            fields: Default::default(),
        },
        TypeDef::Union {
            cases: [(0, ty(0)), (1, ty(1)), (2, ty(2)), (3, ty(3))].into(),
        },
        TypeDef::Optional { value: ty(2) },
        TypeDef::Optional { value: ty(4) },
    ]);
    for (value, text) in [
        (Value::Int(42), "42"),
        (Value::Number(Number::new(-0.0)), "0"),
        (Value::Number(Number::new(1e-7)), "1e-7"),
        (Value::Number(Number::new(1e21)), "1e+21"),
        (Value::Bool(false), "false"),
    ] {
        let present = datum(Value::Some(datum(value)));
        assert_eq!(
            disclosure_text(&plan, ty(0), &present).as_deref(),
            Some(text)
        );
    }
    assert_eq!(
        disclosure_text(&plan, ty(5), &datum(Value::Undefined)),
        None
    );

    let union = |tag, value| {
        datum(Value::Union {
            tag,
            payload: datum(value),
        })
    };
    for (value, text) in [
        (union(0, Value::Number(Number::new(3.0))), Some("3")),
        (union(1, Value::Text("none".into())), Some("none")),
        (union(2, Value::Enum(7)), Some("yellow")),
        (union(3, Value::Record(Default::default())), None),
        (union(9, Value::Text("none".into())), None),
    ] {
        assert_eq!(disclosure_text(&plan, ty(4), &value).as_deref(), text);
        let present = datum(Value::Some(value));
        assert_eq!(disclosure_text(&plan, ty(6), &present).as_deref(), text);
    }
    for (tag, text) in [(0, Some("green")), (7, Some("yellow")), (1, None)] {
        let value = datum(Value::Enum(tag));
        assert_eq!(disclosure_text(&plan, ty(2), &value).as_deref(), text);
        let present = datum(Value::Some(value));
        assert_eq!(disclosure_text(&plan, ty(5), &present).as_deref(), text);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn displayed_unions_keep_the_label_of_every_wrapper() {
    use commonfabric_core_exec::render::displayed;
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let mut private = |name: &str| {
        labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User(name.into())]],
                ..Default::default()
            })
            .unwrap()
    };
    let (ada, ben) = (private("Ada"), private("Ben"));
    let mut plan = fixture();
    let number = TypeId(plan.types.len() as u32);
    let union = TypeId(number.0 + 1);
    plan.types.extend([
        TypeDef::Number,
        TypeDef::Union {
            cases: [(4, number)].into(),
        },
    ]);
    let three = Datum::new(Value::Number(Number::new(3.0)), ada);
    let case = Datum::new(
        Value::Union {
            tag: 4,
            payload: three.clone(),
        },
        ben.clone(),
    );
    assert_eq!(
        displayed(&plan, union, &Datum::new(Value::Some(case), public.clone())),
        Some(Datum::new(
            Value::Some(Datum::new(Value::Some(three), ben)),
            public
        ))
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn reference_reviews_bind_the_event_occurrence_even_when_an_input_names_a_different_row() {
    use commonfabric_core_exec::{Reference, cfc::ReviewTarget};
    let mut plan = fixture();
    let policy = PolicyId(0);
    plan.policies
        .insert(policy, review_policy(atom_kind::UI_ACTION));
    plan.interface.trusted_actions.insert(HANDLER, policy);
    let arguments = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: [(KEY, field(REF))].into(),
        },
    );
    plan.handlers.get_mut(&HANDLER).unwrap().argument_row_type = arguments;
    let identity = SpaceIdentity::new(&[7; 32]);
    let labels = LabelDictionary::new();
    let mut world = world(&labels);
    let resolve = |world: &World| ReviewTarget::resolve_row(&plan, HANDLER, world);
    let input = key(&identity, 1);
    let target = key(&identity, 2);
    let row = Row {
        existence: labels.public(),
        fields: Default::default(),
    };
    world.rows.insert(input.clone(), row.clone());
    world.inputs.insert(InputId(0), (input.clone(), KEY));
    assert!(resolve(&world).is_err());

    let datum = |v| Datum::new(v, labels.public());
    let occurrence = datum(Value::Reference(Reference::Row(target.clone())));
    let event = |destination| {
        datum(Value::Record(
            [(0, occurrence.clone()), (1, destination)].into(),
        ))
    };
    let binding = (HANDLER, policy);
    world.reviewed_events.insert(
        binding,
        event(datum(Value::Reference(Reference::Handle(input.id)))),
    );
    assert!(resolve(&world).is_err());
    world.rows.insert(target.clone(), row);
    assert_eq!(resolve(&world).unwrap().unwrap().0, target);
    world.inputs.clear();
    assert_eq!(resolve(&world).unwrap().unwrap().0, target);
    world
        .reviewed_events
        .insert(binding, event(occurrence.clone()));
    assert!(resolve(&world).is_err());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_fixed_reviewed_write_requires_one_admitted_row_when_no_input_names_it() {
    use commonfabric_core_exec::cfc::ReviewTarget;
    let mut plan = fixture();
    let policy = PolicyId(0);
    plan.policies
        .insert(policy, review_policy(atom_kind::UI_ACTION));
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .write_ceiling = Some(policy);
    plan.handlers
        .get_mut(&HANDLER)
        .unwrap()
        .effects
        .writes
        .insert(FieldUse {
            relation: REL,
            field: KEY,
        });
    let identity = SpaceIdentity::new(&[7; 32]);
    let labels = LabelDictionary::new();
    let mut world = world(&labels);
    let resolve = |world: &World| ReviewTarget::resolve_row(&plan, HANDLER, world);
    assert!(resolve(&world).is_err());
    let first = key(&identity, 1);
    let second = key(&identity, 2);
    let row = Row {
        existence: labels.public(),
        fields: Default::default(),
    };
    world.rows.insert(first.clone(), row.clone());
    assert_eq!(resolve(&world).unwrap().unwrap().0, first);
    world.inputs.insert(InputId(0), (second.clone(), KEY));
    assert!(resolve(&world).is_err());
    world.inputs.clear();
    world.rows.insert(second, row);
    assert!(resolve(&world).is_err());
}

#[test]
fn reviewed_previews_leave_the_published_cut_and_next_event_unchanged() {
    let mut plan = fixture();
    plan.interface.reviewed_writers.insert(HANDLER);
    plan.policies
        .insert(PolicyId(0), review_policy(atom_kind::REVIEWED_HANDLER));
    let text = plan_type(&mut plan, TypeDef::String);
    let action = plan_constant(
        &mut plan,
        text,
        Literal::String {
            value: "Confirm".into(),
        },
    );
    let surface = plan_constant(
        &mut plan,
        text,
        Literal::String {
            value: "Review".into(),
        },
    );
    let TemplateNode::Element {
        events, attributes, ..
    } = &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    for (name, value) in [
        ("data-ui-pattern", surface),
        ("data-ui-event-integrity", surface),
        ("data-ui-action", action),
    ] {
        attributes.insert(name.into(), Attribute::Constant { value });
    }
    let binding = events.get_mut(&"click".into()).unwrap();
    binding.target = EventBindingTarget::Reviewed {
        handler: HANDLER,
        node: 0,
        discloses: [HoleId(0)].into(),
    };
    binding.prediction = Prediction::ConfirmedOnly;
    let mut core = BrowserCore::default();
    let mut first = baseline(&plan);
    first.policy.bindings.insert(PolicyId(0), 0);
    core.first(first).unwrap();
    let instance = hole(&core.tick(0.).unwrap(), 1);
    for _ in 0..2 {
        let preview = core
            .gesture_with(click(instance), 1., GestureMode::Preview, Ok)
            .unwrap();
        assert!(preview.render.changes.is_empty() && preview.children.is_empty());
        assert!(preview.event.unwrap().id.ends_with(&1u64.to_le_bytes()));
    }
    assert!(matches!(
        core.gesture_with(click(instance), 1000., GestureMode::Preview, Ok),
        Err(Refusal::Unavailable)
    ));
    let committed = core.submit(click(instance), 2.).unwrap().event.unwrap();
    assert!(committed.id.ends_with(&1u64.to_le_bytes()));
    assert_eq!(committed.owning_row, None);
    assert!(committed.dependencies.is_empty());
    assert!(
        core.submit(click(instance), 3.)
            .unwrap()
            .event
            .unwrap()
            .id
            .ends_with(&2u64.to_le_bytes())
    );
}

#[test]
fn independent_creates_update_counts_with_either_legacy_mask() {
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
        hole(&two.render, 3);
        core.frame(Frame {
            sequence: 2,
            plans: vec![],
            settlements: vec![Settlement {
                id: one.event.unwrap().id,
                outcome: refusal_outcome(),
                allocations: vec![],
            }],
            deltas: vec![],
        })
        .unwrap();
        let batch = core.tick(3.).unwrap();
        hole(&batch, 2);
    }
}

/// Check a policy-controlled write in the evaluator. The browser sends
/// this press without running the handler.
fn check_writer(
    plan: &ExecutablePlan,
    first: &First,
    policy: &BrowserPolicy,
    labels: &mut LabelDictionary,
    allowed: bool,
) {
    let verified = verify_plan(plan).unwrap();
    let identity = SpaceIdentity::new(&[0; 32]);
    labels.advance_positions(policy.position).unwrap();
    let (viewer, _) = policy.session(&first.session, 0, labels).unwrap();
    let world = materialize(
        policy,
        plan,
        first.rows.clone(),
        labels,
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
    .handler(HANDLER, vec![argument], 1, labels, 65536);
    if allowed {
        assert!(!result.unwrap().is_empty());
    } else {
        assert!(matches!(result, Err(Refusal::Denied(_))));
    }
    assert_eq!(world.rows.len(), 1);
}

#[test]
fn a_writer_policy_controls_admission_and_leaves_the_press_unconfirmed() {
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
    assert!(matches!(
        verify_plan(&plan),
        Err(commonfabric_core_verify::PlanRejection::EventPrediction)
    ));
    confirm_click(&mut plan);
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
    for (policy, allowed) in [(&first.policy, true), (&denied, false)] {
        check_writer(&plan, &first, policy, &mut labels, allowed);
    }
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let instance = hole(&core.tick(0.).unwrap(), 1);
    let press = core.submit(click(instance), 1.).unwrap();
    assert!(press.event.is_some());
    assert!(press.render.changes.is_empty());
    core.frame(Frame {
        sequence: 2,
        plans: vec![],
        settlements: vec![],
        deltas: vec![ConfirmedDelta {
            session: vec![],
            window: None,
            policy: Some(denied),
            request_id: None,
            subscription: 1,
            space_position: 2,
            user_position: None,
            edits: vec![],
        }],
    })
    .unwrap();
    let batch = core.tick(2.).unwrap();
    // The new grant position ends the earlier paint without changing the value.
    assert_eq!(batch.changes, [Change::Baseline]);
    let press = core.submit(click(instance), 3.).unwrap();
    assert!(press.event.is_some());
    assert!(press.render.changes.is_empty());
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
                session: vec![],
                window: None,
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
        delegate: None,
        origin: Default::default(),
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
        delegate: None,
        origin: Default::default(),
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

// DATA-17. The store keeps rows in the order of their identifiers.
#[test]
fn the_rows_of_an_event_follow_those_of_an_earlier_second() {
    use commonfabric_core_exec::runtime::{self, Staged};

    let plan = fixture();
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let world = world(&labels);
    let identity = SpaceIdentity::new(&[42; 32]);
    let mut ids = Vec::new();
    for time in 1_790_000_000..1_790_000_032 {
        let viewer = Session::authenticated(
            "reader".into(),
            labels.public(),
            Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default(), None),
            vec![0],
            vec![],
            time,
        );
        let (bindings, writers) = Default::default();
        let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
        let key = Datum::new(Value::Int(1), labels.public());
        let event = Datum::new(Value::Record([(KEY.0, key)].into()), labels.public());
        let ingress = u64::MAX - time as u64;
        let run = evaluator.run_handler(HANDLER, vec![event], ingress, &mut labels, 64);
        let changes = run.unwrap().changes;
        let [
            Staged {
                change: runtime::Change::Create(row, _),
                ..
            },
        ] = changes.as_slice()
        else {
            panic!("{changes:?}")
        };
        assert_eq!(row.id.as_bytes()[..5], time.to_be_bytes()[3..]);
        ids.push(row.id);
    }
    assert!(ids.is_sorted());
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
fn appends_preserve_stored_positions_and_labels_when_the_tail_has_room() {
    use commonfabric_core_exec::runtime::{Change, Staged, apply_rows};
    use commonfabric_core_ir::identity::Id;

    let mut labels = LabelDictionary::new();
    let prior = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("other".into())]],
            ..Default::default()
        })
        .unwrap();
    let keys = [2, 3, 1, 0].map(|byte| RowKey {
        relation: REL,
        id: Id::from_bytes([byte; 32]),
    });
    let row = Row {
        existence: labels.public(),
        fields: Default::default(),
    };
    let stage = |change| Staged {
        bound_verbs: Default::default(),
        text: None,
        change,
        destination: Destination::Membership(REL),
        site: InstructionSite {
            function: FunctionId(0),
            block_path: vec![],
            instruction: 0,
        },
        label: labels.public(),
    };
    let append = [2, 3].map(|i| stage(Change::Create(keys[i].clone(), row.clone())));
    for (initial, expected) in [
        ([Some(0), Some(1)], [0, 1, 2, 3]),
        ([Some(24), Some(10)], [24, 10, 25, 26]),
        ([Some(7), Some(7)], [7, 7, 8, 9]),
        (
            [Some(u64::MAX - 2), Some(1)],
            [u64::MAX - 2, 1, u64::MAX - 1, u64::MAX],
        ),
        ([None, Some(7)], [1, 0, 2, 3]),
        ([Some(u64::MAX), Some(1)], [1, 0, 2, 3]),
        ([Some(u64::MAX - 1), Some(1)], [1, 0, 2, 3]),
    ] {
        let mut data = world(&labels);
        for (key, position) in keys.iter().zip(initial) {
            data.rows.insert(key.clone(), row.clone());
            if let Some(position) = position {
                data.row_order
                    .insert(key.clone(), (position, prior.clone()));
            }
        }
        apply_rows(&mut data, &append, &[]);
        for (i, position) in expected.into_iter().enumerate() {
            let label = if initial.get(i).is_some_and(Option::is_some) {
                prior.clone()
            } else {
                labels.public()
            };
            assert_eq!(data.row_order[&keys[i]], (position, label), "{initial:?}");
        }
    }

    let mut data = world(&labels);
    for (key, position) in keys.iter().zip([24, 10]) {
        data.rows.insert(key.clone(), row.clone());
        data.row_order
            .insert(key.clone(), (position, prior.clone()));
    }
    let mut mixed = append.to_vec();
    mixed.push(stage(Change::MoveAfter(keys[2].clone(), keys[1].clone())));
    mixed.push(stage(Change::Remove(keys[1].clone())));
    apply_rows(&mut data, &mixed, &[]);
    assert!(!data.row_order.contains_key(&keys[1]));
    for (i, position) in [(2, 1), (0, 2), (3, 3)] {
        assert_eq!(data.row_order[&keys[i]], (position, labels.public()));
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
                        Ok(commonfabric_core_exec::cfc::Stored {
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

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_reader_pays_for_each_reference_and_its_fields() {
    use commonfabric_core_exec::{
        Reference,
        eval::member::{Rows, carry},
    };

    let plan = fixture();
    let verified = verify_plan(&plan).unwrap();
    let identity = SpaceIdentity::new(&[55; 32]);
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "a", 0);
    let mut world = world(&labels);
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("a".into())]],
            ..Default::default()
        })
        .unwrap();
    world.field_labels.insert((REL, KEY), private.clone());
    let mut entries = vec![];
    for n in 1..=2 {
        let target = key(&identity, n);
        world.rows.insert(
            target.clone(),
            Row {
                existence: labels.public(),
                fields: [(KEY, Datum::new(Value::Int(7), labels.public()))].into(),
            },
        );
        entries.push(Datum::new(
            Value::Reference(Reference::Row(target)),
            labels.public(),
        ));
    }
    let list = Datum::new(Value::Array(entries.clone()), labels.public());
    let (bindings, writers) = Default::default();
    let source = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    for (mut fuel, expected, count) in [
        (1, Err(Refusal::Limit), 0),
        (3, Err(Refusal::Limit), 1),
        (4, Ok(()), 2),
    ] {
        let mut rows = Rows::new();
        let status = carry(&source, &list, &mut rows, |_| false, &mut labels, &mut fuel);
        if count == 1 {
            // The first row's field was projected before the second row reached the limit.
            assert_eq!(
                status.as_ref().unwrap_err().label,
                Ok(Some(private.clone()))
            );
        }
        assert_eq!(status.map_err(|failed| failed.refusal), expected);
        assert_eq!(rows.len(), count);
        for row in rows.values() {
            assert_eq!(*row.fields[&KEY].value, Value::Int(7));
        }
    }

    // The stack visits the last element first. Only the label of the reference
    // that reached the limit contributes to the failure here.
    entries[0].label = private.clone();
    for expected in [labels.public(), private] {
        let list = Datum::new(Value::Array(entries.clone()), labels.public());
        let failed = carry(
            &source,
            &list,
            &mut Rows::new(),
            |_| false,
            &mut labels,
            &mut 1,
        )
        .unwrap_err();
        assert_eq!(failed.refusal, Refusal::Limit);
        assert_eq!(failed.label, Ok(Some(expected)));
        entries.reverse();
    }

    // A broken declaration cannot give the reader a row with a withheld field.
    world.field_labels.remove(&(REL, KEY));
    let source = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    let mut rows = Rows::new();
    let failure = carry(&source, &list, &mut rows, |_| false, &mut labels, &mut 4).unwrap_err();
    assert!(matches!(failure.refusal, Refusal::Fault(_)));
    assert!(rows.is_empty());
}

#[test]
fn a_point_read_reports_syncing_only_to_the_reader_of_the_reference() {
    use commonfabric_core_exec::{
        Reference,
        availability::{Reason, Unavailable},
        runtime::ReferenceRead,
    };
    let mut plan = fixture();
    let query = QueryId(1);
    plan.queries.insert(query, point_query());
    let verified = verify_plan(&plan).unwrap();
    let identity = SpaceIdentity::new(&[55; 32]);
    let mut labels = LabelDictionary::new();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("a".into())]],
            ..Default::default()
        })
        .unwrap();
    let viewer = session(&labels, "a", 0);
    let mut world = world(&labels);
    let target = key(&identity, 1);
    let args = [Datum::new(
        Value::Reference(Reference::Row(target.clone())),
        labels.public(),
    )];
    let pending = Value::Reason(UnavailableReason::Syncing);
    for (reader, reason, value, label) in [
        ("a", Reason::Syncing, pending, private.clone()),
        ("a", Reason::Refused, Value::Undefined, labels.public()),
        ("b", Reason::Syncing, Value::Undefined, labels.public()),
    ] {
        let fault = Unavailable {
            reason,
            label: private.clone(),
        };
        let read = ReferenceRead::new(reader.into(), Err(fault));
        world.references.insert(target.clone(), read);
        let output = Evaluator::new(
            &verified,
            &world,
            &viewer,
            &identity,
            &Default::default(),
            &Default::default(),
        )
        .query(query, &args, &mut labels, 65536, &mut Default::default())
        .unwrap();
        assert_eq!(output.rows[0].record, Datum::new(value, label));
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
            Ok(commonfabric_core_exec::cfc::Stored {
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
                assert!(matches!(read, Err(Refusal::Denied(_))));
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

    // The host left out a row. A listing and a lookup of another row still work,
    // and a lookup of the row itself finds nothing. A total is refused.
    world.rows.remove(&key(&identity, 3));
    let mut strict = plan.clone();
    strict.queries.get_mut(&QUERY).unwrap().row_set_mode = RowSetMode::Strict;
    let strict = verify_plan(&strict).unwrap();
    let elsewhere = RowKey {
        relation: source,
        ..key(&identity, 3)
    };
    for (withheld, plan, query, admitted) in [
        (key(&identity, 3), &verified, QUERY, true),
        (key(&identity, 3), &verified, lookup, true),
        (key(&identity, 3), &strict, QUERY, false),
        (elsewhere, &strict, QUERY, true),
        (key(&identity, 1), &verified, lookup, true),
    ] {
        world.omitted = [(withheld.clone(), ())].into();
        let result = Evaluator::new(plan, &world, &viewer, &identity, &bindings, &writers).query(
            query,
            &[],
            &mut labels,
            65536,
            &mut Default::default(),
        );
        let result = result.map(|read| read.rows.len());
        let expected = if admitted {
            Ok(1)
        } else {
            Err(commonfabric_core_exec::Refusal::Unavailable)
        };
        assert_eq!(result, expected, "{withheld:?}, {query:?}");
    }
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
            wish: None,
            scope: None,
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
            assert!(matches!(result, Err(Refusal::Unavailable)));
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
            sink_allowed(&sink, true, &value, &world, viewer.clearance(), &mut labels).unwrap(),
            expected
        );
    }
}

#[test]
fn profile_badge_requires_a_public_profile_even_for_a_cleared_viewer() {
    use commonfabric_core_exec::cfc::{readable, sink_allowed};

    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let clearance = viewer.clearance();
    let world = world(&labels);
    let public = labels.public();
    let secret = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        })
        .unwrap();
    let sink = SinkClass::ComponentProperty {
        property: "profile".into(),
    };
    for (shape, name_label, expected) in [
        (public.clone(), secret.clone(), false),
        (secret, public.clone(), false),
        (public.clone(), public, true),
    ] {
        let name = Datum::new(Value::Text("Ada".into()), name_label);
        let profile = Datum::new(Value::Object(vec![("name".into(), name)]), shape);
        assert!(readable(&profile, clearance, &mut labels).unwrap());
        let allowed = sink_allowed(&sink, false, &profile, &world, clearance, &mut labels);
        assert_eq!(allowed.unwrap(), expected, "{profile:?}");
    }
}

#[test]
fn native_profile_rejects_a_public_scalar_as_a_component_property() {
    use commonfabric_core_exec::cfc::sink_allowed;

    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let world = world(&labels);
    let sink = SinkClass::ComponentProperty {
        property: "profile".into(),
    };
    let profile = Datum::new(
        Value::Text("https://example.org/profile".into()),
        labels.public(),
    );
    let clearance = viewer.clearance();
    let allowed = sink_allowed(&sink, true, &profile, &world, clearance, &mut labels);
    assert!(!allowed.unwrap());
}

#[test]
fn native_property_sinks_accept_only_browser_scalars() {
    use commonfabric_core_exec::cfc::sink_allowed;

    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let world = world(&labels);
    let public = labels.public();
    let scalar = Datum::new(Value::Int(7), public.clone());
    let array = Datum::new(Value::Array(vec![scalar.clone()]), public.clone());
    for (property, value, expected) in [
        ("value", Value::Text("abc".into()), true),
        ("checked", Value::Bool(true), true),
        ("value", Value::Undefined, true),
        ("value", Value::Null, true),
        ("value", Value::Some(scalar.clone()), true),
        ("value", (*array.value).clone(), false),
        ("value", Value::Some(array), false),
        ("value", Value::Record([(0, scalar.clone())].into()), false),
        (
            "value",
            Value::Object(vec![("x".into(), scalar.clone())]),
            false,
        ),
        (
            "value",
            Value::Map(vec![(scalar.clone(), scalar.clone())]),
            false,
        ),
        ("value", Value::Set(vec![scalar]), false),
        (
            "value",
            Value::Decimal {
                coefficient: 1,
                scale: 2,
            },
            false,
        ),
    ] {
        let sink = SinkClass::ComponentProperty {
            property: property.into(),
        };
        let datum = Datum::new(value, public.clone());
        assert_eq!(
            sink_allowed(&sink, true, &datum, &world, viewer.clearance(), &mut labels).unwrap(),
            expected,
            "{property}: {:?}",
            datum.value
        );
        assert!(
            sink_allowed(
                &sink,
                false,
                &datum,
                &world,
                viewer.clearance(),
                &mut labels
            )
            .unwrap()
        );
    }
}

#[test]
fn native_property_values_are_checked_in_rows_and_render_commands() {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let template = plan.templates.get_mut(&TemplateId(0)).unwrap();
    template.holes.get_mut(&HoleId(0)).unwrap().sink = SinkClass::ComponentProperty {
        property: "value".into(),
    };
    let attributes = BTreeMap::from([("value".into(), Attribute::Hole { hole: HoleId(0) })]);
    plan.handlers.get_mut(&HANDLER).unwrap().bound = false;
    template.root = TemplateNode::Fragment {
        children: vec![
            TemplateNode::Element {
                tag: "input".into(),
                attributes: attributes.clone(),
                children: vec![],
                events: BTreeMap::new(),
            },
            TemplateNode::Component {
                component: "cf-input".into(),
                properties: attributes,
                children: vec![],
                events: BTreeMap::new(),
            },
        ],
    };
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[47; 32]);
    for (stored, expected) in [
        (Value::Int(7), Some(Value::Int(7))),
        (Value::Array(vec![]), None),
    ] {
        let mut world = world(&labels);
        insert_ordered(&mut world, REL, &identity, &labels, 0, [(KEY, stored)]);
        let delivery = SubscriptionManager::default()
            .subscribe(
                0,
                request(&verified, viewer.clone()),
                &Evaluator::new(
                    &verified,
                    &world,
                    &viewer,
                    &identity,
                    &BTreeMap::new(),
                    &BTreeMap::new(),
                ),
                &mut labels,
                &mut EvalCounters::default(),
                65_536,
            )
            .unwrap();
        let [Delta::Insert { record, .. }] = delivery.deltas.as_slice() else {
            panic!("expected an inserted row");
        };
        let Value::Record(fields) = &*record.value else {
            panic!("expected row fields");
        };
        assert_eq!(
            fields.get(&KEY.0).map(|datum| &*datum.value),
            expected.as_ref()
        );
        let rendered = delivery
            .render
            .changes
            .iter()
            .find_map(|change| match change {
                Change::SetHole {
                    hole: HoleId(0),
                    value,
                    ..
                } => Some(&*value.value),
                _ => None,
            });
        assert_eq!(rendered, expected.as_ref());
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
        plan.handlers.get_mut(&HANDLER).unwrap().bound = false;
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

/// CLIENT-46: the server compares the place that a page predicted with its own.
#[test]
fn each_run_of_one_plan_gives_a_new_row_the_same_place() {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let mut other = plan.clone();
    other.header.lineage = LineageId([7; 32]);
    let place = |plan: &ExecutablePlan| {
        let mut first = baseline(plan);
        first.rows.clear();
        let mut core = BrowserCore::default();
        core.first(first).unwrap();
        let [Change::Mount { instance, .. }] = core.tick(0.).unwrap().changes[..] else {
            panic!()
        };
        core.submit(click(instance), 1.).unwrap();
        let follow = core.submit(click(instance), 2.).unwrap().event.unwrap();
        let (_, cause) = follow.causes.iter().next().unwrap();
        cause.creation.place.unwrap()
    };
    assert_eq!(place(&plan), place(&plan));
    assert_ne!(place(&plan), place(&other));
}

#[test]
fn predicted_owner_uses_site_and_ordinal_and_only_its_own_answer_refuses_an_event() {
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
        assert_eq!(cause.event, create.id);
        let made = &cause.creation;
        assert_eq!((made.site, made.ordinal), (SiteId([3; 32]), 0));
        assert!(made.place.is_some());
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
        let created = Settlement {
            id: create.id,
            outcome: Outcome::Committed,
            allocations,
        };
        // The server can find the row by its place although the answer lists
        // no row with the predicted ordinal.
        let refused = Settlement {
            id: follow.id.clone(),
            outcome: refusal_outcome(),
            allocations: vec![],
        };
        for (sequence, settlement) in (2..).zip([created.clone(), created, refused]) {
            core.frame(Frame {
                sequence,
                plans: vec![],
                deltas: vec![],
                settlements: vec![settlement],
            })
            .unwrap();
            let batch = core.tick(3.).unwrap();
            assert_eq!(
                batch.changes.iter().any(
                    |change| matches!(change,Change::Refused{event:Some(id), ..} if id==&follow.id)
                ),
                sequence == 4
            );
        }
    }
}

// DATA-17. The browser cannot compute the server's identifiers, whatever the
// time. It names its row by its own key and the time of the click, and the
// receipt replaces that name.
#[test]
fn a_row_predicted_in_one_second_takes_the_identifier_of_a_commit_in_the_next() {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let mut first = baseline(&plan);
    first.rows.clear();
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let [Change::Mount { instance, .. }] = core.tick(1_000.).unwrap().changes[..] else {
        panic!()
    };
    let create = core.submit(click(instance), 1_900.).unwrap().event.unwrap();
    // A repaint in the next second runs the prediction again.
    core.tick(2_100.).unwrap();
    let follow = core.submit(click(instance), 2_100.).unwrap().event.unwrap();
    let (&predicted, cause) = follow.causes.iter().next().unwrap();
    assert_eq!(cause.event, create.id);
    assert_eq!(predicted.as_bytes()[..5], [0, 0, 0, 0, 1]);
    assert_eq!(follow.owning_row, Some(*predicted.as_bytes()));

    let site = SiteId([3; 32]);
    let server = SpaceIdentity::new(&[9; 32]);
    let created = Cause::Created {
        ingress: 12,
        site,
        ordinal: 0,
    };
    let stored = *mint_in_event(&server, 2, &created).as_bytes();
    let mut row = confirmed(2, 2);
    row.row.id = stored;
    let mut commit = settled(2, create.id.clone(), Outcome::Committed);
    commit.settlements[0].allocations.push(Allocation {
        site,
        ordinal: 0,
        confirmed: stored,
    });
    commit.deltas = delta(2, vec![RowEdit::Put(Box::new(row))]).deltas;
    core.frame(commit).unwrap();
    let batch = core.tick(2_200.).unwrap();
    let refused = |change: &Change| matches!(change, Change::Refused { .. });
    assert!(!batch.changes.iter().any(refused), "{batch:?}");
    let next = core.submit(click(instance), 2_300.).unwrap().event.unwrap();
    assert_eq!(next.owning_row, Some(stored));
    assert!(!next.dependencies.contains(&create.id));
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
    for outcome in [refusal_outcome(), Outcome::Committed] {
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
                outcome: outcome.clone(),
                allocations: vec![],
            }],
        })
        .unwrap();
        let batch = core.tick(2.).unwrap();
        assert_eq!(batch.changes.iter().any(|change|matches!(change,Change::SetHole{value,..} if *value.value==Value::Undefined)),outcome==refusal_outcome());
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
            session: vec![],
            window: None,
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
        assert_gone(&mut core, old, 2.);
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
fn tick_composed_removes_only_the_expired_child() {
    use commonfabric_core_exec::render::Command;
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_store::schema::Value as Stored;

    let mut child = fixture();
    child.header.lineage = LineageId([7; 32]);
    scan_template(&mut child, REL, ROW).prediction = Prediction::ConfirmedOnly;
    let hash = executable_hash(&child).unwrap();
    let mut parent = fixture();
    scan_template(&mut parent, REL, ROW);
    let sub_plan = SubPlanUseId(0);
    parent.sub_plans.insert(
        sub_plan,
        SubPlanUse {
            site: SiteId([3; 32]),
            mode: SubPlanMode::Once,
            target: SubPlanTarget::Plan { hash },
            bindings: Default::default(),
        },
    );
    let TemplateNode::Element { children, .. } =
        &mut parent.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    for _ in 0..2 {
        children.push(TemplateNode::Application {
            sub_plan,
            bindings: Default::default(),
        });
    }
    let mut first = baseline(&parent);
    first.policy.time = 1;
    first.plans.push(PlanBytes {
        hash,
        bytes: encode_executable(&child).unwrap(),
    });
    let mount = |slot, label| {
        let mut output = views::Output::default();
        output.rows.push(views::Row {
            id: Id::from_bytes([3; 32]),
            label,
            fields: [(
                KEY.0,
                views::Field {
                    wrapped: false,
                    reason: None,
                    value: Some(Stored::Int(7)),
                    labels: vec![Label::default()],
                    references: Default::default(),
                },
            )]
            .into(),
        });
        views::Mount {
            parent: 0,
            template: TemplateId(0),
            row: Id::from_bytes([1; 32]),
            slot,
            instance: Id::from_bytes([4; 32]),
            plan: hash,
            view: VIEW,
            changes: views::diff(&Default::default(), &[((VIEW, 0), output)].into()).into(),
        }
    };
    first.policy.mounts = Some(vec![
        mount(
            0,
            Label {
                confidentiality: vec![vec![Atom::Expires(2)]],
                ..Default::default()
            },
        ),
        mount(1, Label::default()),
    ]);
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    // A renderer without slots refuses the frame and leaves all of it for
    // the composed one.
    assert!(matches!(core.tick(1999.), Err(Refusal::Missing)));
    let before = core.tick_composed(1999.).unwrap();
    assert!(
        before
            .roots
            .changes
            .iter()
            .any(|c| matches!(c, Change::Mount { .. }))
    );
    let mounted = before
        .children
        .iter()
        .filter_map(|command| match command {
            Command::MountSlot { instance, .. } => Some(*instance),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [expired, sibling] = mounted[..] else {
        panic!("mounts: {mounted:?}")
    };
    // Expires includes the last authorized second.
    assert_eq!(core.next_deadline(1999.), Some(3));
    let at = core.tick_composed(2000.).unwrap();
    assert!(at.roots.changes.is_empty() && at.children.is_empty());
    assert!(matches!(
        core.submit(click(expired), 3000.),
        Err(Refusal::Unavailable)
    ));
    let after = core.tick_composed(3000.).unwrap();
    // Losing the child changes which controls a press can reach.
    assert_eq!(after.roots.changes, [Change::Baseline]);
    assert!(matches!(after.children.as_slice(),
        [Command::Render(Change::Unmount { instance: InstanceRef::Explicit(id) })] if *id == expired));
    assert!(core.tick_composed(4000.).unwrap().children.is_empty());
    assert_eq!(
        core.submit(click(sibling), 4001.)
            .unwrap()
            .event
            .unwrap()
            .subscription,
        1
    );
}

#[test]
fn mounted_labels_schedule_refreshes_for_existence_rows_and_nested_fields() {
    use commonfabric_core_ir::identity::Id;
    let mut first = baseline(&fixture());
    let expires = |end| Label {
        confidentiality: vec![vec![Atom::Expires(end)]],
        ..Default::default()
    };
    let id = Id::from_bytes([1; 32]);
    let edits = vec![
        views::Edit::Existence(expires(2)),
        views::Edit::Update {
            support: None,
            id,
            label: Some(expires(3)),
            fields: [(
                0,
                Some(views::Field {
                    wrapped: false,
                    reason: None,
                    value: None,
                    labels: vec![Label::default(), expires(4)],
                    references: Default::default(),
                }),
            )]
            .into(),
        },
    ];
    first.policy.mounts = Some(vec![views::Mount {
        parent: 0,
        template: TemplateId(0),
        row: id,
        slot: 0,
        instance: id,
        plan: first.subscription.plan,
        view: first.subscription.view,
        changes: views::Changes::from([((first.subscription.view, 0), edits)]).into(),
    }]);
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    assert_eq!(core.next_deadline(1000.), Some(3));
    assert_eq!(core.next_deadline(3000.), Some(4));
    assert_eq!(core.next_deadline(4000.), Some(5));
    assert_eq!(core.next_deadline(5000.), None);

    core.frame(Frame {
        sequence: 2,
        plans: vec![],
        settlements: vec![],
        deltas: vec![ConfirmedDelta {
            session: vec![],
            window: None,
            policy: Some(BrowserPolicy {
                mounts: Some(vec![]),
                ..Default::default()
            }),
            request_id: None,
            subscription: 1,
            space_position: 2,
            user_position: None,
            edits: vec![],
        }],
    })
    .unwrap();
    assert_eq!(core.next_deadline(1000.), None);
}

#[test]
fn a_page_is_due_when_a_row_expires_or_a_period_ends_that_its_view_reads() {
    let due = |inputs: &[ViewInput], now_ms| {
        let mut plan = fixture();
        let view = plan.views.get_mut(&VIEW).unwrap();
        view.inputs.extend(inputs.iter().cloned());
        let mut first = baseline(&plan);
        first.policy.time = 1;
        first.rows[0].row.expiry = Some(2);
        let mut core = BrowserCore::default();
        core.first(first).unwrap();
        core.next_deadline(now_ms)
    };
    let date = ViewInput::CurrentDate;
    let bucket = ViewInput::TimeBucket { seconds: 90 };
    let both = [date.clone(), bucket.clone()];
    // The row is current through second 2.
    assert_eq!(due(&both, 1000.), Some(3));
    assert_eq!(due(&both, 3000.), Some(90));
    // A new period starts at the second that ends the one before.
    assert_eq!(due(&[bucket], 90_000.), Some(180));
    assert_eq!(due(&both, 86_399_000.), Some(86_400));
    assert_eq!(due(&[date], 86_400_000.), Some(2 * 86_400));
    assert_eq!(due(&[], 3000.), None);
}

fn mounted_siblings() -> (BrowserCore, First, First) {
    let mut core = BrowserCore::default();
    let first = baseline(&fixture());
    core.first(first.clone()).unwrap();
    let mut sibling = first.clone();
    sibling.subscription.id = 2;
    sibling.subscription.instance = vec![3];
    sibling.sequence = 2;
    core.first(sibling.clone()).unwrap();
    (core, first, sibling)
}

fn catch_up(sequence: u64, subscription: u32, request_id: u32) -> Frame {
    let mut resume = delta(sequence, vec![]);
    resume.deltas[0].subscription = subscription;
    resume.deltas[0].request_id = Some(request_id);
    resume
}

#[test]
fn mixed_reconnect_keeps_the_replacement_session_after_unmount() {
    let (mut core, mut first, mut sibling) = mounted_siblings();
    core.reconnect();
    first.sequence = 3;
    first.request_id = 2;
    first.session.id = vec![2];
    core.first(first).unwrap();
    core.frame(catch_up(4, 2, 2)).unwrap();
    core.unsubscribe(1);

    sibling.sequence = 5;
    sibling.request_id = 2;
    sibling.space_position = 5;
    assert_eq!(core.first(sibling.clone()), Err(Refusal::InvalidInput));
    sibling.session.id = vec![2];
    core.first(sibling).unwrap();
}

#[test]
fn mixed_reconnect_live_first_binds_the_session_while_a_sibling_is_waiting() {
    let (mut core, mut first, mut sibling) = mounted_siblings();
    core.reconnect();
    core.frame(catch_up(3, 1, 2)).unwrap();
    first.sequence = 4;
    first.request_id = 2;
    first.space_position = 4;
    first.session.id = vec![2];
    core.first(first.clone()).unwrap();

    first.sequence = 5;
    first.session.id = vec![1];
    assert_eq!(core.first(first), Err(Refusal::InvalidInput));
    sibling.sequence = 5;
    assert_eq!(core.first(sibling.clone()), Err(Refusal::InvalidInput));
    // Naming S2 cannot make the sibling's S1 request current.
    sibling.session.id = vec![2];
    assert_eq!(core.first(sibling.clone()), Err(Refusal::InvalidInput));
    sibling.request_id = 2;
    core.first(sibling).unwrap();
    core.unsubscribe_session(&[2]).unwrap();
}

fn incremental_reconnect() -> (BrowserCore, First) {
    let (mut core, mut first, _) = mounted_siblings();
    core.reconnect();
    for sub in [1, 2] {
        let resume = catch_up(2 + u64::from(sub), sub, 2);
        core.frame_with_labels(resume, vec![(1, Label::default())])
            .unwrap();
    }
    first.session.id = vec![2];
    first.request_id = 2;
    first.sequence = 5;
    first.space_position = 5;
    (core, first)
}

#[test]
fn incremental_reconnect_accepts_a_live_first_and_keeps_the_catch_up_dictionary() {
    let (mut core, mut first) = incremental_reconnect();
    let conflict = Label {
        confidentiality: vec![vec![Atom::Expires(2)]],
        ..Default::default()
    };
    assert_eq!(
        core.first_with_labels(first.clone(), vec![(1, conflict)]),
        Err(Refusal::InvalidInput)
    );
    core.first(first.clone()).unwrap();
    core.unsubscribe(1);

    first.sequence += 1;
    first.subscription.id = 2;
    first.subscription.instance = vec![3];
    first.session.id = vec![1];
    assert!(core.first(first.clone()).is_err());
    first.session.id = vec![2];
    core.first(first).unwrap();
}

#[test]
fn incremental_reconnect_accepts_a_new_sibling_on_the_resumed_session() {
    let (mut core, mut first) = incremental_reconnect();
    first.subscription.id = 3;
    first.subscription.instance = vec![4];
    first.request_id = 1;
    let mut other = first.clone();
    other.session.principal = "other".into();
    assert_eq!(core.first(other), Err(Refusal::Unavailable));
    core.first(first).unwrap();
    assert!(core.unsubscribe_session(&[1]).is_err());
    core.unsubscribe_session(&[2]).unwrap();
}

#[test]
fn a_new_subscription_request_can_replace_the_incremental_reconnect_dictionary() {
    let (mut core, mut first) = incremental_reconnect();
    core.reconnect();
    first.request_id += 1;
    first.session.id = vec![3];
    let replacement = Label {
        confidentiality: vec![vec![Atom::Expires(2)]],
        ..Default::default()
    };
    core.first_with_labels(first, vec![(1, replacement)])
        .unwrap();
    assert!(core.install_label(1, Label::default()).is_err());
}

#[test]
fn consecutive_reconnects_keep_both_requests_bound_to_the_replacement_session() {
    for incremental in [true, false] {
        let (mut core, mut first, mut sibling) = mounted_siblings();
        core.reconnect();
        for (sequence, sub) in [(3, &mut first), (4, &mut sibling)] {
            sub.sequence = sequence;
            sub.space_position = sequence;
            sub.request_id = 2;
            sub.session.id = vec![2];
            if incremental {
                core.frame(catch_up(sequence, sub.subscription.id, 2))
                    .unwrap();
            } else {
                core.first(sub.clone()).unwrap();
            }
        }

        core.reconnect();
        first.sequence = 5;
        first.space_position = 5;
        first.request_id = 3;
        first.session.id = vec![3];
        core.first(first.clone()).unwrap();
        core.frame(catch_up(6, 2, 3)).unwrap();

        sibling.sequence = 7;
        sibling.space_position = 7;
        sibling.request_id = 3;
        for stale in [1, 2] {
            sibling.session.id = vec![stale];
            assert_eq!(core.first(sibling.clone()), Err(Refusal::InvalidInput));
        }
        first.sequence = 7;
        core.first(first).unwrap();
        sibling.sequence = 8;
        sibling.session.id = vec![3];
        core.first(sibling).unwrap();
    }
}

#[test]
fn consecutive_incremental_reconnects_retire_the_previous_live_request() {
    let (mut core, mut first) = incremental_reconnect();
    core.reconnect();
    core.frame(catch_up(5, 2, 3)).unwrap();
    first.sequence = 6;
    assert_eq!(core.first(first.clone()), Err(Refusal::InvalidInput));
    first.request_id = 3;
    first.session.id = vec![3];
    core.first(first).unwrap();
}

#[test]
fn a_replacement_after_repeated_catch_up_keeps_the_resumed_request_live() {
    let (mut core, mut first) = incremental_reconnect();
    core.reconnect();
    core.frame(catch_up(5, 1, 3)).unwrap();
    let mut sibling = first.clone();
    sibling.subscription.id = 2;
    sibling.subscription.instance = vec![3];
    sibling.sequence = 6;
    sibling.session.id = vec![3];
    sibling.request_id = 3;
    core.first(sibling).unwrap();

    first.sequence = 7;
    first.session.id = vec![3];
    first.request_id = 3;
    core.first(first).unwrap();
}

#[test]
fn interrupted_incremental_reconnect_accepts_the_sibling_that_resumed_first() {
    let (mut core, mut first, mut sibling) = mounted_siblings();
    core.reconnect();
    core.frame(catch_up(3, 1, 2)).unwrap(); // S2 resumes A only.
    core.reconnect();
    core.frame(catch_up(4, 2, 3)).unwrap(); // S3 resumes B before A.
    core.frame(catch_up(5, 1, 4)).unwrap();

    first.sequence = 6;
    first.space_position = 6;
    first.session.id = vec![2];
    first.request_id = 2;
    assert_eq!(core.first(first.clone()), Err(Refusal::InvalidInput));

    sibling.sequence = 6;
    sibling.space_position = 6;
    sibling.request_id = 3;
    assert_eq!(core.first(sibling.clone()), Err(Refusal::InvalidInput));
    sibling.session.id = vec![3];
    let mut changed = sibling.clone();
    changed.subscription.window.count = Some(1);
    assert_eq!(core.first(changed), Err(Refusal::InvalidInput));
    core.first(sibling).unwrap();

    // Binding S3 through B keeps A's resumed request live.
    first.sequence = 7;
    first.request_id = 4;
    for stale in [1, 2] {
        first.session.id = vec![stale];
        assert_eq!(core.first(first.clone()), Err(Refusal::InvalidInput));
    }
    first.session.id = vec![3];
    core.first(first).unwrap();
    core.unsubscribe_session(&[3]).unwrap();
}

#[test]
fn binding_the_last_resumed_subscription_keeps_its_sibling_live() {
    let (mut core, mut a, mut b) = mounted_siblings();
    core.reconnect();
    core.frame(catch_up(3, 1, 2)).unwrap();
    core.reconnect();
    core.frame(catch_up(4, 2, 3)).unwrap();
    core.frame(catch_up(5, 1, 4)).unwrap();

    for (sequence, request, sub) in [(6, 4, &mut a), (7, 3, &mut b)] {
        sub.sequence = sequence;
        sub.space_position = sequence;
        sub.request_id = request;
        sub.session.id = vec![3];
        core.first(sub.clone()).unwrap();
    }
    core.unsubscribe_session(&[3]).unwrap();
}

#[test]
fn a_sibling_resumed_before_the_last_reconnect_cannot_bind_the_session() {
    let (mut core, mut a, mut b) = mounted_siblings();
    core.reconnect();
    core.frame(catch_up(3, 1, 2)).unwrap();
    core.frame(catch_up(4, 2, 3)).unwrap();
    core.reconnect();
    core.frame(catch_up(5, 1, 4)).unwrap();

    b.sequence = 6;
    b.space_position = 6;
    b.request_id = 3;
    b.session.id = vec![2];
    assert_eq!(core.first(b), Err(Refusal::InvalidInput));

    a.sequence = 6;
    a.space_position = 6;
    a.request_id = 4;
    a.session.id = vec![3];
    core.first(a).unwrap();
}

#[test]
fn a_new_subscription_cannot_change_sessions_after_the_last_unmount() {
    let (mut core, mut first, _) = mounted_siblings();
    core.unsubscribe(1);
    core.unsubscribe(2);
    first.subscription.id = 3;
    first.sequence = 3;
    first.session.id = vec![2];
    assert_eq!(core.first(first.clone()), Err(Refusal::Unavailable));
    core.reconnect();
    core.first(first).unwrap();
}

#[test]
fn incremental_reconnect_rejects_the_retired_session_for_every_first() {
    let (mut core, mut first) = incremental_reconnect();
    first.session.id = vec![1];
    assert_eq!(core.first(first.clone()), Err(Refusal::InvalidInput));
    first.request_id = 3;
    assert_eq!(core.first(first.clone()), Err(Refusal::InvalidInput));
    first.subscription.id = 3;
    first.subscription.instance = vec![4];
    first.request_id = 1;
    assert_eq!(core.first(first.clone()), Err(Refusal::InvalidInput));
    first.session.id = vec![2];
    core.first(first).unwrap();
}

#[test]
fn reconnect_baseline_for_the_same_view_keeps_mounted_elements() {
    let mut core = BrowserCore::default();
    let mut first = baseline(&fixture());
    core.first(first.clone()).unwrap();
    let initial = core.tick(1000.).unwrap();
    assert!(!initial.changes.is_empty());

    core.reconnect();
    first.sequence = 2;
    first.request_id = 2;
    first.session.id = vec![2];
    core.first(first).unwrap();
    let renewed = core.tick(1000.).unwrap();
    assert_eq!(
        renewed.changes,
        [Change::Baseline],
        "expected no DOM teardown on identical renewal baseline"
    );
}

#[test]
fn a_waiting_sibling_can_start_a_new_session_before_recovery_finishes() {
    let (mut core, mut first, mut sibling) = mounted_siblings();
    core.reconnect();
    first.sequence = 3;
    first.request_id = 2;
    first.session.id = vec![2];
    core.first(first.clone()).unwrap();

    core.reconnect();
    sibling.sequence = 4;
    sibling.request_id = 3;
    sibling.session.id = vec![3];
    core.first(sibling).unwrap();
    first.sequence = 5;
    first.session.id = vec![3];
    assert_eq!(core.first(first.clone()), Err(Refusal::InvalidInput));
    first.request_id = 3;
    core.first(first).unwrap();
}

#[test]
fn reconnect_keeps_the_resumed_siblings_class_and_deadline_in_either_order() {
    for first_before_frame in [true, false] {
        let mut core = BrowserCore::default();
        let mut first = baseline(&fixture());
        first.rows[0].row.labels.existence = 1;
        let expires = Label {
            confidentiality: vec![vec![Atom::Expires(2)]],
            ..Label::default()
        };
        core.first_with_labels(first.clone(), vec![(1, expires.clone())])
            .unwrap();
        let mut sibling = first.clone();
        sibling.subscription.id = 2;
        sibling.subscription.instance = vec![3];
        sibling.sequence = 2;
        core.first(sibling).unwrap();
        core.tick(1000.).unwrap();

        core.reconnect();
        first.session.id = vec![2];
        first.request_id = 2;
        first.sequence = if first_before_frame { 3 } else { 4 };
        let mut resume = delta(7 - first.sequence, vec![]);
        resume.deltas[0].subscription = 2;
        resume.deltas[0].request_id = Some(2);
        let replace = |core: &mut BrowserCore| {
            core.first_with_labels(first, vec![(1, Label::default())])
                .unwrap();
        };
        if first_before_frame {
            replace(&mut core);
            core.frame(resume).unwrap();
        } else {
            core.frame(resume).unwrap();
            replace(&mut core);
        }
        core.tick(1000.).unwrap();
        assert_eq!(core.next_deadline(1000.), Some(3));
        let mut conflict = delta(5, vec![]);
        conflict.deltas[0].subscription = 2;
        assert_eq!(
            core.frame_with_labels(conflict, vec![(1, Label::default())]),
            Err(Refusal::InvalidInput)
        );
        let mut next = delta(5, vec![]);
        next.deltas[0].subscription = 2;
        core.frame(next).unwrap();
        core.tick(1000.).unwrap();
        assert_eq!(core.next_deadline(1000.), Some(3));
        assert!(core.install_label(1, expires).is_err());
    }
}

#[test]
fn reconnect_without_reads_for_installs_the_redacted_class_atomically() {
    let mut first = baseline(&fixture());
    first.rows[0].row.labels.existence = 1;
    let class = |atom| Label {
        confidentiality: vec![vec![Atom::User("reader".into()), atom]],
        ..Label::default()
    };
    let delegated = class(Atom::User("issuer".into()));
    let redacted = class(Atom::Redacted { digest: [7; 32] });
    let mut core = BrowserCore::default();
    core.first_with_labels(first.clone(), vec![(1, delegated.clone())])
        .unwrap();
    first.sequence += 1;
    first.request_id += 1;
    assert!(
        core.first_with_labels(first.clone(), vec![(1, redacted.clone())])
            .is_err()
    );
    first.session.id = vec![2];
    first.space_position = 0;
    assert!(
        core.first_with_labels(first.clone(), vec![(1, redacted.clone())])
            .is_err()
    );
    core.install_label(1, delegated.clone()).unwrap();
    first.space_position = 1;
    core.first_with_labels(first, vec![(1, redacted)]).unwrap();
    assert!(core.install_label(1, delegated).is_err());
}

#[test]
fn label_expiry_schedules_a_repaint_without_a_row_deadline_or_write() {
    for field in [false, true] {
        let mut first = baseline(&fixture());
        first.policy.time = 1;
        first.rows[0].row.labels.existence = u32::from(!field);
        first.rows[0]
            .row
            .field_labels
            .insert(KEY.0, u32::from(field));
        let label = Label {
            confidentiality: vec![vec![Atom::Expires(2)]],
            ..Label::default()
        };
        let mut core = BrowserCore::default();
        core.first_with_labels(first, vec![(1, label)]).unwrap();
        hole(&core.tick(1000.).unwrap(), 1);
        assert_eq!(core.next_deadline(1000.), Some(3));
        assert!(core.tick(2000.).unwrap().changes.is_empty());
        let batch = core.tick(3000.).unwrap();
        assert!(
            batch.changes.iter().any(|change| match change {
                Change::Unmount { .. } => true,
                Change::SetHole { value, .. } => *value.value == Value::Undefined,
                _ => false,
            }),
            "field={field}: {batch:?}"
        );
        assert_eq!(core.next_deadline(3000.), None);
    }
}

#[test]
fn stored_expiry_is_inclusive_and_support_never_contributes_to_a_group() {
    let plan = fixture();
    let mut first = baseline(&plan);
    first.rows[0].row.expiry = Some(2);
    let verified = verify_plan(&plan).unwrap();
    first.policy.time = 3;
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
    assert_eq!(core.next_deadline(1000.), Some(3));
    assert!(core.tick(1999.).unwrap().changes.is_empty());
    assert!(core.tick(2000.).unwrap().changes.is_empty());
    let batch = core.tick(3000.).unwrap();
    assert!(
        batch
            .changes
            .iter()
            .any(|c| matches!(c,Change::SetHole{value,..} if *value.value==Value::Undefined))
    );
    assert_eq!(core.next_deadline(3000.), None);
}

#[test]
fn release_checks_the_subscribed_projection_even_when_its_field_is_derived() {
    let mut plan = fixture();
    let mut unrelated = plan.templates[&TemplateId(0)].clone();
    unrelated.holes.get_mut(&HoleId(0)).unwrap().sink = SinkClass::Url;
    unrelated.root = TemplateNode::Element {
        tag: "img".into(),
        attributes: [("src".into(), Attribute::Hole { hole: HoleId(0) })].into(),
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

/// A browser can tell a row that it gets from one that it does not get. So the
/// row must have nothing that its person may not read: no stored label, no label
/// that the plan declares, and no private field that the row lacks.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_row_for_prediction_has_nothing_that_its_reader_may_not_read() {
    let public = fixture();
    let mut private = fixture();
    confirm_click(&mut private);
    let readers = |value: &str| PolicyDef {
        confidentiality: Confidentiality {
            clauses: [PolicyClause {
                alternatives: [PolicyAtom {
                    kind: atom_kind::USER,
                    parameters: vec![AtomParameter::Principal {
                        value: value.into(),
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
        authorized_writers: None,
        represented_principal: None,
    };
    private.policies.insert(PolicyId(11), readers("ada"));
    let relation = private.relations.get_mut(&REL).unwrap();
    relation.fields.get_mut(&KEY).unwrap().floor = Some(PolicyId(11));

    let plain = confirmed(1, 1);
    let mut empty = plain.clone();
    empty.row.fields.clear();
    let mut labeled = plain.clone();
    labeled.row.field_labels.insert(KEY.0, 1);
    let mut unknown = plain.clone();
    unknown.row.labels.existence = 2;
    let mut evidence = plain.clone();
    evidence.row.labels.integrity = 1;
    let mut expired = plain.clone();
    expired.row.expiry = Some(-1);
    let class = |id| {
        (id == 1).then(|| Label {
            confidentiality: vec![vec![Atom::User("ada".into())]],
            integrity: vec![],
        })
    };
    // The answers for Ada and for Ben.
    for (plan, row, expected) in [
        (&public, &plain, [true, true]),
        (&public, &empty, [true, true]),
        (&public, &labeled, [true, false]),
        (&public, &unknown, [false, false]),
        (&public, &evidence, [false, false]),
        (&public, &expired, [false, false]),
        (&private, &plain, [true, false]),
        (&private, &empty, [true, false]),
        (&private, &labeled, [true, false]),
    ] {
        let verified = verify_plan(plan).unwrap();
        let mut first = baseline(plan);
        for (person, expected) in ["ada", "ben"].into_iter().zip(expected) {
            first.session.principal = person.into();
            let release = release::Release {
                plan: &verified,
                policy: &first.policy,
                session: &first.session,
            };
            let labels = LabelDictionary::new();
            let (viewer, display) = first.policy.session(&first.session, 0, &labels).unwrap();
            let clearances = [viewer.clearance(), &display];
            let mut admission = release.admission(clearances, class).unwrap();
            for _ in 0..2 {
                assert_eq!(admission.admits(row), expected, "{person}, {row:?}");
            }
        }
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
    ] {
        assert!(CheckedFrame::check(&delta(3, vec![edit]), &[], &state, &releases).is_err());
    }
    // The row that a reference names can be gone (DATA-15).
    let dangling = delta(3, vec![RowEdit::Put(Box::new(linked(2, 3)))]);
    assert!(CheckedFrame::check(&dangling, &[], &state, &releases).is_ok());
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

    // Without a policy, a frame brings only values of the session. The
    // recipient keeps its rows.
    let mut values = delta(3, vec![]);
    values.deltas[0].policy = None;
    let kept = CheckedFrame::check(&values, &[], &state, &releases)
        .unwrap()
        .into_recipient();
    assert!(CheckedFrame::check(&commit, &[], &kept, &releases).is_ok());
    assert!(CheckedFrame::check(&values, &[], &state, &foreign).is_err());
    let mut later = first.policy.clone();
    later.time += 1;
    let release = Release {
        plan: &verified,
        policy: &later,
        session: &first.session,
    };
    assert!(CheckedFrame::check(&values, &[], &state, &[(1, release)].into()).is_err());
    // Such a frame does not answer a request for a window.
    values.deltas[0].request_id = Some(2);
    assert!(CheckedFrame::check(&values, &[], &state, &releases).is_err());
    values.deltas[0].request_id = None;
    values.deltas[0].edits = vec![RowEdit::Put(Box::new(linked(3, 1)))];
    assert!(CheckedFrame::check(&values, &[], &state, &releases).is_err());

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
    confirm_click(&mut plan);
    for omit in 0..=roles.len() {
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
        check_writer(
            &plan,
            &first,
            &first.policy,
            &mut LabelDictionary::new(),
            omit == roles.len(),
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
            wish: None,
            scope: None,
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

/// Both presses send a value of a row of the tab, and the first one can change
/// it. The second one repeats the first, so it ends with it.
#[test]
fn a_press_ends_with_the_refused_one_that_could_change_its_row() {
    let plan = mixed_editor();
    verify_plan(&plan).unwrap();
    let mut first = baseline(&plan);
    first.rows = vec![linked(1, 1)];
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let instance = hole(&core.tick(0.).unwrap(), 7);
    let first = core.submit(click(instance), 1.).unwrap().event.unwrap();
    let second = core.submit(click(instance), 2.).unwrap();
    assert!(second.event.is_none());
    let wait = second.wait.unwrap();
    assert_eq!(wait.earlier, std::slice::from_ref(&first.id));
    core.frame(settled(2, first.id, refusal_outcome())).unwrap();
    core.tick(3.).unwrap();
    let mode = GestureMode::Commit {
        behind: 0,
        waited: wait.number,
    };
    let again = core.gesture_with(click(instance), 4., mode, Ok).unwrap();
    assert!(again.event.is_none() && again.wait.is_none());
}

/// The editor and the count belong to the same instance. Losing the target
/// of the edit also cancels the predicted creation that the count shows.
#[test]
fn an_expired_target_withdraws_the_whole_prediction_between_frames() {
    let mut plan = mixed_editor();
    plan.relations.get_mut(&RelationId(1)).unwrap().scope = Scope::PerSpace;
    scan_template(&mut plan, RelationId(1), TypeId(9)).prediction = Prediction::Predict {
        holes: [HoleId(0)].into(),
    };
    let mut count = fixture().views.remove(&VIEW).unwrap();
    count.template = Some(TemplateId(1));
    plan.views.insert(ViewId(1), count);
    let mut template = fixture().templates.remove(&TemplateId(0)).unwrap();
    template.view = ViewId(1);
    let TemplateNode::Element { events, .. } = &mut template.root else {
        unreachable!()
    };
    events.clear();
    plan.templates.insert(TemplateId(1), template);
    let mut first = baseline(&plan);
    first.rows = vec![linked(1, 2)];
    let mut support = linked(2, 2);
    support.row.expiry = Some(1);
    let mut core = BrowserCore::default();
    core.first_with_support(first, vec![support], vec![])
        .unwrap();
    let mut second = baseline(&plan);
    second.sequence = 2;
    second.request_id = 2;
    second.subscription.id = 2;
    second.subscription.view = ViewId(1);
    second.rows = vec![confirmed(3, 1)];
    core.first(second).unwrap();
    let initial = core.tick(0.).unwrap();
    let count = hole(&initial, 1);
    let press = core.submit(click(hole(&initial, 7)), 1000.).unwrap();
    assert_eq!(hole(&press.render, 2), count);
    assert!(core.tick(1999.).unwrap().changes.is_empty());
    assert_eq!(hole(&core.tick(2000.).unwrap(), 1), count);
    assert!(core.tick(3000.).unwrap().changes.is_empty());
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

/// Changes a single field between a press and its answer.
#[cfg(not(target_arch = "wasm32"))]
fn replay_creations(body: &str) -> (BrowserCore, Submission, Frame) {
    use commonfabric_core_store::schema::Value as Stored;
    // A change to a single field causes the replay to create its first
    // row, without asking the page to predict a scan of the collection.
    let compiled = compile_pattern(
        &r#"
import { handler, pattern, type Default, type PatternState, UI } from "@commonfabric/pattern-language";
interface Item { done: boolean }
interface State { enabled: Default<boolean, false>; items: Default<Item[], []> }
const add = handler<void, State>((_, s) => { CREATE });
const tick = handler<{item: Item}, State>(({item},s) => {
    if (s.items.includes(item)) item.done = !item.done;
});
export const ListView = pattern((s: PatternState<State>) => {
  const toggle = tick(s);
  return { [UI]: <main><button onClick={add(s)}>Add</button>
    {s.items.map(item => <button onClick={() => toggle({item})}>Tick</button>)}
  </main> };
});
"#.replace("CREATE", body),
    );
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let lock = &compiled.updated_lock;
    let (&number, fields) = lock
        .fields
        .iter()
        .find(|(_, f)| f.active.contains_key("enabled"))
        .unwrap();
    let relation = RelationId(number);
    let enabled = fields.active["enabled"];
    let mut first = baseline(&plan);
    let mut row = confirmed(7, 1);
    row.relation = relation;
    row.row.fields = [(enabled, Stored::Bool(false))].into();
    first.rows = vec![row.clone()];
    first.subscription.view = ViewId(lock.views.active["entry#ListView.[UI]"]);
    first.subscription.instance = vec![7; 32];
    first.policy.instance = [7; 32];
    for prefix in ["input", "state"] {
        first.policy.inputs.insert(
            InputId(lock.exports.active[&format!("{prefix}:entry#ListView.enabled")]),
            FieldUse {
                relation,
                field: FieldId(enabled),
            },
        );
    }
    let policy = first.policy.clone();
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    let first = core.tick(0.).unwrap();
    let instance = first
        .changes
        .iter()
        .find_map(|c| match c {
            Change::Mount { instance, .. } => Some(*instance),
            _ => None,
        })
        .unwrap();
    let creator = core.submit(click(instance), 1.).unwrap();
    row.row.version = 2;
    row.row.fields = [(enabled, Stored::Bool(true))].into();
    let mut change = delta(2, vec![RowEdit::Put(Box::new(row))]);
    change.deltas[0].policy = Some(policy);
    (core, creator, change)
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn changed_loop_creations_lose_their_elements_before_the_answer() {
    let (mut core, creator, change) = replay_creations(
        "for (let i = 0; i < 2; i++) { if (s.enabled || i === 1) s.items.push({done: i === 0}); }",
    );
    let key = creator
        .render
        .changes
        .iter()
        .find_map(|change| match change {
            Change::ListInsert { key, .. } => Some(*key),
            _ => None,
        })
        .expect("only B");
    core.frame(change).unwrap();
    let replayed = core.tick(2.).unwrap();
    assert!(
        replayed
            .changes
            .iter()
            .any(|c| matches!(c, Change::ListRemove { key: old, .. } if key == *old))
    );
    assert!(
        !replayed
            .changes
            .iter()
            .any(|c| matches!(c, Change::ListInsert { key: old, .. } if key == *old))
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_new_allocation_on_replay_can_be_named_then_settled() {
    let (mut core, creator, change) =
        replay_creations("if (s.enabled) s.items.push({done: false});");
    let creator = creator.event.unwrap();
    core.frame(change).unwrap();
    let tick = core.tick(2.).unwrap();
    let added = tick
        .changes
        .iter()
        .find_map(|c| match c {
            Change::ListInsert { item, .. } => Some(*item),
            _ => None,
        })
        .expect("row created during replay");
    let follow = core.submit(click(added), 3.).unwrap().event.unwrap();
    assert_eq!(follow.dependencies, vec![creator.id.clone()]);
    assert_eq!(follow.causes.len(), 1);
    let site = follow.causes.values().next().unwrap().creation.site;
    let mut commit = settled(3, creator.id, Outcome::Committed);
    commit.settlements[0].allocations.push(Allocation {
        site,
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
    core.frame(settled(4, follow.id.clone(), refusal_outcome()))
        .unwrap();
    assert!(
        core.tick(5.)
            .unwrap()
            .changes
            .iter()
            .any(|c| matches!(c,Change::Refused{event:Some(id), ..} if *id==follow.id))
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

fn plan_type(plan: &mut ExecutablePlan, ty: TypeDef) -> TypeId {
    if let Some(index) = plan.types.iter().position(|existing| *existing == ty) {
        return TypeId(index as u32);
    }
    let id = TypeId(plan.types.len() as u32);
    plan.types.push(ty);
    id
}

struct PureBody {
    parameters: Vec<TypeId>,
    instructions: Vec<Instruction>,
}

impl PureBody {
    fn new(parameters: Vec<TypeId>) -> Self {
        Self {
            parameters,
            instructions: vec![],
        }
    }

    fn add(&mut self, ty: TypeId, operation: Operation) -> ValueId {
        let id = ValueId((self.parameters.len() + self.instructions.len()) as u32);
        self.instructions.push(instruction(Some(ty), operation));
        id
    }

    fn finish(self, plan: &mut ExecutablePlan, ty: TypeId, value: ValueId) -> FunctionId {
        let signature = plan_type(
            plan,
            TypeDef::Signature {
                parameters: self.parameters.clone(),
                result: ty,
            },
        );
        let id = FunctionId(plan.functions.len() as u32);
        plan.functions.push(Function {
            signature,
            kind: FunctionKind::Pure,
            locals: vec![],
            calls: Default::default(),
            effects: Default::default(),
            result_label: LabelExpr::Dynamic,
            body: Block {
                parameters: self.parameters,
                instructions: self.instructions,
                result: None,
                exit: Exit::Return { value: Some(value) },
            },
        });
        id
    }
}

fn plan_constant(plan: &mut ExecutablePlan, ty: TypeId, value: Literal) -> ConstantId {
    let id = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value { ty, value });
    id
}

fn edge(node: u32, row_type: TypeId) -> QueryEdge {
    QueryEdge {
        node: NodeId(node),
        row_type,
    }
}

fn query_reader(plan: &mut ExecutablePlan, query: QueryId) -> FunctionId {
    let definition = &plan.queries[&query];
    let parameters = definition
        .parameters
        .iter()
        .filter_map(|p| (p.source == ParameterSource::Caller).then_some(p.ty))
        .collect::<Vec<_>>();
    let relations = definition
        .inputs
        .iter()
        .filter_map(|input| match input {
            ViewInput::Relation { relation } => Some(*relation),
            _ => None,
        })
        .collect();
    let output = definition.output.row_type;
    let result = plan_type(plan, TypeDef::Array { element: output });
    let mut body = PureBody::new(parameters);
    let value = body.add(
        result,
        Operation::Query {
            query,
            arguments: (0..body.parameters.len() as u32).map(ValueId).collect(),
            cardinality: Cardinality::Many,
        },
    );
    let function = body.finish(plan, result, value);
    plan.functions[function.0 as usize].effects.reads = ReadSummary {
        queries: [query].into(),
        relations,
        ..Default::default()
    };
    function
}

fn oracle_key(key: &RowKey) -> oracle::RowKey {
    oracle::RowKey {
        relation: key.relation,
        id: key.id,
    }
}

fn oracle_value(datum: &Datum) -> oracle::Datum {
    let value = match &*datum.value {
        Value::Undefined => oracle::Value::Undefined,
        Value::Int(value) => oracle::Value::Int(*value),
        Value::Bool(value) => oracle::Value::Bool(*value),
        Value::Number(value) => oracle::Value::Number(*value),
        Value::Date(value) => oracle::Value::Date(*value),
        Value::Time(value) => oracle::Value::Time(*value),
        Value::Text(value) => oracle::Value::Text(value.clone()),
        Value::Array(values) => oracle::Value::Array(values.iter().map(oracle_value).collect()),
        Value::Record(fields) => oracle::Value::Record(
            fields
                .iter()
                .map(|(id, value)| (*id, oracle_value(value)))
                .collect(),
        ),
        Value::Reference(commonfabric_core_exec::Reference::Pattern { use_id, bindings }) => {
            oracle::Value::Reference(oracle::Reference::Pattern {
                use_id: *use_id,
                bindings: bindings
                    .iter()
                    .map(|(id, value)| (*id, oracle_value(value)))
                    .collect(),
            })
        }
        Value::Reference(commonfabric_core_exec::Reference::Row(row)) => {
            oracle::Value::Reference(oracle::Reference::Row(oracle_key(row)))
        }
        Value::Reference(commonfabric_core_exec::Reference::Field {
            row,
            field,
            writable,
        }) => oracle::Value::Reference(oracle::Reference::Field {
            row: oracle_key(row),
            field: *field,
            writable: *writable,
        }),
        Value::Principal(value) => oracle::Value::Principal(value.clone()),
        Value::Enum(value) => oracle::Value::Enum(*value),
        Value::Some(value) => oracle::Value::Some(oracle_value(value)),
        Value::Reason(reason) => oracle::Value::Reason(*reason),
        Value::Null => oracle::Value::Null,
        Value::Union { tag, payload } => oracle::Value::Union {
            tag: *tag,
            payload: oracle_value(payload),
        },
        Value::Vector { origin, components } => oracle::Value::Vector {
            origin: origin.clone(),
            components: components.clone(),
        },
        value => panic!("unexpected differential fixture value {value:?}"),
    };
    oracle::Datum::new(value, datum.label.clone())
}

/// The library operations that the compared functions call.
fn oracle_library() -> BTreeMap<LibraryOpId, LibraryOp> {
    use commonfabric_core_oplib::collections::Family;
    use commonfabric_core_verify::BootstrapLibraryOp::*;
    let bytes = [
        BytesFromBase64,
        BytesFromHex,
        BytesFromText,
        BytesToBase64,
        BytesToHex,
        BytesToText,
        BytesSha256,
    ];
    [
        (MathAbs, LibraryOp::Numeric("abs")),
        (StringConcat, LibraryOp::String("concat")),
        (StringLength, LibraryOp::String("length")),
        (StringLess, LibraryOp::String("less")),
        (StringGreater, LibraryOp::String("greater")),
        (StringRepeat, LibraryOp::String("repeat")),
        (StringSlice, LibraryOp::String("slice")),
        (StringSplit, LibraryOp::String("split")),
        (StringSubstring, LibraryOp::String("substring")),
        (StringCharAt, LibraryOp::String("charAt")),
        (StringIndex, LibraryOp::String("index")),
        (StringAt, LibraryOp::String("at")),
        (StringCharCodeAt, LibraryOp::String("charCodeAt")),
        (StringCodePointAt, LibraryOp::String("codePointAt")),
        (StringIndexOf, LibraryOp::String("indexOf")),
        (StringLastIndexOf, LibraryOp::String("lastIndexOf")),
        (StringIncludes, LibraryOp::String("includes")),
        (StringStartsWith, LibraryOp::String("startsWith")),
        (StringEndsWith, LibraryOp::String("endsWith")),
        (RegExpMatch, LibraryOp::RegExp("match")),
        (RegExpMatchAll, LibraryOp::RegExp("matchAll")),
        (ArrayJoin, LibraryOp::Collection(Family::Array, "join")),
        (
            ArrayIncludes,
            LibraryOp::Collection(Family::Array, "includes"),
        ),
        (ArrayLength, LibraryOp::Collection(Family::Array, "length")),
        (
            ArrayToSorted,
            LibraryOp::Collection(Family::Array, "toSorted"),
        ),
        (ArrayAt, LibraryOp::Collection(Family::Array, "at")),
        (ArrayConcat, LibraryOp::Collection(Family::Array, "concat")),
        (ArrayWith, LibraryOp::Collection(Family::Array, "with")),
        (
            ArrayToSpliced,
            LibraryOp::Collection(Family::Array, "toSpliced"),
        ),
        (
            ArrayToSorted,
            LibraryOp::Collection(Family::Array, "toSorted"),
        ),
    ]
    .into_iter()
    .chain(bytes.map(|operation| (operation, LibraryOp::Bytes(operation))))
    .map(|(id, operation)| (LibraryOpId(id as u32), operation))
    .collect()
}

fn oracle_query(
    evaluator: &Evaluator<'_>,
    query: QueryId,
    args: &[Datum],
    labels: &mut LabelDictionary,
) -> oracle::Run {
    interpret_query(
        evaluator.plan(),
        query,
        args.iter().map(oracle_value).collect(),
        &Environment {
            origin: Default::default(),
            delegate: None,
            world: &oracle_world(evaluator.world),
            clearance: evaluator.session.clearance(),
            reader: None,
            library: &oracle_library(),
            identity: evaluator.identity,
            ingress: 0,
        },
        labels,
        1_000_000,
    )
    .unwrap()
}

fn oracle_run(
    evaluator: &Evaluator<'_>,
    function: FunctionId,
    args: &[Datum],
    labels: &mut LabelDictionary,
) -> oracle::Run {
    interpret(
        evaluator.plan(),
        function,
        args.iter().map(oracle_value).collect(),
        &Environment {
            delegate: None,
            origin: Default::default(),
            world: &oracle_world(evaluator.world),
            clearance: evaluator.session.clearance(),
            reader: None,
            library: &oracle_library(),
            identity: evaluator.identity,
            ingress: 0,
        },
        labels,
        1_000_000,
    )
    .unwrap()
}

fn assert_query_matches(
    evaluator: &Evaluator<'_>,
    query: QueryId,
    reader: FunctionId,
    args: &[Datum],
    labels: &mut LabelDictionary,
) -> Vec<commonfabric_core_exec::eval::OutputRow> {
    let output = evaluator
        .query(query, args, labels, 1_000_000, &mut Default::default())
        .unwrap();
    let mut records: Vec<_> = output.rows.iter().map(|row| row.record.clone()).collect();
    let list = |records: &Vec<Datum>| {
        let list = Value::Array(records.clone());
        oracle_value(&Datum::new(list, output.existence.clone()))
    };
    let expected = oracle_query(evaluator, query, args, labels);
    assert_eq!(list(&records), expected.result.unwrap());
    // A function that reads the list gives each row the label of all of it.
    for record in &mut records {
        record.label = labels.join_ids(&output.existence, &record.label).unwrap();
    }
    let expected = oracle_run(evaluator, reader, args, labels);
    assert_eq!(list(&records), expected.result.unwrap());
    output.rows
}

fn insert_ordered(
    world: &mut World,
    relation: RelationId,
    identity: &SpaceIdentity,
    labels: &LabelDictionary,
    order: u64,
    fields: impl IntoIterator<Item = (FieldId, Value)>,
) -> RowKey {
    let key = RowKey {
        relation,
        ..key(identity, order)
    };
    world
        .existence
        .entry(relation)
        .or_insert_with(|| labels.public());
    world
        .row_order
        .insert(key.clone(), (order, labels.public()));
    let fields = fields
        .into_iter()
        .map(|(field, value)| {
            world
                .field_labels
                .insert((relation, field), labels.public());
            (field, Datum::new(value, labels.public()))
        })
        .collect();
    world.rows.insert(
        key.clone(),
        Row {
            existence: labels.public(),
            fields,
        },
    );
    key
}

#[test]
fn query_under_a_private_branch_matches_reference_nested_labels() {
    let mut plan = fixture();
    let query = QueryId(1);
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let rows = plan_type(&mut plan, TypeDef::Array { element: ROW });
    let group = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: [(KEY, field(INT)), (COUNT, field(rows))].into(),
        },
    );
    let groups = plan_type(&mut plan, TypeDef::Array { element: group });
    let output = plan_type(
        &mut plan,
        TypeDef::Record {
            fields: [(KEY.0, field(INT)), (COUNT.0, field(groups))].into(),
        },
    );
    let outputs = plan_type(&mut plan, TypeDef::Array { element: output });
    let mut apply = PureBody::new(vec![groups, INT]);
    let record = apply.add(
        output,
        Operation::RecordNew {
            fields: vec![
                RecordEntry {
                    field: KEY.0,
                    value: ValueId(1),
                },
                RecordEntry {
                    field: COUNT.0,
                    value: ValueId(0),
                },
            ],
        },
    );
    let result = apply.add(
        outputs,
        Operation::ArrayNew {
            elements: vec![record],
        },
    );
    let apply = apply.finish(&mut plan, outputs, result);
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![],
            nodes: vec![
                QueryNode {
                    row_type: ROW,
                    operator: Operator::Scan { relation: REL },
                },
                QueryNode {
                    row_type: group,
                    operator: Operator::Group {
                        from: edge(0, ROW),
                        key: FunctionId(0),
                        aggregates: [(
                            COUNT,
                            Aggregate {
                                kind: AggregateKind::Collect,
                                value: None,
                                predicate: None,
                                empty: None,
                            },
                        )]
                        .into(),
                        site: SiteId([35; 32]),
                    },
                },
                QueryNode {
                    row_type: output,
                    operator: Operator::ApplyWithArguments {
                        sources: vec![edge(1, group)],
                        arguments: vec![QueryArgument::Constant { id: ConstantId(0) }],
                        function: apply,
                        site: SiteId([36; 32]),
                    },
                },
            ],
            output: edge(2, output),
            identity: ElementIdentity::Untraced,
            ..point_query()
        },
    );
    let arm = |operation| {
        Box::new(Arm {
            arguments: vec![],
            body: Block {
                parameters: vec![],
                result: Some(outputs),
                instructions: vec![instruction(Some(outputs), operation)],
                exit: Exit::Yield {
                    value: Some(ValueId(0)),
                },
            },
        })
    };
    let mut body = PureBody::new(vec![boolean]);
    let value = body.add(
        outputs,
        Operation::If {
            condition: ValueId(0),
            yes: arm(Operation::Query {
                query,
                arguments: vec![],
                cardinality: Cardinality::Many,
            }),
            no: arm(Operation::ArrayNew { elements: vec![] }),
        },
    );
    let reader = body.finish(&mut plan, outputs, value);
    plan.functions[reader.0 as usize].effects.reads = ReadSummary {
        queries: [query].into(),
        relations: [REL].into(),
        ..Default::default()
    };
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[46; 32]);
    let mut world = world(&labels);
    insert_ordered(
        &mut world,
        REL,
        &identity,
        &labels,
        0,
        [(KEY, Value::Int(7))],
    );
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        })
        .unwrap();
    let args = [Datum::new(Value::Bool(true), private.clone())];
    let expected = oracle_run(&evaluator, reader, &args, &mut labels)
        .result
        .unwrap();
    let actual = evaluator
        .function(reader, args.to_vec(), &mut labels, 1_000_000)
        .unwrap()
        .result
        .unwrap();
    assert_eq!(oracle_value(&actual), expected);
    let Value::Array(output) = &*actual.value else {
        panic!("expected query output rows");
    };
    let Value::Record(fields) = &*output[0].value else {
        panic!("expected apply result fields");
    };
    assert_eq!(fields[&KEY.0].label, private);
    let Value::Array(groups) = &*fields[&COUNT.0].value else {
        panic!("expected group rows");
    };
    let Value::Record(group) = &*groups[0].value else {
        panic!("expected group fields");
    };
    let collected = &group[&COUNT.0];
    assert_eq!(collected.label, private);
    let Value::Array(members) = &*collected.value else {
        panic!("expected collected rows");
    };
    assert_eq!(members[0].label, private);
}

#[test]
fn collect_tallies_keep_vote_order_through_group_and_left_join() {
    let mut plan = fixture();
    let votes = RelationId(1);
    let query = QueryId(1);
    let group_key = FieldId(4);
    let collected = FieldId(5);
    let count = FieldId(6);
    let matched = FieldId(7);
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let vote_fields = [(KEY, field(INT)), (COUNT, field(INT))];
    let vote = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: vote_fields.clone().into(),
        },
    );
    let vote_array = plan_type(&mut plan, TypeDef::Array { element: vote });
    let tally_fields = [
        (group_key, field(INT)),
        (collected, field(vote_array)),
        (count, field(INT)),
    ];
    let tally = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: tally_fields.clone().into(),
        },
    );
    let joined_fields = [(KEY, field(INT)), (matched, field(boolean))]
        .into_iter()
        .chain(tally_fields.into_iter().map(|(id, field)| {
            (
                id,
                FieldType {
                    optional: true,
                    ..field
                },
            )
        }))
        .collect();
    let joined = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: joined_fields,
        },
    );
    let original = plan.relations[&REL].clone();
    plan.relations.insert(
        votes,
        RelationDef {
            row_type: vote,
            fields: vote_fields
                .into_iter()
                .map(|(id, ty)| {
                    (
                        id,
                        FieldDef {
                            ty,
                            ..original.fields[&KEY].clone()
                        },
                    )
                })
                .collect(),
            ..original
        },
    );
    let mut project = PureBody::new(vec![vote]);
    let option = project.add(
        INT,
        Operation::RowGet {
            row: ValueId(0),
            field: KEY,
        },
    );
    let project = project.finish(&mut plan, INT, option);
    field_read(&mut plan, project, votes, KEY);
    let zero = plan_constant(&mut plan, INT, Literal::Int { value: 0 });
    let mut predicate = PureBody::new(vec![vote]);
    let rating = predicate.add(
        INT,
        Operation::RowGet {
            row: ValueId(0),
            field: COUNT,
        },
    );
    let zero = predicate.add(INT, Operation::Constant { constant: zero });
    let positive = predicate.add(
        boolean,
        Operation::IntCompare {
            op: Comparison::Greater,
            left: rating,
            right: zero,
        },
    );
    let predicate = predicate.finish(&mut plan, boolean, positive);
    field_read(&mut plan, predicate, votes, COUNT);
    let site = SiteId([31; 32]);
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![],
            nodes: vec![
                QueryNode {
                    row_type: ROW,
                    operator: Operator::Scan { relation: REL },
                },
                QueryNode {
                    row_type: vote,
                    operator: Operator::Scan { relation: votes },
                },
                QueryNode {
                    row_type: tally,
                    operator: Operator::Group {
                        from: edge(1, vote),
                        key: project,
                        aggregates: [
                            (
                                collected,
                                Aggregate {
                                    kind: AggregateKind::Collect,
                                    value: None,
                                    predicate: Some(predicate),
                                    empty: None,
                                },
                            ),
                            (
                                count,
                                Aggregate {
                                    kind: AggregateKind::Count,
                                    value: None,
                                    predicate: None,
                                    empty: None,
                                },
                            ),
                        ]
                        .into(),
                        site: SiteId([30; 32]),
                    },
                },
                QueryNode {
                    row_type: joined,
                    operator: Operator::Join {
                        left: edge(0, ROW),
                        right: edge(2, tally),
                        on: vec![JoinKey {
                            left: KEY,
                            right: group_key,
                        }],
                        kind: JoinKind::Left { matched },
                        site,
                    },
                },
            ],
            output: edge(3, joined),
            viewer_dependent: false,
            inputs: [
                ViewInput::Relation { relation: REL },
                ViewInput::Relation { relation: votes },
            ]
            .into(),
            identity: ElementIdentity::Join {
                left: NodeId(0),
                right: NodeId(2),
                site,
            },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        },
    );
    let reader = query_reader(&mut plan, query);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[43; 32]);
    let mut world = world(&labels);
    for option in 1..=3 {
        insert_ordered(
            &mut world,
            REL,
            &identity,
            &labels,
            option as u64,
            [(KEY, Value::Int(option))],
        );
    }
    for (order, (option, rating)) in [(1, 5), (2, -1), (1, 2), (1, 5), (1, -1)]
        .into_iter()
        .enumerate()
    {
        insert_ordered(
            &mut world,
            votes,
            &identity,
            &labels,
            order as u64,
            [(KEY, Value::Int(option)), (COUNT, Value::Int(rating))],
        );
    }
    let bindings = BTreeMap::new();
    let writers = BTreeMap::new();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    let rows = assert_query_matches(&evaluator, query, reader, &[], &mut labels);
    let Value::Array(contributions) = &*rows[0].field(collected).unwrap().value else {
        panic!("expected tally");
    };
    let ratings = contributions
        .iter()
        .map(|datum| {
            let Value::Record(fields) = &*datum.value else {
                panic!("expected vote");
            };
            (*fields[&COUNT.0].value).clone()
        })
        .collect::<Vec<_>>();
    assert_eq!(ratings, [Value::Int(5), Value::Int(2), Value::Int(5)]);
    assert_eq!(*rows[0].field(count).unwrap().value, Value::Int(4));
    assert_eq!(
        *rows[1].field(collected).unwrap().value,
        Value::Array(vec![])
    );
    assert_eq!(*rows[2].field(matched).unwrap().value, Value::Bool(false));
    assert_eq!(*rows[2].field(collected).unwrap().value, Value::Undefined);
}

#[test]
fn apply_projects_guarded_paths_and_computes_arguments_after_source_arrays() {
    use commonfabric_core_kernel::{IntegrityAtom, IntegrityPattern};
    let mut plan = fixture();
    let query = QueryId(1);
    let number = plan_type(&mut plan, TypeDef::Number);
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let date = plan_type(&mut plan, TypeDef::Date);
    let reason = plan_type(&mut plan, TypeDef::UnavailableReason);
    let available = plan_type(&mut plan, TypeDef::Available { value: INT });
    let floor = PolicyId(0);
    plan.policies.insert(
        floor,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: Default::default(),
            },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        },
    );
    let nested = plan_type(
        &mut plan,
        TypeDef::Record {
            fields: [(
                COUNT.0,
                FieldType {
                    optional: true,
                    requires_integrity: Some(floor),
                    ..field(INT)
                },
            )]
            .into(),
        },
    );
    let argument = plan_type(
        &mut plan,
        TypeDef::Record {
            fields: [(KEY.0, field(nested))].into(),
        },
    );
    let result = plan_type(
        &mut plan,
        TypeDef::Record {
            fields: [(0, field(INT)), (1, field(boolean)), (2, field(number))].into(),
        },
    );
    let result_array = plan_type(&mut plan, TypeDef::Array { element: result });
    let rows = plan_type(&mut plan, TypeDef::Array { element: ROW });
    let mut compute = PureBody::new(vec![date]);
    let numeric_date = compute.add(number, Operation::ContextNumber { value: ValueId(0) });
    let compute = compute.finish(&mut plan, number, numeric_date);
    let mut apply = PureBody::new(vec![rows, available, number]);
    let count = apply.add(INT, Operation::ArrayLen { array: ValueId(0) });
    let unavailable = apply.add(
        reason,
        Operation::ReasonOf {
            input: ParameterId(1),
        },
    );
    let refused = apply.add(
        boolean,
        Operation::ReasonIs {
            value: unavailable,
            reason: UnavailableReason::Refused,
        },
    );
    let record = apply.add(
        result,
        Operation::RecordNew {
            fields: [count, refused, ValueId(2)]
                .into_iter()
                .enumerate()
                .map(|(field, value)| RecordEntry {
                    field: field as u32,
                    value,
                })
                .collect(),
        },
    );
    let output = apply.add(
        result_array,
        Operation::ArrayNew {
            elements: vec![record],
        },
    );
    let apply = apply.finish(&mut plan, result_array, output);
    let site = SiteId([32; 32]);
    let path = vec![KEY, COUNT];
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![
                Parameter {
                    id: ParameterId(1),
                    ty: argument,
                    source: ParameterSource::Caller,
                },
                Parameter {
                    id: ParameterId(2),
                    ty: date,
                    source: ParameterSource::Caller,
                },
            ],
            nodes: vec![
                QueryNode {
                    row_type: ROW,
                    operator: Operator::Scan { relation: REL },
                },
                QueryNode {
                    row_type: result,
                    operator: Operator::ApplyWithArguments {
                        sources: vec![edge(0, ROW)],
                        arguments: vec![
                            QueryArgument::GuardedParameter {
                                id: ParameterId(1),
                                path: path.clone(),
                                available: true,
                            },
                            QueryArgument::ComputeWithParameter {
                                id: ParameterId(2),
                                function: compute,
                            },
                        ],
                        function: apply,
                        site,
                    },
                },
            ],
            output: edge(1, result),
            viewer_dependent: false,
            inputs: [ViewInput::Relation { relation: REL }].into(),
            identity: ElementIdentity::Untraced,
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![GuardedInput {
                parameter: ParameterId(1),
                path,
                consumer: apply,
            }],
        },
    );
    let reader = query_reader(&mut plan, query);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[44; 32]);
    let mut world = world(&labels);
    let receipt = IntegrityAtom::PolicyCertified {
        policy_id: "settings".into(),
        enforcer: None,
    };
    let trusted = labels
        .intern(Label {
            integrity: vec![receipt],
            confidentiality: vec![vec![Atom::User("reader".into())]],
        })
        .unwrap();
    let required = [IntegrityPattern::PolicyCertified {
        policy_id: Some("settings".into()),
        enforcer: None,
    }];
    world.integrity.insert(
        floor,
        Clearance::new(
            &make_principal(0, &[]),
            &required,
            MemoPosition::default(),
            None,
        ),
    );
    world.existence.insert(
        REL,
        labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("reader".into())]],
                ..Default::default()
            })
            .unwrap(),
    );
    for order in 0..2 {
        insert_ordered(
            &mut world,
            REL,
            &identity,
            &labels,
            order,
            [(KEY, Value::Int(9))],
        );
    }
    let bindings = BTreeMap::new();
    let writers = BTreeMap::new();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    for (label, refused) in [
        (Some(trusted), false),
        (Some(labels.public()), true),
        (None, true),
    ] {
        let public = labels.public();
        let fields = label
            .into_iter()
            .map(|label| (COUNT.0, Datum::new(Value::Int(17), label)))
            .collect();
        let settings = Datum::new(
            Value::Record([(KEY.0, Datum::new(Value::Record(fields), public.clone()))].into()),
            public.clone(),
        );
        let args = [settings, Datum::new(Value::Date(-17), public)];
        let output = assert_query_matches(&evaluator, query, reader, &args, &mut labels);
        assert_eq!(output.len(), 1);
        assert_eq!(*output[0].field(KEY).unwrap().value, Value::Int(2));
        assert_eq!(*output[0].field(COUNT).unwrap().value, Value::Bool(refused));
        assert_eq!(
            *output[0].field(FieldId(2)).unwrap().value,
            Value::Number(Number::new(-17.0))
        );
        assert_eq!(
            output[0].id,
            mint(
                &identity,
                &Cause::Derived {
                    site,
                    from: commonfabric_core_ir::identity::Derivation::Distinct(
                        commonfabric_core_ir::identity::IdentityKey::Integer(0),
                    ),
                }
            )
        );
    }
    let outsider = session(&labels, "outsider", 0);
    let evaluator = Evaluator::new(&verified, &world, &outsider, &identity, &bindings, &writers);
    let public = labels.public();
    let args = [
        Datum::new(
            Value::Record(
                [(
                    KEY.0,
                    Datum::new(Value::Record(BTreeMap::new()), public.clone()),
                )]
                .into(),
            ),
            public.clone(),
        ),
        Datum::new(Value::Date(0), public),
    ];
    let expected = oracle_run(&evaluator, reader, &args, &mut labels)
        .result
        .unwrap_err();
    let actual = evaluator
        .function(reader, args.to_vec(), &mut labels, 1_000_000)
        .unwrap()
        .result
        .unwrap_err();
    assert_eq!(
        actual.fault,
        commonfabric_core_exec::runtime::RunFault::ReadRefused
    );
    assert_eq!(expected.fault, oracle::RunFault::ReadRefused);
    assert_eq!(actual.label, expected.label);
    assert_eq!(actual.label, world.existence[&REL]);
}

fn field_read(
    plan: &mut ExecutablePlan,
    function: FunctionId,
    relation: RelationId,
    field: FieldId,
) {
    let reads = &mut plan.functions[function.0 as usize].effects.reads;
    reads.relations.insert(relation);
    reads.fields.insert(FieldUse { relation, field });
}

fn record_type(plan: &mut ExecutablePlan, types: &[TypeId]) -> TypeId {
    plan_type(
        plan,
        TypeDef::Record {
            fields: types
                .iter()
                .enumerate()
                .map(|(index, ty)| (index as u32, field(*ty)))
                .collect(),
        },
    )
}

impl PureBody {
    fn record(&mut self, ty: TypeId, fields: &[ValueId]) -> ValueId {
        self.add(
            ty,
            Operation::RecordNew {
                fields: fields
                    .iter()
                    .enumerate()
                    .map(|(index, value)| RecordEntry {
                        field: index as u32,
                        value: *value,
                    })
                    .collect(),
            },
        )
    }

    fn constant(&mut self, ty: TypeId, constant: ConstantId) -> ValueId {
        self.add(ty, Operation::Constant { constant })
    }

    fn array_get(&mut self, ty: TypeId, array: ValueId, index: ValueId) -> ValueId {
        self.add(
            ty,
            Operation::ArrayGet {
                array,
                index,
                out_of_range: OutOfRange::Fault,
            },
        )
    }
}

#[test]
fn search_windows_slice_the_ranked_order_with_dynamic_and_literal_bounds() {
    let mut plan = fixture();
    let indexed = QueryId(1);
    let recomputed = QueryId(2);
    let relation = RelationId(1);
    let route = FieldId(0);
    let document = FieldId(1);
    let content = FieldId(2);
    let index = SearchIndexId(0);
    let number = plan_type(&mut plan, TypeDef::Number);
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let text = plan_type(&mut plan, TypeDef::String);
    let row_fields = [
        (route, field(INT)),
        (document, field(text)),
        (content, field(INT)),
    ];
    let row = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: row_fields.clone().into(),
        },
    );
    let text_fields = plan_type(&mut plan, TypeDef::Array { element: text });
    let keys = plan_type(
        &mut plan,
        TypeDef::Array {
            element: text_fields,
        },
    );
    let rows = plan_type(&mut plan, TypeDef::Array { element: row });
    let projected = plan_type(&mut plan, TypeDef::Array { element: INT });
    let span = record_type(&mut plan, &[number; 3]);
    let spans = plan_type(&mut plan, TypeDef::Array { element: span });
    let text_rank = record_type(&mut plan, &[INT, number, spans]);
    let text_ranks = plan_type(&mut plan, TypeDef::Array { element: text_rank });
    let hit = record_type(&mut plan, &[INT, INT, number]);
    let hits = plan_type(&mut plan, TypeDef::Array { element: hit });
    let bound = plan_type(&mut plan, TypeDef::Optional { value: number });
    let spec = SearchSpec::Text {
        weights: Some(vec![Number::new(2.0)]),
        any: false,
        prefix: true,
    };
    let mut text_ranker = PureBody::new(vec![keys, text]);
    let ranks = text_ranker.add(
        text_ranks,
        Operation::SearchRanks {
            keys: ValueId(0),
            target: ValueId(1),
            spec: spec.clone(),
        },
    );
    let text_ranker = text_ranker.finish(&mut plan, text_ranks, ranks);
    let positions = [0, 1, 2].map(|value| plan_constant(&mut plan, INT, Literal::Int { value }));
    let mut key = PureBody::new(vec![row]);
    let text_value = key.add(
        text,
        Operation::RowGet {
            row: ValueId(0),
            field: document,
        },
    );
    let key_array = key.add(
        text_fields,
        Operation::ArrayNew {
            elements: vec![text_value],
        },
    );
    let key = key.finish(&mut plan, text_fields, key_array);
    field_read(&mut plan, key, relation, document);

    let mut read_field = |id| {
        let mut body = PureBody::new(vec![row]);
        let result = body.add(
            INT,
            Operation::RowGet {
                row: ValueId(0),
                field: id,
            },
        );
        let function = body.finish(&mut plan, INT, result);
        field_read(&mut plan, function, relation, id);
        function
    };
    let partition = read_field(route);
    let project = read_field(content);
    let mut filter = PureBody::new(vec![row]);
    let id = filter.add(
        INT,
        Operation::RowGet {
            row: ValueId(0),
            field: content,
        },
    );
    let zero = filter.constant(INT, positions[0]);
    let positive = filter.add(
        boolean,
        Operation::IntCompare {
            op: Comparison::Greater,
            left: id,
            right: zero,
        },
    );
    let filter = filter.finish(&mut plan, boolean, positive);
    field_read(&mut plan, filter, relation, content);
    let original = plan.relations[&REL].clone();
    plan.relations.insert(
        relation,
        RelationDef {
            row_type: row,
            fields: row_fields
                .into_iter()
                .map(|(id, ty)| {
                    (
                        id,
                        FieldDef {
                            ty,
                            ..original.fields[&KEY].clone()
                        },
                    )
                })
                .collect(),
            indexes: [(
                index,
                IndexDef::Search {
                    site: SiteId([33; 32]),
                    key,
                    filter: Some(filter),
                    parts: vec![partition],
                    spec: spec.clone(),
                },
            )]
            .into(),
            ..original
        },
    );

    let mut ranker = PureBody::new(vec![projected, keys, text]);
    let ranks = ranker.add(
        text_ranks,
        Operation::SearchRanks {
            keys: ValueId(1),
            target: ValueId(2),
            spec,
        },
    );
    let mut ranked = Vec::new();
    for position in positions {
        let ordinal = ranker.constant(INT, position);
        let rank = ranker.array_get(text_rank, ranks, ordinal);
        let position = ranker.add(
            INT,
            Operation::RecordGet {
                record: rank,
                field: 0,
            },
        );
        let score = ranker.add(
            number,
            Operation::RecordGet {
                record: rank,
                field: 1,
            },
        );
        let value = ranker.array_get(INT, ValueId(0), position);
        ranked.push(ranker.record(hit, &[position, value, score]));
    }
    let output = ranker.add(hits, Operation::ArrayNew { elements: ranked });
    let indexed_ranker = ranker.finish(&mut plan, hits, output);

    let mut ranker = PureBody::new(vec![rows, text]);
    let mut ranked = Vec::new();
    for (position, score) in [(2, 3.0), (1, 1.0), (0, 1.0)] {
        let position = ranker.constant(INT, positions[position]);
        let source = ranker.array_get(row, ValueId(0), position);
        let value = ranker.add(
            INT,
            Operation::RowGet {
                row: source,
                field: content,
            },
        );
        let score = plan_constant(
            &mut plan,
            number,
            Literal::Number {
                value: Number::new(score),
            },
        );
        let score = ranker.constant(number, score);
        ranked.push(ranker.record(hit, &[position, value, score]));
    }
    let output = ranker.add(hits, Operation::ArrayNew { elements: ranked });
    let recomputed_ranker = ranker.finish(&mut plan, hits, output);
    field_read(&mut plan, recomputed_ranker, relation, content);

    let scan = QueryNode {
        row_type: row,
        operator: Operator::Scan { relation },
    };
    let value_arg = |id| QueryArgument::Parameter {
        id: ParameterId(id),
    };
    let mut readers = Vec::new();
    for query in [indexed, recomputed] {
        let indexed_query = query == indexed;
        let operator = if indexed_query {
            Operator::IndexedSearch {
                sources: [positions[2], positions[1]]
                    .into_iter()
                    .map(|id| IndexedSearchSource {
                        from: edge(0, row),
                        index,
                        parts: vec![QueryArgument::Constant { id }],
                        project: Some(project),
                    })
                    .collect(),
                target: value_arg(0),
                rows: INT,
                function: indexed_ranker,
                site: SiteId([34; 32]),
            }
        } else {
            Operator::RecomputedSearch {
                from: edge(0, row),
                target: value_arg(0),
                function: recomputed_ranker,
                direction: Direction::Ascending,
            }
        };
        let end = if indexed_query {
            value_arg(2)
        } else {
            QueryArgument::Constant { id: positions[2] }
        };
        let mut parameters = vec![
            Parameter {
                id: ParameterId(0),
                ty: text,
                source: ParameterSource::Caller,
            },
            Parameter {
                id: ParameterId(1),
                ty: number,
                source: ParameterSource::Caller,
            },
        ];
        if indexed_query {
            parameters.push(Parameter {
                id: ParameterId(2),
                ty: bound,
                source: ParameterSource::Caller,
            });
        }
        plan.queries.insert(
            query,
            QueryDef {
                parameters,
                nodes: vec![
                    scan.clone(),
                    QueryNode {
                        row_type: INT,
                        operator,
                    },
                    QueryNode {
                        row_type: INT,
                        operator: Operator::Window {
                            from: edge(1, INT),
                            spec: Window {
                                order: vec![
                                    OrderKey {
                                        column: OrderColumn::InputOrder,
                                        direction: Direction::Ascending,
                                    },
                                    OrderKey {
                                        column: OrderColumn::RowIdentity,
                                        direction: Direction::Ascending,
                                    },
                                ],
                                anchor: WindowAnchor::Slice,
                                direction: Direction::Ascending,
                                offset: Some(value_arg(1)),
                                count: end,
                            },
                        },
                    },
                ],
                output: edge(2, INT),
                viewer_dependent: false,
                inputs: [ViewInput::Relation { relation }].into(),
                identity: if indexed_query {
                    ElementIdentity::Untraced
                } else {
                    ElementIdentity::Input { from: NodeId(0) }
                },
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: vec![],
            },
        );
        readers.push(query_reader(&mut plan, query));
    }

    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[45; 32]);
    let mut world = world(&labels);
    let mut source_ids = BTreeMap::new();
    for (order, (part, content_id, title)) in [
        (1, 11, "café"),
        (2, 21, "café"),
        (1, 12, "café café"),
        (2, -22, "café"),
        (3, 31, "café"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = insert_ordered(
            &mut world,
            relation,
            &identity,
            &labels,
            order as u64,
            [
                (route, Value::Int(part)),
                (document, Value::Text(title.into())),
                (content, Value::Int(content_id)),
            ],
        );
        source_ids.insert(content_id, id.id);
    }
    let bindings = BTreeMap::new();
    let writers = BTreeMap::new();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    let public = labels.public();
    let target = Datum::new(Value::Text("caf".into()), public.clone());
    let text_key = Datum::new(
        Value::Array(vec![Datum::new(
            Value::Text("🍽 café".into()),
            public.clone(),
        )]),
        public.clone(),
    );
    let text_args = [
        Datum::new(Value::Array(vec![text_key]), public.clone()),
        target.clone(),
    ];
    let actual = evaluator
        .function(text_ranker, text_args.to_vec(), &mut labels, 1_000_000)
        .unwrap()
        .result
        .unwrap();
    let expected = oracle_run(&evaluator, text_ranker, &text_args, &mut labels)
        .result
        .unwrap();
    assert_eq!(oracle_value(&actual), expected);
    let Value::Array(ranks) = &*actual.value else {
        panic!("expected text ranks");
    };
    let Value::Record(rank) = &*ranks[0].value else {
        panic!("expected a text rank");
    };
    let Value::Array(spans) = &*rank[&2].value else {
        panic!("expected match spans");
    };
    let Value::Record(span) = &*spans[0].value else {
        panic!("expected a match span");
    };
    assert_eq!(*span[&1].value, Value::Number(Number::new(3.0)));
    assert_eq!(*span[&2].value, Value::Number(Number::new(7.0)));
    for (start, end, expected) in [
        (0.0, None, vec![12, 21, 11]),
        (-2.8, Some(f64::INFINITY), vec![21, 11]),
        (f64::NAN, Some(-1.0), vec![12, 21]),
        (2.0, Some(1.0), vec![]),
    ] {
        let end = end.map_or(Value::Undefined, |end| {
            Value::Some(Datum::new(Value::Number(Number::new(end)), public.clone()))
        });
        let args = [
            target.clone(),
            Datum::new(Value::Number(Number::new(start)), public.clone()),
            Datum::new(end, public.clone()),
        ];
        let output = assert_query_matches(&evaluator, indexed, readers[0], &args, &mut labels);
        let expected = expected
            .into_iter()
            .map(|id| (source_ids[&id], Value::Int(id)))
            .collect::<Vec<_>>();
        assert_eq!(
            output
                .into_iter()
                .map(|row| (row.id, (*row.record.value).clone()))
                .collect::<Vec<_>>(),
            expected
        );
    }
    let output = assert_query_matches(
        &evaluator,
        recomputed,
        readers[1],
        &[target, Datum::new(Value::Number(Number::new(0.0)), public)],
        &mut labels,
    );
    assert_eq!(
        output
            .into_iter()
            .map(|row| (row.id, (*row.record.value).clone()))
            .collect::<Vec<_>>(),
        [
            (source_ids[&11], Value::Int(11)),
            (source_ids[&21], Value::Int(21)),
        ]
    );
}

#[test]
fn context_number_and_integrity_refusal_match_labeled_oracle_results() {
    let mut plan = fixture();
    let time = plan_type(&mut plan, TypeDef::Time);
    let number = plan_type(&mut plan, TypeDef::Number);
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let mut body = PureBody::new(vec![time, boolean]);
    let value = body.add(
        time,
        Operation::RequireIntegrity {
            value: ValueId(0),
            meets: ValueId(1),
        },
    );
    let value = body.add(number, Operation::ContextNumber { value });
    let function = body.finish(&mut plan, number, value);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[46; 32]);
    let world = world(&labels);
    let bindings = BTreeMap::new();
    let writers = BTreeMap::new();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        })
        .unwrap();
    for meets in [false, true] {
        let ticks = (1_i64 << 53) + 1;
        let args = [
            Datum::new(Value::Time(ticks), labels.public()),
            Datum::new(Value::Bool(meets), private.clone()),
        ];
        let actual = evaluator
            .function(function, args.to_vec(), &mut labels, 1_000_000)
            .unwrap();
        let expected = oracle_run(&evaluator, function, &args, &mut labels);
        if meets {
            let actual = actual.result.unwrap();
            assert_eq!(oracle_value(&actual), expected.result.unwrap());
            assert_eq!(*actual.value, Value::Number(Number::new(ticks as f64)));
            assert_eq!(actual.label, private);
        } else {
            let actual = actual.result.unwrap_err();
            let expected = expected.result.unwrap_err();
            assert_eq!(
                actual.fault,
                commonfabric_core_exec::runtime::RunFault::ReadRefused
            );
            assert_eq!(expected.fault, oracle::RunFault::ReadRefused);
            assert_eq!(actual.label, expected.label);
            assert_eq!(actual.label, private);
        }
    }
}

#[test]
fn vector_search_ranks_match_the_oracle_for_optional_keys_and_ties() {
    let mut plan = fixture();
    let number = plan_type(&mut plan, TypeDef::Number);
    let vector = plan_type(
        &mut plan,
        TypeDef::Vector {
            source: VectorSource::Numbers,
        },
    );
    let key = plan_type(&mut plan, TypeDef::Optional { value: vector });
    let keys = plan_type(&mut plan, TypeDef::Array { element: key });
    let rank = record_type(&mut plan, &[INT, number]);
    let ranks = plan_type(&mut plan, TypeDef::Array { element: rank });
    let functions = [Metric::Euclidean, Metric::Cosine].map(|metric| {
        let mut body = PureBody::new(vec![keys, key]);
        let value = body.add(
            ranks,
            Operation::SearchRanks {
                keys: ValueId(0),
                target: ValueId(1),
                spec: SearchSpec::Vector { metric },
            },
        );
        body.finish(&mut plan, ranks, value)
    });
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[47; 32]);
    let world = world(&labels);
    let bindings = BTreeMap::new();
    let writers = BTreeMap::new();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    let public = labels.public();
    let vector = |components: [f32; 2]| {
        Datum::new(
            Value::Some(Datum::new(
                Value::Vector {
                    origin: VectorOrigin::Numbers,
                    components: components
                        .map(|value| Component::new(value).unwrap())
                        .to_vec(),
                },
                public.clone(),
            )),
            public.clone(),
        )
    };
    let absent = Datum::new(Value::Undefined, public.clone());
    let documents = Datum::new(
        Value::Array(vec![
            vector([1.0, 1.0]),
            absent.clone(),
            vector([1.0, -1.0]),
            vector([1.0, 0.0]),
        ]),
        public.clone(),
    );
    for function in functions {
        for target in [vector([1.0, 0.0]), absent.clone()] {
            let expected_positions = if *target.value == Value::Undefined {
                vec![]
            } else {
                vec![3, 0, 2]
            };
            let args = [documents.clone(), target];
            let actual = evaluator
                .function(function, args.to_vec(), &mut labels, 1_000_000)
                .unwrap()
                .result
                .unwrap();
            let expected = oracle_run(&evaluator, function, &args, &mut labels)
                .result
                .unwrap();
            assert_eq!(oracle_value(&actual), expected);
            let Value::Array(ranks) = &*actual.value else {
                panic!("expected an array of ranks");
            };
            let positions = ranks
                .iter()
                .map(|rank| {
                    let Value::Record(fields) = &*rank.value else {
                        panic!("expected a rank");
                    };
                    let Value::Int(position) = *fields[&0].value else {
                        panic!("expected a source position");
                    };
                    position
                })
                .collect::<Vec<_>>();
            assert_eq!(positions, expected_positions);
        }
    }
}

#[test]
fn confirmed_window_repositions_a_live_scan_without_replacing_rows() {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let mut first = baseline(&plan);
    let mut second = confirmed(2, 1);
    second
        .row
        .fields
        .insert(KEY.0, commonfabric_core_store::schema::Value::Int(12));
    first.rows.push(second);
    first.subscription.window = ViewWindow {
        after: Some(commonfabric_core_ir::identity::Id::from_bytes([1; 32])),
        count: Some(1),
    };
    let mut core = BrowserCore::default();
    core.first(first).unwrap();
    hole(&core.tick(1000.).unwrap(), 12);
    core.frame(Frame {
        sequence: 2,
        plans: vec![],
        settlements: vec![],
        deltas: vec![ConfirmedDelta {
            session: vec![],
            subscription: 1,
            request_id: Some(2),
            policy: None,
            window: Some(ViewWindow {
                after: None,
                count: Some(1),
            }),
            edits: vec![],
            space_position: 1,
            user_position: None,
        }],
    })
    .unwrap();
    hole(&core.tick(1100.).unwrap(), 7);
}

#[path = "execution/static_derivations.rs"]
mod static_derivations;

#[path = "execution/application_support.rs"]
mod application_support;

#[path = "execution/slots.rs"]
mod slots;

#[test]
fn registered_text_controls_require_the_bound_session_field_and_all_destinations() {
    let mut labels = LabelDictionary::new();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            integrity: vec![],
        })
        .unwrap();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[6; 32]);
    for (tag, bound, shared, shown) in [
        ("cf-input", true, false, true),
        ("cf-textarea", true, false, true),
        ("cf-select", true, false, false),
        ("cf-input", false, false, false),
        ("cf-textarea", true, true, false),
    ] {
        let (plan, relation, input) = text_control(Scope::PerSession, tag, shared);
        let verified = verify_plan(&plan).unwrap();
        let mut data = world(&labels);
        let key = insert_ordered(
            &mut data,
            relation,
            &identity,
            &labels,
            0,
            [(KEY, Value::Text("draft".into()))],
        );
        data.partitions.insert(key.clone(), vec![0]);
        data.field_labels.insert((relation, KEY), private.clone());
        data.rows
            .get_mut(&key)
            .unwrap()
            .fields
            .get_mut(&KEY)
            .unwrap()
            .label = private.clone();
        if bound {
            data.inputs.insert(input, (key, KEY));
        }
        let delivery = SubscriptionManager::default()
            .subscribe(
                0,
                request(&verified, viewer.clone()),
                &Evaluator::new(
                    &verified,
                    &data,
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
        let [Delta::Insert { record, .. }] = delivery.deltas.as_slice() else {
            panic!("missing row")
        };
        let Value::Record(fields) = &*record.value else {
            unreachable!()
        };
        assert_eq!(fields.contains_key(&KEY.0), shown, "{tag} {bound} {shared}");
        assert_eq!(
            delivery
                .render
                .changes
                .iter()
                .any(|c| matches!(c, Change::SetHole { .. })),
            shown
        );
    }
}

fn text_control(scope: Scope, tag: &str, shared: bool) -> (ExecutablePlan, RelationId, InputId) {
    let mut plan = fixture();
    let text = TypeId(9);
    let draft = TypeId(10);
    let writable = TypeId(11);
    let relation = RelationId(1);
    let input = InputId(1);
    plan.types.extend([
        TypeDef::String,
        TypeDef::Row {
            fields: [(KEY, field(text))].into(),
        },
        TypeDef::Reference {
            kind: RefKind::Writable {
                row_type: draft,
                field: KEY,
            },
        },
    ]);
    let mut state = plan.relations[&REL].clone();
    state.scope = scope;
    state.row_type = draft;
    state.fields.get_mut(&KEY).unwrap().ty = field(text);
    plan.relations.insert(relation, state);
    plan.inputs.insert(
        input,
        InputDef {
            wish: None,
            scope: None,
            ty: writable,
            kind: InputKind::Reference {
                reads: [KEY].into(),
                writes: [KEY].into(),
            },
            default: None,
            requires_integrity: None,
        },
    );
    scan_template(&mut plan, relation, draft);
    let template = plan.templates.get_mut(&TemplateId(0)).unwrap();
    template.holes.insert(
        HoleId(0),
        Hole {
            field: KEY,
            ty: text,
            sink: SinkClass::ComponentProperty {
                property: "value".into(),
            },
        },
    );
    let component = |name: &str| TemplateNode::Component {
        component: name.into(),
        properties: [("value".into(), Attribute::Hole { hole: HoleId(0) })].into(),
        events: [(
            "cf-input".into(),
            EventBinding {
                target: EventBindingTarget::FieldRef {
                    reference: Binding::Input { input },
                },
                argument_row_type: draft,
                arguments: [(
                    KEY,
                    EventArgument::Payload {
                        name: "value".into(),
                    },
                )]
                .into(),
                lookups: vec![],
                session_reads: Default::default(),
                prediction: Prediction::ConfirmedOnly,
            },
        )]
        .into(),
        children: vec![],
    };
    let mut children = vec![component(tag)];
    if shared {
        children.push(component("cf-select"));
    }
    plan.handlers.get_mut(&HANDLER).unwrap().bound = false;
    template.root = TemplateNode::Fragment { children };
    (plan, relation, input)
}

#[path = "execution/editors.rs"]
mod editors;

#[cfg(not(target_arch = "wasm32"))]
fn compile_pattern(source: &str) -> Box<commonfabric_core_compiler::CompiledPlan> {
    try_compile_pattern(source).unwrap_or_else(|refused| panic!("{refused}"))
}

/// Compiles a pattern, or says why the compiler refuses it.
#[cfg(not(target_arch = "wasm32"))]
fn try_compile_pattern(
    source: &str,
) -> Result<Box<commonfabric_core_compiler::CompiledPlan>, String> {
    compile_version(source, None)
}

/// Compiles a new pattern or updates the pattern with this lock.
#[cfg(not(target_arch = "wasm32"))]
fn compile_version(
    source: &str,
    lock: Option<commonfabric_core_compiler::PlanLock>,
) -> Result<Box<commonfabric_core_compiler::CompiledPlan>, String> {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    let mut modules = BTreeMap::from([("main.tsx".into(), source.into())]);
    if source.contains("./guest.js") {
        modules.insert("guest.js".into(), "// Guest SDK".into());
        modules.insert("index.html".into(), "<main></main>".into());
    }
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules,
        lock_mode: match lock {
            Some(_) => LockMode::Update,
            None => LockMode::Init,
        },
        lock,
        edits: Default::default(),
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        return Err(format!("{response:?}"));
    };
    Ok(compiled)
}

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/derived_requests.rs"]
mod derived_requests;

#[cfg(not(target_arch = "wasm32"))]
#[path = "support/wrapped_fields.rs"]
mod wrapped_fields;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/handler_admission.rs"]
mod handler_admission;

#[path = "execution/handler_inputs.rs"]
mod handler_inputs;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/failed_statements.rs"]
mod failed_statements;
#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/private_totals.rs"]
mod private_totals;
#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/public_first.rs"]
mod public_first;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/session_draft.rs"]
mod session_draft;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/updated_pattern.rs"]
mod updated_pattern;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/waiting_press.rs"]
mod waiting_press;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/arrays.rs"]
mod arrays;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/json.rs"]
mod json;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/texts.rs"]
mod texts;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/bytes.rs"]
mod bytes;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/new_rows.rs"]
mod new_rows;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/loops.rs"]
mod loops;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/filters.rs"]
mod filters;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/generic_helpers.rs"]
mod generic_helpers;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/statements.rs"]
mod statements;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/lookup.rs"]
mod lookup;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/null.rs"]
mod null;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/foreign_files.rs"]
mod foreign_files;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/lookups.rs"]
mod lookups;

#[path = "execution/new_baseline.rs"]
mod new_baseline;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/provenance.rs"]
mod provenance;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/provider_calls.rs"]
mod provider_calls;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/unions.rs"]
mod unions;

#[path = "execution/authorship.rs"]
mod authorship;

#[path = "execution/elements.rs"]
mod elements;

#[test]
fn dynamic_style_checks_the_whole_declaration_list() {
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let world = world(&labels);
    let mut allowed = |css: &str| {
        let value = Datum::new(Value::Text(css.into()), labels.public());
        commonfabric_core_exec::cfc::sink_allowed(
            &SinkClass::Style,
            true,
            &value,
            &world,
            viewer.clearance(),
            &mut labels,
        )
        .unwrap()
    };
    for css in [
        "cursor: pointer; border: 1px solid var(--accent)",
        "--accent: #bce; box-shadow: 0 2px 14px rgba(38,36,31,0.10); color:var(--accent)",
        "font-family:'Iowan Old Style', Helvetica Neue, sans-serif; text-overflow:ellipsis; white-space:nowrap; flex-wrap:wrap",
        "transition: opacity .2s ease-in, width 150ms linear",
        "width: calc(100% - var(--space) * 2 / 3 + 1px); height:calc((100dvh - 4px) / 2)",
        "grid-template-columns:repeat(2, minmax(0, 1fr)); grid-column:1 / -1",
    ] {
        assert!(allowed(css), "{css}");
    }
    for css in [
        "color:red;cursor:url(https://evil),auto",
        "width:expression(1)",
        "@import 'x'",
        "behavior:url(x)",
        "-moz-binding:x",
        "color:e/**/xpression(x)",
        r"color:u\72l(x)",
        "--x:url(x);color:var(--x)",
        "color: var(x)",
        "border:var(--x,url(x))",
        "width:calc(100% - url(x))",
        "width:calc(1px + )",
        "font-family:'open",
        "transition: all 1s",
        "position:fixed",
        "z-index:1001",
        "opacity:1.1",
    ] {
        assert!(!allowed(css), "{css}");
    }
}

#[test]
fn t_data_24_home_depends_only_on_the_reader() {
    use commonfabric_core_exec::wish::{Unavailable, home_space};
    let mut p = fixture();
    let id = InputId(17);
    p.inputs.insert(
        id,
        InputDef {
            ty: INT,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
            scope: None,
            wish: Some(WishSpec {
                source: WishSource::Home,
                name: "count".into(),
            }),
        },
    );
    let verified = verify_plan(&p).unwrap();
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[7; 32]);
    let a = session(&labels, "Alice", 1);
    let b = session(&labels, "Bob", 2);
    assert_ne!(home_space("Alice"), home_space("Bob"));
    let mut data = world(&labels);
    let empty = BTreeMap::new();
    let authority = BTreeMap::new();
    let read = |world: &World, s: &Session, labels: &mut LabelDictionary| {
        Evaluator::new(&verified, world, s, &identity, &empty, &authority).wish(id, labels)
    };
    assert!(matches!(
        read(&data, &a, &mut labels),
        Err(Unavailable::Space)
    ));
    data.wishes.no_root(home_space("Alice"));
    assert!(matches!(
        read(&data, &a, &mut labels),
        Err(Unavailable::Root)
    ));
    assert!(matches!(
        read(&data, &b, &mut labels),
        Err(Unavailable::Space)
    ));
}

#[path = "execution/wishes.rs"]
mod wishes;

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn t_call_8_missing_removed_and_unreadable_references_have_one_reason() {
    use commonfabric_core_store::schema::outcome::{Disposition, Reason};
    let plan = fixture();
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[7; 32]);
    let mut world = world(&labels);
    let row = key(&identity, 1);
    let reference = Datum::new(
        Value::Reference(commonfabric_core_exec::Reference::Row(row.clone())),
        labels.public(),
    );
    let event = Datum::new(
        Value::Record([(0, reference.clone())].into()),
        labels.public(),
    );
    let check = |world: &World, labels: &mut LabelDictionary, visible: bool| {
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let evaluator = Evaluator::new(&verified, world, &viewer, &identity, &bindings, &authority);
        assert_eq!(evaluator.may_name(&reference, labels), visible);
        if !visible {
            let refusal = evaluator
                .invoke(
                    HANDLER,
                    vec![event.clone()],
                    1,
                    labels,
                    65536,
                    viewer.clearance(),
                )
                .err()
                .unwrap();
            assert_eq!(
                refusal,
                Disposition::Refused {
                    reason: Reason::not_found()
                }
            );
        }
    };
    check(&world, &mut labels, false);
    world.rows.insert(
        row.clone(),
        Row {
            existence: labels.public(),
            fields: Default::default(),
        },
    );
    check(&world, &mut labels, true);
    world.rows.get_mut(&row).unwrap().existence = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("other".into())]],
            ..Default::default()
        })
        .unwrap();
    check(&world, &mut labels, false);
    world.rows.remove(&row);
    check(&world, &mut labels, false);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn t_call_17_hides_only_the_confidential_return_and_classifies_exhaustion() {
    use commonfabric_core_store::schema::{
        Value as Stored,
        outcome::{Disposition, Limit, Reason, Shown},
    };
    let mut plan = fixture();
    let mut function = plan.functions[0].clone();
    function.kind = FunctionKind::Handler;
    let handler = plan.handlers.get_mut(&HANDLER).unwrap();
    handler.result = INT;
    handler.effects = function.effects.clone();
    let verb = plan.interface.verbs.get_mut(&VerbId(0)).unwrap();
    verb.result = INT;
    verb.effects = function.effects.clone();
    plan.functions[1] = function;
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let author = session(&labels, "author", 0);
    let hidden = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("author".into())]],
            ..Default::default()
        })
        .unwrap();
    let identity = SpaceIdentity::new(&[7; 32]);
    let world = world(&labels);
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let evaluator = Evaluator::new(&verified, &world, &author, &identity, &bindings, &authority);
    let event = Datum::new(
        Value::Record([(KEY.0, Datum::new(Value::Int(17), hidden))].into()),
        labels.public(),
    );
    for (recipient, shown) in [
        (&author, Shown::Value(Stored::Int(17))),
        (&viewer, Shown::Withheld),
    ] {
        let (_, decision) = evaluator
            .invoke(
                HANDLER,
                vec![event.clone()],
                1,
                &mut labels,
                256,
                recipient.clearance(),
            )
            .unwrap();
        let Disposition::Committed { result, .. } = decision else {
            panic!("Expected a public disposition")
        };
        assert_eq!(result, shown);
    }
    // The event itself carries the private value. A viewer who cannot
    // read it must not learn even the class of a refusal.
    let (hidden, observation) = evaluator.invoke_labeled(
        HANDLER,
        vec![event.clone()],
        1,
        &mut labels,
        0,
        viewer.clearance(),
    );
    assert!(matches!(hidden, Err(Disposition::Undisclosed)));
    assert!(observation.is_none());
    let (exhausted, observation) =
        evaluator.invoke_labeled(HANDLER, vec![event], 1, &mut labels, 0, author.clearance());
    assert_eq!(
        observation.unwrap().label.confidentiality,
        vec![vec![Atom::User("author".into())]]
    );
    let exhausted = exhausted.err().unwrap();
    assert_eq!(
        exhausted,
        Disposition::Refused {
            reason: Reason::limited(Limit::Fuel, 0)
        }
    );
}

#[test]
fn t_label_4_participant_changes_and_expiry_gate_row_and_field_delivery() {
    use commonfabric_core_exec::cfc::resolve_readers;
    let plan = fixture();
    let verified = verify_plan(&plan).unwrap();
    let input = InputId(1);
    let policy = Confidentiality {
        clauses: [PolicyClause {
            alternatives: [PolicyAtom {
                kind: atom_kind::USER,
                parameters: vec![AtomParameter::Input { input }],
                guards: Default::default(),
                evidence: Default::default(),
            }]
            .into(),
        }]
        .into(),
    };
    let mut first = baseline(&plan);
    for (participants, visible) in [
        (vec!["ada", "bea"], [true, true, false]),
        (vec!["ada", "bea", "cam"], [true, true, true]),
        (vec!["ada", "cam"], [true, false, true]),
    ] {
        let bindings = [(input, participants.into_iter().map(String::from).collect())].into();
        let mut confidentiality = resolve_readers(&policy, "installer", &bindings).unwrap();
        confidentiality.push(vec![Atom::Expires(20)]);
        let table = [(
            1,
            Label {
                confidentiality,
                ..Default::default()
            },
        )];
        for field in [false, true] {
            let row = &mut first.rows[0].row;
            row.labels.existence = u32::from(!field);
            row.field_labels.insert(KEY.0, u32::from(field));
            for (member, allowed) in ["ada", "bea", "cam"].into_iter().zip(visible) {
                first.session.principal = member.into();
                for time in [19, 20, 21] {
                    first.policy.time = time;
                    let release = release::Release {
                        plan: &verified,
                        policy: &first.policy,
                        session: &first.session,
                    };
                    assert_eq!(
                        release.first(&first, &[], &table, false).is_ok(),
                        allowed && time <= 20,
                        "{member}, field={field}, time={time}, {bindings:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn instance_readers_resolve_as_alternatives_and_a_missing_role_refuses() {
    use commonfabric_core_exec::cfc::resolve_readers;
    let role = |input| PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![AtomParameter::Input {
            input: InputId(input),
        }],
        guards: Default::default(),
        evidence: Default::default(),
    };
    let policy = Confidentiality {
        clauses: [PolicyClause {
            alternatives: [role(1), role(2)].into(),
        }]
        .into(),
    };
    let mut roles = PlanTable::from([
        (InputId(1), vec!["sender".into()]),
        (InputId(2), vec!["recipient".into(), "delegate".into()]),
    ]);
    let clauses = resolve_readers(&policy, "viewer", &roles).unwrap();
    assert_eq!(clauses.len(), 1);
    assert_eq!(clauses[0].len(), 3);
    for name in ["sender", "recipient", "delegate"] {
        assert!(clauses[0].contains(&Atom::User(name.into())))
    }
    // A role without people adds nobody.
    roles.insert(InputId(2), vec![]);
    let clauses = resolve_readers(&policy, "viewer", &roles).unwrap();
    assert_eq!(clauses, [[Atom::User("sender".into())]]);
    roles.remove(&InputId(2));
    assert!(resolve_readers(&policy, "viewer", &roles).is_err());
}

#[test]
fn a_public_handle_preserves_evidence_only_on_the_certified_member() {
    use commonfabric_core_exec::runtime::Reference;
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_kernel::{IntegrityAtom, IntegrityPattern};
    let mut plan = fixture();
    let interface = InterfaceId(517);
    let export = ExportFieldId(3);
    let receiver = plan_type(
        &mut plan,
        TypeDef::Reference {
            kind: RefKind::Instance { interface },
        },
    );
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let requirement = PolicyId(119);
    plan.policies.insert(
        requirement,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: Default::default(),
            },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        },
    );
    let output = ContractField {
        name: ExportName {
            current: "score".into(),
            former: Default::default(),
        },
        ty: field(INT),
    };
    plan.interface.requires.insert(
        interface,
        MinimumInterface {
            inputs: Default::default(),
            outputs: [(export, output)].into(),
            verbs: Default::default(),
            queries: Default::default(),
            allow_skip: false,
        },
    );
    let mut body = PureBody::new(vec![receiver]);
    let value = body.add(
        INT,
        Operation::Library {
            op: LibraryOpId::member(LibraryOpId::MEMBER_VALUE, receiver, export).unwrap(),
            arguments: vec![ValueId(0)],
            regex: None,
        },
    );
    let meets = body.add(boolean, Operation::LabelMeets { value, requirement });
    let function = body.finish(&mut plan, boolean, meets);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[64; 32]);
    let mut world = world(&labels);
    let handle = Id::from_bytes([3; 32]);
    let receipt = IntegrityAtom::PolicyCertified {
        policy_id: "ModeratorAuthored".into(),
        enforcer: None,
    };
    let certified = labels
        .intern(Label {
            integrity: vec![receipt],
            confidentiality: vec![vec![Atom::User("reader".into())]],
        })
        .unwrap();
    let required = [IntegrityPattern::PolicyCertified {
        policy_id: Some("ModeratorAuthored".into()),
        enforcer: None,
    }];
    world.integrity.insert(
        requirement,
        Clearance::new(
            &make_principal(0, &[]),
            &required,
            MemoPosition::default(),
            None,
        ),
    );
    let bindings = BTreeMap::new();
    let writers = BTreeMap::new();
    for (label, expected) in [(certified, true), (labels.public(), false)] {
        world.member_values.insert(
            (handle, interface, Some(export)),
            Datum::new(Value::Int(42), label),
        );
        let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
        let arg = Datum::new(Value::Reference(Reference::Handle(handle)), labels.public());
        let result = evaluator
            .function(function, vec![arg], &mut labels, 1_000_000)
            .unwrap()
            .result
            .unwrap();
        assert_eq!(*result.value, Value::Bool(expected));
    }
}

/// Wait for the server when the fixture adds a scan or a write requirement.
fn confirm_click(plan: &mut ExecutablePlan) {
    let TemplateNode::Element { events, .. } =
        &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    events.get_mut(&"click".into()).unwrap().prediction = Prediction::ConfirmedOnly;
}

fn scan_plan(count: bool) -> ExecutablePlan {
    let mut plan = fixture();
    confirm_click(&mut plan);
    let refs = plan_type(&mut plan, TypeDef::Array { element: REF });
    let result = if count { INT } else { refs };
    let mut body = PureBody::new(vec![ROW]);
    let array = body.add(refs, Operation::RowScan { relation: REL });
    let output = if count {
        body.add(INT, Operation::ArrayLen { array })
    } else {
        array
    };
    let signature = plan_type(
        &mut plan,
        TypeDef::Signature {
            parameters: vec![ROW],
            result,
        },
    );
    let f = &mut plan.functions[1];
    f.signature = signature;
    f.body.instructions = body.instructions;
    f.body.exit = Exit::Return {
        value: Some(output),
    };
    f.effects = EffectSummary::default();
    f.effects.reads.relations.insert(REL);
    let handler = plan.handlers.get_mut(&HANDLER).unwrap();
    handler.effects = f.effects.clone();
    handler.result = result;
    let verb = plan.interface.verbs.get_mut(&VerbId(0)).unwrap();
    verb.effects = f.effects.clone();
    verb.result = result;
    plan
}

#[test]
fn large_scan_ignores_foreign_rows_in_the_fuel_budget() {
    let mut plan = scan_plan(true);
    plan.relations.get_mut(&REL).unwrap().scope = Scope::PerUser;
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 1);
    let identity = SpaceIdentity::new(&[1; 32]);
    let mut w = world(&labels);
    let event = Datum::new(
        Value::Record([(KEY.0, Datum::new(Value::Int(7), labels.public()))].into()),
        labels.public(),
    );
    let run = |w: &World, labels: &mut LabelDictionary, budget| {
        Evaluator::new(
            &verified,
            w,
            &viewer,
            &identity,
            &Default::default(),
            &Default::default(),
        )
        .run_handler(HANDLER, vec![event.clone()], 0, labels, budget)
        .unwrap()
    };
    for i in 0..4097 {
        let k = insert_ordered(&mut w, REL, &identity, &labels, i, [(KEY, Value::Int(1))]);
        w.partitions.insert(k, vec![1]);
    }
    let before = run(&w, &mut labels, 1_000_000);
    let foreign = RowKey {
        relation: REL,
        id: commonfabric_core_ir::identity::Id::from_bytes([0; 32]),
    };
    let row = w.rows.values().next().unwrap().clone();
    w.rows.insert(foreign.clone(), row);
    w.partitions.insert(foreign, vec![2]);
    let after = run(&w, &mut labels, before.fuel_used);
    assert_eq!(before.fuel_used, after.fuel_used);
    assert_eq!(before.fuel_label, after.fuel_label);
    assert_eq!(before.result, after.result);
}

#[test]
fn large_scan_bounds_values_and_observes_the_last_membership_label() {
    use commonfabric_core_exec::runtime::RunFault;
    let count_plan = scan_plan(true);
    let escape_plan = scan_plan(false);
    let count = &verify_plan(&count_plan).unwrap();
    let escape = &verify_plan(&escape_plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[5; 32]);
    let mut w = world(&labels);
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let arg = Datum::new(
        Value::Record([(KEY.0, Datum::new(Value::Int(7), labels.public()))].into()),
        labels.public(),
    );
    let run = |w: &World, labels: &mut LabelDictionary, verified, fuel| {
        Evaluator::new(verified, w, &viewer, &identity, &bindings, &authority)
            .trace_handler(HANDLER, vec![arg.clone()], 0, labels, fuel)
            .unwrap()
            .result
    };
    for i in 0..4096 {
        insert_ordered(&mut w, REL, &identity, &labels, i, [(KEY, Value::Int(1))]);
    }
    let evaluator = Evaluator::new(count, &w, &viewer, &identity, &bindings, &authority);
    let reference = oracle_run(
        &evaluator,
        FunctionId(1),
        std::slice::from_ref(&arg),
        &mut labels,
    );
    let actual = evaluator
        .trace_handler(HANDLER, vec![arg.clone()], 0, &mut labels, 1_000_000)
        .unwrap();
    assert_eq!(actual.fuel_used, reference.fuel_used);
    assert_eq!(actual.fuel_label, reference.fuel_label);
    let returned = run(&w, &mut labels, escape, 1_000_000).unwrap();
    assert!(matches!(&*returned.value, Value::Array(items) if items.len() == 4096));
    let last = insert_ordered(
        &mut w,
        REL,
        &identity,
        &labels,
        4096,
        [(KEY, Value::Int(2))],
    );
    assert_eq!(
        *run(&w, &mut labels, count, 1_000_000).unwrap().value,
        Value::Int(4097)
    );
    assert_eq!(
        run(&w, &mut labels, escape, 1_000_000).unwrap_err().fault,
        RunFault::ResourceLimit
    );
    assert_eq!(
        run(&w, &mut labels, count, 4096).unwrap_err().fault,
        RunFault::FuelExhausted
    );
    w.rows.get_mut(&last).unwrap().existence = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("someone else".into())]],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        run(&w, &mut labels, count, 1_000_000).unwrap_err().fault,
        RunFault::ReadRefused
    );
}

#[test]
fn exchange_read_and_sink_require_the_same_authenticated_space_and_principal() {
    use commonfabric_core_kernel::{ExchangeRule, ModulePolicy, PolicyRef};
    let reference = PolicyRef {
        module: [4; 32],
        digest: [5; 32],
        symbol: "rules".into(),
        space: [6; 32],
    };
    let mut labels = LabelDictionary::new();
    let label = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::ModulePolicy(Box::new(reference.clone()))]],
            ..Default::default()
        })
        .unwrap();
    let datum = Datum::new(Value::Text("private".into()), label.clone());
    let clearance = |space, principal: &str| {
        Clearance::new(
            &make_principal(
                0,
                &[
                    Atom::User("alice".into()),
                    Atom::SpaceReader {
                        space,
                        principal: principal.into(),
                    },
                ],
            ),
            &[],
            MemoPosition::default(),
            None,
        )
    };
    let alice = clearance(reference.space, "alice");
    assert_eq!(labels.can_access_id(&alice, &label), Ok(false));
    labels.install_exchange(vec![ModulePolicy {
        reference,
        rules: vec![ExchangeRule::Reader],
    }]);
    for (viewer, expected) in [
        (&alice, true),
        (&clearance([7; 32], "alice"), false),
        (&clearance([6; 32], "bob"), false),
    ] {
        assert_eq!(
            commonfabric_core_exec::cfc::readable(&datum, viewer, &mut labels),
            Ok(expected)
        );
        assert_eq!(
            commonfabric_core_exec::cfc::sink_allowed(
                &SinkClass::Text,
                false,
                &datum,
                &World::default(),
                viewer,
                &mut labels
            ),
            Ok(expected)
        );
    }
    assert_eq!(labels.can_write_ids(&label, &labels.public()), Ok(false));
    labels.install_exchange(vec![]);
    assert_eq!(labels.can_access_id(&alice, &label), Ok(false));
}

#[test]
fn an_export_needs_an_independent_endorsement_for_this_exact_plan_and_slot() {
    use commonfabric_core_kernel as kernel;
    use commonfabric_core_verify::InstalledPlan;
    let mut plan = fixture();
    let signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: vec![INT],
        result: INT,
    });
    let id = FunctionId(plan.functions.len() as u32);
    plan.functions.push(Function {
        signature,
        kind: FunctionKind::Pure,
        locals: vec![],
        calls: Default::default(),
        effects: Default::default(),
        result_label: LabelExpr::Dynamic,
        body: Block {
            parameters: vec![INT],
            result: None,
            instructions: vec![],
            exit: Exit::Return {
                value: Some(ValueId(0)),
            },
        },
    });
    // The caller decides by a private value whether the operation runs.
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let mut body = PureBody::new(vec![boolean, INT]);
    let arm = |instructions, value| {
        Box::new(Arm {
            arguments: vec![ValueId(1)],
            body: Block {
                parameters: vec![INT],
                result: Some(INT),
                instructions,
                exit: Exit::Yield { value: Some(value) },
            },
        })
    };
    let call = Operation::Call {
        function: id,
        arguments: vec![ValueId(0)],
    };
    let value = body.add(
        INT,
        Operation::If {
            condition: ValueId(0),
            yes: arm(vec![instruction(Some(INT), call)], ValueId(1)),
            no: arm(vec![], ValueId(0)),
        },
    );
    let caller = body.finish(&mut plan, INT, value);
    plan.functions[caller.0 as usize].calls.insert(id);
    let module = [6; 32];
    let symbol = Text::from("tally");
    let policy = ModulePolicy {
        module,
        symbol: "rules".into(),
        rules: vec![ExchangeRule {
            name: "release".into(),
            guard: ExchangeGuard::Transformation {
                chain: vec![WitnessStep::Export {
                    symbol: symbol.clone(),
                }],
                to_seal: false,
            },
        }],
    };
    let digest = policy.digest().unwrap();
    plan.interface.module_policies.insert(digest, policy);
    let binding = transformation_binding(&plan, id, &module, &symbol).unwrap();
    plan.interface.transformations.insert(
        id,
        Transformation {
            module,
            symbol,
            binding,
        },
    );
    let hash = executable_hash(&plan).unwrap();
    let mut installed = InstalledPlan::from_executable(plan, hash).unwrap();
    let reference = kernel::PolicyRef {
        module,
        symbol: "rules".into(),
        digest,
        space: [7; 32],
    };
    let mut labels = LabelDictionary::new();
    let policy = Atom::ModulePolicy(Box::new(reference.clone()));
    let [private, shared] =
        [vec![policy.clone()], vec![Atom::User("ana".into()), policy]].map(|clause| {
            labels
                .intern(Label {
                    confidentiality: vec![clause],
                    ..Default::default()
                })
                .unwrap()
        });
    labels.install_exchange(vec![kernel::ModulePolicy {
        reference,
        rules: vec![
            kernel::ExchangeRule::Reader,
            kernel::ExchangeRule::Transform {
                required: vec![kernel::Operation::Verified {
                    code_hash: module,
                    operation: "tally".into(),
                }],
                to_seal: false,
            },
        ],
    }]);
    let viewer = session(&labels, "reader", 0);
    let world = world(&labels);
    let identity = SpaceIdentity::new(&[42; 32]);
    let tally =
        |installed: &InstalledPlan, input: &kernel::TimedLabel, labels: &mut LabelDictionary| {
            let verified = installed.verified();
            let run = Evaluator::new(
                &verified,
                &world,
                &viewer,
                &identity,
                &Default::default(),
                &Default::default(),
            )
            .function(
                id,
                vec![Datum::new(Value::Int(3), input.clone())],
                labels,
                1000,
            )
            .unwrap();
            let result = run.result.unwrap();
            assert_eq!(*result.value, Value::Int(3));
            result
        };
    let mut check = |installed: &InstalledPlan, allowed| {
        let verified = installed.verified();
        let bindings = Default::default();
        let authority = Default::default();
        let evaluator =
            Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        let arguments = vec![
            Datum::new(Value::Bool(true), private.clone()),
            Datum::new(Value::Int(3), labels.public()),
        ];
        let run = evaluator
            .function(caller, arguments, &mut labels, 1000)
            .unwrap();
        let result = run.result.unwrap();
        assert_eq!(*result.value, Value::Int(3));
        // The endorsement covers the operation and not the caller's choice.
        assert_eq!(
            labels.can_write_ids(&result.label, &labels.public()),
            Ok(false)
        );
        let result = tally(installed, &private, &mut labels);
        assert_eq!(
            labels.can_write_ids(&result.label, &labels.public()),
            Ok(allowed)
        );
        assert_eq!(labels.can_write_ids(&private, &labels.public()), Ok(false));
    };
    check(&installed, false);
    installed.endorse_operations(hash, &[[0; 32]]).unwrap();
    check(&installed, false);
    installed.endorse_operations(hash, &[binding]).unwrap();
    check(&installed, true);
    assert!(
        installed
            .endorse_operations(PlanHash([0; 32]), &[binding])
            .is_err()
    );
    check(&installed, false);

    // Ana or a reader of the space may read the input. The release needs both
    // alternatives, so the result stays readable to that reader.
    installed.endorse_operations(hash, &[binding]).unwrap();
    let facts = [
        Atom::User("bob".into()),
        Atom::SpaceReader {
            space: [7; 32],
            principal: "bob".into(),
        },
    ];
    let bob = kernel::Clearance::new(
        &kernel::make_principal(0, &facts),
        &[],
        kernel::MemoPosition::default(),
        None,
    );
    let result = tally(&installed, &shared, &mut labels);
    for label in [&shared, &result.label] {
        assert_eq!(labels.can_access_id(&bob, label), Ok(true));
    }
}

#[test]
fn scoped_handles_and_identity_reads_keep_their_labels() {
    use commonfabric_core_exec::{Reference, sources::Access};
    use commonfabric_core_kernel::{ExternalIngest, IntegrityAtom};
    let mut plan = fixture();
    plan.relations.get_mut(&REL).unwrap().scope = Scope::PerUser;
    let collection = plan_type(
        &mut plan,
        TypeDef::Reference {
            kind: RefKind::Collection { row_type: ROW },
        },
    );
    let field = plan_type(
        &mut plan,
        TypeDef::Reference {
            kind: RefKind::Writable {
                row_type: ROW,
                field: KEY,
            },
        },
    );
    for (id, ty) in [collection, field, INT].into_iter().enumerate() {
        plan.inputs.insert(
            InputId(id as u32),
            InputDef {
                ty,
                default: None,
                wish: None,
                scope: None,
                requires_integrity: None,
                kind: if ty == INT {
                    InputKind::Value
                } else {
                    InputKind::Reference {
                        reads: Default::default(),
                        writes: Default::default(),
                    }
                },
            },
        );
    }
    let plan = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[11; 32]);
    let mut w = world(&labels);
    let row = insert_ordered(&mut w, REL, &identity, &labels, 1, [(KEY, Value::Int(1))]);
    for i in 0..3 {
        w.inputs.insert(InputId(i), (row.clone(), KEY));
    }
    let viewer = session(&labels, "reader", 1);
    let bindings = Default::default();
    let authority = Default::default();
    let input = |w: &World, labels: &mut LabelDictionary, i| {
        Evaluator::new(&plan, w, &viewer, &identity, &bindings, &authority)
            .input(InputId(i), labels)
    };
    w.partitions.insert(row.clone(), vec![2]);
    assert_eq!(input(&w, &mut labels, 0), Err(Refusal::Unavailable));
    w.partitions.insert(row.clone(), vec![1]);
    let mut confidential = |name: &str| {
        labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User(name.into())]],
                ..Default::default()
            })
            .unwrap()
    };
    w.existence.insert(REL, confidential("binding"));
    w.field_labels.insert((REL, KEY), confidential("field"));
    w.rows.get_mut(&row).unwrap().existence = confidential("row");
    let witnesses = labels
        .intern(Label {
            integrity: vec![
                IntegrityAtom::AuthoredBy {
                    sender: "reader".into(),
                    message_id: None,
                },
                IntegrityAtom::PolicyCertified {
                    policy_id: "ok".into(),
                    enforcer: None,
                },
                IntegrityAtom::RepresentsPrincipal {
                    subject: "reader".into(),
                },
                IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
                    channel: "source".into(),
                    audience: "reader".into(),
                    received_at: "now".into(),
                    value_digest: "value".into(),
                }),
            ],
            ..Default::default()
        })
        .unwrap();
    w.rows
        .get_mut(&row)
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .label = witnesses.clone();
    for i in 0..3 {
        let value = input(&w, &mut labels, i).unwrap();
        let label = labels.resolve(&value.label).unwrap();
        for name in ["binding", "row"] {
            assert!(
                label
                    .confidentiality()
                    .contains(&vec![Atom::User(name.into())])
            );
        }
        match i {
            0 => {
                assert!(matches!(
                    *value.value,
                    Value::Reference(Reference::Handle(_))
                ));
                assert!(
                    !label
                        .confidentiality()
                        .contains(&vec![Atom::User("field".into())])
                );
            }
            1 => {
                assert!(matches!(
                    *value.value,
                    Value::Reference(Reference::Field { .. })
                ));
                assert!(
                    !label
                        .confidentiality()
                        .contains(&vec![Atom::User("field".into())])
                );
            }
            _ => {
                assert!(
                    label
                        .confidentiality()
                        .contains(&vec![Atom::User("field".into())])
                );
                assert_eq!(
                    label.integrity(),
                    labels.resolve(&witnesses).unwrap().integrity()
                );
            }
        }
    }
    w.existence.insert(REL, labels.public());
    w.rows.get_mut(&row).unwrap().existence = labels.public();
    w.field_labels.insert(
        (REL, KEY),
        labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("reader".into())]],
                ..Default::default()
            })
            .unwrap(),
    );
    let link = input(&w, &mut labels, 1).unwrap();
    let read = |w: &World, labels: &mut LabelDictionary| {
        Access {
            world: w,
            session: &viewer,
            plan: plan.executable(),
            labels,
        }
        .dereference(&link)
    };
    let value = read(&w, &mut labels).unwrap().unwrap();
    assert!(
        labels
            .resolve(&value.label)
            .unwrap()
            .confidentiality()
            .contains(&vec![Atom::User("reader".into())])
    );
    assert_eq!(
        labels.resolve(&value.label).unwrap().integrity(),
        labels.resolve(&witnesses).unwrap().integrity()
    );
    let source = key(&identity, 2);
    w.positions.insert((row, KEY), (source.clone(), KEY));
    w.partitions.insert(source.clone(), vec![1]);
    assert_eq!(read(&w, &mut labels), Err(Refusal::Unavailable));
    let hidden = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("other".into())]],
            ..Default::default()
        })
        .unwrap();
    w.rows.insert(
        source,
        Row {
            existence: labels.public(),
            fields: [(KEY, Datum::new(Value::Int(2), hidden))].into(),
        },
    );
    assert!(matches!(read(&w, &mut labels), Err(Refusal::Denied(denied))
        if denied.check() == commonfabric_core_kernel::Check::Readers));
}

#[test]
fn declared_collection_floor_bounds_field_writes_without_an_existence_floor() {
    let mut plan = fixture();
    let id = PolicyId(11);
    plan.policies.insert(
        id,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: [PolicyClause {
                    alternatives: [PolicyAtom {
                        kind: atom_kind::USER,
                        parameters: vec![AtomParameter::Principal {
                            value: "reader".into(),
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
            authorized_writers: None,
            represented_principal: None,
        },
    );
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .policies
        .declared_floor = Some(id);
    let mut labels = LabelDictionary::new();
    let w = materialize(
        &BrowserPolicy::default(),
        &plan,
        [],
        &mut labels,
        &Default::default(),
    )
    .unwrap();
    let ceiling = &w.destinations[&Destination::Field(REL, KEY)].ceiling;
    assert_ne!(*ceiling, labels.public());
    assert_eq!(ceiling, &w.field_labels[&(REL, KEY)]);
    assert!(labels.can_write_ids(&w.policies[&id], ceiling).unwrap());
}

#[test]
fn strict_consumers_reject_skipping_sources() {
    use commonfabric_core_exec::instances::Shape;
    let strict = Shape::default();
    let skipping = Shape {
        allow_skip: true,
        ..Default::default()
    };
    assert!(strict.bind(&skipping).is_err());
    assert!(skipping.bind(&strict).is_ok());
}

#[test]
fn overwrite_checks_only_the_declared_integrity_floor() {
    use commonfabric_core_kernel::{IntegrityAtom, IntegrityPattern};
    let plan = mixed_editor();
    let verified = verify_plan(&plan).unwrap();
    let first = baseline(&plan);
    let mut labels = LabelDictionary::new();
    let (viewer, _) = first.policy.session(&first.session, 0, &labels).unwrap();
    let identity = SpaceIdentity::new(&[0; 32]);
    let mut data = materialize(
        &first.policy,
        &plan,
        [linked(1, 1)],
        &mut labels,
        &Default::default(),
    )
    .unwrap();
    let row = data.rows.keys().next().unwrap().clone();
    data.inputs.insert(InputId(0), (row.clone(), KEY));
    data.rows
        .get_mut(&row)
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .label = labels
        .intern(Label {
            integrity: vec![IntegrityAtom::AuthoredBy {
                sender: "writer".into(),
                message_id: None,
            }],
            ..Default::default()
        })
        .unwrap();
    let args = vec![
        Datum::new(
            Value::Record([(KEY.0, Datum::new(Value::Int(7), labels.public()))].into()),
            labels.public(),
        ),
        Datum::new(
            Value::Reference(commonfabric_core_exec::Reference::Row(row.clone())),
            labels.public(),
        ),
    ];
    let replace = |data: &World, labels: &mut LabelDictionary| {
        Evaluator::new(
            &verified,
            data,
            &viewer,
            &identity,
            &Default::default(),
            &Default::default(),
        )
        .handler(HANDLER, args.clone(), 1, labels, 65536)
    };
    assert!(!replace(&data, &mut labels).unwrap().is_empty());
    data.destinations
        .get_mut(&Destination::Field(row.relation, KEY))
        .unwrap()
        .integrity = Some(Clearance::new(
        &make_principal(0, &[]),
        &[IntegrityPattern::AuthoredBy {
            sender: Some("writer".into()),
            message_id: None,
        }],
        MemoPosition::default(),
        None,
    ));
    assert_eq!(replace(&data, &mut labels), Err(Refusal::Evidence));
}

#[test]
fn t_view_25_reply_windows_match_reference_and_browser_order() {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let query = QueryId(1);
    let mut bound = |value| {
        let id = ConstantId(plan.constants.len() as u32);
        plan.constants.push(Constant::Value {
            ty: INT,
            value: Literal::Int { value },
        });
        QueryArgument::Constant { id }
    };
    let first = bound(2);
    let latest = bound(-100);
    let end = bound(1000);
    let edge = |i| QueryEdge {
        node: NodeId(i),
        row_type: ROW,
    };
    let q = plan.queries.get_mut(&query).unwrap();
    for (offset, count) in [(None, first), (Some(latest), end)] {
        q.nodes.push(QueryNode {
            row_type: ROW,
            operator: Operator::Window {
                from: edge(0),
                spec: Window {
                    order: [OrderColumn::InputOrder, OrderColumn::RowIdentity]
                        .into_iter()
                        .map(|column| OrderKey {
                            column,
                            direction: Direction::Ascending,
                        })
                        .collect(),
                    anchor: WindowAnchor::Slice,
                    direction: Direction::Ascending,
                    offset,
                    count,
                },
            },
        });
    }
    q.nodes.push(QueryNode {
        row_type: ROW,
        operator: Operator::Union {
            sources: vec![edge(1), edge(2)],
        },
    });
    q.output = edge(3);
    q.identity = ElementIdentity::Input { from: NodeId(3) };
    let reader = query_reader(&mut plan, query);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let restricted = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        })
        .unwrap();
    let identity = SpaceIdentity::new(&[6; 32]);
    let mut world = world(&labels);
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let mut keys = vec![];
    let mut previous = views::Image::new();
    for i in (1..=101).chain([103, 0, 104]) {
        let key = insert_ordered(
            &mut world,
            REL,
            &identity,
            &labels,
            i,
            [(KEY, Value::Int(i as i64))],
        );
        if i == 2 {
            let row = world.rows.get_mut(&key).unwrap();
            row.fields.get_mut(&KEY).unwrap().label = restricted.clone();
        }
        if i == 0 {
            keys.insert(0, key.id);
        } else {
            keys.push(key.id);
        }
        if keys.len() < 101 {
            continue;
        }
        let eval = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        let rows = assert_query_matches(&eval, query, reader, &[], &mut labels);
        let expected = keys[..2]
            .iter()
            .chain(&keys[keys.len() - 100..])
            .copied()
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), expected.len());
        for (index, row) in rows.iter().enumerate() {
            if i == 101 && matches!(index, 1 | 2) {
                assert_eq!(row.field(KEY).unwrap().label, restricted);
            }
            if index == 2 && i == 101 {
                assert_ne!(row.id, expected[index]);
            } else {
                assert_eq!(row.id, expected[index]);
            }
        }
        let output = eval
            .query(query, &[], &mut labels, 1_000_000, &mut Default::default())
            .unwrap();
        let packed = views::pack(&eval, viewer.clearance(), VIEW, &output, &mut labels).unwrap();
        assert_eq!(
            packed.rows.iter().map(|r| r.id).collect::<Vec<_>>(),
            rows.iter().map(|r| r.id).collect::<Vec<_>>()
        );
        let next = views::Image::from([((VIEW, 0), packed)]);
        if i == 0 {
            let edits = views::diff(&previous, &next);
            assert!(
                !edits
                    .values()
                    .flatten()
                    .any(|edit| matches!(edit,views::Edit::Place{id,..} if keys[3..].contains(id)))
            );
        }
        previous = next;
    }
}

#[test]
fn t_lang_3_bigint_literal_comparisons_match_reference() {
    let mut plan = fixture();
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let ten = plan_constant(&mut plan, INT, Literal::Int { value: 10 });
    let functions = [Comparison::Less, Comparison::Equal].map(|op| {
        let mut body = PureBody::new(vec![INT]);
        let right = body.constant(INT, ten);
        let result = body.add(
            boolean,
            Operation::IntCompare {
                op,
                left: ValueId(0),
                right,
            },
        );
        body.finish(&mut plan, boolean, result)
    });
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[6; 32]);
    let world = world(&labels);
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let eval = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
    for n in [i64::MIN, 9, 10, 11, i64::MAX] {
        for (function, expected) in functions.into_iter().zip([n < 10, n == 10]) {
            let args = vec![Datum::new(Value::Int(n), labels.public())];
            let reference = oracle_run(&eval, function, &args, &mut labels)
                .result
                .unwrap();
            let actual = eval
                .function(function, args, &mut labels, 100)
                .unwrap()
                .result
                .unwrap();
            assert_eq!(*actual.value, Value::Bool(expected));
            assert_eq!(oracle_value(&actual), reference);
        }
    }
}

#[path = "execution/bulk_fuel.rs"]
mod bulk_fuel;

fn seek_plan(count: bool) -> ExecutablePlan {
    let mut plan = scan_plan(count);
    let refs = plan_type(&mut plan, TypeDef::Array { element: REF });
    let index = SearchIndexId(9);
    let keys = commonfabric_core_verify::sorted_window_key(KEY, Direction::Ascending);
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .indexes
        .insert(index, IndexDef::Ordered { keys });
    let mut body = PureBody::new(vec![ROW]);
    let v = body.add(
        INT,
        Operation::RowGet {
            row: ValueId(0),
            field: KEY,
        },
    );
    let array = body.add(
        refs,
        Operation::RowSeek {
            relation: REL,
            index,
            values: vec![v],
            first: false,
        },
    );
    let output = if count {
        body.add(INT, Operation::ArrayLen { array })
    } else {
        array
    };
    let f = &mut plan.functions[1];
    f.body.instructions = body.instructions;
    f.body.exit = Exit::Return {
        value: Some(output),
    };
    f.effects.reads.fields.insert(FieldUse {
        relation: REL,
        field: KEY,
    });
    plan.handlers.get_mut(&HANDLER).unwrap().effects = f.effects.clone();
    plan.interface.verbs.get_mut(&VerbId(0)).unwrap().effects = f.effects.clone();
    plan
}

#[test]
fn t_core_18_keyed_handler_charges_matches_and_observes_nonmatching_classes() {
    let plan = seek_plan(true);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 1);
    let identity = SpaceIdentity::new(&[3; 32]);
    let mut w = world(&labels);
    let run = |w: &World, labels: &mut LabelDictionary| {
        let arg = Datum::new(
            Value::Record([(KEY.0, Datum::new(Value::Int(7), labels.public()))].into()),
            labels.public(),
        );
        Evaluator::new(
            &verified,
            w,
            &viewer,
            &identity,
            &Default::default(),
            &Default::default(),
        )
        .trace_handler(HANDLER, vec![arg], 0, labels, 100)
        .unwrap()
    };
    let mut fuel = None;
    let mut start = 0;
    for end in [1000, 10_000] {
        for i in start..end {
            insert_ordered(
                &mut w,
                REL,
                &identity,
                &labels,
                i,
                [(KEY, Value::Int(i as i64))],
            );
        }
        start = end;
        let result = run(&w, &mut labels);
        assert_eq!(
            result.result.unwrap(),
            Datum::new(Value::Int(1), labels.public())
        );
        assert_eq!(result.fuel_used, *fuel.get_or_insert(result.fuel_used));
        assert!(result.observations.scans.is_empty());
        assert_eq!(result.observations.ranges.len(), 1);
        let range = &result.observations.ranges[0];
        for i in [7, 8] {
            let k = key(&identity, i);
            assert_eq!(range.conflicts(&k, w.rows.get(&k), None), i == 7);
            assert_eq!(range.conflicts(&k, None, w.rows.get(&k)), i == 7);
        }
    }
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        })
        .unwrap();
    let shared = labels
        .intern(Label {
            confidentiality: vec![vec![
                Atom::User("reader".into()),
                Atom::User("other".into()),
            ]],
            ..Default::default()
        })
        .unwrap();
    let mut small = world(&labels);
    for i in 0..10 {
        insert_ordered(
            &mut small,
            REL,
            &identity,
            &labels,
            i,
            [(KEY, Value::Int(i as i64))],
        );
    }
    small.rows.get_mut(&key(&identity, 1)).unwrap().existence = shared;
    small
        .rows
        .get_mut(&key(&identity, 2))
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .label = private.clone();
    let expected = oracle::interpret_handler(
        &plan,
        HANDLER,
        vec![oracle_value(&Datum::new(
            Value::Record([(KEY.0, Datum::new(Value::Int(7), labels.public()))].into()),
            labels.public(),
        ))],
        &Environment {
            delegate: None,
            origin: Default::default(),
            world: &oracle_world(&small),
            clearance: viewer.clearance(),
            reader: None,
            library: &BTreeMap::new(),
            identity: &identity,
            ingress: 0,
        },
        &mut labels,
        65_536,
    )
    .unwrap()
    .result
    .unwrap();
    let actual = run(&small, &mut labels).result.unwrap();
    assert_eq!(actual.label, private);
    assert_eq!(oracle_value(&actual), expected);
    small.row_order.get_mut(&key(&identity, 3)).unwrap().1 = private.clone();
    small
        .rows
        .get_mut(&key(&identity, 2))
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .label = labels.public();
    assert_eq!(run(&small, &mut labels).result.unwrap().label, private);
    let last = key(&identity, 9999);
    w.rows
        .get_mut(&last)
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .label = private.clone();
    let result = run(&w, &mut labels);
    assert_eq!(result.result.unwrap().label, private);
    w.rows.get_mut(&last).unwrap().existence = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("other".into())]],
            ..Default::default()
        })
        .unwrap();
    let before = run(&w, &mut labels);
    assert!(before.result.is_err());
    w.rows
        .get_mut(&last)
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .value = Value::Int(-1).into();
    assert_eq!(before.result, run(&w, &mut labels).result);
}

#[test]
fn keyed_filter_labels_each_match_and_bounds_only_the_result() {
    use commonfabric_core_oplib::collections::MAX_ELEMENTS;
    let plan = seek_plan(false);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 1);
    let identity = SpaceIdentity::new(&[3; 32]);
    let mut w = world(&labels);
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        })
        .unwrap();
    for i in 0..=MAX_ELEMENTS + 1 {
        let n = if i == 0 { 7 } else { 8 };
        insert_ordered(
            &mut w,
            REL,
            &identity,
            &labels,
            i as u64,
            [(KEY, Value::Int(n))],
        );
    }
    w.rows
        .get_mut(&key(&identity, 1))
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .label = private.clone();
    for n in [7, 8] {
        let arg = Datum::new(
            Value::Record([(KEY.0, Datum::new(Value::Int(n), labels.public()))].into()),
            labels.public(),
        );
        let expected = oracle::interpret_handler(
            &plan,
            HANDLER,
            vec![oracle_value(&arg)],
            &Environment {
                delegate: None,
                origin: Default::default(),
                world: &oracle_world(&w),
                clearance: viewer.clearance(),
                reader: None,
                library: &BTreeMap::new(),
                identity: &identity,
                ingress: 0,
            },
            &mut labels,
            10_000_000,
        )
        .unwrap()
        .result;
        let actual = Evaluator::new(
            &verified,
            &w,
            &viewer,
            &identity,
            &Default::default(),
            &Default::default(),
        )
        .trace_handler(HANDLER, vec![arg], 0, &mut labels, 10_000_000)
        .unwrap()
        .result;
        if n == 8 {
            assert_eq!(
                actual.unwrap_err().fault,
                commonfabric_core_exec::runtime::RunFault::ResourceLimit
            );
            assert_eq!(expected.unwrap_err().fault, oracle::RunFault::ResourceLimit);
        } else {
            let (actual, expected) = (actual.unwrap(), expected.unwrap());
            assert_eq!(actual.label, expected.label);
            let (Value::Array(a), oracle::Value::Array(b)) = (&*actual.value, &*expected.value)
            else {
                panic!()
            };
            assert_eq!((a.len(), b.len()), (1, 1));
            assert_eq!(a[0].label, private);
            assert_eq!(a[0].label, b[0].label);
        }
    }
}

#[test]
fn json_conversions_match_the_reference_in_value_label_fault_and_fuel() {
    let mut plan = fixture();
    let string = plan_type(&mut plan, TypeDef::String);
    let number = plan_type(&mut plan, TypeDef::Number);
    let flag = plan_type(&mut plan, TypeDef::Bool);
    let either = plan_type(
        &mut plan,
        TypeDef::Union {
            cases: [(0, string), (1, number)].into(),
        },
    );
    let list = plan_type(&mut plan, TypeDef::Array { element: either });
    let maybe = plan_type(&mut plan, TypeDef::Optional { value: flag });
    let word = plan_type(
        &mut plan,
        TypeDef::Enum {
            cases: [(3, "x".into()), (5, "y".into())].into(),
        },
    );
    let optional = |ty| FieldType {
        optional: true,
        ..field(ty)
    };
    let mut record = |fields: Vec<FieldType>| {
        let fields = (0..).zip(fields).collect();
        plan_type(&mut plan, TypeDef::Record { fields })
    };
    let pair = record(vec![field(maybe), field(word)]);
    let round = record(vec![field(string), field(number)]);
    let named = record(vec![field(string), optional(string)]);
    let choice = plan_type(
        &mut plan,
        TypeDef::Union {
            cases: [(0, round), (1, named)].into(),
        },
    );
    let fields = [
        field(list),
        optional(number),
        optional(pair),
        optional(choice),
        optional(number),
    ];
    let record = plan_type(
        &mut plan,
        TypeDef::Record {
            fields: (0..).zip(fields).collect(),
        },
    );
    let mut shape = |ty, shape| {
        plan.constants.push(Constant::Json { ty, shape });
        ConstantId(plan.constants.len() as u32 - 1)
    };
    let fields = |fields: &[(&str, ConstantId)]| JsonShape::Record {
        fields: fields
            .iter()
            .map(|&(name, shape)| JsonField {
                name: name.into(),
                shape,
            })
            .collect(),
    };
    let literal = |value: &str| JsonShape::Literals {
        values: vec![Literal::String {
            value: value.into(),
        }],
    };
    let text = shape(string, JsonShape::Scalar);
    let count = shape(number, JsonShape::Scalar);
    let truth = shape(flag, JsonShape::Scalar);
    let words = shape(word, JsonShape::Scalar);
    let (circle, label) = (
        shape(string, literal("round")),
        shape(string, literal("named")),
    );
    let sizes = [10., 20.].map(|value| Literal::Number {
        value: Number::new(value),
    });
    let size = shape(
        number,
        JsonShape::Literals {
            values: sizes.into(),
        },
    );
    let part = shape(
        either,
        JsonShape::Union {
            cases: vec![text, count],
        },
    );
    let parts = shape(list, JsonShape::Array { element: part });
    let maybe = shape(maybe, JsonShape::Optional { value: truth });
    let pair = shape(
        pair,
        JsonShape::Tuple {
            elements: vec![maybe, words],
        },
    );
    let round = shape(round, fields(&[("kind", circle), ("size", count)]));
    let named = shape(named, fields(&[("kind", label), ("name", text)]));
    let choice = shape(
        choice,
        JsonShape::Tagged {
            tag: "kind".into(),
            cases: vec![round, named],
        },
    );
    let whole = shape(
        record,
        fields(&[
            ("a", parts),
            ("b", count),
            ("c", pair),
            ("d", choice),
            ("e", size),
        ]),
    );
    let mut body = PureBody::new(vec![string]);
    let convert = |op, value| Operation::Library {
        op,
        arguments: vec![value],
        regex: Some(whole),
    };
    let parsed = body.add(record, convert(LibraryOpId::JSON_PARSE, ValueId(0)));
    let written = body.add(string, convert(LibraryOpId::JSON_STRINGIFY, parsed));
    let function = body.finish(&mut plan, string, written);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            integrity: vec![],
        })
        .unwrap();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[1; 32]);
    let world = world(&labels);
    let (bindings, writers) = (Default::default(), Default::default());
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    for (source, expected) in [
        (
            r#"{"b":2,"a":[1,"x",-0.5],"z":null}"#,
            Ok(r#"{"a":[1,"x",-0.5],"b":2}"#),
        ),
        (r#"{"a":[]}"#, Ok(r#"{"a":[]}"#)),
        (
            r#"{"a":["x",true]}"#,
            Err("JSON.parse at a[1]: expected a string or a number, found a boolean"),
        ),
        (
            "{",
            Err("JSON.parse: the text is not valid JSON near the end"),
        ),
        (
            r#"{"e":20,"d":{"size":-0,"kind":"round"},"c":[true,"y"],"a":[]}"#,
            Ok(r#"{"a":[],"c":[true,"y"],"d":{"kind":"round","size":0},"e":20}"#),
        ),
        (
            r#"{"d":{"name":"\ud800","kind":"named"},"a":[]}"#,
            Ok(r#"{"a":[],"d":{"kind":"named","name":"\ud800"}}"#),
        ),
        (
            r#"{"d":{"kind":"named"},"a":[]}"#,
            Ok(r#"{"a":[],"d":{"kind":"named"}}"#),
        ),
        (
            r#"{"a":[],"c":[false,"z"]}"#,
            Err(r#"JSON.parse at c[1]: expected "x" or "y", found another string"#),
        ),
        (
            r#"{"a":[],"d":{"kind":"bent"}}"#,
            Err(
                r#"JSON.parse at d: expected an object with "kind" set to "round" or "named", found another object"#,
            ),
        ),
        (
            r#"{"a":[],"e":30}"#,
            Err("JSON.parse at e: expected 10 or 20, found another number"),
        ),
    ] {
        for label in [labels.public(), private.clone()] {
            let args = vec![Datum::new(Value::Text(source.into()), label.clone())];
            let reference = oracle_run(&evaluator, function, &args, &mut labels);
            let run = evaluator
                .function(function, args, &mut labels, 1_000_000)
                .unwrap();
            assert_eq!(run.fuel_used, reference.fuel_used, "{source}");
            match (run.result, reference.result, expected) {
                (Ok(value), Ok(reference), Ok(expected)) => {
                    assert_eq!(oracle_value(&value), reference);
                    assert_eq!(value, Datum::new(Value::Text(expected.into()), label));
                }
                (Err(error), Err(reference), Err(expected)) => {
                    assert_eq!(error.fault, RunFault::FailedAssertion(expected.into()));
                    assert_eq!(
                        reference.fault,
                        oracle::RunFault::FailedAssertion(expected.into())
                    );
                    assert_eq!((&error.label, &reference.label), (&label, &label));
                }
                other => panic!("{source}: {other:?}"),
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/stored_evidence.rs"]
mod stored_evidence;

#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/failures.rs"]
mod failures;
#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/generated_lists.rs"]
mod generated_lists;
#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/removed_targets.rs"]
mod removed_targets;
#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/repeated_calls.rs"]
mod repeated_calls;
#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/row_events.rs"]
mod row_events;
#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/row_labels.rs"]
mod row_labels;
#[cfg(not(target_arch = "wasm32"))]
#[path = "execution/stored_readers.rs"]
mod stored_readers;
