//! Verifies and executes detached array kernels lowered from local TypeScript.

use commonfabric_core_ir::function::{
    Arithmetic, Block, Comparison, Exit, Function, FunctionId, Instruction, Operation, Program,
    Type, Value, ValueId,
};
use commonfabric_core_oplib::{
    Fuel,
    collections::{Data, MAX_ELEMENTS},
    value::ScalarValue,
};
use commonfabric_core_reference::row_scalars::{FoldError, fold_numbers};
use commonfabric_core_verify::{VerifiedProgram, verify_program};
use serde::{Deserialize, Serialize};

use crate::callback::{Callback, Result, charge, require_type};

const MAX_KERNEL_UNITS: usize = 4096;
const MAX_EXPRESSION_DEPTH: usize = 16;
const MAX_EMITTED_SCALARS: usize = 64;

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Kernel {
    Fold { initial: Expr, step: Expr },
    FlatMap { body: ArrayExpr },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ArrayExpr {
    Literal {
        values: Vec<Expr>,
    },
    If {
        test: Expr,
        yes: Box<ArrayExpr>,
        no: Box<ArrayExpr>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Expr {
    Number {
        bits: String,
    },
    Arg {
        index: u16,
    },
    Binary {
        op: Binary,
        left: Box<Expr>,
        right: Box<Expr>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Binary {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

impl Binary {
    fn instruction(&self, left: ValueId, right: ValueId) -> (Type, Operation) {
        let arithmetic = match self {
            Self::Add => Arithmetic::Add,
            Self::Subtract => Arithmetic::Subtract,
            Self::Multiply => Arithmetic::Multiply,
            Self::Divide => Arithmetic::Divide,
            Self::Remainder => Arithmetic::Remainder,
            Self::Equal
            | Self::NotEqual
            | Self::Less
            | Self::LessEqual
            | Self::Greater
            | Self::GreaterEqual => {
                let comparison = match self {
                    Self::Equal => Comparison::Equal,
                    Self::NotEqual => Comparison::NotEqual,
                    Self::Less => Comparison::Less,
                    Self::LessEqual => Comparison::LessEqual,
                    Self::Greater => Comparison::Greater,
                    Self::GreaterEqual => Comparison::GreaterEqual,
                    _ => unreachable!("comparison subset"),
                };
                return (
                    Type::Bool,
                    Operation::NumberCompare(comparison, left, right),
                );
            }
        };
        (
            Type::Number,
            Operation::NumberArithmetic(arithmetic, left, right),
        )
    }
}

enum ArrayBody {
    Literal(Vec<FunctionId>),
    If {
        test: FunctionId,
        yes: Box<Self>,
        no: Box<Self>,
    },
}

impl ArrayBody {
    fn compile(body: ArrayExpr, functions: &mut Vec<Function>, depth: usize) -> Result<Self> {
        if depth >= MAX_EXPRESSION_DEPTH {
            return Err("invalid_kernel");
        }
        Ok(match body {
            ArrayExpr::Literal { values } => {
                if values.len() > MAX_EMITTED_SCALARS {
                    return Err("invalid_kernel");
                }
                Self::Literal(
                    values
                        .into_iter()
                        .map(|expr| function(expr, 2, Type::Number, functions))
                        .collect::<Result<_>>()?,
                )
            }
            ArrayExpr::If { test, yes, no } => Self::If {
                test: function(test, 2, Type::Bool, functions)?,
                yes: Box::new(Self::compile(*yes, functions, depth + 1)?),
                no: Box::new(Self::compile(*no, functions, depth + 1)?),
            },
        })
    }

    fn branch<'a>(
        &'a self,
        program: &VerifiedProgram<'_>,
        args: &[&Data],
        fuel: &mut Fuel,
    ) -> Result<&'a [FunctionId]> {
        match self {
            Self::Literal(ids) => Ok(ids),
            Self::If { test, yes, no } => match call(program, *test, args, fuel)? {
                Data::Scalar(ScalarValue::Bool(true)) => yes.branch(program, args, fuel),
                Data::Scalar(ScalarValue::Bool(false)) => no.branch(program, args, fuel),
                _ => unreachable!("verified test result"),
            },
        }
    }
}

fn function(
    expr: Expr,
    arity: u16,
    result: Type,
    functions: &mut Vec<Function>,
) -> Result<FunctionId> {
    if functions.len() >= MAX_EMITTED_SCALARS {
        return Err("invalid_kernel");
    }
    let mut instructions = Vec::new();
    let exit = Exit::Return(lower(expr, arity, &mut instructions, 0)?);
    let parameters = vec![Type::Number; usize::from(arity)];
    let id = FunctionId(functions.len() as u16);
    functions.push(Function {
        parameters: parameters.clone(),
        result,
        body: Block {
            parameters,
            instructions,
            exit,
        },
    });
    Ok(id)
}

fn lower(
    expr: Expr,
    arity: u16,
    instructions: &mut Vec<Instruction>,
    depth: usize,
) -> Result<ValueId> {
    if depth >= MAX_EXPRESSION_DEPTH {
        return Err("invalid_kernel");
    }
    let (result, operation) = match expr {
        Expr::Arg { index } if index < arity => return Ok(ValueId(index)),
        Expr::Arg { .. } => return Err("invalid_kernel"),
        Expr::Number { bits } => {
            let word = u64::from_str_radix(&bits, 16).map_err(|_| "invalid_kernel")?;
            if format!("{word:016x}") != bits {
                return Err("invalid_kernel");
            }
            (Type::Number, Operation::Constant(Value::Number(word)))
        }
        Expr::Binary { op, left, right } => {
            let left = lower(*left, arity, instructions, depth + 1)?;
            let right = lower(*right, arity, instructions, depth + 1)?;
            op.instruction(left, right)
        }
    };
    let id = ValueId(arity + instructions.len() as u16);
    instructions.push(Instruction { result, operation });
    Ok(id)
}

fn call(
    program: &VerifiedProgram<'_>,
    function: FunctionId,
    args: &[&Data],
    fuel: &mut Fuel,
) -> Result<Data> {
    Callback {
        callback: program.entry(function).expect("verified kernel entry"),
    }
    .call(args, fuel)
}

pub(super) fn run(inputs: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let [
        Data::Array(values),
        Data::Scalar(ScalarValue::String(kernel)),
    ] = inputs.as_slice()
    else {
        return Err("invalid_operands");
    };
    if kernel.len() > MAX_KERNEL_UNITS {
        return Err("invalid_kernel");
    }
    charge(fuel, (kernel.len() * 16 + values.len()).max(1) as u64)?;
    let source = String::from_utf16(kernel).map_err(|_| "invalid_kernel")?;
    let kernel: Kernel = serde_json::from_str(&source).map_err(|_| "invalid_kernel")?;
    if serde_json::to_string(&kernel).map_err(|_| "invalid_kernel")? != source {
        return Err("invalid_kernel");
    }
    for value in values {
        require_type(value, Type::Number)?;
    }
    let mut functions = Vec::new();
    match kernel {
        Kernel::Fold { initial, step } => {
            let initial = function(initial, 0, Type::Number, &mut functions)?;
            let step = function(step, 3, Type::Number, &mut functions)?;
            let program = Program { functions };
            let program = verify_program(&program).map_err(|_| "invalid_kernel")?;
            let Data::Scalar(ScalarValue::Number(initial)) = call(&program, initial, &[], fuel)?
            else {
                unreachable!("verified Number initializer");
            };
            let values = values.iter().map(|value| match value {
                Data::Scalar(ScalarValue::Number(bits)) => f64::from_bits(*bits),
                _ => unreachable!("checked Number input"),
            });
            let step = program.entry(step).expect("verified fold entry");
            fold_numbers(&step, values, f64::from_bits(initial), fuel)
                .map(Data::number)
                .map_err(|error| match error {
                    FoldError::Fuel => "fuel_exhausted",
                    FoldError::Size => "range_error",
                    FoldError::Step => "callback_fault",
                })
        }
        Kernel::FlatMap { body } => {
            let body = ArrayBody::compile(body, &mut functions, 0)?;
            if functions.is_empty() {
                // The only callback body with no scalar edges is [].
                return Ok(Data::Array(Vec::new()));
            }
            let program = Program { functions };
            let program = verify_program(&program).map_err(|_| "invalid_kernel")?;
            let mut output = Vec::new();
            for (index, value) in values.iter().enumerate() {
                charge(fuel, 1)?;
                let args = [value, &Data::number(index as f64)];
                let branch = body.branch(&program, &args, fuel)?;
                if output.len() + branch.len() > MAX_ELEMENTS {
                    return Err("range_error");
                }
                for entry in branch {
                    output.push(call(&program, *entry, &args, fuel)?);
                }
            }
            Ok(Data::Array(output))
        }
    }
}
