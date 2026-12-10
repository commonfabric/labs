//! Checks the typed scalar function subset before reference execution.

#![forbid(unsafe_code)]

use commonfabric_core_ir::function::{Arm, Block, Exit, Function, Operation, Type, Value, ValueId};

const MAX_DEPTH: usize = 32;
const MAX_SLOTS: usize = 1_024;
const MAX_ITEMS: usize = 65_536;
const MAX_CONSTANT_UNITS: usize = 1_048_576;

/// Maximum size of a scalar string measured in its UTF-16 code units.
pub const MAX_STRING_UNITS: usize = 32_768;

/// The rule that caused a function to be refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejection {
    SizeLimit,
    BlockDepth,
    ParameterSignature,
    UndefinedValue,
    OperandType,
    ResultType,
    BranchSignature,
    InvalidExit,
    NonCanonicalNumber,
}

/// A read-only handle whose function passed verification.
pub struct VerifiedFunction<'a>(&'a Function);

impl<'a> VerifiedFunction<'a> {
    /// Exposes the verified function to an interpreter.
    pub fn function(&self) -> &'a Function {
        self.0
    }
}

/// Checks both arms and every operand in a structured function.
pub fn verify(function: &Function) -> Result<VerifiedFunction<'_>, Rejection> {
    if function.parameters.len() > MAX_SLOTS {
        return Err(Rejection::SizeLimit);
    }
    if function.parameters != function.body.parameters {
        return Err(Rejection::ParameterSignature);
    }
    let mut verifier = Verifier {
        result: function.result,
        remaining: MAX_ITEMS,
        constant_units: MAX_CONSTANT_UNITS,
    };
    verifier.block(&function.body, None, 0)?;
    Ok(VerifiedFunction(function))
}

/// Checks a constant or host-provided scalar value before it enters the interpreter.
pub fn verify_value(value: &Value) -> Result<(), Rejection> {
    match value {
        Value::Number(bits) if f64::from_bits(*bits).is_nan() && *bits != 0x7ff8_0000_0000_0000 => {
            Err(Rejection::NonCanonicalNumber)
        }
        Value::String(units) if units.len() > MAX_STRING_UNITS => Err(Rejection::SizeLimit),
        _ => Ok(()),
    }
}

struct Verifier {
    result: Type,
    remaining: usize,
    constant_units: usize,
}

impl Verifier {
    fn block(
        &mut self,
        block: &Block,
        yielded: Option<Type>,
        depth: usize,
    ) -> Result<(), Rejection> {
        if depth > MAX_DEPTH {
            return Err(Rejection::BlockDepth);
        }
        let Some(slots) = block.parameters.len().checked_add(block.instructions.len()) else {
            return Err(Rejection::SizeLimit);
        };
        if slots > MAX_SLOTS {
            return Err(Rejection::SizeLimit);
        }
        self.remaining = self
            .remaining
            .checked_sub(slots + 1)
            .ok_or(Rejection::SizeLimit)?;
        let mut types = block.parameters.clone();
        for instruction in &block.instructions {
            let result = match &instruction.operation {
                Operation::Constant(value) => {
                    verify_value(value)?;
                    if let Value::String(units) = value {
                        self.constant_units = self
                            .constant_units
                            .checked_sub(units.len())
                            .ok_or(Rejection::SizeLimit)?;
                    }
                    value.ty()
                }
                Operation::Not(value) => {
                    require(&types, *value, Type::Bool)?;
                    Type::Bool
                }
                Operation::IntArithmetic(_, left, right) => {
                    require(&types, *left, Type::Int)?;
                    require(&types, *right, Type::Int)?;
                    Type::Int
                }
                Operation::NumberArithmetic(_, left, right) => {
                    require(&types, *left, Type::Number)?;
                    require(&types, *right, Type::Number)?;
                    Type::Number
                }
                Operation::IntCompare(_, left, right) => {
                    require(&types, *left, Type::Int)?;
                    require(&types, *right, Type::Int)?;
                    Type::Bool
                }
                Operation::NumberCompare(_, left, right) => {
                    require(&types, *left, Type::Number)?;
                    require(&types, *right, Type::Number)?;
                    Type::Bool
                }
                Operation::StringLength(value) => {
                    require(&types, *value, Type::String)?;
                    Type::Int
                }
                Operation::If { condition, yes, no } => {
                    require(&types, *condition, Type::Bool)?;
                    self.arm(yes, &types, instruction.result, depth + 1)?;
                    self.arm(no, &types, instruction.result, depth + 1)?;
                    instruction.result
                }
            };
            if instruction.result != result {
                return Err(Rejection::ResultType);
            }
            types.push(result);
        }
        match block.exit {
            Exit::Yield(value) => require(&types, value, yielded.ok_or(Rejection::InvalidExit)?),
            Exit::Return(value) => require(&types, value, self.result),
            Exit::Fault(reason) => require(&types, reason, Type::String),
        }
    }

    fn arm(
        &mut self,
        arm: &Arm,
        outer: &[Type],
        yielded: Type,
        depth: usize,
    ) -> Result<(), Rejection> {
        if arm.arguments.len() != arm.body.parameters.len() {
            return Err(Rejection::BranchSignature);
        }
        if arm.arguments.len() > MAX_SLOTS {
            return Err(Rejection::SizeLimit);
        }
        for (&value, &ty) in arm.arguments.iter().zip(&arm.body.parameters) {
            let found = outer
                .get(usize::from(value.0))
                .ok_or(Rejection::UndefinedValue)?;
            if *found != ty {
                return Err(Rejection::BranchSignature);
            }
        }
        self.block(&arm.body, Some(yielded), depth)
    }
}

