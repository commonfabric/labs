//! Hand-written and seeded executable plans for the two-build replay.

use commonfabric_core_ir::{
    function::{Type, Value},
    plan::{
        Arithmetic, Arm, AtomParameter, Block, Branch, BranchKind, Confidentiality, ContextValue,
        Exit, FieldId, FieldUse, FlowCheck, FlowPair, FunctionId, Instruction, IntegrityExpr,
        LabelExpr, LineageId, Operation, ParameterId, PolicyAtom, PolicyClause, PolicyDef,
        PolicyId, RelationId, TypeId, ValueId, atom_kind,
    },
};

use super::PlanBuilder;

/// A portable CORE-99 request covering static, contextual, and unresolved flows.
pub fn sample_flow_check(unknown_policy: bool) -> FlowCheck {
    let declared = |id| LabelExpr::Declared {
        policy: PolicyId(id),
    };
    let joined = |terms| LabelExpr::Join { terms };
    let atom = |kind, parameter| PolicyAtom {
        kind,
        parameters: vec![parameter],
        guards: Default::default(),
        evidence: Default::default(),
    };
    let user = atom(
        atom_kind::USER,
        AtomParameter::Principal {
            value: "did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL".into(),
        },
    );
    let expiry = atom(atom_kind::EXPIRES, AtomParameter::Time { ticks: 30 });
    let mut guarded = user.clone();
    guarded.guards.insert(
        0,
        AtomParameter::Context {
            value: ContextValue::Principal,
        },
    );
    let policy = |clauses, integrity| PolicyDef {
        confidentiality: Confidentiality { clauses },
        integrity,
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    };
    let confidentiality = |atom| {
        policy(
            [PolicyClause {
                alternatives: [atom].into(),
            }]
            .into(),
            IntegrityExpr::None,
        )
    };
    let policies = [
        (PolicyId(4), policy(Default::default(), IntegrityExpr::None)),
        (PolicyId(42), confidentiality(user.clone())),
        (PolicyId(80), confidentiality(expiry)),
        (PolicyId(255), confidentiality(guarded)),
        (
            PolicyId(256),
            policy(Default::default(), IntegrityExpr::Atom { atom: user }),
        ),
    ]
    .into();
    let pairs = if unknown_policy {
        vec![(joined(vec![LabelExpr::Dynamic, declared(99)]), declared(4))]
    } else {
        vec![
            (joined(vec![declared(4), declared(42)]), declared(4)),
            (declared(4), declared(42)),
            (declared(42), declared(42)),
            (
                joined(vec![
                    declared(42),
                    joined(vec![
                        LabelExpr::Dynamic,
                        LabelExpr::Param {
                            parameter: ParameterId(7),
                        },
                    ]),
                ]),
                declared(4),
            ),
            (declared(4), declared(80)),
            (declared(4), declared(255)),
            (declared(256), declared(4)),
            (
                LabelExpr::Field {
                    field: FieldUse {
                        relation: RelationId(1),
                        field: FieldId(2),
                    },
                },
                declared(4),
            ),
            (
                LabelExpr::Existence {
                    relation: RelationId(1),
                },
                declared(4),
            ),
            (
                LabelExpr::Context {
                    value: ContextValue::Time,
                },
                declared(4),
            ),
        ]
    };
    FlowCheck {
        policies,
        pairs: pairs
            .into_iter()
            .map(|(source, destination)| FlowPair {
                source,
                destination,
            })
            .collect(),
    }
}

