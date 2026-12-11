//! Dense array operations whose arguments need no callback.

use crate::{Fault, Fuel, numeric, text::Text, value::ScalarValue};

use super::{
    Data, Error, MAX_DEPTH, MAX_VALUE_BYTES, Result, UNDEFINED, VALUE_HEADER, array_with_part,
    boolean, bytes_add, elements, number, record, scalar_equal, text,
};

pub(super) fn run(op: &str, arguments: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let mut arguments = arguments.into_iter();
    let Some(Data::Array(mut values)) = arguments.next() else {
        return Err(Error::InvalidOperands);
    };
    let rest = arguments.as_slice();
    let length = values.len();
    Ok(match (op, rest) {
        ("literal" | "values" | "spread", []) => Data::Array(values),
        ("length", []) => Data::number(length as f64),
        ("keys", []) => {
            fuel.charge(length as u64 * VALUE_HEADER as u64)?;
            Data::Array(
                (0..length)
                    .map(|index| Data::number(index as f64))
                    .collect(),
            )
        }
        ("entries", []) => {
            let weight = values.iter().try_fold(VALUE_HEADER, |bytes, value| {
                bytes_add(bytes, value.weight()?)
            })?;
            let expansion = length * 2 * VALUE_HEADER;
            bytes_add(weight, expansion)?;
            fuel.charge(expansion as u64)?;
            Data::Array(
                values
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| Data::Array(vec![Data::number(index as f64), item]))
                    .collect(),
            )
        }
        ("destructure", []) => {
            let mut items = values.into_iter();
            let head = items.next().unwrap_or(UNDEFINED);
            record([("head", head), ("tail", Data::Array(items.collect()))])
        }
        ("index" | "at", [index]) => {
            let index = number(index)?;
            if op == "index" && (!index.is_finite() || index.fract() != 0.0 || index < 0.0) {
                UNDEFINED
            } else {
                index_in(index, length)
                    .and_then(|index| values.get(index).cloned())
                    .unwrap_or(UNDEFINED)
            }
        }
        ("includes" | "indexOf" | "lastIndexOf", [needle]) => {
            if matches!(needle, Data::Array(_) | Data::Record(_)) {
                return Err(Error::InvalidOperands);
            }
            let mut found = None;
            let needle_bytes = needle.weight()?;
            for item in 0..length {
                let index = if op == "lastIndexOf" {
                    length - 1 - item
                } else {
                    item
                };
                let value = &values[index];
                fuel.charge((value.weight()? + needle_bytes) as u64)?;
                if scalar_equal(value, needle, op == "includes") {
                    found = Some(index);
                    break;
                }
            }
            if op == "includes" {
                boolean(found.is_some())
            } else {
                Data::number(found.map_or(-1.0, |index| index as f64))
            }
        }
        ("sortText", []) => {
            let bytes = values
                .iter()
                .try_fold(0, |bytes, value| bytes_add(bytes, text(value)?.len() * 3))?;
            // Charge key construction and a bounded comparison budget before sorting.
            fuel.charge(bytes as u64 * 16 + length as u64 * 256)?;
            let mut keys = values
                .into_iter()
                .map(|item| Ok((Text::from_utf16(text(&item)?), item)))
                .collect::<Result<Vec<_>>>()?;
            keys.sort_by(|(a, _), (b, _)| a.index_key().cmp(b.index_key()));
            Data::Array(keys.into_iter().map(|(_, value)| value).collect())
        }
        ("reverse" | "toReversed", []) => {
            values.reverse();
            Data::Array(values)
        }
        ("pop" | "shift", []) => {
            let result = if op == "pop" || values.is_empty() {
                values.pop().unwrap_or(UNDEFINED)
            } else {
                values.remove(0)
            };
            array_with_part(values, result, "array")
        }
        ("slice", [start, end]) => {
            let start = bound(number(start)?, length);
            let end = bound(number(end)?, length).max(start);
            Data::Array(values.drain(start..end).collect())
        }
        ("splice" | "toSpliced", [start, count, ..]) => {
            let start = bound(number(start)?, length);
            let count = (number(count)?.trunc().max(0.0) as usize).min(length - start);
            let inserted = arguments.skip(2);
            elements(length - count + inserted.len())?;
            let removed: Vec<_> = values.splice(start..start + count, inserted).collect();
            if op == "splice" {
                array_with_part(values, Data::Array(removed), "array")
            } else {
                Data::Array(values)
            }
        }
        ("with", [index, _]) => {
            let idx = index_in(number(index)?, length).ok_or(Fault::Range)?;
            values[idx] = arguments.nth(1).unwrap();
            Data::Array(values)
        }
        ("concat", _) => {
            for item in arguments {
                match item {
                    Data::Array(items) => {
                        elements(values.len() + items.len())?;
                        values.extend(items);
                    }
                    item => {
                        elements(values.len() + 1)?;
                        values.push(item);
                    }
                }
            }
            Data::Array(values)
        }
        ("push" | "unshift", _) => {
            elements(length + arguments.len())?;
            if op == "push" {
                values.extend(arguments);
            } else {
                values.splice(0..0, arguments);
            }
            let result = Data::number(values.len() as f64);
            array_with_part(values, result, "array")
        }
        ("fill", [item, limits @ ..]) if limits.len() <= 2 => {
            let start = limits
                .first()
                .map_or(Ok(0), |v| number(v).map(|n| bound(n, length)))?;
            let end = limits
                .get(1)
                .map_or(Ok(length), |v| number(v).map(|n| bound(n, length)))?
                .max(start);
            let clones = item
                .weight()?
                .checked_mul(end - start)
                .filter(|bytes| *bytes <= MAX_VALUE_BYTES)
                .ok_or(Fault::Range)?;
            let retained = values[..start]
                .iter()
                .chain(&values[end..])
                .try_fold(VALUE_HEADER, |bytes, value| {
                    bytes_add(bytes, value.weight()?)
                })?;
            bytes_add(retained, clones)?;
            fuel.charge(clones as u64)?;
            values[start..end].fill(item.clone());
            Data::Array(values)
        }
        ("flat", [depth]) => {
            let depth = number(depth)?.trunc().max(0.0) as usize;
            if depth > MAX_DEPTH {
                return Err(Fault::Range.into());
            }
            let mut output = Vec::new();
            flatten(values, depth, &mut output)?;
            Data::Array(output)
        }
        ("join", [separator]) => {
            Data::Scalar(ScalarValue::String(join(values, text(separator)?, fuel)?))
        }
        (
            "literal" | "values" | "spread" | "length" | "keys" | "entries" | "destructure"
            | "index" | "at" | "includes" | "indexOf" | "lastIndexOf" | "reverse" | "toReversed"
            | "pop" | "shift" | "slice" | "splice" | "toSpliced" | "with" | "fill" | "flat"
            | "join",
            _,
        ) => return Err(Error::InvalidOperands),
        _ => return Err(Error::UnknownOperation),
    })
}

