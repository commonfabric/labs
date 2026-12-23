//! ECMAScript numeric string grammar and correctly rounded radix accumulation.

use std::{cmp::Ordering, iter::repeat};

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

/// Reports whether text is a complete decimal number that rounds to a finite
/// binary64 value. The work follows the length of the text.
pub fn is_finite_decimal(text: &str) -> bool {
    // Halfway from the largest finite value to the next power of two. A tie
    // rounds up, to infinity.
    const LIMIT: &[u8] = b"\
        179769313486231580793728971405303415079934132710037826936173778980444968\
        292764750946649017977587207096330286416692887910946555547851940402630657\
        488671505820681908902000708383676273854845817711531764475730270069855571\
        366959622842914819860834936475292719074168444365510704342711559699508093\
        042880177904174497792";
    complete_decimal(text)
        .is_some_and(|(_, number)| number.is_none_or(|number| number.compare(LIMIT, 308).is_lt()))
}

/// Reports whether text is zero or a complete positive decimal number that
/// rounds to at most one. The work follows the length of the text.
pub fn is_unit_decimal(text: &str) -> bool {
    // Halfway from one to the next binary64 value. A tie rounds down, to one.
    const LIMIT: &[u8] = b"100000000000000011102230246251565404236316680908203125";
    complete_decimal(text).is_some_and(|(negative, number)| {
        number.is_none_or(|number| !negative && number.compare(LIMIT, 0).is_le())
    })
}

/// Returns the sign of a complete decimal number, and its digits unless it is
/// zero.
fn complete_decimal(text: &str) -> Option<(bool, Option<Scientific<'_>>)> {
    let (negative, bytes) = sign(text.as_bytes());
    let (front, after, end) = decimal_parts(bytes)?;
    (end == bytes.len()).then(|| (negative, Scientific::new(bytes, front, after)))
}

/// The digits of a nonzero decimal number from the first one that is not
/// zero. `exponent` is the power of ten of that digit.
struct Scientific<'a> {
    whole: &'a [u8],
    fraction: &'a [u8],
    exponent: i64,
}

impl<'a> Scientific<'a> {
    /// Splits a number that [`decimal_parts`] measured. `bytes` must end where
    /// the number ends. Returns `None` for zero.
    fn new(bytes: &'a [u8], front: usize, after: usize) -> Option<Self> {
        let (whole, rest) = bytes.split_at(front);
        let point = usize::from(rest.first() == Some(&b'.'));
        let (fraction, rest) = rest[point..].split_at(after);
        let zeros = whole.iter().chain(fraction).position(|&b| b != b'0')?;
        let mut exponent = front as i64 - zeros as i64 - 1;
        if let [_, power @ ..] = rest {
            let (negative, digits) = sign(power);
            let power = digits.iter().fold(0i64, |power, digit| {
                (power * 10 + i64::from(digit - b'0')).min(1 << 40)
            });
            exponent += if negative { -power } else { power };
        }
        Some(Self {
            whole: &whole[zeros.min(front)..],
            fraction: &fraction[zeros.saturating_sub(front)..],
            exponent,
        })
    }

    fn digits(&self) -> impl Iterator<Item = u8> {
        self.whole.iter().chain(self.fraction).copied()
    }

    /// Orders the number against another one. The first of `digits` must not be
    /// zero, and `exponent` is the power of ten of that digit.
    fn compare(&self, digits: &[u8], exponent: i64) -> Ordering {
        self.exponent.cmp(&exponent).then_with(|| {
            let count = digits.len().max(self.whole.len() + self.fraction.len());
            let padded = digits.iter().copied().chain(repeat(b'0')).take(count);
            self.digits().chain(repeat(b'0')).take(count).cmp(padded)
        })
    }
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
    let Some((front, after, end)) = decimal_parts(unsigned) else {
        return NAN;
    };
    if exact && end != unsigned.len() {
        return NAN;
    }
    let value = decimal_magnitude(&unsigned[..end], front, after);
    if negative { -value } else { value }
}

/// Reads the longest unsigned decimal number at the start of the bytes. Returns
/// the counts of digits before and after its point, and its length.
fn decimal_parts(bytes: &[u8]) -> Option<(usize, usize, usize)> {
    let front = digit_count(bytes);
    let mut end = front;
    let mut after = 0;
    if bytes.get(front) == Some(&b'.') {
        after = digit_count(&bytes[front + 1..]);
        end += after + 1;
    }
    if front + after == 0 {
        return None;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let exponent = &bytes[end + 1..];
        let (_, digits) = sign(exponent);
        let length = digit_count(digits);
        if length != 0 {
            end += 1 + exponent.len() - digits.len() + length;
        }
    }
    Some((front, after, end))
}

