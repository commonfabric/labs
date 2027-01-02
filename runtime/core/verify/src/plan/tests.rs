use std::{cell::RefCell, collections::BTreeSet};

use super::{reasons::*, *};

mod charges;
mod lookups;
mod members;
mod prediction;
mod requests;

const UNIT: TypeId = TypeId(0);
const BOOL: TypeId = TypeId(1);
const INT: TypeId = TypeId(2);
const ROW: TypeId = TypeId(3);
const ROW_REF: TypeId = TypeId(4);
const WRITABLE: TypeId = TypeId(5);
const HANDLER_SIG: TypeId = TypeId(6);
const EVENT_SIG: TypeId = TypeId(7);
const NO_ARGS: TypeId = TypeId(8);
const TIME: TypeId = TypeId(9);
const NUMBER: TypeId = TypeId(10);
const STRING: TypeId = TypeId(11);
const NULL: TypeId = TypeId(12);
const RELATION: RelationId = RelationId(0);
const FIELD: FieldId = FieldId(0);
const REF_PARAM: ParameterId = ParameterId(1);
const FIELD_PARAM: ParameterId = ParameterId(2);
const HANDLE: HandlerId = HandlerId(0);
const RECEIVE: HandlerId = HandlerId(1);
const EFFECT: EffectId = EffectId(0);
const QUERY: QueryId = QueryId(0);
const VIEW: ViewId = ViewId(0);
const TEMPLATE: TemplateId = TemplateId(0);
const POLICY: PolicyId = PolicyId(0);
const SITE: SiteId = SiteId([1; 32]);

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

fn function(signature: TypeId, parameters: Vec<TypeId>, kind: FunctionKind) -> Function {
    Function {
        signature,
        kind,
        locals: vec![],
        effects: EffectSummary::default(),
        calls: PlanKeys::new(),
        result_label: LabelExpr::Dynamic,
        body: Block {
            parameters,
            result: None,
            instructions: vec![],
            exit: Exit::Return { value: None },
        },
    }
}

fn fixture() -> ExecutablePlan {
    let types = vec![
        TypeDef::Unit,
        TypeDef::Bool,
        TypeDef::Int,
        TypeDef::Row {
            fields: PlanTable::from([(FIELD, field(INT))]),
        },
        TypeDef::Reference {
            kind: RefKind::RowRef { row_type: ROW },
        },
        TypeDef::Reference {
            kind: RefKind::Writable {
                row_type: ROW,
                field: FIELD,
            },
        },
        TypeDef::Signature {
            parameters: vec![ROW, ROW_REF, WRITABLE],
            result: UNIT,
        },
        TypeDef::Signature {
            parameters: vec![ROW],
            result: UNIT,
        },
        TypeDef::Signature {
            parameters: vec![],
            result: UNIT,
        },
        TypeDef::Time,
        TypeDef::Number,
        TypeDef::String,
        TypeDef::Null,
    ];
    let relation = RelationDef {
        row_type: ROW,
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        source: RelationSource::Stored,
        fields: PlanTable::from([(
            FIELD,
            FieldDef {
                ty: field(INT),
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
    };
    let input = |ty| InputDef {
        wish: None,
        scope: None,
        ty,
        default: None,
        requires_integrity: None,
        kind: InputKind::Reference {
            reads: PlanKeys::from([FIELD]),
            writes: PlanKeys::from([FIELD]),
        },
    };
    let handler = |function, state| HandlerDef {
        function,
        argument_row_type: ROW,
        result: UNIT,
        state,
        exported_verb: None,
        bound: false,
        effects: EffectSummary::default(),
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
            lineage: LineageId([0; 32]),
        },
        types,
        relations: PlanTable::from([(RELATION, relation)]),
        inputs: PlanTable::from([(InputId(0), input(ROW_REF)), (InputId(1), input(WRITABLE))]),
        queries: PlanTable::new(),
        views: PlanTable::new(),
        constants: vec![
            Constant::Value {
                ty: INT,
                value: Literal::Int { value: 1 },
            },
            Constant::Regex {
                source: "a+".into(),
                global: true,
                ignore_case: true,
                multiline: true,
                dot_all: true,
                unicode: true,
            },
            Constant::Value {
                ty: UNIT,
                value: Literal::Unit,
            },
        ],
        functions: vec![
            function(
                HANDLER_SIG,
                vec![ROW, ROW_REF, WRITABLE],
                FunctionKind::Handler,
            ),
            function(EVENT_SIG, vec![ROW], FunctionKind::Handler),
            function(NO_ARGS, vec![], FunctionKind::Pure),
        ],
        handlers: PlanTable::from([
            (
                HANDLE,
                handler(
                    FunctionId(0),
                    PlanTable::from([(REF_PARAM, InputId(0)), (FIELD_PARAM, InputId(1))]),
                ),
            ),
            (RECEIVE, handler(FunctionId(1), PlanTable::new())),
        ]),
        rules: PlanTable::new(),
        effects: PlanTable::from([(
            EFFECT,
            EffectDef {
                sink: "sink".into(),
                request: FunctionId(2),
                response: ROW,
                repeatable: false,
                receiver: RECEIVE,
                request_label: LabelExpr::Dynamic,
            },
        )]),
        templates: PlanTable::new(),
        sub_plans: PlanTable::new(),
        policies: PlanTable::from([(
            POLICY,
            PolicyDef {
                confidentiality: Confidentiality {
                    clauses: PlanKeys::new(),
                },
                integrity: IntegrityExpr::None,
                authorship: None,
                represented_principal: None,
                authorized_writers: None,
            },
        )]),
        labels: PlanTable::new(),
        interface: InterfaceDef::default(),
    }
}

fn mutation(
    plan: &ExecutablePlan,
    expected: PlanRejection,
    change: impl FnOnce(&mut ExecutablePlan),
) {
    verify_plan(plan).expect("baseline passes verification");
    let mut changed = plan.clone();
    change(&mut changed);
    assert_rejection(verify_plan(&changed).unwrap_err(), expected);
}

#[test]
fn replacing_a_required_record_field_needs_a_present_value_of_the_right_case() {
    let mut plan = fixture();
    let choice = TypeId(plan.types.len() as u32);
    let optional = TypeId(choice.0 + 1);
    let object = TypeId(choice.0 + 2);
    plan.types.extend([
        TypeDef::Union {
            cases: PlanTable::from([(0, INT), (1, BOOL)]),
        },
        TypeDef::Optional { value: INT },
        TypeDef::Record {
            fields: PlanTable::from([(0, field(INT))]),
        },
    ]);
    let read = |tag| {
        instruction(
            Some(INT),
            Operation::UnionGet {
                union: ValueId(4),
                tag,
            },
        )
    };
    let replace = |value| {
        instruction(
            Some(object),
            Operation::RecordWith {
                record: ValueId(6),
                fields: vec![RecordEntry { field: 0, value }],
            },
        )
    };
    plan.functions[0].body.instructions = vec![
        instruction(
            Some(INT),
            Operation::Constant {
                constant: ConstantId(0),
            },
        ),
        instruction(
            Some(choice),
            Operation::UnionNew {
                tag: 0,
                value: ValueId(3),
            },
        ),
        read(0),
        instruction(Some(object), record(0, ValueId(3))),
        instruction(Some(optional), Operation::OptionalNone),
        replace(ValueId(5)),
    ];
    mutation(&plan, UnprovenProjection, |plan| {
        plan.functions[0].body.instructions[2] = read(1);
    });
    mutation(&plan, OperandType, |plan| {
        plan.functions[0].body.instructions[5] = replace(ValueId(7));
    });
}

/// The runtime fills in the declared default of a field that a new row's
/// record leaves out. Nothing else can use such a record.
#[test]
fn a_new_row_can_leave_out_a_field_with_a_default() {
    let mut plan = fixture();
    let creation = |record| {
        instruction(
            Some(ROW_REF),
            Operation::RowCreate {
                relation: RELATION,
                site: SITE,
                record,
            },
        )
    };
    plan.functions[0].effects.creates.insert(RELATION);
    plan.handlers.get_mut(&HANDLE).unwrap().effects = plan.functions[0].effects.clone();
    plan.functions[0].body.instructions = vec![
        instruction(Some(ROW), Operation::RecordNew { fields: vec![] }),
        creation(ValueId(3)),
    ];
    mutation(&plan, OperandType, |plan| {
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        relation.fields.get_mut(&FIELD).unwrap().default = None;
    });
    mutation(&plan, OperandType, |plan| {
        let instructions = &mut plan.functions[0].body.instructions;
        instructions[1] = instruction(Some(ROW), Operation::Copy { value: ValueId(3) });
        instructions.push(creation(ValueId(4)));
    });

    // An optional operand also needs a default and cannot pass for a
    // complete row even though the field occurs in the record.
    let mut conditional = plan.clone();
    let optional = TypeId(conditional.types.len() as u32);
    conditional.types.push(TypeDef::Optional { value: INT });
    conditional.functions[0].body.instructions = vec![
        instruction(Some(optional), Operation::OptionalNone),
        instruction(
            Some(ROW),
            Operation::RecordNew {
                fields: vec![RecordEntry {
                    field: FIELD.0,
                    value: ValueId(3),
                }],
            },
        ),
        creation(ValueId(4)),
    ];
    mutation(&conditional, OperandType, |plan| {
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        relation.fields.get_mut(&FIELD).unwrap().default = None;
    });
    mutation(&conditional, OperandType, |plan| {
        plan.functions[0].body.instructions[2] =
            instruction(Some(ROW), Operation::Copy { value: ValueId(4) });
    });
    mutation(&conditional, OperandType, |plan| {
        plan.types[optional.0 as usize] = TypeDef::Optional { value: BOOL };
    });

    // A nested block receives the record too, and can only create the row.
    let next = |arguments| Exit::Branch {
        target: Branch {
            depth: 0,
            kind: BranchKind::Continue,
            arguments,
        },
    };
    plan.functions[0].body.instructions[1] = instruction(
        None,
        Operation::Loop {
            initial: vec![ValueId(3), ValueId(0)],
            body: Box::new(Block {
                parameters: vec![ROW, ROW],
                result: None,
                instructions: vec![creation(ValueId(0))],
                exit: next(vec![ValueId(0), ValueId(1)]),
            }),
        },
    );
    let refused = |reason, change: &dyn Fn(&mut Block)| {
        mutation(&plan, reason, |plan| {
            let Operation::Loop { body, .. } =
                &mut plan.functions[0].body.instructions[1].operation
            else {
                unreachable!()
            };
            change(body);
        });
    };
    refused(OperandType, &|body| {
        body.instructions = vec![instruction(
            Some(ROW),
            Operation::Copy { value: ValueId(0) },
        )];
    });
    // The second parameter was a complete record in the first iteration.
    refused(LoopSignature, &|body| {
        body.exit = next(vec![ValueId(0), ValueId(0)]);
    });
}

#[test]
fn t_share_13_rejects_ambiguous_or_missing_role_targets() {
    let mut plan = fixture();
    plan.interface.owner_handlers.insert(HANDLE);
    mutation(&plan, FunctionSignature, |plan| {
        plan.interface.sender_handlers.insert(HANDLE);
    });
    let absent = HandlerId(u32::MAX);
    mutation(&plan, UnknownHandler(absent), |plan| {
        plan.interface.owner_handlers.insert(absent);
    });
}

#[test]
fn t_lang_26_rejects_a_role_instruction_in_a_handler() {
    mutation(&fixture(), InvalidBinding, |plan| {
        let handler = plan
            .functions
            .iter_mut()
            .find(|f| f.kind == FunctionKind::Handler)
            .unwrap();
        handler.body.instructions.push(instruction(
            Some(STRING),
            Operation::MyRole {
                viewer: ValueId(0),
                reference: None,
            },
        ));
    });
}

fn add_read(plan: &mut ExecutablePlan) {
    let signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: vec![ROW],
        result: BOOL,
    });
    let mut predicate = function(signature, vec![ROW], FunctionKind::Pure);
    predicate.effects.reads.relations.insert(RELATION);
    predicate.effects.reads.fields.insert(FieldUse {
        relation: RELATION,
        field: FIELD,
    });
    predicate.body.instructions = vec![
        instruction(
            Some(INT),
            Operation::RowGet {
                row: ValueId(0),
                field: FIELD,
            },
        ),
        instruction(
            Some(BOOL),
            Operation::IntCompare {
                op: Comparison::Equal,
                left: ValueId(1),
                right: ValueId(1),
            },
        ),
    ];
    predicate.body.exit = Exit::Return {
        value: Some(ValueId(2)),
    };
    plan.functions.push(predicate);
}

fn query_fixture() -> ExecutablePlan {
    let mut plan = fixture();
    add_read(&mut plan);
    let edge = |index| QueryEdge {
        node: NodeId(index),
        row_type: ROW,
    };
    let inputs = PlanKeys::from([ViewInput::Relation { relation: RELATION }]);
    plan.queries.insert(
        QUERY,
        QueryDef {
            parameters: vec![],
            nodes: vec![
                QueryNode {
                    row_type: ROW,
                    operator: Operator::Scan { relation: RELATION },
                },
                QueryNode {
                    row_type: ROW,
                    operator: Operator::Filter {
                        from: edge(0),
                        predicate: FunctionId(3),
                    },
                },
            ],
            output: edge(1),
            viewer_dependent: false,
            inputs: inputs.clone(),
            identity: ElementIdentity::Input { from: NodeId(0) },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Incremental,
            guards: vec![],
        },
    );
    plan.views.insert(
        VIEW,
        ViewDef {
            query: QUERY,
            row_type: ROW,
            demand: Demand::Maintained,
            inputs,
            kept: None,
            template: Some(TEMPLATE),
            label: LabelExpr::Declared { policy: POLICY },
        },
    );
    plan.interface.outputs.insert(
        VIEW,
        ExportOutput {
            name: ExportName {
                current: "view".into(),
                former: PlanKeys::new(),
            },
            row_type: ROW,
            fields: PlanTable::new(),
            label: LabelExpr::Dynamic,
        },
    );
    plan.handlers.get_mut(&RECEIVE).unwrap().bound = true;
    plan.templates.insert(
        TEMPLATE,
        PlanTemplate::from(TemplateDef {
            view: VIEW,
            holes: PlanTable::new(),
            root: TemplateNode::Element {
                tag: "button".into(),
                attributes: PlanTable::new(),
                children: vec![],
                events: PlanTable::from([(
                    "click".into(),
                    EventBinding {
                        target: EventBindingTarget::Handler { handler: RECEIVE },
                        argument_row_type: ROW,
                        arguments: PlanTable::from([(
                            FIELD,
                            EventArgument::Column { field: FIELD },
                        )]),
                        lookups: vec![],
                        session_reads: PlanKeys::new(),
                        prediction: Prediction::ConfirmedOnly,
                    },
                )]),
            },
        }),
    );
    plan
}

#[test]
fn t_life_15_source_uses_the_installed_hash_and_lineage_after_reload() {
    use crate::PlanSource;

    let mut plan = fixture();
    let install = |plan: &ExecutablePlan| {
        let bytes = encode_executable(plan).unwrap();
        let installed = InstalledPlan::install(&bytes, executable_hash(plan).unwrap()).unwrap();
        PlanSource::new(&installed.verified(), [5; 32])
    };
    let first = install(&plan);
    plan.header.language_version += 1;
    let second = install(&plan);
    assert_ne!(first.plan_hash, second.plan_hash);
    assert_eq!(second.lineage, plan.header.lineage);
    assert_eq!(second.bundle_hash, first.bundle_hash);
    assert_eq!(second, install(&plan));
}

#[test]
fn installation_recomputes_the_canonical_hash() {
    let plan = fixture();
    let hash = executable_hash(&plan).unwrap();
    let bytes = encode_executable(&plan).unwrap();
    let installed = InstalledPlan::install(&bytes, hash).unwrap();
    assert_eq!(installed.verified().hash(), hash);
    assert_eq!(installed.verified().executable(), &plan);
    let mut changed = plan;
    changed.header.lineage.0[0] ^= 1;
    let changed = encode_executable(&changed).unwrap();
    assert_rejection(
        InstalledPlan::install(&changed, hash).unwrap_err(),
        HashMismatch,
    );
}

#[test]
fn encoding_bounds_and_noncanonical_numbers() {
    let mut plan = fixture();
    let long = Text::from_utf16(&vec![b'a' as u16; crate::MAX_STRING_UNITS + 1]);
    plan.constants.push(Constant::Value {
        ty: STRING,
        value: Literal::String { value: "".into() },
    });
    mutation(&plan, SizeLimit, |plan| {
        plan.constants[3] = Constant::Value {
            ty: STRING,
            value: Literal::String { value: long },
        };
    });
    let number = Constant::Value {
        ty: NUMBER,
        value: Literal::Number {
            value: Number::new(f64::NAN),
        },
    };
    plan.constants.push(number);
    let hash = executable_hash(&plan).unwrap();
    let mut bytes = encode_executable(&plan).unwrap();
    let nan = Number::new(f64::NAN).bits().to_be_bytes();
    let offset = bytes
        .windows(nan.len())
        .position(|window| window == nan)
        .unwrap();
    bytes[offset + 7] ^= 1;
    assert_rejection(
        InstalledPlan::install(&bytes, hash).unwrap_err(),
        NonCanonicalFloat,
    );
    mutation(&plan, Encoding(CodecError::UnsupportedFormat), |plan| {
        plan.header.format_version += 1
    });
}

#[test]
fn regexp_literals_use_the_same_subset_and_limits_as_oplib() {
    let plan = fixture();
    for pattern in [r"(?=a)", r"(a)\1", r"a{99999999}", r"\p{Bogus}"] {
        let source: Text = pattern.into();
        let reason = commonfabric_core_oplib::validate_regexp(
            &source.to_utf16(),
            &"gimsu".encode_utf16().collect::<Vec<_>>(),
        )
        .unwrap_err();
        required_mutation("CORE-50 regexp dialect", || {
            mutation(&plan, InvalidRegExp(ConstantId(1), reason), |plan| {
                let Constant::Regex {
                    source: original, ..
                } = &mut plan.constants[1]
                else {
                    unreachable!()
                };
                *original = source;
            });
        });
    }
}

#[test]
fn collection_keys_require_scalars_through_optionals_and_unions() {
    let mut plan = fixture();
    let leaf = TypeId(plan.types.len() as u32);
    let union = TypeId(leaf.0 + 1);
    let key = TypeId(leaf.0 + 2);
    plan.types.extend([
        TypeDef::String,
        TypeDef::Union {
            cases: [(0, leaf), (1, NUMBER)].into(),
        },
        TypeDef::Optional { value: union },
    ]);
    for collection in [
        TypeDef::Set { element: key },
        TypeDef::Map { key, value: INT },
    ] {
        plan.types.push(collection);
        for compound in [
            TypeDef::Array { element: INT },
            TypeDef::Record {
                fields: [(0, field(INT))].into(),
            },
        ] {
            mutation(&plan, OperandType, |changed| {
                changed.types[leaf.0 as usize] = compound;
            });
        }
        plan.types.pop();
    }
}

#[test]
fn durable_schemas_reject_nested_local_collections() {
    let mut plan = fixture();
    let leaf = TypeId(plan.types.len() as u32);
    let union = TypeId(leaf.0 + 1);
    let array = TypeId(leaf.0 + 2);
    let request = TypeId(leaf.0 + 3);
    let signature = TypeId(leaf.0 + 4);
    plan.types.extend([
        TypeDef::Int,
        TypeDef::Union {
            cases: PlanTable::from([(0, leaf), (1, UNIT)]),
        },
        TypeDef::Array { element: union },
        TypeDef::Record {
            fields: PlanTable::from([(0, field(array))]),
        },
        TypeDef::Signature {
            parameters: vec![],
            result: request,
        },
    ]);
    let producer = &mut plan.functions[2];
    producer.signature = signature;
    producer.body.instructions = vec![
        instruction(Some(array), Operation::ArrayNew { elements: vec![] }),
        instruction(
            Some(request),
            Operation::RecordNew {
                fields: vec![RecordEntry {
                    field: 0,
                    value: ValueId(0),
                }],
            },
        ),
    ];
    producer.body.exit = Exit::Return {
        value: Some(ValueId(1)),
    };

    for collection in [
        TypeDef::Map {
            key: INT,
            value: INT,
        },
        TypeDef::Set { element: INT },
    ] {
        required_mutation("LANG-96 nested durable collection", || {
            mutation(&plan, StoredCollection(leaf), |changed| {
                changed.types[leaf.0 as usize] = collection.clone();
            });
        });
        let durable_input = InputId(14);
        let mut stored = plan.clone();
        stored.effects.clear();
        stored.inputs.insert(
            durable_input,
            InputDef {
                wish: None,
                scope: None,
                ty: request,
                kind: InputKind::Value,
                default: None,
                requires_integrity: None,
            },
        );
        mutation(&stored, StoredCollection(leaf), |changed| {
            changed.types[leaf.0 as usize] = collection;
        });
    }
}

#[test]
fn refuses_forged_reference_literals() {
    let mut plan = fixture();
    let bytes = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Bytes);
    for (check, ty, value) in [
        ("T-DATA-3 integer", INT, Literal::Int { value: 1 }),
        (
            "T-DATA-3 string",
            STRING,
            Literal::String {
                value: "row".into(),
            },
        ),
        (
            "T-DATA-3 bytes",
            bytes,
            Literal::Bytes {
                value: Bytes(vec![1]),
            },
        ),
    ] {
        plan.constants.push(Constant::Value { ty, value });
        required_mutation(check, || {
            mutation(&plan, InvalidReferenceOrigin, |plan| {
                let Some(Constant::Value { ty, .. }) = plan.constants.last_mut() else {
                    unreachable!()
                };
                *ty = ROW_REF;
            });
        });
        plan.constants.pop();
    }
}

#[test]
fn schema_and_reference_mutations() {
    let mut plan = fixture();
    mutation(&plan, InvalidFieldLayout, |plan| {
        plan.relations
            .get_mut(&RELATION)
            .unwrap()
            .fields
            .get_mut(&FIELD)
            .unwrap()
            .ty
            .optional = true;
    });
    mutation(&plan, UnknownField(FieldId(900)), |plan| {
        plan.types[WRITABLE.0 as usize] = TypeDef::Reference {
            kind: RefKind::Writable {
                row_type: ROW,
                field: FieldId(900),
            },
        };
    });
    mutation(&plan, InvalidReferenceKind, |plan| {
        plan.types[ROW_REF.0 as usize] = TypeDef::Reference {
            kind: RefKind::FieldRef {
                row_type: ROW,
                field: FIELD,
            },
        };
    });
    mutation(&plan, UnknownInterface(InterfaceId(3)), |plan| {
        plan.types.push(TypeDef::Reference {
            kind: RefKind::Members {
                interface: InterfaceId(3),
            },
        });
    });
    mutation(&plan, RecursiveValueType, |plan| {
        let ty = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Array { element: ty });
    });
    mutation(&plan, TypeDepth, |plan| {
        let mut ty = INT;
        for _ in 0..50 {
            plan.types.push(TypeDef::Array { element: ty });
            ty = TypeId(plan.types.len() as u32 - 1);
        }
    });
    mutation(&plan, InvalidAvailability, |plan| {
        let available = TypeId(plan.types.len() as u32);
        plan.types.extend([
            TypeDef::Available { value: INT },
            TypeDef::Available { value: available },
        ]);
    });
    let record = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Record {
        fields: PlanTable::from([(4, field(INT))]),
    });
    let root = FieldId(4);
    let leaf = FieldId(5);
    let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.insert(root, field(record));
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    for (id, ty, nested_path) in [
        (root, field(record), None),
        (
            leaf,
            field(INT),
            Some(NestedPath {
                root,
                members: vec![NestedMember::RecordField { slot: 4 }],
            }),
        ),
    ] {
        relation.fields.insert(
            id,
            FieldDef {
                ty,
                nested_path,
                storage: StorageClass::Column,
                default: None,
                floor: None,
                write_ceiling: None,
            },
        );
    }
    mutation(&plan, InvalidNestedPath, |plan| {
        let slot = plan
            .relations
            .get_mut(&RELATION)
            .unwrap()
            .fields
            .get_mut(&leaf)
            .unwrap();
        slot.nested_path.as_mut().unwrap().members[0] = NestedMember::RecordField { slot: 100 };
    });
}

#[test]
fn query_export_and_template_mutations() {
    let plan = query_fixture();
    mutation(&plan, UnknownRelation(RelationId(7)), |plan| {
        plan.queries.get_mut(&QUERY).unwrap().nodes[0].operator = Operator::Scan {
            relation: RelationId(7),
        };
    });
    mutation(&plan, UnknownInput(InputId(9)), |plan| {
        plan.queries.get_mut(&QUERY).unwrap().nodes[0].operator = Operator::Input {
            input: InputId(9),
            arguments: PlanTable::new(),
        };
    });
    mutation(&plan, UnknownQuery(QueryId(9)), |plan| {
        plan.views.get_mut(&VIEW).unwrap().query = QueryId(9)
    });
    mutation(&plan, UnknownView(ViewId(9)), |plan| {
        plan.templates.get_mut(&TEMPLATE).unwrap().view = ViewId(9)
    });
    mutation(&plan, UnknownTemplate(TemplateId(9)), |plan| {
        plan.views.get_mut(&VIEW).unwrap().template = Some(TemplateId(9))
    });
    mutation(&plan, QueryDependencyOrder, |plan| {
        let Operator::Filter { from, .. } =
            &mut plan.queries.get_mut(&QUERY).unwrap().nodes[1].operator
        else {
            unreachable!()
        };
        from.node = NodeId(1);
    });
    mutation(&plan, QueryEdgeType, |plan| {
        plan.queries.get_mut(&QUERY).unwrap().output.row_type = INT
    });
    mutation(&plan, QueryOperatorType, |plan| {
        plan.queries.get_mut(&QUERY).unwrap().nodes[0].row_type = INT
    });
    mutation(&plan, ViewType, |plan| {
        plan.interface.outputs.get_mut(&VIEW).unwrap().row_type = INT
    });
    mutation(&plan, QueryIdentity, |plan| {
        plan.queries.get_mut(&QUERY).unwrap().identity = ElementIdentity::Input { from: NodeId(9) }
    });
    mutation(&plan, QueryRowSetMode, |plan| {
        plan.queries.get_mut(&QUERY).unwrap().row_set_mode = RowSetMode::Skip
    });
    mutation(&plan, QueryViewerDependency, |plan| {
        plan.queries
            .get_mut(&QUERY)
            .unwrap()
            .inputs
            .insert(ViewInput::Viewer);
    });
    mutation(&plan, UndeclaredQueryInput, |plan| {
        plan.queries.get_mut(&QUERY).unwrap().inputs.clear()
    });
    mutation(&plan, UnknownField(FieldId(9)), |plan| {
        plan.templates.get_mut(&TEMPLATE).unwrap().holes.insert(
            HoleId(9),
            Hole {
                field: FieldId(9),
                ty: INT,
                sink: SinkClass::Text,
            },
        );
    });
    mutation(&plan, UnknownHole(HoleId(9)), |plan| {
        plan.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Hole { hole: HoleId(9) };
    });
    mutation(&plan, DuplicateReviewedTemplate, |plan| {
        plan.interface.reviewed_writers.insert(HANDLE);
        event_mut(plan).target = EventBindingTarget::Reviewed {
            handler: HANDLE,
            node: 0,
            discloses: Default::default(),
        };
        plan.templates
            .insert(TemplateId(9), plan.templates[&TEMPLATE].clone());
    });
    mutation(&plan, InvalidEventBinding, |plan| {
        event_mut(plan).arguments.clear()
    });
    mutation(&plan, UnknownHandler(HandlerId(9)), |plan| {
        event_mut(plan).target = EventBindingTarget::Handler {
            handler: HandlerId(9),
        };
    });
}

#[test]
fn bound_mark_must_match_direct_and_reference_bindings() {
    let mut plan = query_fixture();
    for id in [RECEIVE, HANDLE] {
        mutation(&plan, InvalidBoundHandler(id), |plan| {
            let handler = plan.handlers.get_mut(&id).unwrap();
            handler.bound = !handler.bound;
        });
    }
    plan.types.push(TypeDef::Reference {
        kind: RefKind::Verb {
            signature: EVENT_SIG,
        },
    });
    event_mut(&mut plan).target = EventBindingTarget::VerbRef {
        reference: Binding::Verb {
            handler: RECEIVE,
            state: Default::default(),
        },
    };
    verify_plan(&plan).unwrap();
    mutation(&plan, InvalidBoundHandler(RECEIVE), |plan| {
        plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
    });
}

fn event_mut(plan: &mut ExecutablePlan) -> &mut EventBinding {
    let (TemplateNode::Element { events, .. } | TemplateNode::Component { events, .. }) =
        &mut plan.templates.get_mut(&TEMPLATE).unwrap().root
    else {
        unreachable!()
    };
    events.values_mut().next().unwrap()
}

#[test]
fn verifies_scalar_payloads_and_reserves_handles_for_references() {
    let mut plan = query_fixture();
    event_mut(&mut plan).arguments.insert(
        FIELD,
        EventArgument::Payload {
            name: "count".into(),
        },
    );
    let bytes = encode_executable(&plan).unwrap();
    let plan = decode_executable(&bytes).unwrap();
    verify_plan(&plan).unwrap();
    mutation(&plan, InvalidEventBinding, |plan| {
        event_mut(plan)
            .arguments
            .insert(FIELD, EventArgument::Payload { name: "".into() });
    });
    mutation(&plan, InvalidReferenceOrigin, |plan| {
        event_mut(plan).arguments.insert(
            FIELD,
            EventArgument::Handle {
                name: "count".into(),
            },
        );
    });
}

fn drop_plan() -> (ExecutablePlan, TypeId, TypeId) {
    let mut plan = query_fixture();
    plan.effects.clear();
    let detail = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Record {
        fields: [(0, field(ROW_REF))].into(),
    });
    let argument = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Row {
        fields: [(FIELD, field(detail))].into(),
    });
    plan.types[EVENT_SIG.0 as usize] = TypeDef::Signature {
        parameters: vec![argument],
        result: UNIT,
    };
    plan.functions[1].body.parameters[0] = argument;
    plan.handlers.get_mut(&RECEIVE).unwrap().argument_row_type = argument;
    let mut event = event_mut(&mut plan).clone();
    event.argument_row_type = argument;
    event.arguments.insert(
        FIELD,
        EventArgument::Handle {
            name: "sourceCell".into(),
        },
    );
    plan.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Component {
        component: "cf-drop-zone".into(),
        properties: Default::default(),
        children: vec![],
        events: [("cf-drop".into(), event)].into(),
    };
    (plan, argument, detail)
}

#[test]
fn a_drop_handle_supplies_a_row_directly_or_alone_in_detail() {
    let (mut plan, argument, detail) = drop_plan();
    verify_plan(&plan).unwrap();

    mutation(&plan, InvalidEventBinding, |changed| {
        event_mut(changed).arguments.insert(
            FIELD,
            EventArgument::Payload {
                name: "detail".into(),
            },
        );
    });
    mutation(&plan, InvalidReferenceOrigin, |changed| {
        event_mut(changed)
            .arguments
            .insert(FIELD, EventArgument::Handle { name: "".into() });
    });
    // A wrapper cannot turn a handle into a scalar, grant a writable
    // reference, or supply another field beside the dropped row.
    for fields in [
        [(0, field(STRING))].into(),
        [(0, field(WRITABLE))].into(),
        [(0, field(ROW_REF)), (1, field(INT))].into(),
    ] {
        mutation(&plan, InvalidReferenceOrigin, |changed| {
            changed.types[detail.0 as usize] = TypeDef::Record { fields };
        });
    }
    plan.types[argument.0 as usize] = TypeDef::Row {
        fields: [(FIELD, field(ROW_REF))].into(),
    };
    verify_plan(&plan).unwrap();
}

/// A drop zone takes a row shown on the page. A guest can name a row
/// only through a collection the page gave it.
#[test]
fn a_guest_verb_cannot_take_the_handle_of_a_drop_zone() {
    let mut plan = query_fixture();
    plan.effects.clear();
    let mut event = event_mut(&mut plan).clone();
    let name = "sourceCell";
    event
        .arguments
        .insert(FIELD, EventArgument::Payload { name: name.into() });
    let file = |path: &str| GuestFile {
        specifier: path.into(),
        path: "".into(),
        hash: [1; 32],
        size: 1,
        media_type: guest_media_type(path.as_bytes()).into(),
    };
    let guest = |event: EventBinding, kind: &str| {
        let binding = GuestBinding {
            name: "move".into(),
            kind: "verb".into(),
            hole: None,
            ty: event.argument_row_type,
            shape: ValueShape {
                name: "move".into(),
                kind: "record".into(),
                fields: vec![ValueShape {
                    name: name.into(),
                    kind: kind.into(),
                    fields: vec![],
                }],
            },
        };
        TemplateNode::Guest {
            frame: Box::new(GuestFrame {
                version: 1,
                document: file("index.html"),
                script: file("guest.js"),
                assets: vec![],
                grants: vec![],
                bindings: vec![binding],
            }),
            events: [("move".into(), event)].into(),
        }
    };
    // The guest can send an ordinary value under this name.
    plan.templates.get_mut(&TEMPLATE).unwrap().root = guest(event, "bigint");
    verify_plan(&plan).unwrap();

    let (mut plan, argument, _) = drop_plan();
    plan.types[argument.0 as usize] = TypeDef::Row {
        fields: [(FIELD, field(ROW_REF))].into(),
    };
    let row = EventArgument::GuestRow {
        name: name.into(),
        collection: FIELD,
    };
    mutation(&plan, InvalidEventBinding, |changed| {
        event_mut(changed).arguments.insert(FIELD, row.clone());
    });
    // Neither the drop handle nor a guest row without a collection works.
    for guest_row in [false, true] {
        mutation(&plan, InvalidEventBinding, |changed| {
            let mut event = event_mut(changed).clone();
            if guest_row {
                event.arguments.insert(FIELD, row.clone());
            }
            changed.templates.get_mut(&TEMPLATE).unwrap().root = guest(event, "ref");
        });
    }
}

#[derive(Clone, Copy)]
enum Observation {
    Read,
    Write,
    ReferenceWrite,
    Create,
    Remove,
    Send,
    Effect,
    Context,
}

