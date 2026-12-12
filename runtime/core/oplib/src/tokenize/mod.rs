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

fn decompose(point: char, emit: &mut impl FnMut(char) -> Result<(), Fault>) -> Result<(), Fault> {
    let code = u32::from(point);
    if let Some(syllable) = code.checked_sub(0xac00).filter(|value| *value < 11_172) {
        emit(char::from_u32(0x1100 + syllable / 588).unwrap())?;
        emit(char::from_u32(0x1161 + syllable % 588 / 28).unwrap())?;
        let trailing = syllable % 28;
        if trailing != 0 {
            emit(char::from_u32(0x11a7 + trailing).unwrap())?;
        }
    } else if let Some(decomposition) = mapping(NFD, code) {
        for child in decomposition.chars() {
            decompose(child, emit)?;
        }
    } else {
        emit(point)?;
    }
    Ok(())
}

/// The offsets of a source character shared by all its decomposed parts.
#[derive(Clone, Copy)]
struct SourceSpan {
    start: usize,
    end: usize,
    start_byte: usize,
    end_byte: usize,
}

fn combining_class(point: char) -> u8 {
    let point = u32::from(point);
    let at = COMBINING_CLASSES.partition_point(|(_, end, _)| *end < point);
    COMBINING_CLASSES
        .get(at)
        .filter(|(start, _, _)| *start <= point)
        .map_or(0, |(_, _, class)| *class)
}

/// Emits one combining sequence in canonical order, preserving source order
/// among characters of equal combining class.
fn flush_marks(
    marks: &mut Vec<(u8, char, SourceSpan)>,
    append: &mut impl FnMut(Option<char>, SourceSpan),
    fuel: &mut Fuel,
) -> Result<(), Fault> {
    if !marks.is_sorted_by_key(|(class, _, _)| *class) {
        fuel.charge((marks.len() as u64).saturating_mul(u64::from(marks.len().ilog2() + 1)))?;
        marks.sort_by_key(|(class, _, _)| *class);
    }
    for (_, point, span) in marks.drain(..) {
        append(Some(point), span);
    }
    Ok(())
}

fn scan(
    points: impl Iterator<Item = (Option<char>, usize, usize)>,
    fuel: &mut Fuel,
) -> Result<Vec<Token>, Fault> {
    let mut tokens: Vec<Token> = Vec::new();
    let mut active = false;
    let mut previous_is_single = false;
    let mut strip_marks = false;
    let mut append = |point: Option<char>, span: SourceSpan| {
        let Some(point) = point else {
            active = false;
            return;
        };
        let mut fold = |folded: char| {
            let code = u32::from(folded);
            if contains(MARKS, code) {
                if active {
                    let token = tokens.last_mut().unwrap();
                    if !strip_marks {
                        token.term.push(folded);
                    }
                    token.end = token.end.max(span.end);
                    token.end_byte = token.end_byte.max(span.end_byte);
                }
            } else if contains(WORDS, code) {
                let single = contains(SINGLES, code) && !contains(SINGLE_SCRIPT_NUMBERS, code);
                if single || previous_is_single || !active {
                    tokens.push(Token {
                        term: folded.to_string(),
                        start: span.start,
                        end: span.end,
                        start_byte: span.start_byte,
                        end_byte: span.end_byte,
                    });
                } else {
                    let token = tokens.last_mut().unwrap();
                    token.term.push(folded);
                    token.end = token.end.max(span.end);
                    token.end_byte = token.end_byte.max(span.end_byte);
                }
                active = true;
                previous_is_single = single;
                strip_marks = contains(STRIP_MARKS, code);
            } else {
                active = false;
            }
        };
        if let Some(folded) = mapping(CASE_FOLD, u32::from(point)) {
            folded.chars().for_each(fold);
        } else {
            fold(point);
        }
    };
    let (mut offset, mut byte) = (0, 0);
    let mut marks = Vec::new();
    for (point, units, bytes) in points {
        let span = SourceSpan {
            start: offset,
            end: offset + units,
            start_byte: byte,
            end_byte: byte + bytes,
        };
        (offset, byte) = (span.end, span.end_byte);
        let Some(point) = point else {
            flush_marks(&mut marks, &mut append, fuel)?;
            append(None, span);
            continue;
        };
        decompose(point, &mut |normalized| {
            let class = combining_class(normalized);
            if class == 0 {
                flush_marks(&mut marks, &mut append, fuel)?;
                append(Some(normalized), span);
            } else {
                marks.push((class, normalized, span));
            }
            Ok(())
        })?;
    }
    flush_marks(&mut marks, &mut append, fuel)?;
    Ok(tokens)
}

/// Tokenize storage text, including unpaired UTF-16 surrogates as separators.
pub fn tokenize(text: &Text, fuel: &mut Fuel) -> Result<Vec<Token>, Fault> {
    if let Ok(text) = std::str::from_utf8(text.index_key()) {
        return utf8(text, fuel);
    }
    fuel.charge((text.index_key().len() as u64).max(1))?;
    scan(
        char::decode_utf16(text.to_utf16()).map(|point| match point {
            Ok(point) => (Some(point), point.len_utf16(), point.len_utf8()),
            Err(_) => (None, 1, 3),
        }),
        fuel,
    )
}

/// Tokenize valid UTF-8 text from SQLite and preserve offsets for its tokenizer.
pub fn utf8(text: &str, fuel: &mut Fuel) -> Result<Vec<Token>, Fault> {
    fuel.charge((text.len() as u64).max(1))?;
    if text.is_ascii() {
        let mut offset = 0;
        return Ok(text
            .split(|point: char| !point.is_ascii_alphanumeric())
            .filter_map(|word| {
                let start = offset;
                let end = start + word.len();
                offset = end + 1;
                (start != end).then(|| Token {
                    term: word.to_ascii_lowercase(),
                    start,
                    end,
                    start_byte: start,
                    end_byte: end,
                })
            })
            .collect());
    }
    scan(
        text.chars()
            .map(|point| (Some(point), point.len_utf16(), point.len_utf8())),
        fuel,
    )
}
