//! Decimal formatting of binary64 values with ECMAScript rounding and notation.

use crate::{Fault, Fuel, text::Text};

/// Formats a binary64 value using ECMAScript's shortest decimal representation.
pub fn to_decimal(value: f64, fuel: &mut Fuel) -> Result<Text, Fault> {
    fuel.charge(8)?;
    if let Some(name) = special(value) {
        return Ok(Text::from(name));
    }
    if value == 0.0 {
        return Ok(Text::from("0"));
    }
    // A binary64 shortest candidate has at most 17 significant digits. Rust's
    // formatter rounds midpoint candidates up, while ECMAScript picks even.
    let candidate = format!("{:e}", value.abs());
    let (digits, exponent) = candidate
        .split_once('e')
        .expect("binary64 decimal exponent");
    let exponent: i32 = exponent.parse().expect("binary64 decimal exponent");
    let mut coefficient = 0u64;
    let mut length = 0;
    for digit in digits.bytes().filter(u8::is_ascii_digit) {
        coefficient = coefficient * 10 + u64::from(digit - b'0');
        length += 1;
    }
    let mut power = exponent + 1 - length;
    if coefficient > 1
        && !coefficient.is_multiple_of(2)
        && is_lower_midpoint(value, coefficient, power)
    {
        coefficient -= 1;
        while coefficient.is_multiple_of(10) {
            coefficient /= 10;
            power += 1;
        }
    }
    let digits = coefficient.to_string();
    let point = i32::try_from(digits.len()).expect("short decimal") + power;
    let mut result = String::new();
    if value.is_sign_negative() {
        result.push('-');
    }
    if (1..=21).contains(&point) {
        let point = point as usize;
        if point < digits.len() {
            result.push_str(&digits[..point]);
            result.push('.');
            result.push_str(&digits[point..]);
        } else {
            result.push_str(&digits);
            result.extend(std::iter::repeat_n('0', point - digits.len()));
        }
    } else if (-5..=0).contains(&point) {
        result.push_str("0.");
        result.extend(std::iter::repeat_n('0', (-point) as usize));
        result.push_str(&digits);
    } else {
        result.push_str(&digits[..1]);
        if digits.len() > 1 {
            result.push('.');
            result.push_str(&digits[1..]);
        }
        result.push('e');
        if point > 0 {
            result.push('+');
        }
        result.push_str(&(point - 1).to_string());
    }
    Ok(Text::from(result.as_str()))
}

/// Formats a binary64 value with up to 100 fractional digits.
pub fn to_fixed(value: f64, digits: f64, fuel: &mut Fuel) -> Result<Text, Fault> {
    fuel.charge(16)?;
    let digits = if digits.is_nan() { 0.0 } else { digits.trunc() };
    if !(0.0..=100.0).contains(&digits) {
        return Err(Fault::Range);
    }
    if let Some(name) = special(value) {
        return Ok(Text::from(name));
    }
    if value.abs() >= 1e21 {
        return to_decimal(value, fuel);
    }

    let digits = digits as usize;
    let (significand, exponent) = binary(value);
    let mut integer = Decimal::new(significand);
    for _ in 0..digits {
        integer.multiply(5, fuel)?;
    }
    let mut shift = exponent + digits as i32;
    if shift > 0 {
        while shift > 0 {
            let step = shift.min(29);
            integer.multiply(1 << step, fuel)?;
            shift -= step;
        }
    } else {
        while shift < 0 && !integer.0.is_empty() {
            let step = (-shift).min(29);
            let divisor = 1 << step;
            let remainder = integer.divide(divisor, fuel)?;
            shift += step;
            if shift == 0 && remainder >= divisor / 2 {
                integer.increment();
            }
        }
    }

    let integer = integer.format();
    let mut result = String::new();
    if value < 0.0 {
        result.push('-');
    }
    if digits == 0 {
        result.push_str(&integer);
    } else if integer.len() <= digits {
        result.push_str("0.");
        result.extend(std::iter::repeat_n('0', digits - integer.len()));
        result.push_str(&integer);
    } else {
        let point = integer.len() - digits;
        result.push_str(&integer[..point]);
        result.push('.');
        result.push_str(&integer[point..]);
    }
    Ok(Text::from(result.as_str()))
}