impl Observation {
    fn fixture(self, depth: usize) -> (ExecutablePlan, PlanRejection) {
        let mut plan = fixture();
        let mut summary = EffectSummary::default();
        let field = FieldUse {
            relation: RELATION,
            field: FIELD,
        };
        let mut instructions = vec![];
        let rejection = match self {
            Self::Read => {
                summary.reads.relations.insert(RELATION);
                instructions.push(instruction(
                    Some(BOOL),
                    Operation::RowExists { row: ValueId(1) },
                ));
                UndeclaredRead
            }
            Self::Write => {
                summary.creates.insert(RELATION);
                summary.writes.insert(field);
                instructions.push(instruction(
                    Some(ROW_REF),
                    Operation::RowCreate {
                        relation: RELATION,
                        site: SITE,
                        record: ValueId(0),
                    },
                ));
                instructions.push(instruction(
                    Some(INT),
                    Operation::Constant {
                        constant: ConstantId(0),
                    },
                ));
                instructions.push(instruction(
                    None,
                    Operation::RowSet {
                        row: ValueId(3),
                        field: FIELD,
                        value: ValueId(4),
                    },
                ));
                UndeclaredWrite
            }
            Self::ReferenceWrite => {
                summary
                    .writes_through_parameters
                    .insert(FIELD_PARAM, PlanKeys::from([FIELD]));
                instructions.push(instruction(
                    Some(INT),
                    Operation::Constant {
                        constant: ConstantId(0),
                    },
                ));
                instructions.push(instruction(
                    None,
                    Operation::FieldSet {
                        reference: ValueId(2),
                        value: ValueId(3),
                    },
                ));
                UndeclaredReferenceWrite
            }
            Self::Create => {
                summary.creates.insert(RELATION);
                instructions.push(instruction(
                    Some(ROW_REF),
                    Operation::RowCreate {
                        relation: RELATION,
                        site: SITE,
                        record: ValueId(0),
                    },
                ));
                UndeclaredCreation
            }
            Self::Remove => {
                summary.removes.insert(RELATION);
                instructions.push(instruction(None, Operation::RowRemove { row: ValueId(1) }));
                UndeclaredRemoval
            }
            Self::Send => {
                summary
                    .sends
                    .insert(EventTarget::Handler { handler: RECEIVE });
                instructions.push(instruction(
                    None,
                    Operation::Send {
                        handler: RECEIVE,
                        event: ValueId(0),
                    },
                ));
                UndeclaredSend
            }
            Self::Effect => {
                summary.effects.insert(EFFECT);
                instructions.push(instruction(
                    Some(UNIT),
                    Operation::Constant {
                        constant: ConstantId(2),
                    },
                ));
                instructions.push(instruction(
                    None,
                    Operation::Enqueue {
                        effect: EFFECT,
                        request: ValueId(3),
                    },
                ));
                UndeclaredEffect
            }
            Self::Context => {
                summary.context.insert(ContextValue::Time);
                instructions.push(instruction(
                    Some(TIME),
                    Operation::Context {
                        value: ContextValue::Time,
                    },
                ));
                UndeclaredContext
            }
        };
        plan.functions[0].effects = summary.clone();
        plan.handlers.get_mut(&HANDLE).unwrap().effects = summary.clone();
        let mut parent = 0;
        for _ in 0..depth {
            let child = FunctionId(plan.functions.len() as u32);
            let mut callee = function(
                HANDLER_SIG,
                vec![ROW, ROW_REF, WRITABLE],
                FunctionKind::Handler,
            );
            callee.effects = summary.clone();
            plan.functions[parent].calls.insert(child);
            plan.functions[parent].body.instructions = vec![instruction(
                None,
                Operation::Call {
                    function: child,
                    arguments: vec![ValueId(0), ValueId(1), ValueId(2)],
                },
            )];
            plan.functions.push(callee);
            parent = child.0 as usize;
        }
        plan.functions[parent].body.instructions = instructions;
        (plan, rejection)
    }

    fn remove(self, summary: &mut EffectSummary) {
        match self {
            Self::Read => summary.reads.relations.clear(),
            Self::Write => summary.writes.clear(),
            Self::ReferenceWrite => summary.writes_through_parameters.clear(),
            Self::Create => summary.creates.clear(),
            Self::Remove => summary.removes.clear(),
            Self::Send => summary.sends.clear(),
            Self::Effect => summary.effects.clear(),
            Self::Context => summary.context.clear(),
        }
    }
}

#[test]
fn all_handler_observations_are_required_directly_and_two_calls_down() {
    for observation in [
        Observation::Read,
        Observation::Write,
        Observation::ReferenceWrite,
        Observation::Create,
        Observation::Remove,
        Observation::Send,
        Observation::Effect,
        Observation::Context,
    ] {
        for depth in [0, 2] {
            let (plan, expected) = observation.fixture(depth);
            mutation(&plan, expected, |plan| {
                observation.remove(&mut plan.functions[0].effects)
            });
            mutation(&plan, expected, |plan| {
                observation.remove(&mut plan.handlers.get_mut(&HANDLE).unwrap().effects)
            });
            if depth == 2 {
                mutation(&plan, expected, |plan| {
                    observation.remove(&mut plan.functions.last_mut().unwrap().effects);
                });
            }
        }
    }
}

#[test]
fn row_remove_requires_a_proven_reference_origin() {
    let (mut plan, _) = Observation::Remove.fixture(0);
    plan.functions[0]
        .effects
        .context
        .insert(ContextValue::Owner);
    plan.handlers
        .get_mut(&HANDLE)
        .unwrap()
        .effects
        .context
        .insert(ContextValue::Owner);
    plan.functions[0].body.instructions.insert(
        0,
        instruction(
            Some(ROW_REF),
            Operation::Context {
                value: ContextValue::Owner,
            },
        ),
    );

    mutation(&plan, InvalidReferenceOrigin, |changed| {
        changed.functions[0].body.instructions[1].operation =
            Operation::RowRemove { row: ValueId(3) };
    });
}

#[test]
fn a_loop_keeps_the_origin_of_a_reference_that_every_iteration_passes_on() {
    let (mut plan, _) = Observation::Remove.fixture(0);
    let caller = &mut plan.functions[0];
    caller.effects.context.insert(ContextValue::Owner);
    plan.handlers.get_mut(&HANDLE).unwrap().effects = caller.effects.clone();
    let next = |depth, arguments| Exit::Branch {
        target: Branch {
            depth,
            kind: BranchKind::Continue,
            arguments,
        },
    };
    let (proven, unbound) = (ValueId(0), ValueId(1));
    caller.body.instructions = vec![
        instruction(
            Some(ROW_REF),
            Operation::Context {
                value: ContextValue::Owner,
            },
        ),
        instruction(
            None,
            Operation::Loop {
                initial: vec![ValueId(REF_PARAM.0), ValueId(3)],
                body: Box::new(Block {
                    parameters: vec![ROW_REF, ROW_REF],
                    result: None,
                    instructions: vec![instruction(None, Operation::RowRemove { row: proven })],
                    exit: next(0, vec![proven, unbound]),
                }),
            },
        ),
    ];
    let refused = |change: &dyn Fn(&mut Vec<ValueId>, &mut Block)| {
        mutation(&plan, InvalidReferenceOrigin, |changed| {
            let Operation::Loop { initial, body } =
                &mut changed.functions[0].body.instructions[1].operation
            else {
                unreachable!()
            };
            change(initial, body);
        });
    };
    refused(&|initial, _| initial.swap(0, 1));
    refused(&|_, body| body.exit = next(0, vec![unbound, unbound]));
    refused(&|_, body| {
        body.instructions[0].operation = Operation::RowRemove { row: unbound };
    });
    // The nested block receives the references in the opposite order.
    refused(&|_, body| {
        body.instructions.push(instruction(
            None,
            Operation::Block {
                arm: Box::new(Arm {
                    arguments: vec![unbound, proven],
                    body: Block {
                        parameters: vec![ROW_REF, ROW_REF],
                        result: None,
                        instructions: vec![],
                        exit: next(1, vec![ValueId(0), ValueId(1)]),
                    },
                }),
            },
        ));
    });
}

#[test]
fn helper_calls_require_proven_row_remove_arguments() {
    for depth in [1, 2] {
        let (mut plan, _) = Observation::Remove.fixture(depth);
        plan.functions[0]
            .effects
            .context
            .insert(ContextValue::Owner);
        plan.handlers.get_mut(&HANDLE).unwrap().effects = plan.functions[0].effects.clone();
        plan.functions[0].body.instructions.insert(
            0,
            instruction(
                Some(ROW_REF),
                Operation::Context {
                    value: ContextValue::Owner,
                },
            ),
        );
        if depth == 2 {
            let first_helper = FunctionId(3);
            let last_helper = plan.functions.last_mut().unwrap();
            last_helper.calls.insert(first_helper);
            last_helper.body.instructions.push(instruction(
                None,
                Operation::Call {
                    function: first_helper,
                    arguments: vec![ValueId(0), ValueId(1), ValueId(2)],
                },
            ));
        }
        mutation(&plan, InvalidReferenceOrigin, |changed| {
            let Operation::Call { arguments, .. } =
                &mut changed.functions[0].body.instructions[1].operation
            else {
                unreachable!()
            };
            arguments[1] = ValueId(3);
        });
    }
}

#[test]
fn collection_mutations_require_proven_reference_origins() {
    let mut plan = fixture();
    let collection = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Reference {
        kind: RefKind::Collection { row_type: ROW },
    });
    let member = FieldId(1);
    let nested_collection = FieldId(2);
    let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.extend([
        (member, field(ROW_REF)),
        (nested_collection, field(collection)),
    ]);
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.source = RelationSource::Occurrences {
        member,
        order: FIELD,
    };
    for id in [member, nested_collection] {
        relation.fields.insert(
            id,
            FieldDef {
                ty: fields[&id].clone(),
                default: None,
                ..relation.fields[&FIELD].clone()
            },
        );
    }
    let binding = plan.inputs.get_mut(&InputId(1)).unwrap();
    binding.ty = collection;
    binding.kind = InputKind::Reference {
        reads: PlanKeys::new(),
        writes: PlanKeys::new(),
    };
    plan.types[HANDLER_SIG.0 as usize] = TypeDef::Signature {
        parameters: vec![ROW, ROW_REF, collection],
        result: UNIT,
    };
    let handler = &mut plan.functions[0];
    handler.body.parameters[2] = collection;
    handler.effects.reads.relations.insert(RELATION);
    handler
        .effects
        .reads
        .fields
        .extend([member, nested_collection].map(|field| FieldUse {
            relation: RELATION,
            field,
        }));
    handler.effects.creates.insert(RELATION);
    handler.effects.removes.insert(RELATION);
    handler.effects.writes.insert(FieldUse {
        relation: RELATION,
        field: FIELD,
    });
    plan.handlers.get_mut(&HANDLE).unwrap().effects = handler.effects.clone();
    handler.body.instructions = vec![
        instruction(
            Some(ROW_REF),
            Operation::RowGet {
                row: ValueId(0),
                field: member,
            },
        ),
        instruction(
            Some(collection),
            Operation::RowGet {
                row: ValueId(0),
                field: nested_collection,
            },
        ),
    ];
    let operations = |collection, occurrence, before| {
        [
            Operation::CollectionAppend {
                collection,
                value: ValueId(0),
            },
            Operation::CollectionInsert {
                collection,
                before,
                value: ValueId(0),
            },
            Operation::CollectionMove {
                collection,
                occurrence,
                before: Some(before),
            },
            Operation::CollectionRemove {
                collection,
                occurrence,
            },
        ]
    };
    let target = ValueId(2);
    let occurrence = ValueId(1);
    let appended = ValueId(5);
    handler.body.instructions.extend(
        operations(target, occurrence, appended)
            .into_iter()
            .enumerate()
            .map(|(i, op)| instruction((i == 0).then_some(ROW_REF), op)),
    );

    for (i, operation) in operations(ValueId(4), occurrence, appended)
        .into_iter()
        .enumerate()
    {
        mutation(&plan, InvalidReferenceOrigin, |changed| {
            changed.functions[0].body.instructions[2 + i].operation = operation;
        });
    }
    for (i, operation) in operations(target, ValueId(3), ValueId(3))
        .into_iter()
        .enumerate()
        .skip(1)
    {
        mutation(&plan, InvalidReferenceOrigin, |changed| {
            changed.functions[0].body.instructions[2 + i].operation = operation;
        });
    }
    mutation(&plan, InvalidReferenceOrigin, |changed| {
        changed.functions[0].body.instructions[4].operation = Operation::CollectionMove {
            collection: target,
            occurrence,
            before: Some(ValueId(3)),
        };
    });

    let helper_id = FunctionId(plan.functions.len() as u32);
    let mut helper = function(
        HANDLER_SIG,
        vec![ROW, ROW_REF, collection],
        FunctionKind::Handler,
    );
    helper.effects.removes.insert(RELATION);
    helper.body.instructions.push(instruction(
        None,
        Operation::CollectionRemove {
            collection: target,
            occurrence,
        },
    ));
    plan.functions.push(helper);
    let caller = &mut plan.functions[0];
    caller.calls.insert(helper_id);
    caller.body.instructions.truncate(2);
    caller.body.instructions.push(instruction(
        None,
        Operation::Call {
            function: helper_id,
            arguments: vec![ValueId(0), occurrence, target],
        },
    ));
    for (parameter, unresolved) in [(1, ValueId(3)), (2, ValueId(4))] {
        mutation(&plan, InvalidReferenceOrigin, |changed| {
            let Operation::Call { arguments, .. } =
                &mut changed.functions[0].body.instructions[2].operation
            else {
                unreachable!()
            };
            arguments[parameter] = unresolved;
        });
    }
}

#[test]
fn recursive_calls_use_declared_contracts_and_check_argument_mapping() {
    let (mut plan, _) = Observation::ReferenceWrite.fixture(2);
    plan.functions[4].calls.insert(FunctionId(3));
    plan.functions[4].body.instructions.push(instruction(
        None,
        Operation::Call {
            function: FunctionId(3),
            arguments: vec![ValueId(0), ValueId(1), ValueId(2)],
        },
    ));
    mutation(&plan, UndeclaredCall(FunctionId(3)), |plan| {
        plan.functions[4].calls.clear()
    });
    required_mutation("PLAN-44 recursive contract", || {
        mutation(&plan, UndeclaredReferenceWrite, |plan| {
            Observation::ReferenceWrite.remove(&mut plan.functions[3].effects);
        });
    });
    mutation(&plan, UnknownFunction(FunctionId(99)), |plan| {
        let Operation::Call { function, .. } =
            &mut plan.functions[0].body.instructions[0].operation
        else {
            unreachable!()
        };
        *function = FunctionId(99);
    });
    mutation(&plan, FunctionSignature, |plan| {
        let Operation::Call { arguments, .. } =
            &mut plan.functions[0].body.instructions[0].operation
        else {
            unreachable!()
        };
        arguments.swap(1, 2);
    });
    mutation(&plan, UndefinedValue(ValueId(3)), |plan| {
        let Operation::Call { arguments, .. } =
            &mut plan.functions[0].body.instructions[0].operation
        else {
            unreachable!()
        };
        arguments[0] = ValueId(3);
    });
}

#[test]
fn pure_functions_expose_transitive_reads_to_queries() {
    let mut plan = query_fixture();
    let primitive = plan.functions[3].clone();
    plan.functions[3].calls.insert(FunctionId(4));
    plan.functions[3].body.instructions = vec![instruction(
        Some(BOOL),
        Operation::Call {
            function: FunctionId(4),
            arguments: vec![ValueId(0)],
        },
    )];
    plan.functions[3].body.exit = Exit::Return {
        value: Some(ValueId(1)),
    };
    plan.functions.push(primitive);
    mutation(&plan, UndeclaredRead, |plan| {
        plan.functions[3].effects.reads.fields.clear()
    });
    mutation(&plan, UndeclaredRead, |plan| {
        plan.functions[4].effects.reads.fields.clear()
    });
    mutation(&plan, PureEffects, |plan| {
        plan.functions[3].effects.context.insert(ContextValue::Time);
    });
    let mut other = plan.relations[&RELATION].clone();
    let extra = RelationId(1);
    // A declared read can reach a relation other than the one scanned by the query.
    other.allow_skip = true;
    plan.relations.insert(extra, other);
    for f in &mut plan.functions[3..] {
        f.effects.reads.relations.insert(extra);
        f.effects.reads.fields.insert(FieldUse {
            relation: extra,
            field: FIELD,
        });
    }
    plan.queries
        .get_mut(&QUERY)
        .unwrap()
        .inputs
        .insert(ViewInput::Relation { relation: extra });
    plan.views
        .get_mut(&VIEW)
        .unwrap()
        .inputs
        .insert(ViewInput::Relation { relation: extra });
    mutation(&plan, UndeclaredQueryInput, |plan| {
        plan.queries
            .get_mut(&QUERY)
            .unwrap()
            .inputs
            .remove(&ViewInput::Relation { relation: extra });
    });
}

/// Only a verified executable supplies the call classifications. A stored
/// predecessor supplies the schema even if its page cannot run.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn installing_a_stored_plan_checks_its_functions_before_reusing_calls() {
    let mut plan = query_fixture();
    let hash = executable_hash(&plan).unwrap();
    let bytes = encode_executable(&plan).unwrap();
    let stored = StoredPlan::read(&bytes, hash, &[]).unwrap();
    let schema = stored.schema();
    assert_eq!(schema.hash(), hash);
    let installed = InstalledPlan::install(&bytes, schema.hash()).unwrap();
    assert!(installed.verified().repeats(FunctionId(3)));

    plan.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Hole { hole: HoleId(9) };
    let bytes = encode_executable(&plan).unwrap();
    let changed = executable_hash(&plan).unwrap();
    assert!(StoredPlan::read(&bytes, hash, &[]).is_err());
    let predecessor = StoredPlan::read(&bytes, changed, &[&stored]).unwrap();
    assert_eq!(predecessor.schema().executable(), &plan);
    let imports = [(hash, schema.executable().clone())];
    let bundle = PlanSchema::stored_bundle(&plan, changed, &imports).unwrap();
    assert_eq!(bundle.hash(), changed);
    assert!(InstalledPlan::install(&bytes, changed).is_err());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_call_repeats_only_if_all_that_it_reaches_follows_from_its_arguments() {
    let mut plan = fixture();
    add_read(&mut plan);
    let field = FunctionId(3);
    let compares = plan.functions[3].clone();
    let mut add = |change: &dyn Fn(&mut Function)| {
        let mut added = compares.clone();
        change(&mut added);
        plan.functions.push(added);
        FunctionId(plan.functions.len() as u32 - 1)
    };
    let calls = |function| {
        move |caller: &mut Function| {
            caller.calls.insert(function);
            caller.body.instructions = vec![instruction(
                Some(BOOL),
                Operation::Call {
                    function,
                    arguments: vec![ValueId(0)],
                },
            )];
            caller.body.exit = Exit::Return {
                value: Some(ValueId(1)),
            };
        }
    };
    let caller = add(&calls(field));
    // These two come before the function that they reach.
    let far = add(&calls(FunctionId(6)));
    let near = add(&calls(FunctionId(7)));
    let exists = add(&|function| {
        function.body.instructions = vec![instruction(
            Some(BOOL),
            Operation::RowExists { row: ValueId(0) },
        )];
        function.body.exit = Exit::Return {
            value: Some(ValueId(1)),
        };
    });
    let twice = add(&|caller| {
        calls(exists)(caller);
        let again = caller.body.instructions[0].clone();
        caller.body.instructions.push(again);
    });
    let labeled = add(&|function| {
        function.effects = EffectSummary::default();
        function.result_label = LabelExpr::Declared { policy: POLICY };
        function.body.instructions[0].operation = Operation::Constant {
            constant: ConstantId(0),
        };
    });
    let of_labeled = add(&calls(labeled));

    let verified = verify_plan(&plan).unwrap();
    assert!(verified.static_result(labeled).is_some());
    for function in [field, caller, labeled] {
        assert!(verified.repeats(function), "{function:?}");
    }
    let handler = FunctionId(0);
    let unknown = FunctionId(99);
    for function in [far, near, exists, twice, of_labeled, handler, unknown] {
        assert!(!verified.repeats(function), "{function:?}");
    }
}

#[test]
fn label_references_are_checked_and_classified_dynamic() {
    let mut plan = query_fixture();
    let site = LabelTarget::OperatorColumn {
        query: QUERY,
        node: NodeId(1),
        field: FIELD,
    };
    let expression = LabelExpr::Declared { policy: POLICY };
    plan.labels.insert(site.clone(), expression.clone());
    plan.functions[0].result_label = expression;
    let verified = verify_plan(&plan).unwrap();
    assert_eq!(
        verified.function_labels(FunctionId(0)),
        Some(LabelExpr::Dynamic)
    );
    assert_eq!(verified.site_label(&site), Some(LabelExpr::Dynamic));
    assert_eq!(verified.view_label(VIEW), Some(LabelExpr::Dynamic));
    mutation(&plan, UnknownPolicy(PolicyId(7)), |plan| {
        plan.labels.insert(
            site.clone(),
            LabelExpr::Declared {
                policy: PolicyId(7),
            },
        );
    });
    mutation(&plan, InvalidLabelParameter(ParameterId(50)), |plan| {
        plan.functions[0].result_label = LabelExpr::Param {
            parameter: ParameterId(50),
        };
    });
    mutation(&plan, InvalidLabelTarget, |plan| {
        plan.labels.insert(
            LabelTarget::OperatorColumn {
                query: QUERY,
                node: NodeId(7),
                field: FIELD,
            },
            LabelExpr::Dynamic,
        );
    });
}

#[test]
fn local_and_structured_instruction_mutations() {
    let mut plan = fixture();
    plan.functions[2].locals = vec![INT, INT];
    plan.functions[2].body.instructions = vec![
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
        instruction(Some(INT), Operation::LocalGet { local: LocalId(0) }),
    ];
    mutation(&plan, UnknownLocal(LocalId(2)), |plan| {
        plan.functions[2].body.instructions[2].operation =
            Operation::LocalGet { local: LocalId(2) };
    });
    mutation(&plan, UninitializedLocal(LocalId(1)), |plan| {
        plan.functions[2].body.instructions[2].operation =
            Operation::LocalGet { local: LocalId(1) };
    });
    mutation(&plan, ResultType, |plan| {
        plan.functions[2].body.instructions[0].result = Some(BOOL)
    });
    mutation(&plan, InvalidExit, |plan| {
        plan.functions[2].body.exit = Exit::Yield { value: None }
    });
    let block = Block {
        parameters: vec![INT],
        result: None,
        instructions: vec![],
        exit: Exit::Branch {
            target: Branch {
                depth: 0,
                kind: BranchKind::Continue,
                arguments: vec![ValueId(0)],
            },
        },
    };
    plan.functions[2].body.instructions.push(instruction(
        None,
        Operation::Loop {
            initial: vec![ValueId(0)],
            body: Box::new(block),
        },
    ));
    mutation(&plan, LoopSignature, |plan| {
        let Operation::Loop { initial, .. } = &mut plan.functions[2].body.instructions[3].operation
        else {
            unreachable!()
        };
        initial.clear();
    });
    mutation(&plan, BranchSignature, |plan| {
        let Operation::Loop { body, .. } = &mut plan.functions[2].body.instructions[3].operation
        else {
            unreachable!()
        };
        let Exit::Branch { target } = &mut body.exit else {
            unreachable!()
        };
        target.depth = 7;
    });
}

#[test]
fn rejects_invalid_declaration_types_and_links() {
    let plan = fixture();
    mutation(&plan, UnknownType(TypeId(99)), |plan| {
        plan.functions[2].locals.push(TypeId(99));
    });
    mutation(&plan, UnknownConstant(ConstantId(99)), |plan| {
        plan.relations
            .get_mut(&RELATION)
            .unwrap()
            .fields
            .get_mut(&FIELD)
            .unwrap()
            .default = Some(ConstantId(99));
    });
    mutation(&plan, InvalidConstant, |plan| {
        plan.relations
            .get_mut(&RELATION)
            .unwrap()
            .fields
            .get_mut(&FIELD)
            .unwrap()
            .default = Some(ConstantId(2));
    });
    mutation(&plan, UnknownEffect(EffectId(99)), |plan| {
        plan.functions[0].effects.effects.insert(EffectId(99));
    });
    mutation(&plan, UnknownSubPlan(SubPlanUseId(99)), |plan| {
        plan.functions[0]
            .effects
            .creates_instances
            .insert(SubPlanUseId(99));
    });
    mutation(&plan, UnknownVerb(VerbId(99)), |plan| {
        plan.handlers.get_mut(&HANDLE).unwrap().exported_verb = Some(VerbId(99));
    });
    mutation(&plan, UnknownParameter(ParameterId(9)), |plan| {
        plan.functions[0]
            .effects
            .reads
            .through_parameters
            .insert(ParameterId(9), PlanKeys::from([FIELD]));
    });
    mutation(&plan, InvalidInputKind, |plan| {
        plan.inputs.get_mut(&InputId(0)).unwrap().kind = InputKind::Value
    });
    mutation(&plan, InvalidRelationShape, |plan| {
        plan.relations.get_mut(&RELATION).unwrap().row_type = INT;
    });
    mutation(&plan, InvalidFunctionKind, |plan| {
        plan.functions[1].kind = FunctionKind::Pure
    });
    mutation(&plan, InvalidPolicy, |plan| {
        plan.policies.get_mut(&POLICY).unwrap().integrity = IntegrityExpr::Any { terms: vec![] };
    });

    let mut plan = query_fixture();
    plan.rules.insert(
        RuleId(0),
        RuleDef {
            query: QUERY,
            trigger: RuleTrigger::Change,
            handler: RECEIVE,
            principal: RulePrincipal::InstalledBy,
            mode: RuleMode::EveryOccurrence,
            budget: RuleBudget {
                fuel: 100,
                effects: 0,
                interval_seconds: 30,
            },
        },
    );
    mutation(&plan, InvalidRule, |plan| {
        plan.relations.get_mut(&RELATION).unwrap().scope = Scope::PerSession;
    });
    mutation(&plan, InvalidRule, |plan| {
        plan.rules.get_mut(&RuleId(0)).unwrap().trigger = RuleTrigger::Freshness { seconds: 0 };
    });
    mutation(&plan, InvalidParameter, |plan| {
        plan.queries
            .get_mut(&QUERY)
            .unwrap()
            .parameters
            .push(Parameter {
                id: ParameterId(0),
                ty: INT,
                source: ParameterSource::Viewer,
            });
    });
    let second = ViewId(1);
    let mut view = plan.views[&VIEW].clone();
    view.template = None;
    plan.views.insert(second, view);
    mutation(&plan, InvalidTemplate, |plan| {
        plan.templates.get_mut(&TEMPLATE).unwrap().view = second;
    });
    plan.templates.get_mut(&TEMPLATE).unwrap().holes.insert(
        HoleId(0),
        Hole {
            field: FIELD,
            ty: INT,
            sink: SinkClass::Text,
        },
    );
    mutation(&plan, InvalidBinding, |plan| {
        plan.templates
            .get_mut(&TEMPLATE)
            .unwrap()
            .holes
            .get_mut(&HoleId(0))
            .unwrap()
            .ty = BOOL;
    });
}

#[test]
fn rejects_unknown_search_index_and_non_total_window_order() {
    let mut plan = query_fixture();
    let mut row = PlanTable::from([(FIELD, field(INT))]);
    let name = FieldId(1);
    row.insert(name, field(STRING));
    plan.types[ROW.0 as usize] = TypeDef::Row { fields: row };
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.fields.insert(
        name,
        FieldDef {
            ty: field(STRING),
            nested_path: None,
            storage: StorageClass::Column,
            default: None,
            floor: None,
            write_ceiling: None,
        },
    );
    relation.indexes.insert(
        SearchIndexId(0),
        IndexDef::Text {
            site: SITE,
            fields: vec![TextSearchField {
                column: name,
                weight: Number::new(1.0),
            }],
            filter: None,
        },
    );
    plan.constants.push(Constant::Value {
        ty: STRING,
        value: Literal::String {
            value: "term".into(),
        },
    });
    event_mut(&mut plan)
        .arguments
        .insert(name, EventArgument::Column { field: name });
    let query = plan.queries.get_mut(&QUERY).unwrap();
    query.nodes[1].operator = Operator::TextSearch {
        from: QueryEdge {
            node: NodeId(0),
            row_type: ROW,
        },
        index: SearchIndexId(0),
        text: QueryArgument::Constant { id: ConstantId(3) },
        mode: TextMatch::All,
        prefix: false,
    };
    mutation(&plan, UnknownIndex(SearchIndexId(99)), |plan| {
        let Operator::TextSearch { index, .. } =
            &mut plan.queries.get_mut(&QUERY).unwrap().nodes[1].operator
        else {
            unreachable!()
        };
        *index = SearchIndexId(99);
    });
    plan.queries.get_mut(&QUERY).unwrap().nodes[1].operator = Operator::Window {
        from: QueryEdge {
            node: NodeId(0),
            row_type: ROW,
        },
        spec: Window {
            order: vec![OrderKey {
                column: OrderColumn::RowIdentity,
                direction: Direction::Ascending,
            }],
            anchor: WindowAnchor::Start,
            direction: Direction::Ascending,
            offset: None,
            count: QueryArgument::Constant { id: ConstantId(0) },
        },
    };
    mutation(&plan, QueryOrder, |plan| {
        let Operator::Window { spec, .. } =
            &mut plan.queries.get_mut(&QUERY).unwrap().nodes[1].operator
        else {
            unreachable!()
        };
        spec.order.clear();
    });
}

#[test]
fn a_time_bucket_has_at_least_one_minute() {
    let read = |plan: &mut ExecutablePlan, seconds| {
        let bucket = ViewInput::TimeBucket { seconds };
        plan.views
            .get_mut(&VIEW)
            .unwrap()
            .inputs
            .insert(bucket.clone());
        plan.queries.get_mut(&QUERY).unwrap().inputs.insert(bucket);
    };
    let bind = |plan: &mut ExecutablePlan, seconds| {
        plan.queries
            .get_mut(&QUERY)
            .unwrap()
            .parameters
            .push(Parameter {
                id: ParameterId(0),
                ty: TIME,
                source: ParameterSource::TimeBucket { seconds },
            });
    };
    let mut plan = query_fixture();
    read(&mut plan, 60);
    verify_plan(&plan).unwrap();
    mutation(&plan, InvalidParameter, |plan| bind(plan, 59));
    bind(&mut plan, 60);
    verify_plan(&plan).unwrap();
    for seconds in [0, 59] {
        mutation(&query_fixture(), InvalidParameter, |plan| {
            read(plan, seconds)
        });
    }
}

#[test]
fn an_index_takes_keys_that_have_no_order_and_a_window_does_not() {
    let mut plan = query_fixture();
    let types = [TypeDef::Principal, TypeDef::Array { element: INT }];
    let first = plan.types.len() as u32;
    plan.types.extend(types);
    let (principal, array) = (TypeId(first), TypeId(first + 1));
    let columns = [(1, ROW_REF), (2, principal), (3, array)];
    for (id, ty) in columns {
        let id = FieldId(id);
        let ty = field(ty);
        let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
            unreachable!()
        };
        fields.insert(id, ty.clone());
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        let mut column = relation.fields[&FIELD].clone();
        (column.ty, column.default) = (ty, None);
        relation.fields.insert(id, column);
        let argument = EventArgument::Column { field: id };
        event_mut(&mut plan).arguments.insert(id, argument);
    }
    let keys = |id| {
        let field = OrderColumn::Field { field: FieldId(id) };
        [field, OrderColumn::InputOrder, OrderColumn::RowIdentity]
            .map(|column| OrderKey {
                column,
                direction: Direction::Ascending,
            })
            .to_vec()
    };
    let index = |plan: &mut ExecutablePlan, id| {
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        let index = IndexDef::Ordered { keys: keys(id) };
        relation.indexes.insert(SearchIndexId(0), index);
    };
    for id in [0, 1, 2] {
        index(&mut plan, id);
        assert!(verify_plan(&plan).is_ok(), "{id}");
    }
    mutation(&plan, QueryOrder, |plan| index(plan, 3));
    for id in [1, 2, 3] {
        mutation(&plan, QueryOrder, |plan| {
            index(plan, 0);
            let from = QueryEdge {
                node: NodeId(0),
                row_type: ROW,
            };
            let spec = Window {
                order: keys(id),
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Constant { id: ConstantId(0) },
            };
            plan.queries.get_mut(&QUERY).unwrap().nodes[1].operator =
                Operator::Window { from, spec };
        });
    }
}

#[test]
fn applies_recompute_only_when_declared() {
    let mut plan = query_fixture();
    let array = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Array { element: ROW });
    let signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: vec![array],
        result: array,
    });
    let mut apply = function(signature, vec![array], FunctionKind::Pure);
    apply.body.exit = Exit::Return {
        value: Some(ValueId(0)),
    };
    plan.functions.push(apply);
    let query = plan.queries.get_mut(&QUERY).unwrap();
    query.evaluation = Evaluation::Recompute;
    query.nodes[1].operator = Operator::Apply {
        sources: vec![QueryEdge {
            node: NodeId(0),
            row_type: ROW,
        }],
        function: FunctionId(4),
    };
    mutation(&plan, QueryIncremental, |plan| {
        plan.queries.get_mut(&QUERY).unwrap().evaluation = Evaluation::Incremental
    });
}

const ROOM: RelationId = RelationId(1);
const PRESENT: QueryId = QueryId(1);

fn presence_fixture() -> ExecutablePlan {
    let mut plan = query_fixture();
    plan.interface.outputs.clear();
    // RECEIVE is exclusively a template event until a test adds a durable use.
    plan.effects.clear();
    let mut room = plan.relations[&RELATION].clone();
    room.scope = Scope::PerSession;
    room.row_type = TypeId(plan.types.len() as u32);
    let column = room.fields.get_mut(&FIELD).unwrap();
    column.storage = StorageClass::Presence;
    column.ty.optional = true;
    column.default = None;
    plan.types.push(TypeDef::Row {
        fields: [(FIELD, column.ty.clone())].into(),
    });
    plan.relations.insert(ROOM, room);
    let principal = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Principal);
    let row_type = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Record {
        fields: [(0, field(BOOL)), (1, field(principal)), (2, field(INT))].into(),
    });
    let mut query = plan.queries[&QUERY].clone();
    query.nodes = vec![QueryNode {
        row_type,
        operator: Operator::Present {
            field: FieldUse {
                relation: ROOM,
                field: FIELD,
            },
        },
    }];
    query.output = QueryEdge {
        node: NodeId(0),
        row_type,
    };
    query.inputs = [ViewInput::Relation { relation: ROOM }].into();
    query.evaluation = Evaluation::Recompute;
    plan.queries.insert(PRESENT, query);
    plan
}

fn lookup(plan: &mut ExecutablePlan, function: usize, query: QueryId) {
    let array = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Array {
        element: plan.queries[&query].output.row_type,
    });
    let reader = &mut plan.functions[function];
    reader.effects.reads.queries.insert(query);
    reader.body.instructions.push(instruction(
        Some(array),
        Operation::Query {
            query,
            arguments: vec![],
            cardinality: Cardinality::Many,
        },
    ));
    if function == 1 {
        plan.handlers.get_mut(&RECEIVE).unwrap().effects = reader.effects.clone();
        event_mut(plan).lookups.push(EventLookup {
            query,
            parameters: Default::default(),
        });
    }
}

#[test]
fn session_local_lookup_rejects_stored_reads_alongside_present() {
    let mut plan = presence_fixture();
    lookup(&mut plan, 1, PRESENT);
    event_mut(&mut plan).prediction = Prediction::SessionLocal;
    mutation(&plan, EventPrediction, |plan| {
        let query = plan.queries.get_mut(&PRESENT).unwrap();
        query
            .inputs
            .insert(ViewInput::Relation { relation: RELATION });
        query.nodes.push(QueryNode {
            row_type: ROW,
            operator: Operator::Scan { relation: RELATION },
        });
    });
    mutation(&plan, EventPrediction, |plan| {
        plan.queries
            .get_mut(&PRESENT)
            .unwrap()
            .inputs
            .insert(ViewInput::Relation { relation: RELATION });
    });
}

#[test]
fn durable_events_and_verbs_reject_present_inside_a_filter() {
    let mut plan = presence_fixture();
    lookup(&mut plan, 1, QUERY);
    let indirect = |plan: &mut ExecutablePlan| {
        lookup(plan, 3, PRESENT);
        let input = ViewInput::Relation { relation: ROOM };
        plan.queries
            .get_mut(&QUERY)
            .unwrap()
            .inputs
            .insert(input.clone());
        plan.views.get_mut(&VIEW).unwrap().inputs.insert(input);
    };
    mutation(&plan, EventPrediction, indirect);
    // A declared query counts, even if the function does not run it.
    mutation(&plan, EventPrediction, |plan| {
        let handler = plan.handlers.get_mut(&RECEIVE).unwrap();
        handler.effects.reads.queries.insert(PRESENT);
    });
    let id = VerbId(1);
    let handler = plan.handlers.get_mut(&RECEIVE).unwrap();
    handler.exported_verb = Some(id);
    plan.interface.verbs.insert(
        id,
        ExportVerb {
            name: ExportName {
                current: "submit".into(),
                former: Default::default(),
            },
            handler: RECEIVE,
            argument_row_type: ROW,
            result: UNIT,
            effects: handler.effects.clone(),
            caller_requirements: None,
            work: WorkCounts {
                rows_returned: false,
                changes_since_read: false,
                relations_scanned: Default::default(),
                reference_hops: 0,
                other_spaces: 0,
                first_result_round_trips: 0,
            },
        },
    );
    mutation(&plan, InvalidBinding, indirect);
}