fn index_in(index: f64, length: usize) -> Option<usize> {
    let index = index.trunc();
    let adjusted = if index < 0.0 {
        length as f64 + index
    } else {
        index
    };
    if adjusted.is_infinite() || adjusted < 0.0 || adjusted >= length as f64 {
        None
    } else {
        Some(adjusted as usize)
    }
}

fn bound(index: f64, length: usize) -> usize {
    let index = index.trunc();
    let adjusted = if index < 0.0 {
        length as f64 + index
    } else {
        index
    };
    adjusted.max(0.0).min(length as f64) as usize
}

fn flatten(input: Vec<Data>, depth: usize, output: &mut Vec<Data>) -> Result<()> {
    for item in input {
        match item {
            Data::Array(values) if depth > 0 => flatten(values, depth - 1, output)?,
            item => {
                elements(output.len() + 1)?;
                output.push(item);
            }
        }
    }
    Ok(())
}

fn join(values: Vec<Data>, separator: &[u16], fuel: &mut Fuel) -> Result<Vec<u16>> {
    fn append(to: &mut Vec<u16>, part: &[u16], fuel: &mut Fuel) -> Result<()> {
        bytes_add(to.len() * 2, part.len() * 2)?;
        fuel.charge((part.len() * 2).max(1) as u64)?;
        to.extend_from_slice(part);
        Ok(())
    }
    let mut out = Vec::new();
    for (index, item) in values.into_iter().enumerate() {
        if index > 0 {
            append(&mut out, separator, fuel)?;
        }
        let units = match item {
            Data::Scalar(ScalarValue::String(units)) => units,
            Data::Scalar(ScalarValue::Number(bits)) => {
                numeric::to_decimal(f64::from_bits(bits), fuel)?.to_utf16()
            }
            Data::Scalar(ScalarValue::Int(value)) => numeric::format_integer(value, fuel)?
                .encode_utf16()
                .collect(),
            Data::Scalar(ScalarValue::Bool(value)) => (if value { "true" } else { "false" })
                .encode_utf16()
                .collect(),
            Data::Null | UNDEFINED => continue,
            Data::Array(items) => join(items, &[u16::from(b',')], fuel)?,
            Data::Record(_) => return Err(Error::InvalidOperands),
        };
        append(&mut out, &units, fuel)?;
    }
    Ok(out)
}
