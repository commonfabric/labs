//! Exact binary64 operations and checked signed 64-bit integer arithmetic.

use std::cmp::Ordering;

mod format;
mod parse;
pub use format::{to_decimal, to_fixed, to_radix};
pub use parse::{is_finite_decimal, is_unit_decimal, number_from_text, parse_float, parse_int};

use super::{
    Fault, Fuel,
    text::{Text, is_whitespace},
    value::ScalarValue,
};

const NAN: f64 = f64::from_bits(0x7ff8_0000_0000_0000);

/// Converts an existing binary64 operand, preserving signed zero.
pub fn number_from_number(number: f64, fuel: &mut Fuel) -> Result<f64, Fault> {
    fuel.charge(8)?;
    Ok(canonical(number))
}

/// Converts a typed scalar to binary64. A bounded bigint must fit exactly.
pub fn number_from_scalar(value: &ScalarValue, fuel: &mut Fuel) -> Result<f64, Fault> {
    match value {
        ScalarValue::Number(bits) => number_from_number(f64::from_bits(*bits), fuel),
        ScalarValue::String(units) => {
            fuel.charge((units.len() as u64).saturating_mul(2).max(1))?;
            number_from_text(&Text::from_utf16(units), fuel)
        }
        ScalarValue::Int(value) => {
            fuel.charge(8)?;
            let rounded = *value as f64;
            if rounded as i128 != i128::from(*value) {
                return Err(Fault::Range);
            }
            Ok(rounded)
        }
        ScalarValue::Bool(value) => {
            fuel.charge(1)?;
            Ok(f64::from(u8::from(*value)))
        }
        ScalarValue::Unit => {
            fuel.charge(1)?;
            Ok(NAN)
        }
    }
}

/// Math operations with one pinned software approximation on both targets.
#[derive(Clone, Copy)]
pub enum Approximation {
    Exp,
    Log,
    Log2,
    Log10,
}

impl Approximation {
    /// Applies the installed approximation to one binary64 operand.
    pub fn apply(self, value: f64, fuel: &mut Fuel) -> Result<f64, Fault> {
        fuel.charge(8)?;
        let result = match self {
            Self::Exp => libm::exp(value),
            Self::Log => libm::log(value),
            Self::Log2 => libm::log2(value),
            Self::Log10 => libm::log10(value),
        };
        Ok(canonical(result))
    }
}

/// Raises a binary64 base to an exponent with JavaScript's exceptional cases.
pub fn power(base: f64, exponent: f64, fuel: &mut Fuel) -> Result<f64, Fault> {
    fuel.charge(16)?;
    if exponent.is_nan() || (base.abs() == 1.0 && exponent.is_infinite()) {
        return Ok(NAN);
    }
    Ok(canonical(libm::pow(base, exponent)))
}

/// Computes a scaled Euclidean norm in the supplied argument order.
pub fn hypot(values: &[f64], fuel: &mut Fuel) -> Result<f64, Fault> {
    fuel.charge((values.len() as u64).saturating_mul(8).max(1))?;
    let maximum = values
        .iter()
        .fold(0.0f64, |max, value| max.max(value.abs()));
    if maximum.is_infinite() {
        return Ok(f64::INFINITY);
    }
    if values.iter().any(|value| value.is_nan()) {
        return Ok(NAN);
    }
    if maximum == 0.0 {
        return Ok(0.0);
    }
    let mut sum = 0.0;
    let mut correction = 0.0;
    for value in values {
        let ratio = value / maximum;
        let square = ratio * ratio - correction;
        let next = sum + square;
        correction = (next - sum) - square;
        sum = next;
    }
    Ok(maximum * libm::sqrt(sum))
}

/// Binary arithmetic with IEEE binary64 operands.
#[derive(Clone, Copy)]
pub enum Arithmetic {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

impl Arithmetic {
    /// Applies JavaScript number arithmetic. Consumes one unit per operand byte.
    pub fn number(self, a: f64, b: f64, fuel: &mut Fuel) -> Result<f64, Fault> {
        fuel.charge(16)?;
        Ok(canonical(match self {
            Self::Add => a + b,
            Self::Subtract => a - b,
            Self::Multiply => a * b,
            Self::Divide => a / b,
            Self::Remainder => a % b,
        }))
    }

    /// Applies bounded JavaScript bigint arithmetic. Consumes 16 fuel.
    pub fn integer(self, a: i64, b: i64, fuel: &mut Fuel) -> Result<i64, Fault> {
        fuel.charge(16)?;
        match self {
            Self::Add => a.checked_add(b),
            Self::Subtract => a.checked_sub(b),
            Self::Multiply => a.checked_mul(b),
            Self::Divide => a.checked_div(b),
            // In unbounded JS bigint, MIN % -1 is zero even though the quotient
            // does not fit an i64.
            Self::Remainder if b == -1 => Some(0),
            Self::Remainder => a.checked_rem(b),
        }
        .ok_or(Fault::Range)
    }
}

/// Binary relations, with unordered values for ECMAScript NaNs.
#[derive(Clone, Copy)]
pub enum Relation {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

impl Relation {
    /// Compares binary64 operands and consumes their 16 input bytes.
    pub fn number(self, a: f64, b: f64, fuel: &mut Fuel) -> Result<bool, Fault> {
        fuel.charge(16)?;
        Ok(self.evaluate(a.partial_cmp(&b)))
    }