#[test]
fn session_local_presence_cannot_be_reused_by_durable_handlers() {
    let mut plan = presence_fixture();
    lookup(&mut plan, 1, PRESENT);
    event_mut(&mut plan).prediction = Prediction::SessionLocal;
    mutation(&plan, InvalidBinding, |plan| {
        plan.views.get_mut(&VIEW).unwrap().template = None;
        plan.templates.clear();
        plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
    });
    mutation(&plan, InvalidBinding, |plan| {
        plan.types.push(TypeDef::Reference {
            kind: RefKind::Verb {
                signature: EVENT_SIG,
            },
        });
        event_mut(plan).target = EventBindingTarget::VerbRef {
            reference: Binding::Verb {
                handler: RECEIVE,
                state: Default::default(),
            },
        };
    });
    mutation(&plan, InvalidBinding, |plan| {
        plan.effects = fixture().effects;
    });
    mutation(&plan, InvalidBinding, |plan| {
        plan.rules.insert(
            RuleId(0),
            RuleDef {
                query: QUERY,
                trigger: RuleTrigger::Change,
                handler: RECEIVE,
                principal: RulePrincipal::InstalledBy,
                mode: RuleMode::EveryOccurrence,
                budget: RuleBudget {
                    fuel: 100,
                    effects: 0,
                    interval_seconds: 30,
                },
            },
        );
    });
    mutation(&plan, InvalidBinding, |plan| {
        plan.interface.owner_handlers.insert(RECEIVE);
    });
    mutation(&plan, InvalidBinding, |plan| {
        plan.interface.sender_handlers.insert(RECEIVE);
    });
    mutation(&plan, InvalidBinding, |plan| {
        plan.handlers
            .get_mut(&HANDLE)
            .unwrap()
            .effects
            .sends
            .insert(EventTarget::Handler { handler: RECEIVE });
    });
}

fn projection_fixture() -> ExecutablePlan {
    let mut plan = presence_fixture();
    let input = ViewInput::Relation { relation: ROOM };
    let query = plan.queries.get_mut(&QUERY).unwrap();
    query.inputs.insert(input.clone());
    query.evaluation = Evaluation::Recompute;
    plan.views.get_mut(&VIEW).unwrap().inputs.insert(input);
    plan
}

#[test]
fn sub_plan_bindings_reject_queries_and_computations_that_read_presence() {
    let mut plan = projection_fixture();
    let signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: vec![],
        result: ROW,
    });
    let reference = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Reference {
        kind: RefKind::Query { signature },
    });
    let interface = InterfaceId(0);
    let input = |name: &str, ty| ContractField {
        name: ExportName {
            current: name.into(),
            former: Default::default(),
        },
        ty: field(ty),
    };
    plan.interface.requires.insert(
        interface,
        MinimumInterface {
            inputs: [
                (ExportFieldId(0), input("rows", reference)),
                (ExportFieldId(1), input("computed", UNIT)),
            ]
            .into(),
            outputs: Default::default(),
            verbs: Default::default(),
            queries: Default::default(),
            allow_skip: false,
        },
    );
    plan.sub_plans.insert(
        SubPlanUseId(0),
        SubPlanUse {
            site: SITE,
            target: SubPlanTarget::Reference { interface },
            mode: SubPlanMode::Once,
            bindings: [
                (
                    InputId(0),
                    Binding::Query {
                        query: QUERY,
                        captured: Default::default(),
                    },
                ),
                (
                    InputId(1),
                    Binding::Compute {
                        function: FunctionId(2),
                    },
                ),
            ]
            .into(),
        },
    );
    for function in [2, 3] {
        mutation(&plan, InvalidBinding, |plan| {
            lookup(plan, function, PRESENT)
        });
    }
}

fn presence_projection() -> ExecutablePlan {
    let mut plan = projection_fixture();
    lookup(&mut plan, 3, PRESENT);
    plan
}

#[test]
fn presence_projection_is_valid_for_a_template_but_cannot_be_exported() {
    mutation(&presence_projection(), ViewType, |plan| {
        plan.interface.outputs = query_fixture().interface.outputs;
    });
}

#[test]
fn presence_projections_cannot_feed_derived_relations_kept_views_or_indexes() {
    let plan = presence_projection();
    mutation(&plan, InvalidBinding, |plan| {
        let mut derived = plan.relations[&RELATION].clone();
        derived.source = RelationSource::Derived {
            query: QUERY,
            key: vec![FIELD],
            kind: DerivedKind::Kept,
        };
        plan.relations.insert(RelationId(2), derived);
    });
    rejects_kept_presence(&plan);
    mutation(&plan, InvalidBinding, |plan| {
        plan.relations.get_mut(&RELATION).unwrap().indexes.insert(
            SearchIndexId(0),
            IndexDef::Text {
                site: SITE,
                fields: vec![],
                filter: Some(FunctionId(3)),
            },
        );
    });
}

fn rejects_kept_presence(plan: &ExecutablePlan) {
    mutation(plan, InvalidBinding, |plan| {
        plan.views.get_mut(&VIEW).unwrap().kept = Some(RELATION);
    });
}

#[test]
fn computed_window_arguments_carry_presence_to_the_view() {
    let mut plan = projection_fixture();
    lookup(&mut plan, 2, PRESENT);
    plan.queries.get_mut(&QUERY).unwrap().nodes[1].operator = Operator::Window {
        from: QueryEdge {
            node: NodeId(0),
            row_type: ROW,
        },
        spec: Window {
            order: vec![OrderKey {
                column: OrderColumn::RowIdentity,
                direction: Direction::Ascending,
            }],
            anchor: WindowAnchor::Slice,
            direction: Direction::Ascending,
            offset: None,
            count: QueryArgument::Compute {
                function: FunctionId(2),
            },
        },
    };
    rejects_kept_presence(&plan);

    let signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: vec![INT],
        result: INT,
    });
    let mut offset = function(signature, vec![INT], FunctionKind::Pure);
    offset.body.exit = Exit::Return {
        value: Some(ValueId(0)),
    };
    plan.functions.push(offset);
    lookup(&mut plan, 4, PRESENT);
    let query = plan.queries.get_mut(&QUERY).unwrap();
    let id = ParameterId(0);
    query.parameters.push(Parameter {
        id,
        ty: INT,
        source: ParameterSource::Caller,
    });
    let Operator::Window { spec, .. } = &mut query.nodes[1].operator else {
        unreachable!()
    };
    spec.count = QueryArgument::Constant { id: ConstantId(0) };
    spec.offset = Some(QueryArgument::ComputeWithParameter {
        id,
        function: FunctionId(4),
    });
    rejects_kept_presence(&plan);
}

#[test]
fn collection_point_reads_follow_the_source_query_and_terminate_on_cycles() {
    let mut plan = presence_projection();
    let source = QueryId(2);
    plan.queries.insert(source, plan.queries[&QUERY].clone());
    let query = plan.queries.get_mut(&QUERY).unwrap();
    let id = ParameterId(0);
    query.parameters.push(Parameter {
        id,
        ty: ROW_REF,
        source: ParameterSource::Caller,
    });
    query.nodes[1].operator = Operator::CollectionPointRead {
        collection: CollectionSource::Query { query: source },
        reference: QueryArgument::Parameter { id },
    };
    rejects_kept_presence(&plan);
    let cycle = plan.queries[&QUERY].nodes[1].clone();
    plan.queries.get_mut(&source).unwrap().nodes.push(cycle);
    assert_eq!(plan.queries[&QUERY].presence_fields(&plan).len(), 1);
}

#[test]
fn aggregate_values_and_predicates_carry_presence_to_the_view() {
    let mut plan = presence_projection();
    let signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: vec![ROW],
        result: INT,
    });
    let mut key = plan.functions[3].clone();
    key.effects.reads.queries.clear();
    key.signature = signature;
    key.body.instructions.truncate(1);
    key.body.exit = Exit::Return {
        value: Some(ValueId(1)),
    };
    plan.functions.push(key);
    let grouped = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Row {
        fields: [(FIELD, field(INT)), (FieldId(1), field(INT))].into(),
    });
    for (value, predicate) in [(Some(FunctionId(3)), None), (None, Some(FunctionId(3)))] {
        let query = plan.queries.get_mut(&QUERY).unwrap();
        query.nodes[1] = QueryNode {
            row_type: grouped,
            operator: Operator::Group {
                from: QueryEdge {
                    node: NodeId(0),
                    row_type: ROW,
                },
                key: FunctionId(4),
                aggregates: [(
                    FieldId(1),
                    Aggregate {
                        kind: AggregateKind::Count,
                        value,
                        predicate,
                        empty: None,
                    },
                )]
                .into(),
                site: SITE,
            },
        };
        query.output.row_type = grouped;
        plan.views.get_mut(&VIEW).unwrap().row_type = grouped;
        let mut relation = plan.relations[&RELATION].clone();
        relation.row_type = grouped;
        relation
            .fields
            .insert(FieldId(1), relation.fields[&FIELD].clone());
        plan.relations.insert(RelationId(2), relation);
        mutation(&plan, InvalidBinding, |plan| {
            plan.views.get_mut(&VIEW).unwrap().kept = Some(RelationId(2));
        });
    }
}

#[test]
fn a_record_that_groups_rows_has_no_nullable_field() {
    let mut plan = fixture();
    let schema = |plan: &ExecutablePlan, ty| {
        let budget = schema::Budget::default();
        let schema = Schema::new(plan, vec![], &budget, false).unwrap();
        schema.groups(ty).unwrap()
    };
    let null = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Null);
    let nullable = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Union {
        cases: [(0, null), (1, INT)].into(),
    });
    for (ty, groups) in [(INT, true), (null, false), (nullable, false)] {
        assert_eq!(schema(&plan, ty), groups, "{ty:?}");
        let record = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Record {
            fields: [(0, field(INT)), (1, field(ty))].into(),
        });
        assert_eq!(schema(&plan, record), groups, "a record with {ty:?}");
    }
}

#[test]
fn an_index_key_can_be_null_and_an_order_cannot() {
    let mut plan = fixture();
    let mut ty = |def| {
        plan.types.push(def);
        TypeId(plan.types.len() as u32 - 1)
    };
    let null = ty(TypeDef::Null);
    let union = |cases: &[(u32, TypeId)]| TypeDef::Union {
        cases: cases.iter().copied().collect(),
    };
    let record = ty(TypeDef::Record {
        fields: [(0, field(INT))].into(),
    });
    let nullable = ty(union(&[(0, null), (1, INT)]));
    let types = [
        (INT, true, true),
        (nullable, true, false),
        (null, false, false),
        (ty(union(&[(0, null), (1, record)])), false, false),
        (ty(union(&[(0, null), (1, nullable)])), false, false),
        (ty(union(&[(0, null), (1, INT), (2, INT)])), false, false),
        (ty(union(&[(0, INT), (1, null)])), false, false),
        (ty(union(&[(0, INT), (1, INT)])), false, false),
    ];
    for (key, indexed, ordered) in types {
        let mut plan = plan.clone();
        let row = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Row {
            fields: [(FieldId(0), field(key))].into(),
        });
        let budget = schema::Budget::default();
        let schema = Schema::new(&plan, vec![], &budget, false).unwrap();
        let keys = [
            OrderColumn::Field { field: FieldId(0) },
            OrderColumn::RowIdentity,
        ]
        .map(|column| OrderKey {
            column,
            direction: Direction::Ascending,
        });
        let checks = [schema.index_key(row, &keys), schema.order(row, &keys)];
        assert_eq!(checks.map(|c| c.is_ok()), [indexed, ordered], "{key:?}");
    }
}

#[test]
fn presence_rejects_relation_writer_authority() {
    let plan = presence_fixture();
    mutation(&plan, InvalidPolicy, |plan| {
        plan.relations
            .get_mut(&ROOM)
            .unwrap()
            .policies
            .authorized_writers = Some(POLICY);
    });
    mutation(&plan, InvalidPolicy, |plan| {
        plan.policies.get_mut(&POLICY).unwrap().authorized_writers = Some(Confidentiality {
            clauses: Default::default(),
        });
        plan.relations
            .get_mut(&ROOM)
            .unwrap()
            .policies
            .write_ceiling = Some(POLICY);
    });
}

#[test]
fn verifies_event_lookups_session_reads_and_prediction() {
    let mut plan = query_fixture();
    plan.relations.get_mut(&RELATION).unwrap().scope = Scope::PerSession;
    let array = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Array { element: ROW });
    let reader = &mut plan.functions[1];
    reader.body.instructions = vec![
        instruction(
            Some(array),
            Operation::Query {
                query: QUERY,
                arguments: vec![],
                cardinality: Cardinality::Many,
            },
        ),
        instruction(
            Some(INT),
            Operation::RowGet {
                row: ValueId(0),
                field: FIELD,
            },
        ),
    ];
    reader.effects.reads.queries.insert(QUERY);
    reader.effects.reads.relations.insert(RELATION);
    let field = FieldUse {
        relation: RELATION,
        field: FIELD,
    };
    reader.effects.reads.fields.insert(field.clone());
    plan.handlers.get_mut(&RECEIVE).unwrap().effects = reader.effects.clone();
    let event = event_mut(&mut plan);
    event.lookups.push(EventLookup {
        query: QUERY,
        parameters: PlanTable::new(),
    });
    event.session_reads.insert(field);
    event.prediction = Prediction::ConfirmedOnly;
    mutation(&plan, EventPrediction, |plan| {
        event_mut(plan).prediction = Prediction::SessionLocal
    });
    mutation(&plan, EventLookups, |plan| event_mut(plan).lookups.clear());
    mutation(&plan, EventSessionReads, |plan| {
        event_mut(plan).session_reads.clear()
    });
    // The handler reads a query. Even a page that shows its result
    // cannot run a scan against the rows of a partial window.
    mutation(&plan, EventPrediction, |plan| {
        event_mut(plan).prediction = Prediction::Predict {
            holes: PlanKeys::new(),
        }
    });
    plan.functions[1].effects.context.insert(ContextValue::Time);
    plan.functions[1].body.instructions.push(instruction(
        Some(TIME),
        Operation::Context {
            value: ContextValue::Time,
        },
    ));
    plan.handlers
        .get_mut(&RECEIVE)
        .unwrap()
        .effects
        .context
        .insert(ContextValue::Time);
    mutation(&plan, EventPrediction, |plan| {
        event_mut(plan).prediction = Prediction::Predict {
            holes: PlanKeys::new(),
        }
    });
}

#[test]
fn rejects_operand_changes_and_unproven_optional_projections() {
    let mut plan = fixture();
    let optional = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Optional { value: INT });
    plan.functions[2].body.instructions = vec![
        instruction(
            Some(INT),
            Operation::Constant {
                constant: ConstantId(0),
            },
        ),
        instruction(
            Some(optional),
            Operation::OptionalSome { value: ValueId(0) },
        ),
        instruction(Some(INT), Operation::OptionalGet { value: ValueId(1) }),
        instruction(
            Some(INT),
            Operation::IntArithmetic {
                op: Arithmetic::Add,
                left: ValueId(0),
                right: ValueId(2),
            },
        ),
    ];
    mutation(&plan, InvalidNumericOperation, |plan| {
        let Operation::IntArithmetic { op, .. } =
            &mut plan.functions[2].body.instructions[3].operation
        else {
            unreachable!()
        };
        *op = Arithmetic::Power;
    });
    mutation(&plan, UnprovenProjection, |plan| {
        plan.functions[2].body.instructions[1].operation = Operation::OptionalNone;
    });
    mutation(&plan, OperandType, |plan| {
        let Operation::IntArithmetic { right, .. } =
            &mut plan.functions[2].body.instructions[3].operation
        else {
            unreachable!()
        };
        *right = ValueId(1);
    });
    let case = || Arm {
        arguments: vec![ValueId(1)],
        body: Block {
            parameters: vec![optional],
            result: None,
            instructions: vec![],
            exit: Exit::Yield { value: None },
        },
    };
    let mut present = case();
    present.body.instructions.push(instruction(
        Some(INT),
        Operation::OptionalGet { value: ValueId(0) },
    ));
    plan.functions[2].body.instructions.push(instruction(
        None,
        Operation::Switch {
            value: ValueId(1),
            arms: PlanTable::from([(0, case()), (1, present)]),
            default: None,
        },
    ));
    mutation(&plan, NonExhaustiveSwitch, |plan| {
        let Operation::Switch { arms, .. } = &mut plan.functions[2].body.instructions[4].operation
        else {
            unreachable!()
        };
        arms.remove(&0);
    });
}

#[test]
fn fixed_signatures_report_the_first_bad_operand_before_the_result() {
    let mut plan = fixture();
    plan.functions[2].body.instructions = vec![
        instruction(
            Some(INT),
            Operation::Constant {
                constant: ConstantId(0),
            },
        ),
        instruction(Some(INT), Operation::IntNegate { value: ValueId(0) }),
        instruction(
            Some(BOOL),
            Operation::IntCompare {
                op: Comparison::Equal,
                left: ValueId(0),
                right: ValueId(1),
            },
        ),
    ];
    mutation(&plan, ResultType, |plan| {
        plan.functions[2].body.instructions[2].result = Some(INT);
    });
    for (left, right, error) in [
        (0, 8, UndefinedValue(ValueId(8))),
        (7, 8, UndefinedValue(ValueId(7))),
    ] {
        mutation(&plan, error, |plan| {
            plan.functions[2].body.instructions[2] = instruction(
                None,
                Operation::IntCompare {
                    op: Comparison::Equal,
                    left: ValueId(left),
                    right: ValueId(right),
                },
            );
        });
    }
    mutation(&plan, OperandType, |plan| {
        plan.functions[2].body.instructions[2] = instruction(
            None,
            Operation::BoolEq {
                left: ValueId(0),
                right: ValueId(8),
            },
        );
    });
}

#[test]
fn admits_typed_library_operations_for_the_bootstrap_profile() {
    use BootstrapLibraryOp::*;

    let mut plan = fixture();
    let source = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: STRING,
        value: Literal::String { value: "A".into() },
    });
    let body = &mut plan.functions[2].body;
    body.instructions.push(instruction(
        Some(STRING),
        Operation::Constant { constant: source },
    ));
    for (op, arguments, regex, result) in [
        (StringLength, vec![ValueId(0)], None, NUMBER),
        (StringConcat, vec![ValueId(0), ValueId(0)], None, STRING),
        (StringCharAt, vec![ValueId(0), ValueId(1)], None, STRING),
        (RegExpTest, vec![ValueId(0)], Some(ConstantId(1)), BOOL),
        (RegExpSearch, vec![ValueId(0)], Some(ConstantId(1)), NUMBER),
    ] {
        body.instructions.push(instruction(
            Some(result),
            Operation::Library {
                op: LibraryOpId(op as u32),
                arguments,
                regex,
            },
        ));
    }
    verify_plan(&plan).unwrap();

    let unknown = ProfileHash([0; 32]);
    required_mutation("PLAN-13 unsupported profile", || {
        mutation(&plan, UnsupportedExecutionProfile(unknown), |plan| {
            plan.header.execution_profile = unknown;
        });
    });
    for (check, expected, operation) in [
        (
            "CORE-31 library id",
            UnknownLibraryOperation(LibraryOpId(u32::MAX)),
            Operation::Library {
                op: LibraryOpId(u32::MAX),
                arguments: vec![ValueId(0)],
                regex: None,
            },
        ),
        (
            "CORE-31 library arity",
            LibraryArity(LibraryOpId(StringLength as u32)),
            Operation::Library {
                op: LibraryOpId(StringLength as u32),
                arguments: vec![],
                regex: None,
            },
        ),
        (
            "CORE-31 library argument",
            OperandType,
            Operation::Library {
                op: LibraryOpId(StringLength as u32),
                arguments: vec![ValueId(1)],
                regex: None,
            },
        ),
        (
            "CORE-50 library regexp operand",
            InvalidConstant,
            Operation::Library {
                op: LibraryOpId(RegExpTest as u32),
                arguments: vec![ValueId(0)],
                regex: Some(source),
            },
        ),
    ] {
        required_mutation(check, || {
            mutation(&plan, expected, |plan| {
                let index = if expected == InvalidConstant { 4 } else { 5 };
                plan.functions[2].body.instructions[index].operation = operation;
            });
        });
    }
    required_mutation("CORE-31 library result", || {
        mutation(&plan, ResultType, |plan| {
            plan.functions[2].body.instructions[5].result = Some(STRING);
        });
    });
}

/// A function that passes gets the number of its source's rows in place of
/// an array, so no other read of the source may pass.
#[test]
fn a_function_that_reads_only_the_length_of_one_source_is_recognized() {
    const ROWS: ValueId = ValueId(0);
    const LENGTH: ValueId = ValueId(1);
    let source = QueryEdge {
        node: NodeId(0),
        row_type: ROW,
    };
    let recognized = |sources: usize, operations: Vec<Operation>, exit: Option<ValueId>| {
        let mut plan = fixture();
        let id = FunctionId(plan.functions.len() as u32);
        let mut counting = function(NO_ARGS, vec![ROW; sources], FunctionKind::Pure);
        let steps = operations.into_iter();
        counting.body.instructions = steps.map(|step| instruction(Some(NUMBER), step)).collect();
        counting.body.exit = Exit::Return { value: exit };
        plan.functions.push(counting);
        reads_only_length(&plan, id, &vec![source.clone(); sources])
    };
    let length = || Operation::ArrayLen { array: ROWS };
    let compare = Operation::NumberCompare {
        op: Comparison::Less,
        left: LENGTH,
        right: LENGTH,
    };
    let convert = |value| Operation::Convert {
        from: NumericType::Int,
        to: NumericType::Number,
        value,
        loss: ConversionLoss::Fault,
    };
    let record = |value| Operation::RecordNew {
        fields: vec![RecordEntry { field: 0, value }],
    };
    let list = |value| Operation::ArrayNew {
        elements: vec![value],
    };
    let constant = Operation::Constant {
        constant: ConstantId(0),
    };
    assert!(recognized(1, vec![length()], Some(LENGTH)));
    let used = [
        compare,
        convert(LENGTH),
        record(LENGTH),
        list(LENGTH),
        constant,
    ];
    for step in used {
        let text = format!("{step:?}");
        assert!(
            recognized(1, vec![length(), step], Some(ValueId(2))),
            "{text}"
        );
    }

    let element = Operation::ArrayGet {
        array: ROWS,
        index: LENGTH,
        out_of_range: OutOfRange::Absent,
    };
    for step in [convert(ROWS), record(ROWS), list(ROWS), element, length()] {
        let text = format!("{step:?}");
        assert!(
            !recognized(1, vec![length(), step], Some(ValueId(2))),
            "{text}"
        );
    }
    // The function returns its rows, returns nothing, reads something else
    // first, has no instruction, or has another source.
    assert!(!recognized(1, vec![length()], Some(ROWS)));
    assert!(!recognized(1, vec![length()], None));
    assert!(!recognized(1, vec![list(ROWS)], Some(LENGTH)));
    assert!(!recognized(1, vec![], Some(LENGTH)));
    assert!(!recognized(2, vec![length()], Some(ValueId(2))));
    let plan = fixture();
    let missing = FunctionId(plan.functions.len() as u32);
    assert!(!reads_only_length(&plan, missing, &[source]));
}

#[test]
fn array_push_and_pop_use_the_length_and_optional_element_result_types() {
    let mut plan = fixture();
    let array = TypeId(plan.types.len() as u32);
    let optional = TypeId(array.0 + 1);
    plan.types.extend([
        TypeDef::Array { element: INT },
        TypeDef::Optional { value: INT },
    ]);
    plan.functions[2].body.instructions = vec![
        instruction(
            Some(INT),
            Operation::Constant {
                constant: ConstantId(0),
            },
        ),
        instruction(Some(array), Operation::ArrayNew { elements: vec![] }),
        instruction(
            Some(INT),
            Operation::ArrayPush {
                array: ValueId(1),
                value: ValueId(0),
            },
        ),
        instruction(Some(optional), Operation::ArrayPop { array: ValueId(1) }),
    ];
    for index in [2, 3] {
        mutation(&plan, ResultType, |changed| {
            changed.functions[2].body.instructions[index].result = Some(array);
        });
    }
}

#[test]
fn the_comparison_of_a_sort_takes_two_elements_and_then_its_captures() {
    let mut plan = fixture();
    let array = TypeId(plan.types.len() as u32);
    let elements_first = TypeId(array.0 + 1);
    let captures_first = TypeId(array.0 + 2);
    let signature = |parameters| TypeDef::Signature {
        parameters,
        result: INT,
    };
    plan.types.extend([
        TypeDef::Array { element: INT },
        signature(vec![INT, INT, STRING]),
        signature(vec![STRING, INT, INT]),
    ]);
    let captured = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: STRING,
        value: Literal::String { value: "".into() },
    });
    let compare = FunctionId(plan.functions.len() as u32);
    let mut comparison = function(elements_first, vec![INT, INT, STRING], FunctionKind::Pure);
    // This parameter is an element in either order.
    comparison.body.exit = Exit::Return {
        value: Some(ValueId(1)),
    };
    plan.functions.push(comparison);
    let caller = &mut plan.functions[2];
    caller.calls.insert(compare);
    caller.body.instructions = vec![
        instruction(Some(STRING), Operation::Constant { constant: captured }),
        instruction(Some(array), Operation::ArrayNew { elements: vec![] }),
        instruction(
            Some(array),
            Operation::ArraySort {
                array: ValueId(1),
                compare,
                captures: vec![ValueId(0)],
            },
        ),
    ];
    mutation(&plan, FunctionSignature, |changed| {
        let comparison = &mut changed.functions[compare.0 as usize];
        comparison.signature = captures_first;
        comparison.body.parameters = vec![STRING, INT, INT];
    });
}

#[test]
fn resolving_a_live_input_row_keeps_its_write_contract() {
    let mut plan = fixture();
    let caller = &mut plan.functions[0];
    caller.effects.reads.relations.insert(RELATION);
    caller.effects.writes.insert(FieldUse {
        relation: RELATION,
        field: FIELD,
    });
    caller
        .effects
        .writes_through_parameters
        .insert(REF_PARAM, PlanKeys::from([FIELD]));
    plan.handlers.get_mut(&HANDLE).unwrap().effects = caller.effects.clone();
    caller.body.instructions = vec![
        instruction(
            Some(ROW_REF),
            Operation::RowResolve {
                relation: RELATION,
                row: ValueId(1),
            },
        ),
        instruction(
            Some(INT),
            Operation::Constant {
                constant: ConstantId(0),
            },
        ),
        instruction(
            None,
            Operation::RowSet {
                row: ValueId(3),
                field: FIELD,
                value: ValueId(4),
            },
        ),
    ];
    mutation(&plan, UndeclaredReferenceWrite, |changed| {
        changed.functions[0]
            .effects
            .writes_through_parameters
            .clear();
        changed
            .handlers
            .get_mut(&HANDLE)
            .unwrap()
            .effects
            .writes_through_parameters
            .clear();
    });
    mutation(&plan, UndeclaredReferenceWrite, |changed| {
        let InputKind::Reference { writes, .. } =
            &mut changed.inputs.get_mut(&InputId(0)).unwrap().kind
        else {
            unreachable!()
        };
        writes.clear();
    });
}

#[test]
fn array_writes_join_proven_reference_origins_through_tracked_aliases() {
    let (mut plan, _) = Observation::Remove.fixture(0);
    let array = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Array { element: ROW_REF });
    let zero = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 0 },
    });
    let original = ValueId(6);
    let alias = ValueId(7);
    let index = ValueId(5);
    let row = ValueId(9);
    let caller = &mut plan.functions[0];
    caller.effects.context.insert(ContextValue::Owner);
    caller.effects.creates.insert(RELATION);
    caller.effects.writes.insert(FieldUse {
        relation: RELATION,
        field: FIELD,
    });
    caller
        .effects
        .writes_through_parameters
        .insert(REF_PARAM, PlanKeys::from([FIELD]));
    plan.handlers.get_mut(&HANDLE).unwrap().effects = caller.effects.clone();
    caller.body.instructions = vec![
        instruction(
            Some(ROW_REF),
            Operation::Context {
                value: ContextValue::Owner,
            },
        ),
        instruction(
            Some(ROW_REF),
            Operation::RowCreate {
                relation: RELATION,
                site: SITE,
                record: ValueId(0),
            },
        ),
        instruction(Some(INT), Operation::Constant { constant: zero }),
        instruction(
            Some(array),
            Operation::ArrayNew {
                elements: vec![ValueId(1)],
            },
        ),
        instruction(Some(array), Operation::Copy { value: original }),
        instruction(
            Some(array),
            Operation::ArraySet {
                array: alias,
                index,
                value: ValueId(4),
            },
        ),
        instruction(
            Some(ROW_REF),
            Operation::ArrayGet {
                array: original,
                index,
                out_of_range: OutOfRange::Fault,
            },
        ),
        instruction(
            None,
            Operation::RowSet {
                row,
                field: FIELD,
                value: index,
            },
        ),
        instruction(None, Operation::RowRemove { row }),
    ];
    let writes = |value| {
        [
            instruction(
                Some(INT),
                Operation::ArrayPush {
                    array: alias,
                    value,
                },
            ),
            instruction(
                Some(array),
                Operation::ArraySet {
                    array: alias,
                    index,
                    value,
                },
            ),
            instruction(
                Some(array),
                Operation::ArrayFill {
                    array: alias,
                    start: index,
                    end: None,
                    value,
                },
            ),
            instruction(
                Some(array),
                Operation::ArraySplice {
                    array: alias,
                    start: index,
                    delete: index,
                    insert: vec![value],
                },
            ),
        ]
    };
    let array_set = caller.body.instructions[5].clone();
    for (proven, unbound) in writes(ValueId(4)).into_iter().zip(writes(ValueId(3))) {
        plan.functions[0].body.instructions[5] = proven;
        mutation(&plan, UndeclaredWrite, |changed| {
            changed.functions[0].effects.writes.clear();
        });
        mutation(&plan, UndeclaredReferenceWrite, |changed| {
            changed.functions[0]
                .effects
                .writes_through_parameters
                .clear();
        });
        mutation(&plan, InvalidReferenceOrigin, |changed| {
            changed.functions[0].body.instructions[5] = unbound;
        });
    }

    plan.functions[0].body.instructions[5] = array_set;
    mutation(&plan, InvalidReferenceOrigin, |changed| {
        let nested = TypeId(changed.types.len() as u32);
        changed.types.push(TypeDef::Array { element: array });
        let instructions = &mut changed.functions[0].body.instructions;
        instructions.remove(7);
        // Projecting an array from another array loses its identity.
        instructions[4].operation = Operation::Block {
            arm: Box::new(Arm {
                arguments: vec![original, index],
                body: Block {
                    parameters: vec![array, INT],
                    result: Some(array),
                    instructions: vec![
                        instruction(
                            Some(nested),
                            Operation::ArrayNew {
                                elements: vec![ValueId(0)],
                            },
                        ),
                        instruction(
                            Some(array),
                            Operation::ArrayGet {
                                array: ValueId(2),
                                index: ValueId(1),
                                out_of_range: OutOfRange::Fault,
                            },
                        ),
                    ],
                    exit: Exit::Yield {
                        value: Some(ValueId(3)),
                    },
                },
            }),
        };
    });
}

#[test]
fn row_removal_rejects_array_origins_after_a_call_can_replace_elements() {
    for (nested, forwarded) in [(false, false), (true, false), (false, true), (true, true)] {
        let (mut plan, _) = Observation::Remove.fixture(0);
        let array = TypeId(plan.types.len() as u32);
        let record = TypeId(array.0 + 1);
        let signature = TypeId(record.0 + 1);
        let integers = TypeId(signature.0 + 1);
        let argument = if nested { record } else { array };
        plan.types.extend([
            TypeDef::Array { element: ROW_REF },
            TypeDef::Record {
                fields: PlanTable::from([(0, field(array))]),
            },
            TypeDef::Signature {
                parameters: vec![argument, INT],
                result: UNIT,
            },
            TypeDef::Array { element: INT },
        ]);

        let helper_id = FunctionId(plan.functions.len() as u32);
        let mut helper = function(signature, vec![argument, INT], FunctionKind::Handler);
        helper.effects.context.insert(ContextValue::Owner);
        let array_parameter = if nested {
            helper.body.instructions.push(instruction(
                Some(array),
                Operation::RecordGet {
                    record: ValueId(0),
                    field: 0,
                },
            ));
            ValueId(2)
        } else {
            ValueId(0)
        };
        let owner = ValueId(2 + helper.body.instructions.len() as u32);
        helper.body.instructions.extend([
            instruction(
                Some(ROW_REF),
                Operation::Context {
                    value: ContextValue::Owner,
                },
            ),
            instruction(
                Some(array),
                Operation::ArraySet {
                    array: array_parameter,
                    index: ValueId(1),
                    value: owner,
                },
            ),
        ]);
        let callee = if forwarded {
            let instructions = std::mem::take(&mut helper.body.instructions);
            helper.body.instructions.push(instruction(
                None,
                Operation::Block {
                    arm: Box::new(Arm {
                        arguments: vec![ValueId(0), ValueId(1)],
                        body: Block {
                            parameters: vec![argument, INT],
                            result: None,
                            instructions,
                            exit: Exit::Yield { value: None },
                        },
                    }),
                },
            ));
            let mut forwarder = function(signature, vec![argument, INT], FunctionKind::Handler);
            forwarder.calls.insert(helper_id);
            forwarder.effects = helper.effects.clone();
            forwarder.body.instructions.push(instruction(
                None,
                Operation::Call {
                    function: helper_id,
                    arguments: vec![ValueId(0), ValueId(1)],
                },
            ));
            plan.functions.extend([helper, forwarder]);
            FunctionId(helper_id.0 + 1)
        } else {
            plan.functions.push(helper);
            helper_id
        };

        let zero = ConstantId(plan.constants.len() as u32);
        plan.constants.push(Constant::Value {
            ty: INT,
            value: Literal::Int { value: 0 },
        });
        let caller = &mut plan.functions[0];
        caller.calls.insert(callee);
        caller.effects.context.insert(ContextValue::Owner);
        plan.handlers.get_mut(&HANDLE).unwrap().effects = caller.effects.clone();
        caller.body.instructions = vec![
            instruction(
                Some(array),
                Operation::ArrayNew {
                    elements: vec![ValueId(1)],
                },
            ),
            instruction(
                Some(record),
                Operation::RecordNew {
                    fields: vec![RecordEntry {
                        field: 0,
                        value: ValueId(3),
                    }],
                },
            ),
            instruction(Some(INT), Operation::Constant { constant: zero }),
            instruction(
                None,
                Operation::Call {
                    function: callee,
                    arguments: vec![ValueId(if nested { 4 } else { 3 }), ValueId(5)],
                },
            ),
            instruction(
                Some(array),
                Operation::ArrayNew {
                    elements: vec![ValueId(1)],
                },
            ),
            instruction(
                Some(ROW_REF),
                Operation::ArrayGet {
                    array: ValueId(6),
                    index: ValueId(5),
                    out_of_range: OutOfRange::Fault,
                },
            ),
            instruction(None, Operation::RowRemove { row: ValueId(7) }),
        ];
        verify_plan(&plan).expect("an array allocated after the call keeps its reference origins");
        let read_original = instruction(
            Some(ROW_REF),
            Operation::ArrayGet {
                array: ValueId(3),
                index: ValueId(5),
                out_of_range: OutOfRange::Fault,
            },
        );
        mutation(&plan, InvalidReferenceOrigin, |changed| {
            changed.functions[0].body.instructions[5] = read_original.clone();
        });

        plan.functions[0].body.instructions[5] = read_original;
        let mut read_only = vec![];
        if nested {
            read_only.push(instruction(
                Some(array),
                Operation::RecordGet {
                    record: ValueId(0),
                    field: 0,
                },
            ));
        }
        read_only.push(instruction(
            Some(ROW_REF),
            Operation::ArrayGet {
                array: array_parameter,
                index: ValueId(1),
                out_of_range: OutOfRange::Fault,
            },
        ));
        if forwarded {
            plan.functions[callee.0 as usize].body.instructions = read_only.clone();
            verify_plan(&plan).expect("an unused call declaration preserves reference origins");
            plan.functions[callee.0 as usize].body.instructions = vec![instruction(
                None,
                Operation::Call {
                    function: helper_id,
                    arguments: vec![ValueId(0), ValueId(1)],
                },
            )];
        }
        let fresh_integers = ValueId(2 + read_only.len() as u32);
        read_only.extend([
            instruction(
                Some(integers),
                Operation::ArrayNew {
                    elements: vec![ValueId(1)],
                },
            ),
            instruction(
                Some(INT),
                Operation::ArrayPush {
                    array: fresh_integers,
                    value: ValueId(1),
                },
            ),
        ]);
        plan.functions[helper_id.0 as usize].body.instructions = read_only;
        verify_plan(&plan)
            .expect("a call that writes a local int array preserves reference origins");
    }
}

