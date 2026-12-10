//! Verified scalar operations shared by the compiled-row expression adapter.

use std::sync::LazyLock;

use commonfabric_core_ir::function::{
    Arithmetic, Block, Exit, Function, Instruction, Operation, Type, Value, ValueId,
};
use commonfabric_core_verify::{VerifiedFunction, verify};

use super::{ConfidentialityKernel, Labeled, interpret};

struct Operator {
    program: VerifiedFunction<'static>,
}

impl Operator {
    fn install(function: &'static Function) -> Self {
        Self {
            program: verify(function).expect("built-in scalar instruction must verify"),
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
        interpret(&self.program, &arguments, 32, &ConfidentialityKernel)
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

static ADD_FUNCTION: LazyLock<Function> = LazyLock::new(|| {
    single(
        vec![Type::Int, Type::Int],
        Type::Int,
        Operation::IntArithmetic(Arithmetic::Add, ValueId(0), ValueId(1)),
    )
});
static NOT_FUNCTION: LazyLock<Function> =
    LazyLock::new(|| single(vec![Type::Bool], Type::Bool, Operation::Not(ValueId(0))));
static ADD: LazyLock<Operator> = LazyLock::new(|| Operator::install(&ADD_FUNCTION));
static NOT: LazyLock<Operator> = LazyLock::new(|| Operator::install(&NOT_FUNCTION));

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
