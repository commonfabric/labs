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

/// The bytes between two counted positions of a text that is not ASCII.
const BLOCK: usize = 128;

/// The fuel for finding a position in a text that is not ASCII.
const WIDE_POSITION: u64 = 4;

/// The bytes that a search reads for one unit of fuel.
const SEARCHED: usize = 8;

/// The bytes that a copy moves for one unit of fuel.
const COPIED: usize = 64;

/// Encodes a surrogate that has no partner.
fn surrogate(unit: u16) -> [u8; 3] {
    [
        0xe0 | (unit >> 12) as u8,
        0x80 | ((unit >> 6) as u8 & 0x3f),
        0x80 | (unit as u8 & 0x3f),
    ]
}

/// Returns the first or the second code unit of a code point.
fn unit_of(point: u32, second: bool) -> u16 {
    if point <= 0xffff {
        point as u16
    } else if second {
        0xdc00 | (point as u16 & 0x3ff)
    } else {
        0xd800 | ((point - 0x1_0000) >> 10) as u16
    }
}

/// A JavaScript string, including unpaired UTF-16 surrogates.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Text {
    bytes: Vec<u8>,
    /// The length in UTF-16 code units. It equals the number of bytes exactly
    /// for ASCII, where a position is also a byte offset.
    units: usize,
    /// The code units before each block after the first, for other texts of
    /// more than one block. They let a read by position start near its place.
    before: Option<Box<[u32]>>,
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Self::new(text.as_bytes().to_vec())
    }
}

/// Counts the code units of the code points that start in these bytes.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn code_units(bytes: &[u8]) -> usize {
    let mut units = 0;
    for &byte in bytes {
        units += usize::from(byte & 0xc0 != 0x80) + usize::from(byte >= 0xf0);
    }
    units
}

impl Text {
    /// Takes the canonical bytes and counts their code units.
    fn new(bytes: Vec<u8>) -> Self {
        if bytes.is_ascii() {
            return Self {
                units: bytes.len(),
                bytes,
                before: None,
            };
        }
        let mut units = 0;
        let mut before = Vec::with_capacity(bytes.len() / BLOCK);
        for block in bytes.chunks(BLOCK) {
            if units != 0 {
                before.push(units as u32);
            }
            units += code_units(block);
        }
        Self {
            bytes,
            units,
            before: (!before.is_empty()).then(|| before.into()),
        }
    }

    fn is_ascii(&self) -> bool {
        self.units == self.bytes.len()
    }

    /// Encodes UTF-16, preserving each unpaired surrogate.
    pub fn from_utf16(units: &[u16]) -> Self {
        let mut bytes = Vec::with_capacity(units.len());
        for decoded in char::decode_utf16(units.iter().copied()) {
            match decoded {
                Ok(character) => {
                    bytes.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
                }
                Err(unpaired) => {
                    bytes.extend_from_slice(&surrogate(unpaired.unpaired_surrogate()));
                }
            }
        }
        Self::new(bytes)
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
        if self.is_ascii() {
            return self.bytes.iter().map(|&byte| u16::from(byte)).collect();
        }
        self.utf16_units().collect()
    }