    /// Compares signed 64-bit integer operands and consumes their 16 input bytes.
    pub fn integer(self, a: i64, b: i64, fuel: &mut Fuel) -> Result<bool, Fault> {
        fuel.charge(16)?;
        Ok(self.evaluate(Some(a.cmp(&b))))
    }

    fn evaluate(self, order: Option<Ordering>) -> bool {
        match self {
            Self::Equal => order == Some(Ordering::Equal),
            Self::NotEqual => order != Some(Ordering::Equal),
            Self::Less => order == Some(Ordering::Less),
            Self::LessEqual => matches!(order, Some(Ordering::Less | Ordering::Equal)),
            Self::Greater => order == Some(Ordering::Greater),
            Self::GreaterEqual => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
        }
    }
}

/// Unary number operations with a fixed ECMAScript result.
#[derive(Clone, Copy)]
pub enum Unary {
    Negate,
    Abs,
    Ceil,
    Floor,
    Round,
    Trunc,
    Sign,
    Sqrt,
}

impl Unary {
    /// Evaluates one binary64 operand and consumes 8 fuel.
    pub fn apply(self, n: f64, fuel: &mut Fuel) -> Result<f64, Fault> {
        fuel.charge(8)?;
        Ok(canonical(match self {
            Self::Negate => -n,
            Self::Abs => n.abs(),
            Self::Ceil => n.ceil(),
            Self::Floor => n.floor(),
            Self::Round if n.is_finite() && n != 0.0 => {
                let lower = n.floor();
                let rounded = if n - lower >= 0.5 { lower + 1.0 } else { lower };
                if rounded == 0.0 {
                    0.0_f64.copysign(n)
                } else {
                    rounded
                }
            }
            Self::Round => n,
            Self::Trunc => n.trunc(),
            Self::Sign if n == 0.0 || n.is_nan() => n,
            Self::Sign => n.signum(),
            Self::Sqrt => n.sqrt(),
        }))
    }
}

/// Number predicates with no operand conversion.
#[derive(Clone, Copy)]
pub enum Predicate {
    Finite,
    Integer,
    Nan,
    SafeInteger,
}

impl Predicate {
    /// Tests one binary64 operand and consumes 8 fuel.
    pub fn test(self, n: f64, fuel: &mut Fuel) -> Result<bool, Fault> {
        self.test_optional(Some(n), fuel)
    }

