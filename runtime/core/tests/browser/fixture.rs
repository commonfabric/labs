//! A generated collection, grouped count, and bound create action shared by both builds.

use commonfabric_core_exec::client::*;
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::{image, schema};
use commonfabric_core_verify::{BOOTSTRAP_EXECUTION_PROFILE, BootstrapLibraryOp};
use std::collections::{BTreeMap, BTreeSet};

pub const REL: RelationId = RelationId(0);
pub const KEY: FieldId = FieldId(0);
pub const COUNT: FieldId = FieldId(1);
pub const VIEW: ViewId = ViewId(0);
pub const QUERY: QueryId = QueryId(0);
pub const ROW: TypeId = TypeId(2);
pub const GROUP: TypeId = TypeId(4);
pub const INT: TypeId = TypeId(1);
pub const UNIT: TypeId = TypeId(0);
pub const REF: TypeId = TypeId(3);
pub const HANDLER: HandlerId = HandlerId(0);

pub fn field(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

pub fn instruction(result: Option<TypeId>, operation: Operation) -> Instruction {
    Instruction { result, operation }
}

pub fn fixture() -> ExecutablePlan {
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
                bound: true,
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

#[allow(dead_code)]
pub fn seek_plan() -> ExecutablePlan {
    let mut plan = fixture();
    plan.templates.clear();
    plan.views.clear();
    plan.queries.clear();
    plan.constants.clear();
    plan.functions.truncate(2);
    plan.types[INT.0 as usize] = TypeDef::String;
    let refs = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Array { element: REF });
    let index = SearchIndexId(1);
    plan.relations.get_mut(&REL).unwrap().indexes.insert(
        index,
        IndexDef::Ordered {
            keys: commonfabric_core_verify::sorted_window_key(KEY, Direction::Ascending),
        },
    );
    let mut read = plan.functions[0].clone();
    read.body.instructions.push(instruction(
        Some(refs),
        Operation::RowSeek {
            relation: REL,
            index,
            values: vec![ValueId(1)],
            first: false,
        },
    ));
    plan.functions[1].body.instructions = read.body.instructions;
    plan.functions[1].effects = read.effects.clone();
    let handler = plan.handlers.get_mut(&HANDLER).unwrap();
    handler.bound = false;
    handler.effects = read.effects.clone();
    plan.interface.verbs.get_mut(&VerbId(0)).unwrap().effects = read.effects;
    plan
}

/// A plan whose query keeps the rows of the collection whose text is `text`. As
/// in a compiled pattern, the filter gets references to the rows.
#[allow(dead_code)]
pub fn filter_plan(text: &str) -> ExecutablePlan {
    let mut plan = fixture();
    plan.templates.clear();
    plan.views.clear();
    plan.functions.truncate(2);
    // The template held the only binding of the handler.
    plan.handlers.get_mut(&HANDLER).unwrap().bound = false;
    plan.types[INT.0 as usize] = TypeDef::String;
    let bool = TypeId(plan.types.len() as u32);
    let signature = TypeId(bool.0 + 1);
    plan.types.push(TypeDef::Bool);
    plan.types.push(TypeDef::Signature {
        parameters: vec![REF],
        result: bool,
    });
    plan.constants = vec![Constant::Value {
        ty: INT,
        value: Literal::String { value: text.into() },
    }];
    let order = |op: BootstrapLibraryOp| Operation::Library {
        op: LibraryOpId(op as u32),
        arguments: vec![ValueId(2), ValueId(3)],
        regex: None,
    };
    let mut predicate = plan.functions[0].clone();
    predicate.signature = signature;
    predicate.body.parameters = vec![REF];
    predicate.effects.reads.relations.insert(REL);
    let through = &mut predicate.effects.reads.through_parameters;
    through.insert(ParameterId(0), [KEY].into());
    predicate.effects.reads.fields.insert(FieldUse {
        relation: REL,
        field: KEY,
    });
    predicate.body.instructions = vec![
        instruction(
            Some(REF),
            Operation::RowResolve {
                relation: REL,
                row: ValueId(0),
            },
        ),
        instruction(
            Some(INT),
            Operation::RowGet {
                row: ValueId(1),
                field: KEY,
            },
        ),
        instruction(
            Some(INT),
            Operation::Constant {
                constant: ConstantId(0),
            },
        ),
        instruction(Some(bool), order(BootstrapLibraryOp::StringLess)),
        instruction(Some(bool), order(BootstrapLibraryOp::StringGreater)),
        // Two texts are equal if neither comes before the other.
        instruction(
            Some(bool),
            Operation::BoolEq {
                left: ValueId(4),
                right: ValueId(5),
            },
        ),
    ];
    predicate.body.exit = Exit::Return {
        value: Some(ValueId(6)),
    };
    let function = FunctionId(plan.functions.len() as u32);
    plan.functions.push(predicate);
    let edge = |node| QueryEdge {
        node: NodeId(node),
        row_type: REF,
    };
    let mut query = point_query();
    query.parameters.clear();
    query.nodes = [
        Operator::Scan { relation: REL },
        Operator::Filter {
            from: edge(0),
            predicate: function,
        },
    ]
    .map(|operator| QueryNode {
        row_type: REF,
        operator,
    })
    .into();
    query.output = edge(1);
    plan.queries = [(QUERY, query)].into();
    plan
}

pub fn confirmed(byte: u8, version: i64) -> ConfirmedRow {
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

pub fn baseline(plan: &ExecutablePlan) -> First {
    let hash = executable_hash(plan).unwrap();
    First {
        policy: Default::default(),
        request_id: 1,
        sequence: 1,
        session: BrowserSession {
            id: vec![1],
            principal: "reader".into(),
        },
        subscription: BrowserSubscription {
            id: 1,
            space: vec![1],
            instance: vec![2],
            plan: hash,
            view: VIEW,
            params: vec![],
            window: Default::default(),
        },
        space_position: 1,
        user_position: None,
        rows: vec![confirmed(1, 1)],
        plans: vec![PlanBytes {
            hash,
            bytes: encode_executable(plan).unwrap(),
        }],
    }
}

pub fn point_query() -> QueryDef {
    QueryDef {
        parameters: vec![Parameter {
            id: ParameterId(0),
            ty: REF,
            source: ParameterSource::Caller,
        }],
        nodes: vec![QueryNode {
            row_type: ROW,
            operator: Operator::PointRead {
                relation: REL,
                reference: QueryArgument::Parameter { id: ParameterId(0) },
            },
        }],
        output: QueryEdge {
            node: NodeId(0),
            row_type: ROW,
        },
        viewer_dependent: false,
        inputs: [ViewInput::Relation { relation: REL }].into(),
        identity: ElementIdentity::Input { from: NodeId(0) },
        row_set_mode: RowSetMode::Strict,
        evaluation: Evaluation::Recompute,
        guards: vec![],
    }
}

pub fn scan_template(
    plan: &mut ExecutablePlan,
    relation: RelationId,
    ty: TypeId,
) -> &mut EventBinding {
    let query = QueryId(1);
    let inputs: BTreeSet<_> = [ViewInput::Relation { relation }].into();
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![],
            nodes: vec![QueryNode {
                row_type: ty,
                operator: Operator::Scan { relation },
            }],
            output: QueryEdge {
                node: NodeId(0),
                row_type: ty,
            },
            inputs: inputs.clone(),
            ..point_query()
        },
    );
    let view = plan.views.get_mut(&VIEW).unwrap();
    view.inputs = inputs;
    view.query = query;
    view.row_type = ty;
    let def = plan.templates.get_mut(&TemplateId(0)).unwrap();
    def.holes.get_mut(&HoleId(0)).unwrap().field = KEY;
    let TemplateNode::Element { events, .. } = &mut def.root else {
        unreachable!()
    };
    events.get_mut(&Text::from("click")).unwrap()
}
