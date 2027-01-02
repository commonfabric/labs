use commonfabric_core_oplib::{Fault, Fuel, collections::Error};

use super::*;

mod commands;
mod golden;
mod operands;
#[cfg(not(target_arch = "wasm32"))]
mod search;
mod wire;

const ROW: TypeId = TypeId(7);
const RELATION: RelationId = RelationId(1);
const FIELD: FieldId = FieldId(1);
const QUERY: QueryId = QueryId(0);
const VIEW: ViewId = ViewId(0);
const HANDLER: HandlerId = HandlerId(0);
const EFFECT: EffectId = EffectId(0);
const POLICY: PolicyId = PolicyId(0);
const SITE: SiteId = SiteId([5; 32]);

fn empty_plan() -> Plan {
    Plan {
        executable: ExecutablePlan {
            header: Header {
                format_version: 1,
                language_version: 1,
                execution_profile: ProfileHash([0; 32]),
                lineage: LineageId([0; 32]),
            },
            types: Vec::new(),
            relations: PlanTable::new(),
            inputs: PlanTable::new(),
            queries: PlanTable::new(),
            views: PlanTable::new(),
            constants: Vec::new(),
            functions: Vec::new(),
            handlers: PlanTable::new(),
            rules: PlanTable::new(),
            effects: PlanTable::new(),
            templates: PlanTable::new(),
            sub_plans: PlanTable::new(),
            policies: PlanTable::new(),
            labels: PlanTable::new(),
            interface: InterfaceDef::default(),
        },
        debug: None,
    }
}

fn typed(ty: u32) -> FieldType {
    FieldType {
        ty: TypeId(ty),
        optional: false,
        requires_integrity: None,
    }
}

fn edge(node: u32) -> QueryEdge {
    QueryEdge {
        node: NodeId(node),
        row_type: ROW,
    }
}

fn use_field() -> FieldUse {
    FieldUse {
        relation: RELATION,
        field: FIELD,
    }
}

fn window() -> Window {
    Window {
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
        anchor: WindowAnchor::Start,
        direction: Direction::Ascending,
        offset: None,
        count: QueryArgument::Parameter { id: ParameterId(2) },
    }
}

fn export_name() -> ExportName {
    ExportName {
        current: "entry".into(),
        former: PlanKeys::from(["item".into()]),
    }
}

fn debug_info() -> DebugInfo {
    DebugInfo {
        compiler_version: "1.0".into(),
        files: vec!["source.tsx".into()],
        spans: vec![SourceSpan {
            file: 0,
            start: 7,
            length: 6,
        }],
        diagnostics: vec![Diagnostic {
            severity: DiagnosticSeverity::Notice,
            message: "Possible scan".into(),
            span: Some(0),
            related: vec![],
        }],
        author_names: PlanMap::from([(
            DebugEntity::Function {
                function: FunctionId(0),
            },
            "reduce".into(),
        )]),
        influences: PlanMap::from([(
            InstructionSite {
                function: FunctionId(0),
                block_path: vec![1],
                instruction: 0,
            },
            vec![Influence {
                span: 0,
                kind: InfluenceKind::Branch,
                call_chain: vec![],
            }],
        )]),
    }
}

fn generated_plan(seed: u32) -> Plan {
    let mut plan = empty_plan();
    let executable = &mut plan.executable;
    let parameter = Parameter {
        id: ParameterId(2),
        ty: TypeId(2),
        source: ParameterSource::Caller,
    };
    let effects = EffectSummary {
        reads: ReadSummary {
            relations: PlanKeys::from([RELATION]),
            fields: PlanKeys::from([use_field()]),
            ..ReadSummary::default()
        },
        writes: PlanKeys::from([use_field()]),
        writes_through_parameters: PlanTable::from([(ParameterId(1), PlanKeys::from([FIELD]))]),
        creates: PlanKeys::from([RELATION]),
        creates_instances: PlanKeys::from([SubPlanUseId(0)]),
        removes: PlanKeys::from([RELATION]),
        effects: PlanKeys::from([EFFECT]),
        sends: PlanKeys::from([EventTarget::Handler { handler: HANDLER }]),
        context: PlanKeys::from([ContextValue::Time]),
    };
    let work = WorkCounts {
        rows_returned: true,
        changes_since_read: true,
        relations_scanned: PlanKeys::new(),
        reference_hops: 1,
        other_spaces: 0,
        first_result_round_trips: 1,
    };
    let label = LabelExpr::Field { field: use_field() };
    executable.types = vec![
        TypeDef::Unit,
        TypeDef::Bool,
        TypeDef::Number,
        TypeDef::String,
        TypeDef::Array { element: TypeId(3) },
        TypeDef::Union {
            cases: PlanTable::from([(0, TypeId(0)), (1, TypeId(4))]),
        },
        TypeDef::Record {
            fields: PlanTable::from([(0, typed(5))]),
        },
        TypeDef::Row {
            fields: PlanTable::from([(FIELD, typed(6)), (FieldId(2), typed(5))]),
        },
        TypeDef::Signature {
            parameters: vec![ROW],
            result: TypeId(0),
        },
        TypeDef::Reference {
            kind: RefKind::Writable {
                row_type: ROW,
                field: FIELD,
            },
        },
        TypeDef::Reference {
            kind: RefKind::Members {
                interface: InterfaceId(0),
            },
        },
        TypeDef::Available { value: TypeId(3) },
    ];
    executable.constants = vec![
        Constant::Value {
            ty: TypeId(6),
            value: Literal::Record {
                fields: vec![LiteralField {
                    field: 0,
                    value: Literal::Union {
                        tag: 1,
                        payload: Box::new(Literal::Array {
                            elements: vec![Literal::String {
                                value: Text::from_utf16(&[seed as u16, 0xd800, 0x61]),
                            }],
                        }),
                    },
                }],
            },
        },
        Constant::Value {
            ty: TypeId(2),
            value: Literal::Number {
                value: Number::new(match seed % 4 {
                    0 => f64::NAN,
                    1 => -0.0,
                    2 => f64::INFINITY,
                    _ => f64::from(seed),
                }),
            },
        },
        Constant::Regex {
            source: "a+".into(),
            global: false,
            ignore_case: true,
            multiline: false,
            dot_all: false,
            unicode: true,
        },
        Constant::Json {
            ty: TypeId(2),
            shape: JsonShape::Literals {
                values: vec![Literal::Number {
                    value: Number::new(f64::from(seed)),
                }],
            },
        },
        Constant::Json {
            ty: TypeId(2),
            shape: match seed % 7 {
                0 => JsonShape::Scalar,
                1 => JsonShape::Array {
                    element: ConstantId(3),
                },
                2 => JsonShape::Optional {
                    value: ConstantId(3),
                },
                3 => JsonShape::Record {
                    fields: vec![JsonField {
                        name: Text::from_utf16(&[seed as u16, 0xd800]),
                        shape: ConstantId(3),
                    }],
                },
                4 => JsonShape::Tuple {
                    elements: vec![ConstantId(3); 2],
                },
                5 => JsonShape::Union {
                    cases: vec![ConstantId(3)],
                },
                _ => JsonShape::Tagged {
                    tag: "kind".into(),
                    cases: vec![ConstantId(3)],
                },
            },
        },
    ];
    let relation = RelationDef {
        row_type: ROW,
        kind: RowKind::Record,
        scope: match seed % 3 {
            0 => Scope::PerSpace,
            1 => Scope::PerUser,
            _ => Scope::PerSession,
        },
        fields: PlanTable::from([
            (
                FIELD,
                FieldDef {
                    ty: typed(6),
                    nested_path: None,
                    storage: StorageClass::Packed,
                    default: Some(ConstantId(0)),
                    floor: None,
                    write_ceiling: None,
                },
            ),
            (
                FieldId(2),
                FieldDef {
                    ty: typed(5),
                    nested_path: Some(NestedPath {
                        root: FIELD,
                        members: vec![NestedMember::RecordField { slot: 0 }],
                    }),
                    storage: StorageClass::Column,
                    default: None,
                    floor: Some(POLICY),
                    write_ceiling: Some(POLICY),
                },
            ),
        ]),
        owner_column: None,
        policies: RelationPolicies::default(),
        allow_skip: seed.is_multiple_of(2),
        indexes: PlanTable::from([
            (
                SearchIndexId(0),
                IndexDef::Text {
                    site: SITE,
                    fields: vec![TextSearchField {
                        column: FIELD,
                        weight: Number::new(1.0),
                    }],
                    filter: None,
                },
            ),
            (
                SearchIndexId(1),
                IndexDef::Vector {
                    site: SiteId([6; 32]),
                    key: FIELD,
                    metric: Metric::Cosine,
                    filter: None,
                },
            ),
        ]),
        source: RelationSource::Stored,
    };
    executable.relations.insert(RELATION, relation.clone());
    executable.relations.insert(
        RelationId(2),
        RelationDef {
            source: RelationSource::Interface {
                collection: CollectionSource::Binding { input: InputId(1) },
                interface: InterfaceId(0),
                fields: PlanMap::from([(FIELD, ExportFieldId(0))]),
            },
            ..relation.clone()
        },
    );
    executable.relations.insert(
        RelationId(3),
        RelationDef {
            source: RelationSource::Derived {
                query: QUERY,
                key: vec![FIELD],
                kind: DerivedKind::Kept,
            },
            ..relation
        },
    );
    executable.inputs.insert(
        InputId(1),
        InputDef {
            wish: None,
            scope: None,
            ty: TypeId(10),
            kind: InputKind::Reference {
                reads: PlanKeys::from([FIELD]),
                writes: PlanKeys::new(),
            },
            default: None,
            requires_integrity: Some(POLICY),
        },
    );
    executable.queries.insert(
        QUERY,
        QueryDef {
            parameters: vec![
                parameter.clone(),
                Parameter {
                    id: ParameterId(3),
                    ty: TypeId(3),
                    source: ParameterSource::Viewer,
                },
            ],
            nodes: vec![
                QueryNode {
                    row_type: ROW,
                    operator: Operator::Scan { relation: RELATION },
                },
                QueryNode {
                    row_type: ROW,
                    operator: if seed.is_multiple_of(2) {
                        Operator::TextSearch {
                            from: edge(0),
                            index: SearchIndexId(0),
                            text: QueryArgument::Parameter { id: ParameterId(2) },
                            mode: TextMatch::All,
                            prefix: true,
                        }
                    } else {
                        Operator::Nearest {
                            from: edge(0),
                            index: SearchIndexId(1),
                            target: QueryArgument::Parameter { id: ParameterId(2) },
                        }
                    },
                },
                QueryNode {
                    row_type: ROW,
                    operator: Operator::Window {
                        from: edge(1),
                        spec: window(),
                    },
                },
            ],
            output: edge(2),
            viewer_dependent: true,
            inputs: PlanKeys::from([
                ViewInput::Relation { relation: RELATION },
                ViewInput::Viewer,
            ]),
            identity: ElementIdentity::Input { from: NodeId(0) },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Incremental,
            guards: vec![GuardedInput {
                parameter: ParameterId(2),
                path: vec![FIELD],
                consumer: FunctionId(1),
            }],
        },
    );
    executable.views.insert(
        VIEW,
        ViewDef {
            query: QUERY,
            row_type: ROW,
            demand: match seed % 3 {
                0 => Demand::Maintained,
                1 => Demand::Parked,
                _ => Demand::Cold,
            },
            inputs: executable.queries[&QUERY].inputs.clone(),
            kept: Some(RelationId(3)),
            template: Some(TemplateId(0)),
            label: label.clone(),
        },
    );
    let unit_block = Block {
        parameters: vec![],
        result: None,
        instructions: vec![],
        exit: Exit::Yield { value: None },
    };
    let arm = Arm {
        arguments: vec![],
        body: unit_block.clone(),
    };
    executable.functions = vec![
        Function {
            signature: TypeId(8),
            kind: FunctionKind::Handler,
            locals: vec![TypeId(2)],
            body: Block {
                parameters: vec![ROW],
                result: None,
                instructions: vec![
                    Instruction {
                        result: Some(TypeId(2)),
                        operation: Operation::Constant {
                            constant: ConstantId(1),
                        },
                    },
                    Instruction {
                        result: None,
                        operation: Operation::LocalSet {
                            local: LocalId(0),
                            value: ValueId(1),
                        },
                    },
                    Instruction {
                        result: Some(TypeId(1)),
                        operation: Operation::RowExists { row: ValueId(0) },
                    },
                    Instruction {
                        result: None,
                        operation: Operation::If {
                            condition: ValueId(2),
                            yes: Box::new(arm.clone()),
                            no: Box::new(arm),
                        },
                    },
                    Instruction {
                        result: None,
                        operation: Operation::Loop {
                            initial: vec![],
                            body: Box::new(unit_block),
                        },
                    },
                    Instruction {
                        result: None,
                        operation: Operation::Call {
                            function: FunctionId(1),
                            arguments: vec![ValueId(0)],
                        },
                    },
                ],
                exit: Exit::Return { value: None },
            },
            effects: effects.clone(),
            calls: PlanKeys::from([FunctionId(1)]),
            result_label: label.clone(),
        },
        Function {
            signature: TypeId(8),
            kind: FunctionKind::Pure,
            locals: vec![],
            body: Block {
                parameters: vec![ROW],
                result: None,
                instructions: vec![Instruction {
                    result: Some(TypeId(6)),
                    operation: Operation::RowGet {
                        row: ValueId(0),
                        field: FIELD,
                    },
                }],
                exit: Exit::Return { value: None },
            },
            effects: EffectSummary {
                reads: effects.reads.clone(),
                ..EffectSummary::default()
            },
            calls: PlanKeys::new(),
            result_label: label.clone(),
        },
    ];
    executable.handlers.insert(
        HANDLER,
        HandlerDef {
            function: FunctionId(0),
            argument_row_type: ROW,
            result: TypeId(0),
            state: PlanTable::from([(ParameterId(1), InputId(1))]),
            exported_verb: Some(VerbId(0)),
            bound: true,
            effects: effects.clone(),
        },
    );
    executable.rules.insert(
        RuleId(0),
        RuleDef {
            query: QUERY,
            trigger: RuleTrigger::Change,
            handler: HANDLER,
            principal: RulePrincipal::InstanceOwner,
            mode: RuleMode::LatestState,
            budget: RuleBudget {
                fuel: u64::from(seed) + 500,
                effects: 1,
                interval_seconds: 30,
            },
        },
    );
    executable.effects.insert(
        EFFECT,
        EffectDef {
            sink: "registry-key".into(),
            request: FunctionId(1),
            response: TypeId(3),
            repeatable: false,
            receiver: HANDLER,
            request_label: label.clone(),
        },
    );
    executable.templates.insert(
        TemplateId(0),
        PlanTemplate::from(TemplateDef {
            view: VIEW,
            root: TemplateNode::Element {
                tag: "button".into(),
                attributes: PlanTable::new(),
                children: vec![TemplateNode::Hole { hole: HoleId(0) }],
                events: PlanTable::from([(
                    "click".into(),
                    EventBinding {
                        target: EventBindingTarget::Handler { handler: HANDLER },
                        argument_row_type: ROW,
                        arguments: PlanTable::from([(
                            FIELD,
                            EventArgument::Column { field: FIELD },
                        )]),
                        lookups: vec![],
                        session_reads: PlanKeys::from([use_field()]),
                        prediction: Prediction::Predict {
                            holes: PlanKeys::from([HoleId(0)]),
                        },
                    },
                )]),
            },
            holes: PlanTable::from([(
                HoleId(0),
                Hole {
                    field: FIELD,
                    ty: TypeId(3),
                    sink: SinkClass::Text,
                },
            )]),
        }),
    );
    executable.sub_plans.insert(
        SubPlanUseId(0),
        SubPlanUse {
            site: SITE,
            target: SubPlanTarget::Reference {
                interface: InterfaceId(0),
            },
            bindings: PlanTable::from([(InputId(1), Binding::Column { field: FIELD })]),
            mode: SubPlanMode::PerRow { query: QUERY },
        },
    );
    let atom = |kind, value: &'static str| PolicyAtom {
        kind,
        parameters: vec![AtomParameter::Principal {
            value: value.into(),
        }],
        guards: PlanTable::from([(0, AtomParameter::Field { field: use_field() })]),
        evidence: PlanTable::new(),
    };
    executable.policies.insert(
        POLICY,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: PlanKeys::from([PolicyClause {
                    alternatives: PlanKeys::from([atom(0, "first"), atom(0, "second")]),
                }]),
            },
            integrity: IntegrityExpr::Atom {
                atom: atom(1, "source"),
            },
            authorship: Some(atom(0, "author")),
            represented_principal: Some(atom(0, "subject")),
            authorized_writers: None,
        },
    );
    executable.labels.insert(
        LabelTarget::ElementExistence {
            query: QUERY,
            node: NodeId(2),
        },
        label.clone(),
    );
    executable.interface.outputs.insert(
        VIEW,
        ExportOutput {
            name: export_name(),
            row_type: ROW,
            fields: PlanTable::from([(
                ExportFieldId(0),
                ExportField {
                    name: export_name(),
                    field: FIELD,
                    ty: typed(6),
                },
            )]),
            label,
        },
    );
    executable.interface.queries.insert(
        ExportQueryId(0),
        ExportQuery {
            name: export_name(),
            query: QUERY,
            parameters: vec![parameter],
            row_type: ROW,
            work: work.clone(),
        },
    );
    executable.interface.verbs.insert(
        VerbId(0),
        ExportVerb {
            name: export_name(),
            handler: HANDLER,
            argument_row_type: ROW,
            result: TypeId(0),
            effects,
            caller_requirements: Some(POLICY),
            work,
        },
    );
    executable.interface.requires.insert(
        InterfaceId(0),
        MinimumInterface {
            inputs: PlanTable::new(),
            outputs: PlanTable::from([(
                ExportFieldId(0),
                ContractField {
                    name: export_name(),
                    ty: typed(11),
                },
            )]),
            queries: PlanTable::new(),
            verbs: PlanTable::new(),
            allow_skip: false,
        },
    );
    if seed.is_multiple_of(2) {
        plan.debug = Some(debug_info());
    }
    plan
}

