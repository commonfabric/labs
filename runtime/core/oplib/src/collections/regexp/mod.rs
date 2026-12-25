//! Bounded ECMAScript regexp subset on UTF-16 strings.

use crate::{
    Fault, Fuel,
    text::{MAX_STRING_UNITS, Text},
    value::ScalarValue,
};

use super::{
    Data, Error, Result, UNDEFINED, VALUE_HEADER, bytes_add, elements, number, record, text,
};

mod machine;
mod parser;

use machine::{Machine, Match};
use parser::{Flags, Node, Parser};

/// Validates a constant ECMAScript regexp and its flags for portable execution.
///
/// Unsupported syntax is a syntax fault. The portable pattern, nesting, and
/// capture limits produce range faults. Source and flags are UTF-16 code units.
pub fn validate_regexp(source: &[u16], flags: &[u16]) -> std::result::Result<(), Fault> {
    parse_literal(source, flags).map(|_| ())
}

/// A group of a regexp that captures text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RegExpGroup {
    pub name: Option<Vec<u16>>,
    /// Whether the group takes part in every match. Another one can be
    /// undefined in a match, as `b` is when `/a(b)?/` matches "a".
    pub certain: bool,
}

/// Lists the capturing groups of a valid literal, in the order of their numbers
/// from 1.
pub fn regexp_groups(
    source: &[u16],
    flags: &[u16],
) -> std::result::Result<Vec<RegExpGroup>, Fault> {
    let (node, _, names) = parse_literal(source, flags)?;
    let mut certain = vec![false; names.len()];
    node.mark_certain(&mut certain);
    Ok(names
        .into_iter()
        .zip(certain)
        .map(|(name, certain)| RegExpGroup { name, certain })
        .collect())
}

type RegExpSearch = dyn Fn(&[u16], &mut Fuel) -> Result<Option<usize>> + Send + Sync;

impl Text {
    /// Compiles a regexp literal into a reusable search over UTF-16 input.
    pub fn compile_regexp(&self, flags: &[u16]) -> std::result::Result<Box<RegExpSearch>, Fault> {
        self.compile_regexp_with_groups(flags)
            .map(|(search, _)| search)
    }

    /// Compiles a literal and reports the count of named capture groups.
    pub fn compile_regexp_with_groups(
        &self,
        flags: &[u16],
    ) -> std::result::Result<(Box<RegExpSearch>, usize), Fault> {
        let source = self.to_utf16();
        let (node, flags, names) = parse_literal(&source, flags)?;
        let groups = names.iter().flatten().count();
        let captures = names.len();
        let cost = (node.instructions() * source.len().max(1)) as u64;
        Ok((
            Box::new(move |input, fuel| {
                fuel.charge(cost)?;
                let machine = Machine::new(node.clone(), &flags, input, captures, fuel)?;
                Ok(machine.find(0, fuel)?.map(|entry| entry.start))
            }),
            groups,
        ))
    }
}

fn parse_literal(
    source: &[u16],
    flags: &[u16],
) -> std::result::Result<(Node, Flags, Captures), Fault> {
    parse(source, flags).map_err(|error| match error {
        Error::Fault(fault) => fault,
        _ => unreachable!("the regexp parser only returns syntax and range faults"),
    })
}

type Captures = Vec<Option<Vec<u16>>>;

const MATCH_RECORD_KEYS: [&str; 4] = ["match", "index", "input", "groups"];

fn parse(source: &[u16], flags: &[u16]) -> Result<(Node, Flags, Captures)> {
    let flags = Flags::parse(flags)?;
    let (node, names) = Parser::parse(source, &flags)?;
    Ok((node, flags, names))
}

pub(super) fn run(operation: &str, args: &[Data], fuel: &mut Fuel) -> Result<Data> {
    let [pattern, flags, input, extra @ ..] = args else {
        return Err(Error::InvalidOperands);
    };
    let (limit, replacement) = match (operation, extra) {
        ("split", [limit]) if *limit != UNDEFINED => {
            let limit = number(limit)?.trunc().rem_euclid(4_294_967_296.0) as u32;
            (limit, None)
        }
        ("split", [UNDEFINED]) | (_, []) => (u32::MAX, None),
        ("replace" | "replaceAll", [replacement]) => (u32::MAX, Some(text(replacement)?)),
        _ => return Err(Error::InvalidOperands),
    };
    let input = text(input)?;
    execute(
        operation,
        text(pattern)?,
        text(flags)?,
        input,
        limit as usize,
        fuel,
        |entry, names, output, fuel| {
            let replacement = replacement.ok_or(Error::InvalidOperands)?;
            substitute(input, entry, names, replacement, output, fuel)
        },
    )
}

/// The arguments available to a pure regexp replacement callback.
/// The match offset and capture bounds are in UTF-16 code units.
pub struct RegExpReplacement<'a> {
    pub input: &'a [u16],
    pub matched: &'a [u16],
    pub index: usize,
    pub captures: &'a [Option<(usize, usize)>],
    pub names: &'a [Option<Vec<u16>>],
}