#[test]
fn forwarded_array_writes_follow_the_mutated_argument_position() {
    let (mut plan, _) = Observation::Remove.fixture(0);
    let array = TypeId(plan.types.len() as u32);
    let signature = TypeId(array.0 + 1);
    let parameters = vec![array, array, INT];
    plan.types.extend([
        TypeDef::Array { element: ROW_REF },
        TypeDef::Signature {
            parameters: parameters.clone(),
            result: UNIT,
        },
    ]);
    let zero = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 0 },
    });
    let writer_id = FunctionId(plan.functions.len() as u32);
    let forwarder_id = FunctionId(writer_id.0 + 1);
    let mut writer = function(signature, parameters.clone(), FunctionKind::Handler);
    writer.effects.context.insert(ContextValue::Owner);
    writer.body.instructions = vec![
        instruction(
            Some(ROW_REF),
            Operation::Context {
                value: ContextValue::Owner,
            },
        ),
        instruction(
            Some(array),
            Operation::ArraySet {
                array: ValueId(1),
                index: ValueId(2),
                value: ValueId(3),
            },
        ),
    ];
    let mut forwarder = function(signature, parameters, FunctionKind::Handler);
    forwarder.calls.insert(writer_id);
    forwarder.effects = writer.effects.clone();
    forwarder.body.instructions = vec![instruction(
        None,
        Operation::Call {
            function: writer_id,
            arguments: vec![ValueId(1), ValueId(0), ValueId(2)],
        },
    )];
    plan.functions.extend([writer, forwarder]);

    let caller = &mut plan.functions[0];
    caller.calls.insert(forwarder_id);
    caller.effects.context.insert(ContextValue::Owner);
    plan.handlers.get_mut(&HANDLE).unwrap().effects = caller.effects.clone();
    let fresh = instruction(
        Some(array),
        Operation::ArrayNew {
            elements: vec![ValueId(1)],
        },
    );
    caller.body.instructions = vec![
        fresh.clone(),
        fresh,
        instruction(Some(INT), Operation::Constant { constant: zero }),
        instruction(
            None,
            Operation::Call {
                function: forwarder_id,
                arguments: vec![ValueId(3), ValueId(4), ValueId(5)],
            },
        ),
        instruction(
            Some(ROW_REF),
            Operation::ArrayGet {
                array: ValueId(4),
                index: ValueId(5),
                out_of_range: OutOfRange::Fault,
            },
        ),
        instruction(None, Operation::RowRemove { row: ValueId(6) }),
    ];
    mutation(&plan, InvalidReferenceOrigin, |changed| {
        let Operation::ArrayGet { array, .. } =
            &mut changed.functions[0].body.instructions[4].operation
        else {
            unreachable!()
        };
        *array = ValueId(3);
    });
}

#[test]
fn bootstrap_profile_admits_and_executes_structured_library_calls() {
    use commonfabric_core_oplib::{Fuel, collections::Data, profile};

    let mut plan = fixture();
    let optional_string = TypeId(plan.types.len() as u32);
    let captures = TypeId(optional_string.0 + 1);
    let groups = TypeId(optional_string.0 + 2);
    let matched = TypeId(optional_string.0 + 3);
    let nullable = TypeId(optional_string.0 + 4);
    let strings = TypeId(optional_string.0 + 5);
    plan.types.extend([
        TypeDef::Optional { value: STRING },
        TypeDef::Array {
            element: optional_string,
        },
        TypeDef::Record {
            fields: PlanTable::from([(0, field(optional_string))]),
        },
        TypeDef::Record {
            fields: PlanTable::from([
                (0, field(captures)),
                (1, field(NUMBER)),
                (2, field(STRING)),
                (
                    3,
                    FieldType {
                        optional: true,
                        ..field(groups)
                    },
                ),
            ]),
        },
        TypeDef::Union {
            cases: PlanTable::from([(0, NULL), (1, matched)]),
        },
        TypeDef::Array { element: STRING },
    ]);
    let source = ConstantId(plan.constants.len() as u32);
    plan.constants[1] = Constant::Regex {
        source: "(?<letter>A)".into(),
        global: false,
        ignore_case: false,
        multiline: false,
        dot_all: false,
        unicode: true,
    };
    for value in ["A", "NFC"] {
        plan.constants.push(Constant::Value {
            ty: STRING,
            value: Literal::String {
                value: value.into(),
            },
        });
    }
    plan.functions[2].body.instructions = vec![
        instruction(Some(STRING), Operation::Constant { constant: source }),
        instruction(
            Some(STRING),
            Operation::Constant {
                constant: ConstantId(source.0 + 1),
            },
        ),
        instruction(
            Some(strings),
            Operation::ArrayNew {
                elements: vec![ValueId(0)],
            },
        ),
    ];
    for (op, args, result, regex) in [
        (
            BootstrapLibraryOp::StringNormalize,
            vec![ValueId(0), ValueId(1)],
            STRING,
            None,
        ),
        (
            BootstrapLibraryOp::RegExpExec,
            vec![ValueId(0)],
            nullable,
            Some(ConstantId(1)),
        ),
        (
            BootstrapLibraryOp::ArrayLength,
            vec![ValueId(2)],
            NUMBER,
            None,
        ),
        (BootstrapLibraryOp::MathAbs, vec![ValueId(5)], NUMBER, None),
    ] {
        plan.functions[2].body.instructions.push(instruction(
            Some(result),
            Operation::Library {
                op: LibraryOpId(op as u32),
                arguments: args,
                regex,
            },
        ));
    }
    install(&plan, &[]).unwrap();
    mutation(&plan, ResultType, |changed| {
        changed.types[groups.0 as usize] = TypeDef::Record {
            fields: PlanTable::new(),
        };
    });
    let fuel = &mut Fuel::new(100_000);
    let normalize = profile::operation(BootstrapLibraryOp::StringNormalize as u32).unwrap();
    assert_eq!(
        normalize.run(vec![Data::text("A\u{30a}"), Data::text("NFC")], None, fuel),
        Ok(Data::text("Å")),
    );
    let exec = profile::operation(BootstrapLibraryOp::RegExpExec as u32).unwrap();
    let source: Vec<_> = "(?<letter>A)".encode_utf16().collect();
    let regex = || {
        Some(profile::RegExp {
            source: &source,
            flags: &[b'u' as u16],
        })
    };
    assert!(matches!(
        exec.run(vec![Data::text("A")], regex(), fuel),
        Ok(Data::Record(fields)) if fields.len() == 4
    ));
    assert_eq!(
        exec.run(vec![Data::text("B")], regex(), fuel),
        Ok(Data::Null)
    );
}

/// A field that a mail can lack is an optional field of the plan's type. The
/// first field of what `pop` gives is always there and can hold `undefined`.
/// Taking a key out of a header leaves both fields of the rest optional.
#[test]
fn a_library_result_has_its_optional_fields_where_the_operation_leaves_them_out() {
    let mut plan = fixture();
    let first = plan.types.len() as u32;
    let [
        bytes,
        strings,
        address,
        addresses,
        file,
        files,
        header,
        headers,
        mail,
    ] = std::array::from_fn(|at| TypeId(first + at as u32));
    let [maybe, popped, rest, pair] = std::array::from_fn(|at| TypeId(mail.0 + 1 + at as u32));
    let absent = |ty| FieldType {
        optional: true,
        ..field(ty)
    };
    let record = |fields: Vec<FieldType>| TypeDef::Record {
        fields: (0..).zip(fields).collect(),
    };
    let array = |element| TypeDef::Array { element };
    let text = || absent(STRING);
    plan.types.extend([
        TypeDef::Bytes,
        array(STRING),
        record(vec![field(STRING), text()]),
        array(address),
        record(vec![field(bytes), text(), text(), field(STRING)]),
        array(file),
        record(vec![field(STRING), field(STRING)]),
        array(header),
        record(vec![
            field(files),
            field(addresses),
            field(addresses),
            text(),
            field(addresses),
            field(headers),
            text(),
            field(strings),
            text(),
            field(strings),
            field(strings),
            field(addresses),
            text(),
            text(),
            field(addresses),
        ]),
        TypeDef::Optional { value: STRING },
        record(vec![field(maybe), field(strings)]),
        record(vec![text(), text()]),
        record(vec![field(maybe), field(rest)]),
    ]);
    let zero = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 0 },
    });
    let key = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: STRING,
        value: Literal::String { value: "0".into() },
    });
    let source = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: STRING,
        value: Literal::String {
            value: "Subject: a".into(),
        },
    });
    let library = |op: BootstrapLibraryOp, argument| Operation::Library {
        op: LibraryOpId(op as u32),
        arguments: vec![ValueId(argument)],
        regex: None,
    };
    plan.functions[2].body.instructions = vec![
        instruction(Some(STRING), Operation::Constant { constant: source }),
        instruction(Some(bytes), library(BootstrapLibraryOp::BytesFromText, 0)),
        instruction(Some(mail), library(BootstrapLibraryOp::ParseMail, 1)),
        instruction(
            Some(strings),
            Operation::ArrayNew {
                elements: vec![ValueId(0)],
            },
        ),
        instruction(Some(popped), library(BootstrapLibraryOp::ArrayPop, 3)),
        instruction(
            Some(headers),
            Operation::RecordGet {
                record: ValueId(2),
                field: 5,
            },
        ),
        instruction(Some(INT), Operation::Constant { constant: zero }),
        instruction(
            Some(header),
            Operation::ArrayGet {
                array: ValueId(5),
                index: ValueId(6),
                out_of_range: OutOfRange::Fault,
            },
        ),
        instruction(Some(STRING), Operation::Constant { constant: key }),
        instruction(
            Some(pair),
            Operation::Library {
                op: LibraryOpId(BootstrapLibraryOp::RecordDestructure as u32),
                arguments: vec![ValueId(7), ValueId(8)],
                regex: None,
            },
        ),
    ];
    install(&plan, &[]).unwrap();
    for (ty, at, changed) in [
        (mail, 12, field(STRING)),
        (mail, 13, field(maybe)),
        (mail, 3, absent(NUMBER)),
        (mail, 7, absent(strings)),
        (file, 2, field(STRING)),
        (popped, 0, absent(STRING)),
        (rest, 1, field(STRING)),
        (rest, 1, absent(NUMBER)),
        (mail, 15, text()),
    ] {
        mutation(&plan, ResultType, |plan| {
            let TypeDef::Record { fields } = &mut plan.types[ty.0 as usize] else {
                unreachable!()
            };
            fields.insert(at, changed);
        });
    }
}

#[test]
fn bootstrap_profile_admits_and_executes_entries_with_typed_key_and_value_fields() {
    use commonfabric_core_oplib::{Fuel, collections::Data, profile};

    let text = "value";
    let number = 42.0;
    for (op, key_type, value_type, input_type, literal, argument, key, value) in [
        (
            BootstrapLibraryOp::ArrayEntries,
            NUMBER,
            NUMBER,
            TypeDef::Array { element: NUMBER },
            Literal::Array {
                elements: vec![Literal::Number {
                    value: Number::new(number),
                }],
            },
            Data::Array(vec![Data::number(number)]),
            Data::number(0.0),
            Data::number(number),
        ),
        (
            BootstrapLibraryOp::RecordEntries,
            STRING,
            STRING,
            TypeDef::Record {
                fields: PlanTable::from([(0, field(STRING))]),
            },
            Literal::Record {
                fields: vec![LiteralField {
                    field: 0,
                    value: Literal::String { value: text.into() },
                }],
            },
            Data::Record(vec![(vec![u16::from(b'0')], Data::text(text))]),
            Data::text("0"),
            Data::text(text),
        ),
        (
            BootstrapLibraryOp::ArrayEntries,
            NUMBER,
            STRING,
            TypeDef::Array { element: STRING },
            Literal::Array {
                elements: vec![Literal::String { value: text.into() }],
            },
            Data::Array(vec![Data::text(text)]),
            Data::number(0.0),
            Data::text(text),
        ),
        (
            BootstrapLibraryOp::RecordEntries,
            STRING,
            NUMBER,
            TypeDef::Record {
                fields: PlanTable::from([(0, field(NUMBER))]),
            },
            Literal::Record {
                fields: vec![LiteralField {
                    field: 0,
                    value: Literal::Number {
                        value: Number::new(number),
                    },
                }],
            },
            Data::Record(vec![(vec![u16::from(b'0')], Data::number(number))]),
            Data::text("0"),
            Data::number(number),
        ),
    ] {
        let mut plan = fixture();
        let input = TypeId(plan.types.len() as u32);
        let entry = TypeId(input.0 + 1);
        let entries = TypeId(input.0 + 2);
        plan.types.extend([
            input_type,
            TypeDef::Record {
                fields: PlanTable::from([(0, field(key_type)), (1, field(value_type))]),
            },
            TypeDef::Array { element: entry },
        ]);
        let constant = ConstantId(plan.constants.len() as u32);
        plan.constants.push(Constant::Value {
            ty: input,
            value: literal,
        });
        let zero = ConstantId(plan.constants.len() as u32);
        plan.constants.push(Constant::Value {
            ty: INT,
            value: Literal::Int { value: 0 },
        });
        plan.functions[2].body.instructions = vec![
            instruction(Some(input), Operation::Constant { constant }),
            instruction(
                Some(entries),
                Operation::Library {
                    op: LibraryOpId(op as u32),
                    arguments: vec![ValueId(0)],
                    regex: None,
                },
            ),
            instruction(Some(INT), Operation::Constant { constant: zero }),
            instruction(
                Some(entry),
                Operation::ArrayGet {
                    array: ValueId(1),
                    index: ValueId(2),
                    out_of_range: OutOfRange::Fault,
                },
            ),
            instruction(
                Some(key_type),
                Operation::RecordGet {
                    record: ValueId(3),
                    field: 0,
                },
            ),
            instruction(
                Some(value_type),
                Operation::RecordGet {
                    record: ValueId(3),
                    field: 1,
                },
            ),
        ];
        install(&plan, &[]).unwrap();
        mutation(&plan, ResultType, |changed| {
            changed.types[entry.0 as usize] = TypeDef::Array { element: key_type };
        });
        if key_type != value_type {
            mutation(&plan, ResultType, |changed| {
                changed.types[entry.0 as usize] = TypeDef::Record {
                    fields: PlanTable::from([(0, field(value_type)), (1, field(key_type))]),
                };
            });
            mutation(&plan, ResultType, |changed| {
                changed.functions[2].body.instructions[5].result = Some(key_type);
            });
        }
        assert_eq!(
            profile::operation(op as u32).unwrap().run(
                vec![argument],
                None,
                &mut Fuel::new(100_000)
            ),
            Ok(Data::Array(vec![Data::Record(vec![
                (vec![u16::from(b'0')], key),
                (vec![u16::from(b'1')], value),
            ])])),
            "{op:?}",
        );
    }
}

#[test]
fn an_element_that_can_be_absent_has_an_optional_type() {
    let mut plan = fixture();
    let array = TypeId(plan.types.len() as u32);
    let maybe = TypeId(array.0 + 1);
    plan.types.extend([
        TypeDef::Array { element: INT },
        TypeDef::Optional { value: INT },
    ]);
    let constant = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 0 },
    });
    for (out_of_range, result, other) in [
        (OutOfRange::Fault, INT, maybe),
        (OutOfRange::Absent, maybe, INT),
    ] {
        plan.functions[2].body.instructions = vec![
            instruction(Some(INT), Operation::Constant { constant }),
            instruction(
                Some(array),
                Operation::ArrayNew {
                    elements: vec![ValueId(0)],
                },
            ),
            instruction(
                Some(result),
                Operation::ArrayGet {
                    array: ValueId(1),
                    index: ValueId(0),
                    out_of_range,
                },
            ),
        ];
        mutation(&plan, ResultType, |changed| {
            changed.functions[2].body.instructions[2].result = Some(other);
        });
    }
}

#[test]
fn installed_plans_retain_reusable_compiled_regexp_literals() {
    let plan = fixture();
    let owned =
        InstalledPlan::from_executable(plan.clone(), executable_hash(&plan).unwrap()).unwrap();
    let literal = ConstantId(1);
    for verified in [verify_plan(&plan).unwrap(), owned.verified()] {
        let search = verified.regexp(literal).unwrap();
        assert!(verified.regexp(ConstantId(0)).is_none());
        for (text, expected) in [("zzAAA", Some(2)), ("zzz", None)] {
            assert_eq!(
                search(
                    &Text::from(text).to_utf16(),
                    &mut commonfabric_core_oplib::Fuel::new(100_000)
                ),
                Ok(expected),
            );
        }
    }
    assert!(std::ptr::eq(
        owned.verified().regexp(literal).unwrap(),
        owned.verified().regexp(literal).unwrap()
    ));
}

fn install(plan: &ExecutablePlan, imports: &[&InstalledPlan]) -> Check<InstalledPlan> {
    InstalledPlan::install_with_imports(
        &encode_executable(plan).unwrap(),
        executable_hash(plan).unwrap(),
        imports,
    )
}

#[test]
fn installation_refuses_an_underivable_lattice_pair() {
    for (private, public) in [(PolicyId(5), PolicyId(9)), (PolicyId(9), PolicyId(5))] {
        let mut plan = fixture();
        let public_policy = plan.policies.remove(&POLICY).unwrap();
        let mut private_policy = public_policy.clone();
        private_policy.confidentiality.clauses.insert(PolicyClause {
            alternatives: PlanKeys::from([PolicyAtom {
                kind: 0,
                parameters: vec![AtomParameter::Principal {
                    value: "did:key:owner".into(),
                }],
                guards: PlanTable::new(),
                evidence: PlanTable::new(),
            }]),
        });
        plan.policies
            .extend([(private, private_policy), (public, public_policy)]);
        plan.functions[0].effects.creates.insert(RELATION);
        plan.handlers.get_mut(&HANDLE).unwrap().effects = plan.functions[0].effects.clone();
        plan.functions[0].body.instructions.push(instruction(
            Some(ROW_REF),
            Operation::RowCreate {
                relation: RELATION,
                site: SITE,
                record: ValueId(0),
            },
        ));
        let site = InstructionSite {
            function: FunctionId(0),
            block_path: vec![],
            instruction: 0,
        };
        plan.labels.extend([
            (
                LabelTarget::SinkValue { site: site.clone() },
                LabelExpr::Declared { policy: public },
            ),
            (
                LabelTarget::SinkDestination { site: site.clone() },
                LabelExpr::Declared { policy: public },
            ),
            (
                LabelTarget::SinkBranch { site: site.clone() },
                LabelExpr::Declared { policy: private },
            ),
        ]);
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        relation.policies.write_ceiling = Some(private);
        install(&plan, &[]).unwrap();

        required_mutation("T-LABEL-8 underivable pair", || {
            plan.relations
                .get_mut(&RELATION)
                .unwrap()
                .policies
                .write_ceiling = Some(public);
            assert_rejection(install(&plan, &[]).unwrap_err(), UnderivableFlow);
        });
        plan.labels
            .insert(LabelTarget::SinkBranch { site }, LabelExpr::Dynamic);
        install(&plan, &[]).unwrap();
    }
}

#[test]
fn local_reference_call_obligations_require_target_relation_coverage() {
    let mut plan = fixture();
    let signature = TypeId(plan.types.len() as u32);
    let holder = TypeId(signature.0 + 1);
    plan.types.extend([
        TypeDef::Signature {
            parameters: vec![ROW_REF],
            result: UNIT,
        },
        TypeDef::Row {
            fields: PlanTable::from([(FIELD, field(ROW_REF)), (FieldId(1), field(ROW_REF))]),
        },
    ]);
    let mut helper = function(signature, vec![ROW_REF], FunctionKind::Handler);
    let parameter = ParameterId(0);
    helper
        .effects
        .reads
        .through_parameters
        .insert(parameter, PlanKeys::from([FIELD]));
    helper
        .effects
        .writes_through_parameters
        .insert(parameter, PlanKeys::from([FIELD]));
    helper.body.instructions = vec![
        instruction(
            Some(INT),
            Operation::RowGet {
                row: ValueId(0),
                field: FIELD,
            },
        ),
        instruction(
            None,
            Operation::RowSet {
                row: ValueId(0),
                field: FIELD,
                value: ValueId(1),
            },
        ),
    ];
    let helper_id = FunctionId(plan.functions.len() as u32);
    plan.functions.push(helper);
    let caller = &mut plan.functions[0];
    let destination = FieldUse {
        relation: RELATION,
        field: FIELD,
    };
    caller.effects.creates.insert(RELATION);
    caller.effects.reads.relations.insert(RELATION);
    caller.effects.reads.fields.insert(destination.clone());
    caller.effects.writes.insert(destination);
    caller.calls.insert(helper_id);
    caller.body.instructions = vec![
        instruction(
            Some(ROW_REF),
            Operation::RowCreate {
                relation: RELATION,
                site: SITE,
                record: ValueId(0),
            },
        ),
        instruction(
            Some(holder),
            Operation::RecordNew {
                fields: vec![
                    RecordEntry {
                        field: 0,
                        value: ValueId(3),
                    },
                    RecordEntry {
                        field: 1,
                        value: ValueId(1),
                    },
                ],
            },
        ),
        instruction(
            Some(ROW_REF),
            Operation::RowGet {
                row: ValueId(4),
                field: FIELD,
            },
        ),
        instruction(
            None,
            Operation::Call {
                function: helper_id,
                arguments: vec![ValueId(5)],
            },
        ),
    ];
    plan.handlers.get_mut(&HANDLE).unwrap().effects = caller.effects.clone();
    for (check, rejection, clear) in [
        ("CORE-42 local reference read at call", UndeclaredRead, true),
        (
            "CORE-42 local reference write at call",
            UndeclaredWrite,
            false,
        ),
    ] {
        required_mutation(check, || {
            mutation(&plan, rejection, |changed| {
                let effects = &mut changed.functions[0].effects;
                if clear {
                    effects.reads.fields.clear();
                } else {
                    effects.writes.clear();
                }
                changed.handlers.get_mut(&HANDLE).unwrap().effects = effects.clone();
            });
        });
    }
    required_mutation("CORE-42 unresolved call reference", || {
        let id = FunctionId(plan.functions.len() as u32);
        let identity_signature = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Signature {
            parameters: vec![ROW_REF],
            result: ROW_REF,
        });
        let mut identity = function(identity_signature, vec![ROW_REF], FunctionKind::Pure);
        identity.body.exit = Exit::Return {
            value: Some(ValueId(0)),
        };
        plan.functions.push(identity);
        plan.functions[0].calls.insert(id);
        mutation(&plan, InvalidReferenceOrigin, |changed| {
            changed.functions[0].body.instructions[2] = instruction(
                Some(ROW_REF),
                Operation::Call {
                    function: id,
                    arguments: vec![ValueId(1)],
                },
            );
        });
    });
}

#[test]
fn projected_writable_requires_the_input_write_contract() {
    let mut plan = fixture();
    let signature = TypeId(plan.types.len() as u32);
    let holder = TypeId(signature.0 + 1);
    plan.types.extend([
        TypeDef::Signature {
            parameters: vec![WRITABLE],
            result: UNIT,
        },
        TypeDef::Row {
            fields: PlanTable::from([(FIELD, field(WRITABLE))]),
        },
    ]);
    let mut helper = function(signature, vec![WRITABLE], FunctionKind::Handler);
    helper
        .effects
        .writes_through_parameters
        .insert(ParameterId(0), PlanKeys::from([FIELD]));
    helper.body.instructions = vec![
        instruction(
            Some(INT),
            Operation::Constant {
                constant: ConstantId(0),
            },
        ),
        instruction(
            None,
            Operation::FieldSet {
                reference: ValueId(0),
                value: ValueId(1),
            },
        ),
    ];
    let helper_id = FunctionId(plan.functions.len() as u32);
    plan.functions.push(helper);
    let caller = &mut plan.functions[0];
    caller.calls.insert(helper_id);
    caller.effects.writes.insert(FieldUse {
        relation: RELATION,
        field: FIELD,
    });
    caller
        .effects
        .writes_through_parameters
        .insert(FIELD_PARAM, PlanKeys::from([FIELD]));
    caller.body.instructions = vec![
        instruction(
            Some(holder),
            Operation::RecordNew {
                fields: vec![RecordEntry {
                    field: FIELD.0,
                    value: ValueId(2),
                }],
            },
        ),
        instruction(
            Some(WRITABLE),
            Operation::RowGet {
                row: ValueId(3),
                field: FIELD,
            },
        ),
        instruction(
            None,
            Operation::Call {
                function: helper_id,
                arguments: vec![ValueId(4)],
            },
        ),
    ];
    plan.handlers.get_mut(&HANDLE).unwrap().effects = caller.effects.clone();
    required_mutation("LABEL-45 projected writable input", || {
        mutation(&plan, UndeclaredReferenceWrite, |changed| {
            changed.functions[0]
                .effects
                .writes_through_parameters
                .clear();
            changed
                .handlers
                .get_mut(&HANDLE)
                .unwrap()
                .effects
                .writes_through_parameters
                .clear();
        });
    });
}

#[test]
fn call_obligations_follow_exact_binding_identity() {
    let mut plan = fixture();
    let collection = TypeId(plan.types.len() as u32);
    let rows = TypeId(collection.0 + 1);
    let helper_signature = TypeId(collection.0 + 2);
    let parameters = vec![ROW, collection, collection];
    plan.types.extend([
        TypeDef::Reference {
            kind: RefKind::Collection { row_type: ROW },
        },
        TypeDef::Array { element: ROW },
        TypeDef::Signature {
            parameters: vec![collection, collection],
            result: UNIT,
        },
    ]);
    plan.types[HANDLER_SIG.0 as usize] = TypeDef::Signature {
        parameters: parameters.clone(),
        result: UNIT,
    };
    let first = InputId(12);
    let second = InputId(7);
    for input in [first, second] {
        plan.inputs.insert(
            input,
            InputDef {
                wish: None,
                scope: None,
                ty: collection,
                default: None,
                requires_integrity: None,
                kind: InputKind::Reference {
                    reads: PlanKeys::new(),
                    writes: PlanKeys::new(),
                },
            },
        );
    }
    let mut helper = function(
        helper_signature,
        vec![collection, collection],
        FunctionKind::Pure,
    );
    helper.effects.reads.inputs.extend([first, second]);
    helper.effects.reads.relations.insert(RELATION);
    helper.effects.reads.through_parameters.extend([
        (ParameterId(0), PlanKeys::from([FieldId(first.0)])),
        (ParameterId(1), PlanKeys::from([FieldId(second.0)])),
    ]);
    helper.body.instructions.extend([0, 1].map(|id| {
        instruction(
            Some(rows),
            Operation::CollectionRead {
                collection: ValueId(id),
            },
        )
    }));
    let id = FunctionId(plan.functions.len() as u32);
    let caller = &mut plan.functions[0];
    caller.body.parameters = parameters;
    caller.calls.insert(id);
    caller.effects.reads.inputs = helper.effects.reads.inputs.clone();
    caller.effects.reads.relations = helper.effects.reads.relations.clone();
    caller.body.instructions = vec![instruction(
        None,
        Operation::Call {
            function: id,
            arguments: vec![ValueId(1), ValueId(2)],
        },
    )];
    let handler = plan.handlers.get_mut(&HANDLE).unwrap();
    handler.state = PlanTable::from([(REF_PARAM, first), (FIELD_PARAM, second)]);
    handler.effects = caller.effects.clone();
    plan.functions.push(helper);

    required_mutation("CORE-42 exact helper binding", || {
        for arguments in [[2, 1], [2, 2], [1, 1]] {
            mutation(&plan, UndeclaredRead, |changed| {
                changed.functions[0].body.instructions[0].operation = Operation::Call {
                    function: id,
                    arguments: arguments.map(ValueId).into(),
                };
            });
        }
    });
}

#[test]
fn query_helper_requires_proof_of_its_declared_input_binding() {
    let mut plan = fixture();
    let collection = TypeId(plan.types.len() as u32);
    let collections = TypeId(collection.0 + 1);
    let rows = TypeId(collection.0 + 2);
    let signature = TypeId(collection.0 + 3);
    plan.types.extend([
        TypeDef::Reference {
            kind: RefKind::Collection { row_type: ROW },
        },
        TypeDef::Array {
            element: collection,
        },
        TypeDef::Array { element: ROW },
        TypeDef::Signature {
            parameters: vec![collection],
            result: BOOL,
        },
    ]);
    let declared = InputId(2);
    let supplied = InputId(3);
    plan.inputs.extend([
        (
            declared,
            InputDef {
                wish: None,
                scope: None,
                ty: collection,
                kind: InputKind::Reference {
                    reads: PlanKeys::new(),
                    writes: PlanKeys::new(),
                },
                default: None,
                requires_integrity: None,
            },
        ),
        (
            supplied,
            InputDef {
                wish: None,
                scope: None,
                ty: collections,
                kind: InputKind::Value,
                default: None,
                requires_integrity: None,
            },
        ),
    ]);
    let constant = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: BOOL,
        value: Literal::Bool { value: true },
    });
    let predicate = FunctionId(plan.functions.len() as u32);
    let mut helper = function(signature, vec![collection], FunctionKind::Pure);
    helper
        .body
        .instructions
        .push(instruction(Some(BOOL), Operation::Constant { constant }));
    helper.body.exit = Exit::Return {
        value: Some(ValueId(1)),
    };
    plan.functions.push(helper);
    plan.queries.insert(
        QUERY,
        QueryDef {
            parameters: vec![],
            nodes: vec![
                QueryNode {
                    row_type: collection,
                    operator: Operator::Input {
                        input: supplied,
                        arguments: PlanTable::new(),
                    },
                },
                QueryNode {
                    row_type: collection,
                    operator: Operator::Filter {
                        from: QueryEdge {
                            node: NodeId(0),
                            row_type: collection,
                        },
                        predicate,
                    },
                },
            ],
            output: QueryEdge {
                node: NodeId(1),
                row_type: collection,
            },
            inputs: PlanKeys::from([
                ViewInput::Binding { input: declared },
                ViewInput::Binding { input: supplied },
                ViewInput::Relation { relation: RELATION },
            ]),
            viewer_dependent: false,
            identity: ElementIdentity::Untraced,
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        },
    );

    mutation(&plan, UndeclaredRead, |changed| {
        let helper = &mut changed.functions[predicate.0 as usize];
        helper.effects.reads.relations.insert(RELATION);
        helper.effects.reads.inputs.insert(declared);
        helper
            .effects
            .reads
            .through_parameters
            .insert(ParameterId(0), PlanKeys::from([FieldId(declared.0)]));
        helper.body.instructions.push(instruction(
            Some(rows),
            Operation::CollectionRead {
                collection: ValueId(0),
            },
        ));
    });
}

#[test]
fn collection_field_read_requires_both_relations() {
    use super::query::QueryCheck;

    let mut plan = query_fixture();
    let collection = TypeId(plan.types.len() as u32);
    let holder_row = TypeId(collection.0 + 1);
    let holder = RelationId(1);
    plan.types.extend([
        TypeDef::Reference {
            kind: RefKind::Collection { row_type: ROW },
        },
        TypeDef::Row {
            fields: PlanTable::from([(FIELD, field(collection))]),
        },
    ]);
    let mut relation = plan.relations[&RELATION].clone();
    relation.row_type = holder_row;
    let slot = relation.fields.get_mut(&FIELD).unwrap();
    slot.ty = field(collection);
    slot.default = None;
    plan.relations.insert(holder, relation);
    let field = FieldUse {
        relation: holder,
        field: FIELD,
    };
    let source = ViewInput::Relation { relation: holder };
    let target = ViewInput::ThroughField {
        field: field.clone(),
        target: RELATION,
    };
    let budget = schema::Budget::default();
    let schema = Schema::new(&plan, vec![], &budget, false).unwrap();
    let mut query = plan.queries[&QUERY].clone();
    query.inputs.extend([source.clone(), target.clone()]);
    query.parameters.push(Parameter {
        id: REF_PARAM,
        ty: ROW_REF,
        source: ParameterSource::Caller,
    });
    let node = QueryNode {
        row_type: ROW,
        operator: Operator::CollectionPointRead {
            collection: CollectionSource::Field { field },
            reference: QueryArgument::Parameter { id: REF_PARAM },
        },
    };
    let check = |query: &QueryDef| {
        QueryCheck {
            schema: &schema,
            query,
        }
        .operator(0, &node, &[], &mut Default::default())
    };
    check(&query).unwrap();
    for (check_id, dependency) in [
        ("PLAN-25 collection field holder", source),
        ("PLAN-25 collection field target", target),
    ] {
        required_mutation(check_id, || {
            let mut changed = query.clone();
            changed.inputs.remove(&dependency);
            assert_rejection(check(&changed).unwrap_err(), UndeclaredQueryInput);
        });
    }
}

