//! Truthiness and selection over already-evaluated local values.

use crate::value::ScalarValue;

use super::{Data, Error, Result, UNDEFINED, boolean};

pub(super) fn truthy(data: &Data) -> bool {
    match data {
        Data::Null | Data::Scalar(ScalarValue::Unit) => false,
        Data::Scalar(ScalarValue::Bool(value)) => *value,
        Data::Scalar(ScalarValue::String(units)) => !units.is_empty(),
        Data::Scalar(ScalarValue::Int(value)) => *value != 0,
        Data::Scalar(ScalarValue::Number(bits)) => {
            let number = f64::from_bits(*bits);
            number != 0.0 && !number.is_nan()
        }
        Data::Bytes(_) | Data::Array(_) | Data::Record(_) => true,
    }
}

pub(super) fn run(op: &str, args: Vec<Data>) -> Result<Data> {
    let mut args = args.into_iter();
    let Some(left) = args.next() else {
        return Err(Error::InvalidOperands);
    };
    Ok(match (op, args.len()) {
        ("!", 0) => boolean(!truthy(&left)),
        ("Boolean", 0) => boolean(truthy(&left)),
        ("&&" | "||" | "??", 1) => {
            let rhs = match op {
                "&&" => truthy(&left),
                "||" => !truthy(&left),
                _ => matches!(left, Data::Null | UNDEFINED),
            };
            if rhs { args.next().unwrap() } else { left }
        }
        ("!" | "Boolean" | "&&" | "||" | "??", _) => return Err(Error::InvalidOperands),
        _ => return Err(Error::UnknownOperation),
    })
}