#[test]
fn generated_plans_round_trip_each_section() {
    for seed in 0..64 {
        let plan = generated_plan(seed);
        let bytes = encode_plan(&plan).unwrap();
        assert_eq!(encode_plan(&plan).unwrap(), bytes);
        let decoded = decode_plan(&bytes).unwrap();
        assert_eq!(decoded, plan);
        assert_eq!(encode_plan(&decoded).unwrap(), bytes);
        let executable = encode_executable(&plan.executable).unwrap();
        assert!(bytes.starts_with(&executable));
        assert_eq!(decode_executable(&executable).unwrap(), plan.executable);
    }
}

#[test]
fn collection_defaults_have_one_optional_encoding() {
    let mut plan = generated_plan(0).executable;
    let prefix = encode_executable(&plan).unwrap();
    plan.interface.collection_defaults.insert(
        RelationId(3),
        CollectionDefault {
            input: InputId(4),
            rows: vec![Literal::Record {
                fields: vec![LiteralField {
                    field: 5,
                    value: Literal::Bool { value: true },
                }],
            }],
        },
    );
    let bytes = encode_executable(&plan).unwrap();
    assert_eq!(
        bytes.strip_prefix(prefix.as_slice()),
        Some(&[0xf5, 1, 3, 4, 1, 12, 1, 5, 1, 1][..])
    );
    assert_eq!(decode_executable(&bytes).unwrap(), plan);
    assert!(decode_executable(&[prefix.as_slice(), &[0xf5, 0]].concat()).is_err());
}

#[test]
fn opened_handlers_encode_independently_of_owner_authority() {
    let mut plan = generated_plan(0).executable;
    let prefix = encode_executable(&plan).unwrap();
    plan.interface.opened_handlers.insert(HANDLER);
    let opened = encode_executable(&plan).unwrap();
    assert_eq!(
        opened.strip_prefix(prefix.as_slice()),
        Some(&[0xf6, 1, 0][..])
    );
    assert_eq!(decode_executable(&opened).unwrap(), plan);
    plan.interface.owner_handlers.insert(HandlerId(1));
    let both = encode_executable(&plan).unwrap();
    assert_eq!(
        both.strip_prefix(prefix.as_slice()),
        Some(&[0xf8, 1, 1, 0xf6, 1, 0][..])
    );
    assert_eq!(decode_executable(&both).unwrap(), plan);
}

#[test]
fn sender_requirements_have_one_canonical_encoding_and_bind_the_plan_hash() {
    let mut plan = generated_plan(0);
    let writer = encode_executable(&plan.executable).unwrap();
    let hash = plan_hash(&plan).unwrap();
    assert!(
        decode_executable(&writer)
            .unwrap()
            .interface
            .sender_handlers
            .is_empty()
    );
    plan.executable.interface.sender_handlers.insert(HANDLER);
    let sender = encode_executable(&plan.executable).unwrap();
    assert_eq!(
        sender.strip_prefix(writer.as_slice()),
        Some(&[0xfd, 1, 0][..])
    );
    assert_ne!(plan_hash(&plan).unwrap(), hash);
    assert_eq!(decode_executable(&sender).unwrap(), plan.executable);
    assert_eq!(decode_plan(&encode_plan(&plan).unwrap()).unwrap(), plan);

    let mut noncanonical = writer.clone();
    noncanonical.extend([0xfd, 0]);
    assert_eq!(
        decode_executable(&noncanonical),
        Err(CodecError::InvalidInteger)
    );
    let mut duplicate = writer;
    duplicate.extend([0xfd, 2, 0, 0]);
    assert_eq!(decode_executable(&duplicate), Err(CodecError::UnorderedKey));
}

#[test]
fn derived_operators_and_output_traces_encode_permanent_sites() {
    let site = SiteId(std::array::from_fn(|i| 0xa0 + i as u8));
    let key = FunctionId(1);
    for (operator, identity, operator_prefix, trace_prefix) in [
        (
            Operator::Join {
                left: edge(0),
                right: edge(1),
                on: vec![],
                kind: JoinKind::Inner,
                site,
            },
            ElementIdentity::Join {
                left: NodeId(0),
                right: NodeId(1),
                site,
            },
            &[5, 0, 7, 1, 7, 0, 0][..],
            &[2, 0, 1][..],
        ),
        (
            Operator::Group {
                from: edge(1),
                key,
                aggregates: PlanTable::new(),
                site,
            },
            ElementIdentity::Group { key, site },
            &[6, 1, 7, 1, 0],
            &[3, 1],
        ),
        (
            Operator::Distinct {
                from: edge(1),
                key,
                site,
            },
            ElementIdentity::Distinct { key, site },
            &[13, 1, 7, 1],
            &[4, 1],
        ),
        (
            Operator::Map {
                from: edge(1),
                function: FunctionId(0),
                sub_key: Some(SubKey { key, site }),
            },
            ElementIdentity::SubKey {
                from: NodeId(1),
                key,
                site,
            },
            &[4, 1, 7, 0, 1, 1],
            &[5, 1, 1],
        ),
    ] {
        let mut plan = generated_plan(1);
        let query = plan.executable.queries.get_mut(&QUERY).unwrap();
        query.nodes[2].operator = operator;
        query.identity = identity;

        let bytes = encode_plan(&plan).unwrap();
        for prefix in [operator_prefix, trace_prefix] {
            let expected = [prefix, site.0.as_slice()].concat();
            assert!(
                bytes
                    .windows(expected.len())
                    .any(|window| window == expected)
            );
        }
        assert_eq!(decode_plan(&bytes).unwrap(), plan);
    }
}

#[test]
fn cloned_templates_can_be_edited_independently() {
    let plan = generated_plan(1);
    let original = encode_plan(&plan).unwrap();
    let mut edited = plan.clone();
    let template = edited.executable.templates.get_mut(&TemplateId(0)).unwrap();
    template.root = TemplateNode::Fragment {
        children: Vec::new(),
    };
    assert_ne!(encode_plan(&edited).unwrap(), original);
    assert_eq!(encode_plan(&plan).unwrap(), original);
}

#[test]
fn template_events_encode_local_handlers_and_passed_references() {
    let verb = InputId(130);
    let writable_column = FieldId(3);
    let mut plan = generated_plan(1);
    let verb_type = TypeId(plan.executable.types.len() as u32);
    plan.executable.types.push(TypeDef::Reference {
        kind: RefKind::Verb {
            signature: TypeId(8),
        },
    });
    plan.executable.inputs.insert(
        verb,
        InputDef {
            wish: None,
            scope: None,
            ty: verb_type,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
        },
    );
    let TypeDef::Row { fields } = &mut plan.executable.types[ROW.0 as usize] else {
        panic!("expected a row");
    };
    fields.insert(writable_column, typed(9));

    for (target, prefix) in [
        (
            EventBindingTarget::Handler { handler: HANDLER },
            &[0, 0][..],
        ),
        (
            EventBindingTarget::VerbRef {
                reference: Binding::Input { input: verb },
            },
            &[1, 0, 130, 1],
        ),
        (
            EventBindingTarget::FieldRef {
                reference: Binding::Column {
                    field: writable_column,
                },
            },
            &[2, 4, 3],
        ),
    ] {
        let template = plan.executable.templates.get_mut(&TemplateId(0)).unwrap();
        let TemplateNode::Element { events, .. } = &mut template.root else {
            panic!("expected an element");
        };
        events.values_mut().next().unwrap().target = target;
        let bytes = encode_plan(&plan).unwrap();
        let expected = [b"\x05click".as_slice(), prefix, &[ROW.0 as u8]].concat();
        assert!(
            bytes
                .windows(expected.len())
                .any(|window| window == expected)
        );
        assert_eq!(decode_plan(&bytes).unwrap(), plan);
    }
}

// The server follows a provider's changes only for plans that read one.
#[test]
fn a_plan_that_only_queries_an_instance_reads_its_exports() {
    let interface = InterfaceId(0);
    let mut plan = generated_plan(0).executable;
    let ExportQuery {
        name, parameters, ..
    } = plan.interface.queries[&ExportQueryId(0)].clone();
    let operation = LibraryOpId::member(LibraryOpId::MEMBER_QUERY, ROW, ExportFieldId(0)).unwrap();
    plan.functions[1].body.instructions.push(Instruction {
        result: Some(TypeId(6)),
        operation: Operation::Library {
            op: operation,
            arguments: vec![ValueId(0)],
            regex: None,
        },
    });
    let mut reads = |outputs: bool, parameters: Option<Vec<Parameter>>| {
        let contract = plan.interface.requires.get_mut(&interface).unwrap();
        if !outputs {
            contract.outputs.clear();
        }
        contract.queries.clear();
        if let Some(parameters) = parameters {
            contract.queries.insert(
                ExportQueryId(0),
                ContractQuery {
                    name: name.clone(),
                    parameters,
                    row_type: TypeId(6),
                },
            );
        }
        plan.reads_member_exports()
    };
    assert!(reads(true, None));
    assert!(!reads(false, None));
    // A web presentation is a query without a caller argument.
    assert!(!reads(false, Some(vec![])));
    assert!(reads(false, Some(parameters)));

    plan.functions[1].body.instructions.pop();
    assert!(!plan.reads_member_exports());
}

// The server evaluates a page that shows a value of another instance. A page
// that only refers to one, or reads one in a handler, stays with its reader.
#[test]
fn a_view_shows_the_exports_that_it_reaches() {
    const OTHER: ViewId = ViewId(900);
    let mut plan = generated_plan(0).executable;
    let read = LibraryOpId::member(LibraryOpId::MEMBER_VALUE, ROW, ExportFieldId(0)).unwrap();
    let reader = FunctionId(plan.functions.len() as u32);
    let caller = FunctionId(reader.0 + 1);
    let mut function = plan.functions[1].clone();
    function.calls.clear();
    function.effects = Default::default();
    plan.functions.push(function.clone());
    plan.functions.push(function);
    plan.functions[reader.0 as usize]
        .body
        .instructions
        .push(Instruction {
            result: Some(TypeId(6)),
            operation: Operation::Library {
                op: read,
                arguments: vec![ValueId(0)],
                regex: None,
            },
        });
    assert!(plan.reads_member_exports());
    let shown = |plan: &ExecutablePlan| plan.shows_member_exports([VIEW]);
    // A handler can be the only function that reads the instance.
    assert!(!shown(&plan));

    // The view's query calls the function, also through another one.
    let sort = |function| QueryNode {
        row_type: ROW,
        operator: Operator::Sort {
            from: edge(2),
            compare: function,
        },
    };
    for direct in [true, false] {
        let mut plan = plan.clone();
        plan.functions[caller.0 as usize].calls.insert(reader);
        let node = sort(if direct { reader } else { caller });
        plan.queries.get_mut(&QUERY).unwrap().nodes.push(node);
        assert!(shown(&plan));
        assert!(!plan.shows_member_exports([]));
        plan.interface.requires.clear();
        assert!(!shown(&plan));
    }

    // Another query does, which the view reads through a function or a view.
    let other = QueryId(900);
    let mut query = plan.queries[&QUERY].clone();
    query.nodes.push(sort(reader));
    plan.queries.insert(other, query);
    let mut through = plan.clone();
    let reads = &mut through.functions[caller.0 as usize].effects.reads;
    reads.queries.insert(other);
    through
        .queries
        .get_mut(&QUERY)
        .unwrap()
        .nodes
        .push(sort(caller));
    assert!(shown(&through));
    let mut view = plan.views[&VIEW].clone();
    view.query = other;
    // Two views can read each other in an unverified plan.
    view.inputs.insert(ViewInput::View { view: VIEW });
    plan.views.insert(OTHER, view);
    assert!(!shown(&plan));
    let input = ViewInput::View { view: OTHER };
    plan.views.get_mut(&VIEW).unwrap().inputs.insert(input);
    assert!(shown(&plan));
}

