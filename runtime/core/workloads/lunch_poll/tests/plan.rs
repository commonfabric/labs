//! Hand-written executable for the tester's Lunch Poll oracle.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::{function::Value as Scalar, plan::*};
use commonfabric_core_workloads::{PlanBuilder, lunch_poll::Probe};

pub const PROFILES: RelationId = RelationId(1);
pub const OPTIONS: RelationId = RelationId(2);
pub const VOTES: RelationId = RelationId(3);
pub const CONTROL: RelationId = RelationId(4);

pub const ISSUER: FieldId = FieldId(16);
pub const VOTER: FieldId = FieldId(1);
pub const OPTION: FieldId = FieldId(2);
pub const COLOR: FieldId = FieldId(3);
pub const AT: FieldId = FieldId(4);
pub const DAY: FieldId = FieldId(5);
pub const TITLE: FieldId = FieldId(6);
pub const JOINED: FieldId = FieldId(7);
pub const SECRET: FieldId = FieldId(8);
pub const GRANT_VERSION: FieldId = FieldId(14);
pub const HOST: FieldId = FieldId(9);
pub const RED: FieldId = FieldId(10);
pub const GREEN: FieldId = FieldId(11);
pub const YELLOW: FieldId = FieldId(12);
pub const AVAILABLE: FieldId = FieldId(13);
pub const NAMED_PRINCIPAL: FieldId = FieldId(15);

pub const TALLY: HandlerId = HandlerId(0);
pub const OWN: HandlerId = HandlerId(1);
pub const CAST_NEW: HandlerId = HandlerId(2);
pub const CAST_EXISTING: HandlerId = HandlerId(3);
pub const CLEAR: HandlerId = HandlerId(4);

pub fn probe_handler(probe: Probe) -> HandlerId {
    HandlerId(
        5 + match probe {
            Probe::EarlyReturn => 0,
            Probe::OneArmAssignment => 1,
            Probe::Assertion => 2,
            Probe::Fuel => 3,
        },
    )
}

