//! Numeric instructions and explicit conversion loss.

use std::cmp::Ordering;

use commonfabric_core_ir::plan::{
    Arithmetic, Comparison, Component, ConversionLoss, Metric, Number, NumericType, Rounding,
    VectorOrigin,
};
use commonfabric_core_oplib::{Fault, Fuel, numeric as ops, vector};

use super::{RunFault, Value};

/// Preserves the source identity when preparing a vector for distance or search.
pub(crate) fn vector(
    origin: &VectorOrigin,
    components: &[Component],
    fuel: &mut Fuel,
) -> Result<vector::Vector, Fault> {
    let source = match origin {
        VectorOrigin::Numbers => "numbers".to_owned(),
        VectorOrigin::Model { digest } => {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            let mut hex = String::with_capacity(2 * digest.len());
            for &byte in digest {
                hex.push(HEX[usize::from(byte >> 4)] as char);
                hex.push(HEX[usize::from(byte & 15)] as char);
            }
            hex
        }
    };
    let values = components
        .iter()
        .map(|n| f64::from(f32::from_bits(n.bits())))
        .collect::<Vec<_>>();
    vector::Vector::new(&source, &values, fuel)
}

pub(crate) fn metric(metric: &Metric) -> vector::Metric {
    match metric {
        Metric::Cosine => vector::Metric::Cosine,
        Metric::Euclidean => vector::Metric::Euclidean,
    }
}

/// Arithmetic faults carry no site or assertion payload. Convert them
/// only when they leave the numeric evaluator.
#[derive(Clone, Copy, Debug)]
pub(crate) enum NumericFault {
    FuelExhausted,
    Range,
    Syntax,
    InvalidValue,
    InvalidPlan,
    IntegerOverflow,
    DivisionByZero,
}

impl NumericFault {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn run_fault(self) -> RunFault {
        match self {
            NumericFault::FuelExhausted => RunFault::FuelExhausted,
            NumericFault::Range => RunFault::Range,
            NumericFault::Syntax => RunFault::Syntax,
            NumericFault::InvalidValue => RunFault::InvalidValue,
            NumericFault::InvalidPlan => RunFault::InvalidPlan,
            NumericFault::IntegerOverflow => RunFault::IntegerOverflow,
            NumericFault::DivisionByZero => RunFault::DivisionByZero,
        }
    }
}

pub(crate) fn fault(error: Fault) -> RunFault {
    NumericFault::from(error).run_fault()
}

impl From<Fault> for NumericFault {
    fn from(error: Fault) -> Self {
        match error {
            Fault::Fuel => NumericFault::FuelExhausted,
            Fault::Range => NumericFault::Range,
            Fault::Syntax => NumericFault::Syntax,
        }
    }
}

pub(crate) fn number(value: f64) -> Value {
    Value::Number(Number::new(value))
}

pub(crate) fn as_number(value: &Value) -> Result<f64, NumericFault> {
    match value {
        Value::Number(value) => Ok(f64::from_bits(value.bits())),
        _ => Err(NumericFault::InvalidValue),
    }
}

pub(crate) fn index(value: &Value) -> Result<f64, NumericFault> {
    match value {
        Value::Int(value) => Ok(*value as f64),
        _ => as_number(value),
    }
}

pub(crate) fn arithmetic(
    op: &Arithmetic,
    left: &Value,
    right: &Value,
    fuel: &mut Fuel,
) -> Result<Value, NumericFault> {
    let basic = match op {
        Arithmetic::Add => Some(ops::Arithmetic::Add),
        Arithmetic::Subtract => Some(ops::Arithmetic::Subtract),
        Arithmetic::Multiply => Some(ops::Arithmetic::Multiply),
        Arithmetic::Divide => Some(ops::Arithmetic::Divide),
        Arithmetic::Remainder => Some(ops::Arithmetic::Remainder),
        Arithmetic::Power => None,
    };
    match (left, right) {
        (Value::Number(_), Value::Number(_)) => {
            let (left, right) = (as_number(left)?, as_number(right)?);
            match basic {
                Some(op) => op.number(left, right, fuel),
                None => ops::power(left, right, fuel),
            }
            .map(number)
            .map_err(Into::into)
        }
        (Value::Int(left), Value::Int(right)) => {
            let result = match basic {
                Some(op) => op.integer(*left, *right, fuel),
                None => ops::integer_power(*left, *right, fuel),
            };
            result.map(Value::Int).map_err(|error| match error {
                Fault::Range
                    if *right == 0 && matches!(op, Arithmetic::Divide | Arithmetic::Remainder) =>
                {
                    NumericFault::DivisionByZero
                }
                Fault::Range => NumericFault::IntegerOverflow,
                error => error.into(),
            })
        }
        _ => Err(NumericFault::InvalidValue),
    }
}

