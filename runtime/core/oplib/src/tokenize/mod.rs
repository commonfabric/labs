//! Search normalization from the pinned Unicode tables used by the reference.

use crate::{Fault, Fuel, text::Text};

include!(concat!(env!("OUT_DIR"), "/tokenizer_data.rs"));

/// A normalized term with its original UTF-16 and UTF-8 storage offsets.
pub struct Token {
    pub term: String,
    pub start: usize,
    pub end: usize,
    pub start_byte: usize,
    pub end_byte: usize,
}

fn contains(ranges: &[(u32, u32)], point: u32) -> bool {
    let at = ranges.partition_point(|(_, end)| *end < point);
    ranges.get(at).is_some_and(|(start, _)| *start <= point)
}

fn mapping(table: &'static [(u32, &str)], point: u32) -> Option<&'static str> {
    table
        .binary_search_by_key(&point, |entry| entry.0)
        .ok()
        .map(|index| table[index].1)
}

fn decompose(point: char, emit: &mut impl FnMut(char)) {
    let code = u32::from(point);
    if let Some(syllable) = code.checked_sub(0xac00).filter(|value| *value < 11_172) {
        emit(char::from_u32(0x1100 + syllable / 588).unwrap());
        emit(char::from_u32(0x1161 + syllable % 588 / 28).unwrap());
        let trailing = syllable % 28;
        if trailing != 0 {
            emit(char::from_u32(0x11a7 + trailing).unwrap());
        }
    } else if let Some(decomposition) = mapping(NFD, code) {
        for child in decomposition.chars() {
            decompose(child, emit);
        }
    } else {
        emit(point);
    }
}

fn scan(points: impl Iterator<Item = (Option<char>, usize, usize)>) -> Vec<Token> {
    let mut tokens: Vec<Token> = Vec::new();
    let mut active = false;
    let (mut offset, mut byte) = (0, 0);
    for (point, units, bytes) in points {
        let (start, start_byte) = (offset, byte);
        offset += units;
        byte += bytes;
        let Some(point) = point else {
            active = false;
            continue;
        };
        decompose(point, &mut |normalized| {
            let code = u32::from(normalized);
            if contains(MARKS, code) {
                if let Some(previous) = tokens.last_mut()
                    && previous.end >= start
                {
                    previous.end = offset;
                    previous.end_byte = byte;
                }
                return;
            }
            let mut append = |folded: char| {
                let code = u32::from(folded);
                if !contains(WORDS, code) {
                    active = false;
                } else if contains(SINGLES, code) || !active {
                    tokens.push(Token {
                        term: folded.to_string(),
                        start,
                        end: offset,
                        start_byte,
                        end_byte: byte,
                    });
                    active = !contains(SINGLES, code);
                } else if let Some(token) = tokens.last_mut() {
                    token.term.push(folded);
                    token.end = offset;
                    token.end_byte = byte;
                }
            };
            if let Some(folded) = mapping(CASE_FOLD, code) {
                for point in folded.chars() {
                    append(point);
                }
            } else {
                append(normalized);
            }
        });
    }
    tokens
}

/// Tokenize storage text, including unpaired UTF-16 surrogates as separators.
pub fn tokenize(text: &Text, fuel: &mut Fuel) -> Result<Vec<Token>, Fault> {
    fuel.charge((text.index_key().len() as u64).max(1))?;
    Ok(scan(char::decode_utf16(text.to_utf16()).map(
        |point| match point {
            Ok(point) => (Some(point), point.len_utf16(), point.len_utf8()),
            Err(_) => (None, 1, 3),
        },
    )))
}

/// Tokenize valid UTF-8 text from SQLite and preserve offsets for its tokenizer.
pub fn utf8(text: &str, fuel: &mut Fuel) -> Result<Vec<Token>, Fault> {
    fuel.charge((text.len() as u64).max(1))?;
    Ok(scan(text.chars().map(|point| {
        (Some(point), point.len_utf16(), point.len_utf8())
    })))
}