fn require(types: &[Type], index: ValueId, expected: Type) -> Result<(), Rejection> {
    if *types
        .get(usize::from(index.0))
        .ok_or(Rejection::UndefinedValue)?
        != expected
    {
        return Err(Rejection::OperandType);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_ir::function::{Arithmetic, Instruction};

    fn fixture() -> Function {
        let arm = |op| {
            Box::new(Arm {
                arguments: vec![ValueId(1), ValueId(2)],
                body: Block {
                    parameters: vec![Type::Int, Type::Int],
                    instructions: vec![Instruction {
                        result: Type::Int,
                        operation: Operation::IntArithmetic(op, ValueId(0), ValueId(1)),
                    }],
                    exit: Exit::Yield(ValueId(2)),
                },
            })
        };
        let parameters = vec![Type::Bool, Type::Int, Type::Int];
        Function {
            parameters: parameters.clone(),
            result: Type::Int,
            body: Block {
                parameters,
                instructions: vec![Instruction {
                    result: Type::Int,
                    operation: Operation::If {
                        condition: ValueId(0),
                        yes: arm(Arithmetic::Add),
                        no: arm(Arithmetic::Subtract),
                    },
                }],
                exit: Exit::Return(ValueId(3)),
            },
        }
    }

    fn reject(change: impl FnOnce(&mut Function), expected: Rejection) {
        let mut function = fixture();
        assert!(verify(&function).is_ok());
        change(&mut function);
        assert_eq!(verify(&function).err(), Some(expected));
    }

    #[test]
    fn rejects_one_bad_signature_operand_or_definition_at_a_time() {
        reject(
            |f| f.parameters[1] = Type::Number,
            Rejection::ParameterSignature,
        );
        reject(
            |f| f.body.exit = Exit::Return(ValueId(0)),
            Rejection::OperandType,
        );
        reject(
            |f| f.body.exit = Exit::Return(ValueId(4)),
            Rejection::UndefinedValue,
        );
        reject(
            |f| f.body.exit = Exit::Yield(ValueId(3)),
            Rejection::InvalidExit,
        );
        reject(
            |f| {
                f.body.instructions.push(Instruction {
                    result: Type::Int,
                    operation: Operation::Constant(Value::Bool(false)),
                })
            },
            Rejection::ResultType,
        );
        reject(
            |f| {
                f.body.instructions.push(Instruction {
                    result: Type::Number,
                    operation: Operation::Constant(Value::Number(0x7ff8_0000_0000_0001)),
                })
            },
            Rejection::NonCanonicalNumber,
        );
        reject(
            |f| {
                f.body.instructions.push(Instruction {
                    result: Type::String,
                    operation: Operation::Constant(Value::String(vec![0; MAX_STRING_UNITS + 1])),
                })
            },
            Rejection::SizeLimit,
        );
    }

    #[test]
    fn checks_both_arms_and_rejects_forward_reads() {
        let change_no = |f: &mut Function, change: fn(&mut Arm)| {
            let Operation::If { no, .. } = &mut f.body.instructions[0].operation else {
                unreachable!()
            };
            change(no);
        };
        reject(
            |f| {
                change_no(f, |no| {
                    no.arguments.pop();
                })
            },
            Rejection::BranchSignature,
        );
        reject(
            |f| {
                change_no(f, |no| {
                    no.arguments[1] = ValueId(0);
                })
            },
            Rejection::BranchSignature,
        );
        reject(
            |f| {
                change_no(f, |no| {
                    no.body.instructions[0].operation =
                        Operation::IntArithmetic(Arithmetic::Add, ValueId(0), ValueId(2));
                })
            },
            Rejection::UndefinedValue,
        );
        reject(
            |f| {
                change_no(f, |no| {
                    no.body.instructions[0].operation =
                        Operation::IntArithmetic(Arithmetic::Add, ValueId(0), ValueId(3));
                })
            },
            Rejection::UndefinedValue,
        );
        reject(
            |f| {
                change_no(f, |no| {
                    no.body.instructions[0].operation =
                        Operation::NumberArithmetic(Arithmetic::Add, ValueId(0), ValueId(1));
                })
            },
            Rejection::OperandType,
        );
        reject(
            |f| {
                f.body.instructions[0].result = Type::Bool;
            },
            Rejection::OperandType,
        );
    }

    #[test]
    fn bounds_structured_nesting_before_descending() {
        fn nested(depth: usize) -> Block {
            let parameters = vec![Type::Bool, Type::Int];
            if depth == 0 {
                return Block {
                    parameters,
                    instructions: vec![],
                    exit: Exit::Return(ValueId(1)),
                };
            }
            Block {
                parameters: parameters.clone(),
                instructions: vec![Instruction {
                    result: Type::Int,
                    operation: Operation::If {
                        condition: ValueId(0),
                        yes: Box::new(Arm {
                            arguments: vec![ValueId(0), ValueId(1)],
                            body: nested(depth - 1),
                        }),
                        no: Box::new(Arm {
                            arguments: vec![ValueId(1)],
                            body: Block {
                                parameters: vec![Type::Int],
                                instructions: vec![],
                                exit: Exit::Yield(ValueId(0)),
                            },
                        }),
                    },
                }],
                exit: Exit::Return(ValueId(2)),
            }
        }
        let fixture = |depth| Function {
            parameters: vec![Type::Bool, Type::Int],
            result: Type::Int,
            body: nested(depth),
        };
        assert!(verify(&fixture(MAX_DEPTH)).is_ok());
        assert_eq!(
            verify(&fixture(MAX_DEPTH + 1)).err(),
            Some(Rejection::BlockDepth)
        );
    }
}