// Such a value shows no export, but it needs the instance all the same.
#[test]
fn a_view_that_asks_whether_an_instance_can_be_drawn_reads_through_the_reference() {
    let mut plan = generated_plan(0).executable;
    let reader = FunctionId(plan.functions.len() as u32);
    let mut function = plan.functions[1].clone();
    function.calls.clear();
    function.effects = Default::default();
    plan.functions.push(function);
    let node = QueryNode {
        row_type: ROW,
        operator: Operator::Sort {
            from: edge(2),
            compare: reader,
        },
    };
    plan.queries.get_mut(&QUERY).unwrap().nodes.push(node);
    assert!(!plan.reads_through_references([VIEW], |_| false));
    for kind in [
        LibraryOpId::MEMBER_VERSION,
        LibraryOpId::VIEW_UNAVAILABLE,
        LibraryOpId::MEMBER_VIEW,
    ] {
        let mut plan = plan.clone();
        let op = LibraryOpId::member(kind, ROW, ExportFieldId(0)).unwrap();
        let read = Instruction {
            result: Some(TypeId(6)),
            operation: Operation::Library {
                op,
                arguments: vec![ValueId(0)],
                regex: None,
            },
        };
        let body = &mut plan.functions[reader.0 as usize].body;
        body.instructions.push(read);
        assert!(plan.reads_through_references([VIEW], |_| false));
        assert!(!plan.reads_through_references([], |_| false));
        assert!(!plan.shows_member_exports([VIEW]));
    }
}

// A part gets the exports of an instance that its page passes as inputs.
#[test]
fn a_view_shows_the_exports_that_its_page_passes() {
    let mut plan = generated_plan(0).executable;
    let [instance, title] = [InputId(900), InputId(901)];
    let member = MemberInput {
        instance,
        export: ExportFieldId(0),
    };
    plan.interface.member_inputs.insert(title, member);
    let mut shown = |input| {
        let query = plan.queries.get_mut(&QUERY).unwrap();
        query.inputs.insert(ViewInput::Binding { input });
        // The plan of an entry does not say which inputs these are.
        let held = std::mem::take(&mut plan.interface.member_inputs);
        let reads = plan.reads_through_references([VIEW], |input| held.contains_key(input));
        plan.interface.member_inputs = held;
        (plan.shows_member_exports([VIEW]), reads)
    };
    // A link reads only the instance.
    assert_eq!(shown(instance), (false, false));
    assert_eq!(shown(title), (true, true));
}

/// The first type a test appends to the generated plan.
const ADDED: TypeId = TypeId(12);

fn instance_type(interface: u32) -> TypeDef {
    TypeDef::Reference {
        kind: RefKind::Instance {
            interface: InterfaceId(interface),
        },
    }
}

#[test]
fn an_instance_is_found_at_any_depth_of_a_type() {
    type Wrap = fn(TypeId) -> TypeDef;
    let wrappers: [Wrap; 9] = [
        |ty| TypeDef::Row {
            fields: PlanTable::from([(FIELD, typed(3)), (FieldId(2), typed(ty.0))]),
        },
        |ty| TypeDef::Record {
            fields: PlanTable::from([(0, typed(3)), (1, typed(ty.0))]),
        },
        |element| TypeDef::Array { element },
        |element| TypeDef::Set { element },
        |key| TypeDef::Map {
            key,
            value: TypeId(3),
        },
        |value| TypeDef::Map {
            key: TypeId(3),
            value,
        },
        |value| TypeDef::Optional { value },
        |value| TypeDef::Available { value },
        |ty| TypeDef::Union {
            cases: PlanTable::from([(0, TypeId(0)), (1, ty)]),
        },
    ];
    for (i, wrap) in wrappers.into_iter().enumerate() {
        let mut plan = generated_plan(0).executable;
        let array = TypeDef::Array { element: ADDED };
        plan.types
            .extend([instance_type(1), array, wrap(TypeId(13)), wrap(TypeId(3))]);
        let holds = |ty, interface: Option<u32>| {
            plan.holds_instance(TypeId(ty), interface.map(InterfaceId))
        };
        assert!(holds(14, None), "{i}");
        assert!(holds(14, Some(1)), "{i}");
        assert!(!holds(14, Some(0)), "{i}");
        assert!(!holds(15, None), "{i}");
    }

    // A type can contain itself.
    let mut plan = generated_plan(0).executable;
    plan.types.push(TypeDef::Array { element: ADDED });
    assert!(!plan.holds_instance(ADDED, None));
}

// DATA-32. A creating handler can write only values that hold no reference.
#[test]
fn a_type_is_data_unless_it_holds_a_reference_at_some_depth() {
    type Wrap = fn(TypeId) -> TypeDef;
    let wrappers: [Wrap; 7] = [
        |ty| TypeDef::Record {
            fields: PlanTable::from([(0, typed(3)), (1, typed(ty.0))]),
        },
        |element| TypeDef::Array { element },
        |element| TypeDef::Set { element },
        |value| TypeDef::Optional { value },
        |key| TypeDef::Map {
            key,
            value: TypeId(3),
        },
        |value| TypeDef::Map {
            key: TypeId(3),
            value,
        },
        |ty| TypeDef::Union {
            cases: PlanTable::from([(0, TypeId(3)), (1, ty)]),
        },
    ];
    for (i, wrap) in wrappers.into_iter().enumerate() {
        let mut plan = generated_plan(0).executable;
        plan.types.extend([
            TypeDef::String,
            wrap(ADDED),
            instance_type(1),
            wrap(TypeId(14)),
        ]);
        assert!(plan.is_data(TypeId(13)), "{i}");
        assert!(!plan.is_data(TypeId(15)), "{i}");
    }

    for (scalar, data) in [
        (TypeDef::Decimal { scale: 2 }, true),
        (TypeDef::Time, true),
        (TypeDef::Date, true),
        (TypeDef::Null, true),
        (TypeDef::Blob, false),
        (TypeDef::Opaque, false),
    ] {
        let mut plan = generated_plan(0).executable;
        plan.types.push(scalar.clone());
        assert_eq!(plan.is_data(ADDED), data, "{scalar:?}");
    }

    // A type can contain itself, and an unknown type is not data.
    let mut plan = generated_plan(0).executable;
    plan.types.push(TypeDef::Array { element: ADDED });
    assert!(plan.is_data(ADDED));
    assert!(!plan.is_data(TypeId(99)));
}

// LABEL-129. A press leaves its evidence in a field that can hold a text.
#[test]
fn a_type_is_a_text_if_one_of_its_values_is() {
    let is_text = |ty: TypeDef| {
        let mut plan = generated_plan(0).executable;
        plan.types.extend([TypeDef::String, ty]);
        plan.is_text(TypeId(13))
    };
    let number = TypeId(2);
    let or_text = |other| TypeDef::Union {
        cases: PlanTable::from([(0, other), (1, ADDED)]),
    };
    assert!(is_text(TypeDef::String));
    assert!(is_text(TypeDef::Optional { value: ADDED }));
    assert!(is_text(or_text(number)));
    assert!(!is_text(TypeDef::Array { element: ADDED }));
    // A type can contain itself, and an unknown type is no text.
    assert!(!is_text(TypeDef::Optional { value: TypeId(13) }));
    assert!(!is_text(TypeDef::Optional { value: TypeId(99) }));
}

// DATA-82. A page names an editor by the template and the hole of its value.
#[test]
fn a_shared_editor_is_found_by_the_template_and_the_hole_of_its_value() {
    let mut plan = generated_plan(0).executable;
    let [main, part, unlisted] = [0, 1, 2].map(TemplateId);
    let template = plan.templates[&main].clone();
    plan.templates.insert(part, template.clone());
    plan.templates.insert(unlisted, template);
    let editor = |hole, input| PlanMap::from([(HoleId(hole), InputId(input))]);
    plan.interface.text_editors.insert(VIEW, editor(0, 4));
    plan.interface.region_editors.insert(part, editor(1, 5));

    let all: Vec<_> = plan.shared_editors().collect();
    let expected = [(main, HoleId(0), InputId(4)), (part, HoleId(1), InputId(5))];
    assert_eq!(all, expected);
    for (template, hole, input) in expected {
        assert_eq!(plan.shared_editor(template, hole), Some(input));
    }
    // An editor of the view belongs to the template of the view alone.
    for (template, hole) in [(main, 1), (part, 0), (unlisted, 0), (TemplateId(9), 0)] {
        assert_eq!(plan.shared_editor(template, HoleId(hole)), None);
    }

    plan.interface.text_editors.clear();
    assert_eq!(plan.shared_editor(main, HoleId(0)), None);
}

// DATA-32, LANG-59. An instance keeps a list that has a default. It takes any
// other list as a reference to the rows of a collection.
#[test]
fn a_list_input_names_the_row_type_of_its_collection() {
    let mut plan = generated_plan(0).executable;
    let (rows, collection) = (TypeId(13), TypeId(14));
    plan.types.extend([
        TypeDef::Reference {
            kind: RefKind::RowRef { row_type: ROW },
        },
        TypeDef::Array { element: ADDED },
        TypeDef::Reference {
            kind: RefKind::Collection { row_type: ROW },
        },
        TypeDef::Array {
            element: collection,
        },
    ]);
    assert_eq!(plan.row_list(rows), Some(ROW));
    assert_eq!(plan.row_list(collection), Some(ROW));
    for other in [ADDED, TypeId(15), ROW, TypeId(99)] {
        assert_eq!(plan.row_list(other), None, "{other:?}");
    }

    let input = *plan.inputs.keys().next().unwrap();
    let mut list = |ty, default| {
        let slot = plan.inputs.get_mut(&input).unwrap();
        slot.ty = ty;
        slot.default = default;
        plan.list_input(input)
    };
    assert_eq!(list(rows, Some(ConstantId(0))), Some(ROW));
    assert_eq!(list(rows, None), None);
    assert_eq!(list(collection, None), Some(ROW));
    assert_eq!(list(ROW, None), None);
    assert_eq!(plan.list_input(InputId(99)), None);
}

/// A plan that reads one member of an instance only through a window.
fn windowed() -> ExecutablePlan {
    let mut plan = generated_plan(0).executable;
    plan.types.push(instance_type(0));
    read_member(&mut plan, LibraryOpId::MEMBER_WINDOW, 0);
    plan
}

fn read_member(plan: &mut ExecutablePlan, kind: u8, field: u32) {
    plan.functions[1].body.instructions.push(Instruction {
        result: Some(TypeId(6)),
        operation: Operation::Library {
            op: LibraryOpId::member(kind, ADDED, ExportFieldId(field)).unwrap(),
            arguments: vec![ValueId(0)],
            regex: None,
        },
    });
}

fn window_only(plan: &ExecutablePlan) -> bool {
    plan.window_only(InterfaceId(0), ExportFieldId(0))
}

// The server sends a consumer no complete list for a member it reads only
// through windows. Any other use of the member needs the list.
#[test]
fn a_member_read_another_way_needs_more_than_its_window() {
    assert!(!window_only(&generated_plan(0).executable));
    let contract = typed(11).ty;

    type Change = fn(&mut ExecutablePlan);
    let unrelated: [Change; 4] = [
        |_| {},
        |plan| read_member(plan, LibraryOpId::MEMBER_VALUE, 1),
        |plan| {
            plan.functions[0].body.instructions.push(Instruction {
                result: Some(TypeId(6)),
                operation: Operation::Library {
                    op: LibraryOpId::UNAVAILABLE,
                    arguments: vec![ValueId(0)],
                    regex: None,
                },
            });
        },
        |plan| {
            let query = plan.queries.get_mut(&QUERY).unwrap();
            query.parameters[0].ty = TypeId(11);
        },
    ];
    for (i, change) in unrelated.into_iter().enumerate() {
        let mut plan = windowed();
        change(&mut plan);
        assert!(window_only(&plan), "{i}");
    }

    let complete: [Change; 6] = [
        |plan| read_member(plan, LibraryOpId::MEMBER_VALUE, 0),
        |plan| read_member(plan, LibraryOpId::MEMBER_UNAVAILABLE, 0),
        |plan| read_member(plan, LibraryOpId::MEMBER_SYNCING, 0),
        |plan| {
            let query = plan.queries.get_mut(&QUERY).unwrap();
            query.nodes[0].operator = Operator::Input {
                input: InputId(2),
                arguments: PlanTable::new(),
            };
        },
        |plan| {
            let query = plan.queries.get_mut(&QUERY).unwrap();
            query.parameters[0].ty = TypeId(11);
            query.parameters[0].source = ParameterSource::Input { input: InputId(2) };
        },
        |plan| {
            let handler = plan.handlers.get_mut(&HANDLER).unwrap();
            handler.state = PlanTable::from([(ParameterId(1), InputId(2))]);
        },
    ];
    for (i, change) in complete.into_iter().enumerate() {
        let mut plan = windowed();
        let input = InputDef {
            ty: contract,
            ..plan.inputs[&InputId(1)].clone()
        };
        plan.inputs.insert(InputId(2), input);
        assert!(window_only(&plan), "{i}");
        change(&mut plan);
        assert!(!window_only(&plan), "{i}");
    }
}

// A child that receives the instance can read any member of it.
#[test]
fn a_member_needs_more_than_its_window_when_a_child_receives_the_instance() {
    type Change = fn(&mut ExecutablePlan);
    let row: Change = |plan| {
        plan.types[ROW.0 as usize] = TypeDef::Row {
            fields: PlanTable::from([(FIELD, typed(ADDED.0)), (FieldId(2), typed(5))]),
        };
    };
    let bindings: [(Binding, Change); 6] = [
        (Binding::Input { input: InputId(1) }, |plan| {
            plan.inputs.get_mut(&InputId(1)).unwrap().ty = ADDED;
        }),
        (
            Binding::Compute {
                function: FunctionId(0),
            },
            |plan| {
                plan.types[8] = TypeDef::Signature {
                    parameters: vec![ROW],
                    result: ADDED,
                };
            },
        ),
        (
            Binding::Query {
                query: QUERY,
                captured: PlanMap::new(),
            },
            row,
        ),
        (Binding::Collection { relation: RELATION }, |plan| {
            let relation = plan.relations.get_mut(&RELATION).unwrap();
            relation.fields.get_mut(&FIELD).unwrap().ty = typed(ADDED.0);
        }),
        (Binding::Column { field: FIELD }, row),
        (
            Binding::FieldRef {
                row: FieldId(2),
                field: FIELD,
            },
            row,
        ),
    ];
    for (binding, change) in bindings {
        let bound = PlanTable::from([(InputId(1), binding)]);
        let mut per_row = windowed();
        per_row
            .sub_plans
            .get_mut(&SubPlanUseId(0))
            .unwrap()
            .bindings = bound.clone();

        let mut nested = windowed();
        nested.sub_plans.get_mut(&SubPlanUseId(0)).unwrap().bindings = PlanTable::new();
        nested.templates.insert(
            TemplateId(1),
            PlanTemplate::from(TemplateDef {
                view: VIEW,
                root: TemplateNode::Fragment {
                    children: vec![TemplateNode::Component {
                        component: "cf-card".into(),
                        properties: PlanTable::new(),
                        events: PlanTable::new(),
                        children: vec![TemplateNode::Application {
                            sub_plan: SubPlanUseId(0),
                            bindings: bound.clone(),
                        }],
                    }],
                },
                holes: PlanTable::new(),
            }),
        );
        for mut plan in [per_row, nested] {
            assert!(window_only(&plan), "{bound:?}");
            change(&mut plan);
            assert!(!window_only(&plan), "{bound:?}");
        }
    }

    let mut plan = windowed();
    plan.sub_plans.get_mut(&SubPlanUseId(0)).unwrap().bindings = PlanTable::from([(
        InputId(1),
        Binding::Constant {
            constant: ConstantId(0),
        },
    )]);
    row(&mut plan);
    assert!(window_only(&plan));
}

