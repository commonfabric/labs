//! Generated handlers exercise every instruction and exit of the full IR.

use super::*;

const DECIMAL: TypeId = TypeId(7);
const ARRAY_NUMBER: TypeId = TypeId(8);
const MAP: TypeId = TypeId(9);
const SET: TypeId = TypeId(10);
const OPTIONAL_INT: TypeId = TypeId(11);
const RECORD: TypeId = TypeId(12);
const UNION: TypeId = TypeId(13);
const ENUM: TypeId = TypeId(14);
const ENTRIES: TypeId = TypeId(15);
const ARRAY_INT: TypeId = TypeId(16);
const VECTOR: TypeId = TypeId(17);
const WRITABLE: TypeId = TypeId(18);
const COLLECTION: TypeId = TypeId(19);
const OCCURRENCE: TypeId = TypeId(20);
const OCCURRENCE_REF: TypeId = TypeId(21);
const ARRAY_OCCURRENCE: TypeId = TypeId(22);
const OPTIONAL_OCCURRENCE: TypeId = TypeId(23);
const ARRAY_ROW: TypeId = TypeId(24);
const QUERY_REF: TypeId = TypeId(25);
const OUTPUT: TypeId = TypeId(26);
const PATTERN: TypeId = TypeId(27);
const INSTANCE: TypeId = TypeId(28);
const VERB: TypeId = TypeId(29);
const AVAILABLE: TypeId = TypeId(30);
const REASON: TypeId = TypeId(31);
const TIME: TypeId = TypeId(32);
const NULL: TypeId = TypeId(33);
const OPTIONAL_NUMBER: TypeId = TypeId(37);
const VECTOR_KEYS: TypeId = TypeId(38);
const VECTOR_RANK: TypeId = TypeId(39);
const VECTOR_RANKS: TypeId = TypeId(40);
const REFERENCES: TypeId = TypeId(41);
const MODEL: TypeId = TypeId(42);
const RESPONSE: TypeId = TypeId(43);
const BLOB: TypeId = TypeId(44);
const OCCURRENCES: RelationId = RelationId(1);
const ORDER: FieldId = FieldId(1);
const CONTRACT: InterfaceId = InterfaceId(0);
const RECEIVE: HandlerId = HandlerId(0);
const REFERENCED: SubPlanUseId = SubPlanUseId(1);

fn variant(value: &impl std::fmt::Debug) -> String {
    format!("{value:?}")
        .split([' ', '{'])
        .next()
        .unwrap()
        .to_owned()
}

fn inventory(name: &str) -> BTreeSet<String> {
    let schema = include_str!("../../../../ir/src/plan/function.rs");
    let body = schema.split_once(&format!("    {name} {{\n")).unwrap().1;
    body.split_once("\n    }")
        .unwrap()
        .0
        .lines()
        .filter_map(|line| line.split_once(" => "))
        .map(|(_, variant)| variant.split([' ', ',']).next().unwrap().to_owned())
        .collect()
}

fn coverage(block: &Block, operations: &mut BTreeSet<String>, exits: &mut BTreeSet<String>) {
    exits.insert(variant(&block.exit));
    for instruction in &block.instructions {
        let operation = &instruction.operation;
        operations.insert(variant(operation));
        match operation {
            Operation::Block { arm } => coverage(&arm.body, operations, exits),
            Operation::If { yes, no, .. } => {
                coverage(&yes.body, operations, exits);
                coverage(&no.body, operations, exits);
            }
            Operation::Loop { body, .. } => coverage(body, operations, exits),
            Operation::Switch { arms, default, .. } => {
                for arm in arms.values().chain(default.iter().map(Box::as_ref)) {
                    coverage(&arm.body, operations, exits);
                }
            }
            _ => {}
        }
    }
}

fn arithmetic(body: &mut Body, integer: ValueId, number: ValueId, decimal: ValueId) {
    use Operation::*;
    for (operation, ty) in [
        (
            NumberArithmetic {
                op: Arithmetic::Power,
                left: number,
                right: number,
            },
            NUMBER,
        ),
        (
            NumberCompare {
                op: Comparison::Equal,
                left: number,
                right: number,
            },
            BOOL,
        ),
        (NumberNegate { value: number }, NUMBER),
        (
            IntArithmetic {
                op: Arithmetic::Add,
                left: integer,
                right: integer,
            },
            INT,
        ),
        (
            IntCompare {
                op: Comparison::Equal,
                left: integer,
                right: integer,
            },
            BOOL,
        ),
        (IntNegate { value: integer }, INT),
        (
            DecimalArithmetic {
                op: Arithmetic::Divide,
                left: decimal,
                right: decimal,
                scale: 2,
                rounding: Some(Rounding::HalfEven),
            },
            DECIMAL,
        ),
        (
            DecimalCompare {
                op: Comparison::Equal,
                left: decimal,
                right: decimal,
            },
            BOOL,
        ),
        (DecimalNegate { value: decimal }, DECIMAL),
        (
            Convert {
                from: NumericType::Number,
                to: NumericType::Int,
                value: number,
                loss: ConversionLoss::Fault,
            },
            INT,
        ),
    ] {
        body.add(operation, Some(ty));
    }
}

