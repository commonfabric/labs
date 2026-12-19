//! Verified scalar operations shared by the compiled-row expression adapter.

use std::sync::LazyLock;

use commonfabric_core_ir::function::{
    Arithmetic, Block, Exit, Function, FunctionId, Instruction, Operation, Program, Type, Value,
    ValueId, codec,
};
use commonfabric_core_oplib::{Fuel, collections::MAX_ELEMENTS, numeric};
use commonfabric_core_verify::{InstalledProgram, VerifiedFunction};

use super::{ConfidentialityKernel, Labeled, RunFault, interpret};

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

// The row adapter supplies two decoded integers and consumes only the scalar
// result. Resolve the verified one-instruction entry once, then call the
// interpreter's numeric kernel directly for each row.
fn binary_integer(operation: Arithmetic) -> numeric::Arithmetic {
    let operator = Operator::install(single(
        vec![Type::Int, Type::Int],
        Type::Int,
        Operation::IntArithmetic(operation, ValueId(0), ValueId(1)),
    ));
    let entry = operator
        .program
        .entry(FunctionId(0))
        .expect("built-in integer entry");
    let [
        Instruction {
            operation: Operation::IntArithmetic(op, ValueId(0), ValueId(1)),
            ..
        },
    ] = entry.function().body.instructions.as_slice()
    else {
        unreachable!("built-in integer entry has one binary instruction")
    };
    super::numeric_op(*op)
}

static ADD: LazyLock<numeric::Arithmetic> = LazyLock::new(|| binary_integer(Arithmetic::Add));
static SUBTRACT: LazyLock<numeric::Arithmetic> =
    LazyLock::new(|| binary_integer(Arithmetic::Subtract));
static MULTIPLY: LazyLock<numeric::Arithmetic> =
    LazyLock::new(|| binary_integer(Arithmetic::Multiply));
static REMAINDER: LazyLock<numeric::Arithmetic> =
    LazyLock::new(|| binary_integer(Arithmetic::Remainder));
static DIVIDE: LazyLock<numeric::Arithmetic> = LazyLock::new(|| binary_integer(Arithmetic::Divide));
static NOT: LazyLock<Operator> = LazyLock::new(|| {
    Operator::install(single(
        vec![Type::Bool],
        Type::Bool,
        Operation::Not(ValueId(0)),
    ))
});

/// Evaluates addition after the caller has checked and decoded JSON arguments.
pub fn add_integer(left: i64, right: i64) -> Option<i64> {
    integer_arithmetic(Arithmetic::Add, left, right)
}

/// Evaluates one verified integer operation on decoded row operands.
pub fn integer_arithmetic(operation: Arithmetic, left: i64, right: i64) -> Option<i64> {
    let operator = match operation {
        Arithmetic::Add => &ADD,
        Arithmetic::Subtract => &SUBTRACT,
        Arithmetic::Multiply => &MULTIPLY,
        Arithmetic::Divide => &DIVIDE,
        Arithmetic::Remainder => &REMAINDER,
    };
    operator.integer(left, right, &mut Fuel::new(32)).ok()
}

/// Failure of a verified binary64 array fold.
#[derive(Debug, Eq, PartialEq)]
pub enum FoldError {
    Fuel,
    Size,
    Step,
}

static NUMBER_ADD: LazyLock<Operator> = LazyLock::new(|| {
    Operator::install(single(
        vec![Type::Number, Type::Number, Type::Number],
        Type::Number,
        Operation::NumberArithmetic(Arithmetic::Add, ValueId(0), ValueId(1)),
    ))
});

/// Runs the installed direct addition reducer in input order.
pub fn sum_numbers(
    values: impl IntoIterator<Item = f64>,
    fuel: &mut Fuel,
) -> Result<f64, FoldError> {
    fold_numbers(
        &NUMBER_ADD
            .program
            .entry(FunctionId(0))
            .expect("verified addition entry"),
        values,
        0.0,
        fuel,
    )
}

/// Folds with the verified numeric accumulator, input, and index function.
pub fn fold_numbers(
    step: &VerifiedFunction<'_>,
    values: impl IntoIterator<Item = f64>,
    mut state: f64,
    fuel: &mut Fuel,
) -> Result<f64, FoldError> {
    for (index, value) in values.into_iter().enumerate() {
        if index >= MAX_ELEMENTS {
            return Err(FoldError::Size);
        }
        fuel.charge(1).map_err(|_| FoldError::Fuel)?;
        let args = [state, value, index as f64].map(|value| Labeled {
            value: Value::Number(value.to_bits()),
            label: Vec::new(),
        });
        let run = interpret(step, &args, fuel.remaining(), &ConfidentialityKernel)
            .map_err(|_| FoldError::Step)?;
        fuel.charge(run.fuel.value).map_err(|_| FoldError::Fuel)?;
        let result = run.result.map_err(|fault| match fault.value {
            RunFault::FuelExhausted => FoldError::Fuel,
            _ => FoldError::Step,
        })?;
        let Value::Number(bits) = result.value else {
            return Err(FoldError::Step);
        };
        state = f64::from_bits(bits);
    }
    Ok(state)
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
    fn numeric_fold_preserves_left_to_right_rounding_and_charges_steps() {
        let samples = [9_007_199_254_740_991.0, 2.0, -9_007_199_254_740_991.0];
        let mut fuel = Fuel::new(128);
        assert_eq!(sum_numbers(samples, &mut fuel), Ok(1.0));
        assert!(fuel.remaining() < 128);
        assert_eq!(
            sum_numbers(samples, &mut Fuel::new(1)),
            Err(FoldError::Fuel)
        );
    }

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