#[test]
fn a_projection_names_the_function_whose_results_its_rows_share() {
    let shared = |field| QueryArgument::Shared {
        function: FunctionId(1),
        field,
    };
    let arguments = vec![
        QueryArgument::Constant { id: ConstantId(0) },
        QueryArgument::Parameter { id: ParameterId(2) },
        shared(0),
        shared(1),
    ];
    let (fixed, values) = QueryArgument::split_shared(&arguments);
    assert_eq!((fixed, values), arguments.split_at(2));
    assert_eq!(QueryArgument::shared_function(values), Some(FunctionId(1)));
    assert_eq!(
        QueryArgument::shared_function(&arguments),
        Some(FunctionId(1))
    );
    assert_eq!(QueryArgument::split_shared(fixed), (fixed, &[][..]));
    assert_eq!(QueryArgument::shared_function(fixed), None);

    let mut plan = generated_plan(0).executable;
    let query = plan.queries.get_mut(&QUERY).unwrap();
    query.nodes.push(QueryNode {
        row_type: ROW,
        operator: Operator::Project {
            from: edge(0),
            sources: vec![],
            arguments,
            function: FunctionId(0),
            filter: false,
            first: false,
        },
    });
    let bytes = encode_executable(&plan).unwrap();
    assert_eq!(decode_executable(&bytes).unwrap(), plan);

    // What the shared function reads is a dependency of the query.
    let functions = plan.queries[&QUERY].dependencies(&plan).functions;
    assert!(functions.contains(&FunctionId(0)));
    assert!(functions.contains(&FunctionId(1)));
}

#[test]
fn a_function_reads_nothing_only_if_every_part_of_its_summary_is_empty() {
    let function = FunctionId(0);
    let mut plan = generated_plan(0).executable;
    assert!(!plan.reads_nothing(function));
    plan.functions[0].effects.reads = ReadSummary::default();
    assert!(plan.reads_nothing(function));
    plan.functions[0].effects.reads.through_parameters =
        PlanTable::from([(ParameterId(0), PlanKeys::from([FIELD]))]);
    assert!(!plan.reads_nothing(function));
    assert!(!plan.reads_nothing(FunctionId(u32::MAX)));
}

#[test]
fn member_operations_name_their_kind_contract_and_field() {
    for kind in LibraryOpId::MEMBER_VALUE..=LibraryOpId::MEMBER_SYNCING {
        let operation = LibraryOpId::member(kind, TypeId(3), ExportFieldId(4095)).unwrap();
        assert_eq!(
            operation.member_parts(),
            Some((kind, TypeId(3), ExportFieldId(4095)))
        );
    }
    for (kind, interface, field) in [
        (LibraryOpId::MEMBER_SYNCING + 1, 0, 0),
        (LibraryOpId::MEMBER_WINDOW, 4096, 0),
        (LibraryOpId::MEMBER_WINDOW, 0, 4096),
    ] {
        assert_eq!(
            LibraryOpId::member(kind, TypeId(interface), ExportFieldId(field)),
            None
        );
    }
    assert_eq!(LibraryOpId::VIEWER_MEMBERS.member_parts(), None);
}

#[test]
fn plan_hash_excludes_the_entire_debug_frame() {
    let mut plan = generated_plan(0);
    let original_hash = plan_hash(&plan).unwrap();
    let original_bytes = encode_plan(&plan).unwrap();
    let debug = plan.debug.as_mut().unwrap();
    debug.files[0] = "elsewhere.ts".into();
    debug.spans[0].start = 13;
    debug.diagnostics[0].message = "Other diagnostic".into();
    debug.author_names.clear();
    debug.influences.clear();
    debug.compiler_version = "2.0".into();
    let revised_bytes = encode_plan(&plan).unwrap();
    assert_ne!(revised_bytes, original_bytes);
    assert_ne!(
        revised_bytes[revised_bytes.len() - 32..],
        original_bytes[original_bytes.len() - 32..]
    );
    assert_eq!(plan_hash(&plan).unwrap(), original_hash);
    plan.debug = None;
    assert_eq!(plan_hash(&plan).unwrap(), original_hash);
}

#[test]
fn plan_hash_changes_when_an_executable_section_changes() {
    let plan = generated_plan(0);
    let original = plan_hash(&plan).unwrap();
    let mutations: [fn(&mut ExecutablePlan); 16] = [
        |p| p.header.language_version += 1,
        |p| p.types.push(TypeDef::Unit),
        |p| p.relations.get_mut(&RELATION).unwrap().allow_skip = false,
        |p| p.inputs.clear(),
        |p| p.queries.get_mut(&QUERY).unwrap().output.row_type = TypeId(2),
        |p| p.views.get_mut(&VIEW).unwrap().demand = Demand::Cold,
        |p| {
            p.constants.pop();
        },
        |p| {
            p.functions[0].body.instructions[0].operation = Operation::Constant {
                constant: ConstantId(0),
            }
        },
        |p| {
            p.handlers
                .get_mut(&HANDLER)
                .unwrap()
                .effects
                .context
                .remove(&ContextValue::Time);
        },
        |p| p.rules.clear(),
        |p| p.effects.get_mut(&EFFECT).unwrap().repeatable = true,
        |p| p.templates.clear(),
        |p| p.sub_plans.clear(),
        |p| p.policies.get_mut(&POLICY).unwrap().authorship = None,
        |p| p.labels.clear(),
        |p| p.interface.verbs.clear(),
    ];
    for (index, mutate) in mutations.iter().enumerate() {
        let mut changed = plan.clone();
        mutate(&mut changed.executable);
        assert_ne!(plan_hash(&changed).unwrap(), original, "section {index}");
    }
}

#[test]
fn rejects_truncation_trailing_bytes_unknown_tags_and_padded_integers() {
    let mut plan = generated_plan(0);
    let mut bytes = encode_plan(&plan).unwrap();
    for end in 0..bytes.len() {
        assert!(
            decode_plan(&bytes[..end]).is_err(),
            "prefix of length {end}"
        );
    }
    bytes.push(0);
    assert_eq!(decode_plan(&bytes), Err(CodecError::TrailingBytes));

    plan.debug = None;
    let mut bytes = encode_plan(&plan).unwrap();
    *bytes.last_mut().unwrap() = 2;
    assert_eq!(
        decode_plan(&bytes),
        Err(CodecError::UnknownTag(codec::detail(2)))
    );

    bytes.splice(5..6, [0x81, 0x00]);
    assert_eq!(decode_plan(&bytes), Err(CodecError::InvalidInteger));

    let mut bytes = encode_plan(&plan).unwrap();
    bytes[5] = 2;
    assert_eq!(decode_plan(&bytes), Err(CodecError::UnsupportedFormat));
}

#[test]
fn debug_hash_binds_the_attachment_to_the_executable() {
    let mut bytes = encode_plan(&generated_plan(0)).unwrap();
    bytes[6] = 2;
    assert_eq!(decode_plan(&bytes), Err(CodecError::InvalidDebugHash));

    let mut bytes = encode_plan(&generated_plan(0)).unwrap();
    let last = bytes.last_mut().unwrap();
    *last ^= 1;
    assert_eq!(decode_plan(&bytes), Err(CodecError::InvalidDebugHash));
}

#[test]
fn rejects_noncanonical_sets_maps_and_over_limit_counts() {
    // IDs 256 and 255 sort in this order by the encoded bytes, unlike Rust Ord.
    let mut plan = empty_plan();
    plan.executable.interface.collection_reads.insert(
        HandlerId(0),
        PlanMap::from([
            (InputId(255), CollectionRead::Point),
            (InputId(256), CollectionRead::Set),
        ]),
    );
    let bytes = encode_plan(&plan).unwrap();
    let start = bytes.len() - 7;
    assert_eq!(&bytes[start..], &[128, 2, 2, 255, 1, 1, 0]);
    let decoded = decode_plan(&bytes).unwrap();
    let reads = &decoded.executable.interface.collection_reads[&HandlerId(0)];
    assert_eq!(reads[&InputId(255)], CollectionRead::Point);
    assert_eq!(reads[&InputId(256)], CollectionRead::Set);
    assert_eq!(encode_plan(&decoded).unwrap(), bytes);
    let mut reversed = bytes.clone();
    reversed[start..start + 6].rotate_left(3);
    assert_eq!(decode_plan(&reversed), Err(CodecError::UnorderedKey));
    let mut duplicate = bytes;
    duplicate[start + 3..start + 5].copy_from_slice(&[128, 2]);
    assert_eq!(decode_plan(&duplicate), Err(CodecError::UnorderedKey));

    plan.executable.interface.collection_reads.clear();
    plan.executable.interface.relation_work.insert(
        RELATION,
        WorkCounts {
            rows_returned: false,
            changes_since_read: false,
            relations_scanned: PlanKeys::from([RelationId(255), RelationId(256)]),
            reference_hops: 0,
            other_spaces: 0,
            first_result_round_trips: 1,
        },
    );
    let mut bytes = encode_plan(&plan).unwrap();
    let position = bytes
        .windows(5)
        .position(|window| window == [2, 128, 2, 255, 1])
        .unwrap();
    bytes[position + 1..position + 5].rotate_left(2);
    assert_eq!(decode_plan(&bytes), Err(CodecError::UnorderedKey));

    let mut bytes = encode_plan(&empty_plan()).unwrap();
    bytes.splice(71..72, [0x81, 0x80, 0x04]); // Types count of 65,537.
    assert_eq!(decode_plan(&bytes), Err(CodecError::LimitExceeded));
}

fn literal_plan(ty: TypeDef, value: Literal) -> Plan {
    let mut plan = empty_plan();
    plan.executable.types.push(ty);
    plan.executable.constants.push(Constant::Value {
        ty: TypeId(0),
        value,
    });
    plan
}

#[test]
fn optional_stored_fields_encode_undefined_and_reject_null_defaults() {
    let mut plan = empty_plan();
    plan.executable.types = vec![
        TypeDef::Bool,
        TypeDef::Optional { value: TypeId(0) },
        TypeDef::Row {
            fields: PlanTable::from([(FIELD, typed(1))]),
        },
    ];
    plan.executable.relations.insert(
        RELATION,
        RelationDef {
            row_type: TypeId(2),
            kind: RowKind::Record,
            scope: Scope::PerSpace,
            fields: PlanTable::from([(
                FIELD,
                FieldDef {
                    ty: typed(1),
                    nested_path: None,
                    storage: StorageClass::Packed,
                    default: Some(ConstantId(0)),
                    floor: None,
                    write_ceiling: None,
                },
            )]),
            owner_column: None,
            policies: RelationPolicies::default(),
            allow_skip: false,
            indexes: PlanTable::new(),
            source: RelationSource::Stored,
        },
    );
    let empty = encode_plan(&empty_plan()).unwrap();
    let mut prefix = empty[..71].to_vec();
    prefix.extend([
        3, 1, 15, 0, 16, 1, 1, 1, 0, 0, // Types
        1, 1, 2, 0, 0, 1, // Relation up to its one field
        1, 1, 0, 0, 0, 0, 1, 0, 0, 0, // Field with default constant 0
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // Remaining relation properties
        0, 0, 0, // Inputs, queries, views
        1, 0, 1, // One value constant of the optional type
    ]);

    for (value, literal) in [
        (Literal::None, &[15][..]),
        (
            Literal::Some {
                value: Box::new(Literal::Bool { value: false }),
            },
            &[16, 1, 0],
        ),
    ] {
        plan.executable.constants = vec![Constant::Value {
            ty: TypeId(1),
            value,
        }];
        let mut expected = prefix.clone();
        expected.extend(literal);
        expected.extend(&empty[77..]); // Functions through the debug flag.
        assert_eq!(encode_plan(&plan).unwrap(), expected);
        assert_eq!(decode_plan(&expected).unwrap(), plan);
    }

    for removed_literal in [&[18][..], &[16, 18]] {
        let mut bytes = prefix.clone();
        bytes.extend(removed_literal);
        bytes.extend(&empty[77..]);
        assert_eq!(
            decode_plan(&bytes),
            Err(CodecError::UnknownTag(codec::detail(18)))
        );
    }

    let mut bytes = encode_plan(&plan).unwrap();
    bytes[72] = 24; // A tag that no type has, inside the optional field type.
    assert_eq!(
        decode_plan(&bytes),
        Err(CodecError::UnknownTag(codec::detail(24)))
    );
}

#[test]
fn null_and_undefined_round_trip_as_distinct_values() {
    let mut plan = empty_plan();
    let null = TypeId(0);
    let string = TypeId(1);
    let optional = TypeId(2);
    let nullable = TypeId(3);
    let signature = TypeId(4);
    plan.executable.types = vec![
        TypeDef::Null,
        TypeDef::String,
        TypeDef::Optional { value: string },
        TypeDef::Union {
            cases: PlanTable::from([(0, null), (1, string)]),
        },
        TypeDef::Signature {
            parameters: vec![nullable],
            result: optional,
        },
    ];
    plan.executable.functions.push(Function {
        signature,
        kind: FunctionKind::Pure,
        locals: vec![null],
        body: Block {
            parameters: vec![nullable],
            result: Some(optional),
            instructions: vec![
                Instruction {
                    result: Some(null),
                    operation: Operation::Null,
                },
                Instruction {
                    result: Some(optional),
                    operation: Operation::OptionalNone,
                },
            ],
            exit: Exit::Return {
                value: Some(ValueId(2)),
            },
        },
        effects: EffectSummary::default(),
        calls: PlanKeys::new(),
        result_label: LabelExpr::Join { terms: vec![] },
    });

    let bytes = encode_plan(&plan).unwrap();
    assert_eq!(decode_plan(&bytes).unwrap(), plan);
    assert_eq!(&bytes[71..74], &[5, 25, 5]); // Five types, `null`, `string`.
    assert!(bytes.windows(6).any(|bytes| bytes == [1, 0, 94, 1, 2, 17]));
}

#[test]
fn record_literals_preserve_field_order_and_reject_duplicate_ids() {
    let record = |last_field| {
        literal_plan(
            TypeDef::Record {
                fields: PlanTable::from([(1, typed(1)), (2, typed(1)), (3, typed(1))]),
            },
            Literal::Record {
                fields: vec![
                    LiteralField {
                        field: 2,
                        value: Literal::Bool { value: true },
                    },
                    LiteralField {
                        field: 1,
                        value: Literal::Bool { value: false },
                    },
                    LiteralField {
                        field: last_field,
                        value: Literal::Bool { value: false },
                    },
                ],
            },
        )
    };
    let mut plan = record(3);
    plan.executable.types.push(TypeDef::Bool);
    let mut bytes = encode_plan(&plan).unwrap();
    let record_bytes = [12, 3, 2, 1, 1, 1, 1, 0, 3, 1, 0];
    let start = bytes
        .windows(record_bytes.len())
        .position(|window| window == record_bytes)
        .unwrap();
    assert_eq!(decode_plan(&bytes).unwrap(), plan);

    let mut duplicate = record(2);
    duplicate.executable.types.push(TypeDef::Bool);
    assert_eq!(
        encode_plan(&duplicate),
        Err(CodecError::DuplicateField(codec::detail(2)))
    );
    bytes[start + 8] = 2;
    assert_eq!(
        decode_plan(&bytes),
        Err(CodecError::DuplicateField(codec::detail(2)))
    );
}