    fn utf16_units(&self) -> impl Iterator<Item = u16> + '_ {
        self.points()
            .flat_map(|(point, _)| {
                let second = (point > 0xffff).then(|| unit_of(point, true));
                [Some(unit_of(point, false)), second]
            })
            .flatten()
    }

    /// Tests the value bound without allocating a UTF-16 copy.
    pub fn fits_value_limit(&self) -> bool {
        self.units <= MAX_STRING_UNITS
    }

    /// Returns the number of UTF-16 code units.
    pub fn units(&self) -> usize {
        self.units
    }

    /// Returns the number of UTF-16 code units for one unit of fuel.
    pub fn length(&self, fuel: &mut Fuel) -> Result<usize, Fault> {
        fuel.charge(1)?;
        Ok(self.units)
    }

    /// Orders strings by code point and charges both input byte lengths.
    pub fn compare(&self, other: &Self, fuel: &mut Fuel) -> Result<Ordering, Fault> {
        self.charge(fuel)?;
        other.charge(fuel)?;
        Ok(self.bytes.cmp(&other.bytes))
    }

    /// Returns the code unit at an exact integral index.
    pub fn index(&self, index: f64, fuel: &mut Fuel) -> Result<Option<Self>, Fault> {
        self.charge_position(fuel)?;
        Ok((index >= 0.0 && index.fract() == 0.0)
            .then(|| self.unit_at(index as usize))
            .flatten()
            .map(|unit| Self::from_utf16(&[unit])))
    }

    /// Returns the code unit at a relative index, counting negative indices from the end.
    pub fn at(&self, index: f64, fuel: &mut Fuel) -> Result<Option<Self>, Fault> {
        self.charge_position(fuel)?;
        let index = integer(index);
        let index = if index < 0.0 {
            self.units as f64 + index
        } else {
            index
        };
        Ok((index >= 0.0)
            .then(|| self.unit_at(index as usize))
            .flatten()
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
        self.charge_position(fuel)?;
        let index = integer(index);
        Ok((index >= 0.0)
            .then(|| self.unit_at(index as usize))
            .flatten())
    }

    /// Returns the Unicode scalar or surrogate at a UTF-16 position.
    pub fn code_point_at(&self, index: f64, fuel: &mut Fuel) -> Result<Option<u32>, Fault> {
        self.charge_position(fuel)?;
        let index = integer(index);
        let found = (index >= 0.0).then(|| self.point_at(index as usize));
        Ok(found.flatten().map(|(point, second)| {
            if second {
                u32::from(unit_of(point, true))
            } else {
                point
            }
        }))
    }

    /// Returns a UTF-16 range, letting negative positions count from the end.
    pub fn slice(&self, start: f64, end: Option<f64>, fuel: &mut Fuel) -> Result<Self, Fault> {
        let start = relative_index(start, self.units);
        let end = end.map_or(self.units, |value| relative_index(value, self.units));
        self.part(start, end.max(start), fuel)
    }

    /// Returns a UTF-16 range, clamping and swapping the bounds as JavaScript does.
    pub fn substring(&self, start: f64, end: Option<f64>, fuel: &mut Fuel) -> Result<Self, Fault> {
        let start = clamped(start, self.units);
        let end = end.map_or(self.units, |value| clamped(value, self.units));
        self.part(start.min(end), start.max(end), fuel)
    }

    /// Finds the first matching UTF-16 range at or after the position.
    pub fn index_of(
        &self,
        needle: &Self,
        from: f64,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Fault> {
        self.find(needle, clamped(from, self.units), false, fuel)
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
            .map_or(self.units, |position| clamped(position, self.units));
        self.find(needle, from, true, fuel)
    }

    /// Tests whether the needle starts at the given code-unit position.
    pub fn starts_with(&self, needle: &Self, from: f64, fuel: &mut Fuel) -> Result<bool, Fault> {
        self.has_part(needle, clamped(from, self.units), fuel)
    }

    /// Tests whether the needle ends at the given or final code-unit position.
    pub fn ends_with(
        &self,
        needle: &Self,
        end: Option<f64>,
        fuel: &mut Fuel,
    ) -> Result<bool, Fault> {
        let end = end.map_or(self.units, |position| clamped(position, self.units));
        match end.checked_sub(needle.units) {
            Some(start) => self.has_part(needle, start, fuel),
            None => self.charge_position(fuel).map(|()| false),
        }
    }

    fn has_part(&self, needle: &Self, start: usize, fuel: &mut Fuel) -> Result<bool, Fault> {
        let end = start.saturating_add(needle.units);
        if end > self.units {
            return self.charge_position(fuel).map(|()| false);
        }
        Ok(self.part(start, end, fuel)? == *needle)
    }

    /// Searches from a position in one direction, and charges for the bytes
    /// between that position and the match, or the end of the text.
    fn find(
        &self,
        needle: &Self,
        start: usize,
        backward: bool,
        fuel: &mut Fuel,
    ) -> Result<Option<usize>, Fault> {
        self.charge_position(fuel)?;
        fuel.charge((needle.bytes.len() / SEARCHED) as u64)?;
        if needle.units == 0 {
            return Ok(Some(start));
        }
        if std::str::from_utf8(&needle.bytes).is_err() {
            // An unpaired surrogate also matches one half of a pair, which the
            // bytes do not show.
            self.charge(fuel)?;
            return Ok(find(&self.to_utf16(), &needle.to_utf16(), start, backward));
        }
        let (mut offset, before) = self.boundary(start);
        if !backward && before < start {
            offset += 4;
        }
        let all = if backward {
            &self.bytes[..self.bytes.len().min(offset + needle.bytes.len())]
        } else {
            &self.bytes[offset..]
        };
        // Reads no more than the fuel pays for.
        let paid = usize::try_from(fuel.remaining())
            .unwrap_or(usize::MAX)
            .saturating_mul(SEARCHED)
            .saturating_add(SEARCHED - 1)
            .min(all.len());
        let (from, found) = if backward {
            let from = all.len() - paid;
            (from, find(&all[from..], &needle.bytes, paid, true))
        } else {
            (offset, find(&all[..paid], &needle.bytes, 0, false))
        };
        let read = match found {
            None => all.len(),
            Some(at) if backward => paid - at,
            Some(at) => at + needle.bytes.len(),
        };
        fuel.charge((read / SEARCHED) as u64)?;
        Ok(found.map(|at| self.units_before(from + at)))
    }

    /// Returns one string per code point, retaining unmatched surrogates.
    pub fn characters(&self, fuel: &mut Fuel) -> Result<Vec<Self>, Fault> {
        self.charge(fuel)?;
        Ok(self
            .points()
            .map(|(point, bytes)| Self {
                bytes: bytes.to_vec(),
                units: 1 + usize::from(point > 0xffff),
                before: None,
            })
            .collect())
    }

    /// Joins two strings, pairing surrogates that meet at the boundary.
    pub fn concat(&self, suffix: &Self, fuel: &mut Fuel) -> Result<Self, Fault> {
        Self::join(&[self, suffix], fuel)
    }

    /// Joins strings in order, pairing surrogates that meet at a boundary. A
    /// result that is too long for a value is refused before anything is copied.
    pub fn join(parts: &[&Self], fuel: &mut Fuel) -> Result<Self, Fault> {
        // A sum in `usize` could wrap in the browser.
        let sum =
            |size: fn(&Self) -> usize| -> u64 { parts.iter().map(|part| size(part) as u64).sum() };
        let len = sum(|part| part.bytes.len());
        fuel.charge(1 + len / COPIED as u64)?;
        if sum(|part| part.units) > MAX_STRING_UNITS as u64 {
            return Err(Fault::Range);
        }
        let mut bytes = Vec::with_capacity(len as usize);
        for part in parts {
            let mut rest = part.bytes.as_slice();
            if let (
                [.., 0xed, high_middle @ 0xa0..=0xaf, high_end],
                [0xed, low_middle @ 0xb0..=0xbf, low_end, tail @ ..],
            ) = (bytes.as_slice(), rest)
            {
                let half =
                    |middle: &u8, end: &u8| (u32::from(middle & 0x0f) << 6) | u32::from(end & 0x3f);
                let point =
                    0x1_0000 + (half(high_middle, high_end) << 10) + half(low_middle, low_end);
                rest = tail;
                bytes.truncate(bytes.len() - 3);
                let point = char::from_u32(point).expect("a pair of surrogates");
                bytes.extend_from_slice(point.encode_utf8(&mut [0; 4]).as_bytes());
            }
            bytes.extend_from_slice(rest);
        }
        Ok(Self::new(bytes))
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
        if self.is_ascii() {
            Ok(Self::new(self.bytes.repeat(count)))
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
        let width = if self.is_ascii() && filler.is_none_or(Self::is_ascii) {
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
        let width = if self.is_ascii() && replacement.is_ascii() {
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
        if self.is_ascii() {
            return Ok(Self::new(if upper {
                self.bytes.to_ascii_uppercase()
            } else {
                self.bytes.to_ascii_lowercase()
            }));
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
        Ok(Self::new(bytes))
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
        Ok(Self::new(self.bytes[from..to].to_vec()))
    }

    /// Charges for an operation that reads the whole text.
    pub fn charge(&self, fuel: &mut Fuel) -> Result<(), Fault> {
        fuel.charge((self.bytes.len() as u64).max(1))
    }

    /// Charges for finding one position. In a text that is not ASCII this
    /// reads up to one block.
    fn charge_position(&self, fuel: &mut Fuel) -> Result<(), Fault> {
        fuel.charge(if self.is_ascii() { 1 } else { WIDE_POSITION })
    }

    /// Finds the code point that a position is in. Returns the byte offset of
    /// the code point and the code units before it.
    fn boundary(&self, position: usize) -> (usize, usize) {
        if position >= self.units {
            return (self.bytes.len(), self.units);
        }
        if self.is_ascii() {
            return (position, position);
        }
        let before = self.before.as_deref().unwrap_or_default();
        let block = before.partition_point(|&units| units as usize <= position);
        let mut offset = block * BLOCK;
        let mut units = block.checked_sub(1).map_or(0, |at| before[at] as usize);
        // The block before counts a code point that reaches into this one.
        while self.bytes[offset] & 0xc0 == 0x80 {
            offset += 1;
        }
        loop {
            let (len, count) = match self.bytes[offset] {
                0x00..=0x7f => (1, 1),
                0x80..=0xdf => (2, 1),
                0xe0..=0xef => (3, 1),
                0xf0..=0xff => (4, 2),
            };
            if units + count > position {
                return (offset, units);
            }
            offset += len;
            units += count;
        }
    }

    /// Counts the code units before a byte offset.
    fn units_before(&self, offset: usize) -> usize {
        if self.is_ascii() {
            return offset;
        }
        let block = offset / BLOCK;
        let before = self.before.as_deref().unwrap_or_default();
        block.checked_sub(1).map_or(0, |at| before[at] as usize)
            + code_units(&self.bytes[block * BLOCK..offset])
    }

    /// Returns the code point at a position, and whether the position is that
    /// of its second code unit.
    fn point_at(&self, position: usize) -> Option<(u32, bool)> {
        let (offset, units) = self.boundary(position);
        let (point, _) = points(&self.bytes[offset..]).next()?;
        Some((point, units < position))
    }

    fn unit_at(&self, position: usize) -> Option<u16> {
        self.point_at(position)
            .map(|(point, second)| unit_of(point, second))
    }

    /// Copies the code units between two positions.
    fn part(&self, from: usize, to: usize, fuel: &mut Fuel) -> Result<Self, Fault> {
        self.charge_position(fuel)?;
        if from == to {
            return Ok(Self::from(""));
        }
        let (mut left, start) = self.boundary(from);
        let (right, end) = self.boundary(to);
        fuel.charge(((right - left) / COPIED) as u64)?;
        let mut bytes = Vec::with_capacity(right - left + 3);
        // A position inside a pair leaves half of the pair.
        if start < from {
            bytes.extend(self.unit_at(from).into_iter().flat_map(surrogate));
            left += 4;
        }
        bytes.extend_from_slice(&self.bytes[left..right]);
        if end < to {
            bytes.extend(self.unit_at(to - 1).into_iter().flat_map(surrogate));
        }
        Ok(Self::new(bytes))
    }

    fn points(&self) -> impl Iterator<Item = (u32, &[u8])> {
        points(&self.bytes)
    }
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

/// Finds the first match at or after a position, or the last match at or
/// before it, and reads no further than that match.
fn find<T: Copy + Eq>(haystack: &[T], needle: &[T], start: usize, backward: bool) -> Option<usize> {
    if needle.is_empty() {
        return Some(start);
    }
    if !backward {
        return search(haystack[start..].iter(), needle).map(|at| start + at);
    }
    let end = start.saturating_add(needle.len()).min(haystack.len());
    let reversed: Vec<T> = needle.iter().rev().copied().collect();
    search(haystack[..end].iter().rev(), &reversed).map(|at| end - at - needle.len())
}

fn search<'a, T: Eq + 'a>(haystack: impl Iterator<Item = &'a T>, needle: &[T]) -> Option<usize> {
    // A prefix table keeps a failed comparison from rescanning matched input.
    let prefix = match_prefix(needle);
    let mut matched = 0;
    for (offset, unit) in haystack.enumerate() {
        matched = extend_match(needle, &prefix, matched, unit);
        if matched == needle.len() {
            return Some(offset + 1 - needle.len());
        }
    }
    None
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
    let value = integer(value);
    let value = if value < 0.0 {
        length as f64 + value
    } else {
        value
    };
    (value as usize).min(length)
}

fn clamped(value: f64, length: usize) -> usize {
    (integer(value) as usize).min(length)
}

fn integer(value: f64) -> f64 {
    if value.is_nan() { 0.0 } else { value.trunc() }
}

/// Reports whether a code point belongs to ECMAScript white space or line terminators.
pub fn is_whitespace(point: u32) -> bool {
    matches!(point, 0x0009..=0x000d | 0x0020 | 0x00a0 | 0x1680 | 0x2000..=0x200a
        | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}