/// Replaces regexp matches with the results of a pure callback. A global
/// expression replaces every match, and `all` requires a global expression.
pub fn replace_regexp_with(
    source: &[u16],
    flags: &[u16],
    input: &[u16],
    all: bool,
    fuel: &mut Fuel,
    mut replace: impl FnMut(RegExpReplacement<'_>, &mut Fuel) -> Result<Text>,
) -> Result<Text> {
    let units = source
        .len()
        .saturating_add(flags.len())
        .saturating_add(input.len());
    fuel.charge((units as u64).saturating_mul(2).max(1))?;
    let result = execute(
        if all { "replaceAll" } else { "replace" },
        source,
        flags,
        input,
        u32::MAX as usize,
        fuel,
        |entry, names, output, fuel| {
            fuel.charge(1)?;
            let result = replace(
                RegExpReplacement {
                    input,
                    matched: &input[entry.start..entry.end],
                    index: entry.start,
                    captures: &entry.captures,
                    names,
                },
                fuel,
            )?;
            let bytes = result.index_key().len();
            if bytes > MAX_STRING_UNITS * 3 {
                return Err(Fault::Range.into());
            }
            fuel.charge(bytes as u64)?;
            append(output, &result.to_utf16(), fuel)
        },
    )?;
    Ok(Text::from_utf16(text(&result)?))
}

fn execute(
    operation: &str,
    source: &[u16],
    flags: &[u16],
    input: &[u16],
    split_limit: usize,
    fuel: &mut Fuel,
    mut replace: impl FnMut(&Match, &[Option<Vec<u16>>], &mut Vec<u16>, &mut Fuel) -> Result<()>,
) -> Result<Data> {
    let (node, flags, names) = parse(source, flags)?;
    if matches!(operation, "replaceAll" | "matchAll") && !flags.global {
        return Err(Error::InvalidOperands);
    }
    if operation == "split" && split_limit == 0 {
        return Ok(Data::Array(Vec::new()));
    }
    fuel.charge((node.instructions() * source.len().max(1)) as u64)?;
    let machine = Machine::new(node, &flags, input, names.len(), fuel)?;
    let first = machine.find(0, fuel)?;
    if operation == "test" {
        return Ok(Data::Scalar(ScalarValue::Bool(first.is_some())));
    }
    if operation == "search" {
        return Ok(Data::number(first.map_or(-1., |found| found.start as f64)));
    }
    if operation == "exec" || (operation == "match" && !flags.global) {
        return first.as_ref().map_or(Ok(Data::Null), |found| {
            match_record(input, found, &names, fuel)
        });
    }
    let mut cursor = 0;
    let mut found = first;
    let mut values = Vec::new();
    let mut match_all_bytes = VALUE_HEADER;
    let mut output = Vec::new();
    while let Some(entry) = found {
        match operation {
            "match" => push(&mut values, slice(input, entry.start, entry.end, fuel)?)?,
            "matchAll" => {
                elements(values.len() + 1)?;
                match_all_bytes = bytes_add(match_all_bytes, match_record_bytes(&entry, &names))?;
                values.push(match_record(input, &entry, &names, fuel)?);
            }
            "split" => {
                if entry.start == input.len() {
                    if input.is_empty() {
                        return Ok(Data::Array(Vec::new()));
                    }
                    break;
                }
                if entry.end != cursor {
                    push(&mut values, slice(input, cursor, entry.start, fuel)?)?;
                    if values.len() == split_limit {
                        return Ok(Data::Array(values));
                    }
                    for part in &entry.captures {
                        push(&mut values, captured(input, *part, fuel)?)?;
                        if values.len() == split_limit {
                            return Ok(Data::Array(values));
                        }
                    }
                    cursor = entry.end;
                }
            }
            "replace" | "replaceAll" => {
                append(&mut output, &input[cursor..entry.start], fuel)?;
                replace(&entry, &names, &mut output, fuel)?;
                cursor = entry.end;
                if !flags.global {
                    break;
                }
            }
            _ => return Err(Error::UnknownOperation),
        }
        let next = if entry.start == entry.end {
            machine.advance(entry.end)
        } else {
            entry.end
        };
        found = machine.find(next, fuel)?;
    }
    match operation {
        "match" if values.is_empty() => Ok(Data::Null),
        "match" | "matchAll" => Ok(Data::Array(values)),
        "split" => {
            push(&mut values, slice(input, cursor, input.len(), fuel)?)?;
            Ok(Data::Array(values))
        }
        "replace" | "replaceAll" => {
            append(&mut output, &input[cursor..], fuel)?;
            Ok(Data::Scalar(ScalarValue::String(output)))
        }
        _ => Err(Error::UnknownOperation),
    }
}

fn push(values: &mut Vec<Data>, value: Data) -> Result<()> {
    elements(values.len() + 1)?;
    values.push(value);
    Ok(())
}

fn slice(input: &[u16], first: usize, last: usize, fuel: &mut Fuel) -> Result<Data> {
    fuel.charge(((last - first) * 2).max(1) as u64)?;
    Ok(Data::Scalar(ScalarValue::String(
        input[first..last].to_vec(),
    )))
}

fn captured(input: &[u16], bounds: Option<(usize, usize)>, fuel: &mut Fuel) -> Result<Data> {
    bounds.map_or(Ok(UNDEFINED), |(first, last)| {
        slice(input, first, last, fuel)
    })
}

/// Measures a match record from its capture bounds before allocating its values.
fn match_record_bytes(entry: &Match, names: &[Option<Vec<u16>>]) -> usize {
    // Count the record, its four fields, and the full match inside the array.
    let mut bytes = (MATCH_RECORD_KEYS.len() + 2) * VALUE_HEADER
        + MATCH_RECORD_KEYS
            .iter()
            .map(|key| key.len() * 2)
            .sum::<usize>()
        + (entry.end - entry.start) * 2;
    for (part, name) in entry.captures.iter().zip(names) {
        let capture_bytes = VALUE_HEADER + part.map_or(0, |(first, last)| (last - first) * 2);
        bytes += capture_bytes;
        if let Some(name) = name {
            bytes += name.len() * 2 + capture_bytes;
        }
    }
    bytes
}

/// The match as JavaScript gives it, but without its `input`. The caller has the
/// text, and a copy for each match would cost the square of its length.
fn match_record(
    input: &[u16],
    entry: &Match,
    names: &[Option<Vec<u16>>],
    fuel: &mut Fuel,
) -> Result<Data> {
    // A record needs memory also if the match is empty.
    fuel.charge(match_record_bytes(entry, names) as u64 / 8)?;
    let mut captures = vec![slice(input, entry.start, entry.end, fuel)?];
    let mut named = Vec::new();
    for (part, name) in entry.captures.iter().zip(names) {
        let value = captured(input, *part, fuel)?;
        if let Some(name) = name {
            fuel.charge(value.weight()? as u64 + (name.len() * 2) as u64)?;
            named.push((name.clone(), value.clone()));
        }
        captures.push(value);
    }
    let [match_key, index_key, input_key, groups_key] = MATCH_RECORD_KEYS;
    Ok(record([
        (match_key, Data::Array(captures)),
        (index_key, Data::number(entry.start as f64)),
        (input_key, UNDEFINED),
        (
            groups_key,
            if named.is_empty() {
                UNDEFINED
            } else {
                Data::Record(named)
            },
        ),
    ]))
}

fn append(output: &mut Vec<u16>, units: &[u16], fuel: &mut Fuel) -> Result<()> {
    if output.len() + units.len() > MAX_STRING_UNITS {
        return Err(Fault::Range.into());
    }
    fuel.charge((2 * units.len()).max(1) as u64)?;
    output.extend_from_slice(units);
    Ok(())
}

fn substitute(
    input: &[u16],
    entry: &Match,
    names: &[Option<Vec<u16>>],
    mut template: &[u16],
    output: &mut Vec<u16>,
    fuel: &mut Fuel,
) -> Result<()> {
    while let Some((&lead, rest)) = template.split_first() {
        fuel.charge(1)?;
        template = rest;
        if lead != 36 {
            append(output, &[lead], fuel)?;
            continue;
        }
        let Some((&kind, rest)) = template.split_first() else {
            append(output, &[lead], fuel)?;
            break;
        };
        let value = match kind {
            36 => &[36],
            38 => &input[entry.start..entry.end],
            96 => &input[..entry.start],
            39 => &input[entry.end..],
            60 if names.iter().any(Option::is_some) => {
                let mut end = None;
                for (index, unit) in rest.iter().enumerate() {
                    fuel.charge(2)?;
                    if *unit == 62 {
                        end = Some(index);
                        break;
                    }
                }
                if let Some(end) = end {
                    let slot = names
                        .iter()
                        .position(|name| name.as_deref() == Some(&rest[..end]));
                    if let Some((first, last)) = slot.and_then(|slot| entry.captures[slot]) {
                        append(output, &input[first..last], fuel)?;
                    }
                    template = &rest[end + 1..];
                    continue;
                }
                append(output, &[lead], fuel)?;
                continue;
            }
            48..=57 => {
                let first = usize::from(kind - 48);
                let mut slot = first;
                let mut digits = 0;
                if let Some(next @ 48..=57) = rest.first() {
                    let combined = first * 10 + usize::from(next - 48);
                    if (1..=entry.captures.len()).contains(&combined) {
                        slot = combined;
                        digits = 1;
                    }
                }
                if !(1..=entry.captures.len()).contains(&slot) {
                    append(output, &[lead], fuel)?;
                    continue;
                }
                if let Some((first, last)) = entry.captures[slot - 1] {
                    append(output, &input[first..last], fuel)?;
                }
                template = &rest[digits..];
                continue;
            }
            _ => {
                append(output, &[lead], fuel)?;
                continue;
            }
        };
        append(output, value, fuel)?;
        template = rest;
    }
    Ok(())
}
