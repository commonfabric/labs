//! The declarations every generated handler runs against.
//!
//! The schema is fixed. It declares one of each kind of relation, binding
//! and export that an operation can address, so a generated function varies
//! only its instructions. `Schema::new` builds the plan without its handler.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::{identity::SiteId, plan::*};
use commonfabric_core_verify::{InstalledPlan, sorted_window_key};

/// Stored records with a field of every kind that handlers write.
pub const ITEMS: RelationId = RelationId(0);
/// Statements, whose owner column the runtime sets and checks.
pub const SIGNED: RelationId = RelationId(1);
/// The ordered members of the collection binding.
pub const OCCURRENCES: RelationId = RelationId(2);

pub const COUNT: FieldId = FieldId(0);
pub const DONE: FieldId = FieldId(1);
pub const SCORE: FieldId = FieldId(2);
pub const NOTE: FieldId = FieldId(3);
pub const VECTOR: FieldId = FieldId(4);
pub const TAGS: FieldId = FieldId(5);
pub const DETAIL: FieldId = FieldId(6);
pub const PARENT: FieldId = FieldId(7);
pub const LIMIT: FieldId = FieldId(8);
/// An optional field that also holds `null`.
pub const DUE: FieldId = FieldId(9);

pub const SIGNER: FieldId = FieldId(0);
pub const SUBJECT: FieldId = FieldId(1);
pub const BODY: FieldId = FieldId(2);

pub const MEMBER: FieldId = FieldId(0);
pub const ORDER: FieldId = FieldId(1);

pub const BY_COUNT: SearchIndexId = SearchIndexId(0);
pub const BY_NOTE: SearchIndexId = SearchIndexId(1);
pub const BY_VECTOR: SearchIndexId = SearchIndexId(2);

pub const SCAN: QueryId = QueryId(0);
pub const SEARCH: QueryId = QueryId(1);
pub const NEAREST: QueryId = QueryId(2);
pub const FILTERED: QueryId = QueryId(3);

/// The interface with no inputs, and the same interface with one.
pub const BOUND: InterfaceId = InterfaceId(0);
pub const OPEN: InterfaceId = InterfaceId(1);
pub const RECEIVE_VERB: VerbId = VerbId(0);
/// The input that turns `OPEN` into `BOUND`.
pub const OPEN_INPUT: InputId = InputId(0);

pub const CHILD: SubPlanUseId = SubPlanUseId(0);
pub const CHILD_REF: SubPlanUseId = SubPlanUseId(1);
pub const RECEIVE: HandlerId = HandlerId(0);
/// The generated handler.
pub const MAIN: HandlerId = HandlerId(1);
pub const REQUEST: EffectId = EffectId(0);
pub const CLAIM: PolicyId = PolicyId(0);
pub const EMBEDDING_SINK: &str = "embed";

/// Type identifiers of the fixed schema.
#[derive(Clone, Copy, Debug)]
pub struct Types {
    pub unit: TypeId,
    pub bool: TypeId,
    pub int: TypeId,
    pub number: TypeId,
    pub decimal: TypeId,
    pub text: TypeId,
    pub time: TypeId,
    pub date: TypeId,
    pub principal: TypeId,
    pub choice: TypeId,
    pub null: TypeId,
    pub reason: TypeId,
    pub blob: TypeId,
    pub vector: TypeId,
    pub pair: TypeId,
    pub either: TypeId,
    /// An integer or `null`.
    pub nullable: TypeId,
    pub ints: TypeId,
    pub numbers: TypeId,
    pub texts: TypeId,
    pub text_keys: TypeId,
    pub vectors: TypeId,
    pub text_ranks: TypeId,
    pub vector_ranks: TypeId,
    pub maybe_int: TypeId,
    pub maybe_nullable: TypeId,
    pub maybe_number: TypeId,
    pub maybe_text: TypeId,
    pub maybe_vector: TypeId,
    pub maybe_principal: TypeId,
    pub map: TypeId,
    pub set: TypeId,
    pub entries: TypeId,
    pub item: TypeId,
    pub item_ref: TypeId,
    pub items: TypeId,
    pub maybe_item: TypeId,
    pub item_refs: TypeId,
    pub maybe_item_ref: TypeId,
    pub signed: TypeId,
    pub signed_ref: TypeId,
    pub occurrence: TypeId,
    pub occurrence_ref: TypeId,
    pub occurrences: TypeId,
    pub maybe_occurrence: TypeId,
    pub writable: TypeId,
    pub readable: TypeId,
    pub collection: TypeId,
    pub output: TypeId,
    pub query: TypeId,
    pub verb: TypeId,
    pub instance: TypeId,
    pub pattern_open: TypeId,
    pub pattern: TypeId,
    pub available: TypeId,
    pub response: TypeId,
    pub message: TypeId,
    pub event: TypeId,
}

