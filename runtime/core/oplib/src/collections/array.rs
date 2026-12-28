//! Dense array operations whose arguments need no callback.

use crate::{Fault, Fuel, numeric, text::Text, value::ScalarValue};

use super::{
    Data, Error, MAX_DEPTH, MAX_VALUE_BYTES, Result, UNDEFINED, VALUE_HEADER, array_with_part,
    boolean, bytes_add, elements, number, record, scalar_equal, text,
};

/// The execution profile selects the operation directly. Only the named
/// collection API needs to decode a string.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArrayOp {
    FromIterable,
    Identity,
    Length,
    Keys,
    Entries,
    Destructure,
    Index,
    At,
    Includes,
    IndexOf,
    LastIndexOf,
    SortText,
    Sort,
    Reverse,
    Pop,
    Shift,
    Slice,
    Splice,
    ToSpliced,
    With,
    Concat,
    Push,
    Unshift,
    Fill,
    Flat,
    Join,
    Unknown,
}

impl ArrayOp {
    pub(super) fn named(name: &str) -> Self {
        match name {
            "Array.from" => Self::FromIterable,
            "literal" | "values" | "spread" => Self::Identity,
            "length" => Self::Length,
            "keys" => Self::Keys,
            "entries" => Self::Entries,
            "destructure" => Self::Destructure,
            "index" => Self::Index,
            "at" => Self::At,
            "includes" => Self::Includes,
            "indexOf" => Self::IndexOf,
            "lastIndexOf" => Self::LastIndexOf,
            "sortText" => Self::SortText,
            "sort" | "toSorted" => Self::Sort,
            "reverse" | "toReversed" => Self::Reverse,
            "pop" => Self::Pop,
            "shift" => Self::Shift,
            "slice" => Self::Slice,
            "splice" => Self::Splice,
            "toSpliced" => Self::ToSpliced,
            "with" => Self::With,
            "concat" => Self::Concat,
            "push" => Self::Push,
            "unshift" => Self::Unshift,
            "fill" => Self::Fill,
            "flat" => Self::Flat,
            "join" => Self::Join,
            _ => Self::Unknown,
        }
    }
}

pub(super) fn run(op: ArrayOp, arguments: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    use ArrayOp::*;
    let mut arguments = arguments.into_iter();
    let source = arguments.next().ok_or(Error::InvalidOperands)?;
    if op == FromIterable && arguments.len() == 0 {
        return iterable(source, fuel).map(Data::Array);
    }
    let Data::Array(mut values) = source else {
        return Err(Error::InvalidOperands);
    };
    let rest = arguments.as_slice();
    let length = values.len();
    Ok(match (op, rest) {
        (Identity, []) => Data::Array(values),
        (Length, []) => Data::number(length as f64),
        (Keys, []) => {
            fuel.charge(length as u64 * VALUE_HEADER as u64)?;
            let mut keys = Vec::with_capacity(length);
            for index in 0..length {
                keys.push(Data::number(index as f64));
            }
            Data::Array(keys)
        }
        (Entries, []) => {
            let weight = array_weight(&values, &[])?;
            let expansion = length * 2 * VALUE_HEADER;
            bytes_add(weight, expansion)?;
            fuel.charge(expansion as u64)?;
            for (index, item) in values.iter_mut().enumerate() {
                let value = std::mem::replace(item, UNDEFINED);
                *item = Data::Array(vec![Data::number(index as f64), value]);
            }
            Data::Array(values)
        }
        (Destructure, []) => {
            let mut items = values.into_iter();
            let head = items.next().unwrap_or(UNDEFINED);
            record([("head", head), ("tail", Data::Array(items.collect()))])
        }
        (Index | At, [index]) => {
            let index = number(index)?;
            if op == Index && (!index.is_finite() || index.fract() != 0.0 || index < 0.0) {
                UNDEFINED
            } else {
                index_in(index, length)
                    .and_then(|index| values.get(index).cloned())
                    .unwrap_or(UNDEFINED)
            }
        }
        (Includes | IndexOf | LastIndexOf, [needle, position @ ..]) if position.len() <= 1 => {
            if matches!(needle, Data::Array(_) | Data::Record(_) | Data::Bytes(_)) {
                return Err(Error::InvalidOperands);
            }
            let mut found = None;
            let needle_bytes = needle.weight()?;
            let position = position.first();
            let backward = op == LastIndexOf;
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
                if scalar_equal(value, needle, op == Includes) {
                    found = Some(index);
                    break;
                }
            }
            if op == Includes {
                boolean(found.is_some())
            } else {
                Data::number(found.map_or(-1.0, |index| index as f64))
            }
        }
        (SortText | Sort, []) => Data::Array(default_sort(values, op == SortText, fuel)?),
        (Reverse, []) => {
            values.reverse();
            Data::Array(values)
        }
        (Pop | Shift, []) => {
            let result = if op == Pop || values.is_empty() {
                values.pop().unwrap_or(UNDEFINED)
            } else {
                values.remove(0)
            };
            array_with_part(values, result, "array")
        }
        (Slice, limits) if limits.len() <= 2 => {
            let (start, end) = bounds(limits, length, true)?;
            Data::Array(values.drain(start..end).collect())
        }
        (Splice | ToSpliced, []) => {
            if op == Splice {
                array_with_part(values, Data::Array(Vec::new()), "array")
            } else {
                Data::Array(values)
            }
        }
        (Splice | ToSpliced, [start, limits @ ..]) => {
            let start = bound(optional_number(Some(start), 0.0)?, length);
            let count = match limits.first() {
                Some(count) => optional_number(Some(count), 0.0)?.trunc().max(0.0) as usize,
                None => length - start,
            }
            .min(length - start);
            arguments.next();
            arguments.next();
            let inserted = arguments;
            elements(length - count + inserted.len())?;
            let removed: Vec<_> = values.splice(start..start + count, inserted).collect();
            if op == Splice {
                array_with_part(values, Data::Array(removed), "array")
            } else {
                Data::Array(values)
            }
        }
        (With, [index, _]) => {
            let idx = index_in(number(index)?, length).ok_or(Fault::Range)?;
            values[idx] = arguments.nth(1).unwrap();
            Data::Array(values)
        }
        (Concat, _) => {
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
        (Push | Unshift, _) => {
            elements(length + arguments.len())?;
            let added = arguments.len();
            values.extend(arguments);
            if op == Unshift {
                values.rotate_right(added);
            }
            let result = Data::number(values.len() as f64);
            array_with_part(values, result, "array")
        }
        (Fill, [item, limits @ ..]) if limits.len() <= 2 => {
            let (start, end) = bounds(limits, length, false)?;
            let clones = item
                .weight()?
                .checked_mul(end - start)
                .filter(|bytes| *bytes <= MAX_VALUE_BYTES)
                .ok_or(Fault::Range)?;
            let retained = array_weight(&values[..start], &values[end..])?;
            bytes_add(retained, clones)?;
            fuel.charge(clones as u64)?;
            values[start..end].fill(item.clone());
            Data::Array(values)
        }
        (Flat, depth) if depth.len() <= 1 => {
            let depth = optional_number(depth.first(), 1.0)?.trunc().max(0.0) as usize;
            if depth > MAX_DEPTH {
                return Err(Fault::Range.into());
            }
            let mut output = Vec::new();
            flatten(values, depth, &mut output)?;
            Data::Array(output)
        }
        (Join, separator) if separator.len() <= 1 => {
            let separator = match separator.first() {
                None | Some(&UNDEFINED) => &[u16::from(b',')],
                Some(value) => text(value)?,
            };
            Data::Scalar(ScalarValue::String(join(values, separator, fuel)?))
        }
        (Sort | SortText | FromIterable | Unknown, _) => return Err(Error::UnknownOperation),
        _ => return Err(Error::InvalidOperands),
    })
}