#[test]
fn per_row_identity_belongs_to_the_consumed_edge() {
    let mut remote = fixture();
    let interface = InterfaceId(0);
    let contract = MinimumInterface {
        inputs: PlanTable::new(),
        outputs: PlanTable::new(),
        queries: PlanTable::new(),
        verbs: PlanTable::new(),
        allow_skip: false,
    };
    remote
        .interface
        .provides
        .insert(interface, contract.clone());
    let remote = install(&remote, &[]).unwrap();

    for by_reference in [false, true] {
        let mut plan = query_fixture();
        let owner = if by_reference {
            let pattern = TypeId(plan.types.len() as u32);
            let owner = TypeId(pattern.0 + 1);
            plan.types.extend([
                TypeDef::Reference {
                    kind: RefKind::PatternRef { interface },
                },
                TypeDef::Row {
                    fields: PlanTable::from([(FIELD, field(pattern))]),
                },
            ]);
            let relation = plan.relations.get_mut(&RELATION).unwrap();
            relation.row_type = owner;
            let field = relation.fields.get_mut(&FIELD).unwrap();
            field.ty = match &plan.types[owner.0 as usize] {
                TypeDef::Row { fields } => fields[&FIELD].clone(),
                _ => unreachable!(),
            };
            field.default = None;
            owner
        } else {
            ROW
        };
        plan.interface.requires.insert(interface, contract.clone());
        let other_relation = RelationId(1);
        plan.relations
            .insert(other_relation, plan.relations[&RELATION].clone());
        plan.views.clear();
        plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
        plan.templates.clear();
        plan.interface.outputs.clear();

        let owner_ref = TypeId(plan.types.len() as u32);
        let instance = TypeId(owner_ref.0 + 1);
        let predicate_sig = TypeId(owner_ref.0 + 2);
        let true_value = ConstantId(plan.constants.len() as u32);
        plan.constants.push(Constant::Value {
            ty: BOOL,
            value: Literal::Bool { value: true },
        });
        plan.types.extend([
            TypeDef::Reference {
                kind: RefKind::RowRef { row_type: owner },
            },
            TypeDef::Reference {
                kind: RefKind::PerRowRef {
                    interface,
                    owner: owner_ref,
                },
            },
            TypeDef::Signature {
                parameters: vec![owner],
                result: BOOL,
            },
        ]);
        let mut predicate = function(predicate_sig, vec![owner], FunctionKind::Pure);
        predicate.body.instructions.push(instruction(
            Some(BOOL),
            Operation::Constant {
                constant: true_value,
            },
        ));
        predicate.body.exit = Exit::Return {
            value: Some(ValueId(1)),
        };
        plan.functions[3] = predicate;
        let edge = |node| QueryEdge {
            node: NodeId(node),
            row_type: owner,
        };
        let scan = |relation| QueryNode {
            row_type: owner,
            operator: Operator::Scan { relation },
        };
        let filter = |from| QueryNode {
            row_type: owner,
            operator: Operator::Filter {
                from: edge(from),
                predicate: FunctionId(3),
            },
        };
        let producer = plan.queries.get_mut(&QUERY).unwrap();
        producer.nodes = vec![scan(RELATION), filter(0)];
        producer.output = edge(1);
        producer.evaluation = Evaluation::Recompute;
        let target = if by_reference {
            SubPlanTarget::Reference { interface }
        } else {
            SubPlanTarget::Plan {
                hash: remote.verified().hash(),
            }
        };
        let sub_plan = SubPlanUseId(0);
        plan.sub_plans.insert(
            sub_plan,
            SubPlanUse {
                site: SITE,
                target,
                mode: SubPlanMode::PerRow { query: QUERY },
                bindings: if by_reference {
                    PlanTable::new()
                } else {
                    PlanTable::from([
                        (InputId(0), Binding::Input { input: InputId(0) }),
                        (InputId(1), Binding::Input { input: InputId(1) }),
                    ])
                },
            },
        );
        let mut consumer = producer.clone();
        consumer.nodes = vec![
            scan(other_relation),
            scan(RELATION),
            filter(1),
            QueryNode {
                row_type: instance,
                operator: if by_reference {
                    Operator::PerRowRef {
                        from: edge(2),
                        pattern: FIELD,
                        sub_plan,
                    }
                } else {
                    Operator::PerRow {
                        from: edge(2),
                        sub_plan,
                    }
                },
            },
        ];
        consumer.inputs.insert(ViewInput::Relation {
            relation: other_relation,
        });
        consumer.output = QueryEdge {
            node: NodeId(3),
            row_type: instance,
        };
        consumer.identity = ElementIdentity::Untraced;
        plan.queries.insert(QueryId(1), consumer);
        install(&plan, &[&remote]).unwrap();

        required_mutation("PLAN-26 unrelated per-row identity", || {
            let producer = plan.queries.get_mut(&QUERY).unwrap();
            producer.nodes[0] = scan(other_relation);
            producer.inputs = PlanKeys::from([ViewInput::Relation {
                relation: other_relation,
            }]);
            assert_rejection(install(&plan, &[&remote]).unwrap_err(), QueryIdentity);
        });
    }
}

#[test]
fn rejects_oversized_structured_depth() {
    let plan = fixture();
    mutation(&plan, BlockDepth, |plan| {
        let mut operation = Operation::Block {
            arm: Box::new(Arm {
                arguments: vec![],
                body: Block {
                    parameters: vec![],
                    result: None,
                    instructions: vec![],
                    exit: Exit::Yield { value: None },
                },
            }),
        };
        for _ in 0..12 {
            operation = Operation::Block {
                arm: Box::new(Arm {
                    arguments: vec![],
                    body: Block {
                        parameters: vec![],
                        result: None,
                        instructions: vec![instruction(None, operation)],
                        exit: Exit::Yield { value: None },
                    },
                }),
            };
        }
        plan.functions[2]
            .body
            .instructions
            .push(instruction(None, operation));
    });
}

#[test]
fn rows_share_only_whole_fields_of_one_function_over_their_fixed_arguments() {
    let mut plan = query_fixture();
    let ty = |plan: &mut ExecutablePlan, ty| {
        plan.types.push(ty);
        TypeId(plan.types.len() as u32 - 1)
    };
    let fields = PlanTable::from([(0, field(INT)), (1, field(BOOL))]);
    let record = ty(&mut plan, TypeDef::Record { fields });
    let signature = ty(
        &mut plan,
        TypeDef::Signature {
            parameters: vec![INT],
            result: record,
        },
    );
    let mut once = function(signature, vec![INT], FunctionKind::Pure);
    once.body.instructions = vec![
        instruction(
            Some(BOOL),
            Operation::IntCompare {
                op: Comparison::Equal,
                left: ValueId(0),
                right: ValueId(0),
            },
        ),
        instruction(
            Some(record),
            Operation::RecordNew {
                fields: vec![
                    RecordEntry {
                        field: 0,
                        value: ValueId(0),
                    },
                    RecordEntry {
                        field: 1,
                        value: ValueId(1),
                    },
                ],
            },
        ),
    ];
    once.body.exit = Exit::Return {
        value: Some(ValueId(2)),
    };
    let shared = FunctionId(plan.functions.len() as u32);
    plan.functions.push(once);
    let parameters = vec![INT, INT, BOOL, ROW];
    let signature = ty(
        &mut plan,
        TypeDef::Signature {
            parameters: parameters.clone(),
            result: BOOL,
        },
    );
    let mut row = function(signature, parameters, FunctionKind::Pure);
    row.body.exit = Exit::Return {
        value: Some(ValueId(2)),
    };
    let row_function = FunctionId(plan.functions.len() as u32);
    plan.functions.push(row);
    let query = plan.queries.get_mut(&QUERY).unwrap();
    query.evaluation = Evaluation::Recompute;
    query.nodes[1].operator = Operator::Project {
        from: QueryEdge {
            node: NodeId(0),
            row_type: ROW,
        },
        sources: vec![],
        arguments: vec![
            QueryArgument::Constant { id: ConstantId(0) },
            QueryArgument::Shared {
                function: shared,
                field: 0,
            },
            QueryArgument::Shared {
                function: shared,
                field: 1,
            },
        ],
        function: row_function,
        filter: true,
        first: false,
    };
    fn arguments(plan: &mut ExecutablePlan) -> &mut Vec<QueryArgument> {
        let query = plan.queries.get_mut(&QUERY).unwrap();
        let Operator::Project { arguments, .. } = &mut query.nodes[1].operator else {
            unreachable!()
        };
        arguments
    }
    // Every shared value comes from the same function.
    mutation(&plan, FunctionSignature, |plan| {
        arguments(plan)[2] = QueryArgument::Shared {
            function: row_function,
            field: 1,
        };
    });
    mutation(&plan, FunctionSignature, |plan| {
        arguments(plan)[2] = QueryArgument::Shared {
            function: shared,
            field: 0,
        };
    });
    mutation(&plan, FunctionSignature, |plan| {
        arguments(plan)[2] = QueryArgument::Shared {
            function: shared,
            field: 9,
        };
    });
    // Nothing that varies by position may follow a shared value.
    mutation(&plan, FunctionSignature, |plan| {
        arguments(plan)[1] = QueryArgument::Shared {
            function: shared,
            field: 0,
        };
        arguments(plan)[2] = QueryArgument::Constant { id: ConstantId(0) };
    });
    // The function takes exactly the arguments before the first shared value.
    mutation(&plan, FunctionSignature, |plan| {
        arguments(plan)[0] = QueryArgument::Shared {
            function: shared,
            field: 0,
        };
    });
    // The evaluator takes the values from the function's last instruction.
    mutation(&plan, FunctionSignature, |plan| {
        let body = &mut plan.functions[shared.0 as usize].body;
        let Exit::Return {
            value: Some(record),
        } = body.exit
        else {
            unreachable!()
        };
        let result = body.instructions.last().unwrap().result;
        body.instructions.push(Instruction {
            result,
            operation: Operation::Copy { value: record },
        });
        body.exit = Exit::Return {
            value: Some(ValueId(record.0 + 1)),
        };
    });
    // A function without inputs or results has no last value at all.
    mutation(&plan, FunctionSignature, |plan| {
        arguments(plan).remove(0);
        for id in [shared, row_function] {
            let function = &mut plan.functions[id.0 as usize];
            function.body.parameters.remove(0);
            function.body.instructions.clear();
            function.body.exit = Exit::InvalidValue;
            let signature = function.signature.0 as usize;
            let TypeDef::Signature { parameters, .. } = &mut plan.types[signature] else {
                unreachable!()
            };
            parameters.remove(0);
        }
    });
    // An operator without rows has nothing to share between them.
    mutation(&plan, QueryOperatorType, |plan| {
        let arguments = arguments(plan).clone();
        let query = plan.queries.get_mut(&QUERY).unwrap();
        query.nodes[1].operator = Operator::Window {
            from: QueryEdge {
                node: NodeId(0),
                row_type: ROW,
            },
            spec: Window {
                order: vec![OrderKey {
                    column: OrderColumn::RowIdentity,
                    direction: Direction::Ascending,
                }],
                anchor: WindowAnchor::Slice,
                count: arguments[1].clone(),
                offset: None,
                direction: Direction::Ascending,
            },
        };
    });
}

thread_local! {
    static COVERED_RULES: RefCell<BTreeSet<&'static str>> = const { RefCell::new(BTreeSet::new()) };
    static COVERED_SPEC_CHECKS: RefCell<BTreeSet<&'static str>> = const { RefCell::new(BTreeSet::new()) };
}

const REQUIRED_SPEC_MUTATIONS: &[&str] = &[
    "CORE-31 library argument",
    "CORE-31 library arity",
    "CORE-31 library id",
    "CORE-31 library result",
    "CORE-42 exact helper binding",
    "CORE-42 local reference read at call",
    "CORE-42 local reference write at call",
    "CORE-42 unresolved call reference",
    "CORE-50 library regexp operand",
    "CORE-50 regexp dialect",
    "LABEL-45 projected writable input",
    "LANG-96 nested durable collection",
    "PLAN-13 unsupported profile",
    "PLAN-25 collection field holder",
    "PLAN-25 collection field target",
    "PLAN-26 unrelated per-row identity",
    "PLAN-44 recursive contract",
    "T-DATA-3 bytes",
    "T-DATA-3 integer",
    "T-DATA-3 string",
    "T-LABEL-8 underivable pair",
];

fn required_mutation(check: &'static str, run: impl FnOnce()) {
    run();
    COVERED_SPEC_CHECKS.with_borrow_mut(|seen| seen.insert(check));
}

fn assert_rejection(actual: PlanRejection, expected: PlanRejection) {
    assert_eq!(actual, expected);
    COVERED_RULES.with_borrow_mut(|rules| {
        rules.insert(expected.rule());
    });
}

#[test]
fn every_rejection_rule_has_a_mutation() {
    for run in [
        installation_recomputes_the_canonical_hash,
        encoding_bounds_and_noncanonical_numbers,
        regexp_literals_use_the_same_subset_and_limits_as_oplib,
        durable_schemas_reject_nested_local_collections,
        refuses_forged_reference_literals,
        schema_and_reference_mutations,
        query_export_and_template_mutations,
        charges::a_reviewed_press_discloses_each_column_that_it_sends,
        bound_mark_must_match_direct_and_reference_bindings,
        all_handler_observations_are_required_directly_and_two_calls_down,
        recursive_calls_use_declared_contracts_and_check_argument_mapping,
        pure_functions_expose_transitive_reads_to_queries,
        label_references_are_checked_and_classified_dynamic,
        local_and_structured_instruction_mutations,
        rejects_invalid_declaration_types_and_links,
        rejects_unknown_search_index_and_non_total_window_order,
        applies_recompute_only_when_declared,
        verifies_event_lookups_session_reads_and_prediction,
        rejects_operand_changes_and_unproven_optional_projections,
        admits_typed_library_operations_for_the_bootstrap_profile,
        installation_refuses_an_underivable_lattice_pair,
        local_reference_call_obligations_require_target_relation_coverage,
        projected_writable_requires_the_input_write_contract,
        call_obligations_follow_exact_binding_identity,
        collection_field_read_requires_both_relations,
        per_row_identity_belongs_to_the_consumed_edge,
        rejects_oversized_structured_depth,
        named_imports_resolve_against_verified_hashes_and_compare_type_shapes,
    ] {
        run();
    }
    COVERED_RULES.with_borrow(|seen| {
        let missing: Vec<_> = PlanRejection::RULES
            .iter()
            .filter(|rule| !seen.contains(*rule))
            .collect();
        assert!(
            missing.is_empty(),
            "Missing verifier mutations: {missing:?}"
        );
    });
    COVERED_SPEC_CHECKS.with_borrow(|seen| {
        let expected = REQUIRED_SPEC_MUTATIONS
            .iter()
            .copied()
            .collect::<BTreeSet<_>>();
        assert_eq!(*seen, expected, "Required specification mutations");
    });
}

#[test]
fn named_imports_resolve_against_verified_hashes_and_compare_type_shapes() {
    let mut remote = fixture();
    let input = InputId(3);
    remote.inputs.insert(
        input,
        InputDef {
            wish: None,
            scope: None,
            ty: NUMBER,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
        },
    );
    let hash = executable_hash(&remote).unwrap();
    let remote = InstalledPlan::from_executable(remote, hash).unwrap();
    let mut plan = fixture();
    let site = SubPlanUseId(0);
    let number = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Number);
    plan.constants.push(Constant::Value {
        ty: number,
        value: Literal::Number {
            value: Number::new(1.0),
        },
    });
    plan.sub_plans.insert(
        site,
        SubPlanUse {
            site: SITE,
            target: SubPlanTarget::Plan { hash },
            mode: SubPlanMode::Once,
            bindings: PlanTable::from([(
                input,
                Binding::Constant {
                    constant: ConstantId(3),
                },
            )]),
        },
    );
    let verified = verify_plan_with_imports(&plan, &[&remote]).unwrap();
    let bytes = encode_executable(&plan).unwrap();
    InstalledPlan::install_with_imports(&bytes, verified.hash(), &[&remote]).unwrap();
    assert_rejection(verify_plan(&plan).unwrap_err(), UnknownPlan(hash));
    #[cfg(not(target_arch = "wasm32"))]
    {
        let import = InstalledPlan::from_executable(remote.plan.clone(), hash).unwrap();
        with_plan_imports(&mut [(hash, import)].into(), || {
            assert_eq!(verify_plan(&plan).unwrap().hash(), verified.hash());
            with_plan_imports(&mut Default::default(), || {
                assert_rejection(verify_plan(&plan).unwrap_err(), UnknownPlan(hash));
            });
            assert_eq!(verify_plan(&plan).unwrap().hash(), verified.hash());
        });
        assert_rejection(verify_plan(&plan).unwrap_err(), UnknownPlan(hash));
    }
    plan.sub_plans.get_mut(&site).unwrap().bindings.insert(
        input,
        Binding::Constant {
            constant: ConstantId(0),
        },
    );
    assert_rejection(
        verify_plan_with_imports(&plan, &[&remote]).unwrap_err(),
        InvalidBinding,
    );
}

// Only the host reads stored plans.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_stored_plan_may_name_the_fields_of_a_linked_type_otherwise() {
    let input = InputId(3);
    let record = |plan: &mut ExecutablePlan, name: &str| {
        let ty = TypeId(plan.types.len() as u32);
        let fields = PlanTable::from([(0, field(NUMBER))]);
        plan.types.push(TypeDef::Record { fields });
        let names = vec![name.into()];
        plan.interface.record_names.insert(ty, names);
        ty
    };
    let reads = |ty| InputDef {
        wish: None,
        scope: None,
        ty,
        kind: InputKind::Value,
        default: None,
        requires_integrity: None,
    };
    let mut remote = fixture();
    let ty = record(&mut remote, "count");
    remote.inputs.insert(input, reads(ty));
    let hash = executable_hash(&remote).unwrap();
    let remote = InstalledPlan::from_executable(remote, hash).unwrap();
    for (name, runs) in [("count", true), ("total", false)] {
        let mut plan = fixture();
        let ty = record(&mut plan, name);
        plan.inputs.insert(input, reads(ty));
        plan.sub_plans.insert(
            SubPlanUseId(0),
            SubPlanUse {
                site: SITE,
                target: SubPlanTarget::Plan { hash },
                mode: SubPlanMode::Once,
                bindings: PlanTable::from([(input, Binding::Input { input })]),
            },
        );
        assert_eq!(verify_plan_with_imports(&plan, &[&remote]).is_ok(), runs);
        let expected = executable_hash(&plan).unwrap();
        PlanSchema::stored_with_imports(&plan, expected, &[&remote]).unwrap();
    }
}

// Only the host reads stored plans.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_page_that_the_verifier_refuses_does_not_keep_a_stored_plan_from_an_upgrade() {
    let stored = |plan: &ExecutablePlan| {
        let expected = executable_hash(plan).unwrap();
        PlanSchema::stored(plan, expected).map(|schema| schema.hash())
    };
    let mut hole = query_fixture();
    hole.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Hole { hole: HoleId(9) };
    let mut prediction = query_fixture();
    event_mut(&mut prediction).prediction = Prediction::Predict {
        holes: [HoleId(9)].into(),
    };
    for plan in [hole, prediction] {
        verify_plan(&plan).unwrap_err();
        stored(&plan).unwrap();
    }

    // The comparison reads queries and exports.
    let mut query = query_fixture();
    query.views.get_mut(&VIEW).unwrap().query = QueryId(9);
    let mut export = query_fixture();
    export.interface.sequences.insert(ViewId(9));
    for (plan, reason) in [(query, UnknownQuery(QueryId(9))), (export, InvalidBinding)] {
        assert_rejection(verify_plan(&plan).unwrap_err(), reason);
        assert_rejection(stored(&plan).unwrap_err(), reason);
    }
}

/// A plan whose handler creates an instance of the second plan and writes one
/// row into its collection.
fn creation_with_a_first_row() -> (ExecutablePlan, ExecutablePlan) {
    let interface = InterfaceId(0);
    let contract = MinimumInterface {
        inputs: Default::default(),
        outputs: Default::default(),
        verbs: Default::default(),
        queries: Default::default(),
        allow_skip: false,
    };
    let mut remote = fixture();
    let rows = TypeId(remote.types.len() as u32);
    remote.types.push(TypeDef::Reference {
        kind: RefKind::Collection { row_type: ROW },
    });
    remote.inputs.insert(
        InputId(3),
        InputDef {
            wish: None,
            scope: None,
            ty: rows,
            kind: InputKind::Reference {
                reads: Default::default(),
                writes: Default::default(),
            },
            default: None,
            requires_integrity: None,
        },
    );
    first_column(&mut remote).storage = StorageClass::Column;
    remote
        .interface
        .provides
        .insert(interface, contract.clone());

    let mut plan = fixture();
    plan.interface.requires.insert(interface, contract);
    let row = TypeId(plan.types.len() as u32);
    let (list, argument, instance) = (TypeId(row.0 + 1), TypeId(row.0 + 2), TypeId(row.0 + 3));
    plan.types.extend([
        TypeDef::Record {
            fields: PlanTable::from([(FIELD.0, field(INT))]),
        },
        TypeDef::Array { element: row },
        TypeDef::Record {
            fields: PlanTable::from([(RELATION.0, field(list))]),
        },
        TypeDef::Reference {
            kind: RefKind::Instance { interface },
        },
    ]);
    let site = SubPlanUseId(0);
    plan.sub_plans.insert(
        site,
        SubPlanUse {
            site: SITE,
            target: SubPlanTarget::Plan {
                hash: executable_hash(&remote).unwrap(),
            },
            mode: SubPlanMode::Once,
            bindings: PlanTable::new(),
        },
    );
    let handler = &mut plan.functions[1];
    handler.effects.creates_instances.insert(site);
    handler.body.instructions = vec![
        instruction(
            Some(INT),
            Operation::Constant {
                constant: ConstantId(0),
            },
        ),
        instruction(Some(row), record(FIELD.0, ValueId(1))),
        instruction(
            Some(list),
            Operation::ArrayNew {
                elements: vec![ValueId(2)],
            },
        ),
        instruction(Some(argument), record(RELATION.0, ValueId(3))),
        instruction(
            Some(instance),
            Operation::InstanceCreate {
                sub_plan: site,
                bindings: PlanTable::from([(InputId(3), ValueId(4))]),
            },
        ),
    ];
    let receive = plan.handlers.get_mut(&RECEIVE).unwrap();
    receive.effects.creates_instances.insert(site);
    (plan, remote)
}

fn record(field: u32, value: ValueId) -> Operation {
    Operation::RecordNew {
        fields: vec![RecordEntry { field, value }],
    }
}

fn first_column(plan: &mut ExecutablePlan) -> &mut FieldDef {
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.fields.get_mut(&FIELD).unwrap()
}

// DATA-32. The argument names a collection of the installed plan and gives
// every column its stored type. A collection that restricts its rows takes
// none from a creator.
#[test]
fn first_rows_match_an_open_collection_of_the_new_instance() {
    type Change = fn(&mut ExecutablePlan);
    let check = |change: Change, change_remote: Change| {
        let (mut plan, mut remote) = creation_with_a_first_row();
        change(&mut plan);
        change_remote(&mut remote);
        let hash = executable_hash(&remote).unwrap();
        let remote = InstalledPlan::from_executable(remote, hash).unwrap();
        plan.sub_plans.get_mut(&SubPlanUseId(0)).unwrap().target = SubPlanTarget::Plan { hash };
        verify_plan_with_imports(&plan, &[&remote]).map(|_| ())
    };
    let same: Change = |_| {};
    check(same, same).unwrap();
    assert_eq!(
        check(
            |plan| {
                plan.sub_plans.get_mut(&SubPlanUseId(0)).unwrap().mode = SubPlanMode::NewSpace;
            },
            same
        ),
        Err(InvalidBinding)
    );

    fn fields(plan: &mut ExecutablePlan, back: usize) -> &mut PlanTable<u32, FieldType> {
        let index = plan.types.len() - back;
        let TypeDef::Record { fields } = &mut plan.types[index] else {
            panic!("expected a record")
        };
        fields
    }
    /// Renames the only key of a record and the instruction that writes it.
    fn rename(plan: &mut ExecutablePlan, back: usize, at: usize, to: u32) {
        let fields = fields(plan, back);
        let (_, field) = std::mem::take(fields).into_iter().next().unwrap();
        fields.insert(to, field);
        let instructions = &mut plan.functions[1].body.instructions;
        let Operation::RecordNew { fields } = &mut instructions[at].operation else {
            panic!("expected a record")
        };
        fields[0].field = to;
    }
    let changes: [(&str, Change, Change, PlanRejection); 13] = [
        (
            "an unknown collection",
            |plan| rename(plan, 2, 3, 7),
            same,
            UnknownRelation(RelationId(7)),
        ),
        (
            "two collections",
            |plan| {
                let list = fields(plan, 2)[&RELATION.0].clone();
                let optional = FieldType {
                    optional: true,
                    ..list
                };
                fields(plan, 2).insert(7, optional);
            },
            same,
            InvalidBinding,
        ),
        (
            "an optional list",
            |plan| fields(plan, 2).get_mut(&RELATION.0).unwrap().optional = true,
            same,
            InvalidBinding,
        ),
        (
            "a value in place of the list",
            |plan| {
                fields(plan, 2).get_mut(&RELATION.0).unwrap().ty = INT;
                plan.functions[1].body.instructions[3].operation = record(RELATION.0, ValueId(1));
            },
            same,
            InvalidBinding,
        ),
        (
            "a list of values",
            |plan| {
                let list = plan.types.len() - 3;
                plan.types[list] = TypeDef::Array { element: INT };
                plan.functions[1].body.instructions[2].operation = Operation::ArrayNew {
                    elements: vec![ValueId(1)],
                };
            },
            same,
            InvalidBinding,
        ),
        (
            "an unknown column",
            |plan| rename(plan, 4, 1, 7),
            same,
            InvalidBinding,
        ),
        (
            "an optional column",
            |plan| fields(plan, 4).get_mut(&FIELD.0).unwrap().optional = true,
            same,
            InvalidBinding,
        ),
        (
            "rows of a person",
            same,
            |remote| {
                remote.relations.get_mut(&RELATION).unwrap().scope = Scope::PerUser;
            },
            InvalidBinding,
        ),
        (
            "a policy on the rows",
            same,
            |remote| {
                let relation = remote.relations.get_mut(&RELATION).unwrap();
                relation.policies.declared_floor = Some(POLICY);
            },
            InvalidBinding,
        ),
        (
            "a policy on a column",
            same,
            |remote| first_column(remote).floor = Some(POLICY),
            InvalidBinding,
        ),
        (
            "a limit on the writers of a column",
            same,
            |remote| first_column(remote).write_ceiling = Some(POLICY),
            InvalidBinding,
        ),
        (
            "a packed column",
            same,
            |remote| first_column(remote).storage = StorageClass::Packed,
            InvalidBinding,
        ),
        (
            "a column that the row leaves out",
            same,
            |remote| {
                let column = first_column(remote).clone();
                let relation = remote.relations.get_mut(&RELATION).unwrap();
                relation.fields.insert(FieldId(1), column);
                let TypeDef::Row { fields } = &mut remote.types[ROW.0 as usize] else {
                    panic!("expected a row")
                };
                fields.insert(FieldId(1), field(INT));
            },
            InvalidBinding,
        ),
    ];
    for (name, change, change_remote, expected) in changes {
        assert_eq!(
            check(change, change_remote).unwrap_err(),
            expected,
            "{name}"
        );
    }

    // Two inputs cannot fill one collection.
    let (mut plan, mut remote) = creation_with_a_first_row();
    let input = remote.inputs[&InputId(3)].clone();
    remote.inputs.insert(InputId(4), input);
    let hash = executable_hash(&remote).unwrap();
    let remote = InstalledPlan::from_executable(remote, hash).unwrap();
    plan.sub_plans.get_mut(&SubPlanUseId(0)).unwrap().target = SubPlanTarget::Plan { hash };
    verify_plan_with_imports(&plan, &[&remote]).unwrap();
    let create = plan.functions[1].body.instructions.last_mut().unwrap();
    let Operation::InstanceCreate { bindings, .. } = &mut create.operation else {
        panic!("expected a creation")
    };
    bindings.insert(InputId(4), ValueId(4));
    assert_eq!(
        verify_plan_with_imports(&plan, &[&remote]).unwrap_err(),
        InvalidBinding
    );
}

#[test]
fn scalar_distinct_requires_a_key_of_its_output_type() {
    let mut plan = query_fixture();
    let add_signature = |plan: &mut ExecutablePlan, parameters, result| {
        let id = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Signature { parameters, result });
        id
    };
    let signature = add_signature(&mut plan, vec![ROW], INT);
    let mut project = function(signature, vec![ROW], FunctionKind::Pure);
    project.body.instructions = vec![instruction(
        Some(INT),
        Operation::Constant {
            constant: ConstantId(0),
        },
    )];
    project.body.exit = Exit::Return {
        value: Some(ValueId(1)),
    };
    let project_id = FunctionId(plan.functions.len() as u32);
    plan.functions.push(project);
    let signature = add_signature(&mut plan, vec![INT], INT);
    let mut key = function(signature, vec![INT], FunctionKind::Pure);
    key.body.exit = Exit::Return {
        value: Some(ValueId(0)),
    };
    let key_id = FunctionId(plan.functions.len() as u32);
    plan.functions.push(key);
    let edge = |node, row_type| QueryEdge {
        node: NodeId(node),
        row_type,
    };
    let query = QueryId(1);
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![],
            nodes: vec![
                plan.queries[&QUERY].nodes[0].clone(),
                QueryNode {
                    row_type: INT,
                    operator: Operator::Map {
                        from: edge(0, ROW),
                        function: project_id,
                        sub_key: None,
                    },
                },
                QueryNode {
                    row_type: INT,
                    operator: Operator::Distinct {
                        from: edge(1, INT),
                        key: key_id,
                        site: SITE,
                    },
                },
            ],
            output: edge(2, INT),
            viewer_dependent: false,
            inputs: PlanKeys::from([ViewInput::Relation { relation: RELATION }]),
            identity: ElementIdentity::Distinct {
                key: key_id,
                site: SITE,
            },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        },
    );
    assert!(verify_plan(&plan).is_ok());
    mutation(&plan, QueryOperatorType, |plan| {
        let signature = add_signature(plan, vec![INT], STRING);
        let constant = ConstantId(plan.constants.len() as u32);
        plan.constants.push(Constant::Value {
            ty: STRING,
            value: Literal::String {
                value: "key".into(),
            },
        });
        let key = &mut plan.functions[key_id.0 as usize];
        key.signature = signature;
        key.body
            .instructions
            .push(instruction(Some(STRING), Operation::Constant { constant }));
        key.body.exit = Exit::Return {
            value: Some(ValueId(1)),
        };
    });
}

#[test]
fn principal_claims_require_one_typed_subject_and_the_matching_attestation_slot() {
    for kind in [
        atom_kind::AUTHORED_BY,
        atom_kind::AUTHORED_FOR,
        atom_kind::REPRESENTS_PRINCIPAL,
    ] {
        let mut plan = fixture();
        let claim = PolicyAtom {
            kind,
            parameters: vec![AtomParameter::Context {
                value: ContextValue::Principal,
            }],
            guards: PlanTable::new(),
            evidence: PlanTable::new(),
        };
        plan.policies.get_mut(&POLICY).unwrap().integrity = IntegrityExpr::Atom {
            atom: claim.clone(),
        };
        for parameters in [
            vec![],
            vec![AtomParameter::Int { value: 0 }],
            vec![AtomParameter::Context {
                value: ContextValue::Time,
            }],
            vec![claim.parameters[0].clone(); 2],
        ] {
            mutation(&plan, InvalidPolicy, |plan| {
                plan.policies.get_mut(&POLICY).unwrap().integrity = IntegrityExpr::Atom {
                    atom: PolicyAtom {
                        parameters,
                        ..claim.clone()
                    },
                };
            });
        }
        mutation(&plan, InvalidPolicy, |plan| {
            let policy = plan.policies.get_mut(&POLICY).unwrap();
            if kind == atom_kind::REPRESENTS_PRINCIPAL {
                policy.authorship = Some(claim);
            } else {
                policy.represented_principal = Some(claim);
            }
        });
    }
}

#[test]
fn stored_statements_require_a_non_optional_principal_issuer() {
    let mut plan = fixture();
    let issuer = FieldId(1);
    let subject = FieldId(2);
    let principal = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Principal);
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.kind = RowKind::Statement { subject };
    relation.owner_column = Some(issuer);
    let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
        unreachable!()
    };
    for (id, ty) in [(issuer, principal), (subject, ROW_REF)] {
        fields.insert(id, field(ty));
        relation.fields.insert(
            id,
            FieldDef {
                ty: field(ty),
                default: None,
                ..relation.fields[&FIELD].clone()
            },
        );
    }
    mutation(&plan, InvalidRelationShape, |changed| {
        changed.relations.get_mut(&RELATION).unwrap().owner_column = None;
    });
    for (ty, optional) in [(INT, false), (principal, true)] {
        mutation(&plan, InvalidRelationShape, |changed| {
            let TypeDef::Row { fields } = &mut changed.types[ROW.0 as usize] else {
                unreachable!()
            };
            let shape = FieldType {
                optional,
                ..field(ty)
            };
            fields.insert(issuer, shape.clone());
            changed
                .relations
                .get_mut(&RELATION)
                .unwrap()
                .fields
                .get_mut(&issuer)
                .unwrap()
                .ty = shape;
        });
    }
}

#[test]
fn embedding_uses_the_repeatable_sink_declared_by_its_response() {
    let mut plan = fixture();
    let vector = TypeId(plan.types.len() as u32);
    let response = TypeId(vector.0 + 1);
    let sink = "embedder".to_string();
    plan.types.push(TypeDef::Vector {
        source: VectorSource::Embedding {
            sink: sink.clone(),
            repeatable: true,
        },
    });
    plan.types.push(TypeDef::Record {
        fields: PlanTable::from([
            (
                0,
                FieldType {
                    optional: true,
                    ..field(STRING)
                },
            ),
            (1, field(BOOL)),
            (
                2,
                FieldType {
                    optional: true,
                    ..field(vector)
                },
            ),
        ]),
    });
    let constant = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: STRING,
        value: Literal::String {
            value: Text::from("search"),
        },
    });
    plan.functions[2].body.instructions = vec![
        instruction(Some(STRING), Operation::Constant { constant }),
        instruction(
            Some(response),
            Operation::Embedding {
                sink,
                text: ValueId(0),
            },
        ),
    ];
    mutation(&plan, ResultType, |changed| {
        changed.functions[2].body.instructions[1].operation = Operation::Embedding {
            sink: "other".into(),
            text: ValueId(0),
        };
    });
    mutation(&plan, InvalidBinding, |changed| {
        changed.types[vector.0 as usize] = TypeDef::Vector {
            source: VectorSource::Embedding {
                sink: "embedder".into(),
                repeatable: false,
            },
        };
    });
    mutation(&plan, InvalidBinding, |changed| {
        changed.effects.get_mut(&EFFECT).unwrap().sink = Text::from("embedder");
    });
}

#[test]
fn only_control_bindings_can_establish_person_input() {
    let mut plan = query_fixture();
    let TemplateNode::Element { tag, events, .. } =
        &mut plan.templates.get_mut(&TEMPLATE).unwrap().root
    else {
        unreachable!()
    };
    *tag = "input".into();
    let mut event = events.remove(&Text::from("click")).unwrap();
    event.arguments.insert(
        FIELD,
        EventArgument::Payload {
            name: "value".into(),
        },
    );
    events.insert("input".into(), event.clone());
    let direct = |plan: &ExecutablePlan| {
        let budget = schema::Budget::default();
        let inputs = Schema::new(plan, vec![], &budget, false)
            .unwrap()
            .display_columns()
            .unwrap();
        inputs.get(&(RECEIVE, FIELD)) == Some(&true)
    };
    assert!(direct(&plan));
    // The text of a message box is under another name.
    for (field, person) in [("message", true), ("value", false)] {
        let mut sent = plan.clone();
        let mut event = event.clone();
        event
            .arguments
            .insert(FIELD, EventArgument::Payload { name: field.into() });
        sent.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Component {
            component: "cf-message-input".into(),
            properties: Default::default(),
            events: [("cf-send".into(), event)].into(),
            children: vec![],
        };
        assert_eq!(direct(&sent), person, "{field}");
    }
    let site = SubPlanUseId(0);
    let verb = Binding::Verb {
        handler: RECEIVE,
        state: Default::default(),
    };
    let mut escaped = plan.clone();
    escaped.interface.verb_captures.insert(
        site,
        [(
            InputId(0),
            VerbCapture {
                handler: RECEIVE,
                input: InputId(1),
            },
        )]
        .into(),
    );
    assert!(!direct(&escaped));
    plan.sub_plans.insert(
        site,
        SubPlanUse {
            site: SITE,
            target: SubPlanTarget::Reference {
                interface: InterfaceId(0),
            },
            mode: SubPlanMode::Once,
            bindings: Default::default(),
        },
    );
    let mut escaped = plan.clone();
    escaped
        .sub_plans
        .get_mut(&site)
        .unwrap()
        .bindings
        .insert(InputId(0), verb.clone());
    assert!(!direct(&escaped));
    let mut escaped = plan.clone();
    let TemplateNode::Element { children, .. } =
        &mut escaped.templates.get_mut(&TEMPLATE).unwrap().root
    else {
        unreachable!()
    };
    children.push(TemplateNode::Application {
        sub_plan: site,
        bindings: [(
            InputId(0),
            Binding::Query {
                query: QUERY,
                captured: [(REF_PARAM, verb)].into(),
            },
        )]
        .into(),
    });
    assert!(!direct(&escaped));
    for reference in [
        Binding::Column { field: FIELD },
        Binding::Input { input: InputId(0) },
        Binding::Query {
            query: QUERY,
            captured: Default::default(),
        },
    ] {
        let mut indirect = plan.clone();
        let TemplateNode::Element { events, .. } =
            &mut indirect.templates.get_mut(&TEMPLATE).unwrap().root
        else {
            unreachable!()
        };
        event.target = EventBindingTarget::VerbRef { reference };
        events.insert("click".into(), event.clone());
        assert!(!direct(&indirect));
    }
}

