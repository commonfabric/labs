//! Evaluates authored binary64 expressions before crossing a JSON value boundary.

use commonfabric_core_oplib::{
    Fuel,
    numeric::{Arithmetic, Predicate, Relation, Unary, extremum},
};
use serde_json::{Number, Value};

use super::{
    Context, LocalValue, NUMBER_FOLD_FUEL, Result, Row,
    expression::{Expr, array, eval, string, verify_keys},
    failure, invalid, safe_integer,
};

pub(super) struct Numeric {
    pub(super) args: Vec<Expr>,
    operation: Operation,
}

enum Operation {
    Literal(f64),
    Binary(Arithmetic),
    Unary(Unary),
    Extremum(bool),
    Test(Predicate),
    Compare(Relation),
}

impl Numeric {
    pub(super) fn compile<'a>(
        object: &'a Row,
        literal: bool,
        lower: impl Fn(&'a Value) -> Result<Expr>,
    ) -> Result<Expr> {
        if literal {
            verify_keys(object, &["$", "bits"])?;
            let bits = string(object, "bits")?;
            let canonical = bits.len() == 16
                && bits
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
            let value = canonical
                .then(|| u64::from_str_radix(bits, 16).ok())
                .flatten()
                .map(f64::from_bits)
                .filter(|value| value.is_finite())
                .ok_or_else(|| invalid("Invalid binary64 numeric literal"))?;
            return Ok(Expr::Numeric(Box::new(Self {
                args: Vec::new(),
                operation: Operation::Literal(value),
            })));
        }
        verify_keys(object, &["$", "method", "args"])?;
        let name = string(object, "method")?;
        let args = array(object, "args")?;
        let (operation, arity) = match name {
            "add" => (Operation::Binary(Arithmetic::Add), Some(2)),
            "sub" => (Operation::Binary(Arithmetic::Subtract), Some(2)),
            "mul" => (Operation::Binary(Arithmetic::Multiply), Some(2)),
            "div" => (Operation::Binary(Arithmetic::Divide), Some(2)),
            "rem" => (Operation::Binary(Arithmetic::Remainder), Some(2)),
            "negate" => (Operation::Unary(Unary::Negate), Some(1)),
            "floor" => (Operation::Unary(Unary::Floor), Some(1)),
            "round" => (Operation::Unary(Unary::Round), Some(1)),
            "min" | "max" => (Operation::Extremum(name == "max"), None),
            "eq" => (Operation::Compare(Relation::Equal), Some(2)),
            "ne" => (Operation::Compare(Relation::NotEqual), Some(2)),
            "lt" => (Operation::Compare(Relation::Less), Some(2)),
            "le" => (Operation::Compare(Relation::LessEqual), Some(2)),
            "gt" => (Operation::Compare(Relation::Greater), Some(2)),
            "ge" => (Operation::Compare(Relation::GreaterEqual), Some(2)),
            "isFinite" => (Operation::Test(Predicate::Finite), Some(1)),
            "isNaN" => (Operation::Test(Predicate::Nan), Some(1)),
            "isSafeInteger" => (Operation::Test(Predicate::SafeInteger), Some(1)),
            _ => return Err(invalid("Unknown binary64 numeric operation")),
        };
        if arity.is_some_and(|expected| expected != args.len()) || args.len() > 32 {
            return Err(invalid("Invalid numeric operand count"));
        }
        let mut operands = Vec::with_capacity(args.len());
        for arg in args {
            operands.push(lower(arg)?);
        }
        Ok(Expr::Numeric(Box::new(Self {
            operation,
            args: operands,
        })))
    }