crate::select_build! {
    browser {
        use compact_decimal as decimal_magnitude;
    }
    full {
        fn decimal_magnitude(bytes: &[u8], front: usize, after: usize) -> f64 {
            // The standard parser misreads an exponent of 655,360 or more. A
            // long row of zeros can cancel one.
            if bytes.len() - front - after > "e99999".len() {
                return compact_decimal(bytes, front, after);
            }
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
fn compact_decimal(bytes: &[u8], front: usize, after: usize) -> f64 {
    let Some(number) = Scientific::new(bytes, front, after) else {
        return 0.0;
    };
    let exponent = number.exponent;
    if exponent < -324 {
        return 0.0;
    }
    if exponent > 308 {
        return f64::INFINITY;
    }

    let count = (number.whole.len() + number.fraction.len()).min(800);
    let mut power = exponent as i32 + 1 - count as i32;
    let mut digits = number.digits();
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

/// A text whose zeros cancel a large exponent keeps its value.
#[test]
fn a_large_exponent_that_zeros_cancel_keeps_the_value() {
    let zeros = "0".repeat(655_360);
    for (text, value) in [
        (format!("1{zeros}e-655360"), 1.0),
        (format!("-25{zeros}E-655361"), -2.5),
        (format!("0.{zeros}1e+655361"), 1.0),
        (format!("0.{zeros}15e655363"), 150.0),
        (format!("1{zeros}e-700000"), 0.0),
        (format!("1{zeros}.e-655050"), f64::INFINITY),
        ("1e655360".into(), f64::INFINITY),
        ("1e-0000000000000001".into(), 0.1),
    ] {
        let text = Text::from(text.as_str());
        let shown = format!("{} units", text.to_utf16().len());
        let mut fuel = Fuel::new(1 << 24);
        assert_eq!(number_from_text(&text, &mut fuel), Ok(value), "{shown}");
        assert_eq!(parse_float(&text, &mut fuel), Ok(value), "{shown}");
    }
}

#[test]
fn decimal_ranges_match_the_standard_library() {
    let mut texts = vec![String::new()];
    let mut start = 0;
    for _ in 0..5 {
        let end = texts.len();
        for index in start..end {
            for next in [
                "0", "1", "9", ".", "+", "-", "e", "E", " ", "inf", "nan", "x",
            ] {
                texts.push(format!("{}{next}", texts[index]));
            }
        }
        start = end;
    }
    // Step the last digits across each limit, with the point in three places.
    for (limit, exponent) in [
        ("10000000000000001110223024625156540423631668090820312", 0),
        (
            "17976931348623158079372897140530341507993413271003782693617377898044496829276475094664901797758720709633028641669288791094655554785194040263065748867150582068190890200070838367627385484581771153176447573027006985557136695962284291481986083493647529271907416844436551070434271155969950809304288017790417449779",
            308,
        ),
        ("17976931348623157", 308),
        ("17976931348623158", 308),
        ("1", 0),
        ("1", 1),
        ("1", 308),
        ("1", 309),
        ("9", -1),
        ("9", 307),
    ] {
        // The two long limits end in 5 and 2, so these include both exact ties
        // and their neighbors.
        for digits in ["", "0", "1", "2", "5", "9", "20", "21", "50", "51"]
            .map(|last| format!("{limit}{last}"))
        {
            let (first, rest) = digits.split_at(1);
            for number in [
                format!("{first}.{rest}e{exponent}"),
                format!("0.0{digits}e{}", exponent + 2),
                format!("{digits}.e{}", exponent + 1 - digits.len() as i32),
            ] {
                texts.extend(["", "+", "-"].map(|sign| format!("{sign}{number}")));
            }
        }
    }
    for text in [
        "Infinity",
        "\u{661}",
        "1e99999999999999999999",
        "0e99999999999999999999",
    ] {
        texts.extend(["", "+", "-"].map(|sign| format!("{sign}{text}")));
    }
    // Many zeros can cancel a large exponent. The standard parser misreads an
    // exponent of 655,360 or more, so these state the result.
    let zeros = "0".repeat(700_000);
    for (exponent, finite, unit) in [
        (-700_000, true, true),
        (-699_999, true, false),
        (-699_600, false, false),
    ] {
        let text = format!("1{zeros}e{exponent}");
        assert_eq!(is_finite_decimal(&text), finite, "{exponent}");
        assert_eq!(is_unit_decimal(&text), unit, "{exponent}");
    }
    assert!(is_unit_decimal(&format!("0.{zeros}1e700001")));
    assert!(!is_finite_decimal(&format!("0.{zeros}1e700400")));
    // Long random digits, with exponents on both sides of each limit.
    let mut seed = 1u64;
    let mut random = |bound: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 33) % bound
    };
    for _ in 0..20_000 {
        let sign = ["", "", "+", "-"][random(4) as usize];
        let most = [3, 20, 400, 1200][random(4) as usize];
        let count = 1 + random(most) as usize;
        let mut digits: String = (0..count).map(|_| random(10).to_string()).collect();
        if random(3) == 0 {
            digits.replace_range(..count / 2, &"0".repeat(count / 2));
        }
        let point = random(count as u64 + 1) as usize;
        digits.insert(point, '.');
        let limit = [0, 308, -324, 0][random(4) as usize];
        let exponent = limit - point as i64 + random(9) as i64 - 4;
        let suffix = ["", "", "", "", "", "", "e", "é", "٣", "\0"][random(10) as usize];
        texts.push(format!("{sign}{digits}e{exponent}{suffix}"));
        texts.push(format!("{sign}{digits}{suffix}"));
    }
    for text in texts {
        let value = text.parse::<f64>().ok().filter(|value| value.is_finite());
        assert_eq!(is_finite_decimal(&text), value.is_some(), "{text:?}");
        // A negative number is refused even where rounding gives zero.
        let digits = text.split(['e', 'E']).next().unwrap();
        let negative = text.starts_with('-') && digits.contains(|c| matches!(c, '1'..='9'));
        let unit = value.is_some_and(|value| (0.0..=1.0).contains(&value)) && !negative;
        assert_eq!(is_unit_decimal(&text), unit, "{text:?}");
    }
    assert!(!is_unit_decimal("-1e-400"));
}