#[test]
fn computations_and_captured_verb_state_cannot_read_display_columns() {
    let site = SubPlanUseId(0);
    for sink in [SinkClass::OutsideLink, SinkClass::Title] {
        let mut plan = query_fixture();
        plan.templates.get_mut(&TEMPLATE).unwrap().holes.insert(
            HoleId(0),
            Hole {
                field: FIELD,
                ty: STRING,
                sink: sink.clone(),
            },
        );
        let function = FunctionId(3);
        let check = |plan: &ExecutablePlan| {
            let budget = schema::Budget::default();
            Schema::new(plan, vec![], &budget, false)
                .unwrap()
                .display_columns()
        };
        event_mut(&mut plan)
            .arguments
            .insert(FIELD, EventArgument::Compute { function });
        assert_eq!(check(&plan), Err(InvalidTemplate));
        plan.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Application {
            sub_plan: site,
            bindings: Default::default(),
        };
        plan.interface.verb_captures.insert(
            site,
            [(
                InputId(0),
                VerbCapture {
                    handler: HANDLE,
                    input: InputId(0),
                },
            )]
            .into(),
        );
        plan.sub_plans.insert(
            site,
            SubPlanUse {
                site: SITE,
                target: SubPlanTarget::Reference {
                    interface: InterfaceId(0),
                },
                mode: SubPlanMode::Once,
                bindings: Default::default(),
            },
        );
        check(&plan).unwrap();
        for binding in [
            Binding::Compute { function },
            Binding::Column { field: FIELD },
        ] {
            let captured = Binding::Verb {
                handler: HANDLE,
                state: [(REF_PARAM, binding.clone())].into(),
            };
            let defaults = &mut plan.sub_plans.get_mut(&site).unwrap().bindings;
            defaults.insert(InputId(1), captured);
            assert_eq!(check(&plan), Err(InvalidTemplate));
            plan.sub_plans.get_mut(&site).unwrap().bindings.clear();
            let TemplateNode::Application { bindings, .. } =
                &mut plan.templates.get_mut(&TEMPLATE).unwrap().root
            else {
                unreachable!()
            };
            bindings.insert(InputId(0), binding);
            assert_eq!(check(&plan), Err(InvalidTemplate));
            let TemplateNode::Application { bindings, .. } =
                &mut plan.templates.get_mut(&TEMPLATE).unwrap().root
            else {
                unreachable!()
            };
            bindings.clear();
        }
        // A compute function cannot escape the whole view row (whose fields
        // include the reserved display column) through its return type.
        let sig = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Signature {
            parameters: vec![ROW],
            result: ROW,
        });
        let identity = FunctionId(plan.functions.len() as u32);
        let id_fn = self::function(sig, vec![ROW], FunctionKind::Pure);
        plan.functions.push(id_fn.clone());
        let mut via_event = query_fixture();
        via_event
            .templates
            .get_mut(&TEMPLATE)
            .unwrap()
            .holes
            .insert(
                HoleId(0),
                Hole {
                    field: FIELD,
                    ty: STRING,
                    sink,
                },
            );
        via_event.types.push(TypeDef::Signature {
            parameters: vec![ROW],
            result: ROW,
        });
        via_event.functions.push(id_fn);
        event_mut(&mut via_event)
            .arguments
            .insert(FIELD, EventArgument::Compute { function: identity });
        assert_eq!(check(&via_event), Err(InvalidTemplate));
        let TemplateNode::Application { bindings, .. } =
            &mut plan.templates.get_mut(&TEMPLATE).unwrap().root
        else {
            unreachable!()
        };
        bindings.insert(InputId(0), Binding::Compute { function: identity });
        assert_eq!(check(&plan), Err(InvalidTemplate));
    }
}

#[test]
fn display_destinations_own_their_columns_across_templates() {
    for (sink, ty) in [
        (SinkClass::InsideLink, ROW_REF),
        (SinkClass::OutsideLink, STRING),
        (SinkClass::Title, STRING),
    ] {
        let mut plan = query_fixture();
        let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
            unreachable!()
        };
        for id in [FieldId(1), FieldId(2)] {
            fields.insert(
                id,
                FieldType {
                    optional: true,
                    ..field(ty)
                },
            );
            let relation = plan.relations.get_mut(&RELATION).unwrap();
            let mut column = relation.fields[&FIELD].clone();
            column.ty = fields[&id].clone();
            column.default = None;
            relation.fields.insert(id, column);
        }
        let hole = Hole {
            field: FieldId(1),
            ty,
            sink: sink.clone(),
        };
        plan.templates
            .get_mut(&TEMPLATE)
            .unwrap()
            .holes
            .insert(HoleId(0), hole.clone());
        mutation(&plan, InvalidTemplate, |plan| {
            plan.templates.get_mut(&TEMPLATE).unwrap().holes.insert(
                HoleId(1),
                Hole {
                    sink: SinkClass::Text,
                    ..hole.clone()
                },
            );
        });
        mutation(&plan, InvalidTemplate, |plan| {
            let mut other = plan.templates[&TEMPLATE].clone();
            other.holes.get_mut(&HoleId(0)).unwrap().sink = SinkClass::Text;
            plan.templates.insert(TemplateId(1), other);
        });
        mutation(&plan, InvalidTemplate, |plan| {
            let TemplateNode::Element { events, .. } =
                &mut plan.templates.get_mut(&TEMPLATE).unwrap().root
            else {
                unreachable!()
            };
            events
                .values_mut()
                .next()
                .unwrap()
                .arguments
                .insert(FieldId(1), EventArgument::Column { field: FieldId(1) });
        });
        if sink == SinkClass::Title {
            mutation(&plan, InvalidTemplate, |plan| {
                plan.templates.get_mut(&TEMPLATE).unwrap().holes.insert(
                    HoleId(1),
                    Hole {
                        field: FieldId(2),
                        ..hole.clone()
                    },
                );
            });
            mutation(&plan, InvalidTemplate, |plan| {
                let TemplateNode::Element { children, .. } =
                    &mut plan.templates.get_mut(&TEMPLATE).unwrap().root
                else {
                    unreachable!()
                };
                children.push(TemplateNode::Hole { hole: HoleId(0) });
            });
        }
    }
}

/// A preview needs no review. When a control uses it, the entire act
/// belongs to that control and no other control can borrow its fields.
#[test]
fn membership_act_disclosures_belong_to_their_control() {
    let mut plan = query_fixture();
    let principal = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Principal);
    let check = |plan: &ExecutablePlan| {
        let budget = schema::Budget::default();
        let schema = Schema::new(plan, vec![], &budget, false).unwrap();
        let template = &plan.templates[&TEMPLATE];
        schema.access_disclosures(template, &template.reviewed_sites())
    };
    let mut properties = PlanTable::new();
    let mut disclosed = PlanKeys::new();
    for (index, (name, ty, kind)) in [
        ("accessAct", STRING, ""),
        ("accessSpace", STRING, ""),
        ("accessSubject", principal, "principal"),
        ("accessRole", STRING, "string"),
        ("accessMembers", NUMBER, "number"),
        ("accessLimit", NUMBER, "number"),
        ("accessUntil", NUMBER, "number"),
    ]
    .into_iter()
    .enumerate()
    {
        let hole = HoleId(index as u32);
        disclosed.insert(hole);
        let (ty, property) = if kind.is_empty() {
            (ty, Attribute::Hole { hole })
        } else {
            let union = TypeId(plan.types.len() as u32);
            plan.types.push(TypeDef::Union {
                cases: [(0, ty), (1, BOOL)].into(),
            });
            let shape = ValueShape {
                name: "".into(),
                kind: "union".into(),
                fields: [kind, "boolean"]
                    .into_iter()
                    .map(|kind| ValueShape {
                        name: "".into(),
                        kind: kind.into(),
                        fields: vec![],
                    })
                    .collect(),
            };
            (
                union,
                Attribute::Named {
                    hole,
                    shape: shape.into(),
                },
            )
        };
        properties.insert(Text::from(name), property);
        plan.templates.get_mut(&TEMPLATE).unwrap().holes.insert(
            hole,
            Hole {
                field: FieldId(hole.0),
                ty,
                sink: SinkClass::ComponentProperty {
                    property: name.into(),
                },
            },
        );
    }
    let display = TemplateNode::Component {
        component: "cf-access".into(),
        properties,
        children: vec![],
        events: PlanTable::new(),
    };
    let button = |plan: &mut ExecutablePlan, children: Vec<TemplateNode>| {
        let TemplateNode::Element {
            children: inside, ..
        } = &mut plan.templates.get_mut(&TEMPLATE).unwrap().root
        else {
            unreachable!()
        };
        *inside = children;
    };
    // Check the renderer's restoration of case names as well as ownership.
    let mut preview = plan.clone();
    let row = TypeId(preview.types.len() as u32);
    let fields = preview.templates[&TEMPLATE]
        .holes
        .values()
        .map(|hole| (hole.field, field(hole.ty)))
        .collect();
    preview.types.push(TypeDef::Row { fields });
    preview.views.get_mut(&VIEW).unwrap().row_type = row;
    preview.handlers.get_mut(&RECEIVE).unwrap().bound = false;
    preview.templates.get_mut(&TEMPLATE).unwrap().root = display.clone();
    let valid = |plan: &ExecutablePlan| {
        let budget = schema::Budget::default();
        Schema::new(plan, vec![], &budget, false)
            .unwrap()
            .templates(PlanKeys::new())
            .map(|_| ())
    };
    assert_eq!(valid(&preview), Ok(()));
    let TemplateNode::Component { properties, .. } =
        &mut preview.templates.get_mut(&TEMPLATE).unwrap().root
    else {
        unreachable!()
    };
    let Attribute::Named { shape, .. } = properties.get_mut(&Text::from("accessSubject")).unwrap()
    else {
        unreachable!()
    };
    shape.fields[0].kind = "string".into();
    assert_eq!(valid(&preview), Err(InvalidTemplate));
    let mut constant = display.clone();
    let TemplateNode::Component { properties, .. } = &mut constant else {
        unreachable!()
    };
    properties.insert(
        "accessRole".into(),
        Attribute::Constant {
            value: ConstantId(0),
        },
    );
    button(&mut plan, vec![constant]);
    assert_eq!(check(&plan), Err(InvalidTemplate));
    button(&mut plan, vec![display.clone()]);
    assert_eq!(check(&plan), Ok(()));
    event_mut(&mut plan).target = EventBindingTarget::Reviewed {
        handler: RECEIVE,
        node: 0,
        discloses: disclosed,
    };
    assert_eq!(check(&plan), Ok(()));
    let mut wrong = plan.clone();
    button(&mut wrong, vec![display.clone(), display.clone()]);
    assert_eq!(check(&wrong), Err(InvalidTemplate));
    let mut wrong = plan.clone();
    wrong
        .templates
        .get_mut(&TEMPLATE)
        .unwrap()
        .holes
        .get_mut(&HoleId(2))
        .unwrap()
        .ty = STRING;
    assert_eq!(check(&wrong), Err(InvalidTemplate));
    let mut outside = plan.clone();
    button(&mut outside, vec![]);
    let template = outside.templates.get_mut(&TEMPLATE).unwrap();
    template.root = TemplateNode::Fragment {
        children: vec![template.root.clone(), display],
    };
    assert_eq!(check(&outside), Err(InvalidEventBinding));
    let EventBindingTarget::Reviewed { discloses, .. } = &mut event_mut(&mut plan).target else {
        unreachable!()
    };
    discloses.pop_first();
    assert_eq!(check(&plan), Err(InvalidEventBinding));
}

#[test]
fn sinks_match_every_template_use_site() {
    let mut plan = query_fixture();
    let id = HoleId(0);
    for (name, sink, component, valid) in [
        ("title", SinkClass::Attribute, false, true),
        ("href", SinkClass::Url, false, false),
        ("href", SinkClass::InsideLink, false, false),
        ("href", SinkClass::OutsideLink, false, false),
        ("HREF", SinkClass::Text, false, false),
        ("src", SinkClass::Text, false, false),
        ("src", SinkClass::Url, false, false),
        ("src", SinkClass::Url, true, false),
        ("style", SinkClass::Text, false, false),
        ("innerHTML", SinkClass::Text, false, false),
        ("aria-label", SinkClass::Attribute, true, true),
        ("style", SinkClass::Style, true, true),
        ("href", SinkClass::Attribute, true, false),
        (
            "readonly",
            SinkClass::ComponentProperty {
                property: "readOnly".into(),
            },
            false,
            true,
        ),
        (
            "value",
            SinkClass::ComponentProperty {
                property: "value".into(),
            },
            false,
            true,
        ),
        (
            "value",
            SinkClass::ComponentProperty {
                property: "disabled".into(),
            },
            false,
            false,
        ),
        (
            "title",
            SinkClass::ComponentProperty {
                property: "title".into(),
            },
            false,
            false,
        ),
        (
            "innerHTML",
            SinkClass::ComponentProperty {
                property: "innerHTML".into(),
            },
            true,
            false,
        ),
        (
            "value",
            SinkClass::ComponentProperty {
                property: "other".into(),
            },
            true,
            false,
        ),
        (
            "value",
            SinkClass::ComponentProperty {
                property: "value".into(),
            },
            true,
            true,
        ),
    ] {
        let template = plan.templates.get_mut(&TEMPLATE).unwrap();
        template.holes.insert(
            id,
            Hole {
                field: FIELD,
                ty: INT,
                sink,
            },
        );
        let attributes = [(Text::from(name), Attribute::Hole { hole: id })].into();
        plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
        template.root = if component {
            TemplateNode::Component {
                component: "cf-input".into(),
                properties: attributes,
                children: vec![],
                events: PlanTable::new(),
            }
        } else {
            TemplateNode::Element {
                tag: "input".into(),
                attributes,
                children: vec![],
                events: PlanTable::new(),
            }
        };
        assert_eq!(admits_new(&plan), valid, "{name}");
    }
    plan.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Hole { hole: id };
    assert!(matches!(verify_plan(&plan), Err(InvalidTemplate)));
}

#[test]
fn a_file_source_takes_a_stored_file_that_can_be_absent() {
    let picture = FieldId(1);
    let hole = HoleId(0);
    let mut base = query_fixture();
    let blob = TypeId(base.types.len() as u32);
    base.types.push(TypeDef::Blob);
    let maybe = TypeId(base.types.len() as u32);
    base.types.push(TypeDef::Optional { value: blob });
    for (ty, sink, valid) in [
        (blob, SinkClass::BlobSource, true),
        (maybe, SinkClass::BlobSource, true),
        (STRING, SinkClass::BlobSource, false),
        (blob, SinkClass::Url, false),
        // Stored plans have this pair, and a space verifies them again when it
        // opens. The server refuses such a file when it shows the page.
        (maybe, SinkClass::Url, true),
        (STRING, SinkClass::Url, true),
    ] {
        let mut plan = base.clone();
        let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
            unreachable!()
        };
        fields.insert(picture, field(ty));
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        let mut definition = relation.fields[&FIELD].clone();
        definition.ty = field(ty);
        definition.default = None;
        relation.fields.insert(picture, definition);
        plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
        let template = plan.templates.get_mut(&TEMPLATE).unwrap();
        let case = format!("{ty:?} {sink:?}");
        template.holes.insert(
            hole,
            Hole {
                ty,
                field: picture,
                sink,
            },
        );
        template.root = TemplateNode::Element {
            tag: "img".into(),
            attributes: [("src".into(), Attribute::Hole { hole })].into(),
            children: vec![],
            events: PlanTable::new(),
        };
        let result = verify_plan(&plan).map(|_| ());
        let expected = if valid { Ok(()) } else { Err(InvalidTemplate) };
        assert_eq!(result, expected, "{case}");
    }
}

#[test]
fn native_property_holes_require_browser_scalar_types() {
    let property_field = FieldId(1);
    let hole_id = HoleId(0);
    let mut base = query_fixture();
    let array = TypeId(base.types.len() as u32);
    base.types.push(TypeDef::Array { element: INT });
    for (property, ty, valid) in [
        ("value", TypeDef::String, true),
        ("checked", TypeDef::Bool, true),
        ("disabled", TypeDef::Optional { value: BOOL }, true),
        ("value", TypeDef::Array { element: INT }, false),
        ("value", TypeDef::Optional { value: array }, false),
        (
            "value",
            TypeDef::Record {
                fields: [(0, field(INT))].into(),
            },
            false,
        ),
        ("value", TypeDef::Decimal { scale: 2 }, false),
    ] {
        let mut plan = base.clone();
        let property_ty = TypeId(plan.types.len() as u32);
        plan.types.push(ty);
        let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
            unreachable!()
        };
        fields.insert(property_field, field(property_ty));
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        let mut definition = relation.fields[&FIELD].clone();
        definition.ty = field(property_ty);
        definition.default = None;
        relation.fields.insert(property_field, definition);
        let template = plan.templates.get_mut(&TEMPLATE).unwrap();
        template.holes.insert(
            hole_id,
            Hole {
                ty: property_ty,
                field: property_field,
                sink: SinkClass::ComponentProperty {
                    property: property.into(),
                },
            },
        );
        plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
        template.root = TemplateNode::Element {
            tag: "input".into(),
            attributes: [(property.into(), Attribute::Hole { hole: hole_id })].into(),
            children: vec![],
            events: PlanTable::new(),
        };
        if valid {
            verify_plan(&plan).unwrap();
        } else {
            assert!(
                matches!(verify_plan(&plan), Err(InvalidTemplate)),
                "{property}: {:?}",
                plan.types[property_ty.0 as usize]
            );
        }
        plan.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Component {
            component: "cf-input".into(),
            properties: [(property.into(), Attribute::Hole { hole: hole_id })].into(),
            children: vec![],
            events: PlanTable::new(),
        };
        verify_plan(&plan).unwrap();
    }
}

fn text_editor_plan(scope: Scope) -> ExecutablePlan {
    let mut plan = query_fixture();
    plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
    plan.handlers.get_mut(&HANDLE).unwrap().bound = true;
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    relation.scope = scope;
    let column = relation.fields.get_mut(&FIELD).unwrap();
    column.ty = field(STRING);
    column.default = None;
    plan.types[ROW.0 as usize] = TypeDef::Row {
        fields: [(FIELD, field(STRING))].into(),
    };
    plan.functions[3].body.instructions[0] = instruction(
        Some(INT),
        Operation::Constant {
            constant: ConstantId(0),
        },
    );
    let writer = &mut plan.functions[0];
    writer
        .effects
        .writes_through_parameters
        .insert(FIELD_PARAM, [FIELD].into());
    plan.handlers.get_mut(&HANDLE).unwrap().effects = writer.effects.clone();
    plan
}

#[test]
fn installation_intersects_text_editor_slots_by_hole_identity() {
    let mut plan = text_editor_plan(Scope::PerSession);
    let input = InputId(1);
    let event = EventBinding {
        target: EventBindingTarget::FieldRef {
            reference: Binding::Input { input },
        },
        argument_row_type: ROW,
        arguments: [(
            FIELD,
            EventArgument::Payload {
                name: "value".into(),
            },
        )]
        .into(),
        lookups: vec![],
        session_reads: Default::default(),
        prediction: Prediction::ConfirmedOnly,
    };
    let component = |id, event| TemplateNode::Component {
        component: "cf-textarea".into(),
        properties: [("value".into(), Attribute::Hole { hole: HoleId(id) })].into(),
        children: vec![],
        events: [("cf-change".into(), event)].into(),
    };
    let handler = EventBinding {
        target: EventBindingTarget::Handler { handler: HANDLE },
        prediction: Prediction::SessionLocal,
        ..event.clone()
    };
    let mut wrong = event.clone();
    wrong.arguments.insert(
        FIELD,
        EventArgument::Payload {
            name: "other".into(),
        },
    );
    let mut ambiguous = component(3, event.clone());
    let TemplateNode::Component { events, .. } = &mut ambiguous else {
        unreachable!()
    };
    events.insert("cf-input".into(), event.clone());
    let template = plan.templates.get_mut(&TEMPLATE).unwrap();
    for id in 0..5 {
        template.holes.insert(
            HoleId(id),
            Hole {
                field: FIELD,
                ty: STRING,
                sink: SinkClass::ComponentProperty {
                    property: "value".into(),
                },
            },
        );
    }
    template.root = TemplateNode::Fragment {
        children: vec![
            component(0, event.clone()),
            component(0, event.clone()),
            component(1, handler.clone()),
            component(2, wrong),
            ambiguous,
            component(4, event),
            component(4, handler),
        ],
    };
    let installed = InstalledPlan::install(
        &encode_executable(&plan).unwrap(),
        executable_hash(&plan).unwrap(),
    )
    .unwrap();
    let checked = installed.verified();
    for id in 0..5 {
        assert_eq!(
            checked.text_editor(TEMPLATE, HoleId(id)).map(|slot| (
                slot.input,
                slot.row_type,
                slot.field
            )),
            (id < 2).then_some((input, ROW, FIELD)),
            "hole {id}"
        );
        assert_eq!(checked.text_editor(TemplateId(u32::MAX), HoleId(id)), None);
    }
}

#[test]
fn private_detail_editor_requires_a_single_verified_write_destination() {
    let mut plan = text_editor_plan(Scope::PerUser);
    let detail = TypeId(plan.types.len() as u32);
    let argument = TypeId(detail.0 + 1);
    plan.types.extend([
        TypeDef::Record {
            fields: [(0, field(STRING))].into(),
        },
        TypeDef::Row {
            fields: [(FIELD, field(detail))].into(),
        },
    ]);
    plan.types[HANDLER_SIG.0 as usize] = TypeDef::Signature {
        parameters: vec![argument, ROW_REF, WRITABLE],
        result: UNIT,
    };
    plan.functions[0].body.parameters[0] = argument;
    plan.handlers.get_mut(&HANDLE).unwrap().argument_row_type = argument;
    let template = plan.templates.get_mut(&TEMPLATE).unwrap();
    let hole = HoleId(0);
    template.holes.insert(
        hole,
        Hole {
            field: FIELD,
            ty: STRING,
            sink: SinkClass::ComponentProperty {
                property: "value".into(),
            },
        },
    );
    template.root = TemplateNode::Component {
        component: "cf-textarea".into(),
        properties: [("value".into(), Attribute::Hole { hole })].into(),
        children: vec![],
        events: [(
            "cf-input".into(),
            EventBinding {
                target: EventBindingTarget::Handler { handler: HANDLE },
                argument_row_type: argument,
                arguments: [(
                    FIELD,
                    EventArgument::Payload {
                        name: "detail".into(),
                    },
                )]
                .into(),
                lookups: vec![],
                session_reads: Default::default(),
                prediction: Prediction::Predict {
                    holes: [hole].into(),
                },
            },
        )]
        .into(),
    };
    let editor = |plan: &ExecutablePlan| {
        let checked = verify_plan(plan).unwrap();
        checked.text_editor(TEMPLATE, hole)
    };
    assert_eq!(editor(&plan).unwrap().input, InputId(1));
    let mut wrong = plan.clone();
    wrong.types[detail.0 as usize] = TypeDef::Record {
        fields: [(0, field(INT))].into(),
    };
    assert_eq!(editor(&wrong), None);
    let TemplateNode::Component { events, .. } =
        &mut plan.templates.get_mut(&TEMPLATE).unwrap().root
    else {
        unreachable!()
    };
    events.values_mut().next().unwrap().prediction = Prediction::ConfirmedOnly;
    assert!(editor(&plan).is_some());
    mutation(&plan, UndeclaredReferenceWrite, |p| {
        let InputKind::Reference { writes, .. } = &mut p.inputs.get_mut(&InputId(1)).unwrap().kind
        else {
            unreachable!()
        };
        writes.clear();
    });
    let effects = &mut plan.functions[0].effects;
    effects.effects.insert(EFFECT);
    plan.handlers.get_mut(&HANDLE).unwrap().effects = effects.clone();
    assert_eq!(editor(&plan), None);
}

#[test]
fn a_value_of_the_row_goes_with_files_and_with_a_selection() {
    let mut plan = text_editor_plan(Scope::PerUser);
    let base = plan.types.len() as u32;
    let [selection, blob, file, files, shifted, argument] =
        [0, 1, 2, 3, 4, 5].map(|i| TypeId(base + i));
    let record = |types: &[TypeId]| TypeDef::Record {
        fields: (0..).zip(types.iter().map(|&ty| field(ty))).collect(),
    };
    plan.types.extend([
        record(&[NUMBER, BOOL, NUMBER, NUMBER]),
        TypeDef::Blob,
        record(&[blob, STRING]),
        TypeDef::Array { element: file },
        TypeDef::Record {
            fields: (1..)
                .zip([NUMBER, BOOL, NUMBER, NUMBER].map(field))
                .collect(),
        },
        TypeDef::Row {
            fields: [(FIELD, field(files))].into(),
        },
    ]);
    plan.types[HANDLER_SIG.0 as usize] = TypeDef::Signature {
        parameters: vec![argument, ROW_REF, WRITABLE],
        result: UNIT,
    };
    plan.functions[0].body.parameters[0] = argument;
    plan.handlers.get_mut(&HANDLE).unwrap().argument_row_type = argument;
    // The event sends each name, and the last field takes a value of the row.
    let verified = |event: &str, sent: &[(TypeId, &str)], row: bool| {
        let mut plan = plan.clone();
        let mut fields: Vec<_> = sent.iter().map(|&(ty, _)| field(ty)).collect();
        let mut arguments: Vec<_> = sent
            .iter()
            .map(|&(_, name)| EventArgument::Payload { name: name.into() })
            .collect();
        if row {
            fields.push(field(STRING));
            arguments.push(EventArgument::Column { field: FIELD });
        }
        plan.types[argument.0 as usize] = TypeDef::Row {
            fields: (0..).map(FieldId).zip(fields).collect(),
        };
        let binding = EventBinding {
            target: EventBindingTarget::Handler { handler: HANDLE },
            argument_row_type: argument,
            arguments: (0..).map(FieldId).zip(arguments).collect(),
            lookups: vec![],
            session_reads: Default::default(),
            prediction: Prediction::ConfirmedOnly,
        };
        let tag = if event == "cf-files" {
            "cf-file"
        } else {
            "cf-code-editor"
        };
        plan.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Component {
            component: tag.into(),
            properties: Default::default(),
            children: vec![],
            events: [(event.into(), binding)].into(),
        };
        verify_plan(&plan).map(|_| ())
    };
    const FILES: &str = "cf-files";
    const SELECTION: &str = "cf-selection-change";
    let moved = [
        (NUMBER, "to"),
        (NUMBER, "version"),
        (BOOL, "hasUnconfirmedBefore"),
    ];
    for (event, sent, row) in [
        (FILES, &[(files, "files")][..], false),
        (FILES, &[(files, "files")], true),
        (SELECTION, &[(selection, "detail")], false),
        (SELECTION, &[(NUMBER, "from")], true),
        (SELECTION, &moved, true),
    ] {
        verified(event, sent, row).unwrap_or_else(|e| panic!("{event} {sent:?}: {e:?}"));
    }
    for (event, sent, row) in [
        (FILES, &[(files, "files"), (files, "files")][..], false),
        (FILES, &[(files, "other")], true),
        (FILES, &[(STRING, "files")], true),
        (FILES, &[], true),
        (SELECTION, &[(selection, "detail")], true),
        (SELECTION, &[(STRING, "detail")], false),
        (SELECTION, &[(file, "detail")], false),
        (SELECTION, &[(shifted, "detail")], false),
        (SELECTION, &[(BOOL, "from")], true),
        (SELECTION, &[(STRING, "text")], true),
        (SELECTION, &[], true),
    ] {
        assert_rejection(verified(event, sent, row).unwrap_err(), InvalidEventBinding);
    }
}

#[test]
fn a_finder_hands_a_handler_one_principal_and_holds_no_children() {
    let mut plan = text_editor_plan(Scope::PerUser);
    let principal = TypeId(plan.types.len() as u32);
    let argument = TypeId(principal.0 + 1);
    plan.types.extend([
        TypeDef::Principal,
        TypeDef::Row {
            fields: [(FIELD, field(principal))].into(),
        },
    ]);
    plan.types[HANDLER_SIG.0 as usize] = TypeDef::Signature {
        parameters: vec![argument, ROW_REF, WRITABLE],
        result: UNIT,
    };
    plan.functions[0].body.parameters[0] = argument;
    plan.handlers.get_mut(&HANDLE).unwrap().argument_row_type = argument;
    let pick = |name: &str| EventBinding {
        target: EventBindingTarget::Handler { handler: HANDLE },
        argument_row_type: argument,
        arguments: [(FIELD, EventArgument::Payload { name: name.into() })].into(),
        lookups: vec![],
        session_reads: Default::default(),
        prediction: Prediction::ConfirmedOnly,
    };
    let finder = |tag: &str, event: &str, binding: EventBinding| TemplateNode::Component {
        component: tag.into(),
        properties: Default::default(),
        children: vec![],
        events: [(event.into(), binding)].into(),
    };
    let root = |plan: &mut ExecutablePlan, node| {
        plan.templates.get_mut(&TEMPLATE).unwrap().root = node;
    };
    // A finder's pick of a profile is the one principal the viewer chose,
    // as a principal input's change is.
    root(
        &mut plan,
        finder("cf-person-input", "cf-pick-principal", pick("value")),
    );
    verify_plan(&plan).unwrap();
    let mut input = plan.clone();
    root(
        &mut input,
        finder("cf-principal-input", "cf-change", pick("value")),
    );
    verify_plan(&input).unwrap();
    // A value of the row can go with it, and a second value of the event cannot.
    let mut wider = input.clone();
    let TypeDef::Row { fields } = &mut wider.types[argument.0 as usize] else {
        unreachable!()
    };
    let (second, third) = (FieldId(FIELD.0 + 1), FieldId(FIELD.0 + 2));
    fields.insert(second, field(STRING));
    let mut both = pick("value");
    both.arguments
        .insert(second, EventArgument::Column { field: FIELD });
    root(
        &mut wider,
        finder("cf-principal-input", "cf-change", both.clone()),
    );
    verify_plan(&wider).unwrap();
    mutation(&wider, InvalidEventBinding, |p| {
        let TypeDef::Row { fields } = &mut p.types[argument.0 as usize] else {
            unreachable!()
        };
        fields.insert(third, field(principal));
        let name = "value".into();
        both.arguments
            .insert(third, EventArgument::Payload { name });
        root(p, finder("cf-principal-input", "cf-change", both.clone()));
    });
    // It is read from the pick and from nothing else the event could hold,
    // and no other event of either control carries one.
    for (tag, event, name) in [
        ("cf-person-input", "cf-pick-principal", "address"),
        ("cf-person-input", "cf-pick-address", "value"),
        ("cf-person-input", "cf-change", "value"),
        ("cf-principal-input", "cf-pick-principal", "value"),
        ("cf-people", "cf-pick-principal", "value"),
    ] {
        mutation(&plan, InvalidEventBinding, |p| {
            root(p, finder(tag, event, pick(name)));
        });
    }
    // A finder and a group draw only what the viewer's host answers: neither
    // holds children of the pattern's, and a principal input holds none.
    let group = TemplateNode::Component {
        component: "cf-people".into(),
        properties: Default::default(),
        children: vec![],
        events: Default::default(),
    };
    root(
        &mut plan,
        TemplateNode::Fragment {
            children: vec![
                finder("cf-person-input", "cf-pick-principal", pick("value")),
                group,
                finder("cf-principal-input", "cf-change", pick("value")),
            ],
        },
    );
    for index in 0..3 {
        mutation(&plan, InvalidTemplate, |p| {
            let TemplateNode::Fragment { children } =
                &mut p.templates.get_mut(&TEMPLATE).unwrap().root
            else {
                unreachable!()
            };
            let TemplateNode::Component { children, .. } = &mut children[index] else {
                unreachable!()
            };
            children.push(TemplateNode::Text {
                value: "a name the pattern wrote".into(),
            });
        });
    }
}

#[test]
fn dynamic_style_accepts_a_string_attribute_only_for_exclusive_style_uses() {
    let mut plan = query_fixture();
    let style = FieldId(1);
    let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.insert(style, field(STRING));
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    let mut column = relation.fields[&FIELD].clone();
    column.ty = field(STRING);
    column.default = None;
    relation.fields.insert(style, column);
    let template = plan.templates.get_mut(&TEMPLATE).unwrap();
    let hole = HoleId(0);
    template.holes.insert(
        hole,
        Hole {
            field: style,
            ty: STRING,
            sink: SinkClass::Attribute,
        },
    );
    let TemplateNode::Element {
        attributes, events, ..
    } = &mut template.root
    else {
        unreachable!()
    };
    plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
    events.clear();
    attributes.insert("style".into(), Attribute::Hole { hole });
    verify_plan(&plan).unwrap();
    mutation(&plan, InvalidTemplate, |plan| {
        let TemplateNode::Element { attributes, .. } =
            &mut plan.templates.get_mut(&TEMPLATE).unwrap().root
        else {
            unreachable!()
        };
        attributes.insert("title".into(), Attribute::Hole { hole });
    });
    plan.templates
        .get_mut(&TEMPLATE)
        .unwrap()
        .holes
        .get_mut(&hole)
        .unwrap()
        .sink = SinkClass::Style;
    verify_plan(&plan).unwrap();
}

#[test]
fn member_views_resolve_by_export_name_and_shape_across_local_ids() {
    let interface = InterfaceId(2);
    let mut plan = query_fixture();
    let query = ContractQuery {
        name: plan.interface.outputs[&VIEW].name.clone(),
        parameters: vec![],
        row_type: ROW,
    };
    let contract = |id| MinimumInterface {
        inputs: Default::default(),
        outputs: Default::default(),
        verbs: Default::default(),
        queries: [(ExportQueryId(id), query.clone())].into(),
        allow_skip: false,
    };
    plan.interface.requires.insert(interface, contract(7));
    let reader = verify_plan(&plan).unwrap();
    let mut implementation = query_fixture();
    implementation
        .interface
        .provides
        .insert(interface, contract(3));
    let resolve =
        |p: &ExecutablePlan| reader.member_view(interface, ViewId(7), &verify_plan(p).unwrap());
    assert_eq!(resolve(&implementation).unwrap(), Some(VIEW));
    let output = implementation.interface.outputs.get_mut(&VIEW).unwrap();
    output.name.current = "renamed".into();
    assert_eq!(resolve(&implementation).unwrap(), None);
    implementation
        .interface
        .outputs
        .get_mut(&VIEW)
        .unwrap()
        .name
        .former
        .insert("view".into());
    assert_eq!(resolve(&implementation).unwrap(), Some(VIEW));
    implementation
        .interface
        .provides
        .get_mut(&interface)
        .unwrap()
        .queries
        .get_mut(&ExportQueryId(3))
        .unwrap()
        .parameters
        .push(Parameter {
            id: ParameterId(0),
            ty: ROW,
            source: ParameterSource::Caller,
        });
    assert!(resolve(&implementation).is_err());
    implementation.interface.provides.clear();
    assert!(resolve(&implementation).is_err());
}

#[test]
fn member_verbs_reject_ambiguous_providers_and_weaker_caller_requirements() {
    let interface = InterfaceId(2);
    let verb = VerbId(8);
    let name = ExportName {
        current: "apply".into(),
        former: Default::default(),
    };
    let declaration = ContractVerb {
        name: name.clone(),
        argument_row_type: ROW,
        result: UNIT,
        caller_requirements: Some(POLICY),
    };
    let contract = MinimumInterface {
        inputs: Default::default(),
        outputs: Default::default(),
        queries: Default::default(),
        verbs: [(verb, declaration.clone())].into(),
        allow_skip: false,
    };
    let mut plan = fixture();
    plan.interface.requires.insert(interface, contract.clone());
    let reader = verify_plan(&plan).unwrap();
    let mut implementation = fixture();
    implementation
        .interface
        .provides
        .insert(interface, contract);
    let id = VerbId(3);
    implementation
        .handlers
        .get_mut(&RECEIVE)
        .unwrap()
        .exported_verb = Some(id);
    implementation.interface.verbs.insert(
        id,
        ExportVerb {
            name,
            handler: RECEIVE,
            argument_row_type: ROW,
            result: UNIT,
            effects: Default::default(),
            caller_requirements: Some(POLICY),
            work: WorkCounts {
                rows_returned: false,
                changes_since_read: false,
                relations_scanned: Default::default(),
                reference_hops: 0,
                other_spaces: 0,
                first_result_round_trips: 0,
            },
        },
    );
    let resolve =
        |p: &ExecutablePlan| reader.member_verb(interface, verb, &verify_plan(p).unwrap());
    assert_eq!(resolve(&implementation).unwrap(), RECEIVE);
    let mut private = query_fixture();
    private.interface.provides = implementation.interface.provides.clone();
    assert!(
        verify_plan(&private)
            .unwrap()
            .session_handler(RECEIVE)
            .is_some()
    );
    assert_eq!(resolve(&private), Err(UnknownVerb(verb)));
    let mut ambiguous = implementation.clone();
    ambiguous
        .interface
        .provides
        .get_mut(&interface)
        .unwrap()
        .verbs
        .insert(VerbId(4), declaration);
    assert!(resolve(&ambiguous).is_err());
    implementation
        .interface
        .provides
        .get_mut(&interface)
        .unwrap()
        .verbs
        .get_mut(&verb)
        .unwrap()
        .caller_requirements = None;
    implementation
        .interface
        .verbs
        .get_mut(&id)
        .unwrap()
        .caller_requirements = None;
    assert!(resolve(&implementation).is_err());
}