pub(crate) fn comparison(
    op: &Comparison,
    left: &Value,
    right: &Value,
    fuel: &mut Fuel,
) -> Result<Value, NumericFault> {
    let relation = match op {
        Comparison::Equal => ops::Relation::Equal,
        Comparison::NotEqual => ops::Relation::NotEqual,
        Comparison::Less => ops::Relation::Less,
        Comparison::LessEqual => ops::Relation::LessEqual,
        Comparison::Greater => ops::Relation::Greater,
        Comparison::GreaterEqual => ops::Relation::GreaterEqual,
    };
    let value = match (left, right) {
        (Value::Int(left), Value::Int(right)) => relation.integer(*left, *right, fuel)?,
        (Value::Number(_), Value::Number(_)) => {
            relation.number(as_number(left)?, as_number(right)?, fuel)?
        }
        (Value::Decimal { .. }, Value::Decimal { .. }) => {
            fuel.charge(16)?;
            let (l, r, _) = align(left, right)?;
            let order = l.cmp(&r);
            match op {
                Comparison::Equal => order == Ordering::Equal,
                Comparison::NotEqual => order != Ordering::Equal,
                Comparison::Less => order == Ordering::Less,
                Comparison::LessEqual => order != Ordering::Greater,
                Comparison::Greater => order == Ordering::Greater,
                Comparison::GreaterEqual => order != Ordering::Less,
            }
        }
        _ => return Err(NumericFault::InvalidValue),
    };
    Ok(Value::Bool(value))
}

pub(crate) fn negate(value: &Value, fuel: &mut Fuel) -> Result<Value, NumericFault> {
    fuel.charge(8)?;
    match value {
        Value::Number(_) => Ok(number(-as_number(value)?)),
        Value::Int(n) => n
            .checked_neg()
            .map(Value::Int)
            .ok_or(NumericFault::IntegerOverflow),
        Value::Decimal { coefficient, scale } => decimal(-i128::from(*coefficient), *scale),
        _ => Err(NumericFault::InvalidValue),
    }
}

fn pow10(scale: u32) -> Result<i128, NumericFault> {
    10_i128.checked_pow(scale).ok_or(NumericFault::Range)
}

fn coefficient(value: &Value) -> Result<(i128, u32), NumericFault> {
    match value {
        Value::Decimal { coefficient, scale } => Ok((i128::from(*coefficient), *scale)),
        Value::Int(n) => Ok((i128::from(*n), 0)),
        _ => Err(NumericFault::InvalidValue),
    }
}

fn decimal(coefficient: i128, scale: u32) -> Result<Value, NumericFault> {
    Ok(Value::Decimal {
        coefficient: i64::try_from(coefficient).map_err(|_| NumericFault::IntegerOverflow)?,
        scale,
    })
}

pub(crate) fn align(left: &Value, right: &Value) -> Result<(i128, i128, u32), NumericFault> {
    let (left, l) = coefficient(left)?;
    let (right, r) = coefficient(right)?;
    let scale = l.max(r);
    Ok((
        rescale(left, l, scale, None)?,
        rescale(right, r, scale, None)?,
        scale,
    ))
}

