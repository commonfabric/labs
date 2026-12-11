//! ECMAScript numeric string grammar and correctly rounded radix accumulation.

use super::{Fault, Fuel, NAN};
use crate::text::Text;

/// Converts a complete ECMAScript numeric string to binary64.
pub fn number_from_text(text: &Text, fuel: &mut Fuel) -> Result<f64, Fault> {
    let trimmed = text.trim(true, true, fuel)?;
    let bytes = trimmed.index_key();
    if bytes.is_empty() {
        return Ok(0.0);
    }
    let radix = match bytes {
        [b'0', b'x' | b'X', ..] => Some(16),
        [b'0', b'o' | b'O', ..] => Some(8),
        [b'0', b'b' | b'B', ..] => Some(2),
        _ => None,
    };
    if let Some(radix) = radix {
        return integer_prefix(&bytes[2..], radix, false, true, fuel);
    }
    Ok(decimal(bytes, true))
}

/// Converts the longest leading ECMAScript decimal number.
pub fn parse_float(text: &Text, fuel: &mut Fuel) -> Result<f64, Fault> {
    let trimmed = text.trim(true, false, fuel)?;
    Ok(decimal(trimmed.index_key(), false))
}

/// Converts the leading digits using JavaScript's radix and sign rules.
pub fn parse_int(text: &Text, radix: f64, fuel: &mut Fuel) -> Result<f64, Fault> {
    fuel.charge(8)?;
    let trimmed = text.trim(true, false, fuel)?;
    let (negative, bytes) = sign(trimmed.index_key());
    let radix = if radix.is_finite() {
        radix.trunc().rem_euclid(4_294_967_296.0) as u32 as i32
    } else {
        0
    };
    if radix != 0 && !(2..=36).contains(&radix) {
        return Ok(NAN);
    }
    if matches!(radix, 0 | 16) && matches!(bytes, [b'0', b'x' | b'X', ..]) {
        return integer_prefix(&bytes[2..], 16, negative, false, fuel);
    }
    let radix = if radix == 0 { 10 } else { radix as u32 };
    integer_prefix(bytes, radix, negative, false, fuel)
}

fn sign(bytes: &[u8]) -> (bool, &[u8]) {
    match bytes {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        _ => (false, bytes),
    }
}

fn decimal(bytes: &[u8], exact: bool) -> f64 {
    let (negative, unsigned) = sign(bytes);
    if unsigned.starts_with(b"Infinity") && (!exact || unsigned.len() == 8) {
        return if negative {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let front = digit_count(unsigned);
    let mut end = front;
    let mut after = 0;
    if unsigned.get(front) == Some(&b'.') {
        after = digit_count(&unsigned[front + 1..]);
        end += after + 1;
    }
    if front + after == 0 {
        return NAN;
    }
    if matches!(unsigned.get(end), Some(b'e' | b'E')) {
        let exponent = &unsigned[end + 1..];
        let (_, digits) = sign(exponent);
        let length = digit_count(digits);
        if length != 0 {
            end += 1 + exponent.len() - digits.len() + length;
        }
    }
    end += bytes.len() - unsigned.len();
    if exact && end != bytes.len() {
        return NAN;
    }
    std::str::from_utf8(&bytes[..end])
        .ok()
        .and_then(|ascii| ascii.parse::<f64>().ok())
        .unwrap_or(NAN)
}

fn digit_count(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count()
}

fn integer_prefix(
    bytes: &[u8],
    radix: u32,
    negative: bool,
    exact: bool,
    fuel: &mut Fuel,
) -> Result<f64, Fault> {
    // 1024 integer bits cover every finite binary64 magnitude.
    let mut words = [0u32; 32];
    let mut used = 0;
    let mut overflow = false;
    let mut consumed = 0;
    for byte in bytes {
        let Some(digit) = char::from(*byte).to_digit(radix) else {
            break;
        };
        consumed += 1;
        if overflow {
            continue;
        }
        fuel.charge(used as u64)?;
        let mut carry = u64::from(digit);
        for word in &mut words[..used] {
            carry += u64::from(*word) * u64::from(radix);
            *word = carry as u32;
            carry >>= 32;
        }
        if carry != 0 {
            if used == words.len() {
                overflow = true;
            } else {
                words[used] = carry as u32;
                used += 1;
            }
        }
    }
    if consumed == 0 || exact && consumed != bytes.len() {
        return Ok(NAN);
    }
    let magnitude = if overflow {
        f64::INFINITY
    } else {
        magnitude(&words[..used], fuel)?
    };
    Ok(if negative { -magnitude } else { magnitude })
}

fn magnitude(words: &[u32], fuel: &mut Fuel) -> Result<f64, Fault> {
    let Some(last) = words.last() else {
        return Ok(0.0);
    };
    let bits = words.len() * 32 - last.leading_zeros() as usize;
    let drop = bits.saturating_sub(53);
    let bit = |position: usize| (words[position / 32] >> (position % 32)) & 1;
    fuel.charge(bits as u64)?;
    let mut mantissa = (drop..bits)
        .rev()
        .fold(0u64, |value, index| (value << 1) | u64::from(bit(index)));
    if drop != 0
        && bit(drop - 1) != 0
        && (mantissa & 1 != 0 || (0..drop - 1).any(|index| bit(index) != 0))
    {
        mantissa += 1;
    }
    Ok(mantissa as f64 * f64::from_bits(((1023 + drop) as u64) << 52))
}