/// The state parameters of the generated handler, after its event.
#[derive(Clone, Copy, Debug)]
pub struct State {
    pub item: InputId,
    pub other: InputId,
    pub signed: InputId,
    pub writable: InputId,
    pub readable: InputId,
    pub collection: InputId,
    pub query: InputId,
    pub output: InputId,
    pub instance: InputId,
    pub verb: InputId,
    pub available: InputId,
    pub blob: InputId,
}

/// A plan with every declaration except the generated functions.
pub struct Schema {
    pub plan: ExecutablePlan,
    pub types: Types,
    pub state: State,
    /// The parameter types of the generated handler.
    pub parameters: Vec<TypeId>,
    /// Orders two numbers.
    pub compare: FunctionId,
    /// Orders two integers by a captured direction, which comes first.
    pub compare_by: FunctionId,
    /// The plan that `CHILD` instantiates.
    pub imported: InstalledPlan,
}

/// Interns a type, so equal definitions share one identifier.
pub fn intern(types: &mut Vec<TypeDef>, ty: TypeDef) -> TypeId {
    let index = types.iter().position(|known| *known == ty);
    TypeId(index.unwrap_or_else(|| {
        types.push(ty);
        types.len() - 1
    }) as u32)
}

pub fn field(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

fn optional(ty: TypeId) -> FieldType {
    FieldType {
        optional: true,
        ..field(ty)
    }
}

fn record(fields: impl IntoIterator<Item = FieldType>) -> TypeDef {
    TypeDef::Record {
        fields: (0..).zip(fields).collect(),
    }
}

fn row(fields: impl IntoIterator<Item = FieldType>) -> TypeDef {
    TypeDef::Row {
        fields: (0..).map(FieldId).zip(fields).collect(),
    }
}

fn reference(kind: RefKind) -> TypeDef {
    TypeDef::Reference { kind }
}

fn types(table: &mut Vec<TypeDef>) -> Types {
    let mut add = |ty| intern(table, ty);
    let unit = add(TypeDef::Unit);
    let bool = add(TypeDef::Bool);
    let int = add(TypeDef::Int);
    let number = add(TypeDef::Number);
    let decimal = add(TypeDef::Decimal { scale: 2 });
    let text = add(TypeDef::String);
    let time = add(TypeDef::Time);
    let date = add(TypeDef::Date);
    let principal = add(TypeDef::Principal);
    let choice = add(TypeDef::Enum {
        cases: [(0, "left".into()), (1, "right".into())].into(),
    });
    let null = add(TypeDef::Null);
    let reason = add(TypeDef::UnavailableReason);
    let blob = add(TypeDef::Blob);
    let vector = add(TypeDef::Vector {
        source: VectorSource::Numbers,
    });
    let pair = add(record([field(int), field(bool)]));
    let either = add(TypeDef::Union {
        cases: [(0, int), (1, bool)].into(),
    });
    let nullable = add(TypeDef::Union {
        cases: [(0, null), (1, int)].into(),
    });
    let ints = add(TypeDef::Array { element: int });
    let numbers = add(TypeDef::Array { element: number });
    let texts = add(TypeDef::Array { element: text });
    let text_keys = add(TypeDef::Array { element: texts });
    let vectors = add(TypeDef::Array { element: vector });
    let span = add(record([field(number), field(number), field(number)]));
    let spans = add(TypeDef::Array { element: span });
    let text_rank = add(record([field(int), field(number), field(spans)]));
    let text_ranks = add(TypeDef::Array { element: text_rank });
    let vector_rank = add(record([field(int), field(number)]));
    let vector_ranks = add(TypeDef::Array {
        element: vector_rank,
    });
    let maybe_int = add(TypeDef::Optional { value: int });
    let maybe_nullable = add(TypeDef::Optional { value: nullable });
    let maybe_number = add(TypeDef::Optional { value: number });
    let maybe_text = add(TypeDef::Optional { value: text });
    let maybe_vector = add(TypeDef::Optional { value: vector });
    let maybe_principal = add(TypeDef::Optional { value: principal });
    let map = add(TypeDef::Map {
        key: int,
        value: int,
    });
    let set = add(TypeDef::Set { element: int });
    let entry = add(record([field(int), field(int)]));
    let entries = add(TypeDef::Array { element: entry });

    // A row can refer to its own type, so the reference takes the next slot.
    let item = TypeId(table.len() as u32);
    let item_ref = TypeId(item.0 + 1);
    table.push(row([
        field(int),
        field(bool),
        field(number),
        optional(text),
        optional(vector),
        field(ints),
        field(pair),
        optional(item_ref),
        optional(int),
        optional(nullable),
    ]));
    table.push(reference(RefKind::RowRef { row_type: item }));
    let mut add = |ty| intern(table, ty);
    let items = add(TypeDef::Array { element: item });
    let maybe_item = add(TypeDef::Optional { value: item });
    let item_refs = add(TypeDef::Array { element: item_ref });
    let maybe_item_ref = add(TypeDef::Optional { value: item_ref });
    let signed = add(row([field(principal), field(item_ref), field(int)]));
    let signed_ref = add(reference(RefKind::RowRef { row_type: signed }));
    let occurrence = add(row([field(item_ref), field(int)]));
    let occurrence_ref = add(reference(RefKind::RowRef {
        row_type: occurrence,
    }));
    let occurrences = add(TypeDef::Array {
        element: occurrence,
    });
    let maybe_occurrence = add(TypeDef::Optional { value: occurrence });
    let message = add(row([field(int), optional(text)]));
    let query_signature = add(TypeDef::Signature {
        parameters: vec![int],
        result: item,
    });
    let verb_signature = add(TypeDef::Signature {
        parameters: vec![message],
        result: unit,
    });
    let model = add(TypeDef::Vector {
        source: VectorSource::Embedding {
            sink: EMBEDDING_SINK.into(),
            repeatable: true,
        },
    });
    let detail = field(pair);
    Types {
        writable: add(reference(RefKind::Writable {
            row_type: item,
            field: COUNT,
        })),
        readable: add(reference(RefKind::FieldRef {
            row_type: item,
            field: DONE,
        })),
        collection: add(reference(RefKind::Collection {
            row_type: occurrence,
        })),
        output: add(reference(RefKind::Output { row_type: item })),
        query: add(reference(RefKind::Query {
            signature: query_signature,
        })),
        verb: add(reference(RefKind::Verb {
            signature: verb_signature,
        })),
        instance: add(reference(RefKind::Instance { interface: BOUND })),
        pattern_open: add(reference(RefKind::PatternRef { interface: OPEN })),
        pattern: add(reference(RefKind::PatternRef { interface: BOUND })),
        available: add(TypeDef::Available { value: int }),
        response: add(record([optional(text), field(bool), optional(model)])),
        event: add(row([
            field(int),
            field(int),
            field(bool),
            field(number),
            field(text),
            optional(int),
            field(ints),
            detail,
            field(either),
            field(choice),
            field(numbers),
            field(decimal),
            field(date),
            optional(item_ref),
            optional(vector),
            field(bool),
        ])),
        unit,
        bool,
        int,
        number,
        decimal,
        text,
        time,
        date,
        principal,
        choice,
        null,
        reason,
        blob,
        vector,
        pair,
        either,
        nullable,
        ints,
        numbers,
        texts,
        text_keys,
        vectors,
        text_ranks,
        vector_ranks,
        maybe_int,
        maybe_nullable,
        maybe_number,
        maybe_text,
        maybe_vector,
        maybe_principal,
        map,
        set,
        entries,
        item,
        item_ref,
        items,
        maybe_item,
        item_refs,
        maybe_item_ref,
        signed,
        signed_ref,
        occurrence,
        occurrence_ref,
        occurrences,
        maybe_occurrence,
        message,
    }
}

fn relation(types: &[TypeDef], row_type: TypeId) -> RelationDef {
    let TypeDef::Row { fields } = &types[row_type.0 as usize] else {
        unreachable!("relation rows have a row type")
    };
    RelationDef {
        row_type,
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields: fields
            .iter()
            .map(|(id, ty)| {
                (
                    *id,
                    FieldDef {
                        ty: ty.clone(),
                        nested_path: None,
                        storage: StorageClass::Packed,
                        default: None,
                        floor: None,
                        write_ceiling: None,
                    },
                )
            })
            .collect(),
        owner_column: None,
        policies: RelationPolicies::default(),
        allow_skip: false,
        indexes: BTreeMap::new(),
        source: RelationSource::Stored,
    }
}

fn relations(plan: &mut ExecutablePlan, types: &Types) {
    let mut items = relation(&plan.types, types.item);
    items.indexes = [
        (
            BY_COUNT,
            IndexDef::Ordered {
                keys: sorted_window_key(COUNT, Direction::Ascending),
            },
        ),
        (
            BY_NOTE,
            IndexDef::Text {
                site: SiteId([5; 32]),
                fields: vec![TextSearchField {
                    column: NOTE,
                    weight: Number::new(1.0),
                }],
                filter: None,
            },
        ),
        (
            BY_VECTOR,
            IndexDef::Vector {
                site: SiteId([6; 32]),
                key: VECTOR,
                metric: Metric::Euclidean,
                filter: None,
            },
        ),
    ]
    .into();
    let mut signed = relation(&plan.types, types.signed);
    signed.kind = RowKind::Statement { subject: SUBJECT };
    signed.owner_column = Some(SIGNER);
    let mut occurrences = relation(&plan.types, types.occurrence);
    occurrences.source = RelationSource::Occurrences {
        member: MEMBER,
        order: ORDER,
    };
    plan.relations = [(ITEMS, items), (SIGNED, signed), (OCCURRENCES, occurrences)].into();
}

fn queries(plan: &mut ExecutablePlan, types: &Types, over_limit: FunctionId) {
    let from = QueryEdge {
        node: NodeId(0),
        row_type: types.item,
    };
    let query = |extra: Option<Operator>, parameters: Vec<Parameter>| {
        let mut nodes = vec![QueryNode {
            row_type: types.item,
            operator: Operator::Scan { relation: ITEMS },
        }];
        nodes.extend(extra.map(|operator| QueryNode {
            row_type: types.item,
            operator,
        }));
        QueryDef {
            parameters,
            output: QueryEdge {
                node: NodeId(nodes.len() as u32 - 1),
                row_type: types.item,
            },
            nodes,
            viewer_dependent: false,
            inputs: [ViewInput::Relation { relation: ITEMS }].into(),
            identity: ElementIdentity::Untraced,
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        }
    };
    let parameter = |ty| Parameter {
        id: ParameterId(0),
        ty,
        source: ParameterSource::Caller,
    };
    let argument = || QueryArgument::Parameter { id: ParameterId(0) };
    plan.queries = [
        (SCAN, query(None, vec![])),
        (
            SEARCH,
            query(
                Some(Operator::TextSearch {
                    from: from.clone(),
                    index: BY_NOTE,
                    text: argument(),
                    mode: TextMatch::All,
                    prefix: false,
                }),
                vec![parameter(types.text)],
            ),
        ),
        (
            NEAREST,
            query(
                Some(Operator::Nearest {
                    from: from.clone(),
                    index: BY_VECTOR,
                    target: argument(),
                }),
                vec![parameter(types.vector)],
            ),
        ),
        (
            FILTERED,
            query(
                Some(Operator::Filter {
                    from,
                    predicate: over_limit,
                }),
                vec![],
            ),
        ),
    ]
    .into();
}

fn name(current: &str) -> ExportName {
    ExportName {
        current: current.into(),
        former: BTreeSet::new(),
    }
}

fn interface(types: &Types, inputs: impl IntoIterator<Item = FieldType>) -> MinimumInterface {
    MinimumInterface {
        inputs: (0..)
            .map(ExportFieldId)
            .zip(inputs)
            .map(|(id, ty)| {
                (
                    id,
                    ContractField {
                        name: name("start"),
                        ty,
                    },
                )
            })
            .collect(),
        outputs: BTreeMap::new(),
        queries: BTreeMap::new(),
        allow_skip: false,
        verbs: [(
            RECEIVE_VERB,
            ContractVerb {
                name: name("receive"),
                argument_row_type: types.message,
                result: types.unit,
                caller_requirements: None,
            },
        )]
        .into(),
    }
}

/// Appends a function whose signature is interned from its body.
pub fn push_function(
    plan: &mut ExecutablePlan,
    kind: FunctionKind,
    result: TypeId,
    locals: Vec<TypeId>,
    body: Block,
    effects: EffectSummary,
    calls: BTreeSet<FunctionId>,
) -> FunctionId {
    let signature = intern(
        &mut plan.types,
        TypeDef::Signature {
            parameters: body.parameters.clone(),
            result,
        },
    );
    plan.functions.push(Function {
        signature,
        kind,
        locals,
        body,
        effects,
        calls,
        result_label: LabelExpr::Dynamic,
    });
    FunctionId(plan.functions.len() as u32 - 1)
}

fn pure(
    plan: &mut ExecutablePlan,
    parameters: Vec<TypeId>,
    result: TypeId,
    instructions: Vec<(Operation, TypeId)>,
    effects: EffectSummary,
) -> FunctionId {
    let value = ValueId((parameters.len() + instructions.len()) as u32 - 1);
    let body = Block {
        parameters,
        result: None,
        instructions: instructions
            .into_iter()
            .map(|(operation, ty)| Instruction {
                result: Some(ty),
                operation,
            })
            .collect(),
        exit: Exit::Return { value: Some(value) },
    };
    push_function(
        plan,
        FunctionKind::Pure,
        result,
        vec![],
        body,
        effects,
        BTreeSet::new(),
    )
}

fn inputs(plan: &mut ExecutablePlan, types: &Types) -> State {
    let mut next = 0;
    let mut add = |ty, kind| {
        let id = InputId(next);
        next += 1;
        plan.inputs.insert(
            id,
            InputDef {
                ty,
                kind,
                default: None,
                requires_integrity: None,
                wish: None,
                scope: None,
            },
        );
        id
    };
    let fields = |row: TypeId, types: &[TypeDef]| -> BTreeSet<FieldId> {
        match &types[row.0 as usize] {
            TypeDef::Row { fields } => fields.keys().copied().collect(),
            _ => unreachable!("row references name a row type"),
        }
    };
    let row_ref = |row| InputKind::Reference {
        reads: fields(row, &plan.types),
        writes: fields(row, &plan.types),
    };
    let handle = |reads: &[FieldId], writes: &[FieldId]| InputKind::Reference {
        reads: reads.iter().copied().collect(),
        writes: writes.iter().copied().collect(),
    };
    State {
        item: add(types.item_ref, row_ref(types.item)),
        other: add(types.item_ref, row_ref(types.item)),
        signed: add(types.signed_ref, row_ref(types.signed)),
        writable: add(types.writable, handle(&[COUNT], &[COUNT])),
        readable: add(types.readable, handle(&[DONE], &[])),
        collection: add(types.collection, handle(&[], &[])),
        query: add(
            types.query,
            InputKind::Query {
                parameters: vec![Parameter {
                    id: ParameterId(0),
                    ty: types.int,
                    source: ParameterSource::Caller,
                }],
            },
        ),
        output: add(types.output, handle(&[], &[])),
        instance: add(types.instance, handle(&[], &[])),
        verb: add(types.verb, handle(&[], &[])),
        available: add(types.available, InputKind::Value),
        blob: add(types.blob, InputKind::Value),
    }
}

impl State {
    /// The inputs in parameter order. Parameter zero is the event.
    pub fn inputs(&self) -> [InputId; 12] {
        [
            self.item,
            self.other,
            self.signed,
            self.writable,
            self.readable,
            self.collection,
            self.query,
            self.output,
            self.instance,
            self.verb,
            self.available,
            self.blob,
        ]
    }
}

fn receiver(plan: &mut ExecutablePlan, types: &Types, exported: bool) {
    let body = Block {
        parameters: vec![types.message],
        result: None,
        instructions: vec![],
        exit: Exit::Return { value: None },
    };
    let function = push_function(
        plan,
        FunctionKind::Handler,
        types.unit,
        vec![],
        body,
        EffectSummary::default(),
        BTreeSet::new(),
    );
    plan.handlers.insert(
        RECEIVE,
        HandlerDef {
            function,
            argument_row_type: types.message,
            result: types.unit,
            state: BTreeMap::new(),
            exported_verb: exported.then_some(RECEIVE_VERB),
            bound: false,
            effects: EffectSummary::default(),
        },
    );
}

fn empty() -> ExecutablePlan {
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
            lineage: LineageId([1; 32]),
        },
        types: vec![],
        relations: BTreeMap::new(),
        inputs: BTreeMap::new(),
        queries: BTreeMap::new(),
        views: BTreeMap::new(),
        constants: vec![],
        functions: vec![],
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface: InterfaceDef::default(),
    }
}