fn compounds(
    body: &mut Body,
    number: ValueId,
    integer: ValueId,
    compare: FunctionId,
) -> (ValueId, ValueId) {
    use Operation::*;
    let zero = body.add(constant(3), Some(INT));
    let a = body.add(
        ArrayNew {
            elements: vec![number, number],
        },
        Some(ARRAY_NUMBER),
    );
    let m = body.add(
        MapNew {
            entries: vec![MapEntry {
                key: zero,
                value: integer,
            }],
        },
        Some(MAP),
    );
    let s = body.add(SetNew { values: vec![zero] }, Some(SET));
    let o = body.add(OptionalSome { value: integer }, Some(OPTIONAL_INT));
    let present = body.add(OptionalIsSome { value: o }, Some(BOOL));
    let mut some = Body::new(&[OPTIONAL_INT]);
    some.add(OptionalGet { value: v(0) }, Some(INT));
    body.add(
        If {
            condition: present,
            yes: some.arm(&[o], yield_unit()),
            no: Body::new(&[]).arm(&[], yield_unit()),
        },
        None,
    );
    body.add(OptionalNone, Some(OPTIONAL_INT));
    let fields = vec![RecordEntry {
        field: FIELD.0,
        value: integer,
    }];
    let r = body.add(
        RecordNew {
            fields: fields.clone(),
        },
        Some(RECORD),
    );
    body.add(
        RecordGet {
            record: r,
            field: FIELD.0,
        },
        Some(INT),
    );
    body.add(RecordWith { record: r, fields }, Some(RECORD));
    let u = body.add(
        UnionNew {
            tag: 0,
            value: integer,
        },
        Some(UNION),
    );
    body.add(UnionTag { value: u }, Some(INT));
    let tag = body.add(constant(6), Some(ENUM));
    body.add(
        EnumEq {
            left: tag,
            right: tag,
        },
        Some(BOOL),
    );
    for (operation, ty) in [
        (ArrayLen { array: a }, INT),
        (
            ArrayGet {
                array: a,
                index: zero,
                out_of_range: OutOfRange::Fault,
            },
            NUMBER,
        ),
        (
            ArrayPush {
                array: a,
                value: number,
            },
            INT,
        ),
        (
            ArraySet {
                array: a,
                index: zero,
                value: number,
            },
            NUMBER,
        ),
        (
            ArraySlice {
                array: a,
                start: zero,
                end: None,
            },
            ARRAY_NUMBER,
        ),
        (ArrayConcat { arrays: vec![a] }, ARRAY_NUMBER),
        (ArrayPop { array: a }, OPTIONAL_NUMBER),
        (ArrayShift { array: a }, OPTIONAL_NUMBER),
        (
            ArraySplice {
                array: a,
                start: zero,
                delete: zero,
                insert: vec![number],
            },
            ARRAY_NUMBER,
        ),
        (ArrayReverse { array: a }, ARRAY_NUMBER),
        (
            ArrayFill {
                array: a,
                value: number,
                start: zero,
                end: None,
            },
            ARRAY_NUMBER,
        ),
        (
            ArraySort {
                array: a,
                compare,
                captures: Vec::new(),
            },
            ARRAY_NUMBER,
        ),
        (MapGet { map: m, key: zero }, OPTIONAL_INT),
        (
            MapSet {
                map: m,
                key: integer,
                value: integer,
            },
            MAP,
        ),
        (MapHas { map: m, key: zero }, BOOL),
        (
            MapDelete {
                map: m,
                key: integer,
            },
            BOOL,
        ),
        (MapSize { map: m }, INT),
        (MapEntries { map: m }, ENTRIES),
        (MapClear { map: m }, MAP),
        (
            SetAdd {
                set: s,
                value: integer,
            },
            SET,
        ),
        (
            SetHas {
                set: s,
                value: zero,
            },
            BOOL,
        ),
        (
            SetDelete {
                set: s,
                value: integer,
            },
            BOOL,
        ),
        (SetSize { set: s }, INT),
        (SetValues { set: s }, ARRAY_INT),
        (SetClear { set: s }, SET),
    ] {
        body.add(operation, Some(ty));
    }
    body.add(Copy { value: a }, Some(ARRAY_NUMBER));
    let vector = body.add(ToVector { numbers: a }, Some(VECTOR));
    body.add(
        Distance {
            left: vector,
            right: vector,
            metric: Metric::Euclidean,
        },
        Some(NUMBER),
    );
    (vector, u)
}