fn array_weight(prefix: &[Data], suffix: &[Data]) -> Result<usize> {
    prefix
        .iter()
        .chain(suffix)
        .try_fold(VALUE_HEADER, |bytes, value| {
            bytes_add(bytes, value.weight()?)
        })
}

// Slice accepts an explicit undefined bound. Fill requires numbers for
// both bounds when supplied.
fn bounds(limits: &[Data], length: usize, optional: bool) -> Result<(usize, usize)> {
    let at = |index, default| -> Result<usize> {
        match limits.get(index) {
            None => Ok(default),
            Some(&UNDEFINED) if optional => Ok(default),
            Some(value) => Ok(bound(number(value)?, length)),
        }
    };
    let start = at(0, 0)?;
    Ok((start, at(1, length)?.max(start)))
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
    let index = if index.is_nan() { 0.0 } else { index.trunc() };
    let adjusted = if index < 0.0 {
        length as f64 + index
    } else {
        index
    };
    if !(0.0..length as f64).contains(&adjusted) {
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
    let order = sort_order(&values, only_text, fuel)?;
    let mut values: Vec<_> = values.into_iter().map(Some).collect();
    Ok(order
        .into_iter()
        .map(|index| values[index].take().expect("each index occurs once"))
        .collect())
}

/// The positions of the values in the order of their texts.
pub(super) fn sort_order(values: &[Data], only_text: bool, fuel: &mut Fuel) -> Result<Vec<usize>> {
    let mut keys = Vec::with_capacity(values.len());
    let mut key_bytes = 0;
    for item in values {
        let key = match item {
            &UNDEFINED if !only_text => None,
            item => {
                let rendered;
                let units = match item {
                    Data::Scalar(ScalarValue::String(units)) => units,
                    _ if only_text => return Err(Error::InvalidOperands),
                    _ => {
                        rendered = if matches!(item, Data::Null) {
                            "null".encode_utf16().collect()
                        } else {
                            join(vec![item.clone()], &[u16::from(b',')], fuel)?
                        };
                        &rendered
                    }
                };
                key_bytes = bytes_add(key_bytes, units.len() * 3)?;
                fuel.charge((units.len() as u64 * 3).max(1))?;
                Some(Text::from_utf16(units))
            }
        };
        keys.push(key);
    }
    let mut indices: Vec<_> = (0..keys.len()).collect();
    let mut scratch = indices.clone();
    super::callback::sort_indices(&mut indices, &mut scratch, &mut |left, right| {
        fuel.charge(1)?;
        match (&keys[left], &keys[right]) {
            (None, Some(_)) => Ok(true),
            (Some(left), Some(right)) => Ok(left.compare(right, fuel)?.is_gt()),
            _ => Ok(false),
        }
    })?;
    Ok(indices)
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
            Data::Bytes(_) => return Err(Error::InvalidOperands),
        };
        append(&mut out, &units, fuel)?;
    }
    Ok(out)
}

#[test]
fn with_nan_checks_zero_against_the_array_length() {
    let replace = |items| {
        run(
            ArrayOp::With,
            vec![Data::Array(items), Data::number(f64::NAN), Data::number(2.)],
            &mut Fuel::new(1000),
        )
    };
    assert!(matches!(replace(vec![]), Err(Error::Fault(Fault::Range))));
    assert_eq!(
        replace(vec![Data::number(1.)]).unwrap(),
        Data::Array(vec![Data::number(2.)])
    );
}