/// The plan of the child instance: one input and one verb.
fn child() -> InstalledPlan {
    let mut plan = empty();
    let types = types(&mut plan.types);
    plan.interface.provides = [
        (BOUND, interface(&types, [])),
        (OPEN, interface(&types, [field(types.int)])),
    ]
    .into();
    plan.inputs.insert(
        OPEN_INPUT,
        InputDef {
            ty: types.int,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
            wish: None,
            scope: None,
        },
    );
    receiver(&mut plan, &types, true);
    plan.interface.verbs.insert(
        RECEIVE_VERB,
        ExportVerb {
            name: name("receive"),
            handler: RECEIVE,
            argument_row_type: types.message,
            result: types.unit,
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
    let hash = executable_hash(&plan).expect("the child plan encodes");
    InstalledPlan::from_executable(plan, hash).expect("the child plan verifies")
}

impl Schema {
    pub fn new() -> Self {
        let imported = child();
        let mut plan = empty();
        let types = types(&mut plan.types);
        plan.interface.requires = [
            (BOUND, interface(&types, [])),
            (OPEN, interface(&types, [field(types.int)])),
        ]
        .into();
        relations(&mut plan, &types);
        let state = inputs(&mut plan, &types);
        plan.policies.insert(
            CLAIM,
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
        receiver(&mut plan, &types, false);
        let value = |id| ValueId(id);
        let compare = pure(
            &mut plan,
            vec![types.number, types.number],
            types.number,
            vec![(
                Operation::NumberArithmetic {
                    op: Arithmetic::Subtract,
                    left: value(0),
                    right: value(1),
                },
                types.number,
            )],
            EffectSummary::default(),
        );
        let compare_by = pure(
            &mut plan,
            vec![types.int, types.int, types.int],
            types.int,
            vec![
                (
                    Operation::IntArithmetic {
                        op: Arithmetic::Subtract,
                        left: value(1),
                        right: value(2),
                    },
                    types.int,
                ),
                (
                    Operation::IntArithmetic {
                        op: Arithmetic::Multiply,
                        left: value(0),
                        right: value(3),
                    },
                    types.int,
                ),
            ],
            EffectSummary::default(),
        );
        let item_reads = EffectSummary {
            reads: ReadSummary {
                relations: [ITEMS].into(),
                fields: [DONE]
                    .into_iter()
                    .map(|field| FieldUse {
                        relation: ITEMS,
                        field,
                    })
                    .collect(),
                ..Default::default()
            },
            ..Default::default()
        };
        let done = pure(
            &mut plan,
            vec![types.item],
            types.bool,
            vec![(
                Operation::RowGet {
                    row: value(0),
                    field: DONE,
                },
                types.bool,
            )],
            item_reads,
        );
        queries(&mut plan, &types, done);
        let zero = ConstantId(plan.constants.len() as u32);
        plan.constants.push(Constant::Value {
            ty: types.int,
            value: Literal::Int { value: 0 },
        });
        let request = pure(
            &mut plan,
            vec![],
            types.int,
            vec![(Operation::Constant { constant: zero }, types.int)],
            EffectSummary::default(),
        );
        plan.effects.insert(
            REQUEST,
            EffectDef {
                sink: "example".into(),
                request,
                response: types.message,
                repeatable: false,
                receiver: RECEIVE,
                request_label: LabelExpr::Dynamic,
            },
        );
        let sub_plan = |site, target| SubPlanUse {
            site: SiteId([site; 32]),
            target,
            bindings: [(OPEN_INPUT, Binding::Constant { constant: zero })].into(),
            mode: SubPlanMode::Once,
        };
        plan.sub_plans = [
            (
                CHILD,
                sub_plan(
                    4,
                    SubPlanTarget::Plan {
                        hash: imported.verified().hash(),
                    },
                ),
            ),
            (
                CHILD_REF,
                sub_plan(7, SubPlanTarget::Reference { interface: OPEN }),
            ),
        ]
        .into();
        let mut parameters = vec![types.event];
        parameters.extend(state.inputs().iter().map(|id| plan.inputs[id].ty));
        Self {
            plan,
            types,
            state,
            parameters,
            compare,
            compare_by,
            imported,
        }
    }
}

impl Default for Schema {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_schema_is_a_verified_plan() {
        let schema = Schema::new();
        commonfabric_core_verify::verify_plan_with_imports(&schema.plan, &[&schema.imported])
            .expect("the schema without a generated handler verifies");
    }
}
