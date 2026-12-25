//! Runs the verified bootstrap profile, including ArrayEntries and RecordEntries.

use std::borrow::Cow;

use crate::try_map;
use crate::{
    Datum, Value,
    runtime::{
        RunFault,
        numeric::{fault, number},
    },
};
use commonfabric_core_ir::plan::{
    Bytes, Constant, ConstantId, ExecutablePlan, JsonError, LibraryOpId, Text,
};
use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_oplib::{
    Fuel,
    collections::{self, Data, Error},
    profile::{Answer, BootstrapLibraryOp, Operand, RegExp, Shape, operation},
    value::ScalarValue,
};

#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(crate) fn run(
    id: LibraryOpId,
    args: &[Datum],
    regex: Option<&Constant>,
    label: &TimedLabel,
    fuel: &mut Fuel,
) -> Result<Value, RunFault> {
    let op = operation(id.0).ok_or(RunFault::UnknownLibraryOperation)?;
    fuel.charge(1).map_err(fault)?;
    if op.reads_in_place() {
        let operands = try_map(args, operand)?;
        let answer = op.run_in_place(&operands, fuel).map_err(library_fault)?;
        return Ok(match answer {
            Answer::Absent => Value::Undefined,
            Answer::Bool(value) => Value::Bool(value),
            Answer::Number(value) => number(value),
            Answer::Text(value) => Value::Text(value),
        });
    }
    let (pattern, flags);
    let regex = match regex {
        Some(constant) => {
            let source;
            (source, flags) = constant.regexp().ok_or(RunFault::InvalidPlan)?;
            fuel.charge(source.index_key().len() as u64)
                .map_err(fault)?;
            pattern = source.to_utf16();
            Some(RegExp {
                source: &pattern,
                flags: &flags,
            })
        }
        None => None,
    };
    let data = try_map(args, to_data)?;
    let found = op.run(data, regex, fuel).map_err(library_fault)?;
    typed(found, op.result, args.first(), label)
}

fn operand(datum: &Datum) -> Result<Operand<'_>, RunFault> {
    Ok(match &*datum.value {
        Value::Number(value) => Operand::Number(f64::from_bits(value.bits())),
        Value::Text(value) => Operand::Text(Cow::Borrowed(value)),
        _ => return Err(RunFault::InvalidValue),
    })
}

/// Gives a result the representation that its type has in a plan. The
/// operation library names the parts of a match as JavaScript does, and a plan
/// numbers them. A value that can be `null` has a tag. Every match of a text holds
/// that text, which is the `input` of the operation.
fn typed(
    data: Data,
    shape: Shape,
    input: Option<&Datum>,
    label: &TimedLabel,
) -> Result<Value, RunFault> {
    let datum = |value| Datum::new(value, label.clone());
    Ok(match (shape, data) {
        (Shape::Nullable(_), Data::Null) => Value::Union {
            tag: 0,
            payload: datum(Value::Null),
        },
        (Shape::Nullable(shape), data) => Value::Union {
            tag: 1,
            payload: datum(typed(data, *shape, input, label)?),
        },
        (Shape::Array(shape), Data::Array(items)) => Value::Array(try_map(items, |item| {
            typed(item, *shape, input, label).map(datum)
        })?),
        (Shape::Record(shapes), Data::Record(parts)) => {
            // A mail numbers its fields and leaves out an absent one. The parts of
            // a match are all there, and only their order gives their numbers.
            let parts = parts.into_iter().enumerate().map(|(place, (name, part))| {
                let name = String::from_utf16_lossy(&name);
                (name.parse().unwrap_or(place), part)
            });
            Value::Record(crate::table(try_map(parts, |(id, part)| {
                let shape = shapes.get(id).ok_or(RunFault::InvalidValue)?;
                let part = match (shape, input) {
                    (Shape::Input, Some(input)) => {
                        let mut part = datum(Value::Undefined);
                        part.value = input.value.clone();
                        part
                    }
                    _ => datum(typed(part, *shape, input, label)?),
                };
                Ok::<_, RunFault>((id as u32, part))
            })?))
        }
        (Shape::RegExpGroups, Data::Record(groups)) => Value::Record(crate::table(try_map(
            groups.into_iter().enumerate(),
            |(id, (_, text))| Ok::<_, RunFault>((id as u32, datum(from_data(text, label)?))),
        )?)),
        (_, data) => from_data(data, label)?,
    })
}

