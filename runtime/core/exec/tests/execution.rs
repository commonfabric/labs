use std::collections::{BTreeMap, BTreeSet};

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
use commonfabric_core_reference::plan_exec::{Destination, Environment, WritePolicy, interpret};
use commonfabric_core_store::{image, schema};
use commonfabric_core_verify::{BOOTSTRAP_EXECUTION_PROFILE, verify_plan};

const REL: RelationId = RelationId(0);
const KEY: FieldId = FieldId(0);
const COUNT: FieldId = FieldId(1);
const VIEW: ViewId = ViewId(0);
const QUERY: QueryId = QueryId(0);
const ROW: TypeId = TypeId(2);
const GROUP: TypeId = TypeId(4);
const INT: TypeId = TypeId(1);
const UNIT: TypeId = TypeId(0);
const REF: TypeId = TypeId(3);
const HANDLER: HandlerId = HandlerId(0);

fn field(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

fn instruction(result: Option<TypeId>, operation: Operation) -> Instruction {
    Instruction { result, operation }
}

fn fixture() -> ExecutablePlan {
    let read = ViewInput::Relation { relation: REL };
    let group_site = SiteId([2; 32]);
    let body = |params, instructions, value: Option<u32>| Block {
        parameters: params,
        result: None,
        instructions,
        exit: Exit::Return {
            value: value.map(ValueId),
        },
    };
    let mut read_effects = EffectSummary::default();
    read_effects.reads.relations.insert(REL);
    read_effects.reads.fields.insert(FieldUse {
        relation: REL,
        field: KEY,
    });
    let mut creates = EffectSummary::default();
    creates.creates.insert(REL);
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
            lineage: LineageId([1; 32]),
        },
        types: vec![
            TypeDef::Unit,
            TypeDef::Int,
            TypeDef::Row {
                fields: [(KEY, field(INT))].into(),
            },
            TypeDef::Reference {
                kind: RefKind::RowRef { row_type: ROW },
            },
            TypeDef::Row {
                fields: [(KEY, field(INT)), (COUNT, field(INT))].into(),
            },
            TypeDef::Signature {
                parameters: vec![ROW],
                result: INT,
            },
            TypeDef::Signature {
                parameters: vec![ROW],
                result: UNIT,
            },
            TypeDef::Array { element: GROUP },
            TypeDef::Signature {
                parameters: vec![],
                result: TypeId(7),
            },
        ],
        relations: [(
            REL,
            RelationDef {
                row_type: ROW,
                kind: RowKind::Record,
                scope: Scope::PerSpace,
                fields: [(
                    KEY,
                    FieldDef {
                        ty: field(INT),
                        nested_path: None,
                        storage: StorageClass::Packed,
                        default: None,
                        floor: None,
                        write_ceiling: None,
                    },
                )]
                .into(),
                owner_column: None,
                policies: Default::default(),
                allow_skip: false,
                indexes: BTreeMap::new(),
                source: RelationSource::Stored,
            },
        )]
        .into(),
        inputs: BTreeMap::new(),
        queries: [(
            QUERY,
            QueryDef {
                parameters: vec![],
                nodes: vec![
                    QueryNode {
                        row_type: ROW,
                        operator: Operator::Scan { relation: REL },
                    },
                    QueryNode {
                        row_type: GROUP,
                        operator: Operator::Group {
                            from: QueryEdge {
                                node: NodeId(0),
                                row_type: ROW,
                            },
                            key: FunctionId(0),
                            aggregates: [(
                                COUNT,
                                Aggregate {
                                    kind: AggregateKind::Count,
                                    value: None,
                                    predicate: None,
                                    empty: None,
                                },
                            )]
                            .into(),
                            site: group_site,
                        },
                    },
                ],
                output: QueryEdge {
                    node: NodeId(1),
                    row_type: GROUP,
                },
                viewer_dependent: false,
                inputs: [read.clone()].into(),
                identity: ElementIdentity::Group {
                    key: FunctionId(0),
                    site: group_site,
                },
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: vec![],
            },
        )]
        .into(),
        views: [(
            VIEW,
            ViewDef {
                query: QUERY,
                row_type: GROUP,
                demand: Demand::Maintained,
                inputs: [read].into(),
                kept: None,
                template: Some(TemplateId(0)),
                label: LabelExpr::Dynamic,
            },
        )]
        .into(),
        constants: vec![Constant::Value {
            ty: INT,
            value: Literal::Int { value: 7 },
        }],
        functions: vec![
            Function {
                signature: TypeId(5),
                kind: FunctionKind::Pure,
                locals: vec![],
                calls: BTreeSet::new(),
                result_label: LabelExpr::Dynamic,
                effects: read_effects,
                body: body(
                    vec![ROW],
                    vec![instruction(
                        Some(INT),
                        Operation::RowGet {
                            row: ValueId(0),
                            field: KEY,
                        },
                    )],
                    Some(1),
                ),
            },
            Function {
                signature: TypeId(6),
                kind: FunctionKind::Handler,
                locals: vec![],
                calls: BTreeSet::new(),
                result_label: LabelExpr::Dynamic,
                effects: creates.clone(),
                body: body(
                    vec![ROW],
                    vec![instruction(
                        Some(REF),
                        Operation::RowCreate {
                            relation: REL,
                            site: SiteId([3; 32]),
                            record: ValueId(0),
                        },
                    )],
                    None,
                ),
            },
            Function {
                signature: TypeId(8),
                kind: FunctionKind::Pure,
                locals: vec![],
                calls: BTreeSet::new(),
                result_label: LabelExpr::Dynamic,
                effects: EffectSummary {
                    reads: ReadSummary {
                        relations: [REL].into(),
                        queries: [QUERY].into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                body: body(
                    vec![],
                    vec![instruction(
                        Some(TypeId(7)),
                        Operation::Query {
                            query: QUERY,
                            arguments: vec![],
                            cardinality: Cardinality::Many,
                        },
                    )],
                    Some(0),
                ),
            },
        ],
        handlers: [(
            HANDLER,
            HandlerDef {
                function: FunctionId(1),
                argument_row_type: ROW,
                result: UNIT,
                state: BTreeMap::new(),
                exported_verb: Some(VerbId(0)),
                effects: creates.clone(),
            },
        )]
        .into(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: [(
            TemplateId(0),
            TemplateDef {
                view: VIEW,
                holes: [(
                    HoleId(0),
                    Hole {
                        field: COUNT,
                        ty: INT,
                        sink: SinkClass::Text,
                    },
                )]
                .into(),
                root: TemplateNode::Element {
                    tag: "button".into(),
                    attributes: BTreeMap::new(),
                    children: vec![TemplateNode::Hole { hole: HoleId(0) }],
                    events: [(
                        "click".into(),
                        EventBinding {
                            target: EventBindingTarget::Handler { handler: HANDLER },
                            argument_row_type: ROW,
                            arguments: [(
                                KEY,
                                EventArgument::Constant {
                                    value: ConstantId(0),
                                },
                            )]
                            .into(),
                            lookups: vec![],
                            session_reads: BTreeSet::new(),
                            prediction: Prediction::Predict {
                                holes: [HoleId(0)].into(),
                            },
                        },
                    )]
                    .into(),
                },
            },
        )]
        .into(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface: InterfaceDef {
            verbs: [(
                VerbId(0),
                ExportVerb {
                    name: ExportName {
                        current: "add".into(),
                        former: BTreeSet::new(),
                    },
                    handler: HANDLER,
                    argument_row_type: ROW,
                    result: UNIT,
                    effects: creates,
                    caller_requirements: None,
                    work: WorkCounts {
                        rows_returned: false,
                        changes_since_read: false,
                        relations_scanned: BTreeSet::new(),
                        reference_hops: 0,
                        other_spaces: 0,
                        first_result_round_trips: 0,
                    },
                },
            )]
            .into(),
            ..Default::default()
        },
    }
}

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
                world: &world,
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
        assert_eq!(reference.result.unwrap(), actual);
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

fn confirmed(byte: u8, version: i64) -> ConfirmedRow {
    ConfirmedRow {
        relation: REL,
        row: image::Row {
            id: [byte; 32],
            version,
            fields: [(KEY.0, schema::Value::Int(7))].into(),
            ..Default::default()
        },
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
    use commonfabric_core_reference::plan_exec::QueryOrder;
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
    assert_eq!(counters.query_evaluations, 3);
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
                world: &world,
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
        assert_eq!(reference.result.unwrap(), actual);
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
