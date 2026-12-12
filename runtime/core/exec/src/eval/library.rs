//! Runs the verified bootstrap profile, including ArrayEntries and RecordEntries.

use crate::{
    Datum, Value,
    runtime::{
        RunFault,
        numeric::{fault, number},
    },
};
use commonfabric_core_ir::plan::{Constant, LibraryOpId, Text};
use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_oplib::{
    Fuel,
    collections::{self, Data, Error},
    profile::{RegExp, operation},
    value::ScalarValue,
};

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
        Some(Constant::Regex {
            source,
            global,
            ignore_case,
            multiline,
            dot_all,
            unicode,
        }) => {
            fuel.charge(source.index_key().len() as u64)
                .map_err(fault)?;
            pattern = source.to_utf16();
            flags = [
                (b'g', global),
                (b'i', ignore_case),
                (b'm', multiline),
                (b's', dot_all),
                (b'u', unicode),
            ]
            .into_iter()
            .filter_map(|(flag, on)| on.then_some(flag as u16))
            .collect::<Vec<_>>();
            Some(RegExp {
                source: &pattern,
                flags: &flags,
            })
        }
        Some(_) => return Err(RunFault::InvalidPlan),
        None => None,
    };
    let data = args.iter().map(to_data).collect::<Result<_, _>>()?;
    from_data(op.run(data, regex, fuel).map_err(library_fault)?, label)
}

fn library_fault(error: Error) -> RunFault {
    match error {
        Error::Fault(error) => fault(error),
        Error::InvalidOperands => RunFault::InvalidValue,
        Error::UnknownOperation => RunFault::UnknownLibraryOperation,
    }
}

fn to_data(datum: &Datum) -> Result<Data, RunFault> {
    Ok(match &*datum.value {
        Value::Undefined => collections::UNDEFINED,
        Value::Null => Data::Null,
        Value::Some(value) => return to_data(value),
        Value::Bool(value) => Data::Scalar(ScalarValue::Bool(*value)),
        Value::Int(value) => Data::Scalar(ScalarValue::Int(*value)),
        Value::Number(value) => Data::Scalar(ScalarValue::Number(value.bits())),
        Value::Text(value) => Data::Scalar(ScalarValue::String(value.to_utf16())),
        Value::Array(values) | Value::Set(values) => {
            Data::Array(values.iter().map(to_data).collect::<Result<_, _>>()?)
        }
        Value::Map(entries) => Data::Array(
            entries
                .iter()
                .map(|(key, value)| Ok(Data::Array(vec![to_data(key)?, to_data(value)?])))
                .collect::<Result<_, RunFault>>()?,
        ),
        Value::Record(fields) => Data::Record(
            fields
                .iter()
                .map(|(key, value)| Ok((key.to_string().encode_utf16().collect(), to_data(value)?)))
                .collect::<Result<_, RunFault>>()?,
        ),
        Value::Object(fields) => Data::Record(
            fields
                .iter()
                .map(|(key, value)| Ok((key.to_utf16(), to_data(value)?)))
                .collect::<Result<_, RunFault>>()?,
        ),
        _ => return Err(RunFault::InvalidValue),
    })
}

fn from_data(data: Data, label: &TimedLabel) -> Result<Value, RunFault> {
    let child = |value| from_data(value, label).map(|value| Datum::new(value, label.clone()));
    Ok(match data {
        Data::Null => Value::Null,
        Data::Scalar(ScalarValue::Unit) => Value::Undefined,
        Data::Scalar(ScalarValue::Bool(v)) => Value::Bool(v),
        Data::Scalar(ScalarValue::Int(v)) => Value::Int(v),
        Data::Scalar(ScalarValue::Number(v)) => number(f64::from_bits(v)),
        Data::Scalar(ScalarValue::String(v)) => Value::Text(Text::from_utf16(&v)),
        Data::Array(values) => {
            Value::Array(values.into_iter().map(child).collect::<Result<_, _>>()?)
        }
        Data::Record(values) => Value::Record(
            values
                .into_iter()
                .map(|(key, value)| {
                    let field = String::from_utf16(&key)
                        .ok()
                        .and_then(|text| text.parse().ok())
                        .ok_or(RunFault::InvalidValue)?;
                    Ok((field, child(value)?))
                })
                .collect::<Result<_, RunFault>>()?,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::LabelDictionary;
    use commonfabric_core_oplib::profile::BootstrapLibraryOp;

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