#[test]
fn rejects_noncanonical_floats_and_preserves_signed_zero() {
    let number_plan = |value| {
        literal_plan(
            TypeDef::Number,
            Literal::Number {
                value: Number::new(value),
            },
        )
    };
    let nan = number_plan(f64::NAN);
    let mut bytes = encode_plan(&nan).unwrap();
    let canonical_nan = 0x7ff8_0000_0000_0000_u64.to_be_bytes();
    let start = bytes
        .windows(8)
        .position(|window| window == canonical_nan)
        .unwrap();
    for bits in [
        0x7ff8_0000_0000_0001_u64,
        0x7ff0_0000_0000_0001,
        0xfff8_0000_0000_0000,
    ] {
        bytes[start..start + 8].copy_from_slice(&bits.to_be_bytes());
        assert_eq!(decode_plan(&bytes), Err(CodecError::InvalidFloat));
    }
    let negative = number_plan(-0.0);
    assert_ne!(plan_hash(&negative), plan_hash(&number_plan(0.0)));
    assert_eq!(
        decode_plan(&encode_plan(&negative).unwrap()).unwrap(),
        negative
    );
}

#[test]
fn t_plan_23_extended_utf8_round_trips_distinct_strings() {
    let string_plan = |units: &[u16]| {
        literal_plan(
            TypeDef::String,
            Literal::String {
                value: Text::from_utf16(units),
            },
        )
    };
    let cases = [
        (
            [0xd800],
            [0xed, 0xa0, 0x80],
            "306591cf57384be52a064d2467319d351d4acaf2e89e31b88e391e68d4a5d4b1",
        ),
        (
            [0xfffd],
            [0xef, 0xbf, 0xbd],
            "a59050fe94e6237f24769f0db2370d8226c658708f25f2b89e8aa1455b43ece3",
        ),
    ];
    for (units, wire_text, expected_hash) in cases {
        let plan = string_plan(&units);
        let bytes = encode_plan(&plan).unwrap();
        assert!(
            bytes
                .windows(4)
                .any(|window| window == [3, wire_text[0], wire_text[1], wire_text[2]])
        );
        let digest = plan_hash(&plan)
            .unwrap()
            .0
            .map(|byte| format!("{byte:02x}"))
            .concat();
        assert_eq!(digest, expected_hash);
        let decoded = decode_plan(&bytes).unwrap();
        assert_eq!(decoded, plan);
    }
    assert_ne!(
        plan_hash(&string_plan(&[0xd800])),
        plan_hash(&string_plan(&[0xfffd]))
    );

    let plan = string_plan(&[0xd83d, 0xde03]);
    let bytes = encode_plan(&plan).unwrap();
    let start = bytes
        .windows(5)
        .position(|window| window == [4, 0xf0, 0x9f, 0x98, 0x83])
        .unwrap();
    for invalid in [
        &[6, 0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x83][..], // Non-canonical surrogate pair.
        &[2, 0xc0, 0x80],                             // Overlong NUL.
        &[2, 0xed, 0xa0],                             // Incomplete surrogate.
        &[4, 0xf4, 0x90, 0x80, 0x80],                 // Above Unicode.
    ] {
        let mut malformed = bytes.clone();
        malformed.splice(start..start + 5, invalid.iter().copied());
        assert_eq!(decode_plan(&malformed), Err(CodecError::InvalidText));
    }
}

#[test]
fn rejects_integer_overflow_and_unknown_section_tags() {
    let bytes = encode_plan(&empty_plan()).unwrap();
    for malformed in [
        &[0xff, 0xff, 0xff, 0xff, 0x10][..], // Greater than u32::MAX.
        &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02], // Greater than u64::MAX.
    ] {
        let mut invalid = bytes.clone();
        invalid.splice(6..7, malformed.iter().copied());
        assert_eq!(decode_plan(&invalid), Err(CodecError::InvalidInteger));
    }

    let mut invalid = bytes;
    invalid.splice(71..72, [1, 255]);
    assert_eq!(
        decode_plan(&invalid),
        Err(CodecError::UnknownTag(codec::detail(255)))
    );
}

#[test]
fn rejects_nonfinite_vector_components_and_invalid_debug_utf8() {
    let plan = literal_plan(
        TypeDef::Vector {
            source: VectorSource::Numbers,
        },
        Literal::Vector {
            origin: VectorOrigin::Numbers,
            components: vec![Component::new(1.0).unwrap()],
        },
    );
    let mut bytes = encode_plan(&plan).unwrap();
    let finite = 1.0_f32.to_be_bytes();
    let start = bytes
        .windows(4)
        .position(|window| window == finite)
        .unwrap();
    bytes[start..start + 4].copy_from_slice(&f32::INFINITY.to_be_bytes());
    assert_eq!(decode_plan(&bytes), Err(CodecError::InvalidFloat));

    let mut plan = empty_plan();
    plan.debug = Some(debug_info());
    let mut bytes = encode_plan(&plan).unwrap();
    let debug_start = encode_executable(&plan.executable).unwrap().len() + 1;
    bytes[debug_start + 1] = 0xff;
    assert_eq!(decode_plan(&bytes), Err(CodecError::InvalidText));
}

#[test]
fn enforces_depth_and_total_entry_limits_on_both_paths() {
    let mut value = Literal::Unit;
    for _ in 0..64 {
        value = Literal::Some {
            value: Box::new(value),
        };
    }
    let plan = literal_plan(TypeDef::Unit, value);
    assert_eq!(encode_plan(&plan), Err(CodecError::LimitExceeded));

    let plan = literal_plan(TypeDef::Unit, Literal::Unit);
    let mut bytes = encode_plan(&plan).unwrap();
    const LITERAL: usize = 80;
    assert_eq!(bytes[LITERAL], 0);
    bytes.splice(LITERAL..LITERAL, [16; 64]);
    assert_eq!(decode_plan(&bytes), Err(CodecError::LimitExceeded));

    let mut plan = empty_plan();
    let full_list = vec![Literal::Unit; 65_536];
    plan.executable.constants = (0..4)
        .map(|_| Constant::Value {
            ty: TypeId(0),
            value: Literal::Array {
                elements: full_list.clone(),
            },
        })
        .collect();
    assert_eq!(encode_plan(&plan), Err(CodecError::LimitExceeded));

    let mut bytes = encode_plan(&empty_plan()).unwrap();
    const CONSTANTS: usize = 76;
    assert_eq!(bytes[CONSTANTS], 0);
    let mut section = vec![4];
    for _ in 0..4 {
        section.extend([0, 0, 14, 128, 128, 4]);
        section.extend([0; 65_536]);
    }
    bytes.splice(CONSTANTS..CONSTANTS + 1, section);
    assert_eq!(decode_plan(&bytes), Err(CodecError::LimitExceeded));
}

#[test]
fn direct_authorship_implies_writing_for_the_same_principal_and_nothing_else() {
    let atom = |kind, value| PolicyAtom {
        kind,
        parameters: vec![AtomParameter::Context { value }],
        guards: Default::default(),
        evidence: Default::default(),
    };
    let direct = atom(atom_kind::AUTHORED_BY, ContextValue::Principal);
    let either = atom(atom_kind::AUTHORED_FOR, ContextValue::Principal);
    assert!(direct.implies(&direct));
    assert!(either.implies(&either));
    assert!(direct.implies(&either));
    assert!(!either.implies(&direct));

    let represents = atom(atom_kind::REPRESENTS_PRINCIPAL, ContextValue::Principal);
    assert!(!direct.implies(&represents));
    assert!(!represents.implies(&either));
    let other = PolicyAtom {
        parameters: vec![AtomParameter::Int { value: 1 }],
        ..either.clone()
    };
    assert!(!direct.implies(&other));
}

#[test]
fn a_policy_names_its_sole_handler_beside_its_write_conditions() {
    let atom = |kind, value| PolicyAtom {
        kind,
        parameters: vec![AtomParameter::Int { value }],
        guards: Default::default(),
        evidence: Default::default(),
    };
    let policy = |atoms: &[PolicyAtom]| PolicyDef {
        integrity: IntegrityExpr::None,
        confidentiality: Confidentiality {
            clauses: Default::default(),
        },
        authorship: None,
        represented_principal: None,
        authorized_writers: Some(Confidentiality {
            clauses: atoms
                .iter()
                .map(|atom| PolicyClause {
                    alternatives: [atom.clone()].into(),
                })
                .collect(),
        }),
    };
    let first = atom(atom_kind::HANDLER, 1);
    let owner = atom(atom_kind::OWNER_PRINCIPAL, 0);
    let one = policy(&[first.clone(), owner.clone()]);
    assert_eq!(one.sole_handler(), Some(HandlerId(1)));
    assert!(one.has_write_conditions());
    assert_eq!(one.condition(atom_kind::OWNER_PRINCIPAL), Some(&owner));
    assert_eq!(one.condition(atom_kind::UI_ACTION), None);

    let two = policy(&[first, atom(atom_kind::HANDLER, 2)]);
    assert_eq!(two.sole_handler(), None);
    assert!(!two.has_write_conditions());
    assert_eq!(policy(&[]).sole_handler(), None);
}

#[test]
fn a_write_observes_a_replaced_text_and_another_persons_value() {
    let policy = |parameter| PolicyDef {
        integrity: IntegrityExpr::None,
        confidentiality: Confidentiality {
            clauses: [PolicyClause {
                alternatives: [PolicyAtom {
                    kind: 0,
                    parameters: vec![parameter],
                    guards: Default::default(),
                    evidence: Default::default(),
                }]
                .into(),
            }]
            .into(),
        },
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    };
    let actor = AtomParameter::Context {
        value: ContextValue::Principal,
    };
    let (personal, named) = (PolicyId(1), PolicyId(2));
    let mut plan = generated_plan(0).executable;
    plan.policies = [
        (personal, policy(actor)),
        (named, policy(AtomParameter::Int { value: 1 })),
    ]
    .into();
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.scope = Scope::PerSpace;
    relation.policies.existence = None;
    relation.policies.declared_floor = None;
    relation.policies.write_ceiling = None;
    let mut observes = |floor, storage, scope: Option<Scope>| {
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        let field = relation.fields.get_mut(&FIELD).unwrap();
        (field.floor, field.storage) = (floor, storage);
        let scopes = scope.map(|scope| {
            let column = FieldUse {
                relation: RELATION,
                field: FIELD,
            };
            (column, scope)
        });
        plan.interface.field_scopes = scopes.into_iter().collect();
        plan.observes_replaced(RELATION, FIELD)
    };
    for floor in [None, Some(named)] {
        assert!(!observes(floor, StorageClass::Column, None));
        assert!(observes(floor, StorageClass::CollaborativeText, None));
    }
    assert!(observes(Some(personal), StorageClass::Column, None));
    // Each person replaces only their own value.
    let own = Some(Scope::PerUser);
    assert!(!observes(Some(personal), StorageClass::Column, own));
    assert!(plan.observes_replaced(RelationId(99), FIELD));

    // A limit or a requirement of the field itself names no readers.
    plan.interface.field_scopes.clear();
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    let field = relation.fields.get_mut(&FIELD).unwrap();
    field.floor = None;
    field.write_ceiling = Some(personal);
    field.ty.requires_integrity = Some(personal);
    assert!(!plan.observes_replaced(RELATION, FIELD));

    // The readers of the rows count as those of the field do.
    for part in 0..4 {
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        relation.fields.get_mut(&FIELD).unwrap().floor = None;
        let policies = &mut relation.policies;
        policies.existence = (part == 1).then_some(personal);
        policies.declared_floor = (part == 2).then_some(personal);
        policies.write_ceiling = (part == 3).then_some(personal);
        assert_eq!(plan.observes_replaced(RELATION, FIELD), part > 0, "{part}");
    }
}

#[test]
fn a_shared_place_keeps_the_readers_that_name_the_acting_person() {
    let policy = |parameter| {
        let atom = PolicyAtom {
            kind: 0,
            parameters: vec![parameter],
            guards: Default::default(),
            evidence: Default::default(),
        };
        let named = PolicyAtom {
            parameters: vec![AtomParameter::Int { value: 1 }],
            ..atom.clone()
        };
        PolicyDef {
            integrity: IntegrityExpr::None,
            confidentiality: Confidentiality {
                clauses: [PolicyClause {
                    alternatives: [named, atom].into(),
                }]
                .into(),
            },
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        }
    };
    let context = |value| policy(AtomParameter::Context { value });
    let (listed, column, constant, later) = (PolicyId(1), PolicyId(2), PolicyId(3), PolicyId(4));
    let mut plan = generated_plan(0).executable;
    plan.policies = [
        (listed, context(ContextValue::Principal)),
        (column, context(ContextValue::Principal)),
        (constant, policy(AtomParameter::Int { value: 2 })),
        (later, context(ContextValue::Time)),
    ]
    .into();
    plan.interface.field_scopes = PlanMap::new();
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.scope = Scope::PerSpace;
    relation.policies.existence = Some(listed);
    relation.policies.declared_floor = Some(listed);
    let set = |plan: &mut ExecutablePlan, floor, storage| {
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        let field = relation.fields.get_mut(&FIELD).unwrap();
        (field.floor, field.storage) = (floor, storage);
    };
    let kept =
        |plan: &ExecutablePlan, field| -> Vec<_> { plan.stored_readers(RELATION, field).collect() };

    set(&mut plan, Some(column), StorageClass::Column);
    assert_eq!(kept(&plan, None), [listed]);
    assert_eq!(kept(&plan, Some(FIELD)), [listed, column]);
    assert!(plan.replaces_unseen(RELATION, FIELD));
    // Only the floor already checked on the row can be left out.
    let on_edit = |plan: &ExecutablePlan| {
        plan.readers_for_write(RELATION, Some(FIELD), false)
            .collect::<Vec<_>>()
    };
    assert_eq!(on_edit(&plan), [column]);
    plan.relations
        .get_mut(&RELATION)
        .unwrap()
        .policies
        .existence = Some(column);
    assert_eq!(on_edit(&plan), [listed, column]);
    plan.relations
        .get_mut(&RELATION)
        .unwrap()
        .policies
        .existence = Some(listed);
    // The next text is an edit of the one before it.
    set(&mut plan, Some(column), StorageClass::CollaborativeText);
    assert_eq!(kept(&plan, Some(FIELD)), [listed, column]);
    assert!(!plan.replaces_unseen(RELATION, FIELD));

    for fixed in [constant, later] {
        set(&mut plan, Some(fixed), StorageClass::Column);
        assert_eq!(kept(&plan, Some(FIELD)), [listed]);
    }

    // Each person has this column for themselves.
    let own = [(use_field(), Scope::PerUser)];
    plan.interface.field_scopes = own.into();
    assert_eq!(kept(&plan, None), [listed]);
    assert!(kept(&plan, Some(FIELD)).is_empty());
    assert!(!plan.replaces_unseen(RELATION, FIELD));
    plan.interface.field_scopes = PlanMap::new();

    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.scope = Scope::PerSession;
    assert!(kept(&plan, None).is_empty());
    assert!(kept(&plan, Some(FIELD)).is_empty());
    assert_eq!(plan.stored_readers(RelationId(99), None).count(), 0);
}

