//! Bounded ECMAScript regexp subset on UTF-16 strings.

use crate::{Fault, Fuel, value::ScalarValue};

use super::{Data, Error, Result, UNDEFINED, elements, text};

mod machine;
mod parser;

use machine::{Machine, Match};
use parser::{Flags, Parser};

pub(super) fn run(operation: &str, args: &[Data], fuel: &mut Fuel) -> Result<Data> {
    let (pattern, flags, input, replacement) = match args {
        [pattern, flags, input] => (pattern, flags, input, None),
        [pattern, flags, input, replacement] => (pattern, flags, input, Some(text(replacement)?)),
        _ => return Err(Error::InvalidOperands),
    };
    let flags = Flags::parse(text(flags)?)?;
    let input = text(input)?;
    let (node, names) = Parser::parse(text(pattern)?, &flags)?;
    let machine = Machine::new(node, &flags, input, names.len(), fuel)?;
    if matches!(operation, "replaceAll" | "matchAll") && !flags.global {
        return Err(Error::InvalidOperands);
    }
    let first = machine.find(0, fuel)?;
    if operation == "test" {
        return Ok(Data::Scalar(ScalarValue::Bool(first.is_some())));
    }
    if operation == "search" {
        return Ok(Data::number(first.map_or(-1., |found| found.start as f64)));
    }
    if operation == "exec" || (operation == "match" && !flags.global) {
        return first
            .as_ref()
            .map_or(Ok(Data::Null), |found| record(input, found, &names, fuel));
    }
    let mut cursor = 0;
    let mut found = first;
    let mut values = Vec::new();
    let mut output = Vec::new();
    while let Some(entry) = found {
        match operation {
            "match" => push(&mut values, slice(input, entry.start, entry.end, fuel)?)?,
            "matchAll" => push(&mut values, record(input, &entry, &names, fuel)?)?,
            "split" => {
                if entry.start == input.len() {
                    if input.is_empty() {
                        return Ok(Data::Array(Vec::new()));
                    }
                    break;
                }
                if entry.end != cursor {
                    push(&mut values, slice(input, cursor, entry.start, fuel)?)?;
                    for part in &entry.captures {
                        push(&mut values, captured(input, *part, fuel)?)?;
                    }
                    cursor = entry.end;
                }
            }
            "replace" | "replaceAll" => {
                let replacement = replacement.ok_or(Error::InvalidOperands)?;
                append(&mut output, &input[cursor..entry.start], fuel)?;
                substitute(input, &entry, &names, replacement, &mut output, fuel)?;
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
            if replacement.is_none() {
                return Err(Error::InvalidOperands);
            }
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

fn record(
    input: &[u16],
    entry: &Match,
    names: &[Option<Vec<u16>>],
    fuel: &mut Fuel,
) -> Result<Data> {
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
    Ok(Data::Record(vec![
        ("match".encode_utf16().collect(), Data::Array(captures)),
        (
            "index".encode_utf16().collect(),
            Data::number(entry.start as f64),
        ),
        (
            "groups".encode_utf16().collect(),
            if named.is_empty() {
                UNDEFINED
            } else {
                Data::Record(named)
            },
        ),
    ]))
}

fn append(output: &mut Vec<u16>, units: &[u16], fuel: &mut Fuel) -> Result<()> {
    if output.len() + units.len() > 32_768 {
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
                let end = rest.iter().position(|unit| *unit == 62);
                fuel.charge(end.map_or(rest.len(), |length| length + 1) as u64)?;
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
