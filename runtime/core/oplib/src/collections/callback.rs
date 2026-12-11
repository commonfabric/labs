//! Dense array traversals with a caller-supplied, fuel-aware evaluator.

use crate::{Fault, Fuel};

use super::{
    Data, Error, Result, UNDEFINED, VALUE_HEADER, boolean, bytes_add, checked, elements, number,
    truth::truthy,
};

/// Runs a dense-array operation and invokes the supplied evaluator with its
/// JavaScript callback arguments. The evaluator uses the same fuel budget.
pub fn run_array_with_callback(
    op: &str,
    args: Vec<Data>,
    fuel: &mut Fuel,
    mut evaluate: impl FnMut(&[&Data], &mut Fuel) -> Result<Data>,
) -> Result<Data> {
    checked(op, args, fuel, |op, mut args, fuel| {
        if args.is_empty() || args.len() > 2 {
            return Err(Error::InvalidOperands);
        }
        let initial = if args.len() == 2 {
            if !matches!(op, "reduce" | "reduceRight") {
                return Err(Error::InvalidOperands);
            }
            args.pop()
        } else {
            None
        };
        let source = args.pop().unwrap();
        let source = if op == "Array.from" {
            Data::Array(super::array::iterable(source, fuel)?)
        } else {
            source
        };
        let Data::Array(items) = &source else {
            return Err(Error::InvalidOperands);
        };
        fuel.charge(items.len() as u64)?;
        if matches!(op, "sort" | "toSorted") {
            return sort(source, fuel, evaluate);
        }
        if !matches!(
            op,
            "find"
                | "findLast"
                | "findIndex"
                | "findLastIndex"
                | "some"
                | "every"
                | "filter"
                | "map"
                | "flatMap"
                | "Array.from"
                | "forEach"
                | "for of"
                | "reduce"
                | "reduceRight"
        ) {
            return Err(Error::UnknownOperation);
        }

        let reverse = matches!(op, "findLast" | "findLastIndex" | "reduceRight");
        let mut indices = (0..items.len()).map(|i| if reverse { items.len() - 1 - i } else { i });
        if matches!(op, "reduce" | "reduceRight") {
            let mut accumulator = match initial {
                Some(value) => value,
                None => items[indices.next().ok_or(Error::InvalidOperands)?].clone(),
            };
            for index in indices {
                fuel.charge(1)?;
                accumulator = evaluate(
                    &[
                        &accumulator,
                        &items[index],
                        &Data::number(index as f64),
                        &source,
                    ],
                    fuel,
                )?;
                accumulator.measure(0, &mut |bytes| Ok(fuel.charge(bytes)?))?;
            }
            return Ok(accumulator);
        }

        let mut output = Vec::new();
        let mut bytes = VALUE_HEADER;
        for index in indices {
            let item = &items[index];
            let position = Data::number(index as f64);
            let args = [item, &position, &source];
            fuel.charge(1)?;
            let result = evaluate(
                &args[..match op {
                    "Array.from" => 2,
                    "for of" => 1,
                    _ => 3,
                }],
                fuel,
            )?;
            match op {
                "find" | "findLast" if truthy(&result) => return Ok(item.clone()),
                "findIndex" | "findLastIndex" if truthy(&result) => return Ok(position),
                "some" if truthy(&result) => return Ok(boolean(true)),
                "every" if !truthy(&result) => return Ok(boolean(false)),
                "filter" if truthy(&result) => {
                    reserve(&output, item, &mut bytes, fuel)?;
                    output.push(item.clone());
                }
                "map" | "Array.from" => {
                    reserve(&output, &result, &mut bytes, fuel)?;
                    output.push(result);
                }
                "flatMap" => match result {
                    Data::Array(values) => {
                        for value in values {
                            reserve(&output, &value, &mut bytes, fuel)?;
                            output.push(value);
                        }
                    }
                    value => {
                        reserve(&output, &value, &mut bytes, fuel)?;
                        output.push(value);
                    }
                },
                _ => {}
            }
        }
        Ok(match op {
            "findIndex" | "findLastIndex" => Data::number(-1.0),
            "every" => boolean(true),
            "some" => boolean(false),
            "find" | "findLast" | "forEach" | "for of" => UNDEFINED,
            _ => Data::Array(output),
        })
    })
}

fn reserve(output: &[Data], item: &Data, bytes: &mut usize, fuel: &mut Fuel) -> Result<()> {
    elements(output.len() + 1)?;
    let weight = item.measure(1, &mut |bytes| Ok(fuel.charge(bytes)?))?;
    *bytes = bytes_add(*bytes, weight)?;
    Ok(())
}

fn sort(
    source: Data,
    fuel: &mut Fuel,
    mut evaluate: impl FnMut(&[&Data], &mut Fuel) -> Result<Data>,
) -> Result<Data> {
    let Data::Array(items) = source else {
        return Err(Error::InvalidOperands);
    };
    let mut indices: Vec<_> = (0..items.len()).collect();
    let mut scratch = indices.clone();
    sort_indices(&mut indices, &mut scratch, &mut |left, right| {
        fuel.charge(1)?;
        match (&items[left], &items[right]) {
            (&UNDEFINED, &UNDEFINED) => Ok(false),
            (&UNDEFINED, _) => Ok(true),
            (_, &UNDEFINED) => Ok(false),
            (left, right) => Ok(number(&evaluate(&[left, right], fuel)?)? > 0.0),
        }
    })?;
    let mut items: Vec<_> = items.into_iter().map(Some).collect();
    Ok(Data::Array(
        indices
            .into_iter()
            .map(|index| items[index].take().expect("each index occurs once"))
            .collect(),
    ))
}

pub(super) fn sort_indices(
    indices: &mut [usize],
    scratch: &mut [usize],
    after: &mut impl FnMut(usize, usize) -> Result<bool>,
) -> Result<()> {
    if indices.len() < 2 {
        return Ok(());
    }
    let middle = indices.len() / 2;
    let (left, right) = indices.split_at_mut(middle);
    let (first, second) = scratch.split_at_mut(middle);
    sort_indices(left, first, after)?;
    sort_indices(right, second, after)?;
    let mut left = left.iter().copied().peekable();
    let mut right = right.iter().copied().peekable();
    for slot in scratch.iter_mut() {
        *slot = match (left.peek(), right.peek()) {
            (Some(&l), Some(&r)) if after(l, r)? => right.next(),
            (Some(_), _) => left.next(),
            _ => right.next(),
        }
        .ok_or(Fault::Range)?;
    }
    indices.copy_from_slice(scratch);
    Ok(())
}