/// The readers that a place has beside the acting person are the same for everybody.
#[test]
fn a_place_that_names_the_acting_person_has_common_readers_too() {
    let clause = |parameter| PolicyClause {
        alternatives: [PolicyAtom {
            kind: 0,
            parameters: vec![parameter],
            guards: Default::default(),
            evidence: Default::default(),
        }]
        .into(),
    };
    let policy = |clauses: Vec<PolicyClause>| PolicyDef {
        integrity: IntegrityExpr::None,
        confidentiality: Confidentiality {
            clauses: clauses.into_iter().collect(),
        },
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    };
    let actor = clause(AtomParameter::Context {
        value: ContextValue::Principal,
    });
    let team = clause(AtomParameter::Int { value: 1 });
    let (personal, fixed, mixed) = (PolicyId(1), PolicyId(2), PolicyId(3));
    let mut plan = generated_plan(0).executable;
    plan.policies = [
        (personal, policy(vec![actor.clone()])),
        (fixed, policy(vec![team.clone()])),
        (mixed, policy(vec![actor, team])),
    ]
    .into();
    plan.interface.field_scopes = PlanMap::new();
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.scope = Scope::PerSpace;
    let mut common = |rows, limit, floor, field| {
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        relation.policies.existence = rows;
        relation.policies.declared_floor = None;
        relation.policies.write_ceiling = limit;
        relation.fields.get_mut(&FIELD).unwrap().floor = floor;
        let readers = plan.common_readers(RELATION, field);
        readers.map(|readers| (readers.policies, readers.complete))
    };

    let field = Some(FIELD);
    assert_eq!(common(Some(fixed), None, None, None), None);
    assert_eq!(common(Some(fixed), None, Some(fixed), field), None);
    let team = Some((vec![fixed], true));
    assert_eq!(common(Some(fixed), Some(personal), None, None), team);
    assert_eq!(common(Some(fixed), None, Some(personal), field), team);
    assert_eq!(common(Some(personal), None, Some(fixed), field), team);
    // The readers of a field do not say who knows the row.
    assert_eq!(common(None, None, Some(personal), None), None);
    // One policy names the team too, and resolves to a single label.
    let unknown = Some((vec![], false));
    assert_eq!(common(Some(mixed), None, None, None), unknown);

    // Nobody else writes what each person has for themselves.
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.policies.existence = Some(personal);
    relation.scope = Scope::PerUser;
    assert!(plan.common_readers(RELATION, None).is_none());
    assert!(plan.common_readers(RelationId(99), None).is_none());
}

/// A plan whose last constant is the shape of
/// `{ kind: "a"; list?: number[]; mark?: true } | { kind: "b"; "é.": [string, "x" | "y"] }`.
fn json_plan() -> (ExecutablePlan, ConstantId) {
    let mut plan = empty_plan().executable;
    let optional = |ty| FieldType {
        optional: true,
        ..typed(ty)
    };
    let record = |fields: Vec<FieldType>| TypeDef::Record {
        fields: (0..).zip(fields).collect(),
    };
    plan.types = vec![
        TypeDef::Bool,
        TypeDef::Number,
        TypeDef::String,
        TypeDef::Enum {
            cases: [(0, "x".into()), (1, "y".into())].into_iter().collect(),
        },
        TypeDef::Array { element: TypeId(1) },
        record(vec![typed(2), optional(4), optional(0)]),
        record(vec![typed(2), typed(3)]),
        record(vec![typed(2), typed(6)]),
        TypeDef::Union {
            cases: [(0, TypeId(5)), (1, TypeId(7))].into_iter().collect(),
        },
    ];
    let shape = ConstantId;
    let named = |name: &str, id| JsonField {
        name: name.into(),
        shape: shape(id),
    };
    let tag = |value: &str| JsonShape::Literals {
        values: vec![Literal::String {
            value: value.into(),
        }],
    };
    plan.constants = [
        (1, JsonShape::Scalar),
        (2, JsonShape::Scalar),
        (3, JsonShape::Scalar),
        (2, tag("a")),
        (2, tag("b")),
        (
            0,
            JsonShape::Literals {
                values: vec![Literal::Bool { value: true }],
            },
        ),
        (4, JsonShape::Array { element: shape(0) }),
        (
            5,
            JsonShape::Record {
                fields: vec![named("kind", 3), named("list", 6), named("mark", 5)],
            },
        ),
        (
            6,
            JsonShape::Tuple {
                elements: vec![shape(1), shape(2)],
            },
        ),
        (
            7,
            JsonShape::Record {
                fields: vec![named("kind", 4), named("é.", 8)],
            },
        ),
        (
            8,
            JsonShape::Tagged {
                tag: "kind".into(),
                cases: vec![shape(7), shape(9)],
            },
        ),
    ]
    .map(|(ty, shape)| Constant::Json {
        ty: TypeId(ty),
        shape,
    })
    .into();
    (plan, shape(10))
}