/// Runs an operation that only chooses and orders elements, see
/// [`BootstrapLibraryOp::choose`].
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(crate) fn choose(id: LibraryOpId, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data, RunFault> {
    fuel.charge(1).map_err(fault)?;
    BootstrapLibraryOp::choose(id.0, args, fuel).map_err(library_fault)
}

/// Runs a JSON operation whose constant operand is the shape of its type.
pub(crate) fn json(
    plan: &ExecutablePlan,
    op: LibraryOpId,
    value: &Datum,
    shape: ConstantId,
    label: &TimedLabel,
    fuel: &mut Fuel,
) -> Result<Value, RunFault> {
    fuel.charge(1).map_err(fault)?;
    if op == LibraryOpId::JSON_STRINGIFY {
        let value = value.value.to_literal().ok_or(RunFault::InvalidValue)?;
        return plan
            .stringify_json(shape, value, fuel)
            .map(Value::Text)
            .map_err(library_fault);
    }
    if op == LibraryOpId::JSON_DECODE {
        let Value::Opaque(item) = &*value.value else {
            return Err(RunFault::InvalidValue);
        };
        let datum = |value| Datum::new(value, label.clone());
        // The fields of a record are in the order of their names.
        let (tag, fields) = match plan.decode_json(shape, item, fuel) {
            Ok(value) => (
                0,
                [
                    Value::Text("fulfilled".into()),
                    Value::literal(&value, label),
                ],
            ),
            Err(JsonError::Refused(reason)) => {
                (1, [Value::Text(reason), Value::Text("rejected".into())])
            }
            Err(JsonError::Operation(error)) => return Err(library_fault(error)),
        };
        let record = Value::Record((0..).zip(fields.map(datum)).collect());
        return Ok(Value::Union {
            tag,
            payload: datum(record),
        });
    }
    let Value::Text(text) = &*value.value else {
        return Err(RunFault::InvalidValue);
    };
    match plan.parse_json(shape, text, fuel) {
        Ok(value) => Ok(Value::literal(&value, label)),
        Err(JsonError::Refused(message)) => Err(RunFault::FailedAssertion(message)),
        Err(JsonError::Operation(error)) => Err(library_fault(error)),
    }
}

fn library_fault(error: Error) -> RunFault {
    match error {
        Error::Fault(error) => fault(error),
        Error::InvalidOperands => RunFault::InvalidValue,
        Error::UnknownOperation => RunFault::UnknownLibraryOperation,
        Error::Refused(reason) => RunFault::FailedAssertion(reason.into()),
    }
}

pub(crate) fn to_data(datum: &Datum) -> Result<Data, RunFault> {
    Ok(match &*datum.value {
        Value::Undefined => collections::UNDEFINED,
        Value::Null => Data::Null,
        Value::Some(value) => return to_data(value),
        Value::Bool(value) => Data::Scalar(ScalarValue::Bool(*value)),
        Value::Int(value) => Data::Scalar(ScalarValue::Int(*value)),
        Value::Number(value) => Data::Scalar(ScalarValue::Number(value.bits())),
        Value::Text(value) => Data::Scalar(ScalarValue::String(value.to_utf16())),
        Value::Bytes(value) => Data::Bytes(value.0.clone()),
        Value::Array(values) | Value::Set(values) => Data::Array(try_map(values, to_data)?),
        Value::Map(entries) => Data::Array(try_map(entries, |(key, value)| {
            Ok(Data::Array(vec![to_data(key)?, to_data(value)?]))
        })?),
        Value::Record(fields) => Data::Record(try_map(fields, |(key, value)| {
            Ok((
                commonfabric_core_oplib::numeric::decimal_name(*key),
                to_data(value)?,
            ))
        })?),
        Value::Object(fields) => Data::Record(try_map(fields, |(key, value)| {
            Ok((key.to_utf16(), to_data(value)?))
        })?),
        _ => return Err(RunFault::InvalidValue),
    })
}

fn from_data(data: Data, label: &TimedLabel) -> Result<Value, RunFault> {
    let child = |value| from_data(value, label).map(|value| Datum::new(value, label.clone()));
    Ok(match data {
        Data::Null => Value::Null,
        Data::Bytes(value) => Value::Bytes(Bytes(value)),
        Data::Scalar(ScalarValue::Unit) => Value::Undefined,
        Data::Scalar(ScalarValue::Bool(v)) => Value::Bool(v),
        Data::Scalar(ScalarValue::Int(v)) => Value::Int(v),
        Data::Scalar(ScalarValue::Number(v)) => number(f64::from_bits(v)),
        Data::Scalar(ScalarValue::String(v)) => Value::Text(Text::from_utf16(&v)),
        Data::Array(values) => Value::Array(try_map(values, child)?),
        Data::Record(values) => Value::Record(crate::table(try_map(values, |(key, value)| {
            let field = String::from_utf16(&key)
                .ok()
                .and_then(|text| text.parse().ok())
                .ok_or(RunFault::InvalidValue)?;
            Ok::<_, RunFault>((field, child(value)?))
        })?)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::LabelDictionary;

    #[test]
    fn entries_produce_typed_pairs_under_the_operation_label() {
        let public = LabelDictionary::new().public();
        let item = Datum::new(Value::Int(17), public.clone());
        for (op, input, key) in [
            (
                BootstrapLibraryOp::ArrayEntries,
                Value::Array(vec![item.clone()]),
                number(0.),
            ),
            (
                BootstrapLibraryOp::RecordEntries,
                Value::Record([(4, item.clone())].into()),
                Value::Text("4".into()),
            ),
        ] {
            let output = run(
                LibraryOpId(op as u32),
                &[Datum::new(input, public.clone())],
                None,
                &public,
                &mut Fuel::new(65536),
            )
            .unwrap();
            let pair =
                Value::Record([(0, Datum::new(key, public.clone())), (1, item.clone())].into());
            assert_eq!(output, Value::Array(vec![Datum::new(pair, public.clone())]));
        }
    }

    #[test]
    fn a_match_has_numbered_parts_and_a_tag_for_null() {
        let public = LabelDictionary::new().public();
        let datum = |value| Datum::new(value, public.clone());
        let text = |text: &str| datum(Value::Text(text.into()));
        let find = |op, input: &str, source: &str, global| {
            let regex = Constant::Regex {
                source: source.into(),
                global,
                ignore_case: false,
                multiline: false,
                dot_all: false,
                unicode: false,
            };
            let arguments = [text(input)];
            let fuel = &mut Fuel::new(65536);
            run(
                LibraryOpId(op as u32),
                &arguments,
                Some(&regex),
                &public,
                fuel,
            )
            .unwrap()
        };
        let found = |texts: Vec<Datum>, index, input, groups| {
            let parts = [
                datum(Value::Array(texts)),
                datum(number(index)),
                text(input),
                groups,
            ];
            datum(Value::Record((0..).zip(parts).collect()))
        };
        let absent = || datum(Value::Undefined);
        let named = Value::Record([(0, absent()), (1, text("b"))].into());
        assert_eq!(
            find(
                BootstrapLibraryOp::RegExpMatch,
                "xb",
                "(?<first>a)?(?<input>b)",
                false
            ),
            Value::Union {
                tag: 1,
                payload: found(vec![text("b"), absent(), text("b")], 1., "xb", datum(named)),
            }
        );
        let null = Value::Union {
            tag: 0,
            payload: datum(Value::Null),
        };
        for (op, global) in [
            (BootstrapLibraryOp::RegExpExec, false),
            (BootstrapLibraryOp::RegExpMatch, false),
            (BootstrapLibraryOp::RegExpMatchGlobal, true),
        ] {
            assert_eq!(find(op, "xb", "a", global), null);
        }
        assert_eq!(
            find(BootstrapLibraryOp::RegExpMatchGlobal, "aba", "a", true),
            Value::Union {
                tag: 1,
                payload: datum(Value::Array(vec![text("a"), text("a")])),
            }
        );
        assert_eq!(
            find(BootstrapLibraryOp::RegExpMatchAll, "aba", "a", true),
            Value::Array(vec![
                found(vec![text("a")], 0., "aba", absent()),
                found(vec![text("a")], 2., "aba", absent()),
            ])
        );
    }
}
