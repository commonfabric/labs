//! Dense array operations whose arguments need no callback.

use crate::{Fault, Fuel, numeric, text::Text, value::ScalarValue};

use super::{
    Data, Error, MAX_DEPTH, MAX_VALUE_BYTES, Result, UNDEFINED, VALUE_HEADER, array_with_part,
    boolean, bytes_add, elements, number, record, scalar_equal, text,
};

pub(super) fn run(op: &str, arguments: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let mut arguments = arguments.into_iter();
    let source = arguments.next().ok_or(Error::InvalidOperands)?;
    if op == "Array.from" && arguments.len() == 0 {
        return iterable(source, fuel).map(Data::Array);
    }
    let Data::Array(mut values) = source else {
        return Err(Error::InvalidOperands);
    };
    let rest = arguments.as_slice();
    let length = values.len();
    Ok(match (op, rest) {
        ("literal" | "values" | "spread", []) => Data::Array(values),
        ("length", []) => Data::number(length as f64),
        ("keys", []) => {
            fuel.charge(length as u64 * VALUE_HEADER as u64)?;
            let mut keys = Vec::with_capacity(length);
            for index in 0..length {
                keys.push(Data::number(index as f64));
            }
            Data::Array(keys)
        }
        ("entries", []) => {
            let weight = values.iter().try_fold(VALUE_HEADER, |bytes, value| {
                bytes_add(bytes, value.weight()?)
            })?;
            let expansion = length * 2 * VALUE_HEADER;
            bytes_add(weight, expansion)?;
            fuel.charge(expansion as u64)?;
            for (index, item) in values.iter_mut().enumerate() {
                let value = std::mem::replace(item, UNDEFINED);
                *item = Data::Array(vec![Data::number(index as f64), value]);
            }
            Data::Array(values)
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
        ("includes" | "indexOf" | "lastIndexOf", [needle, position @ ..])
            if position.len() <= 1 =>
        {
            if matches!(needle, Data::Array(_) | Data::Record(_)) {
                return Err(Error::InvalidOperands);
            }
            let mut found = None;
            let needle_bytes = needle.weight()?;
            let position = position.first();
            let backward = op == "lastIndexOf";
            let start = if backward {
                let index = position
                    .map_or(Ok(length as f64), |value| optional_number(Some(value), 0.0))?;
                let index = index.trunc();
                if index < -(length as f64) || length == 0 {
                    0
                } else if index < 0.0 {
                    (length as f64 + index) as usize + 1
                } else {
                    (index as usize).min(length - 1) + 1
                }
            } else {
                bound(optional_number(position, 0.0)?, length)
            };
            let count = if backward { start } else { length - start };
            for item in 0..count {
                let index = if backward {
                    start - 1 - item
                } else {
                    start + item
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
        ("sortText" | "sort" | "toSorted", []) => {
            Data::Array(default_sort(values, op == "sortText", fuel)?)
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
        ("slice", limits) if limits.len() <= 2 => {
            let start = bound(optional_number(limits.first(), 0.0)?, length);
            let end = bound(optional_number(limits.get(1), length as f64)?, length).max(start);
            Data::Array(values.drain(start..end).collect())
        }
        ("splice" | "toSpliced", []) => {
            if op == "splice" {
                array_with_part(values, Data::Array(Vec::new()), "array")
            } else {
                Data::Array(values)
            }
        }
        ("splice" | "toSpliced", [start, limits @ ..]) => {
            let start = bound(optional_number(Some(start), 0.0)?, length);
            let count = match limits.first() {
                Some(count) => optional_number(Some(count), 0.0)?.trunc().max(0.0) as usize,
                None => length - start,
            }
            .min(length - start);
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
        ("flat", depth) if depth.len() <= 1 => {
            let depth = optional_number(depth.first(), 1.0)?.trunc().max(0.0) as usize;
            if depth > MAX_DEPTH {
                return Err(Fault::Range.into());
            }
            let mut output = Vec::new();
            flatten(values, depth, &mut output)?;
            Data::Array(output)
        }
        ("join", separator) if separator.len() <= 1 => {
            let separator = match separator.first() {
                None | Some(&UNDEFINED) => &[u16::from(b',')],
                Some(value) => text(value)?,
            };
            Data::Scalar(ScalarValue::String(join(values, separator, fuel)?))
        }
        (
            "literal" | "values" | "spread" | "length" | "keys" | "entries" | "destructure"
            | "index" | "at" | "includes" | "indexOf" | "lastIndexOf" | "reverse" | "toReversed"
            | "pop" | "shift" | "slice" | "with" | "fill" | "flat" | "join",
            _,
        ) => return Err(Error::InvalidOperands),
        _ => return Err(Error::UnknownOperation),
    })
}

pub(super) fn iterable(source: Data, fuel: &mut Fuel) -> Result<Vec<Data>> {
    match source {
        Data::Array(items) => Ok(items),
        Data::Scalar(ScalarValue::String(units)) => {
            fuel.charge((units.len() as u64).max(1))?;
            elements(char::decode_utf16(units.iter().copied()).count())?;
            Ok(Text::from_utf16(&units)
                .characters(fuel)?
                .into_iter()
                .map(|point| Data::Scalar(ScalarValue::String(point.to_utf16())))
                .collect())
        }
        _ => Err(Error::InvalidOperands),
    }
}

fn optional_number(value: Option<&Data>, default: f64) -> Result<f64> {
    match value {
        None | Some(&UNDEFINED) => Ok(default),
        Some(value) => number(value),
    }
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

fn default_sort(values: Vec<Data>, only_text: bool, fuel: &mut Fuel) -> Result<Vec<Data>> {
    let mut keyed = Vec::with_capacity(values.len());
    let mut key_bytes = 0;
    for item in values {
        let key = match item {
            UNDEFINED if !only_text => None,
            Data::Scalar(ScalarValue::String(ref units)) => {
                key_bytes = bytes_add(key_bytes, units.len() * 3)?;
                fuel.charge((units.len() as u64 * 3).max(1))?;
                Some(Text::from_utf16(units))
            }
            _ if only_text => return Err(Error::InvalidOperands),
            ref item => {
                let units = if matches!(item, Data::Null) {
                    "null".encode_utf16().collect()
                } else {
                    join(vec![item.clone()], &[u16::from(b',')], fuel)?
                };
                key_bytes = bytes_add(key_bytes, units.len() * 3)?;
                fuel.charge((units.len() as u64 * 3).max(1))?;
                Some(Text::from_utf16(&units))
            }
        };
        keyed.push((key, Some(item)));
    }
    let mut indices: Vec<_> = (0..keyed.len()).collect();
    let mut scratch = indices.clone();
    super::callback::sort_indices(&mut indices, &mut scratch, &mut |left, right| {
        fuel.charge(1)?;
        match (&keyed[left].0, &keyed[right].0) {
            (None, Some(_)) => Ok(true),
            (Some(left), Some(right)) => Ok(left.compare(right, fuel)?.is_gt()),
            _ => Ok(false),
        }
    })?;
    Ok(indices
        .into_iter()
        .map(|index| keyed[index].1.take().expect("each index occurs once"))
        .collect())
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
            Data::Record(_) => "[object Object]".encode_utf16().collect(),
        };
        append(&mut out, &units, fuel)?;
    }
    Ok(out)
}