#[test]
fn plan_99_wishes() {
    let mut p = fixture();
    let id = InputId(8);
    for source in [WishSource::Space, WishSource::Home] {
        p.inputs.insert(
            id,
            InputDef {
                ty: STRING,
                kind: InputKind::Value,
                default: None,
                requires_integrity: None,
                scope: None,
                wish: Some(WishSpec {
                    source,
                    name: "fruit".into(),
                }),
            },
        );
        verify_plan(&p).unwrap();
        assert_eq!(
            decode_executable(&encode_executable(&p).unwrap()).unwrap(),
            p
        );
    }
    for scope in [Scope::PerSession, Scope::PerSpace] {
        mutation(&p, InvalidInputKind, |p| {
            p.inputs.get_mut(&id).unwrap().scope = Some(scope)
        });
    }
}

#[test]
fn plan_99_no_unguarded_wished_rows() {
    let mut p = query_fixture();
    let ty = TypeId(p.types.len() as u32);
    p.types.push(TypeDef::Reference {
        kind: RefKind::Collection { row_type: ROW },
    });
    let input = InputId(33);
    p.inputs.insert(
        input,
        InputDef {
            ty,
            kind: InputKind::Reference {
                reads: Default::default(),
                writes: Default::default(),
            },
            default: None,
            requires_integrity: None,
            scope: None,
            wish: None,
        },
    );
    let query = p.queries.get_mut(&QUERY).unwrap();
    query.nodes[0].operator = Operator::Input {
        input,
        arguments: PlanTable::new(),
    };
    query.evaluation = Evaluation::Recompute;
    query.inputs.insert(ViewInput::Binding { input });
    p.views.get_mut(&VIEW).unwrap().inputs = query.inputs.clone();
    mutation(&p, InvalidInputKind, |p| {
        p.inputs.get_mut(&input).unwrap().wish = Some(WishSpec {
            source: WishSource::Space,
            name: "fruit".into(),
        })
    });
}

/// A stage of a list tests the wish. It counts only if the output reads that stage.
#[test]
fn plan_99_a_stage_of_a_list_guards_a_wished_list() {
    let mut p = query_fixture();
    let ty = TypeId(p.types.len() as u32);
    let (available, signature) = (TypeId(ty.0 + 1), TypeId(ty.0 + 2));
    p.types.extend([
        TypeDef::Array { element: STRING },
        TypeDef::Available { value: ty },
        TypeDef::Signature {
            parameters: vec![available, ROW],
            result: BOOL,
        },
    ]);
    let input = InputId(33);
    p.inputs.insert(
        input,
        InputDef {
            ty,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
            scope: None,
            wish: Some(WishSpec {
                source: WishSource::Space,
                name: "fruit".into(),
            }),
        },
    );
    let consumer = FunctionId(p.functions.len() as u32);
    let mut keeps = p.functions[3].clone();
    keeps.signature = signature;
    keeps.body.parameters = vec![available, ROW];
    keeps.body.instructions = vec![
        instruction(
            Some(INT),
            Operation::RowGet {
                row: ValueId(1),
                field: FIELD,
            },
        ),
        instruction(
            Some(BOOL),
            Operation::IntCompare {
                op: Comparison::Equal,
                left: ValueId(2),
                right: ValueId(2),
            },
        ),
    ];
    keeps.body.exit = Exit::Return {
        value: Some(ValueId(3)),
    };
    p.functions.push(keeps);
    let wished = ParameterId(34);
    let edge = |index| QueryEdge {
        node: NodeId(index),
        row_type: ROW,
    };
    let query = p.queries.get_mut(&QUERY).unwrap();
    query.parameters.push(Parameter {
        id: wished,
        ty,
        source: ParameterSource::Input { input },
    });
    query.guards.push(GuardedInput {
        parameter: wished,
        path: vec![],
        consumer,
    });
    let stage = QueryNode {
        row_type: ROW,
        operator: Operator::Project {
            from: edge(0),
            sources: vec![],
            arguments: vec![QueryArgument::GuardedParameter {
                id: wished,
                path: vec![],
                available: true,
            }],
            function: consumer,
            filter: true,
            first: false,
        },
    };
    query.nodes.insert(1, stage);
    let filter = |from| Operator::Filter {
        from: edge(from),
        predicate: FunctionId(3),
    };
    query.nodes[2].operator = filter(1);
    query.output = edge(2);
    query.evaluation = Evaluation::Recompute;
    query.inputs.insert(ViewInput::Binding { input });
    p.views.get_mut(&VIEW).unwrap().inputs = query.inputs.clone();
    mutation(&p, InvalidInputKind, |p| {
        p.queries.get_mut(&QUERY).unwrap().nodes[2].operator = filter(0);
    });
    mutation(&p, InvalidInputKind, |p| {
        p.queries.get_mut(&QUERY).unwrap().guards.clear();
    });
}

#[test]
fn byte_length_has_an_integer_result_and_does_not_make_bytes_mutable() {
    let mut plan = fixture();
    let bytes = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Bytes);
    let constant = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: bytes,
        value: Literal::Bytes {
            value: Bytes(vec![0, 255]),
        },
    });
    plan.functions[2].body.instructions = vec![
        instruction(Some(bytes), Operation::Constant { constant }),
        instruction(Some(INT), Operation::ArrayLen { array: ValueId(0) }),
    ];
    mutation(&plan, ResultType, |p| {
        p.functions[2].body.instructions[1].result = Some(NUMBER)
    });
    mutation(&plan, OperandType, |p| {
        p.functions[2].body.instructions[1].operation = Operation::ArrayPush {
            array: ValueId(0),
            value: ValueId(0),
        };
    });
    mutation(&plan, OperandType, |p| {
        p.functions[2].body.instructions.push(instruction(
            Some(INT),
            Operation::ArrayLen { array: ValueId(1) },
        ));
    });
}

#[test]
fn reviewed_write_conditions_require_complete_mandatory_bindings() {
    let text = |s: &str| AtomParameter::Text { value: s.into() };
    let tag = AtomParameter::certified(text("Rendered"));
    let tuple = AtomParameter::Tuple {
        values: vec![tag.clone()],
    };
    let set = |p: &mut ExecutablePlan, args: Vec<AtomParameter>| {
        let action = PolicyAtom {
            kind: atom_kind::UI_ACTION,
            parameters: args,
            guards: Default::default(),
            evidence: Default::default(),
        };
        p.policies.get_mut(&POLICY).unwrap().authorized_writers = Some(Confidentiality {
            clauses: [PolicyClause {
                alternatives: [action].into(),
            }]
            .into(),
        });
    };
    let mut plan = fixture();
    set(
        &mut plan,
        vec![text("Save"), text("Surface"), tuple.clone()],
    );
    plan.relations
        .get_mut(&RELATION)
        .unwrap()
        .fields
        .get_mut(&FIELD)
        .unwrap()
        .write_ceiling = Some(POLICY);
    for parameters in [
        // A well-formed contract cannot name a handler the policy lacks.
        vec![
            text("Save"),
            text("Surface"),
            tuple.clone(),
            AtomParameter::Int { value: 0 },
        ],
        vec![text(""), text("Surface"), tuple.clone()],
        vec![text("Save"), text(""), tuple],
        vec![
            text("Save"),
            text("Surface"),
            AtomParameter::Tuple { values: vec![] },
        ],
        vec![
            text("Save"),
            text("Surface"),
            AtomParameter::Tuple {
                values: vec![text("Rendered")],
            },
        ],
        vec![
            text("Save"),
            text("Surface"),
            AtomParameter::Tuple {
                values: vec![tag, AtomParameter::certified(text(""))],
            },
        ],
    ] {
        mutation(&plan, InvalidPolicy, |p| set(p, parameters));
    }
    mutation(&plan, InvalidPolicy, |p| {
        p.relations
            .get_mut(&RELATION)
            .unwrap()
            .fields
            .get_mut(&FIELD)
            .unwrap()
            .floor = Some(POLICY);
    });
}

#[test]
fn a_static_caveat_requires_a_canonical_kind_and_its_own_clause() {
    let caveat = |kind: &str| PolicyAtom {
        kind: atom_kind::CAVEAT,
        parameters: vec![
            AtomParameter::Text { value: kind.into() },
            AtomParameter::Digest { bytes: [42; 32] },
        ],
        guards: Default::default(),
        evidence: Default::default(),
    };
    let reader = |kind, name: &str| PolicyAtom {
        kind,
        parameters: vec![AtomParameter::Principal { value: name.into() }],
        guards: Default::default(),
        evidence: Default::default(),
    };
    let set = |p: &mut ExecutablePlan, clause: PolicyClause| {
        let readers = PolicyClause {
            alternatives: [
                reader(atom_kind::DISPLAYABLE_TO_USER, "Ada"),
                reader(atom_kind::SERVICE, "agent"),
            ]
            .into(),
        };
        p.policies.get_mut(&POLICY).unwrap().confidentiality.clauses = [clause, readers].into();
    };
    let mut plan = fixture();
    let risk = caveat(commonfabric_core_kernel::PROMPT_RISK);
    set(
        &mut plan,
        PolicyClause {
            alternatives: [risk.clone()].into(),
        },
    );
    mutation(&plan, InvalidPolicy, |p| {
        set(
            p,
            PolicyClause {
                alternatives: [caveat("prompt-injection-risk-unscreened")].into(),
            },
        )
    });
    mutation(&plan, InvalidPolicy, |p| {
        set(
            p,
            PolicyClause {
                alternatives: [risk, reader(atom_kind::USER, "Ada")].into(),
            },
        )
    });
}

#[test]
fn only_registered_reader_parameters_can_select_a_policy() {
    let reader = PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![AtomParameter::Principal {
            value: "reader".into(),
        }],
        guards: Default::default(),
        evidence: Default::default(),
    };
    let set = |p: &mut ExecutablePlan, atom| {
        p.policies.get_mut(&POLICY).unwrap().confidentiality.clauses = [PolicyClause {
            alternatives: [atom].into(),
        }]
        .into();
    };
    let mut plan = fixture();
    for kind in [
        atom_kind::USER,
        atom_kind::SERVICE,
        atom_kind::DISPLAYABLE_TO_USER,
    ] {
        set(
            &mut plan,
            PolicyAtom {
                kind,
                parameters: vec![AtomParameter::Context {
                    value: ContextValue::Principal,
                }],
                ..reader.clone()
            },
        );
        verify_plan(&plan).unwrap();
    }
    set(&mut plan, reader.clone());
    for atom in [
        PolicyAtom {
            kind: u32::MAX,
            ..reader.clone()
        },
        PolicyAtom {
            parameters: vec![AtomParameter::Digest { bytes: [9; 32] }],
            ..reader.clone()
        },
        PolicyAtom {
            kind: atom_kind::POLICY_CERTIFIED,
            parameters: vec![AtomParameter::Text {
                value: "TransformedBy".into(),
            }],
            ..reader.clone()
        },
    ] {
        mutation(&plan, InvalidPolicy, |p| set(p, atom));
    }
    mutation(&plan, InvalidPolicy, |p| {
        p.policies.get_mut(&POLICY).unwrap().integrity = IntegrityExpr::Atom {
            atom: PolicyAtom {
                kind: u32::MAX,
                ..reader
            },
        };
    });
}

#[test]
fn exchange_verifies_the_policy_reference_and_bound_code_after_round_trip() {
    let mut plan = fixture();
    let module = [6; 32];
    let symbol = Text::from("count");
    let table = ModulePolicy {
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
    let digest = table.digest().unwrap();
    plan.policies
        .get_mut(&POLICY)
        .unwrap()
        .confidentiality
        .clauses
        .insert(PolicyClause {
            alternatives: [PolicyAtom {
                kind: atom_kind::MODULE_POLICY,
                parameters: vec![
                    AtomParameter::Digest { bytes: module },
                    AtomParameter::Text {
                        value: table.symbol.clone(),
                    },
                    AtomParameter::Digest { bytes: digest },
                ],
                guards: Default::default(),
                evidence: Default::default(),
            }]
            .into(),
        });
    plan.interface.module_policies.insert(digest, table);
    let id = FunctionId(2);
    let binding = transformation_binding(&plan, id, &module, &symbol).unwrap();
    plan.interface.transformations.insert(
        id,
        Transformation {
            module,
            symbol,
            binding,
        },
    );
    let bytes = encode_executable(&plan).unwrap();
    assert_eq!(decode_executable(&bytes).unwrap(), plan);
    mutation(&plan, InvalidPolicy, |p| {
        p.interface.transformations.clear();
        p.interface.module_policies.clear()
    });
    mutation(&plan, InvalidPolicy, |p| {
        p.interface.module_policies.get_mut(&digest).unwrap().rules[0].guard =
            ExchangeGuard::Reader {
                variable: "who".into(),
            }
    });
    mutation(&plan, InvalidPolicy, |p| {
        p.interface.transformations.get_mut(&id).unwrap().binding[0] ^= 1
    });
    mutation(&plan, InvalidPolicy, |p| {
        p.interface.transformations.get_mut(&id).unwrap().module[0] ^= 1
    });
    mutation(&plan, InvalidPolicy, |p| {
        p.interface.transformations.get_mut(&id).unwrap().symbol = "relay".into()
    });

    // The host's own measurement endorses the operation. A plan cannot.
    let hash = executable_hash(&plan).unwrap();
    let mut installed = InstalledPlan::from_executable(plan, hash).unwrap();
    assert!(!installed.endorses_operations());
    installed.endorse_operations(hash, &[[0; 32]]).unwrap();
    assert!(!installed.endorses_operations());
    installed.endorse_operations(hash, &[binding]).unwrap();
    assert!(installed.endorses_operations());
    assert!(installed.verified().endorsed_operation(id).is_some());
    let other = installed.endorse_operations(PlanHash([0; 32]), &[binding]);
    assert!(matches!(other, Err(PlanRejection::HashMismatch)));
    assert!(!installed.endorses_operations());

    // For a plan from its source the host measures each function that a policy
    // names, except the function of a handler.
    assert!(installed.lacks_endorsement());
    installed.endorse_compiled().unwrap();
    assert!(!installed.lacks_endorsement());
    assert!(installed.verified().endorsed_operation(id).is_some());
    let mut plan = installed.verified().executable().clone();
    let handler = plan.handlers[&HANDLE].function;
    let (module, symbol) = (module, Text::from("press"));
    let binding = transformation_binding(&plan, handler, &module, &symbol).unwrap();
    let press = Transformation {
        module,
        symbol,
        binding,
    };
    plan.interface.transformations.clear();
    plan.interface.transformations.insert(handler, press);
    let table = plan.interface.module_policies.get_mut(&digest).unwrap();
    table.rules[0].guard = ExchangeGuard::Transformation {
        chain: vec![WitnessStep::Export {
            symbol: "press".into(),
        }],
        to_seal: false,
    };
    let table = plan.interface.module_policies.remove(&digest).unwrap();
    let digest = table.digest().unwrap();
    plan.interface.module_policies.insert(digest, table);
    let clauses = &mut plan.policies.get_mut(&POLICY).unwrap().confidentiality;
    let clause = clauses.clauses.iter().next().unwrap().clone();
    let mut atom = clause.alternatives.iter().next().unwrap().clone();
    atom.parameters[2] = AtomParameter::Digest { bytes: digest };
    clauses.clauses = [PolicyClause {
        alternatives: [atom].into(),
    }]
    .into();
    let hash = executable_hash(&plan).unwrap();
    let mut installed = InstalledPlan::from_executable(plan, hash).unwrap();
    assert!(!installed.lacks_endorsement());
    installed.endorse_compiled().unwrap();
    assert!(!installed.endorses_operations());
}

#[test]
fn templates_accept_only_known_html_components_and_drawings() {
    let mut plan = query_fixture();
    plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
    let element = |name: &str, children| TemplateNode::Element {
        tag: name.into(),
        attributes: PlanTable::new(),
        events: PlanTable::new(),
        children,
    };
    for tag in [
        "script",
        "SCRIPT",
        "iframe",
        "object",
        "embed",
        "base",
        "meta",
        "link",
        "style",
        "applet",
        "math",
        "frame",
        "frameset",
        "fencedframe",
        "foreignObject",
        "portal",
        "unknown-tag",
        "cf-iframe",
        "path",
    ] {
        plan.templates.get_mut(&TEMPLATE).unwrap().root = element(tag, vec![]);
        assert!(matches!(verify_plan(&plan), Err(InvalidTemplate)), "{tag}");
    }
    for (tag, valid) in [("script", false), ("cf-unknown", false), ("cf-card", true)] {
        plan.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Component {
            component: tag.into(),
            properties: PlanTable::new(),
            events: PlanTable::new(),
            children: vec![],
        };
        assert_eq!(verify_plan(&plan).is_ok(), valid, "{tag}");
    }
    for (child, valid) in [
        ("path", true),
        ("script", false),
        ("foreignObject", false),
        ("a", false),
        ("image", false),
        ("use", false),
    ] {
        plan.templates.get_mut(&TEMPLATE).unwrap().root =
            element("svg", vec![element(child, vec![])]);
        assert_eq!(verify_plan(&plan).is_ok(), valid, "{child}");
    }
    let constant = ConstantId(plan.constants.len() as u32);
    // The client's test reads the same list.
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("../../vectors/svg.json")).unwrap();
    for (name, values) in vectors.as_object().unwrap() {
        for (valid, text) in ["accepted", "refused"]
            .iter()
            .flat_map(|key| values[key].as_array().unwrap().iter().map(|v| (*key, v)))
        {
            let text = text.as_str().unwrap();
            plan.constants.truncate(constant.0 as usize);
            plan.constants.push(Constant::Value {
                ty: STRING,
                value: Literal::String { value: text.into() },
            });
            let mut shape = element("polygon", vec![]);
            let TemplateNode::Element { attributes, .. } = &mut shape else {
                unreachable!()
            };
            attributes.insert(
                name.as_str().into(),
                Attribute::Constant { value: constant },
            );
            plan.templates.get_mut(&TEMPLATE).unwrap().root = element("svg", vec![shape]);
            assert_eq!(
                verify_plan(&plan).is_ok(),
                valid == "accepted",
                "{name}={text:?}"
            );
        }
    }
    for (name, valid) in [
        ("aria-hidden", true),
        ("aria-label", false),
        ("fill", false),
    ] {
        plan.constants.truncate(constant.0 as usize);
        plan.constants.push(Constant::Value {
            ty: BOOL,
            value: Literal::Bool { value: true },
        });
        let mut svg = element("svg", vec![]);
        let TemplateNode::Element { attributes, .. } = &mut svg else {
            unreachable!()
        };
        attributes.insert(name.into(), Attribute::Constant { value: constant });
        plan.templates.get_mut(&TEMPLATE).unwrap().root = svg;
        assert_eq!(verify_plan(&plan).is_ok(), valid, "{name}");
    }
}

#[test]
fn drawings_take_checked_holes_regions_and_lists() {
    const ARM: TemplateId = TemplateId(9001);
    const NESTED: TemplateId = TemplateId(9002);
    let element = |name: &str, children| TemplateNode::Element {
        tag: name.into(),
        attributes: PlanTable::new(),
        events: PlanTable::new(),
        children,
    };
    let mut plan = query_fixture();
    plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
    let maybe = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Optional { value: INT });
    for (id, ty, optional) in [(1, STRING, false), (2, INT, true)] {
        let ty = FieldType {
            optional,
            ..field(ty)
        };
        let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
            unreachable!()
        };
        fields.insert(FieldId(id), ty.clone());
        let relation = plan.relations.get_mut(&RELATION).unwrap();
        let mut column = relation.fields[&FIELD].clone();
        column.ty = ty;
        column.default = None;
        relation.fields.insert(FieldId(id), column);
    }
    let hole = HoleId(0);
    let holes = |field, ty, sink| {
        let field = FieldId(field);
        PlanTable::from([(hole, Hole { field, ty, sink })])
    };
    let attribute = |name: &str| {
        let mut shape = element("path", vec![]);
        let TemplateNode::Element { attributes, .. } = &mut shape else {
            unreachable!()
        };
        attributes.insert(name.into(), Attribute::Hole { hole });
        shape
    };
    for (name, sink, valid) in [
        ("d", SinkClass::Attribute, true),
        ("fill", SinkClass::Attribute, true),
        ("aria-label", SinkClass::Attribute, true),
        ("role", SinkClass::Attribute, false),
        ("style", SinkClass::Attribute, false),
        ("href", SinkClass::Attribute, false),
        ("transform", SinkClass::Attribute, true),
        ("fill-rule", SinkClass::Attribute, false),
        ("class", SinkClass::Attribute, false),
        ("fill", SinkClass::Style, false),
        ("fill", SinkClass::Text, false),
        ("fill", SinkClass::Url, false),
    ] {
        let template = plan.templates.get_mut(&TEMPLATE).unwrap();
        template.holes = holes(1, STRING, sink.clone());
        template.root = element("svg", vec![attribute(name)]);
        assert_eq!(verify_plan(&plan).is_ok(), valid, "{name} {sink:?}");
    }

    // One hole cannot fill both a style and a drawing.
    let mut styled = element("p", vec![]);
    let TemplateNode::Element { attributes, .. } = &mut styled else {
        unreachable!()
    };
    attributes.insert("style".into(), Attribute::Hole { hole });
    plan.templates.get_mut(&TEMPLATE).unwrap().holes = holes(1, STRING, SinkClass::Attribute);
    for shared in [false, true] {
        let mut children = vec![styled.clone()];
        if shared {
            children.push(element("svg", vec![attribute("fill")]));
        }
        plan.templates.get_mut(&TEMPLATE).unwrap().root = element("div", children);
        assert_eq!(verify_plan(&plan).is_ok(), !shared, "{shared}");
    }

    // The template of a region is checked as a part of the drawing around it,
    // also through a region of its own.
    let holes = holes(2, maybe, SinkClass::Text);
    plan.templates.get_mut(&TEMPLATE).unwrap().holes = holes.clone();
    let region = |arm| TemplateNode::Region {
        selector: hole,
        arms: Default::default(),
        default: Some(arm),
    };
    let view = plan.templates[&TEMPLATE].view;
    for (outer, middle, inner, valid) in [
        ("svg", "g", "path", true),
        ("div", "p", "b", true),
        ("svg", "g", "b", false),
        ("svg", "p", "path", false),
        ("div", "p", "path", false),
        ("div", "g", "path", false),
        ("div", "svg", "path", true),
    ] {
        let mut plan = plan.clone();
        for (id, root) in [
            (NESTED, element(inner, vec![])),
            (ARM, element(middle, vec![region(NESTED)])),
        ] {
            let holes = holes.clone();
            plan.templates.insert(id, TemplateDef { view, root, holes });
        }
        plan.templates.get_mut(&TEMPLATE).unwrap().root = element(outer, vec![region(ARM)]);
        assert_eq!(
            verify_plan(&plan).is_ok(),
            valid,
            "{outer} {middle} {inner}"
        );
        // A template that is empty in both places still has one namespace.
        plan.templates.get_mut(&TEMPLATE).unwrap().root =
            element("div", vec![element("svg", vec![region(ARM)]), region(ARM)]);
        assert!(verify_plan(&plan).is_err(), "{outer} {middle} {inner}");
    }
}

#[test]
fn constant_attributes_obey_the_destination_and_value_grammar() {
    for (tag, name, text, valid) in [
        ("button", "onClick", "x", false),
        ("img", "ONERROR", "x", false),
        ("p", "innerHTML", "x", false),
        ("p", "outerHTML", "x", false),
        ("div", "srcdoc", "x", false),
        ("input", "formaction", "https://example.org", false),
        ("form", "action", "/submit", false),
        ("img", "srcset", "x", false),
        ("a", "href", "javascript:x", false),
        ("img", "SrC", "data:text/html,x", false),
        ("section", "style", "background-image:url(x)", false),
        ("section", "STYLE", "color:expression(x)", false),
        ("section", "style", "position:fixed", false),
        ("section", "style", "color:red;display:flex", true),
        ("a", "href", "https://example.org", false),
        ("a", "href", "/relative", false),
        ("img", "alt", "value", true),
        ("p", "aria-describedby", "hint", true),
        ("p", "aria-owns", "x", false),
        ("p", "ARIA-FlowTo", "x", false),
        ("p", "aria-activedescendant", "x", false),
        ("div", "aria-modal", "true", false),
    ] {
        let mut plan = query_fixture();
        let id = ConstantId(plan.constants.len() as u32);
        plan.constants.push(Constant::Value {
            ty: STRING,
            value: Literal::String { value: text.into() },
        });
        plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
        plan.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Element {
            tag: tag.into(),
            children: vec![],
            events: PlanTable::new(),
            attributes: [(name.into(), Attribute::Constant { value: id })].into(),
        };
        assert_eq!(verify_plan(&plan).is_ok(), valid, "{tag} {name} {text}");
    }
}

/// The server runs the handler that receives an answer without the session that
/// made the request. So a new plan may not let this handler do anything. A space
/// that has such a plan still opens.
#[test]
fn a_new_plan_has_no_receiver_with_state_or_effects() {
    let idle = fixture();
    assert_eq!(verify_plan(&idle).unwrap().admit_new(), Ok(()));
    let mut writes = idle.clone();
    let receiver = writes.handlers.get_mut(&RECEIVE).unwrap();
    receiver.effects.creates.insert(RELATION);
    let mut binds = idle.clone();
    binds.effects.get_mut(&EFFECT).unwrap().receiver = HANDLE;
    assert_eq!(binds.handlers[&HANDLE].effects, Default::default());
    for plan in [writes, binds] {
        let stored = verify_plan(&plan).unwrap();
        assert_eq!(stored.admit_new(), Err(InvalidBinding));
    }
}

/// Whether a space takes this plan as a new one.
fn admits_new(plan: &ExecutablePlan) -> bool {
    verify_plan(plan).is_ok_and(|plan| plan.admit_new().is_ok())
}

/// Replaces the root template with one node whose attributes are string constants.
fn plan_with_constants(
    names: &[&str],
    node: impl FnOnce(PlanTable<Text, Attribute>) -> TemplateNode,
) -> ExecutablePlan {
    let mut plan = query_fixture();
    let value = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: STRING,
        value: Literal::String { value: "x".into() },
    });
    plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
    let attributes = names
        .iter()
        .map(|name| (Text::from(*name), Attribute::Constant { value }))
        .collect::<Vec<_>>();
    plan.templates.get_mut(&TEMPLATE).unwrap().root = node(PlanTable::from_iter(attributes));
    plan
}

#[test]
fn t_client_39_elements_take_only_the_attributes_listed_for_them() {
    for (tag, name, valid) in [
        ("button", "popover", false),
        ("button", "popovertarget", false),
        ("button", "popoverTargetAction", false),
        ("button", "command", false),
        ("button", "commandfor", false),
        ("button", "interestfor", false),
        ("button", "formtarget", false),
        ("button", "autofocus", false),
        ("div", "popover", false),
        ("div", "inert", false),
        ("div", "contenteditable", false),
        ("div", "accesskey", false),
        ("div", "nonce", false),
        ("div", "value", false),
        ("area", "href", false),
        ("area", "target", false),
        ("img", "referrerpolicy", false),
        ("img", "usemap", false),
        ("img", "crossorigin", false),
        ("video", "poster", false),
        ("video", "autoplay", false),
        ("source", "src", false),
        ("input", "src", false),
        ("img", "src", false),
        ("audio", "src", false),
        ("video", "src", false),
        ("template", "shadowrootmode", false),
        ("div", "class", true),
        ("div", "CLASS", true),
        ("div", "id", true),
        ("div", "slot", true),
        ("div", "aria-label", true),
        ("div", "aria-owns", false),
        ("div", "data-from", true),
        ("div", "lang", true),
        ("input", "dir", true),
        ("button", "type", true),
        ("button", "disabled", true),
        ("input", "placeholder", true),
        ("select", "name", true),
        ("textarea", "rows", true),
        ("progress", "max", true),
        ("time", "dateTime", true),
        ("video", "controls", true),
    ] {
        let plan = plan_with_constants(&[name], |attributes| TemplateNode::Element {
            tag: tag.into(),
            children: vec![],
            events: PlanTable::new(),
            attributes,
        });
        assert_eq!(admits_new(&plan), valid, "{tag} {name}");
    }
}

/// The host draws a field for the address of a picture, and requests what the
/// person puts in it. A plan names no part of that field, also a stored one.
#[test]
fn t_client_26_a_plan_cannot_set_the_address_field_of_a_file_picker() {
    for (name, valid) in [
        ("address", false),
        ("value", false),
        ("addPicture", false),
        ("add-picture", false),
        ("transfer", false),
        ("downloadUrl", false),
        ("name", true),
        ("aria-label", true),
    ] {
        let plan = plan_with_constants(&[name], |properties| TemplateNode::Component {
            component: "cf-file".into(),
            children: vec![],
            events: PlanTable::new(),
            properties,
        });
        assert_eq!(admits_new(&plan), valid, "{name}");
        assert_eq!(verify_plan(&plan).is_ok(), valid, "{name}");
    }
}

#[test]
fn an_author_uses_a_different_hole_from_a_displayed_value() {
    let hole = HoleId(0);
    let component = |tag: &str, id| TemplateNode::Component {
        component: tag.into(),
        children: vec![],
        events: PlanTable::new(),
        properties: [(Text::from("value"), Attribute::Hole { hole: id })].into(),
    };
    let mut plan = plan_with_constants(&[], |_| component("cf-author", hole));
    let slot = Hole {
        field: FIELD,
        ty: INT,
        sink: SinkClass::ComponentProperty {
            property: "value".into(),
        },
    };
    let template = plan.templates.get_mut(&TEMPLATE).unwrap();
    template.holes.insert(hole, slot.clone());
    template.root = TemplateNode::Fragment {
        children: vec![component("cf-author", hole), component("cf-input", hole)],
    };
    assert!(matches!(verify_plan(&plan), Err(InvalidTemplate)));
    let template = plan.templates.get_mut(&TEMPLATE).unwrap();
    let second = HoleId(1);
    template.holes.insert(second, slot);
    template.root = TemplateNode::Fragment {
        children: vec![component("cf-author", hole), component("cf-input", second)],
    };
    verify_plan(&plan).unwrap().admit_new().unwrap();
    let template = plan.templates.get_mut(&TEMPLATE).unwrap();
    let TemplateNode::Fragment { children } = &mut template.root else {
        unreachable!()
    };
    let TemplateNode::Component { properties, .. } = &mut children[0] else {
        unreachable!()
    };
    properties.insert("author".into(), Attribute::Hole { hole: second });
    assert!(matches!(verify_plan(&plan), Err(InvalidTemplate)));
}

/// A space verifies its stored plans whenever it opens, so a plan from an
/// earlier compiler must verify even where a new one is refused.
#[test]
fn a_stored_plan_verifies_with_attributes_that_a_new_plan_may_not_set() {
    for (tag, name) in [
        ("button", "popover"),
        ("div", "contenteditable"),
        ("img", "loading"),
        ("ol", "start"),
    ] {
        let plan = plan_with_constants(&[name], |attributes| TemplateNode::Element {
            tag: tag.into(),
            children: vec![],
            events: PlanTable::new(),
            attributes,
        });
        let stored = verify_plan(&plan).unwrap();
        assert_eq!(stored.admit_new(), Err(InvalidTemplate), "{tag} {name}");
    }

    let hole = HoleId(0);
    // Components and properties that no client draws.
    for (tag, bound, new) in [
        ("cf-link-preview", &["url"][..], false),
        ("cf-link-preview", &[][..], false),
        (
            "cf-cfc-authorship",
            &["value", "author", "avatar"][..],
            false,
        ),
        ("cf-cfc-authorship", &["value", "author"][..], false),
    ] {
        let mut plan = plan_with_constants(&[], |_| TemplateNode::Component {
            component: tag.into(),
            children: vec![],
            events: PlanTable::new(),
            properties: PlanTable::from_iter(
                bound
                    .iter()
                    .zip(0..)
                    .map(|(name, id)| (Text::from(*name), Attribute::Hole { hole: HoleId(id) })),
            ),
        });
        let holes = &mut plan.templates.get_mut(&TEMPLATE).unwrap().holes;
        for (name, id) in bound.iter().zip(0..) {
            let sink = SinkClass::ComponentProperty {
                property: (*name).into(),
            };
            let field = FIELD;
            holes.insert(
                HoleId(id),
                Hole {
                    field,
                    ty: INT,
                    sink,
                },
            );
        }
        let stored = verify_plan(&plan).unwrap();
        assert_eq!(stored.admit_new().is_ok(), new, "{tag} {bound:?}");
    }

    let source = [(Text::from("src"), Attribute::Hole { hole })];
    for component in [false, true] {
        for (file, sink, stored, new) in [
            (false, SinkClass::Url, true, false),
            (true, SinkClass::Url, true, false),
            (true, SinkClass::BlobSource, !component, !component),
            (false, SinkClass::BlobSource, false, false),
        ] {
            let mut plan = plan_with_constants(&[], |_| {
                let attributes = PlanTable::from_iter(source.clone());
                if component {
                    TemplateNode::Component {
                        component: "cf-avatar".into(),
                        children: vec![],
                        events: PlanTable::new(),
                        properties: attributes,
                    }
                } else {
                    TemplateNode::Element {
                        tag: "img".into(),
                        children: vec![],
                        events: PlanTable::new(),
                        attributes,
                    }
                }
            });
            let (field, ty) = if file {
                optional_file(&mut plan)
            } else {
                (FIELD, INT)
            };
            let holes = &mut plan.templates.get_mut(&TEMPLATE).unwrap().holes;
            holes.insert(hole, Hole { field, ty, sink });
            let case = format!("component {component}, file {file}");
            assert_eq!(verify_plan(&plan).is_ok(), stored, "{case}");
            assert_eq!(admits_new(&plan), new, "{case}");
        }
    }
}

/// Adds an optional file to the fixture's row, as the Profile page stores its picture.
fn optional_file(plan: &mut ExecutablePlan) -> (FieldId, TypeId) {
    let id = FieldId(1);
    let value = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Blob);
    let ty = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Optional { value });
    let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.insert(id, field(ty));
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    let mut definition = relation.fields[&FIELD].clone();
    definition.ty = field(ty);
    definition.default = None;
    relation.fields.insert(id, definition);
    (id, ty)
}

#[test]
fn attribute_holes_on_components_take_only_the_common_attributes() {
    for (name, valid) in [
        ("popover", false),
        ("commandfor", false),
        ("color", false),
        ("href", false),
        ("background", false),
        ("src", false),
        ("lang", false),
        ("aria-owns", false),
        ("class", true),
        ("aria-label", true),
        ("data-from", true),
    ] {
        let hole = HoleId(0);
        let sink = match name {
            "src" | "href" | "background" => SinkClass::Url,
            _ => SinkClass::Attribute,
        };
        let mut plan = plan_with_constants(&[], |_| TemplateNode::Component {
            component: "cf-button".into(),
            children: vec![],
            events: PlanTable::new(),
            properties: [(name.into(), Attribute::Hole { hole })].into(),
        });
        plan.templates.get_mut(&TEMPLATE).unwrap().holes.insert(
            hole,
            Hole {
                field: FIELD,
                ty: INT,
                sink,
            },
        );
        assert_eq!(admits_new(&plan), valid, "{name}");
    }
}

