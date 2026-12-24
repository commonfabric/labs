//! Runs the verified bootstrap profile, including ArrayEntries and RecordEntries.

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
    profile::{BootstrapLibraryOp, RegExp, operation},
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
    from_data(op.run(data, regex, fuel).map_err(library_fault)?, label)
}

/// Runs an operation that only chooses and orders elements on numbers that
/// stand for them. Sorting takes their values and gives their positions.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(crate) fn choose(
    id: LibraryOpId,
    mut args: Vec<Data>,
    fuel: &mut Fuel,
) -> Result<Data, RunFault> {
    fuel.charge(1).map_err(fault)?;
    match args.as_mut_slice() {
        [array] if id.0 == BootstrapLibraryOp::ArrayToSorted as u32 => {
            collections::sorted_positions(std::mem::replace(array, Data::Null), fuel)
        }
        _ => operation(id.0)
            .ok_or(RunFault::UnknownLibraryOperation)?
            .run(args, None, fuel),
    }
    .map_err(library_fault)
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
}
