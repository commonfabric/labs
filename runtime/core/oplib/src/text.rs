//! Implements code-unit operations over a canonical extended UTF-8 string.

use std::cmp::Ordering;

use super::{Fault, Fuel};

/// Largest string value, counted in UTF-16 code units across all encodings.
pub const MAX_STRING_UNITS: usize = 1_048_576;

const MAX_OUTPUT: usize = 32 * 1024 * 1024;

/// Returns the two or three conjoining jamo of a modern Hangul syllable.
#[cfg(any(
    all(feature = "search", any(not(feature = "browser"), feature = "server")),
    all(feature = "text", not(feature = "unicode-normalization"))
))]
pub(crate) fn hangul(c: char) -> Option<impl Iterator<Item = char>> {
    let syllable = (c as u32).checked_sub(0xac00).filter(|&s| s < 11_172)?;
    let trailing = syllable % 28;
    let points = [
        0x1100 + syllable / 588,
        0x1161 + syllable % 588 / 28,
        0x11a7 + trailing,
    ];
    Some(
        points
            .into_iter()
            .take(if trailing == 0 { 2 } else { 3 })
            .map(|p| char::from_u32(p).unwrap()),
    )
}

struct ReplacementOutput {
    units: Vec<u16>,
    limit: usize,
    width: usize,
}

impl ReplacementOutput {
    fn append_slice(&mut self, units: &[u16], fuel: &mut Fuel) -> Result<(), Fault> {
        self.append(units.len(), units.iter().copied(), fuel)
    }

    /// Checks capacity and charges fuel before consuming the code units.
    fn append(
        &mut self,
        length: usize,
        units: impl Iterator<Item = u16>,
        fuel: &mut Fuel,
    ) -> Result<(), Fault> {
        if length > self.limit - self.units.len() {
            return Err(Fault::Range);
        }
        fuel.charge((length * self.width) as u64)?;
        self.units.extend(units);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_callback_result_exceeds_capacity_remaining_after_the_prefix() {
        let mut replacement = Some(Text::from("x".repeat(MAX_OUTPUT / 3).as_str()));
        let result = Text::from("ab").replace_with(
            &Text::from("b"),
            false,
            &mut Fuel::new(MAX_OUTPUT as u64 * 2),
            |_, _, _, _| Ok(replacement.take().unwrap()),
        );
        assert_eq!(result, Err(Fault::Range));
    }

    #[test]
    fn oversized_replacement_code_units_are_never_consumed() {
        let mut output = ReplacementOutput {
            units: vec![u16::from(b'a')],
            limit: 2,
            width: 3,
        };
        let units = std::iter::from_fn(|| panic!("expanded an oversized replacement"));
        assert_eq!(
            output.append(2, units, &mut Fuel::new(10)),
            Err(Fault::Range)
        );
    }
}

/// A JavaScript string, including unpaired UTF-16 surrogates.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Text {
    bytes: Vec<u8>,
    ascii: bool,
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Self {
            bytes: text.as_bytes().to_vec(),
            ascii: text.is_ascii(),
        }
    }
}

/// A comparison of two well-formed UTF-8 strings.
#[derive(Clone, Copy)]
pub enum Utf8Match {
    Find,
    Last,
    Includes,
    Prefix,
    Suffix,
}

/// A UTF-8 slice or an individual surrogate produced by code-unit splitting.
pub enum SplitPart<'a> {
    Utf8(&'a str),
    Surrogate(u16),
}

/// Splits well-formed source text without copying slices or discarding code units.
pub fn utf8_split<E>(
    value: &str,
    separator: Option<&str>,
    limit: usize,
    mut append: impl FnMut(SplitPart<'_>) -> Result<(), E>,
) -> Result<(), E> {
    match separator {
        None if limit != 0 => append(SplitPart::Utf8(value))?,
        None => {}
        Some("") => {
            let mut remaining = limit;
            for (offset, scalar) in value.char_indices() {
                if remaining == 0 {
                    break;
                }
                let end = offset + scalar.len_utf8();
                if scalar.len_utf16() == 1 {
                    append(SplitPart::Utf8(&value[offset..end]))?;
                    remaining -= 1;
                } else {
                    for &unit in scalar.encode_utf16(&mut [0; 2]).iter().take(remaining) {
                        append(SplitPart::Surrogate(unit))?;
                        remaining -= 1;
                    }
                }
            }
        }
        Some(separator) => {
            let mut start = 0;
            for _ in 0..limit {
                let found = find(value.as_bytes(), separator.as_bytes(), start, false);
                append(SplitPart::Utf8(&value[start..found.unwrap_or(value.len())]))?;
                let Some(end) = found else { break };
                start = end + separator.len();
            }
        }
    }
    Ok(())
}

/// Counts JavaScript code units without allocating a UTF-16 copy.
pub fn utf8_length(value: &str) -> usize {
    code_units(value.as_bytes())
}

// Count lead bytes directly so search can keep byte offsets throughout.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn code_units(bytes: &[u8]) -> usize {
    let mut units = 0;
    for &byte in bytes {
        units += usize::from(byte & 0xc0 != 0x80) + usize::from(byte >= 0xf0);
    }
    units
}