    pub(super) fn evaluate(&self, context: &Context) -> Result<LocalValue> {
        let standalone = std::cell::Cell::new(NUMBER_FOLD_FUEL);
        let budget = context.fold_fuel.unwrap_or(&standalone);
        let context = Context {
            fold_fuel: Some(budget),
            ..*context
        };
        let mut fuel = Fuel::new(budget.get());
        let result = match self.operation {
            Operation::Test(test) => operand(&context, &self.args[0], &mut fuel)
                .and_then(|n| metered(test.test(n, &mut fuel)))
                .map(|value| LocalValue::Json(Value::Bool(value))),
            Operation::Compare(compare) => self
                .pair(&context, &mut fuel)
                .and_then(|(left, right)| metered(compare.number(left, right, &mut fuel)))
                .map(|value| LocalValue::Json(Value::Bool(value))),
            _ => self.number(&context, &mut fuel).map(LocalValue::Number),
        };
        budget.set(fuel.remaining());
        result
    }

    fn pair(&self, context: &Context, fuel: &mut Fuel) -> Result<(f64, f64)> {
        let left = operand(context, &self.args[0], fuel)?;
        let right = operand(context, &self.args[1], fuel)?;
        Ok((left, right))
    }

    fn number(&self, context: &Context, fuel: &mut Fuel) -> Result<f64> {
        match self.operation {
            Operation::Literal(value) => {
                metered(fuel.charge(8))?;
                Ok(value)
            }
            Operation::Binary(operation) => {
                let (left, right) = self.pair(context, fuel)?;
                metered(operation.number(left, right, fuel))
            }
            Operation::Unary(operation) => {
                let value = operand(context, &self.args[0], fuel)?;
                metered(operation.apply(value, fuel))
            }
            Operation::Extremum(maximum) => {
                let mut values = Vec::with_capacity(self.args.len());
                for arg in &self.args {
                    values.push(operand(context, arg, fuel)?);
                }
                metered(extremum(&values, maximum, fuel))
            }
            Operation::Test(_) | Operation::Compare(_) => {
                Err(failure("invalid_value", "Expected a numeric operand"))
            }
        }
    }
}

pub(super) fn raw_operand(context: &Context, expr: &Expr) -> Result<f64> {
    let budget = context
        .fold_fuel
        .ok_or_else(|| invalid("Numeric expression requires a handler"))?;
    let mut fuel = Fuel::new(budget.get());
    let value = operand(context, expr, &mut fuel);
    budget.set(fuel.remaining());
    value
}

fn operand(context: &Context, expression: &Expr, fuel: &mut Fuel) -> Result<f64> {
    match expression {
        Expr::Numeric(number) => return number.number(context, fuel),
        Expr::Local(slot) => {
            if let LocalValue::Number(value) = context.locals[*slot] {
                return Ok(value);
            }
        }
        Expr::If { test, yes, no } => {
            let test = super::boolean(&eval_json_operand(context, test, fuel)?)?;
            return operand(context, if test { yes } else { no }, fuel);
        }
        _ => {}
    }
    eval_json_operand(context, expression, fuel)?
        .as_f64()
        .ok_or_else(|| failure("invalid_value", "Expected a numeric operand"))
}

fn eval_json_operand(context: &Context, expression: &Expr, fuel: &mut Fuel) -> Result<Value> {
    let budget = context
        .fold_fuel
        .expect("numeric evaluator initialized its fuel");
    budget.set(fuel.remaining());
    let value = eval(context, expression);
    *fuel = Fuel::new(budget.get());
    value
}

pub(super) fn project(value: f64) -> Result<Value> {
    const MAX_EXACT: f64 = 9_007_199_254_740_991.0;
    if value.abs() <= MAX_EXACT
        && value.fract() == 0.0
        && (value != 0.0 || value.is_sign_positive())
    {
        let value = Value::from(value as i64);
        debug_assert!(safe_integer(&value).is_some());
        return Ok(value);
    }
    Number::from_f64(value).map(Value::Number).ok_or_else(|| {
        failure(
            "invalid_value",
            "Nonfinite numbers cannot leave a numeric expression",
        )
    })
}

fn metered<T>(result: core::result::Result<T, commonfabric_core_oplib::Fault>) -> Result<T> {
    result.map_err(|_| {
        failure(
            "fuel_exhausted",
            "Numeric expression exceeds its fuel bound",
        )
    })
}