#[test]
fn json_text_round_trips_through_its_shape() {
    let (plan, shape) = json_plan();
    for (source, written) in [
        (r#"{"kind":"a"}"#, r#"{"kind":"a"}"#),
        (
            r#" { "mark" : true, "list" : [ 1.50, -0, 1e21 ], "kind" : "a" } "#,
            r#"{"kind":"a","list":[1.5,0,1e+21],"mark":true}"#,
        ),
        // The last of two equal names decides, and undeclared names are dropped.
        (
            r#"{"kind":"b","kind":"a","list":[],"other":{"deep":[null]}}"#,
            r#"{"kind":"a","list":[]}"#,
        ),
        (
            r#"{"\u00e9.":["\ud800\n","y"],"kind":"b"}"#,
            r#"{"kind":"b","é.":["\ud800\n","y"]}"#,
        ),
    ] {
        let mut fuel = Fuel::new(1_000_000);
        let value = plan.parse_json(shape, &source.into(), &mut fuel).unwrap();
        assert_eq!(
            plan.stringify_json(shape, value, &mut fuel).unwrap(),
            written.into(),
            "{source}"
        );
    }
}

#[test]
fn json_that_does_not_match_its_shape_names_the_place_and_not_the_text() {
    let (plan, shape) = json_plan();
    let refused =
        |source: &str| match plan.parse_json(shape, &source.into(), &mut Fuel::new(100_000_000)) {
            Err(JsonError::Refused(message)) => String::from_utf16(&message.to_utf16()).unwrap(),
            other => panic!("{other:?}"),
        };
    for (source, message) in [
        (
            r#"{"kind":"secret"}"#,
            r#": expected an object with "kind" set to "a" or "b", found another object"#,
        ),
        // An optional literal field does not take part in choosing the case.
        (
            r#"{"kind":"a","mark":false}"#,
            " at mark: expected true, found another boolean",
        ),
        (
            r#"{"kind":"a","list":[1,"secret"]}"#,
            " at list[1]: expected a number, found a string",
        ),
        (
            r#"{"kind":"b"}"#,
            r#" at ["é."]: expected an array of length 2, found nothing"#,
        ),
        (
            r#"{"kind":"b","é.":["","z"]}"#,
            r#" at ["é."][1]: expected "x" or "y", found another string"#,
        ),
        ("", ": the text is not valid JSON near the end"),
        (r#"{"kind":"#, ": the text is not valid JSON near the end"),
        ("[secret]", ": the text is not valid JSON near character 2"),
        ("[] []", ": the text is not valid JSON near character 4"),
    ] {
        assert_eq!(refused(source), format!("JSON.parse{message}"), "{source}");
    }
    let limit = "exceeds a limit of 1048576 characters, 4096 entries in one array or object, 32 levels of nesting, or 32 MiB near character";
    for source in [
        format!(r#"{{"kind":"a","list":[{}0]}}"#, "0,".repeat(4096)),
        "[".repeat(40),
        " ".repeat(1_048_577),
    ] {
        assert!(refused(&source).contains(limit), "{}", refused(&source));
    }
}

/// Returns the message of a refusal.
fn json_refusal(plan: &ExecutablePlan, shape: ConstantId, source: &str) -> String {
    match plan.parse_json(shape, &source.into(), &mut Fuel::new(1_000_000)) {
        Err(JsonError::Refused(message)) => String::from_utf16(&message.to_utf16()).unwrap(),
        other => panic!("{other:?}"),
    }
}

/// Returns a plan with these types and shapes, and the last shape.
fn json_shapes(types: Vec<TypeDef>, shapes: Vec<(u32, JsonShape)>) -> (ExecutablePlan, ConstantId) {
    let mut plan = empty_plan().executable;
    plan.types = types;
    plan.constants = shapes
        .into_iter()
        .map(|(ty, shape)| Constant::Json {
            ty: TypeId(ty),
            shape,
        })
        .collect();
    let last = ConstantId(plan.constants.len() as u32 - 1);
    (plan, last)
}

fn json_texts(values: impl IntoIterator<Item = String>) -> JsonShape {
    let literal = |value: String| Literal::String {
        value: value.as_str().into(),
    };
    JsonShape::Literals {
        values: values.into_iter().map(literal).collect(),
    }
}

#[test]
fn json_keeps_the_place_of_an_absent_element() {
    let array = |element| JsonShape::Array {
        element: ConstantId(element),
    };
    let (plan, shape) = json_shapes(
        vec![
            TypeDef::Number,
            TypeDef::Optional { value: TypeId(0) },
            TypeDef::Array { element: TypeId(1) },
        ],
        vec![
            (0, JsonShape::Scalar),
            (
                1,
                JsonShape::Optional {
                    value: ConstantId(0),
                },
            ),
            (2, array(1)),
        ],
    );
    let mut fuel = Fuel::new(1_000_000);
    let number = |value| Literal::Number {
        value: Number::new(value),
    };
    let some = |value| Literal::Some {
        value: Box::new(number(value)),
    };
    assert_eq!(
        plan.parse_json(shape, &"[1]".into(), &mut fuel),
        Ok(Literal::Array {
            elements: vec![some(1.0)]
        })
    );
    // A present element can come with or without its wrapper.
    let elements = vec![some(1.0), Literal::None, number(2.0)];
    assert_eq!(
        plan.stringify_json(shape, Literal::Array { elements }, &mut fuel),
        Ok("[1,null,2]".into())
    );
    assert_eq!(
        json_refusal(&plan, shape, "[null]"),
        "JSON.parse at [0]: expected a number, found null"
    );
}

#[test]
fn json_keeps_the_text_of_an_unknown_value() {
    let record = |types: &[u32]| TypeDef::Record {
        fields: (0..).zip(types.iter().map(|&ty| typed(ty))).collect(),
    };
    let shape = ConstantId;
    let named = |name: &str, id| JsonField {
        name: name.into(),
        shape: shape(id),
    };
    let (plan, page) = json_shapes(
        vec![
            TypeDef::Opaque,
            TypeDef::String,
            TypeDef::Array { element: TypeId(0) },
            record(&[1, 0]),
            record(&[2, 3]),
        ],
        vec![
            (0, JsonShape::Scalar),
            (1, JsonShape::Scalar),
            (2, JsonShape::Array { element: shape(0) }),
            (
                3,
                JsonShape::Tuple {
                    elements: vec![shape(1), shape(0)],
                },
            ),
            (
                4,
                JsonShape::Record {
                    fields: vec![named("items", 2), named("pair", 3)],
                },
            ),
        ],
    );
    let item = |text: &str| Bytes(text.as_bytes().to_vec());
    let mut fuel = Fuel::new(1_000_000);
    let source = r#"{"pair":["x",{"b":1.50,"a":[null]}],"other":1,"items":[7," y "]}"#;
    let value = plan.parse_json(page, &source.into(), &mut fuel).unwrap();
    assert_eq!(
        plan.stringify_json(page, value.clone(), &mut fuel),
        Ok(r#"{"items":[7," y "],"pair":["x",{"a":[null],"b":1.5}]}"#.into())
    );
    // An item is read again with the same rules.
    assert_eq!(plan.decode_json(page, &item(source), &mut fuel), Ok(value));
    let Err(JsonError::Refused(message)) = plan.decode_json(page, &item("[]"), &mut fuel) else {
        panic!("expected a refusal")
    };
    let expected = "decode: expected an object, found an array";
    assert_eq!(message, expected.into());
    // No JSON text gave these values.
    for text in [b"{".to_vec(), vec![0xff]] {
        let value = Literal::Opaque { value: Bytes(text) };
        assert_eq!(
            plan.stringify_json(shape(0), value, &mut fuel),
            Err(Error::InvalidOperands)
        );
    }
}

#[test]
fn json_names_an_array_or_object_that_it_expected_or_found() {
    let shapes = |last| {
        json_shapes(
            vec![
                TypeDef::Bool,
                TypeDef::Array { element: TypeId(0) },
                TypeDef::Record {
                    fields: PlanTable::new(),
                },
            ],
            vec![
                (0, JsonShape::Scalar),
                (
                    1,
                    JsonShape::Array {
                        element: ConstantId(0),
                    },
                ),
                (2, JsonShape::Record { fields: vec![] }),
            ][..=last]
                .to_vec(),
        )
    };
    for (last, source, message) in [
        (0, "[]", "expected a boolean, found an array"),
        (0, "{}", "expected a boolean, found an object"),
        (1, "true", "expected an array, found a boolean"),
        (1, "{}", "expected an array, found an object"),
        (2, "[1]", "expected an object, found an array"),
        (2, "2", "expected an object, found a number"),
    ] {
        let (plan, shape) = shapes(last);
        assert_eq!(
            json_refusal(&plan, shape, source),
            format!("JSON.parse: {message}")
        );
    }
}

#[test]
fn json_escapes_the_names_and_texts_in_its_message() {
    let (plan, shape) = json_tagged("a\"b\n", vec!["\\ or \"c".into()]);
    assert_eq!(
        json_refusal(&plan, shape, "{}"),
        r#"JSON.parse: expected an object with "a\"b\u000a" set to "\\ or \"c", found another object"#
    );
}

#[test]
fn json_refuses_a_shape_that_its_type_or_value_contradicts() {
    let scalar = || JsonShape::Scalar;
    let zero = || vec![ConstantId(0)];
    let field = || JsonField {
        name: "a".into(),
        shape: ConstantId(0),
    };
    let tagged = |tag: &str| JsonShape::Tagged {
        tag: tag.into(),
        cases: zero(),
    };
    // The verifier refuses each of these plans. A caller that skips it gets an
    // error and no value.
    for (types, shapes, source) in [
        (
            vec![TypeDef::Number],
            vec![
                (0, scalar()),
                (
                    0,
                    JsonShape::Record {
                        fields: vec![field()],
                    },
                ),
            ],
            "{}",
        ),
        (
            vec![TypeDef::Number],
            vec![(0, scalar()), (0, tagged("a"))],
            r#"{"a":"b"}"#,
        ),
        (
            vec![TypeDef::Bool],
            vec![(0, scalar()), (9, scalar())],
            "true",
        ),
        (
            vec![TypeDef::Bool],
            vec![(0, JsonShape::Record { fields: vec![] }), (0, tagged("a"))],
            r#"{"a":"b"}"#,
        ),
    ] {
        let (plan, shape) = json_shapes(types, shapes);
        let mut fuel = Fuel::new(1_000_000);
        assert_eq!(
            plan.parse_json(shape, &source.into(), &mut fuel),
            Err(JsonError::Operation(Error::InvalidOperands)),
            "{source}"
        );
    }
    let (plan, shape) = json_plan();
    let write = |shape, value| plan.stringify_json(shape, value, &mut Fuel::new(1_000_000));
    let union = |tag, payload| Literal::Union {
        tag,
        payload: Box::new(payload),
    };
    let wrong = Literal::Bool { value: true };
    let record = Literal::Record {
        fields: vec![LiteralField {
            field: 9,
            value: wrong.clone(),
        }],
    };
    for (shape, value) in [
        (shape, union(9, wrong.clone())),
        (shape, union(0, record.clone())),
        (shape, wrong.clone()),
        (ConstantId(0), wrong),
        // A tuple has no tenth element.
        (ConstantId(8), record),
        (ConstantId(99), Literal::None),
    ] {
        assert_eq!(
            write(shape, value.clone()),
            Err(Error::InvalidOperands),
            "{value:?}"
        );
    }
}

/// Returns a union of records that one field tells apart.
fn json_tagged(tag: &str, values: Vec<String>) -> (ExecutablePlan, ConstantId) {
    let count = values.len() as u32;
    let record = TypeDef::Record {
        fields: [(0, typed(0))].into(),
    };
    let cases = (0..count).map(|case| (case, TypeId(1))).collect();
    let mut shapes = vec![];
    for value in values {
        let value_shape = ConstantId(shapes.len() as u32);
        shapes.push((0, json_texts([value])));
        let field = JsonField {
            name: tag.into(),
            shape: value_shape,
        };
        shapes.push((
            1,
            JsonShape::Record {
                fields: vec![field],
            },
        ));
    }
    let cases_of = (0..count).map(|case| ConstantId(2 * case + 1)).collect();
    shapes.push((
        2,
        JsonShape::Tagged {
            tag: tag.into(),
            cases: cases_of,
        },
    ));
    json_shapes(
        vec![TypeDef::String, record, TypeDef::Union { cases }],
        shapes,
    )
}

#[test]
fn json_refusals_list_few_values_and_have_a_limited_length() {
    let names = |count: u32| (0..count).map(|id| format!("v{id}")).collect::<Vec<_>>();
    let eight = r#""v0" or "v1" or "v2" or "v3" or "v4" or "v5" or "v6" or "v7""#;
    for (count, listed) in [(8, eight.to_string()), (20, format!("{eight} or 12 more"))] {
        let (plan, shape) = json_shapes(vec![TypeDef::String], vec![(0, json_texts(names(count)))]);
        assert_eq!(
            json_refusal(&plan, shape, r#""w""#),
            format!("JSON.parse: expected {listed}, found another string")
        );
        let (plan, shape) = json_tagged("kind", names(count));
        assert_eq!(
            json_refusal(&plan, shape, r#"{"kind":"w"}"#),
            format!(
                r#"JSON.parse: expected an object with "kind" set to {listed}, found another object"#
            )
        );
    }
    let (plan, shape) = json_shapes(
        vec![TypeDef::String],
        vec![(0, json_texts(["a".repeat(100_000), "b".into()]))],
    );
    let message = json_refusal(&plan, shape, "1");
    assert!(message.starts_with(r#"JSON.parse: expected "aaa"#));
    assert_eq!(message.len(), 500);
}

#[test]
fn json_unions_choose_a_case_by_value() {
    let number = |value| Literal::Number {
        value: Number::new(value),
    };
    let union = TypeDef::Union {
        cases: [(0, TypeId(0)), (1, TypeId(1)), (2, TypeId(2))].into(),
    };
    let (plan, shape) = json_shapes(
        vec![
            TypeDef::Enum {
                cases: [(3, "all".into()), (5, "none".into())].into(),
            },
            TypeDef::Number,
            TypeDef::Bool,
            union,
        ],
        vec![
            (0, JsonShape::Scalar),
            (
                1,
                JsonShape::Literals {
                    values: vec![number(0.), number(1.5)],
                },
            ),
            (2, JsonShape::Scalar),
            (
                3,
                JsonShape::Union {
                    cases: vec![ConstantId(0), ConstantId(1), ConstantId(2)],
                },
            ),
        ],
    );
    for (source, tag, payload) in [
        (r#""none""#, 0, Literal::Enum { tag: 5 }),
        ("1.5", 1, number(1.5)),
        // The two zeros are equal, and the value keeps its sign.
        ("-0", 1, number(-0.)),
        ("false", 2, Literal::Bool { value: false }),
    ] {
        let value = plan.parse_json(shape, &source.into(), &mut Fuel::new(1000));
        let expected = Literal::Union {
            tag,
            payload: Box::new(payload),
        };
        assert_eq!(value, Ok(expected), "{source}");
    }
    assert_eq!(
        json_refusal(&plan, shape, "2"),
        r#"JSON.parse: expected "all" or "none" or 0 or 1.5 or a boolean, found a number"#
    );
}

#[test]
fn json_writes_null_for_an_absent_element() {
    let (plan, shape) = json_shapes(
        vec![
            TypeDef::String,
            TypeDef::Optional { value: TypeId(0) },
            TypeDef::Record {
                fields: [(0, typed(1)), (1, typed(0)), (2, typed(1))].into(),
            },
        ],
        vec![
            (0, JsonShape::Scalar),
            (
                1,
                JsonShape::Optional {
                    value: ConstantId(0),
                },
            ),
            (
                2,
                JsonShape::Tuple {
                    elements: vec![ConstantId(1), ConstantId(0), ConstantId(1)],
                },
            ),
        ],
    );
    let text = Literal::String { value: "a".into() };
    let element = |field| LiteralField {
        field,
        value: text.clone(),
    };
    let written =
        |fields| plan.stringify_json(shape, Literal::Record { fields }, &mut Fuel::new(1000));
    assert_eq!(written(vec![element(1)]), Ok(r#"[null,"a",null]"#.into()));
    assert_eq!(
        written(vec![element(0), element(1)]),
        Ok(r#"["a","a",null]"#.into())
    );
    assert_eq!(
        written(vec![element(1), element(3)]),
        Err(Error::InvalidOperands)
    );
}

/// Returns the fuel that a conversion of this text uses.
fn json_fuel(plan: &ExecutablePlan, shape: ConstantId, source: &str) -> u64 {
    let mut fuel = Fuel::new(1_000_000_000);
    let _ = plan.parse_json(shape, &source.into(), &mut fuel);
    1_000_000_000 - fuel.remaining()
}

#[test]
fn json_charges_for_each_case_and_each_character_that_it_compares() {
    let more =
        |(plan, shape): (ExecutablePlan, ConstantId), source: &str| json_fuel(&plan, shape, source);
    let names = |count: usize, length: usize| {
        (0..count)
            .map(|id| format!("{id:0>length$}"))
            .collect::<Vec<_>>()
    };
    let source = |length: usize| format!(r#"{{"kind":"{}"}}"#, "x".repeat(length));
    // A thousand more cases, then texts of the same length to compare.
    let few = more(json_tagged("kind", names(10, 9)), &source(8));
    let many = more(json_tagged("kind", names(1010, 9)), &source(8));
    assert!(many - few >= 1000, "{few} {many}");
    let short = more(json_tagged("kind", names(100, 8)), &source(8));
    let long = more(json_tagged("kind", names(100, 8000)), &source(8000));
    assert!(long - short >= 100 * 8000 / 8, "{short} {long}");
    // The values of one literal type, and of an enum.
    for shape in [
        |values: Vec<String>| json_shapes(vec![TypeDef::String], vec![(0, json_texts(values))]),
        |values: Vec<String>| {
            let cases = (0..)
                .zip(values.iter().map(|value| value.as_str().into()))
                .collect();
            json_shapes(vec![TypeDef::Enum { cases }], vec![(0, JsonShape::Scalar)])
        },
    ] {
        let few = more(shape(names(10, 9)), r#""x""#);
        let many = more(shape(names(1010, 9)), r#""x""#);
        assert!(many - few >= 1000, "{few} {many}");
    }
    // Each case finds the tag among its own fields.
    let short = more(json_tagged("k", names(100, 1)), r#"{"k":"x"}"#);
    let long = "k".repeat(8000);
    let long = more(
        json_tagged(&long, names(100, 1)),
        &format!(r#"{{"{long}":"x"}}"#),
    );
    assert!(long - short >= 100 * 8000 / 8, "{short} {long}");
    // The tag is looked up by name in every object.
    let objects = |name: usize| {
        let (mut plan, shape) = json_tagged(&"n".repeat(name), names(1, 1));
        plan.types.push(TypeDef::Array { element: TypeId(2) });
        plan.constants.push(Constant::Json {
            ty: TypeId(3),
            shape: JsonShape::Array { element: shape },
        });
        let object = format!(r#"{{"{}":"0"}}"#, "n".repeat(name));
        let source = format!("[{}{object}]", format!("{object},").repeat(9));
        json_fuel(&plan, ConstantId(shape.0 + 1), &source) - source.len() as u64
    };
    assert!(objects(1000) - objects(10) >= 10 * 990);
}

#[test]
fn json_reads_a_thousand_records_with_a_fraction_of_a_handler_s_fuel() {
    let text = |shape: usize| JsonField {
        name: ["id", "loaves", "note"][shape].into(),
        shape: ConstantId(shape as u32 % 2),
    };
    let (plan, shape) = json_shapes(
        vec![
            TypeDef::String,
            TypeDef::Number,
            TypeDef::Record {
                fields: [(0, typed(0)), (1, typed(1)), (2, typed(0))].into(),
            },
            TypeDef::Array { element: TypeId(2) },
        ],
        vec![
            (0, JsonShape::Scalar),
            (1, JsonShape::Scalar),
            (
                2,
                JsonShape::Record {
                    fields: vec![text(0), text(1), text(2)],
                },
            ),
            (
                3,
                JsonShape::Array {
                    element: ConstantId(2),
                },
            ),
        ],
    );
    let page = |count: usize| {
        let order = |id| {
            format!(
                r#"{{"id":"order-{id}","loaves":{},"note":"by noon"}}"#,
                id % 7
            )
        };
        format!("[{}]", (0..count).map(order).collect::<Vec<_>>().join(","))
    };
    // A handler has 1,000,000 units.
    let (small, large) = (
        json_fuel(&plan, shape, &page(1000)),
        json_fuel(&plan, shape, &page(4000)),
    );
    assert!(small < 220_000 && large < 800_000, "{small} {large}");
    let long = json_fuel(
        &plan,
        ConstantId(0),
        &format!("\"{}\"", "a".repeat(400_000)),
    );
    assert!(long < 1_000_000, "{long}");
}

#[test]
fn json_work_follows_the_length_of_the_text() {
    let (plan, shape) = json_plan();
    let used = |items: usize| {
        let source = format!(r#"{{"kind":"a","list":[{}1]}}"#, "1,".repeat(items - 1));
        let mut fuel = Fuel::new(1_000_000_000);
        let value = plan
            .parse_json(shape, &source.as_str().into(), &mut fuel)
            .unwrap();
        let read = 1_000_000_000 - fuel.remaining();
        plan.stringify_json(shape, value, &mut fuel).unwrap();
        (read, 1_000_000_000 - read - fuel.remaining())
    };
    let (small, large) = (used(100), used(4_000));
    assert!(
        large.0 < small.0 * 40 && large.1 < small.1 * 40,
        "{small:?} {large:?}"
    );
    // Each run ends when its fuel does.
    let text = r#"{"kind":"a","list":[1,2,3]}"#.into();
    let mut fuel = Fuel::new(1_000_000);
    plan.parse_json(shape, &text, &mut fuel).unwrap();
    for available in 0..1_000_000 - fuel.remaining() {
        assert_eq!(
            plan.parse_json(shape, &text, &mut Fuel::new(available)),
            Err(JsonError::Operation(Error::Fault(Fault::Fuel)))
        );
    }
}

#[test]
fn a_relation_is_local_to_a_session_only_without_policies_on_its_writes() {
    const OPEN: PolicyId = PolicyId(0);
    const CLAIMED: PolicyId = PolicyId(1);
    const LINKED: PolicyId = PolicyId(2);
    let atom = |kind| PolicyAtom {
        kind,
        parameters: vec![],
        guards: PlanTable::new(),
        evidence: PlanTable::new(),
    };
    let policy = |kind| PolicyDef {
        confidentiality: Confidentiality {
            clauses: [PolicyClause {
                alternatives: [atom(kind)].into(),
            }]
            .into(),
        },
        integrity: IntegrityExpr::None,
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    };
    let policies = PlanTable::from([
        (OPEN, policy(0)),
        (
            CLAIMED,
            PolicyDef {
                integrity: IntegrityExpr::Atom { atom: atom(0) },
                ..policy(0)
            },
        ),
        (LINKED, policy(atom_kind::MODULE_POLICY)),
    ]);
    let field = |storage, floor| FieldDef {
        ty: typed(0),
        nested_path: None,
        storage,
        default: None,
        floor,
        write_ceiling: None,
    };
    let relation = |scope, fields: Vec<FieldDef>, declared_floor| RelationDef {
        row_type: ROW,
        kind: RowKind::Record,
        scope,
        fields: (0..).map(FieldId).zip(fields).collect(),
        owner_column: None,
        policies: RelationPolicies {
            declared_floor,
            ..Default::default()
        },
        allow_skip: false,
        indexes: PlanTable::new(),
        source: RelationSource::Stored,
    };
    let packed = |floor| field(StorageClass::Packed, floor);
    let presence = || field(StorageClass::Presence, None);
    let ceiling = FieldDef {
        write_ceiling: Some(OPEN),
        ..packed(None)
    };
    let required = FieldDef {
        ty: FieldType {
            requires_integrity: Some(OPEN),
            ..typed(0)
        },
        ..packed(None)
    };
    use Scope::{PerSession, PerSpace, PerUser};
    for (relation, name, local) in [
        (
            relation(PerSpace, vec![packed(None)], None),
            "PerSpace",
            false,
        ),
        (
            relation(PerUser, vec![packed(None)], None),
            "PerUser",
            false,
        ),
        (
            relation(PerSession, vec![packed(None)], None),
            "PerSession",
            true,
        ),
        (relation(PerSession, vec![], None), "PerSession", true),
        (
            relation(PerSession, vec![presence()], None),
            "Presence",
            true,
        ),
        // One other field makes the relation an ordinary one.
        (
            relation(PerSession, vec![presence(), packed(None)], None),
            "PerSession",
            true,
        ),
        // A rule on readers can be applied in the browser.
        (
            relation(PerSession, vec![packed(Some(OPEN))], Some(OPEN)),
            "PerSession",
            true,
        ),
        // A claim, a policy of a module and a rule on writers need the server.
        (
            relation(PerSession, vec![packed(Some(CLAIMED))], None),
            "PerSession",
            false,
        ),
        (
            relation(PerSession, vec![packed(None)], Some(CLAIMED)),
            "PerSession",
            false,
        ),
        (
            relation(PerSession, vec![packed(Some(LINKED))], None),
            "PerSession",
            false,
        ),
        (
            relation(PerSession, vec![packed(Some(PolicyId(9)))], None),
            "PerSession",
            false,
        ),
        (
            relation(PerSession, vec![ceiling], None),
            "PerSession",
            false,
        ),
        (
            relation(PerSession, vec![required], None),
            "PerSession",
            false,
        ),
    ] {
        assert_eq!(relation.scope_name(), name, "{relation:?}");
        assert_eq!(relation.session_local(&policies), local, "{relation:?}");
    }
}

/// Nests `inner` in one instruction of each kind that has blocks.
fn enclosed(inner: &Block) -> [Operation; 5] {
    let arm = |body: &Block| {
        let (arguments, body) = (vec![], body.clone());
        Box::new(Arm { arguments, body })
    };
    let empty = ends(Exit::Yield { value: None });
    let arms = |body: &Block| [(0, *arm(body))].into();
    [
        Operation::Block { arm: arm(inner) },
        Operation::If {
            condition: ValueId(0),
            yes: arm(&empty),
            no: arm(inner),
        },
        Operation::Loop {
            initial: vec![],
            body: Box::new(inner.clone()),
        },
        Operation::Switch {
            value: ValueId(0),
            arms: arms(inner),
            default: None,
        },
        Operation::Switch {
            value: ValueId(0),
            arms: arms(&empty),
            default: Some(arm(inner)),
        },
    ]
}

fn ends(exit: Exit) -> Block {
    Block {
        parameters: vec![],
        result: None,
        instructions: vec![],
        exit,
    }
}

fn holds(operation: Operation) -> Block {
    Block {
        instructions: vec![Instruction {
            result: None,
            operation,
        }],
        ..ends(Exit::Yield { value: None })
    }
}

/// A branch counts its target from the innermost block that encloses it, so
/// the same branch leaves an instruction or stays in it depending on how many
/// blocks of the instruction are around the branch.
#[test]
fn an_instruction_reports_how_its_blocks_can_end() {
    let branch = |depth| Branch {
        depth,
        kind: BranchKind::Leave,
        arguments: vec![],
    };
    let to = |depth| Exit::Branch {
        target: branch(depth),
    };
    let either = |yes, no| Exit::BranchIf {
        condition: ValueId(0),
        yes: branch(yes),
        no: branch(no),
    };
    let reason = ValueId(0);
    // For one enclosing block and for two: whether the exit leaves the
    // instruction.
    for (exit, leaves, throws) in [
        (Exit::Yield { value: None }, [false, false], false),
        (Exit::InvalidValue, [false, false], false),
        (Exit::Fault { reason }, [false, false], true),
        (Exit::Return { value: None }, [true, true], false),
        (to(0), [false, false], false),
        (to(1), [true, false], false),
        (to(2), [true, true], false),
        (either(0, 0), [false, false], false),
        (either(1, 0), [true, false], false),
        (either(0, 2), [true, true], false),
    ] {
        for outer in enclosed(&ends(exit.clone())) {
            assert_eq!(outer.may_leave_block(), leaves[0], "{outer:?}");
            assert_eq!(outer.may_throw(), throws, "{outer:?}");
            assert!(outer.assigned_locals().is_empty());
            for outer in enclosed(&holds(outer)) {
                assert_eq!(outer.may_leave_block(), leaves[1], "{outer:?}");
                assert_eq!(outer.may_throw(), throws, "{outer:?}");
            }
        }
    }
    let not = Operation::Not { value: reason };
    assert!(!not.may_leave_block() && !not.may_throw());
}

#[test]
fn an_instruction_reports_the_variables_that_its_blocks_assign() {
    let set = |id| Operation::LocalSet {
        local: LocalId(id),
        value: ValueId(0),
    };
    // The instruction that assigns has no block that does.
    assert!(set(1).assigned_locals().is_empty());
    for outer in enclosed(&holds(set(1))) {
        assert_eq!(outer.assigned_locals(), [LocalId(1)]);
        let mut both = holds(outer);
        both.instructions.push(Instruction {
            result: None,
            operation: set(2),
        });
        for outer in enclosed(&both) {
            let mut locals = outer.assigned_locals();
            locals.sort();
            assert_eq!(locals, [LocalId(1), LocalId(2)]);
        }
    }
}

/// `Writes::can_end` for an instruction that another one or two enclose.
#[test]
fn an_instruction_reports_whether_a_view_can_end_there() {
    let types = [TypeDef::Array { element: TypeId(1) }, TypeDef::String];
    let functions = [Function {
        signature: TypeId(0),
        kind: FunctionKind::Pure,
        locals: vec![],
        body: ends(Exit::Return { value: None }),
        effects: EffectSummary::default(),
        calls: PlanKeys::default(),
        result_label: LabelExpr::Join { terms: vec![] },
    }];
    let ends_at = |result, operation: &Operation| {
        let body = Block {
            instructions: vec![Instruction {
                result,
                operation: operation.clone(),
            }],
            ..ends(Exit::Return { value: None })
        };
        Writes::of(&functions, &types, &body).can_end(&body.instructions[0])
    };
    let string = Some(TypeId(1));
    let call = |result| Instruction {
        result,
        operation: Operation::Call {
            function: FunctionId(0),
            arguments: vec![],
        },
    };
    let (local, value) = (LocalId(0), ValueId(0));
    let set = || Instruction {
        result: None,
        operation: Operation::LocalSet { local, value },
    };
    let block = |instructions, exit| Block {
        instructions,
        ..ends(exit)
    };
    let inside = |body: &Block, result| Instruction {
        result,
        operation: enclosed(body)[0].clone(),
    };
    let done = || Exit::Yield { value: None };
    let empty = ends(done());
    let next = ends(Exit::Branch {
        target: Branch {
            depth: 1,
            kind: BranchKind::Continue,
            arguments: vec![],
        },
    });
    let faulty = ends(Exit::Fault { reason: value });
    // What each block does to an instruction around it that gives no value, and
    // to one that gives a value.
    for (body, statement, expression) in [
        // A statement that changes nothing.
        (block(vec![call(string)], done()), true, false),
        // One that changes a variable, and what can fail in it.
        (block(vec![set()], done()), false, false),
        (block(vec![call(string), set()], done()), false, false),
        (block(vec![call(None), set()], done()), true, false),
        (
            block(vec![inside(&empty, None), set()], done()),
            true,
            false,
        ),
        (
            block(vec![inside(&empty, string), set()], done()),
            false,
            false,
        ),
        (
            block(vec![inside(&next, None), set()], done()),
            false,
            false,
        ),
        (
            block(vec![inside(&faulty, None), set()], done()),
            true,
            false,
        ),
        (
            block(vec![set()], Exit::Fault { reason: value }),
            true,
            false,
        ),
        (block(vec![set()], Exit::Return { value: None }), true, true),
    ] {
        for outer in enclosed(&body) {
            for outer in enclosed(&holds(outer.clone())).into_iter().chain([outer]) {
                assert_eq!(ends_at(None, &outer), statement, "{outer:?}");
                assert_eq!(ends_at(string, &outer), expression, "{outer:?}");
            }
        }
    }
    assert!(ends_at(None, &call(None).operation));
    assert!(!ends_at(string, &call(None).operation));
    assert!(!ends_at(None, &set().operation));
    // Too much code to follow counts as code that can end the view.
    for (length, ends) in [(100, false), (MAX_WRITE_STEPS as usize, true)] {
        let mut long = vec![call(string); length];
        long.push(set());
        let outer = &enclosed(&block(long, done()))[0];
        assert_eq!(ends_at(None, outer), ends, "{length}");
    }
    // It changes a list that a variable held before it, but not one of its own.
    let list = |operation| Instruction {
        result: Some(TypeId(0)),
        operation,
    };
    let pop = || Instruction {
        result: None,
        operation: Operation::ArrayPop { array: value },
    };
    for (made, expected) in [
        (Operation::LocalGet { local }, false),
        (Operation::ArrayNew { elements: vec![] }, true),
    ] {
        for outer in enclosed(&block(vec![list(made), pop()], done())) {
            assert_eq!(ends_at(None, &outer), expected, "{outer:?}");
        }
    }
    // A list that the function receives is from before it too.
    let body = Block {
        parameters: vec![TypeId(0)],
        ..block(vec![pop()], done())
    };
    let writes = Writes::of(&functions, &types, &body);
    assert!(!writes.can_end(&body.instructions[0]));
    // Calls of the same function in different outer statements do not
    // share their writes. The second call changes only a list it just made.
    let mut callee = functions[0].clone();
    callee.body = body;
    let remove = || Instruction {
        result: None,
        operation: Operation::Call {
            function: FunctionId(0),
            arguments: vec![value],
        },
    };
    let fresh = list(Operation::ArrayNew { elements: vec![] });
    let own = inside(&block(vec![fresh, remove()], done()), None);
    let body = Block {
        parameters: vec![TypeId(0)],
        ..block(vec![remove(), own], done())
    };
    let writes = Writes::of(&[callee], &types, &body);
    assert!(writes.changes(&body.instructions[0]));
    assert!(!writes.changes(&body.instructions[1]));
    // A loop starts with a list of its own and goes on with the received one.
    for (kind, given, expected) in [
        (BranchKind::Continue, 2, false),
        (BranchKind::Leave, 0, true),
    ] {
        let target = Branch {
            depth: 0,
            kind,
            arguments: vec![ValueId(1); given],
        };
        let round = Block {
            parameters: vec![TypeId(0); 2],
            ..block(vec![pop()], Exit::Branch { target })
        };
        let own = list(Operation::ArrayNew { elements: vec![] });
        let turn = Operation::Loop {
            initial: vec![ValueId(1), ValueId(0)],
            body: Box::new(round),
        };
        let turn = Instruction {
            result: None,
            operation: turn,
        };
        let both = Operation::Block {
            arm: Box::new(Arm {
                arguments: vec![ValueId(0)],
                body: Block {
                    parameters: vec![TypeId(0)],
                    ..block(vec![own, turn], done())
                },
            }),
        };
        let body = Block {
            parameters: vec![TypeId(0)],
            ..block(
                vec![Instruction {
                    result: None,
                    operation: both,
                }],
                done(),
            )
        };
        let writes = Writes::of(&functions, &types, &body);
        assert_eq!(writes.can_end(&body.instructions[0]), expected);
    }
}

// A policy on data names its module's rules by this digest. Rules that differ
// in any part must not share one.
#[test]
fn a_policy_digest_covers_every_part_of_its_rules() {
    let export = |symbol: &str| WitnessStep::Export {
        symbol: symbol.into(),
    };
    let through =
        |chain: Vec<WitnessStep>, to_seal| ExchangeGuard::Transformation { chain, to_seal };
    let reader = |variable: &str| ExchangeGuard::Reader {
        variable: variable.into(),
    };
    let policy = |module, symbol: &str, rules: &[(&str, ExchangeGuard)]| ModulePolicy {
        module: [module; 32],
        symbol: symbol.into(),
        rules: rules
            .iter()
            .map(|(name, guard)| ExchangeRule {
                name: (*name).into(),
                guard: guard.clone(),
            })
            .collect(),
    };
    let long = "release".repeat(10);
    let chain = vec![export("summary"), export("redact")];
    let sealed = vec![export("summary"), WitnessStep::CustodySeal];
    let policies = [
        policy(1, "Release", &[("read", reader("viewer"))]),
        policy(2, "Release", &[("read", reader("viewer"))]),
        policy(1, "Publish", &[("read", reader("viewer"))]),
        policy(1, &long, &[("read", reader("viewer"))]),
        policy(1, "Release", &[("show", reader("viewer"))]),
        policy(1, "Release", &[("read", reader("member"))]),
        policy(1, "Release", &[("read", through(chain.clone(), false))]),
        policy(1, "Release", &[("read", through(chain.clone(), true))]),
        policy(
            1,
            "Release",
            &[("read", through(chain[..1].to_vec(), false))],
        ),
        policy(1, "Release", &[("read", through(sealed.clone(), false))]),
        policy(
            1,
            "Release",
            &[
                ("read", reader("viewer")),
                ("share", through(chain.clone(), false)),
            ],
        ),
        policy(
            1,
            "Release",
            &[
                ("share", through(chain.clone(), false)),
                ("read", reader("viewer")),
            ],
        ),
    ];
    let digests: PlanKeys<_> = policies.iter().map(|p| p.digest().unwrap()).collect();
    assert_eq!(digests.len(), policies.len());

    let both = &policies[10];
    let named: Vec<_> = both.transformations().cloned().collect();
    assert_eq!(named, ["summary".into(), "redact".into()]);
    assert!(both.mentions(&"redact".into()));
    assert!(!both.mentions(&"viewer".into()));

    let unordered = vec![WitnessStep::CustodySeal, export("summary")];
    let early = vec![
        export("summary"),
        WitnessStep::CustodySeal,
        export("redact"),
    ];
    let deep = vec![export("summary"); 5];
    for refused in [
        policy(0, "Release", &[("read", reader("viewer"))]),
        policy(1, "Release", &[]),
        policy(1, "", &[("read", reader("viewer"))]),
        policy(1, "Release", &[("", reader("viewer"))]),
        policy(1, "Release", &[("read", reader(""))]),
        policy(1, "Release", &[("read", through(vec![], false))]),
        policy(1, "Release", &[("read", through(unordered, false))]),
        policy(1, "Release", &[("read", through(early, false))]),
        policy(1, "Release", &[("read", through(deep, false))]),
    ] {
        assert_eq!(refused.digest(), None, "{refused:?}");
    }
}

#[test]
fn only_a_module_policy_atom_refers_to_a_module() {
    let atom = PolicyAtom {
        kind: atom_kind::MODULE_POLICY,
        parameters: vec![
            AtomParameter::Digest { bytes: [1; 32] },
            AtomParameter::Text {
                value: "Release".into(),
            },
            AtomParameter::Digest { bytes: [2; 32] },
        ],
        guards: PlanTable::new(),
        evidence: PlanTable::new(),
    };
    let reference = (&[1; 32], &"Release".into(), &[2; 32]);
    assert_eq!(atom.module_reference(), Some(reference));

    let mut other = atom.clone();
    other.kind = atom_kind::AUTHORED_BY;
    assert_eq!(other.module_reference(), None);
    let mut short = atom;
    short.parameters.pop();
    assert_eq!(short.module_reference(), None);
}

#[test]
fn only_the_date_and_a_time_bucket_have_a_period() {
    let bucket = |seconds| ViewInput::TimeBucket { seconds };
    assert_eq!(ViewInput::CurrentDate.period(), Some(86_400));
    assert_eq!(bucket(3600).period(), Some(3600));
    // The verifier refuses this bucket. Without a length it never ends.
    assert_eq!(bucket(0).period(), None);
    assert_eq!(ViewInput::Viewer.period(), None);
    let expiry = ViewInput::NextExpiry { relation: RELATION };
    assert_eq!(expiry.period(), None);
}