pub(crate) fn round_ratio(
    n: i128,
    d: i128,
    rounding: Option<&Rounding>,
) -> Result<i128, NumericFault> {
    if d == 0 {
        return Err(NumericFault::DivisionByZero);
    }
    let q = n.checked_div(d).ok_or(NumericFault::IntegerOverflow)?;
    let r = n.checked_rem(d).ok_or(NumericFault::IntegerOverflow)?;
    if r == 0 {
        return Ok(q);
    }
    let positive = (n > 0) == (d > 0);
    let magnitude = r.unsigned_abs();
    let half = magnitude.cmp(&(d.unsigned_abs() - magnitude));
    let away = match rounding.ok_or(NumericFault::Range)? {
        Rounding::TowardZero => false,
        Rounding::Floor => !positive,
        Rounding::Ceiling => positive,
        Rounding::HalfEven => half.is_gt() || (half.is_eq() && q % 2 != 0),
        Rounding::HalfAwayFromZero => !half.is_lt(),
    };
    q.checked_add(if away {
        if positive { 1 } else { -1 }
    } else {
        0
    })
    .ok_or(NumericFault::IntegerOverflow)
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn rescale(n: i128, from: u32, to: u32, rounding: Option<&Rounding>) -> Result<i128, NumericFault> {
    if from <= to {
        n.checked_mul(pow10(to - from)?)
            .ok_or(NumericFault::IntegerOverflow)
    } else {
        round_ratio(n, pow10(from - to)?, rounding)
    }
}

pub(crate) fn decimal_arithmetic(
    op: &Arithmetic,
    left: &Value,
    right: &Value,
    scale: u32,
    rounding: Option<&Rounding>,
    fuel: &mut Fuel,
) -> Result<Value, NumericFault> {
    fuel.charge(16)?;
    let (a, l) = coefficient(left)?;
    let (b, r) = coefficient(right)?;
    let overflow = NumericFault::IntegerOverflow;
    let n = match op {
        Arithmetic::Add | Arithmetic::Subtract | Arithmetic::Remainder => {
            let (a, b, current) = align(left, right)?;
            if b == 0 && matches!(op, Arithmetic::Remainder) {
                return Err(NumericFault::DivisionByZero);
            }
            let value = match op {
                Arithmetic::Add => a.checked_add(b),
                Arithmetic::Subtract => a.checked_sub(b),
                _ => a.checked_rem(b),
            }
            .ok_or(overflow)?;
            rescale(value, current, scale, rounding)?
        }
        Arithmetic::Multiply => {
            let current = l.checked_add(r).ok_or(NumericFault::Range)?;
            rescale(a.checked_mul(b).ok_or(overflow)?, current, scale, rounding)?
        }
        Arithmetic::Divide => {
            if b == 0 {
                return Err(NumericFault::DivisionByZero);
            }
            let target = scale.checked_add(r).ok_or(NumericFault::Range)?;
            let (n, d) = if target >= l {
                (rescale(a, l, target, None)?, b)
            } else {
                (a, rescale(b, target, l, None)?)
            };
            round_ratio(n, d, rounding)?
        }
        Arithmetic::Power => {
            let exponent =
                u32::try_from(rescale(b, r, 0, None)?).map_err(|_| NumericFault::Range)?;
            fuel.charge(u64::from(exponent.checked_ilog2().unwrap_or(0)))?;
            let current = l.checked_mul(exponent).ok_or(NumericFault::Range)?;
            rescale(
                a.checked_pow(exponent).ok_or(overflow)?,
                current,
                scale,
                rounding,
            )?
        }
    };
    decimal(n, scale)
}

/// Scales the exact binary64 coefficient before rounding. A binary floating
/// multiply would discard the very remainder a loss policy needs to inspect.
fn binary_coefficient(
    value: Number,
    scale: u32,
    rounding: Option<&Rounding>,
) -> Result<i128, NumericFault> {
    let bits = value.bits();
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1_u64 << 52) - 1);
    if exponent == 0x7ff {
        return Err(if fraction == 0 {
            NumericFault::IntegerOverflow
        } else {
            NumericFault::Range
        });
    }
    if fraction == 0 && exponent == 0 {
        return Ok(0);
    }
    let scale = i32::try_from(scale).map_err(|_| NumericFault::Range)?;
    let mantissa = if exponent == 0 {
        fraction
    } else {
        fraction | (1 << 52)
    };
    let scaled = 5_u128
        .checked_pow(scale as u32)
        .and_then(|factor| u128::from(mantissa).checked_mul(factor))
        .ok_or(NumericFault::Range)?;
    let shift = (exponent.max(1) - 1075)
        .checked_add(scale)
        .ok_or(NumericFault::Range)?;
    let negative = bits >> 63 != 0;
    let magnitude = if shift >= 0 {
        let shift = shift as u32;
        if shift >= scaled.leading_zeros() {
            return Err(NumericFault::IntegerOverflow);
        }
        scaled << shift
    } else {
        let shift = shift.unsigned_abs();
        let quotient = scaled.checked_shr(shift).unwrap_or(0);
        let remainder = scaled - quotient.checked_shl(shift).unwrap_or(0);
        if remainder == 0 {
            quotient
        } else {
            let half = 1_u128.checked_shl(shift - 1);
            let order = half.map_or(Ordering::Less, |half| remainder.cmp(&half));
            let up = match rounding.ok_or(NumericFault::Range)? {
                Rounding::TowardZero => false,
                Rounding::Ceiling => !negative,
                Rounding::Floor => negative,
                Rounding::HalfEven => order.is_gt() || (order.is_eq() && quotient % 2 != 0),
                Rounding::HalfAwayFromZero => !order.is_lt(),
            };
            quotient + u128::from(up)
        }
    };
    let magnitude = i128::try_from(magnitude).map_err(|_| NumericFault::IntegerOverflow)?;
    Ok(if negative { -magnitude } else { magnitude })
}