fn boundaries(body: &mut Body, integer: ValueId, vector: ValueId) -> [Operation; 11] {
    use Operation::*;
    let event = v(0);
    let row = v(2);
    let reference = v(3);
    let collection = v(4);
    let cardinality = Cardinality::Many;
    let new_row = body.add(
        RowCreate {
            relation: RELATION,
            site: SiteId([3; 32]),
            record: event,
        },
        Some(OTHER),
    );
    let input = body.add(constant(2), Some(TEXT));
    body.add(
        Embedding {
            sink: "test".into(),
            text: input,
        },
        Some(RESPONSE),
    );
    body.add(RowScan { relation: RELATION }, Some(REFERENCES));
    body.add(
        RowSeek {
            relation: RELATION,
            index: SearchIndexId(2),
            values: vec![integer],
            first: false,
        },
        Some(REFERENCES),
    );
    let resolved = body.add(
        RowResolve {
            relation: RELATION,
            row,
        },
        Some(OTHER),
    );
    let pattern = body.add(
        PatternRef {
            sub_plan: SubPlanUseId(0),
        },
        Some(PATTERN),
    );
    let pattern = body.add(
        PatternBind {
            reference: pattern,
            bindings: BTreeMap::new(),
        },
        Some(PATTERN),
    );
    let entry = body.add(
        RecordNew {
            fields: vec![
                RecordEntry {
                    field: 0,
                    value: row,
                },
                RecordEntry {
                    field: 1,
                    value: integer,
                },
            ],
        },
        Some(OCCURRENCE),
    );
    let occurrence = body.add(
        CollectionAppend {
            collection,
            value: entry,
        },
        Some(OCCURRENCE_REF),
    );
    for (operation, ty) in [
        (
            RefEq {
                left: row,
                right: new_row,
            },
            BOOL,
        ),
        (
            RowGet {
                row: new_row,
                field: FIELD,
            },
            INT,
        ),
        (RowExists { row: new_row }, BOOL),
        (FieldGet { reference }, INT),
        (
            Query {
                query: QueryId(0),
                arguments: vec![],
                cardinality: cardinality.clone(),
            },
            ARRAY_ROW,
        ),
        (
            QueryRef {
                reference: v(5),
                arguments: vec![],
                cardinality: cardinality.clone(),
            },
            ARRAY_ROW,
        ),
        (
            TextSearch {
                query: QueryId(1),
                arguments: vec![],
            },
            ARRAY_ROW,
        ),
        (
            Nearest {
                query: QueryId(2),
                arguments: vec![vector],
            },
            ARRAY_ROW,
        ),
        (CollectionRead { collection }, ARRAY_OCCURRENCE),
        (
            CollectionPointRead {
                collection,
                reference: occurrence,
            },
            OPTIONAL_OCCURRENCE,
        ),
        (
            OutputRead {
                output: v(6),
                cardinality,
            },
            ARRAY_ROW,
        ),
        (
            CollectionInsert {
                collection,
                value: entry,
                before: occurrence,
            },
            OCCURRENCE_REF,
        ),
        (
            InstanceCreate {
                sub_plan: SubPlanUseId(0),
                bindings: BTreeMap::new(),
            },
            INSTANCE,
        ),
        (
            InstanceCreateRef {
                sub_plan: REFERENCED,
                reference: pattern,
                bindings: BTreeMap::new(),
            },
            INSTANCE,
        ),
    ] {
        body.add(operation, Some(ty));
    }
    body.add(
        PrincipalOf {
            kind: atom_kind::AUTHORED_BY,
            values: vec![integer],
        },
        Some(TypeId(46)),
    );
    body.add(
        RowProbe {
            relation: RELATION,
            row: new_row,
            field: FIELD,
            reason: None,
        },
        Some(BOOL),
    );
    let meets = body.add(
        LabelMeets {
            value: integer,
            requirement: PolicyId(0),
        },
        Some(BOOL),
    );
    body.add(
        RequireIntegrity {
            value: integer,
            meets,
        },
        Some(INT),
    );
    let time = body.add(
        Context {
            value: ContextValue::Time,
        },
        Some(TIME),
    );
    body.add(ContextNumber { value: time }, Some(NUMBER));
    let keys = body.add(
        ArrayNew {
            elements: vec![vector],
        },
        Some(VECTOR_KEYS),
    );
    body.add(
        SearchRanks {
            keys,
            target: vector,
            spec: SearchSpec::Vector {
                metric: Metric::Euclidean,
            },
        },
        Some(VECTOR_RANKS),
    );
    let reason = body.add(
        ReasonOf {
            input: ParameterId(9),
        },
        Some(REASON),
    );
    body.add(
        ReasonIs {
            value: reason,
            reason: UnavailableReason::Pending,
        },
        Some(BOOL),
    );
    [
        RowSet {
            row: new_row,
            field: FIELD,
            value: integer,
        },
        FieldSet {
            reference,
            value: integer,
        },
        RowMoveAfter {
            row: new_row,
            previous: resolved,
        },
        RowRemove { row: new_row },
        CollectionMove {
            collection,
            occurrence,
            before: None,
        },
        CollectionRemove {
            collection,
            occurrence,
        },
        Send {
            handler: RECEIVE,
            event,
        },
        Space {
            action: SpaceAction::Leave,
            subject: None,
        },
        SendMember {
            member: v(7),
            interface: CONTRACT,
            verb: VerbId(0),
            event,
        },
        SendVerb {
            reference: v(8),
            event,
        },
        Enqueue {
            effect: EffectId(0),
            request: integer,
        },
    ]
}