// Walk to the first code point boundary at or after the UTF-16 position.
#[inline(never)]
fn utf8_boundary(value: &str, position: usize) -> (usize, usize) {
    code_boundary(value.as_bytes(), position)
}

#[inline(never)]
fn code_boundary(bytes: &[u8], position: usize) -> (usize, usize) {
    let mut units = 0;
    let mut boundary = 0;
    while units < position && boundary < bytes.len() {
        // A leading byte has zero, two, three, or four leading one bits.
        let leading_ones = bytes[boundary].leading_ones();
        boundary += leading_ones.max(1) as usize;
        units += 1 + usize::from(leading_ones == 4);
    }
    (boundary, units)
}

/// Returns a JavaScript substring of well-formed text, or no slice if it
/// would contain an unpaired surrogate.
pub fn utf8_range(value: &str, start: f64, end: Option<f64>, slice: bool) -> Option<&str> {
    let len = utf8_length(value);
    let offset = if slice { relative_index } else { clamped };
    let start = offset(start, len);
    let end = end.map_or(len, |end| offset(end, len));
    let (start, end) = if slice {
        (start, end.max(start))
    } else {
        (start.min(end), start.max(end))
    };
    if start == end {
        return Some("");
    }
    let (left, from) = utf8_boundary(value, start);
    let (right, to) = utf8_boundary(&value[left..], end - start);
    (from == start && to == end - start).then(|| &value[left..left + right])
}

/// Matches well-formed UTF-8, interpreting positions and results as UTF-16.
#[inline(never)]
pub fn utf8_match(value: &str, needle: &str, position: usize, kind: Utf8Match) -> isize {
    let (boundary, units) = if position >= value.len() {
        if matches!(kind, Utf8Match::Find | Utf8Match::Last) && needle.is_empty() {
            return utf8_length(value) as isize;
        }
        (value.len(), 0)
    } else {
        utf8_boundary(value, position)
    };
    let inside_pair = units > position;
    if needle.is_empty() {
        return (units - usize::from(inside_pair)) as isize;
    }
    let value = value.as_bytes();
    let needle = needle.as_bytes();
    match kind {
        Utf8Match::Find | Utf8Match::Last | Utf8Match::Includes => {
            let backward = matches!(kind, Utf8Match::Last);
            let start = if backward && inside_pair {
                boundary - 4
            } else {
                boundary
            };
            match find(value, needle, start, backward) {
                Some(index) if backward => code_units(&value[..index]) as isize,
                Some(index) if matches!(kind, Utf8Match::Find) => {
                    (units + code_units(&value[boundary..index])) as isize
                }
                Some(_) => 0,
                None => -1,
            }
        }
        Utf8Match::Prefix => {
            if !inside_pair && value[boundary..].starts_with(needle) {
                0
            } else {
                -1
            }
        }
        Utf8Match::Suffix => {
            if !inside_pair && value[..boundary].ends_with(needle) {
                0
            } else {
                -1
            }
        }
    }
}

impl Text {
    /// Encodes UTF-16, preserving each unpaired surrogate.
    pub fn from_utf16(units: &[u16]) -> Self {
        let mut bytes = Vec::with_capacity(units.len());
        let mut ascii = true;
        for decoded in char::decode_utf16(units.iter().copied()) {
            match decoded {
                Ok(character) => {
                    ascii &= character.is_ascii();
                    bytes.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
                }
                Err(unpaired) => {
                    let unit = unpaired.unpaired_surrogate();
                    ascii = false;
                    bytes.extend_from_slice(&[
                        0xe0 | (unit >> 12) as u8,
                        0x80 | ((unit >> 6) as u8 & 0x3f),
                        0x80 | (unit as u8 & 0x3f),
                    ]);
                }
            }
        }
        Self { bytes, ascii }
    }