/// A plan exercising selection, text, exact integer division, and a loop.
pub fn sample_plan() -> commonfabric_core_ir::plan::ExecutablePlan {
    let mut plan = PlanBuilder::new(LineageId([1; 32]));
    let boolean = plan.scalar(Type::Bool);
    let int = plan.scalar(Type::Int);
    let string = plan.scalar(Type::String);
    let arm = |argument| {
        Box::new(Arm {
            arguments: vec![ValueId(argument)],
            body: Block {
                parameters: vec![int],
                result: Some(int),
                instructions: vec![],
                exit: Exit::Yield {
                    value: Some(ValueId(0)),
                },
            },
        })
    };
    plan.pure(
        int,
        returning(
            vec![boolean, int, int],
            vec![Instruction {
                result: Some(int),
                operation: Operation::If {
                    condition: ValueId(0),
                    yes: arm(1),
                    no: arm(2),
                },
            }],
            3,
        ),
        [],
    );
    plan.pure(string, returning(vec![string], vec![], 0), []);
    plan.pure(
        int,
        returning(
            vec![int, int],
            vec![binary(Arithmetic::Divide, int, 0, 1)],
            2,
        ),
        [],
    );
    let one = plan.constant(Value::Int(1));
    let leave = |value| Exit::Branch {
        target: Branch {
            depth: 0,
            kind: BranchKind::Leave,
            arguments: vec![ValueId(value)],
        },
    };
    let arm = |argument, exit| {
        Box::new(Arm {
            arguments: vec![ValueId(argument)],
            body: Block {
                parameters: vec![int],
                result: Some(int),
                instructions: vec![],
                exit,
            },
        })
    };
    plan.pure(
        int,
        returning(
            vec![boolean, int, int],
            vec![Instruction {
                result: Some(int),
                operation: Operation::Loop {
                    initial: vec![ValueId(0), ValueId(1), ValueId(2)],
                    body: Box::new(Block {
                        parameters: vec![boolean, int, int],
                        result: Some(int),
                        instructions: vec![
                            Instruction {
                                result: Some(int),
                                operation: Operation::If {
                                    condition: ValueId(0),
                                    yes: arm(1, leave(0)),
                                    no: arm(
                                        2,
                                        Exit::Yield {
                                            value: Some(ValueId(0)),
                                        },
                                    ),
                                },
                            },
                            Instruction {
                                result: Some(int),
                                operation: Operation::Constant { constant: one },
                            },
                            binary(Arithmetic::Add, int, 3, 4),
                        ],
                        exit: leave(5),
                    }),
                },
            }],
            3,
        ),
        [],
    );
    plan.finish()
}

/// Builds a closed table of generated functions seeded by the replay host.
/// Each function combines a generated constant and arithmetic with a call.
pub fn generated_plan(seed: u32) -> commonfabric_core_ir::plan::ExecutablePlan {
    let mut plan = PlanBuilder::new(LineageId([2; 32]));
    let int = plan.scalar(Type::Int);
    let mut state = seed;
    for _ in 0..32 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let constant = plan.constant(Value::Int(i64::from((state >> 16) % 17) + 1));
        let op = match (state >> 24) % 4 {
            0 => Arithmetic::Add,
            1 => Arithmetic::Subtract,
            2 => Arithmetic::Multiply,
            _ => Arithmetic::Remainder,
        };
        let helper = plan.pure(
            int,
            returning(
                vec![int],
                vec![
                    Instruction {
                        result: Some(int),
                        operation: Operation::Constant { constant },
                    },
                    binary(op, int, 0, 1),
                ],
                2,
            ),
            [],
        );
        add_entry(&mut plan, int, helper);
    }
    plan.finish()
}

fn add_entry(plan: &mut PlanBuilder, int: TypeId, helper: FunctionId) {
    plan.pure(
        int,
        returning(
            vec![int, int],
            vec![
                Instruction {
                    result: Some(int),
                    operation: Operation::Call {
                        function: helper,
                        arguments: vec![ValueId(0)],
                    },
                },
                binary(Arithmetic::Add, int, 2, 1),
            ],
            3,
        ),
        [helper],
    );
}

fn returning(parameters: Vec<TypeId>, instructions: Vec<Instruction>, slot: u32) -> Block {
    Block {
        parameters,
        result: None,
        instructions,
        exit: Exit::Return {
            value: Some(ValueId(slot)),
        },
    }
}

fn binary(op: Arithmetic, ty: TypeId, left: u32, right: u32) -> Instruction {
    Instruction {
        result: Some(ty),
        operation: Operation::IntArithmetic {
            op,
            left: ValueId(left),
            right: ValueId(right),
        },
    }
}
