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
    if exact && end != unsigned.len() {
        return NAN;
    }
    let value = decimal_magnitude(&unsigned[..end], front, after);
    if negative { -value } else { value }
}

crate::select_build! {
    browser {
        use compact_decimal as decimal_magnitude;
    }
    full {
        fn decimal_magnitude(bytes: &[u8], _: usize, _: usize) -> f64 {
            std::str::from_utf8(bytes)
                .ok()
                .and_then(|ascii| ascii.parse::<f64>().ok())
                .unwrap_or(NAN)
        }
    }
}

/// Converts a validated unsigned decimal using the radix accumulator. Keeping
/// 800 significant digits spans every binary64 rounding boundary. Even the
/// smallest midpoints have at most 54 bits times 5^1075 as their decimal
/// coefficient (under 770 digits). Later digits can only break an exact tie.
#[cfg(any(test, all(feature = "browser", not(feature = "server"))))]
fn compact_decimal(bytes: &[u8], front: usize, after: usize) -> f64 {
    let end = front + usize::from(bytes.get(front) == Some(&b'.')) + after;
    let digits = bytes[..end].iter().copied().filter(|&b| b != b'.');
    let Some(zeros) = digits.clone().position(|b| b != b'0') else {
        return 0.0;
    };
    let mut exponent = front as i64 - zeros as i64 - 1;
    if end < bytes.len() {
        let (negative, digits) = sign(&bytes[end + 1..]);
        let mut power = 0i64;
        for &digit in digits {
            power = (power * 10 + i64::from(digit - b'0')).min(1 << 40);
        }
        exponent += if negative { -power } else { power };
    }
    if exponent < -324 {
        return 0.0;
    }
    if exponent > 308 {
        return f64::INFINITY;
    }

    let count = (front + after - zeros).min(800);
    let mut power = exponent as i32 + 1 - count as i32;
    let mut digits = digits.skip(zeros);
    // Both operands are exact, so the hardware rounds just once.
    if count <= 15 && power.abs() <= 22 {
        let mut value = 0.0;
        for digit in digits {
            value = value * 10.0 + f64::from(digit - b'0');
        }
        let mut scale = 1.0;
        for _ in 0..power.abs() {
            scale *= 10.0;
        }
        return if power < 0 {
            value / scale
        } else {
            value * scale
        };
    }

    // Append low zero words before division to retain at least 54 bits.
    // 10^e >= 2^(4e) for negative e. At most 43 padding words and 84
    // coefficient words fit here, including the smallest subnormals.
    let padding = (54 + 4 * (-exponent).max(0) as usize).div_ceil(32);
    let mut words = [0u32; 128];
    let mut used = 0;
    // Nine decimal digits fit in one word.
    let mut remaining = count;
    while remaining != 0 {
        let step = remaining.min(9);
        let chunk = digits
            .by_ref()
            .take(step)
            .fold(0, |n, digit| n * 10 + u32::from(digit - b'0'));
        accumulate(&mut words, &mut used, 10u32.pow(step as u32), chunk);
        remaining -= step;
    }
    let mut sticky = digits.any(|digit| digit != b'0');
    while power > 0 {
        let step = power.min(9);
        accumulate(&mut words, &mut used, 10u32.pow(step as u32), 0);
        power -= step;
    }
    words.copy_within(..used, padding);
    words[..padding].fill(0);
    used += padding;
    while power < 0 {
        let step = (-power).min(9);
        let divisor = 10u64.pow(step as u32);
        let mut remainder = 0;
        for word in words[..used].iter_mut().rev() {
            let n = (remainder << 32) | u64::from(*word);
            *word = (n / divisor) as u32;
            remainder = n % divisor;
        }
        sticky |= remainder != 0;
        while words[used - 1] == 0 {
            used -= 1;
        }
        power += step;
    }
    rounded(&words[..used], padding * 32, sticky)
}

fn accumulate(words: &mut [u32], used: &mut usize, radix: u32, digit: u32) -> bool {
    let mut carry = u64::from(digit);
    for word in &mut words[..*used] {
        carry += u64::from(*word) * u64::from(radix);
        *word = carry as u32;
        carry >>= 32;
    }
    if carry != 0 {
        if *used == words.len() {
            return false;
        }
        words[*used] = carry as u32;
        *used += 1;
    }
    true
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
        overflow = !accumulate(&mut words, &mut used, radix, digit);
    }
    if consumed == 0 || exact && consumed != bytes.len() {
        return Ok(NAN);
    }
    let magnitude = if overflow {
        f64::INFINITY
    } else {
        fuel.charge(bit_count(&words[..used]) as u64)?;
        rounded(&words[..used], 0, false)
    };
    Ok(if negative { -magnitude } else { magnitude })
}

fn bit_count(words: &[u32]) -> usize {
    words
        .last()
        .map_or(0, |last| words.len() * 32 - last.leading_zeros() as usize)
}

/// Rounds the unsigned integer times 2^(-shift) to nearest, ties to even.
fn rounded(words: &[u32], shift: usize, sticky: bool) -> f64 {
    let bits = bit_count(words);
    let drop = bits.saturating_sub(53).max(shift.saturating_sub(1074));
    if drop > bits {
        return 0.0;
    }
    let bit = |position: usize| (words[position / 32] >> (position % 32)) & 1;

    let mut mantissa = (drop..bits)
        .rev()
        .fold(0u64, |value, index| (value << 1) | u64::from(bit(index)));
    if drop != 0
        && bit(drop - 1) != 0
        && (sticky || mantissa & 1 != 0 || (0..drop - 1).any(|index| bit(index) != 0))
    {
        mantissa += 1;
    }
    if shift > drop + 1022 {
        mantissa as f64 * f64::from_bits(1 << (1074 + drop - shift))
    } else {
        mantissa as f64 * f64::from_bits(((1023 + drop - shift) as u64) << 52)
    }
}

#[test]
fn decimal_rounding_matches_binary64_across_the_exponent_range() {
    fn check(text: &str) {
        let coefficient = text.split(['e', 'E']).next().unwrap();
        let (front, after) = coefficient.split_once('.').unwrap_or((coefficient, ""));
        assert_eq!(
            compact_decimal(text.as_bytes(), front.len(), after.len()).to_bits(),
            text.parse::<f64>().unwrap().to_bits(),
            "{text}"
        );
    }
    for exponent in -326..=310 {
        for digits in [
            "1",
            "4.9406564584124654",
            "2.2250738585072012",
            "1.7976931348623158",
        ] {
            check(&format!("{digits}e{exponent}"));
        }
    }
    // Exercise nonzero remainders and carries across word boundaries.
    let mut seed = 1u64;
    for _ in 0..2048 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        check(&format!("{seed}e-{}", (seed >> 32) % 345));
        check(&format!("{seed}e{}", (seed >> 32) % 291));
    }
    let midpoint = "1.00000000000000011102230246251565404236316680908203125";
    check(midpoint);
    check(&format!("{midpoint}{}1", "0".repeat(900)));
    check(&format!("0.{}123e+1000", "0".repeat(999)));
    check(&format!("{}e-1123", "9".repeat(800)));
    for text in [
        "0.",
        ".1",
        "9007199254740993",
        "9007199254740995",
        "1e99999999999999999999",
        "1e-99999999999999999999",
    ] {
        check(text);
    }
}