fn field(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

fn reference(kind: RefKind) -> TypeDef {
    TypeDef::Reference { kind }
}

fn inventory_types(plan: &mut ExecutablePlan) {
    let occurrence = BTreeMap::from([(FieldId(0), field(OTHER)), (ORDER, field(INT))]);
    let pair = TypeDef::Record {
        fields: BTreeMap::from([(0, field(INT)), (1, field(INT))]),
    };
    let pair_id = TypeId(34);
    let query_signature = TypeId(35);
    let verb_signature = TypeId(36);
    for (id, ty) in [
        (DECIMAL, TypeDef::Decimal { scale: 2 }),
        (ARRAY_NUMBER, TypeDef::Array { element: NUMBER }),
        (
            MAP,
            TypeDef::Map {
                key: INT,
                value: INT,
            },
        ),
        (SET, TypeDef::Set { element: INT }),
        (OPTIONAL_INT, TypeDef::Optional { value: INT }),
        (
            RECORD,
            TypeDef::Record {
                fields: BTreeMap::from([(0, field(INT))]),
            },
        ),
        (
            UNION,
            TypeDef::Union {
                cases: BTreeMap::from([(0, INT)]),
            },
        ),
        (
            ENUM,
            TypeDef::Enum {
                cases: BTreeMap::from([(0, text("zero"))]),
            },
        ),
        (ENTRIES, TypeDef::Array { element: pair_id }),
        (ARRAY_INT, TypeDef::Array { element: INT }),
        (
            VECTOR,
            TypeDef::Vector {
                source: VectorSource::Numbers,
            },
        ),
        (
            WRITABLE,
            reference(RefKind::Writable {
                row_type: ROW,
                field: FIELD,
            }),
        ),
        (
            COLLECTION,
            reference(RefKind::Collection {
                row_type: OCCURRENCE,
            }),
        ),
        (
            OCCURRENCE,
            TypeDef::Row {
                fields: occurrence.clone(),
            },
        ),
        (
            OCCURRENCE_REF,
            reference(RefKind::RowRef {
                row_type: OCCURRENCE,
            }),
        ),
        (
            ARRAY_OCCURRENCE,
            TypeDef::Array {
                element: OCCURRENCE,
            },
        ),
        (OPTIONAL_OCCURRENCE, TypeDef::Optional { value: OCCURRENCE }),
        (ARRAY_ROW, TypeDef::Array { element: ROW }),
        (
            QUERY_REF,
            reference(RefKind::Query {
                signature: query_signature,
            }),
        ),
        (OUTPUT, reference(RefKind::Output { row_type: ROW })),
        (
            PATTERN,
            reference(RefKind::PatternRef {
                interface: CONTRACT,
            }),
        ),
        (
            INSTANCE,
            reference(RefKind::Instance {
                interface: CONTRACT,
            }),
        ),
        (
            VERB,
            reference(RefKind::Verb {
                signature: verb_signature,
            }),
        ),
        (AVAILABLE, TypeDef::Available { value: INT }),
        (REASON, TypeDef::UnavailableReason),
        (TIME, TypeDef::Time),
        (NULL, TypeDef::Null),
        (pair_id, pair),
        (
            query_signature,
            TypeDef::Signature {
                parameters: vec![],
                result: ROW,
            },
        ),
        (
            verb_signature,
            TypeDef::Signature {
                parameters: vec![ROW],
                result: UNIT,
            },
        ),
        (OPTIONAL_NUMBER, TypeDef::Optional { value: NUMBER }),
        (VECTOR_KEYS, TypeDef::Array { element: VECTOR }),
        (
            VECTOR_RANK,
            TypeDef::Record {
                fields: BTreeMap::from([(0, field(INT)), (1, field(NUMBER))]),
            },
        ),
        (
            VECTOR_RANKS,
            TypeDef::Array {
                element: VECTOR_RANK,
            },
        ),
        (REFERENCES, TypeDef::Array { element: OTHER }),
        (
            MODEL,
            TypeDef::Vector {
                source: VectorSource::Embedding {
                    repeatable: true,
                    sink: "test".into(),
                },
            },
        ),
        (
            RESPONSE,
            TypeDef::Record {
                fields: BTreeMap::from([
                    (
                        0,
                        FieldType {
                            optional: true,
                            ..field(TEXT)
                        },
                    ),
                    (1, field(BOOL)),
                    (
                        2,
                        FieldType {
                            optional: true,
                            ..field(MODEL)
                        },
                    ),
                ]),
            },
        ),
        (BLOB, TypeDef::Blob),
        (TypeId(45), TypeDef::Principal),
        (TypeId(46), TypeDef::Optional { value: TypeId(45) }),
    ] {
        assert_eq!(add_type(plan, ty), id);
    }
    let mut definition = plan.relations[&RELATION].clone();
    definition.row_type = OCCURRENCE;
    definition.source = RelationSource::Occurrences {
        member: FieldId(0),
        order: ORDER,
    };
    definition.fields = occurrence
        .into_iter()
        .map(|(id, ty)| (id, field_def(ty)))
        .collect();
    plan.relations.insert(OCCURRENCES, definition);
}

fn field_def(ty: FieldType) -> FieldDef {
    FieldDef {
        ty,
        nested_path: None,
        storage: StorageClass::Packed,
        default: None,
        floor: None,
        write_ceiling: None,
    }
}

fn inventory_queries(plan: &mut ExecutablePlan, fixture: &mut Fixture) {
    let relation = plan.relations.get_mut(&RELATION).unwrap();
    let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.insert(FIELD, field(INT));
    relation.fields.get_mut(&FIELD).unwrap().ty = field(INT);
    for (field_id, ty) in [(FieldId(1), TEXT), (FieldId(2), VECTOR)] {
        let mut ty = field(ty);
        ty.optional = true;
        fields.insert(field_id, ty.clone());
        relation.fields.insert(field_id, field_def(ty));
        fixture
            .world
            .field_labels
            .insert((RELATION, field_id), fixture.public.clone());
    }
    relation.indexes = BTreeMap::from([
        (
            SearchIndexId(2),
            IndexDef::Ordered {
                keys: commonfabric_core_verify::sorted_window_key(FIELD, Direction::Ascending),
            },
        ),
        (
            SearchIndexId(0),
            IndexDef::Text {
                site: SiteId([5; 32]),
                fields: vec![TextSearchField {
                    column: FieldId(1),
                    weight: Number::new(1.0),
                }],
                filter: None,
            },
        ),
        (
            SearchIndexId(1),
            IndexDef::Vector {
                site: SiteId([6; 32]),
                key: FieldId(2),
                metric: Metric::Euclidean,
                filter: None,
            },
        ),
    ]);
    let scan = QueryNode {
        row_type: ROW,
        operator: Operator::Scan { relation: RELATION },
    };
    let from = QueryEdge {
        node: NodeId(0),
        row_type: ROW,
    };
    let query = |extra, parameters| {
        let mut nodes = vec![scan.clone()];
        if let Some(operator) = extra {
            nodes.push(QueryNode {
                row_type: ROW,
                operator,
            });
        }
        QueryDef {
            parameters,
            output: QueryEdge {
                node: NodeId(nodes.len() as u32 - 1),
                row_type: ROW,
            },
            nodes,
            viewer_dependent: false,
            inputs: BTreeSet::from([ViewInput::Relation { relation: RELATION }]),
            identity: ElementIdentity::Untraced,
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        }
    };
    plan.queries = BTreeMap::from([
        (QueryId(0), query(None, vec![])),
        (
            QueryId(1),
            query(
                Some(Operator::TextSearch {
                    from: from.clone(),
                    index: SearchIndexId(0),
                    text: QueryArgument::Constant { id: ConstantId(2) },
                    mode: TextMatch::All,
                    prefix: false,
                }),
                vec![],
            ),
        ),
        (
            QueryId(2),
            query(
                Some(Operator::Nearest {
                    from,
                    index: SearchIndexId(1),
                    target: QueryArgument::Parameter { id: ParameterId(0) },
                }),
                vec![Parameter {
                    id: ParameterId(0),
                    ty: VECTOR,
                    source: ParameterSource::Caller,
                }],
            ),
        ),
    ]);
}

fn install(fixture: &mut Fixture) -> (ExecutablePlan, HandlerId, Vec<Datum>, ExecutablePlan) {
    let mut plan = plan();
    inventory_types(&mut plan);
    inventory_queries(&mut plan, fixture);
    plan.constants.extend([
        Constant::Value {
            ty: INT,
            value: Literal::Int { value: 0 },
        },
        Constant::Value {
            ty: NUMBER,
            value: Literal::Number {
                value: Number::new(2.0),
            },
        },
        Constant::Value {
            ty: DECIMAL,
            value: Literal::Decimal {
                coefficient: 200,
                scale: 2,
            },
        },
        Constant::Value {
            ty: ENUM,
            value: Literal::Enum { tag: 0 },
        },
    ]);
    plan.policies.insert(
        PolicyId(0),
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: BTreeSet::new(),
            },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        },
    );
    let contract = MinimumInterface {
        inputs: BTreeMap::new(),
        outputs: BTreeMap::new(),
        queries: BTreeMap::new(),
        allow_skip: false,
        verbs: BTreeMap::from([(
            VerbId(0),
            ContractVerb {
                name: ExportName {
                    current: text("receive"),
                    former: BTreeSet::new(),
                },
                argument_row_type: ROW,
                result: UNIT,
                caller_requirements: None,
            },
        )]),
    };
    let receive = typed_function(
        &mut plan,
        Body::new(&[ROW]).finish(Exit::Return { value: None }),
        UNIT,
        &[],
        FunctionKind::Handler,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    assert_eq!(typed_handler(&mut plan, receive, UNIT), RECEIVE);
    let mut request_body = Body::new(&[]);
    let request_value = request_body.add(constant(0), Some(INT));
    let request = typed_function(
        &mut plan,
        request_body.finish(ret(request_value.0)),
        INT,
        &[],
        FunctionKind::Pure,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    plan.effects.insert(
        EffectId(0),
        EffectDef {
            sink: text("example"),
            request,
            response: ROW,
            repeatable: false,
            receiver: RECEIVE,
            request_label: LabelExpr::Dynamic,
        },
    );
    let mut imported = plan.clone();
    imported
        .interface
        .provides
        .insert(CONTRACT, contract.clone());
    imported.handlers.get_mut(&RECEIVE).unwrap().exported_verb = Some(VerbId(0));
    imported.interface.verbs.insert(
        VerbId(0),
        ExportVerb {
            name: ExportName {
                current: text("receive"),
                former: BTreeSet::new(),
            },
            handler: RECEIVE,
            argument_row_type: ROW,
            result: UNIT,
            effects: EffectSummary::default(),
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
    );
    plan.interface.requires.insert(CONTRACT, contract);
    plan.sub_plans = BTreeMap::from([
        (
            SubPlanUseId(0),
            SubPlanUse {
                site: SiteId([4; 32]),
                target: SubPlanTarget::Plan {
                    hash: executable_hash(&imported).unwrap(),
                },
                bindings: BTreeMap::new(),
                mode: SubPlanMode::Once,
            },
        ),
        (
            REFERENCED,
            SubPlanUse {
                site: SiteId([7; 32]),
                target: SubPlanTarget::Reference {
                    interface: CONTRACT,
                },
                bindings: BTreeMap::new(),
                mode: SubPlanMode::Once,
            },
        ),
    ]);
    let mut compare = Body::new(&[NUMBER, NUMBER]);
    let order = compare.add(
        Operation::NumberArithmetic {
            op: Arithmetic::Subtract,
            left: v(0),
            right: v(1),
        },
        Some(NUMBER),
    );
    let compare = typed_function(
        &mut plan,
        compare.finish(ret(order.0)),
        NUMBER,
        &[],
        FunctionKind::Pure,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    let mut fault = Body::new(&[]);
    let reason = fault.add(constant(2), Some(TEXT));
    typed_function(
        &mut plan,
        fault.finish(Exit::Fault { reason }),
        UNIT,
        &[],
        FunctionKind::Pure,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    typed_function(
        &mut plan,
        Body::new(&[]).finish(Exit::InvalidValue),
        UNIT,
        &[],
        FunctionKind::Pure,
        EffectSummary::default(),
        BTreeSet::new(),
    );

    let mut body = Body::new(&[
        ROW, BOOL, OTHER, WRITABLE, COLLECTION, QUERY_REF, OUTPUT, INSTANCE, VERB, AVAILABLE, BLOB,
    ]);
    let integer = body.add(constant(0), Some(INT));
    let number = body.add(constant(4), Some(NUMBER));
    let decimal = body.add(constant(5), Some(DECIMAL));
    arithmetic(&mut body, integer, number, decimal);
    let (vector, union) = compounds(&mut body, number, integer, compare);
    let writes = boundaries(&mut body, integer, vector);
    body.add(Operation::BlobType { value: v(10) }, Some(TEXT));
    body.add(Operation::BlobSize { value: v(10) }, Some(NUMBER));
    body.add(
        Operation::BlobEq {
            left: v(10),
            right: v(10),
        },
        Some(BOOL),
    );
    let null = body.add(Operation::Null, Some(NULL));
    let mut nested = Body::new(&[NULL]);
    nested.add(
        Operation::LocalSet {
            local: LocalId(0),
            value: v(0),
        },
        None,
    );
    body.add(
        Operation::Block {
            arm: Box::new(Arm {
                arguments: vec![null],
                body: nested.finish_typed(Exit::Yield { value: Some(v(0)) }, Some(NULL)),
            }),
        },
        Some(NULL),
    );
    body.add(Operation::LocalGet { local: LocalId(0) }, Some(NULL));
    let negated = body.add(Operation::Not { value: v(1) }, Some(BOOL));
    let both = body.add(
        Operation::BoolEq {
            left: negated,
            right: v(1),
        },
        Some(BOOL),
    );
    body.add(
        Operation::Call {
            function: compare,
            arguments: vec![number, number],
        },
        Some(NUMBER),
    );
    for write in writes {
        body.add(write, None);
    }
    let mut matching = Body::new(&[UNION]);
    matching.add(
        Operation::UnionGet {
            union: v(0),
            tag: 0,
        },
        Some(INT),
    );
    body.add(
        Operation::Switch {
            value: union,
            arms: BTreeMap::from([(0, *matching.arm(&[union], yield_unit()))]),
            default: None,
        },
        None,
    );
    let leave = Branch {
        depth: 0,
        kind: BranchKind::Leave,
        arguments: Vec::new(),
    };
    let continue_ = Branch {
        depth: 0,
        kind: BranchKind::Continue,
        arguments: vec![v(0)],
    };
    body.add(
        Operation::Loop {
            initial: vec![v(1)],
            body: Box::new(Body::new(&[BOOL]).finish(Exit::BranchIf {
                condition: v(0),
                yes: leave.clone(),
                no: continue_,
            })),
        },
        None,
    );
    body.add(
        Operation::Block {
            arm: Body::new(&[BOOL]).arm(&[both], Exit::Branch { target: leave }),
        },
        None,
    );
    body.add(
        Operation::If {
            condition: both,
            yes: Body::new(&[]).arm(&[], yield_unit()),
            no: Body::new(&[]).arm(&[], yield_unit()),
        },
        None,
    );

    let value = FieldUse {
        relation: RELATION,
        field: FIELD,
    };
    let effects = EffectSummary {
        reads: ReadSummary {
            relations: BTreeSet::from([RELATION, OCCURRENCES]),
            fields: BTreeSet::from([value.clone()]),
            through_parameters: BTreeMap::from([(ParameterId(3), BTreeSet::from([FIELD]))]),
            queries: BTreeSet::from([QueryId(0), QueryId(1), QueryId(2)]),
            inputs: BTreeSet::from([InputId(3), InputId(4), InputId(5)]),
        },
        writes: BTreeSet::from([
            value,
            FieldUse {
                relation: OCCURRENCES,
                field: ORDER,
            },
        ]),
        writes_through_parameters: BTreeMap::from([(ParameterId(3), BTreeSet::from([FIELD]))]),
        creates: BTreeSet::from([RELATION, OCCURRENCES]),
        creates_instances: BTreeSet::from([SubPlanUseId(0), REFERENCED]),
        removes: BTreeSet::from([RELATION, OCCURRENCES]),
        sends: BTreeSet::from([
            EventTarget::Space {
                action: SpaceAction::Leave,
            },
            EventTarget::Handler { handler: RECEIVE },
            EventTarget::Member {
                interface: CONTRACT,
                verb: VerbId(0),
            },
            EventTarget::VerbParameter {
                parameter: ParameterId(8),
            },
        ]),
        effects: BTreeSet::from([EffectId(0)]),
        context: BTreeSet::from([ContextValue::Time]),
    };
    let main = typed_function(
        &mut plan,
        body.finish(ret(integer.0)),
        INT,
        &[NULL],
        FunctionKind::Handler,
        effects,
        BTreeSet::from([compare]),
    );
    let main = typed_handler(&mut plan, main, INT);

    let handle = fixture.row.id;
    for destination in [
        Destination::Collection(handle),
        Destination::Field(RELATION, FieldId(1)),
        Destination::Field(RELATION, FieldId(2)),
        Destination::Instance(SubPlanUseId(0)),
        Destination::Instance(REFERENCED),
        Destination::Space,
        Destination::Member(InterfaceId(0), VerbId(0)),
        Destination::Verb(handle),
    ] {
        fixture.world.destinations.insert(
            destination,
            WritePolicy {
                ceiling: fixture.public.clone(),
                integrity: None,
            },
        );
    }
    fixture
        .world
        .services
        .insert(EffectId(0), Recipient::Everyone);
    fixture
        .world
        .destinations
        .get_mut(&Destination::Handler(HandlerId(0)))
        .unwrap()
        .ceiling = fixture.public.clone();
    fixture
        .world
        .integrity
        .insert(PolicyId(0), fixture.reader.clone());
    fixture
        .world
        .context
        .insert(ContextValue::Time, fixture.public(Value::Time(0)));
    fixture.world.reasons.insert(
        ParameterId(9),
        fixture.public(Value::Reason(UnavailableReason::Pending)),
    );
    let handle_value = || fixture.public(Value::Reference(Reference::Handle(handle)));
    let args = vec![
        fixture.public(Value::Record(BTreeMap::from([(
            FIELD.0,
            fixture.public(Value::Int(17)),
        )]))),
        fixture.public(Value::Bool(true)),
        fixture.link(),
        fixture.public(Value::Reference(Reference::Field {
            row: fixture.row.clone(),
            field: FIELD,
            writable: true,
        })),
        handle_value(),
        handle_value(),
        handle_value(),
        handle_value(),
        handle_value(),
        fixture.public(Value::Undefined),
        fixture.public(Value::Blob(Box::new((
            [1; 32],
            [2; 32],
            "image/png".into(),
            7,
        )))),
    ];
    (plan, main, args, imported)
}

#[test]
fn t_verify_3_generator_covers_the_full_ir_instruction_and_exit_inventory() {
    let mut fixture = Fixture::new();
    fixture.world.embeddings.insert(
        "test".into(),
        EmbeddingBinding {
            model: [1; 32],
            dimension: 2,
            recipient: Recipient::Service,
            response: fixture.public.clone(),
        },
    );
    let (plan, handler, args, imported) = install(&mut fixture);
    let mut operations = BTreeSet::new();
    let mut exits = BTreeSet::new();
    for function in &plan.functions {
        coverage(&function.body, &mut operations, &mut exits);
    }
    assert!(encode_executable(&plan).is_ok());
    assert!(encode_executable(&imported).is_ok());
    let mut profile_operations = inventory("Operation");
    assert!(profile_operations.remove("Library"));
    // The inventory executes a handler. Viewer role reads and issue
    // projections are valid only in pure functions (T-LANG-30).
    assert!(profile_operations.remove("MyRole"));
    assert!(profile_operations.remove("Issue"));
    assert!(profile_operations.remove("Request"));
    assert_eq!(operations, profile_operations);
    assert_eq!(exits, inventory("Exit"));
    let run = fixture.run(&plan, handler, args, 100_000);
    assert_eq!(*run.result.unwrap().value, Value::Int(17));
    assert_eq!(run.changes.len(), 16);
}

#[test]
fn t_verify_3_generator_exercises_the_profile_library_instruction() {
    let mut fixture = Fixture::new();
    let mut plan = plan();
    let mut body = Body::new(&[ROW, NUMBER]);
    let source = body.add(constant(2), Some(TEXT));
    let operation = Operation::Library {
        op: LibraryOpId(0),
        arguments: vec![source, v(1)],
        regex: None,
    };
    assert!(inventory("Operation").contains(&variant(&operation)));
    let result = body.add(operation, Some(TEXT));
    let function = typed_function(
        &mut plan,
        body.finish(ret(result.0)),
        TEXT,
        &[],
        FunctionKind::Handler,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    let handler = typed_handler(&mut plan, function, TEXT);
    let args = vec![
        fixture.public(Value::Record(BTreeMap::new())),
        fixture.public(Value::Number(Number::new(2.0))),
    ];
    let run = fixture.run(&plan, handler, args, 128);
    assert_eq!(
        *run.result.unwrap().value,
        Value::Text(text("assertionassertion"))
    );
}
