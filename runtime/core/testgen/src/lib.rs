//! Deterministic scalar plan and one-fault case generation for verifier tests.

#![forbid(unsafe_code)]

use commonfabric_core_ir::function::{
    Arithmetic, Arm, Block, Comparison, Exit, Function, FunctionId, Instruction, Operation,
    Program, Type, Value, ValueId,
};

pub const SEEDS: std::ops::Range<u64> = 0..64;

#[derive(Clone, Copy, Debug)]
pub enum Fault {
    FutureSlot,
    WrongConditionType,
    BranchArity,
    OuterSlotInArm,
    MissingCallee,
    CallArity,
    WrongResult,
    YieldAtEntry,
}

impl Fault {
    pub const ALL: [Self; 8] = [
        Self::FutureSlot,
        Self::WrongConditionType,
        Self::BranchArity,
        Self::OuterSlotInArm,
        Self::MissingCallee,
        Self::CallArity,
        Self::WrongResult,
        Self::YieldAtEntry,
    ];
}

pub struct Case {
    pub program: Program,
    pub inputs: [i64; 3],
    pub expected: [i64; 3],
}

fn op(result: Type, operation: Operation) -> Instruction {
    Instruction { result, operation }
}

fn constant(value: i64) -> Instruction {
    op(Type::Int, Operation::Constant(Value::Int(value)))
}

fn function(parameters: Vec<Type>, instructions: Vec<Instruction>, exit: Exit) -> Function {
    Function {
        result: Type::Int,
        body: Block {
            parameters: parameters.clone(),
            instructions,
            exit,
        },
        parameters,
    }
}

/// Builds a callback with data-dependent control flow, arm-local slots, and a closed call.
pub fn generate(seed: u64) -> Case {
    use Arithmetic::{Add, Multiply, Subtract};
    use Type::{Bool, Int};
    use ValueId as Slot;

    let mut state = seed;
    let mut sample = || {
        // SplitMix64 keeps the corpus stable across targets and Rust versions.
        state = state.wrapping_add(0x9e3779b97f4a7c15);
        let mut mixed = state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((mixed ^ (mixed >> 31)) % 31) as i64 - 15
    };
    let (threshold, offset, factor) = (sample(), sample(), sample());
    let strict = seed & 1 == 0;
    let comparison = if strict {
        Comparison::Less
    } else {
        Comparison::LessEqual
    };
    let arm = |arithmetic| {
        Box::new(Arm {
            arguments: vec![Slot(0), Slot(3)],
            body: Block {
                parameters: vec![Int, Int],
                instructions: vec![op(
                    Int,
                    Operation::IntArithmetic(arithmetic, Slot(0), Slot(1)),
                )],
                exit: Exit::Yield(Slot(2)),
            },
        })
    };
    let entry = function(
        vec![Int],
        vec![
            constant(threshold),
            op(Bool, Operation::IntCompare(comparison, Slot(0), Slot(1))),
            constant(offset),
            op(
                Int,
                Operation::If {
                    condition: Slot(2),
                    yes: arm(Add),
                    no: arm(Subtract),
                },
            ),
            constant(factor),
            op(
                Int,
                Operation::Call {
                    function: FunctionId(1),
                    arguments: vec![Slot(4), Slot(5)],
                },
            ),
        ],
        Exit::Return(Slot(6)),
    );
    let scale = function(
        vec![Int, Int],
        vec![op(
            Int,
            Operation::IntArithmetic(Multiply, Slot(0), Slot(1)),
        )],
        Exit::Return(Slot(2)),
    );
    let inputs = [threshold - 1, threshold, threshold + 1];
    let expected = [
        (inputs[0] + offset) * factor,
        (inputs[1] + if strict { -offset } else { offset }) * factor,
        (inputs[2] - offset) * factor,
    ];
    Case {
        program: Program {
            functions: vec![entry, scale],
        },
        inputs,
        expected,
    }
}

impl Case {
    /// Alters one boundary in a clone of the valid callback.
    pub fn mutate(&self, fault: Fault) -> Program {
        use ValueId as Slot;

        let mut invalid = self.program.clone();
        let body = &mut invalid.functions[0].body;
        match fault {
            Fault::FutureSlot => {
                let Operation::IntCompare(_, _, right) = &mut body.instructions[1].operation else {
                    unreachable!("generated comparison")
                };
                *right = Slot(2);
            }
            Fault::WrongConditionType | Fault::BranchArity | Fault::OuterSlotInArm => {
                let Operation::If { condition, yes, .. } = &mut body.instructions[3].operation
                else {
                    unreachable!("generated branch")
                };
                match fault {
                    Fault::WrongConditionType => *condition = Slot(0),
                    Fault::BranchArity => {
                        yes.arguments.pop();
                    }
                    Fault::OuterSlotInArm => yes.body.exit = Exit::Yield(Slot(3)),
                    _ => unreachable!("branch fault"),
                }
            }
            Fault::MissingCallee | Fault::CallArity => {
                let Operation::Call {
                    function,
                    arguments,
                } = &mut body.instructions[5].operation
                else {
                    unreachable!("generated call")
                };
                if matches!(fault, Fault::MissingCallee) {
                    *function = FunctionId(2);
                } else {
                    arguments.pop();
                }
            }
            Fault::WrongResult => body.instructions[0].result = Type::Bool,
            Fault::YieldAtEntry => body.exit = Exit::Yield(Slot(6)),
        }
        invalid
    }
}