/// Formats an explicit radix when the portable implementation fixes the digits.
///
/// Power-of-two bases cover every binary64 value. Other nondecimal bases
/// support safe integers; fractional and larger inputs are unsupported.
pub fn to_radix(value: f64, radix: f64, fuel: &mut Fuel) -> Result<Option<Text>, Fault> {
    fuel.charge(16)?;
    let radix = radix.trunc();
    if !(2.0..=36.0).contains(&radix) {
        return Err(Fault::Range);
    }
    if radix == 10.0 {
        return to_decimal(value, fuel).map(Some);
    }
    if let Some(name) = special(value) {
        return Ok(Some(Text::from(name)));
    }
    if value == 0.0 {
        return Ok(Some(Text::from("0")));
    }
    let radix = radix as u32;
    let mut result = String::new();
    if value.is_sign_negative() {
        result.push('-');
    }
    if radix.is_power_of_two() {
        let (significand, exponent) = binary(value);
        let width = radix.trailing_zeros() as i32;
        let high_bit = 63 - significand.leading_zeros() as i32 + exponent;
        let low_bit = significand.trailing_zeros() as i32 + exponent;
        let top_digit = high_bit.div_euclid(width).max(0);
        let bottom_digit = low_bit.div_euclid(width).min(0);
        fuel.charge((top_digit - bottom_digit + 1) as u64)?;
        for digit in (bottom_digit..=top_digit).rev() {
            if digit == -1 {
                result.push('.');
            }
            let shift = digit * width - exponent;
            let group = if shift < 0 {
                significand.checked_shl(shift.unsigned_abs())
            } else {
                significand.checked_shr(shift as u32)
            };
            let number = group.unwrap_or(0) as u32 & (radix - 1);
            result.push(char::from_digit(number, radix).expect("valid radix digit"));
        }
    } else {
        let value = value.abs();
        if value.fract() != 0.0 || value > 9_007_199_254_740_991.0 {
            return Ok(None);
        }
        let radix = u64::from(radix);
        let mut integer = value as u64;
        let mut reversed = Vec::new();
        while integer != 0 {
            fuel.charge(1)?;
            let digit = (integer % radix) as u32;
            reversed.push(char::from_digit(digit, radix as u32).expect("valid radix digit"));
            integer /= radix;
        }
        result.extend(reversed.into_iter().rev());
    }
    Ok(Some(Text::from(result.as_str())))
}

fn special(value: f64) -> Option<&'static str> {
    if value.is_nan() {
        Some("NaN")
    } else if value == f64::INFINITY {
        Some("Infinity")
    } else if value == f64::NEG_INFINITY {
        Some("-Infinity")
    } else {
        None
    }
}

fn binary(value: f64) -> (u64, i32) {
    let bits = value.to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1 << 52) - 1);
    if exponent == 0 {
        (fraction, -1074)
    } else {
        (fraction | (1 << 52), exponent - 1075)
    }
}

// Compare the exact binary value to (coefficient - 1/2) × 10^power
// independently of floating-point rounding. Strip powers of two first.
fn is_lower_midpoint(value: f64, coefficient: u64, power: i32) -> bool {
    let (significand, exponent) = binary(value);
    let zeros = significand.trailing_zeros();
    if exponent + zeros as i32 != power - 1 {
        return false;
    }
    let odd = u128::from(significand >> zeros);
    let midpoint = u128::from(2 * coefficient - 1);
    let Some(five) = 5u128.checked_pow(power.unsigned_abs()) else {
        return false;
    };
    if power >= 0 {
        midpoint.checked_mul(five) == Some(odd)
    } else {
        odd.checked_mul(five) == Some(midpoint)
    }
}

const BASE: u64 = 1_000_000_000;
struct Decimal(Vec<u32>);

impl Decimal {
    fn new(mut value: u64) -> Self {
        let mut words = Vec::new();
        while value != 0 {
            words.push((value % BASE) as u32);
            value /= BASE;
        }
        Self(words)
    }

    fn multiply(&mut self, scale: u32, fuel: &mut Fuel) -> Result<(), Fault> {
        fuel.charge((self.0.len() as u64).max(1))?;
        let mut carry = 0;
        for word in &mut self.0 {
            let value = u64::from(*word) * u64::from(scale) + carry;
            *word = (value % BASE) as u32;
            carry = value / BASE;
        }
        if carry != 0 {
            self.0.push(carry as u32);
        }
        Ok(())
    }

    fn divide(&mut self, scale: u32, fuel: &mut Fuel) -> Result<u32, Fault> {
        fuel.charge(self.0.len() as u64)?;
        let scale = u64::from(scale);
        let mut carry = 0;
        for word in self.0.iter_mut().rev() {
            let value = (carry * BASE) + u64::from(*word);
            *word = (value / scale) as u32;
            carry = value % scale;
        }
        while self.0.last() == Some(&0) {
            self.0.pop();
        }
        Ok(carry as u32)
    }

    fn increment(&mut self) {
        for word in &mut self.0 {
            *word += 1;
            if u64::from(*word) != BASE {
                return;
            }
            *word = 0;
        }
        self.0.push(1);
    }

    fn format(&self) -> String {
        use std::fmt::Write;
        let Some((last, rest)) = self.0.split_last() else {
            return String::from("0");
        };
        let mut result = last.to_string();
        for word in rest.iter().rev() {
            write!(&mut result, "{word:09}").expect("write a decimal word");
        }
        result
    }
}