#[test]
fn static_component_properties_check_styles_and_guest_capabilities() {
    for (tag, name, text, valid) in [
        ("cf-iframe", "script", "x", false),
        ("cf-iframe", "srcdoc", "x", false),
        ("cf-input", "oninput", "x", false),
        ("cf-card", "style", "color:red", true),
        ("cf-card", "style", "background:url(x)", false),
    ] {
        let mut plan = query_fixture();
        let id = ConstantId(plan.constants.len() as u32);
        plan.constants.push(Constant::Value {
            ty: STRING,
            value: Literal::String { value: text.into() },
        });
        plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
        plan.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Component {
            component: tag.into(),
            children: vec![],
            events: PlanTable::new(),
            properties: [(name.into(), Attribute::Constant { value: id })].into(),
        };
        assert_eq!(verify_plan(&plan).is_ok(), valid, "{tag} {name} {text}");
    }
}

#[test]
fn concat_takes_an_optional_element_but_no_optional_list() {
    for (nested, valid) in [(false, true), (true, false)] {
        let mut plan = fixture();
        let mut ty = |def| {
            plan.types.push(def);
            TypeId(plan.types.len() as u32 - 1)
        };
        let value = if nested {
            ty(TypeDef::Array { element: NUMBER })
        } else {
            NUMBER
        };
        let optional = ty(TypeDef::Optional { value });
        let list = ty(TypeDef::Array { element: optional });
        let body = &mut plan.functions[2].body;
        let first = (body.parameters.len() + body.instructions.len()) as u32;
        body.instructions
            .push(instruction(Some(optional), Operation::OptionalNone));
        let elements = vec![ValueId(first)];
        body.instructions
            .push(instruction(Some(list), Operation::ArrayNew { elements }));
        body.instructions.push(instruction(
            Some(list),
            Operation::Library {
                op: LibraryOpId(BootstrapLibraryOp::ArrayConcat as u32),
                arguments: vec![ValueId(first + 1), ValueId(first)],
                regex: None,
            },
        ));
        assert_eq!(verify_plan(&plan).err(), (!valid).then_some(OperandType));
    }
}

#[test]
fn t_lang_3_verifies_unicode_sets_and_only_numeric_predicates() {
    use BootstrapLibraryOp::*;
    let mut plan = fixture();
    plan.constants[1] = Constant::RegexSets {
        source: r"^\p{RGI_Emoji}$".into(),
        global: false,
        ignore_case: false,
        multiline: false,
        dot_all: false,
    };
    let optional = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Optional { value: NUMBER });
    let body = &mut plan.functions[2].body;
    body.instructions
        .push(instruction(Some(optional), Operation::OptionalNone));
    for op in [
        NumberIsFinite,
        NumberIsInteger,
        NumberIsNaN,
        NumberIsSafeInteger,
    ] {
        body.instructions.push(instruction(
            Some(BOOL),
            Operation::Library {
                op: LibraryOpId(op as u32),
                arguments: vec![ValueId(0)],
                regex: None,
            },
        ));
    }
    verify_plan(&plan).unwrap();
    mutation(&plan, OperandType, |p| {
        p.types[optional.0 as usize] = TypeDef::Optional { value: INT }
    });
    mutation(
        &plan,
        InvalidRegExp(ConstantId(1), commonfabric_core_oplib::Fault::Syntax),
        |p| {
            if let Constant::RegexSets { source, .. } = &mut p.constants[1] {
                *source = r"\P{RGI_Emoji}".into()
            }
        },
    );
}

#[test]
fn instance_spread_requires_an_installed_instance_input() {
    let mut plan = fixture();
    let interface = InterfaceId(7);
    plan.interface.requires.insert(
        interface,
        MinimumInterface {
            inputs: Default::default(),
            outputs: Default::default(),
            queries: Default::default(),
            verbs: Default::default(),
            allow_skip: false,
        },
    );
    let ty = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Reference {
        kind: RefKind::Instance { interface },
    });
    let input = InputId(22);
    plan.inputs.insert(
        input,
        InputDef {
            ty,
            kind: InputKind::Reference {
                reads: Default::default(),
                writes: Default::default(),
            },
            wish: None,
            scope: None,
            default: None,
            requires_integrity: None,
        },
    );
    plan.interface.delegate = Some(input);
    mutation(&plan, InvalidBinding, |p| {
        p.inputs.get_mut(&input).unwrap().wish = Some(WishSpec {
            source: WishSource::Space,
            name: "page".into(),
        });
    });
    mutation(&plan, InvalidBinding, |p| {
        p.inputs.get_mut(&input).unwrap().ty = ROW_REF;
    });
    mutation(&plan, InvalidBinding, |p| {
        let contract = p.interface.requires.remove(&interface).unwrap();
        p.interface.provides.insert(interface, contract);
    });
}

#[test]
fn instance_ref_exports_match_structurally_across_interface_ids() {
    let add_contract = |plan: &mut ExecutablePlan,
                        iface: InterfaceId,
                        field: ExportFieldId,
                        name: &str,
                        ty: TypeId| {
        plan.interface.requires.insert(
            iface,
            MinimumInterface {
                inputs: PlanTable::new(),
                outputs: PlanTable::from([(
                    field,
                    ContractField {
                        name: ExportName {
                            current: name.into(),
                            former: BTreeSet::new(),
                        },
                        ty: FieldType {
                            ty,
                            optional: true,
                            requires_integrity: None,
                        },
                    },
                )]),
                queries: PlanTable::new(),
                verbs: PlanTable::new(),
                allow_skip: false,
            },
        );
        let id = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Reference {
            kind: RefKind::Instance { interface: iface },
        });
        id
    };
    let mut consumer = fixture();
    let mut provider = fixture();
    let local_ty = add_contract(
        &mut consumer,
        InterfaceId(1),
        ExportFieldId(1),
        "profile",
        STRING,
    );
    let remote_ty = add_contract(
        &mut provider,
        InterfaceId(7),
        ExportFieldId(9),
        "profile",
        STRING,
    );
    let local_opt = TypeId(consumer.types.len() as u32);
    consumer.types.push(TypeDef::Optional { value: local_ty });
    let remote_opt = TypeId(provider.types.len() as u32);
    provider.types.push(TypeDef::Optional { value: remote_ty });

    let consumer_verified = verify_plan(&consumer).unwrap();
    let provider_verified = verify_plan(&provider).unwrap();
    assert!(consumer_verified.accepts_export(local_ty, &provider_verified, remote_ty));
    assert!(consumer_verified.accepts_export(local_opt, &provider_verified, remote_opt));

    // A differently typed or missing field on the remote contract must fail.
    let mut wrong_type = fixture();
    let wrong_ty = add_contract(
        &mut wrong_type,
        InterfaceId(7),
        ExportFieldId(9),
        "profile",
        NUMBER,
    );
    let wrong_verified = verify_plan(&wrong_type).unwrap();
    assert!(!consumer_verified.accepts_export(local_ty, &wrong_verified, wrong_ty));

    let mut empty = fixture();
    empty.interface.requires.insert(
        InterfaceId(7),
        MinimumInterface {
            inputs: PlanTable::new(),
            outputs: PlanTable::new(),
            queries: PlanTable::new(),
            verbs: PlanTable::new(),
            allow_skip: false,
        },
    );
    let empty_ty = TypeId(empty.types.len() as u32);
    empty.types.push(TypeDef::Reference {
        kind: RefKind::Instance {
            interface: InterfaceId(7),
        },
    });
    let empty_verified = verify_plan(&empty).unwrap();
    assert!(!consumer_verified.accepts_export(local_ty, &empty_verified, empty_ty));

    // A contract declared under `provides` is also matched structurally across IDs.
    let mut provided_consumer = fixture();
    provided_consumer.interface.provides.insert(
        InterfaceId(3),
        MinimumInterface {
            inputs: PlanTable::new(),
            outputs: PlanTable::from([(
                ExportFieldId(2),
                ContractField {
                    name: ExportName {
                        current: "profile".into(),
                        former: BTreeSet::new(),
                    },
                    ty: FieldType {
                        ty: STRING,
                        optional: true,
                        requires_integrity: None,
                    },
                },
            )]),
            queries: PlanTable::new(),
            verbs: PlanTable::new(),
            allow_skip: false,
        },
    );
    let provided_local = TypeId(provided_consumer.types.len() as u32);
    provided_consumer.types.push(TypeDef::Reference {
        kind: RefKind::Instance {
            interface: InterfaceId(3),
        },
    });
    let provided_verified = verify_plan(&provided_consumer).unwrap();
    assert!(provided_verified.accepts_export(provided_local, &provider_verified, remote_ty));
    assert!(!provided_verified.accepts_export(provided_local, &wrong_verified, wrong_ty));

    // A field with an integrity policy matches only when the remote policy agrees.
    let policy = PolicyDef {
        confidentiality: Confidentiality {
            clauses: PlanKeys::new(),
        },
        integrity: IntegrityExpr::Atom {
            atom: PolicyAtom {
                kind: atom_kind::AUTHORED_BY,
                parameters: vec![AtomParameter::Context {
                    value: ContextValue::Principal,
                }],
                guards: PlanTable::new(),
                evidence: PlanTable::new(),
            },
        },
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    };
    let mut certified_consumer = fixture();
    certified_consumer
        .policies
        .insert(PolicyId(1), policy.clone());
    let certified_local = add_contract(
        &mut certified_consumer,
        InterfaceId(1),
        ExportFieldId(1),
        "profile",
        STRING,
    );
    certified_consumer
        .interface
        .requires
        .get_mut(&InterfaceId(1))
        .unwrap()
        .outputs
        .get_mut(&ExportFieldId(1))
        .unwrap()
        .ty
        .requires_integrity = Some(PolicyId(1));
    let certified_consumer_verified = verify_plan(&certified_consumer).unwrap();
    assert!(!certified_consumer_verified.accepts_export(
        certified_local,
        &provider_verified,
        remote_ty
    ));

    let mut certified_provider = fixture();
    certified_provider.policies.insert(PolicyId(9), policy);
    let certified_remote = add_contract(
        &mut certified_provider,
        InterfaceId(7),
        ExportFieldId(9),
        "profile",
        STRING,
    );
    certified_provider
        .interface
        .requires
        .get_mut(&InterfaceId(7))
        .unwrap()
        .outputs
        .get_mut(&ExportFieldId(9))
        .unwrap()
        .ty
        .requires_integrity = Some(PolicyId(9));
    let certified_provider_verified = verify_plan(&certified_provider).unwrap();
    assert!(certified_consumer_verified.accepts_export(
        certified_local,
        &certified_provider_verified,
        certified_remote
    ));
}

/// Whoever has a reference to a pattern supplies its inputs, and whoever calls a
/// verb supplies its event.
#[test]
fn what_a_reader_supplies_is_compared_the_other_way_round() {
    let name = |name: &str| ExportName {
        current: name.into(),
        former: BTreeSet::new(),
    };
    let contract = || MinimumInterface {
        inputs: PlanTable::new(),
        outputs: PlanTable::new(),
        queries: PlanTable::new(),
        verbs: PlanTable::new(),
        allow_skip: false,
    };
    // A pattern that takes a card with these fields, and perhaps a note. Another
    // instance has a verb with such a card in its event.
    let plan = |fields: &[&str], note: Option<bool>| {
        let mut plan = fixture();
        let member = |field: &str, ty, optional| ContractField {
            name: name(field),
            ty: FieldType {
                ty,
                optional,
                requires_integrity: None,
            },
        };
        let mut add = |def| {
            plan.types.push(def);
            TypeId(plan.types.len() as u32 - 1)
        };
        let card = add(TypeDef::Reference {
            kind: RefKind::Instance {
                interface: InterfaceId(1),
            },
        });
        let kind = add(TypeDef::Reference {
            kind: RefKind::PatternRef {
                interface: InterfaceId(2),
            },
        });
        let peer = add(TypeDef::Reference {
            kind: RefKind::Instance {
                interface: InterfaceId(3),
            },
        });
        let event = add(TypeDef::Row {
            fields: [(FieldId(1), field(card))].into(),
        });
        let signature = add(TypeDef::Signature {
            parameters: vec![card],
            result: STRING,
        });
        let text = add(TypeDef::Optional { value: STRING });
        let mut shown = contract();
        for (id, field) in (1..).zip(fields) {
            let id = ExportFieldId(id);
            shown.outputs.insert(id, member(field, STRING, false));
        }
        let mut pattern = contract();
        pattern
            .inputs
            .insert(ExportFieldId(11), member("card", card, false));
        if let Some(optional) = note {
            // The compiler states an optional input in the type.
            let note = member("note", if optional { text } else { STRING }, false);
            pattern.inputs.insert(ExportFieldId(12), note);
        }
        let mut called = contract();
        called.verbs.insert(
            VerbId(21),
            ContractVerb {
                name: name("keep"),
                argument_row_type: event,
                result: STRING,
                caller_requirements: None,
            },
        );
        for (id, contract) in (1..).zip([shown, pattern, called]) {
            plan.interface.requires.insert(InterfaceId(id), contract);
        }
        (plan, card, kind, peer, event, signature)
    };
    let (reader, card, kind, peer, event, signature) = plan(&["title", "more"], None);
    let reader = verify_plan(&reader).unwrap();
    for (fields, note, gives, takes_card) in [
        (&["title", "more"][..], None, true, true),
        (&["title"], None, false, true),
        (&["title", "more", "date"], None, true, false),
        (&["title"], Some(true), false, true),
        (&["title"], Some(false), false, true),
        (&["title", "more", "date"], Some(true), true, false),
    ] {
        let (other, ..) = plan(fields, note);
        let other = verify_plan(&other).unwrap();
        let accepts = |ty| reader.accepts_export(ty, &other, ty);
        assert_eq!(accepts(card), gives, "{fields:?}");
        // Only the pattern asks for a note. The reader can omit an optional one.
        let takes_pattern = takes_card && note != Some(false);
        assert_eq!(accepts(kind), takes_pattern, "{fields:?} {note:?}");
        assert_eq!(accepts(peer), takes_card, "{fields:?}");
        assert_eq!(accepts(signature), takes_card, "{fields:?}");

        // A captured event keeps its card when the contract changes. A pattern
        // cannot replace the card, and the event still needs the same fields.
        assert!(reader.keeps_stored(event, &other, event));
        assert!(reader.keeps_stored(kind, &other, kind));
        assert!(!reader.keeps_stored(card, &other, kind));
        assert!(!reader.keeps_stored(event, &other, ROW));
        // A verb can be sent any instance, and a pattern whose inputs it can name.
        let takes = |ty| reader.accepts_argument(ty, &other, ty);
        assert!(takes(card) && takes(peer), "{fields:?}");
        assert_eq!(takes(kind), note != Some(false), "{fields:?} {note:?}");
    }
}

#[test]
fn each_case_of_a_tagged_shape_is_charged_for_the_tag() {
    let mut plan = fixture();
    let first = plan.types.len() as u32;
    let case = TypeId(first);
    plan.types.push(TypeDef::Record {
        fields: [(0, field(STRING))].into(),
    });
    plan.types.push(TypeDef::Union {
        cases: (0..100).map(|id| (id, case)).collect(),
    });
    let base = plan.constants.len() as u32;
    // The limit on the work of one plan is 1,048,576 units.
    for (length, result) in [(10_000, Ok(())), (100_000, Err(SizeLimit))] {
        let tag = Text::from("t".repeat(length).as_str());
        plan.constants.truncate(base as usize);
        plan.constants.extend([
            Constant::Json {
                ty: STRING,
                shape: JsonShape::Literals {
                    values: vec![Literal::String { value: "a".into() }],
                },
            },
            Constant::Json {
                ty: case,
                shape: JsonShape::Record {
                    fields: vec![JsonField {
                        name: tag.clone(),
                        shape: ConstantId(base),
                    }],
                },
            },
            Constant::Json {
                ty: TypeId(first + 1),
                shape: JsonShape::Tagged {
                    tag,
                    cases: vec![ConstantId(base + 1); 100],
                },
            },
        ]);
        assert_eq!(verify_plan(&plan).map(|_| ()), result);
    }
}

#[test]
fn a_json_shape_describes_exactly_the_type_it_names() {
    let mut plan = fixture();
    let mut ty = |def| {
        plan.types.push(def);
        TypeId(plan.types.len() as u32 - 1)
    };
    let list = ty(TypeDef::Array { element: STRING });
    let optional = |ty| FieldType {
        optional: true,
        ..field(ty)
    };
    let record = ty(TypeDef::Record {
        fields: PlanTable::from([(0, field(list)), (1, optional(NUMBER))]),
    });
    let pair = ty(TypeDef::Record {
        fields: PlanTable::from([(0, field(STRING)), (1, field(NUMBER))]),
    });
    let either = ty(TypeDef::Union {
        cases: PlanTable::from([(0, STRING), (1, NUMBER)]),
    });
    let case = ty(TypeDef::Record {
        fields: PlanTable::from([(0, field(STRING))]),
    });
    let tagged = ty(TypeDef::Union {
        cases: PlanTable::from([(0, case), (1, case)]),
    });
    let tag = |value: &str| JsonShape::Literals {
        values: vec![Literal::String {
            value: value.into(),
        }],
    };
    let base = plan.constants.len() as u32;
    let shape = |offset| ConstantId(base + offset);
    let named = |name: &str, offset| JsonField {
        name: name.into(),
        shape: shape(offset),
    };
    let one_field = |offset| JsonShape::Record {
        fields: vec![named("a", offset)],
    };
    plan.constants.extend(
        [
            (STRING, JsonShape::Scalar),
            (
                NUMBER,
                JsonShape::Literals {
                    values: vec![Literal::Number {
                        value: Number::new(1.0),
                    }],
                },
            ),
            (list, JsonShape::Array { element: shape(0) }),
            (
                record,
                JsonShape::Record {
                    fields: vec![named("a", 2), named("b", 1)],
                },
            ),
            (
                pair,
                JsonShape::Tuple {
                    elements: vec![shape(0), shape(1)],
                },
            ),
            (
                either,
                JsonShape::Union {
                    cases: vec![shape(0), shape(1)],
                },
            ),
            // Shape 8 names one record twice, so its cases have the same tag.
            (STRING, tag("x")),
            (case, one_field(6)),
            (
                tagged,
                JsonShape::Tagged {
                    tag: "a".into(),
                    cases: vec![shape(7), shape(7)],
                },
            ),
        ]
        .map(|(ty, shape)| Constant::Json { ty, shape }),
    );
    let text = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: STRING,
        value: Literal::String { value: "{}".into() },
    });
    let call = |op, argument, regex| Operation::Library {
        op,
        arguments: vec![ValueId(argument)],
        regex,
    };
    plan.functions[2].body.instructions = vec![
        instruction(Some(STRING), Operation::Constant { constant: text }),
        instruction(
            Some(record),
            call(LibraryOpId::JSON_PARSE, 0, Some(shape(3))),
        ),
        instruction(
            Some(STRING),
            call(LibraryOpId::JSON_STRINGIFY, 1, Some(shape(3))),
        ),
    ];
    let set = |plan: &mut ExecutablePlan, offset, value| {
        let Constant::Json { shape: target, .. } = &mut plan.constants[shape(offset).0 as usize]
        else {
            unreachable!()
        };
        *target = value;
    };
    for (offset, wrong) in [
        // The type has another form.
        (0, JsonShape::Array { element: shape(0) }),
        (1, JsonShape::Literals { values: vec![] }),
        (
            1,
            JsonShape::Literals {
                values: vec![Literal::Bool { value: true }],
            },
        ),
        // A shape can name only an earlier shape of the child's own type.
        (2, JsonShape::Array { element: shape(1) }),
        (2, JsonShape::Array { element: shape(2) }),
        (2, JsonShape::Array { element: text }),
        (
            2,
            JsonShape::Array {
                element: ConstantId(u32::MAX),
            },
        ),
        // Names are distinct and in order, one for each slot.
        (
            3,
            JsonShape::Record {
                fields: vec![named("b", 2), named("a", 1)],
            },
        ),
        (
            3,
            JsonShape::Record {
                fields: vec![named("a", 2), named("a", 1)],
            },
        ),
        (
            3,
            JsonShape::Record {
                fields: vec![named("a", 2)],
            },
        ),
        // An array has no place for an absent element.
        (
            3,
            JsonShape::Tuple {
                elements: vec![shape(2), shape(1)],
            },
        ),
        (
            4,
            JsonShape::Tuple {
                elements: vec![shape(0)],
            },
        ),
        (
            5,
            JsonShape::Union {
                cases: vec![shape(1), shape(0)],
            },
        ),
        // A union of scalars holds no record, and no other union.
        (
            8,
            JsonShape::Union {
                cases: vec![shape(7), shape(7)],
            },
        ),
        // Each case of a tagged union has the tag, with listed texts.
        (
            8,
            JsonShape::Tagged {
                tag: "b".into(),
                cases: vec![shape(7), shape(7)],
            },
        ),
        (
            8,
            JsonShape::Tagged {
                tag: "a".into(),
                cases: vec![shape(7)],
            },
        ),
        (
            5,
            JsonShape::Tagged {
                tag: "a".into(),
                cases: vec![shape(0), shape(1)],
            },
        ),
        (7, one_field(0)),
    ] {
        mutation(&plan, InvalidConstant, |plan| set(plan, offset, wrong));
    }
    let types_at = |plan: &mut ExecutablePlan, id: TypeId, def| plan.types[id.0 as usize] = def;
    for (id, def) in [
        // The slots and the tags of the type follow the order of the shape.
        (
            pair,
            TypeDef::Record {
                fields: [(0, field(STRING)), (2, field(NUMBER))].into(),
            },
        ),
        (
            either,
            TypeDef::Union {
                cases: [(0, STRING), (2, NUMBER)].into(),
            },
        ),
        (
            tagged,
            TypeDef::Union {
                cases: [(1, case), (2, case)].into(),
            },
        ),
        // The tag is always there.
        (
            case,
            TypeDef::Record {
                fields: [(0, optional(STRING))].into(),
            },
        ),
    ] {
        mutation(&plan, InvalidConstant, |plan| types_at(plan, id, def));
    }
    // A principal, a reference or a policy has no JSON form.
    for def in [
        TypeDef::Principal,
        TypeDef::Bytes,
        TypeDef::Reference {
            kind: RefKind::RowRef { row_type: ROW },
        },
    ] {
        mutation(&plan, InvalidConstant, |plan| {
            plan.types.push(def);
            plan.constants.push(Constant::Json {
                ty: TypeId(plan.types.len() as u32 - 1),
                shape: JsonShape::Scalar,
            });
        });
    }
    mutation(&plan, InvalidConstant, |plan| {
        let TypeDef::Record { fields } = &mut plan.types[pair.0 as usize] else {
            unreachable!()
        };
        fields.get_mut(&0).unwrap().requires_integrity = Some(POLICY);
    });
    let operation = |plan: &mut ExecutablePlan, index: usize, operation| {
        plan.functions[2].body.instructions[index].operation = operation;
    };
    mutation(&plan, LibraryArity(LibraryOpId::JSON_PARSE), |plan| {
        operation(plan, 1, call(LibraryOpId::JSON_PARSE, 0, None));
    });
    mutation(&plan, InvalidConstant, |plan| {
        operation(
            plan,
            1,
            call(LibraryOpId::JSON_PARSE, 0, Some(ConstantId(1))),
        );
    });
    mutation(&plan, ResultType, |plan| {
        operation(plan, 1, call(LibraryOpId::JSON_PARSE, 0, Some(shape(2))));
    });
    mutation(&plan, OperandType, |plan| {
        operation(plan, 2, call(LibraryOpId::JSON_PARSE, 1, Some(shape(0))));
    });
    mutation(&plan, OperandType, |plan| {
        operation(
            plan,
            2,
            call(LibraryOpId::JSON_STRINGIFY, 0, Some(shape(3))),
        );
    });
    mutation(&plan, ResultType, |plan| {
        plan.functions[2].body.instructions[2].result = Some(NUMBER);
    });
    // An absent value has no text.
    mutation(&plan, OperandType, |plan| {
        let ty = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Optional { value: record });
        plan.constants.push(Constant::Json {
            ty,
            shape: JsonShape::Optional { value: shape(3) },
        });
        let last = ConstantId(plan.constants.len() as u32 - 1);
        operation(plan, 1, call(LibraryOpId::JSON_PARSE, 0, Some(last)));
        plan.functions[2].body.instructions[1].result = Some(ty);
        operation(plan, 2, call(LibraryOpId::JSON_STRINGIFY, 1, Some(last)));
    });
}

#[test]
fn decode_reads_an_opaque_value_and_gives_two_records() {
    let mut plan = fixture();
    let mut ty = |def| {
        plan.types.push(def);
        TypeId(plan.types.len() as u32 - 1)
    };
    let unknown = ty(TypeDef::Opaque);
    let record = |first, second| TypeDef::Record {
        fields: [(0, field(first)), (1, field(second))].into(),
    };
    let fulfilled = ty(record(STRING, NUMBER));
    let rejected = ty(record(STRING, STRING));
    let result = ty(TypeDef::Union {
        cases: [(0, fulfilled), (1, rejected)].into(),
    });
    let base = plan.constants.len() as u32;
    let [scalar, opaque, text] = [0, 1, 2].map(|offset| ConstantId(base + offset));
    plan.constants.extend([
        Constant::Json {
            ty: NUMBER,
            shape: JsonShape::Scalar,
        },
        Constant::Json {
            ty: unknown,
            shape: JsonShape::Scalar,
        },
        Constant::Value {
            ty: STRING,
            value: Literal::String { value: "1".into() },
        },
    ]);
    let call = |op, argument, shape| Operation::Library {
        op,
        arguments: vec![ValueId(argument)],
        regex: Some(shape),
    };
    plan.functions[2].body.instructions = vec![
        instruction(Some(STRING), Operation::Constant { constant: text }),
        instruction(Some(unknown), call(LibraryOpId::JSON_PARSE, 0, opaque)),
        instruction(Some(result), call(LibraryOpId::JSON_DECODE, 1, scalar)),
    ];
    // The operand is a text and not a parsed value.
    mutation(&plan, OperandType, |plan| {
        plan.functions[2].body.instructions[2].operation =
            call(LibraryOpId::JSON_DECODE, 0, scalar);
    });
    // It can be asked for whether it is there, without a shape.
    for (regex, expected) in [(None, None), (Some(scalar), Some(OperandType))] {
        let mut plan = plan.clone();
        let asks = Operation::Library {
            op: LibraryOpId::UNAVAILABLE,
            arguments: vec![ValueId(1)],
            regex,
        };
        plan.functions[2].body.instructions[2] = instruction(Some(BOOL), asks);
        match (verify_plan(&plan), expected) {
            (result, None) => drop(result.expect("the question is valid")),
            (result, Some(expected)) => assert_rejection(result.unwrap_err(), expected),
        }
    }
    let absent = FieldType {
        optional: true,
        ..field(STRING)
    };
    mutation(&plan, ResultType, |plan| {
        plan.functions[2].body.instructions[2].result = Some(NUMBER);
    });
    for (id, def) in [
        (fulfilled, record(STRING, STRING)),
        (fulfilled, record(NUMBER, NUMBER)),
        (rejected, record(STRING, NUMBER)),
        (rejected, record(NUMBER, STRING)),
        (
            rejected,
            TypeDef::Record {
                fields: [(0, field(STRING))].into(),
            },
        ),
        (
            rejected,
            TypeDef::Record {
                fields: [(0, field(STRING)), (1, absent)].into(),
            },
        ),
        (
            result,
            TypeDef::Union {
                cases: [(0, fulfilled), (1, STRING)].into(),
            },
        ),
        (
            result,
            TypeDef::Union {
                cases: [(0, fulfilled)].into(),
            },
        ),
        (
            result,
            TypeDef::Union {
                cases: [(0, rejected), (1, fulfilled)].into(),
            },
        ),
    ] {
        mutation(&plan, ResultType, |plan| {
            plan.types[id.0 as usize] = def;
        });
    }
    // Nothing compares two unknown values, so a set has none.
    mutation(&plan, OperandType, |plan| {
        plan.types.push(TypeDef::Set { element: unknown });
    });
    // An unknown value covers every other value, so no choice contains it.
    let null = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Null);
    for (other, shape) in [
        (null, JsonShape::Nullable { value: opaque }),
        (
            NUMBER,
            JsonShape::Union {
                cases: vec![scalar, opaque],
            },
        ),
    ] {
        mutation(&plan, InvalidConstant, |plan| {
            let ty = TypeId(plan.types.len() as u32);
            plan.types.push(TypeDef::Union {
                cases: [(0, other), (1, unknown)].into(),
            });
            plan.constants.push(Constant::Json { ty, shape });
        });
    }
}

#[test]
fn decimal_operations_state_the_scale_of_their_result() {
    let mut plan = fixture();
    let mut ty = |def| {
        plan.types.push(def);
        TypeId(plan.types.len() as u32 - 1)
    };
    let cents = ty(TypeDef::Decimal { scale: 2 });
    let mills = ty(TypeDef::Decimal { scale: 3 });
    let product = ty(TypeDef::Decimal { scale: 5 });
    let signature = ty(TypeDef::Signature {
        parameters: vec![cents, mills],
        result: UNIT,
    });
    let arithmetic = |op, scale, rounding| Operation::DecimalArithmetic {
        op,
        left: ValueId(0),
        right: ValueId(1),
        scale,
        rounding,
    };
    let half = || Some(Rounding::HalfEven);
    plan.functions.push(Function {
        body: Block {
            instructions: vec![
                instruction(Some(mills), arithmetic(Arithmetic::Add, 3, None)),
                instruction(Some(product), arithmetic(Arithmetic::Multiply, 5, None)),
                instruction(Some(cents), arithmetic(Arithmetic::Divide, 2, half())),
                instruction(Some(cents), Operation::DecimalNegate { value: ValueId(0) }),
                instruction(
                    Some(BOOL),
                    Operation::DecimalCompare {
                        op: Comparison::Less,
                        left: ValueId(0),
                        right: ValueId(4),
                    },
                ),
            ],
            ..function(signature, vec![cents, mills], FunctionKind::Pure).body
        },
        ..function(signature, vec![cents, mills], FunctionKind::Pure)
    });
    let last = plan.functions.len() - 1;
    for (index, scale, wrong) in [
        (0, cents, arithmetic(Arithmetic::Add, 2, None)),
        (0, mills, arithmetic(Arithmetic::Add, 3, half())),
        (1, product, arithmetic(Arithmetic::Multiply, 5, half())),
        (2, cents, arithmetic(Arithmetic::Divide, 2, None)),
        (2, cents, arithmetic(Arithmetic::Remainder, 2, None)),
    ] {
        mutation(&plan, InvalidNumericOperation, |plan| {
            plan.functions[last].body.instructions[index] = instruction(Some(scale), wrong);
        });
    }
    mutation(&plan, ResultType, |plan| {
        plan.functions[last].body.instructions[3].result = Some(mills);
    });
}

#[test]
fn a_scalar_operation_fixes_the_types_of_its_operands_and_result() {
    let mut base = fixture();
    let mut ty = |def| {
        base.types.push(def);
        TypeId(base.types.len() as u32 - 1)
    };
    let blob = ty(TypeDef::Blob);
    let cents = ty(TypeDef::Decimal { scale: 2 });
    let maybe = ty(TypeDef::Optional { value: NUMBER });
    let either = ty(TypeDef::Union {
        cases: PlanTable::from([(0, NUMBER), (1, STRING)]),
    });
    let (left, right) = (ValueId(0), ValueId(1));
    let convert = |loss| Operation::Convert {
        from: NumericType::Number,
        to: NumericType::Decimal { scale: 2 },
        value: left,
        loss,
    };
    let round = || ConversionLoss::Round {
        rounding: Rounding::HalfEven,
    };
    // Puts one operation in a function with two parameters of one type.
    let plan = |operand, result, operation: &Operation| {
        let mut plan = base.clone();
        let signature = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Signature {
            parameters: vec![operand, operand],
            result: UNIT,
        });
        let mut body = function(signature, vec![operand, operand], FunctionKind::Pure);
        body.body.instructions = vec![instruction(Some(result), operation.clone())];
        plan.functions.push(body);
        verify_plan(&plan).map(|_| ())
    };
    for (operand, result, operation) in [
        (BOOL, BOOL, Operation::Not { value: left }),
        (BOOL, BOOL, Operation::BoolEq { left, right }),
        (NUMBER, NUMBER, Operation::NumberNegate { value: left }),
        (
            NUMBER,
            NUMBER,
            Operation::NumberArithmetic {
                op: Arithmetic::Power,
                left,
                right,
            },
        ),
        (
            NUMBER,
            BOOL,
            Operation::NumberCompare {
                op: Comparison::Less,
                left,
                right,
            },
        ),
        (INT, INT, Operation::IntNegate { value: left }),
        (maybe, BOOL, Operation::OptionalIsSome { value: left }),
        (either, INT, Operation::UnionTag { value: left }),
        (blob, STRING, Operation::BlobType { value: left }),
        (blob, NUMBER, Operation::BlobSize { value: left }),
        (blob, BOOL, Operation::BlobEq { left, right }),
        (NUMBER, cents, convert(round())),
    ] {
        assert_eq!(plan(operand, result, &operation), Ok(()), "{operation:?}");
        // No operation reads a time of day or gives one here.
        for (operand, result) in [(TIME, result), (operand, TIME)] {
            assert!(
                matches!(
                    plan(operand, result, &operation),
                    Err(OperandType | ResultType)
                ),
                "{operation:?}"
            );
        }
    }
    assert_eq!(
        plan(NUMBER, cents, &convert(ConversionLoss::Saturate)),
        Err(InvalidNumericOperation)
    );
}

#[test]
fn a_shape_and_a_constant_admit_null_only_where_json_can_hold_it() {
    let mut plan = fixture();
    let mut ty = |def| {
        plan.types.push(def);
        TypeId(plan.types.len() as u32 - 1)
    };
    let null = ty(TypeDef::Null);
    let nullable = ty(TypeDef::Union {
        cases: [(0, null), (1, STRING)].into(),
    });
    let nested = ty(TypeDef::Union {
        cases: [(0, null), (1, nullable)].into(),
    });
    let either = ty(TypeDef::Union {
        cases: [(0, NUMBER), (1, STRING)].into(),
    });
    let base = plan.constants.len() as u32;
    let admits = |offset| JsonShape::Nullable {
        value: ConstantId(base + offset),
    };
    plan.constants.extend(
        [
            (STRING, JsonShape::Scalar),
            (nullable, admits(0)),
            (NUMBER, JsonShape::Scalar),
            (null, JsonShape::Scalar),
        ]
        .map(|(ty, shape)| Constant::Json { ty, shape }),
    );
    for (ty, shape) in [
        // The type holds no null.
        (STRING, admits(0)),
        (either, admits(0)),
        // The other case has another type.
        (nullable, admits(2)),
        // A null would have two readings.
        (nested, admits(1)),
    ] {
        mutation(&plan, InvalidConstant, |plan| {
            plan.constants.push(Constant::Json { ty, shape })
        });
    }
    mutation(&plan, InvalidConstant, |plan| {
        let value = Literal::Null;
        plan.constants.push(Constant::Value { ty: STRING, value })
    });
    for (ty, value) in [
        (null, Literal::Null),
        (
            nullable,
            Literal::Union {
                tag: 0,
                payload: Box::new(Literal::Null),
            },
        ),
    ] {
        plan.constants.push(Constant::Value { ty, value });
    }
    verify_plan(&plan).unwrap();
    mutation(&plan, InvalidConstant, |plan| {
        let value = Literal::Unit;
        plan.constants.push(Constant::Value { ty: null, value })
    });
}