    /// Decodes the canonical stored representation, preserving unpaired surrogates.
    pub fn from_index_key(bytes: &[u8]) -> Result<Self, Fault> {
        if let Ok(text) = std::str::from_utf8(bytes) {
            return Ok(Self::from(text));
        }
        let mut units = Vec::new();
        let mut remaining = bytes;
        loop {
            match std::str::from_utf8(remaining) {
                Ok(text) => {
                    units.extend(text.encode_utf16());
                    break;
                }
                Err(invalid) => {
                    let (prefix, suffix) = remaining.split_at(invalid.valid_up_to());
                    units.extend(
                        std::str::from_utf8(prefix)
                            .map_err(|_| Fault::Syntax)?
                            .encode_utf16(),
                    );
                    let [0xed, middle @ 0xa0..=0xbf, end @ 0x80..=0xbf, rest @ ..] = suffix else {
                        return Err(Fault::Syntax);
                    };
                    units.push(0xd000 | (u16::from(middle & 0x3f) << 6) | u16::from(end & 0x3f));
                    remaining = rest;
                }
            }
        }
        let text = Self::from_utf16(&units);
        if text.index_key() == bytes {
            Ok(text)
        } else {
            Err(Fault::Syntax)
        }
    }

    /// Returns the storage bytes, which also serve as the binary index key.
    pub fn index_key(&self) -> &[u8] {
        &self.bytes
    }

    /// Decodes the JavaScript code units, including unpaired surrogates.
    pub fn to_utf16(&self) -> Vec<u16> {
        if self.ascii {
            return self.bytes.iter().map(|&byte| u16::from(byte)).collect();
        }
        self.utf16_units().collect()
    }