    /// Tests an optional number without converting an absent value to NaN.
    pub fn test_optional(self, n: Option<f64>, fuel: &mut Fuel) -> Result<bool, Fault> {
        fuel.charge(8)?;
        let Some(n) = n else { return Ok(false) };
        Ok(match self {
            Self::Finite => n.is_finite(),
            Self::Integer => n.fract() == 0.0,
            Self::Nan => n.is_nan(),
            Self::SafeInteger => n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0,
        })
    }
}

/// Selects the ECMAScript minimum or maximum of the given operands.
pub fn extremum(values: &[f64], maximum: bool, fuel: &mut Fuel) -> Result<f64, Fault> {
    fuel.charge((values.len() as u64).saturating_mul(8).max(1))?;
    let mut current = if maximum {
        f64::NEG_INFINITY
    } else {
        f64::INFINITY
    };
    for &value in values {
        if value.is_nan() {
            return Ok(NAN);
        }
        current = if maximum {
            if value > current || (value == 0.0 && current == 0.0 && value.is_sign_positive()) {
                value
            } else {
                current
            }
        } else if value < current || (value == 0.0 && current == 0.0 && value.is_sign_negative()) {
            value
        } else {
            current
        };
    }
    Ok(current)
}

/// Orders binary64 values with equal signed zeros and NaNs ordered last.
pub fn compare_number(a: f64, b: f64, fuel: &mut Fuel) -> Result<Ordering, Fault> {
    fuel.charge(16)?;
    Ok(a.partial_cmp(&b)
        .unwrap_or_else(|| a.is_nan().cmp(&b.is_nan())))
}

/// Parses a JavaScript bigint string and checks the signed 64-bit bound.
pub fn parse_integer(input: &str, fuel: &mut Fuel) -> Result<i64, Fault> {
    fuel.charge((input.len() as u64).max(1))?;
    let input = input.trim_matches(|c| is_whitespace(u32::from(c)));
    if input.is_empty() {
        return Ok(0);
    }
    let (digits, negative, radix) = match input.as_bytes() {
        [b'-', rest @ ..] => (rest, true, 10),
        [b'+', rest @ ..] => (rest, false, 10),
        [b'0', b'x' | b'X', rest @ ..] => (rest, false, 16),
        [b'0', b'b' | b'B', rest @ ..] => (rest, false, 2),
        [b'0', b'o' | b'O', rest @ ..] => (rest, false, 8),
        bytes => (bytes, false, 10),
    };
    if digits.is_empty() {
        return Err(Fault::Syntax);
    }
    let mut magnitude = Some(0_u64);
    for &digit in digits {
        let digit = char::from(digit).to_digit(radix).ok_or(Fault::Syntax)?;
        magnitude = magnitude
            .and_then(|value| value.checked_mul(u64::from(radix)))
            .and_then(|value| value.checked_add(u64::from(digit)));
    }
    let magnitude = magnitude.ok_or(Fault::Range)?;
    if negative && magnitude == (1_u64 << 63) {
        return Ok(i64::MIN);
    }
    let value = i64::try_from(magnitude).map_err(|_| Fault::Range)?;
    Ok(if negative { -value } else { value })
}

/// Converts an integral binary64 to a bounded bigint, faulting on loss.
pub fn integer_from_number(value: f64, fuel: &mut Fuel) -> Result<i64, Fault> {
    fuel.charge(8)?;
    if !value.is_finite() || value.fract() != 0.0 {
        return Err(Fault::Range);
    }
    const END: f64 = 9_223_372_036_854_775_808.0;
    if !(-END..END).contains(&value) {
        return Err(Fault::Range);
    }
    Ok(value as i64)
}

/// Converts a typed scalar to a bounded bigint.
pub fn integer_from_scalar(value: &ScalarValue, fuel: &mut Fuel) -> Result<i64, Fault> {
    match value {
        ScalarValue::Number(bits) => integer_from_number(f64::from_bits(*bits), fuel),
        ScalarValue::String(units) => {
            fuel.charge((units.len() as u64).saturating_mul(2).max(1))?;
            let utf8 = String::from_utf16(units).map_err(|_| Fault::Syntax)?;
            parse_integer(&utf8, fuel)
        }
        ScalarValue::Int(value) => as_int64(*value, fuel),
        ScalarValue::Bool(value) => {
            fuel.charge(1)?;
            Ok(i64::from(*value))
        }
        ScalarValue::Unit => {
            fuel.charge(1)?;
            Err(Fault::Syntax)
        }
    }
}

/// Raises a bounded bigint to a nonnegative exponent with checked arithmetic.
pub fn integer_power(value: i64, exponent: i64, fuel: &mut Fuel) -> Result<i64, Fault> {
    fuel.charge(16)?;
    match (value, exponent) {
        (_, exponent) if exponent < 0 => Err(Fault::Range),
        (_, 0) => Ok(1),
        (0 | 1, _) => Ok(value),
        (-1, exponent) => Ok(if exponent % 2 == 0 { 1 } else { -1 }),
        (base, exponent) => {
            let exponent = u32::try_from(exponent).map_err(|_| Fault::Range)?;
            base.checked_pow(exponent).ok_or(Fault::Range)
        }
    }
}

/// Shifts a bounded bigint. A negative count reverses the direction.
pub fn integer_shift(value: i64, count: i64, left: bool, fuel: &mut Fuel) -> Result<i64, Fault> {
    fuel.charge(16)?;
    let magnitude = count.unsigned_abs();
    if magnitude > 63 {
        return Err(Fault::Range);
    }
    if left != (count < 0) {
        i64::try_from(i128::from(value) << magnitude).map_err(|_| Fault::Range)
    } else {
        Ok(value >> magnitude)
    }
}

/// Formats a bigint in decimal and charges its operand and output bytes.
pub fn format_integer(n: i64, fuel: &mut Fuel) -> Result<String, Fault> {
    let text = format::integer(n);
    fuel.charge(8 + text.len() as u64)?;
    Ok(text)
}

/// Returns the decimal UTF-16 name of a numeric property or partition.
pub fn decimal_name(id: u32) -> Vec<u16> {
    #[cfg(target_arch = "wasm32")]
    let text = format::integer(i64::from(id));
    #[cfg(not(target_arch = "wasm32"))]
    let text = id.to_string();
    text.encode_utf16().collect()
}

/// Returns the signed 64-bit residue of an already bounded integer.
pub fn as_int64(n: i64, fuel: &mut Fuel) -> Result<i64, Fault> {
    fuel.charge(8)?;
    Ok(n)
}

fn canonical(number: f64) -> f64 {
    if number.is_nan() { NAN } else { number }
}

#[test]
fn decimal_names_cover_the_unsigned_id_range() {
    for id in [0, 1, 10, 128, u32::MAX] {
        assert_eq!(
            decimal_name(id),
            id.to_string().encode_utf16().collect::<Vec<_>>()
        );
    }
}
