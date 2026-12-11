//! Hand-written and seeded executable plans for the two-build replay.

use commonfabric_core_ir::{
    function::{Type, Value},
    plan::{
        Arithmetic, Arm, Block, Branch, BranchKind, Exit, FunctionId, Instruction, LineageId,
        Operation, TypeId, ValueId,
    },
};

use super::PlanBuilder;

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