    fn utf16_units(&self) -> impl Iterator<Item = u16> + '_ {
        self.points()
            .flat_map(|(point, _)| {
                if point <= 0xffff {
                    [Some(point as u16), None]
                } else {
                    let scalar = point - 0x1_0000;
                    [
                        Some(0xd800 | (scalar >> 10) as u16),
                        Some(0xdc00 | (scalar as u16 & 0x3ff)),
                    ]
                }
            })
            .flatten()
    }

    /// Tests the value bound without allocating a UTF-16 copy.
    pub fn fits_value_limit(&self) -> bool {
        self.bytes.len() <= MAX_STRING_UNITS
            || (!self.ascii && code_units(&self.bytes) <= MAX_STRING_UNITS)
    }

    /// Returns the number of UTF-16 code units.
    pub fn length(&self, fuel: &mut Fuel) -> Result<usize, Fault> {
        self.charge(fuel)?;
        Ok(if self.ascii {
            self.bytes.len()
        } else if let Ok(value) = std::str::from_utf8(&self.bytes) {
            utf8_length(value)
        } else {
            self.points()
                .map(|(point, _)| usize::from(point > 0xffff) + 1)
                .sum()
        })
    }

    /// Orders strings by code point and charges both input byte lengths.
    pub fn compare(&self, other: &Self, fuel: &mut Fuel) -> Result<Ordering, Fault> {
        self.charge(fuel)?;
        other.charge(fuel)?;
        Ok(self.bytes.cmp(&other.bytes))
    }

    /// Returns the code unit at an exact integral index.
    pub fn index(&self, index: f64, fuel: &mut Fuel) -> Result<Option<Self>, Fault> {
        self.charge(fuel)?;
        Ok((index >= 0.0 && index.fract() == 0.0)
            .then(|| self.unit_at(index as usize))
            .flatten()
            .map(|unit| Self::from_utf16(&[unit])))
    }

    /// Returns the code unit at a relative index, counting negative indices from the end.
    pub fn at(&self, index: f64, fuel: &mut Fuel) -> Result<Option<Self>, Fault> {
        let len = self.length(fuel)?;
        Ok(element_at(index, len)
            .and_then(|index| self.unit_at(index))
            .map(|unit| Self::from_utf16(&[unit])))
    }

    /// Returns one code unit or an empty string if the position is outside the string.
    pub fn char_at(&self, index: f64, fuel: &mut Fuel) -> Result<Self, Fault> {
        Ok(self
            .char_code_at(index, fuel)?
            .map_or_else(|| Self::from(""), |unit| Self::from_utf16(&[unit])))
    }

    /// Returns the numeric code unit, with absence representing JavaScript NaN.
    pub fn char_code_at(&self, index: f64, fuel: &mut Fuel) -> Result<Option<u16>, Fault> {
        self.charge(fuel)?;
        if self.ascii {
            let index = integer(index);
            return Ok((index >= 0.0)
                .then(|| self.bytes.get(index as usize))
                .flatten()
                .copied()
                .map(u16::from));
        }
        Ok(code_at(&self.bytes, index, false).map(|point| point as u16))
    }

    /// Returns the Unicode scalar or surrogate at a UTF-16 position.
    pub fn code_point_at(&self, index: f64, fuel: &mut Fuel) -> Result<Option<u32>, Fault> {
        self.charge(fuel)?;
        if self.ascii {
            let index = integer(index);
            return Ok((index >= 0.0)
                .then(|| self.bytes.get(index as usize))
                .flatten()
                .copied()
                .map(u32::from));
        }
        Ok(code_at(&self.bytes, index, true))
    }

    /// Returns a UTF-16 range, letting negative positions count from the end.
    pub fn slice(&self, start: f64, end: Option<f64>, fuel: &mut Fuel) -> Result<Self, Fault> {
        let len = self.length(fuel)?;
        let start = relative_index(start, len);
        let end = end
            .map_or(len, |value| relative_index(value, len))
            .max(start);
        Ok(self.units_between(start, end))
    }

    /// Returns a UTF-16 range, clamping and swapping the bounds as JavaScript does.
    pub fn substring(&self, start: f64, end: Option<f64>, fuel: &mut Fuel) -> Result<Self, Fault> {
        let len = self.length(fuel)?;
        let start = clamped(start, len);
        let end = end.map_or(len, |value| clamped(value, len));
        Ok(self.units_between(start.min(end), start.max(end)))
    }

    /// Finds the first matching UTF-16 range at or after the position.
    pub fn index_of(
        &self,
        needle: &Self,
        from: f64,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Fault> {
        self.find(needle, from, false, fuel)
    }

    fn utf8_pair<'a>(&'a self, needle: &'a Self) -> Option<(&'a str, &'a str)> {
        Some((
            std::str::from_utf8(&self.bytes).ok()?,
            std::str::from_utf8(&needle.bytes).ok()?,
        ))
    }

    /// Finds the last matching UTF-16 range at or before the position.
    /// An omitted or NaN position starts from the end.
    pub fn last_index_of(
        &self,
        needle: &Self,
        from: Option<f64>,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Fault> {
        let from = from
            .filter(|position| !position.is_nan())
            .unwrap_or(f64::INFINITY);
        self.find(needle, from, true, fuel)
    }

    /// Tests whether the needle starts at the given code-unit position.
    pub fn starts_with(&self, needle: &Self, from: f64, fuel: &mut Fuel) -> Result<bool, Fault> {
        self.charge(fuel)?;
        needle.charge(fuel)?;
        if let Some((value, text)) = self.utf8_pair(needle) {
            return Ok(utf8_match(value, text, from as usize, Utf8Match::Prefix) >= 0);
        }
        Ok(if self.ascii && needle.ascii {
            self.bytes[clamped(from, self.bytes.len())..].starts_with(&needle.bytes)
        } else {
            let units = self.to_utf16();
            units[clamped(from, units.len())..].starts_with(&needle.to_utf16())
        })
    }

    /// Tests whether the needle ends at the given or final code-unit position.
    pub fn ends_with(
        &self,
        needle: &Self,
        end: Option<f64>,
        fuel: &mut Fuel,
    ) -> Result<bool, Fault> {
        self.charge(fuel)?;
        needle.charge(fuel)?;
        if let Some((value, text)) = self.utf8_pair(needle) {
            return Ok(utf8_match(
                value,
                text,
                end.map_or(usize::MAX, |end| end as usize),
                Utf8Match::Suffix,
            ) >= 0);
        }
        let end = |length| end.map_or(length, |position| clamped(position, length));
        Ok(if self.ascii && needle.ascii {
            self.bytes[..end(self.bytes.len())].ends_with(&needle.bytes)
        } else {
            let units = self.to_utf16();
            units[..end(units.len())].ends_with(&needle.to_utf16())
        })
    }

    fn find(
        &self,
        needle: &Self,
        from: f64,
        backward: bool,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Fault> {
        self.charge(fuel)?;
        needle.charge(fuel)?;
        if let Some((value, text)) = self.utf8_pair(needle) {
            let kind = if backward {
                Utf8Match::Last
            } else {
                Utf8Match::Find
            };
            return Ok(usize::try_from(utf8_match(value, text, from as usize, kind)).ok());
        }
        Ok(if self.ascii && needle.ascii {
            find(
                &self.bytes,
                &needle.bytes,
                clamped(from, self.bytes.len()),
                backward,
            )
        } else {
            let units = self.to_utf16();
            let needle = needle.to_utf16();
            let start = clamped(from, units.len());
            find(&units, &needle, start, backward)
        })
    }

    /// Returns one string per code point, retaining unmatched surrogates.
    pub fn characters(&self, fuel: &mut Fuel) -> Result<Vec<Self>, Fault> {
        self.charge(fuel)?;
        Ok(self
            .points()
            .map(|(point, bytes)| Self {
                bytes: bytes.to_vec(),
                ascii: point < 0x80,
            })
            .collect())
    }

    /// Joins two strings, pairing surrogates that meet at the boundary.
    pub fn concat(&self, suffix: &Self, fuel: &mut Fuel) -> Result<Self, Fault> {
        self.charge(fuel)?;
        suffix.charge(fuel)?;
        if self.ascii && suffix.ascii {
            return Ok(Self {
                bytes: [&self.bytes[..], &suffix.bytes[..]].concat(),
                ascii: true,
            });
        }
        let mut units = self.to_utf16();
        units.extend(suffix.to_utf16());
        Ok(Self::from_utf16(&units))
    }

    /// Repeats the string, charging input and output against a 32 MiB output bound.
    pub fn repeat(&self, count: f64, fuel: &mut Fuel) -> Result<Self, Fault> {
        self.charge(fuel)?;
        let count = integer(count);
        if !count.is_finite() || count < 0.0 {
            return Err(Fault::Range);
        }
        if self.bytes.is_empty() || count == 0.0 {
            return Ok(Self::from(""));
        }
        if count > (MAX_OUTPUT / self.bytes.len()) as f64 {
            return Err(Fault::Range);
        }
        let count = count as usize;
        fuel.charge((self.bytes.len() * count) as u64)?;
        if self.ascii {
            Ok(Self {
                bytes: self.bytes.repeat(count),
                ascii: true,
            })
        } else {
            Ok(Self::from_utf16(&self.to_utf16().repeat(count)))
        }
    }

    /// Pads to a UTF-16 length, truncating the last copy of the filler by code unit.
    pub fn pad(
        &self,
        target: f64,
        filler: Option<&Self>,
        start: bool,
        fuel: &mut Fuel,
    ) -> Result<Self, Fault> {
        self.charge(fuel)?;
        if let Some(filler) = filler {
            filler.charge(fuel)?;
        }
        fuel.charge(8)?;
        let target = integer(target);
        let units = self.to_utf16();
        if target <= units.len() as f64 || filler.is_some_and(|text| text.bytes.is_empty()) {
            return Ok(self.clone());
        }
        // Extended UTF-8 uses at most three bytes per code unit.
        let width = if self.ascii && filler.is_none_or(|text| text.ascii) {
            1
        } else {
            3
        };
        if target > (MAX_OUTPUT / width) as f64 {
            return Err(Fault::Range);
        }
        let target = target as usize;
        fuel.charge((target * width) as u64)?;
        let fill = filler.map_or_else(|| vec![32], Self::to_utf16);
        let padding = || fill.iter().copied().cycle().take(target - units.len());
        let mut result = Vec::with_capacity(target);
        if start {
            result.extend(padding());
        }
        result.extend(&units);
        if !start {
            result.extend(padding());
        }
        Ok(Self::from_utf16(&result))
    }

    /// Splits on a literal separator, with an absent separator returning the receiver.
    pub fn split(
        &self,
        separator: Option<&Self>,
        limit: Option<u32>,
        fuel: &mut Fuel,
    ) -> Result<Vec<Self>, Fault> {
        self.charge(fuel)?;
        if let Some(separator) = separator {
            separator.charge(fuel)?;
        }
        let limit = limit.unwrap_or(u32::MAX) as usize;
        if limit == 0 {
            return Ok(Vec::new());
        }
        let Some(separator) = separator else {
            return Ok(vec![self.clone()]);
        };
        let units = self.to_utf16();
        let needle = separator.to_utf16();
        let mut result = Vec::new();
        let mut append = |segment: &[u16]| {
            // Bound the number of returned strings as well as the bytes scanned.
            if result.len() == MAX_OUTPUT / size_of::<Self>() {
                return Err(Fault::Range);
            }
            fuel.charge(1)?;
            result.push(Self::from_utf16(segment));
            Ok(result.len() < limit)
        };
        if needle.is_empty() {
            for unit in units.iter().take(limit) {
                append(std::slice::from_ref(unit))?;
            }
        } else {
            let mut previous = 0;
            let complete = nonoverlapping_matches(&units, &needle, |index| {
                let next = append(&units[previous..index])?;
                previous = index + needle.len();
                Ok(next)
            })?;
            if complete {
                append(&units[previous..])?;
            }
        }
        Ok(result)
    }

    /// Replaces literal matches using JavaScript's string substitution tokens.
    pub fn replace(
        &self,
        needle: &Self,
        replacement: &Self,
        all: bool,
        fuel: &mut Fuel,
    ) -> Result<Self, Fault> {
        self.replace_with_unit_limit(needle, replacement, all, usize::MAX, fuel)
    }

    /// Replaces literal matches with a consumer's UTF-16 size limit.
    pub fn replace_with_unit_limit(
        &self,
        needle: &Self,
        replacement: &Self,
        all: bool,
        max_units: usize,
        fuel: &mut Fuel,
    ) -> Result<Self, Fault> {
        self.charge(fuel)?;
        needle.charge(fuel)?;
        replacement.charge(fuel)?;
        let needle = needle.to_utf16();
        let substitution = replacement.to_utf16();
        let width = if self.ascii && replacement.ascii {
            1
        } else {
            3
        };
        let output_limit = max_units.min(MAX_OUTPUT / width);
        self.replacing(
            &needle,
            all,
            output_limit,
            width,
            fuel,
            |source, index, end, output, fuel| {
                let mut rest = substitution.as_slice();
                while let Some((unit, tail)) = rest.split_first() {
                    // Even empty substitutions consume template processing fuel.
                    fuel.charge(1)?;
                    rest = tail;
                    let resolved = if *unit == u16::from(b'$') {
                        match tail
                            .first()
                            .copied()
                            .and_then(|unit| u8::try_from(unit).ok())
                        {
                            Some(b'$') => Some(std::slice::from_ref(unit)),
                            Some(b'&') => Some(&source[index..end]),
                            Some(b'`') => Some(&source[..index]),
                            Some(b'\'') => Some(&source[end..]),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    if let Some(resolved) = resolved {
                        output.append_slice(resolved, fuel)?;
                        rest = &rest[1..];
                    } else {
                        output.append_slice(std::slice::from_ref(unit), fuel)?;
                    }
                }
                Ok(())
            },
        )
    }

    /// Replaces literal matches with the result of a pure callback. The
    /// callback receives the matched units, their UTF-16 offset, and the
    /// source units, and uses the same fuel budget.
    pub fn replace_with(
        &self,
        needle: &Self,
        all: bool,
        fuel: &mut Fuel,
        mut replace: impl FnMut(&[u16], usize, &[u16], &mut Fuel) -> Result<Self, Fault>,
    ) -> Result<Self, Fault> {
        self.charge(fuel)?;
        needle.charge(fuel)?;
        let needle = needle.to_utf16();
        self.replacing(
            &needle,
            all,
            MAX_OUTPUT / 3,
            3,
            fuel,
            |source, index, end, output, fuel| {
                fuel.charge(1)?;
                let result = replace(&source[index..end], index, source, fuel)?;
                let length = result.length(fuel)?;
                output.append(length, result.utf16_units(), fuel)
            },
        )
    }

    fn replacing(
        &self,
        needle: &[u16],
        all: bool,
        output_limit: usize,
        width: usize,
        fuel: &mut Fuel,
        mut replace: impl FnMut(
            &[u16],
            usize,
            usize,
            &mut ReplacementOutput,
            &mut Fuel,
        ) -> Result<(), Fault>,
    ) -> Result<Self, Fault> {
        let source = self.to_utf16();
        let mut output = ReplacementOutput {
            units: Vec::new(),
            limit: output_limit,
            width,
        };
        let mut previous = 0;
        nonoverlapping_matches(&source, needle, |index| {
            output.append_slice(&source[previous..index], fuel)?;
            let end = index + needle.len();
            replace(&source, index, end, &mut output, fuel)?;
            previous = end;
            Ok(all)
        })?;
        output.append_slice(&source[previous..], fuel)?;
        Ok(Self::from_utf16(&output.units))
    }

    /// Applies default Unicode casing, preserving unpaired surrogates.
    pub fn case(&self, upper: bool, fuel: &mut Fuel) -> Result<Self, Fault> {
        self.charge(fuel)?;
        if self.ascii {
            return Ok(Self {
                bytes: if upper {
                    self.bytes.to_ascii_uppercase()
                } else {
                    self.bytes.to_ascii_lowercase()
                },
                ascii: true,
            });
        }
        // The pinned Rust Unicode tables expand one scalar to at most three.
        // Reserve three times the input bytes before materializing any expansion.
        let bound = self.bytes.len().checked_mul(3).ok_or(Fault::Range)?;
        if bound > MAX_OUTPUT {
            return Err(Fault::Range);
        }
        fuel.charge(bound as u64)?;
        let mut bytes = Vec::with_capacity(self.bytes.len());
        let mut remaining = self.bytes.as_slice();
        loop {
            let (prefix, suffix) = match std::str::from_utf8(remaining) {
                Ok(text) => (text, &[][..]),
                Err(invalid) => {
                    let (prefix, suffix) = remaining.split_at(invalid.valid_up_to());
                    (
                        std::str::from_utf8(prefix).expect("valid UTF-8 prefix"),
                        suffix,
                    )
                }
            };
            #[cfg(all(feature = "text", not(feature = "unicode-normalization")))]
            crate::compact::case(prefix, upper, &mut bytes);
            #[cfg(any(not(feature = "text"), feature = "unicode-normalization"))]
            {
                let converted = if upper {
                    prefix.to_uppercase()
                } else {
                    prefix.to_lowercase()
                };
                bytes.extend_from_slice(converted.as_bytes());
            }
            if suffix.is_empty() {
                break;
            }
            // An unpaired surrogate interrupts the neighboring casing context.
            bytes.extend_from_slice(&suffix[..3]);
            remaining = &suffix[3..];
        }
        Ok(Self {
            ascii: bytes.is_ascii(),
            bytes,
        })
    }

    /// Strips ECMAScript white space from the chosen ends.
    pub fn trim(&self, start: bool, end: bool, fuel: &mut Fuel) -> Result<Self, Fault> {
        self.charge(fuel)?;
        let mut first = None;
        let mut last = 0;
        let mut position = 0;
        for (point, bytes) in self.points() {
            if !is_whitespace(point) {
                first.get_or_insert(position);
                last = position + bytes.len();
            }
            position += bytes.len();
        }
        let from = if start {
            first.unwrap_or(self.bytes.len())
        } else {
            0
        };
        let to = if end {
            last.max(from)
        } else {
            self.bytes.len()
        };
        let bytes = self.bytes[from..to].to_vec();
        let ascii = bytes.is_ascii();
        Ok(Self { bytes, ascii })
    }

    fn charge(&self, fuel: &mut Fuel) -> Result<(), Fault> {
        fuel.charge((self.bytes.len() as u64).max(1))
    }

    fn unit_at(&self, position: usize) -> Option<u16> {
        if self.ascii {
            self.bytes.get(position).map(|&byte| u16::from(byte))
        } else {
            self.to_utf16().get(position).copied()
        }
    }

    fn units_between(&self, from: usize, to: usize) -> Self {
        if self.ascii {
            Self {
                bytes: self.bytes[from..to].to_vec(),
                ascii: true,
            }
        } else {
            Self::from_utf16(&self.to_utf16()[from..to])
        }
    }

    fn points(&self) -> impl Iterator<Item = (u32, &[u8])> {
        points(&self.bytes)
    }
}

/// Returns the UTF-16 code unit or Unicode code point at a numeric position.
pub fn utf8_code_at(value: &str, index: f64, scalar: bool) -> Option<u32> {
    code_at(value.as_bytes(), index, scalar)
}

fn code_at(bytes: &[u8], index: f64, scalar: bool) -> Option<u32> {
    let index = integer(index);
    if index < 0.0 {
        return None;
    }
    let position = index as usize;
    if position >= bytes.len() {
        return None;
    }
    let (offset, units) = code_boundary(bytes, position);
    if units > position {
        return Some(
            0xdc00
                | (u32::from(bytes[offset - 2] & 0x0f) << 6)
                | u32::from(bytes[offset - 1] & 0x3f),
        );
    }
    let (point, _) = points(&bytes[offset..]).next()?;
    Some(if scalar || point <= 0xffff {
        point
    } else {
        0xd800 | ((point - 0x1_0000) >> 10)
    })
}

fn points(mut rest: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    std::iter::from_fn(move || {
        let &first = rest.first()?;
        let (len, mask) = match first {
            0x00..=0x7f => (1, 0x7f),
            0xc2..=0xdf => (2, 0x1f),
            0xe0..=0xef => (3, 0x0f),
            _ => (4, 0x07),
        };
        let (bytes, next) = rest.split_at(len);
        rest = next;
        let point = bytes[1..]
            .iter()
            .fold(u32::from(first & mask), |point, &byte| {
                (point << 6) | u32::from(byte & 0x3f)
            });
        Some((point, bytes))
    })
}

fn find<T: Eq>(haystack: &[T], needle: &[T], start: usize, backward: bool) -> Option<usize> {
    if needle.is_empty() {
        return Some(start);
    }
    let (first, end) = if backward {
        (0, start.saturating_add(needle.len()).min(haystack.len()))
    } else {
        (start, haystack.len())
    };
    if needle.len() > end - first {
        return None;
    }

    // A prefix table keeps a failed comparison from rescanning matched input.
    let prefix = match_prefix(needle);
    let mut matched = 0;
    let mut last = None;
    for (offset, unit) in haystack[first..end].iter().enumerate() {
        matched = extend_match(needle, &prefix, matched, unit);
        if matched == needle.len() {
            let index = Some(first + offset + 1 - needle.len());
            if !backward {
                return index;
            }
            last = index;
            matched = prefix[matched - 1];
        }
    }
    last
}

fn nonoverlapping_matches<T: Eq>(
    haystack: &[T],
    needle: &[T],
    mut visit: impl FnMut(usize) -> Result<bool, Fault>,
) -> Result<bool, Fault> {
    if needle.is_empty() {
        for index in 0..=haystack.len() {
            if !visit(index)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    if needle.len() > haystack.len() {
        return Ok(true);
    }
    let prefix = match_prefix(needle);
    let mut matched = 0;
    for (offset, unit) in haystack.iter().enumerate() {
        matched = extend_match(needle, &prefix, matched, unit);
        if matched == needle.len() {
            if !visit(offset + 1 - needle.len())? {
                return Ok(false);
            }
            matched = 0;
        }
    }
    Ok(true)
}

fn match_prefix<T: Eq>(needle: &[T]) -> Vec<usize> {
    let mut prefix = vec![0; needle.len()];
    for position in 1..needle.len() {
        prefix[position] = extend_match(needle, &prefix, prefix[position - 1], &needle[position]);
    }
    prefix
}

fn extend_match<T: Eq>(needle: &[T], prefix: &[usize], mut matched: usize, unit: &T) -> usize {
    while matched != 0 && &needle[matched] != unit {
        matched = prefix[matched - 1];
    }
    matched + usize::from(&needle[matched] == unit)
}

/// Converts an ECMAScript numeric offset to an index relative to a sequence.
pub fn relative_index(value: f64, length: usize) -> usize {
    (from_end(value, length) as usize).min(length)
}

/// The index of the element that `at` reads, or nothing outside the sequence.
pub fn element_at(value: f64, length: usize) -> Option<usize> {
    let value = from_end(value, length);
    (0.0..length as f64)
        .contains(&value)
        .then_some(value as usize)
}

/// Rounds an offset and counts a negative one from the end.
fn from_end(value: f64, length: usize) -> f64 {
    let value = integer(value);
    if value < 0.0 {
        length as f64 + value
    } else {
        value
    }
}

fn clamped(value: f64, length: usize) -> usize {
    (integer(value) as usize).min(length)
}

fn integer(value: f64) -> f64 {
    if value.is_nan() { 0.0 } else { value.trunc() }
}

/// The ends from which to remove ECMAScript white space.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TrimEnds {
    Both,
    Start,
    End,
}

/// Trims ECMAScript white space from well-formed text.
pub fn utf8_trim(value: &str, ends: TrimEnds) -> &str {
    let whitespace = |point: char| is_whitespace(u32::from(point));
    let value = if ends == TrimEnds::End {
        value
    } else {
        value.trim_start_matches(whitespace)
    };
    if ends == TrimEnds::Start {
        value
    } else {
        value.trim_end_matches(whitespace)
    }
}

/// Reports whether a code point belongs to ECMAScript white space or line terminators.
pub fn is_whitespace(point: u32) -> bool {
    matches!(point, 0x0009..=0x000d | 0x0020 | 0x00a0 | 0x1680 | 0x2000..=0x200a
        | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}