pub(crate) fn convert(
    from: &NumericType,
    to: &NumericType,
    value: &Value,
    loss: &ConversionLoss,
    fuel: &mut Fuel,
) -> Result<Value, NumericFault> {
    fuel.charge(8)?;
    match (from, value) {
        (NumericType::Int, Value::Int(_)) | (NumericType::Number, Value::Number(_)) => {}
        (NumericType::Decimal { scale }, Value::Decimal { scale: actual, .. })
            if scale == actual => {}
        _ => return Err(NumericFault::InvalidValue),
    }
    if from == to {
        return Ok(value.clone());
    }
    let rounding = match loss {
        ConversionLoss::Fault => None,
        ConversionLoss::Round { rounding } => Some(rounding),
        ConversionLoss::Saturate => Some(&Rounding::TowardZero),
    };
    let target_scale = match to {
        NumericType::Int | NumericType::Number => 0,
        NumericType::Decimal { scale } => *scale,
    };
    let coefficient = if let Value::Number(n) = value {
        match binary_coefficient(*n, target_scale, rounding) {
            Err(NumericFault::IntegerOverflow) if matches!(loss, ConversionLoss::Saturate) => {
                if n.bits() >> 63 == 0 {
                    i128::from(i64::MAX)
                } else {
                    i128::from(i64::MIN)
                }
            }
            result => result?,
        }
    } else {
        let (n, scale) = coefficient(value)?;
        if matches!(to, NumericType::Number) {
            let converted = n as f64 / pow10(scale)? as f64;
            if rounding.is_none() && !exact_binary(n, scale) {
                return Err(NumericFault::Range);
            }
            return Ok(number(converted));
        }
        match rescale(n, scale, target_scale, rounding) {
            Err(NumericFault::IntegerOverflow) if matches!(loss, ConversionLoss::Saturate) => {
                if n < 0 {
                    i128::from(i64::MIN)
                } else {
                    i128::from(i64::MAX)
                }
            }
            outcome => outcome?,
        }
    };
    let coefficient = if matches!(loss, ConversionLoss::Saturate) {
        coefficient.clamp(i128::from(i64::MIN), i128::from(i64::MAX))
    } else {
        coefficient
    };
    match to {
        NumericType::Int => Ok(Value::Int(
            i64::try_from(coefficient).map_err(|_| NumericFault::Range)?,
        )),
        NumericType::Decimal { scale } => decimal(coefficient, *scale),
        NumericType::Number => Err(NumericFault::InvalidPlan),
    }
}

fn exact_binary(n: i128, scale: u32) -> bool {
    let Some(fives) = 5_i128.checked_pow(scale) else {
        return n == 0;
    };
    if n % fives != 0 {
        return false;
    }
    let n = (n / fives).unsigned_abs();
    n == 0 || n.ilog2() + 1 - n.trailing_zeros() <= 53
}
