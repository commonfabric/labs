//! Verified scalar operations shared by the compiled-row expression adapter.

use std::sync::LazyLock;

use commonfabric_core_ir::function::{
    Arithmetic, Block, Exit, Function, FunctionId, Instruction, Operation, Program, Type, Value,
    ValueId, codec,
};
use commonfabric_core_verify::InstalledProgram;

use super::{ConfidentialityKernel, Labeled, interpret};

struct Operator {
    program: InstalledProgram,
}

impl Operator {
    fn install(function: Function) -> Self {
        let module = Program {
            functions: vec![function],
        };
        let bytes = codec::encode(&module).expect("built-in scalar module must encode");
        Self {
            program: InstalledProgram::install(&bytes).expect("built-in scalar module must verify"),
        }
    }

    fn run(&self, arguments: impl IntoIterator<Item = Value>) -> Option<Value> {
        let arguments: Vec<_> = arguments
            .into_iter()
            .map(|value| Labeled {
                value,
                label: Vec::new(),
            })
            .collect();
        let entry = self
            .program
            .entry(FunctionId(0))
            .expect("built-in scalar entry");
        interpret(&entry, &arguments, 32, &ConfidentialityKernel)
            .ok()?
            .result
            .ok()
            .map(|labeled| labeled.value)
    }
}

fn single(parameters: Vec<Type>, result: Type, operation: Operation) -> Function {
    let result_id = ValueId(parameters.len().try_into().expect("built-in scalar arity"));
    Function {
        parameters: parameters.clone(),
        result,
        body: Block {
            parameters,
            instructions: vec![Instruction { result, operation }],
            exit: Exit::Return(result_id),
        },
    }
}

static ADD: LazyLock<Operator> = LazyLock::new(|| {
    Operator::install(single(
        vec![Type::Int, Type::Int],
        Type::Int,
        Operation::IntArithmetic(Arithmetic::Add, ValueId(0), ValueId(1)),
    ))
});
static NOT: LazyLock<Operator> = LazyLock::new(|| {
    Operator::install(single(
        vec![Type::Bool],
        Type::Bool,
        Operation::Not(ValueId(0)),
    ))
});

/// Evaluates addition after the caller has checked and decoded JSON arguments.
pub fn add_integer(left: i64, right: i64) -> Option<i64> {
    let Value::Int(result) = ADD.run([Value::Int(left), Value::Int(right)])? else {
        unreachable!("verified addition returns an integer");
    };
    Some(result)
}

/// Evaluates boolean negation for the row expression adapter.
pub fn negate_bool(input: bool) -> bool {
    match NOT.run([Value::Bool(input)]) {
        Some(Value::Bool(result)) => result,
        _ => unreachable!("verified negation always returns a boolean within fuel"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_builtin_fuel_covers_addition_and_negation() {
        assert_eq!(add_integer(0, 1), Some(1));
        assert_eq!(add_integer(i64::MAX, 1), None);
        assert!(negate_bool(false));
        assert!(!negate_bool(true));
    }
}

#[cfg(test)]
mod canonical_install_tests {
    use super::*;
    use commonfabric_core_ir::function::Arm;
    use commonfabric_core_verify::{InstallError, Rejection};

    #[test]
    fn canonical_module_executes_a_verified_call_and_conditional() {
        let arm = |value| {
            Box::new(Arm {
                arguments: Vec::new(),
                body: Block {
                    parameters: Vec::new(),
                    instructions: vec![Instruction {
                        result: Type::Int,
                        operation: Operation::Constant(Value::Int(value)),
                    }],
                    exit: Exit::Yield(ValueId(0)),
                },
            })
        };
        let supplier = single(
            vec![Type::Bool],
            Type::Int,
            Operation::If {
                condition: ValueId(0),
                yes: arm(7),
                no: arm(12),
            },
        );
        let entry = single(
            vec![Type::Bool],
            Type::Int,
            Operation::Call {
                function: FunctionId(1),
                arguments: vec![ValueId(0)],
            },
        );
        let mut module = Program {
            functions: vec![entry, supplier],
        };
        let bytes = codec::encode(&module).unwrap();
        let installed = InstalledProgram::install(&bytes).unwrap();
        assert_eq!(installed.digest(), codec::hash(&module).unwrap());
        let entry = installed.entry(FunctionId(0)).unwrap();
        for (condition, expected) in [(true, 7), (false, 12)] {
            let observed = interpret(
                &entry,
                &[Labeled {
                    value: Value::Bool(condition),
                    label: Vec::new(),
                }],
                32,
                &ConfidentialityKernel,
            )
            .unwrap()
            .result
            .unwrap();
            assert_eq!(observed.value, Value::Int(expected));
        }
        module.functions[0].body.instructions[0].operation = Operation::Call {
            function: FunctionId(2),
            arguments: vec![ValueId(0)],
        };
        let invalid = codec::encode(&module).unwrap();
        assert!(matches!(
            InstalledProgram::install(&invalid),
            Err(InstallError::Verification(Rejection::UnresolvedFunction))
        ));
    }
}