pub(super) fn required(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

pub(super) fn row(fields: impl IntoIterator<Item = (FieldId, TypeId)>) -> TypeDef {
    TypeDef::Row {
        fields: fields
            .into_iter()
            .map(|(field, ty)| (field, required(ty)))
            .collect(),
    }
}

fn reference(row_type: TypeId) -> TypeDef {
    TypeDef::Reference {
        kind: RefKind::RowRef { row_type },
    }
}

pub(super) struct Body {
    parameters: Vec<TypeId>,
    instructions: Vec<Instruction>,
    next: u32,
}

impl Body {
    pub(super) fn new(parameters: &[TypeId]) -> Self {
        Self {
            parameters: parameters.to_vec(),
            instructions: vec![],
            next: parameters.len() as u32,
        }
    }

    fn emit(&mut self, operation: Operation, result: Option<TypeId>) -> ValueId {
        let id = ValueId(self.next);
        self.next += 1;
        self.instructions.push(Instruction { result, operation });
        id
    }

    pub(super) fn value(&mut self, ty: TypeId, operation: Operation) -> ValueId {
        self.emit(operation, Some(ty))
    }

    pub(super) fn read(&mut self, ty: TypeId, row: u32, field: FieldId) -> ValueId {
        self.value(
            ty,
            Operation::RowGet {
                row: ValueId(row),
                field,
            },
        )
    }

    fn constant(&mut self, ty: TypeId, constant: ConstantId) -> ValueId {
        self.value(ty, Operation::Constant { constant })
    }

    fn eq(&mut self, ty: TypeId, left: ValueId, right: ValueId) -> ValueId {
        self.value(
            ty,
            Operation::IntCompare {
                op: Comparison::Equal,
                left,
                right,
            },
        )
    }

    pub(super) fn finish(self, exit: Exit) -> Block {
        Block {
            parameters: self.parameters,
            result: None,
            instructions: self.instructions,
            exit,
        }
    }

    fn arm(self, arguments: Vec<ValueId>, exit: Exit) -> Box<Arm> {
        Box::new(Arm {
            arguments,
            body: self.finish(exit),
        })
    }

    fn branch(&mut self, condition: ValueId, yes: Box<Arm>, no: Box<Arm>) {
        self.emit(Operation::If { condition, yes, no }, None);
    }
}

fn yield_unit() -> Exit {
    Exit::Yield { value: None }
}

pub(super) fn ret(value: ValueId) -> Exit {
    Exit::Return { value: Some(value) }
}

fn empty_arm() -> Box<Arm> {
    Body::new(&[]).arm(vec![], yield_unit())
}

struct Types {
    int: TypeId,
    boolean: TypeId,
    text: TypeId,
    unit: TypeId,
    empty: TypeId,
    profile: TypeId,
    option: TypeId,
    vote: TypeId,
    control: TypeId,
    cast: TypeId,
    counts: TypeId,
    contribution: TypeId,
    actor: TypeId,
    principal: TypeId,
    vote_ref: TypeId,
    profile_ref: TypeId,
}

struct Constants {
    zero: ConstantId,
    colors: [ConstantId; 3],
    tally_window: ConstantId,
    join: ConstantId,
    unavailable: ConstantId,
    assertion: ConstantId,
}

struct FixturePlan {
    plan: ExecutablePlan,
    types: Types,
    constants: Constants,
}

impl FixturePlan {
    fn intern(&mut self, ty: TypeDef) -> TypeId {
        if let Some(index) = self.plan.types.iter().position(|known| *known == ty) {
            return TypeId(index as u32);
        }
        let id = TypeId(self.plan.types.len() as u32);
        self.plan.types.push(ty);
        id
    }

    fn function(
        &mut self,
        body: Block,
        result: TypeId,
        kind: FunctionKind,
        effects: EffectSummary,
        locals: Vec<TypeId>,
    ) -> FunctionId {
        let signature = self.intern(TypeDef::Signature {
            parameters: body.parameters.clone(),
            result,
        });
        let id = FunctionId(self.plan.functions.len() as u32);
        self.plan.functions.push(Function {
            signature,
            kind,
            effects,
            locals,
            body,
            calls: BTreeSet::new(),
            result_label: LabelExpr::Dynamic,
        });
        id
    }

    fn handler(
        &mut self,
        id: HandlerId,
        body: Block,
        result: TypeId,
        mut effects: EffectSummary,
        locals: Vec<TypeId>,
        binding: Option<(TypeId, BTreeSet<FieldId>, BTreeSet<FieldId>)>,
    ) {
        let argument_row_type = body.parameters[0];
        let mut state = BTreeMap::new();
        if let Some((ty, reads, writes)) = binding {
            let input = InputId(id.0);
            effects.reads.inputs.insert(input);
            let parameter = ParameterId(1);
            if !reads.is_empty() {
                effects
                    .reads
                    .through_parameters
                    .insert(parameter, reads.clone());
            }
            if !writes.is_empty() {
                effects
                    .writes_through_parameters
                    .insert(parameter, writes.clone());
            }
            state.insert(parameter, input);
            self.plan.inputs.insert(
                input,
                InputDef {
                    wish: None,
                    scope: None,
                    ty,
                    kind: InputKind::Reference { reads, writes },
                    default: None,
                    requires_integrity: None,
                },
            );
        }
        let function = self.function(body, result, FunctionKind::Handler, effects.clone(), locals);
        self.plan.handlers.insert(
            id,
            HandlerDef {
                function,
                argument_row_type,
                result,
                state,
                exported_verb: None,
                bound: false,
                effects,
            },
        );
    }

    fn relation(&mut self, relation: RelationId, row_type: TypeId, kind: RowKind) {
        let TypeDef::Row { fields } = &self.plan.types[row_type.0 as usize] else {
            unreachable!()
        };
        let fields = fields
            .iter()
            .map(|(&id, ty)| {
                (
                    id,
                    FieldDef {
                        ty: ty.clone(),
                        nested_path: None,
                        storage: StorageClass::Column,
                        default: None,
                        floor: None,
                        write_ceiling: None,
                    },
                )
            })
            .collect();
        self.plan.relations.insert(
            relation,
            RelationDef {
                row_type,
                kind,
                scope: Scope::PerSpace,
                fields,
                owner_column: (relation == VOTES).then_some(ISSUER),
                policies: Default::default(),
                allow_skip: false,
                indexes: BTreeMap::new(),
                source: RelationSource::Stored,
            },
        );
    }

    fn query_reader(&mut self, id: HandlerId, nodes: Vec<QueryNode>, inputs: &[RelationId]) {
        let query = QueryId(id.0);
        let row_type = nodes.last().unwrap().row_type;
        let inputs = inputs
            .iter()
            .map(|&relation| ViewInput::Relation { relation })
            .collect::<BTreeSet<_>>();
        self.plan.queries.insert(
            query,
            QueryDef {
                parameters: vec![],
                output: edge(nodes.len() as u32 - 1, row_type),
                nodes,
                viewer_dependent: id == OWN,
                inputs: inputs.clone(),
                identity: ElementIdentity::Untraced,
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: vec![],
            },
        );
        self.plan.views.insert(
            ViewId(id.0),
            ViewDef {
                query,
                row_type,
                demand: Demand::Cold,
                inputs,
                kept: None,
                template: None,
                label: LabelExpr::Dynamic,
            },
        );
        let array = self.intern(TypeDef::Array { element: row_type });
        let mut body = Body::new(&[self.types.empty]);
        let result = body.value(
            array,
            Operation::Query {
                query,
                arguments: vec![],
                cardinality: Cardinality::Many,
            },
        );
        let mut effects = EffectSummary::default();
        effects.reads.queries.insert(query);
        self.handler(id, body.finish(ret(result)), array, effects, vec![], None);
    }

    fn queries(&mut self) {
        let Types {
            vote,
            int,
            boolean,
            option,
            counts,
            contribution,
            ..
        } = self.types;
        let mut key = Body::new(&[contribution]);
        let id = key.read(int, 0, OPTION);
        let key = self.function(
            key.finish(ret(id)),
            int,
            FunctionKind::Pure,
            EffectSummary::default(),
            vec![],
        );

        let aggregates = [GREEN, YELLOW, RED]
            .into_iter()
            .zip(self.constants.colors)
            .map(|(field, color)| {
                let mut predicate = Body::new(&[contribution]);
                let actual = predicate.read(int, 0, COLOR);
                let expected = predicate.constant(int, color);
                let matches = predicate.eq(boolean, actual, expected);
                let predicate = self.function(
                    predicate.finish(ret(matches)),
                    boolean,
                    FunctionKind::Pure,
                    EffectSummary::default(),
                    vec![],
                );
                (
                    field,
                    Aggregate {
                        kind: AggregateKind::Count,
                        value: None,
                        predicate: Some(predicate),
                        empty: None,
                    },
                )
            })
            .collect();

        // One neutral contributor keeps options with zero votes in the ranking.
        let baseline = self.contribution(OPTIONS, option, false);
        let mark = self.contribution(VOTES, vote, true);
        self.query_reader(
            TALLY,
            vec![
                node(vote, Operator::Scan { relation: VOTES }),
                node(option, Operator::Scan { relation: OPTIONS }),
                node(
                    contribution,
                    Operator::Map {
                        from: edge(1, option),
                        function: baseline,
                        sub_key: None,
                    },
                ),
                node(
                    contribution,
                    Operator::Map {
                        from: edge(0, vote),
                        function: mark,
                        sub_key: None,
                    },
                ),
                node(
                    contribution,
                    Operator::Union {
                        sources: vec![edge(3, contribution), edge(2, contribution)],
                    },
                ),
                node(
                    counts,
                    Operator::Group {
                        from: edge(4, contribution),
                        key,
                        aggregates,
                        site: SiteId([10; 32]),
                    },
                ),
                node(
                    counts,
                    Operator::Window {
                        from: edge(5, counts),
                        spec: Window {
                            order: [
                                (RED, Direction::Ascending),
                                (GREEN, Direction::Descending),
                                (OPTION, Direction::Ascending),
                            ]
                            .into_iter()
                            .map(|(field, direction)| OrderKey {
                                column: OrderColumn::Field { field },
                                direction,
                            })
                            .chain([OrderKey {
                                column: OrderColumn::RowIdentity,
                                direction: Direction::Ascending,
                            }])
                            .collect(),
                            anchor: WindowAnchor::Start,
                            direction: Direction::Ascending,
                            offset: None,
                            count: QueryArgument::Constant {
                                id: self.constants.tally_window,
                            },
                        },
                    },
                ),
            ],
            &[VOTES, OPTIONS],
        );
        self.query_reader(
            OWN,
            vec![node(vote, Operator::Scan { relation: VOTES })],
            &[VOTES],
        );
    }

    fn contribution(&mut self, relation: RelationId, input: TypeId, has_mark: bool) -> FunctionId {
        let mut body = Body::new(&[input]);
        let int = self.types.int;
        let id = body.read(int, 0, OPTION);
        let mut effects = EffectSummary::default();
        effects.reads.relations.insert(relation);
        effects.reads.fields.insert(FieldUse {
            relation,
            field: OPTION,
        });
        let color = if has_mark {
            effects.reads.fields.insert(FieldUse {
                relation,
                field: COLOR,
            });
            body.read(int, 0, COLOR)
        } else {
            body.constant(int, self.constants.zero)
        };
        let ty = self.types.contribution;
        let record = body.value(
            ty,
            Operation::RecordNew {
                fields: entries([(OPTION, id), (COLOR, color)]),
            },
        );
        self.function(
            body.finish(ret(record)),
            ty,
            FunctionKind::Pure,
            effects,
            vec![],
        )
    }

    fn assert_flag(&self, body: &mut Body, field: FieldId, reason: ConstantId) {
        let condition = body.read(self.types.boolean, 0, field);
        let mut denied = Body::new(&[]);
        let message = denied.constant(self.types.text, reason);
        let mut yes = Body::new(&[self.types.boolean]).arm(
            vec![condition],
            Exit::Yield {
                value: Some(ValueId(0)),
            },
        );
        let mut no = denied.arm(vec![], Exit::Fault { reason: message });
        yes.body.result = Some(self.types.boolean);
        no.body.result = Some(self.types.boolean);
        body.value(self.types.boolean, Operation::If { condition, yes, no });
    }

    fn cast_handlers(&mut self) {
        let Types {
            cast,
            int,
            boolean,
            unit,
            vote,
            vote_ref,
            actor,
            ..
        } = self.types;
        let mut new = Body::new(&[cast]);
        self.assert_flag(&mut new, JOINED, self.constants.join);
        self.assert_flag(&mut new, AVAILABLE, self.constants.unavailable);
        let fields = [VOTER, OPTION, COLOR, AT, DAY, ISSUER].map(|field| {
            (
                field,
                new.read(
                    if field == VOTER {
                        actor
                    } else if field == ISSUER {
                        self.types.principal
                    } else {
                        int
                    },
                    0,
                    field,
                ),
            )
        });
        let record = new.value(
            vote,
            Operation::RecordNew {
                fields: entries(fields),
            },
        );
        new.value(
            vote_ref,
            Operation::RowCreate {
                relation: VOTES,
                site: SiteId([21; 32]),
                record,
            },
        );
        self.handler(
            CAST_NEW,
            new.finish(Exit::Return { value: None }),
            unit,
            EffectSummary {
                creates: BTreeSet::from([VOTES]),
                ..Default::default()
            },
            vec![],
            None,
        );

        let mut existing = Body::new(&[cast, vote_ref]);
        self.assert_flag(&mut existing, JOINED, self.constants.join);
        self.assert_flag(&mut existing, AVAILABLE, self.constants.unavailable);
        let color = existing.read(int, 0, COLOR);
        let at = existing.read(int, 0, AT);
        let day = existing.read(int, 0, DAY);
        let old_color = existing.read(int, 1, COLOR);
        let old_day = existing.read(int, 1, DAY);
        let same_color = existing.eq(boolean, color, old_color);
        let same_day = existing.eq(boolean, day, old_day);
        let mut on_same_color = Body::new(&[boolean, vote_ref]);
        let mut remove = Body::new(&[vote_ref]);
        remove.emit(Operation::RowRemove { row: ValueId(0) }, None);
        on_same_color.branch(
            ValueId(0),
            remove.arm(vec![ValueId(1)], Exit::Return { value: None }),
            empty_arm(),
        );
        existing.branch(
            same_color,
            on_same_color.arm(vec![same_day, ValueId(1)], yield_unit()),
            empty_arm(),
        );
        for (field, value) in [(COLOR, color), (AT, at), (DAY, day)] {
            existing.emit(
                Operation::RowSet {
                    row: ValueId(1),
                    field,
                    value,
                },
                None,
            );
        }
        self.handler(
            CAST_EXISTING,
            existing.finish(Exit::Return { value: None }),
            unit,
            EffectSummary {
                removes: BTreeSet::from([VOTES]),
                ..Default::default()
            },
            vec![],
            Some((
                vote_ref,
                BTreeSet::from([COLOR, DAY]),
                BTreeSet::from([COLOR, AT, DAY]),
            )),
        );

        let mut clear = Body::new(&[self.types.empty, vote_ref]);
        clear.emit(Operation::RowRemove { row: ValueId(1) }, None);
        self.handler(
            CLEAR,
            clear.finish(Exit::Return { value: None }),
            unit,
            EffectSummary {
                removes: BTreeSet::from([VOTES]),
                ..Default::default()
            },
            vec![],
            Some((vote_ref, BTreeSet::new(), BTreeSet::new())),
        );
    }

    fn probes(&mut self) {
        let Types {
            int,
            boolean,
            text,
            unit,
            cast,
            actor,
            profile_ref,
            ..
        } = self.types;
        let cast_new = self.plan.handlers[&CAST_NEW].function;
        for probe in [
            Probe::EarlyReturn,
            Probe::OneArmAssignment,
            Probe::Assertion,
            Probe::Fuel,
        ] {
            let mut body = Body::new(&[cast, profile_ref]);
            let zero = body.constant(int, self.constants.zero);
            let field = body.read(int, 1, SECRET);
            let matches = body.eq(boolean, field, zero);
            let mut arm = Body::new(&[]);
            let mut locals = vec![];
            let exit = match probe {
                Probe::EarlyReturn => Exit::Return { value: None },
                Probe::OneArmAssignment => {
                    locals.push(int);
                    let initial = body.read(int, 0, COLOR);
                    body.emit(
                        Operation::LocalSet {
                            local: LocalId(0),
                            value: initial,
                        },
                        None,
                    );
                    let red = arm.constant(int, self.constants.colors[2]);
                    arm.emit(
                        Operation::LocalSet {
                            local: LocalId(0),
                            value: red,
                        },
                        None,
                    );
                    yield_unit()
                }
                Probe::Assertion => {
                    let reason = arm.constant(text, self.constants.assertion);
                    Exit::Fault { reason }
                }
                Probe::Fuel => {
                    for _ in 0..12 {
                        arm.constant(int, self.constants.zero);
                    }
                    yield_unit()
                }
            };
            body.branch(matches, arm.arm(vec![], exit), empty_arm());

            let mut continuation = Body::new(&[cast]);
            let argument = if probe == Probe::OneArmAssignment {
                let mark = continuation.value(int, Operation::LocalGet { local: LocalId(0) });
                let mut fields = vec![(COLOR, mark)];
                for (field, ty) in [
                    (VOTER, actor),
                    (OPTION, int),
                    (AT, int),
                    (DAY, int),
                    (JOINED, boolean),
                    (AVAILABLE, boolean),
                    (NAMED_PRINCIPAL, int),
                    (ISSUER, self.types.principal),
                ] {
                    fields.push((field, continuation.read(ty, 0, field)));
                }
                fields.sort_by_key(|(field, _)| *field);
                continuation.value(
                    cast,
                    Operation::RecordNew {
                        fields: entries(fields),
                    },
                )
            } else {
                ValueId(0)
            };
            continuation.emit(
                Operation::Call {
                    function: cast_new,
                    arguments: vec![argument],
                },
                None,
            );
            body.emit(
                Operation::Block {
                    arm: continuation.arm(vec![ValueId(0)], yield_unit()),
                },
                None,
            );
            let id = probe_handler(probe);
            self.handler(
                id,
                body.finish(Exit::Return { value: None }),
                unit,
                self.plan.handlers[&CAST_NEW].effects.clone(),
                locals,
                Some((profile_ref, BTreeSet::from([SECRET]), BTreeSet::new())),
            );
            let function = self.plan.handlers[&id].function;
            self.plan.functions[function.0 as usize]
                .calls
                .insert(cast_new);
        }
    }
}

fn entries(fields: impl IntoIterator<Item = (FieldId, ValueId)>) -> Vec<RecordEntry> {
    fields
        .into_iter()
        .map(|(field, value)| RecordEntry {
            field: field.0,
            value,
        })
        .collect()
}

fn edge(id: u32, row_type: TypeId) -> QueryEdge {
    QueryEdge {
        node: NodeId(id),
        row_type,
    }
}

fn node(row_type: TypeId, operator: Operator) -> QueryNode {
    QueryNode { row_type, operator }
}

pub fn executable(tally_window: u32) -> ExecutablePlan {
    let mut builder = PlanBuilder::new(LineageId([31; 32]));
    let int = builder.ty(TypeDef::Int);
    let boolean = builder.ty(TypeDef::Bool);
    let text = builder.ty(TypeDef::String);
    let unit = builder.ty(TypeDef::Unit);
    let profile = builder.ty(row([
        (VOTER, int),
        (JOINED, boolean),
        (SECRET, int),
        (GRANT_VERSION, int),
    ]));
    let actor = builder.ty(reference(profile));
    let principal = builder.ty(TypeDef::Principal);
    let vote_fields = [
        (ISSUER, principal),
        (VOTER, actor),
        (OPTION, int),
        (COLOR, int),
        (AT, int),
        (DAY, int),
    ];
    let vote = builder.ty(row(vote_fields));
    let types = Types {
        principal,
        int,
        boolean,
        text,
        unit,
        profile,
        vote,
        actor,
        empty: builder.ty(row([])),
        contribution: builder.ty(row([(OPTION, int), (COLOR, int)])),
        option: builder.ty(row([(OPTION, int), (TITLE, text)])),
        control: builder.ty(row([(HOST, int), (DAY, int)])),
        cast: builder.ty(row(vote_fields.into_iter().chain([
            (JOINED, boolean),
            (AVAILABLE, boolean),
            (NAMED_PRINCIPAL, int),
        ]))),
        counts: builder.ty(row([
            (OPTION, int),
            (GREEN, int),
            (YELLOW, int),
            (RED, int),
        ])),
        vote_ref: builder.ty(reference(vote)),
        profile_ref: actor,
    };
    let constants = Constants {
        zero: builder.constant(Scalar::Int(0)),
        colors: [1, 2, 3].map(|color| builder.constant(Scalar::Int(color))),
        tally_window: builder.constant(Scalar::Int(tally_window.into())),
        join: builder.constant(Scalar::String(
            "Join the poll before voting.".encode_utf16().collect(),
        )),
        unavailable: builder.constant(Scalar::String(
            "Option unavailable.".encode_utf16().collect(),
        )),
        assertion: builder.constant(Scalar::String(
            "The hidden comparison was equal.".encode_utf16().collect(),
        )),
    };
    let mut fixture = FixturePlan {
        plan: builder.finish(),
        types,
        constants,
    };
    for (relation, ty, kind) in [
        (PROFILES, fixture.types.profile, RowKind::Record),
        (OPTIONS, fixture.types.option, RowKind::Record),
        (
            VOTES,
            fixture.types.vote,
            RowKind::Statement { subject: VOTER },
        ),
        (CONTROL, fixture.types.control, RowKind::Record),
    ] {
        fixture.relation(relation, ty, kind);
    }
    fixture.plan.header.execution_profile = commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE;
    fixture.queries();
    fixture.cast_handlers();
    fixture.probes();
    fixture.plan
}
