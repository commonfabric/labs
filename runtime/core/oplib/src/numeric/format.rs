//! Decimal formatting of binary64 values with ECMAScript rounding and notation.

use crate::{Fault, Fuel, text::Text};

/// Appends ASCII decimal digits with a point before the fractional part.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn decimal_point(out: &mut String, digits: &str, point: usize) {
    let (whole, fraction) = digits.split_at_checked(point).expect("decimal digits");
    out.push_str(whole);
    if !fraction.is_empty() {
        out.push('.');
        out.push_str(fraction);
    }
}

/// Formats a binary64 value using ECMAScript's shortest decimal representation.
pub fn to_decimal(value: f64, fuel: &mut Fuel) -> Result<Text, Fault> {
    fuel.charge(8)?;
    if let Some(name) = special(value) {
        return Ok(Text::from(name));
    }
    if value == 0.0 {
        return Ok(Text::from("0"));
    }
    // The shortest round-tripping decimal breaks ties toward an even coefficient.
    let mut buffer = zmij::Buffer::new();
    let candidate = buffer.format_finite(value.abs());
    let (digits, exponent) = candidate
        .split_once('e')
        .map_or((candidate, 0), |(digits, exponent)| {
            (digits, exponent.parse().expect("decimal exponent"))
        });
    let mut coefficient = 0u64;
    let mut fractional = 0;
    let mut past_point = false;
    for digit in digits.bytes() {
        if digit == b'.' {
            past_point = true;
        } else {
            coefficient = coefficient * 10 + u64::from(digit - b'0');
            fractional += i32::from(past_point);
        }
    }
    let mut power = exponent - fractional;
    while coefficient.is_multiple_of(10) {
        coefficient /= 10;
        power += 1;
    }
    #[cfg(not(target_arch = "wasm32"))]
    let digits = coefficient.to_string();
    #[cfg(target_arch = "wasm32")]
    let digits = {
        let mut digits = String::with_capacity(20);
        append_digits(&mut digits, coefficient, 1);
        digits
    };
    let point = i32::try_from(digits.len()).expect("short decimal") + power;
    let mut result = String::new();
    if value.is_sign_negative() {
        result.push('-');
    }
    if (1..=21).contains(&point) {
        let point = point as usize;
        if point < digits.len() {
            decimal_point(&mut result, &digits, point);
        } else {
            result.push_str(&digits);
            result.extend(std::iter::repeat_n('0', point - digits.len()));
        }
    } else if (-5..=0).contains(&point) {
        result.push_str("0.");
        result.extend(std::iter::repeat_n('0', (-point) as usize));
        result.push_str(&digits);
    } else {
        decimal_point(&mut result, &digits, 1);
        result.push('e');
        if point > 0 {
            result.push('+');
        }
        result.push_str(&integer(i64::from(point - 1)));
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
        decimal_point(&mut result, &integer, point);
    }
    Ok(Text::from(result.as_str()))
}

/// Formats a binary64 in an explicit radix from 2 through 36.
/// Nondecimal digit selection is pinned to binary64 arithmetic.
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
        format_nonbinary(value.abs(), radix, &mut result, fuel)?;
    }
    Ok(Some(Text::from(result.as_str())))
}

fn format_nonbinary(
    value: f64,
    radix: u32,
    result: &mut String,
    fuel: &mut Fuel,
) -> Result<(), Fault> {
    let base = f64::from(radix);
    let mut integer = value.trunc();
    let mut fraction = value - integer;
    let mut tail = Vec::new();
    // Stop when the next digit cannot change the represented binary64.
    let mut delta = ((value.next_up() - value) * 0.5).max(f64::from_bits(1));
    while fraction >= delta && fraction > 0.0 {
        fuel.charge(1)?;
        fraction *= base;
        delta *= base;
        let digit = fraction as u8;
        fraction -= f64::from(digit);
        tail.push(digit);
        if (fraction > 0.5 || (fraction == 0.5 && digit % 2 == 1)) && fraction + delta > 1.0 {
            // Carry into the nearest digit that can be incremented.
            while let Some(last) = tail.pop() {
                fuel.charge(1)?;
                if u32::from(last) + 1 < radix {
                    tail.push(last + 1);
                    break;
                }
            }
            if tail.is_empty() {
                integer += 1.0;
            }
            break;
        }
    }

    let mut digits = Vec::new();
    while {
        let quotient = integer / base;
        quotient.next_up() - quotient > 1.0
    } {
        fuel.charge(1)?;
        digits.push('0');
        integer /= base;
    }
    loop {
        fuel.charge(1)?;
        let remainder = integer % base;
        digits.push(char::from_digit(remainder as u32, radix).expect("valid radix digit"));
        integer = (integer - remainder) / base;
        if integer == 0.0 {
            break;
        }
    }
    result.extend(digits.into_iter().rev());
    if !tail.is_empty() {
        result.push('.');
        result.extend(
            tail.into_iter()
                .map(|digit| char::from_digit(digit.into(), radix).expect("valid radix digit")),
        );
    }
    Ok(())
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

    #[cfg(target_arch = "wasm32")]
    fn format(&self) -> String {
        let Some((&last, rest)) = self.0.split_last() else {
            return String::from("0");
        };
        let mut result = integer(i64::from(last));
        for &word in rest.iter().rev() {
            append_digits(&mut result, u64::from(word), 9);
        }
        result
    }

    #[cfg(not(target_arch = "wasm32"))]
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

/// Formats decimal coefficients, exponents and signed integers.
pub(super) fn integer(value: i64) -> String {
    #[cfg(not(target_arch = "wasm32"))]
    return value.to_string();
    #[cfg(target_arch = "wasm32")]
    {
        let mut text = String::with_capacity(20);
        if value < 0 {
            text.push('-');
        }
        append_digits(&mut text, value.unsigned_abs(), 1);
        text
    }
}

/// Appends a decimal magnitude, padding interior base-billion words with zeros.
#[cfg(target_arch = "wasm32")]
fn append_digits(text: &mut String, mut value: u64, width: usize) {
    let mut digits = [b'0'; 20];
    let mut start = digits.len();
    while value != 0 {
        start -= 1;
        digits[start] += (value % 10) as u8;
        value /= 10;
    }
    text.push_str(std::str::from_utf8(&digits[start.min(20 - width)..]).expect("decimal digits"));
}
