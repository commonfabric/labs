//! Dispatches detached operation requests through the pinned library.

use commonfabric_core_oplib::{
    Fuel,
    collections::{self, Data, Family},
    numeric,
    text::Text,
    value::ScalarValue as Value,
};

use super::{
    Error, MAX_FUEL, Result, reply,
    wire::{DataBudget, Reader, Writer},
};

const MAX_ARGUMENTS: usize = 64;

/// Runs a deterministic, metered operation on a complete argument list.
pub fn run_operation(bytes: &[u8]) -> Vec<u8> {
    reply(run(bytes))
}

fn run(bytes: &[u8]) -> Result<Writer> {
    let mut input = Reader::new(bytes)?;
    let family = input.byte()?;
    let name = input.name()?;
    let budget = input.u64()?;
    if budget > MAX_FUEL {
        return Err(Error::Limit);
    }
    let len = input.count(MAX_ARGUMENTS, 1)?;
    let mut budgeted_data = DataBudget::with_arguments(len);
    let arguments = (0..len)
        .map(|_| input.data(0, &mut budgeted_data))
        .collect::<Result<Vec<_>>>()?;
    input.finish()?;

    let mut fuel = Fuel::new(budget);
    let value = match family {
        0 => string(name, &arguments, &mut fuel)?,
        1 => number(name, &arguments, &mut fuel)?,
        2 => collections::run_text(name, arguments, &mut fuel).map_err(collection_error)?,
        3 => collections::run_search(name, arguments, &mut fuel).map_err(collection_error)?,
        4..=9 => {
            let family = match family {
                4 => Family::Boolean,
                5 => Family::Json,
                6 => Family::Array,
                7 => Family::Map,
                8 => Family::Set,
                _ => Family::Record,
            };
            collections::run(family, name, arguments, &mut fuel).map_err(collection_error)?
        }
        _ => return Err(Error::UnknownOperation),
    };
    let mut output = Writer::success();
    output.u64(budget - fuel.remaining())?;
    output.data(&value)?;
    Ok(output)
}

fn collection_error(error: collections::Error) -> Error {
    match error {
        collections::Error::Fault(fault) => Error::ScalarFault(fault),
        collections::Error::InvalidOperands | collections::Error::Refused(_) => Error::Arguments,
        collections::Error::UnknownOperation => Error::UnknownOperation,
    }
}

fn string(name: &str, args: &[Data], fuel: &mut Fuel) -> Result<Data> {
    let value = match (name, args) {
        (
            "compare" | "concat",
            [
                Data::Scalar(Value::String(left)),
                Data::Scalar(Value::String(right)),
            ],
        ) => {
            let left = Text::from_utf16(left);
            let right = Text::from_utf16(right);
            if name == "compare" {
                let ordering = left.compare(&right, fuel).map_err(Error::ScalarFault)?;
                Value::Int(ordering as i64)
            } else {
                left.charge(fuel).map_err(Error::ScalarFault)?;
                right.charge(fuel).map_err(Error::ScalarFault)?;
                Value::String(
                    left.concat(&right, fuel)
                        .map_err(Error::ScalarFault)?
                        .to_utf16(),
                )
            }
        }
        ("length", [Data::Scalar(Value::String(units))]) => {
            let text = Text::from_utf16(units);
            text.charge(fuel).map_err(Error::ScalarFault)?;
            Value::Int(text.units() as i64)
        }
        ("compare" | "concat" | "length", _) => return Err(Error::Arguments),
        _ => return Err(Error::UnknownOperation),
    };
    Ok(Data::Scalar(value))
}

fn number(name: &str, args: &[Data], fuel: &mut Fuel) -> Result<Data> {
    use numeric::{Approximation, Arithmetic};
    let value = match name {
        "add" | "subtract" | "multiply" | "divide" | "remainder" => {
            let op = match name {
                "add" => Arithmetic::Add,
                "subtract" => Arithmetic::Subtract,
                "multiply" => Arithmetic::Multiply,
                "divide" => Arithmetic::Divide,
                _ => Arithmetic::Remainder,
            };
            match args {
                [
                    Data::Scalar(Value::Number(a)),
                    Data::Scalar(Value::Number(b)),
                ] => {
                    let n = op
                        .number(f64::from_bits(*a), f64::from_bits(*b), fuel)
                        .map_err(Error::ScalarFault)?;
                    Value::Number(n.to_bits())
                }
                [Data::Scalar(Value::Int(a)), Data::Scalar(Value::Int(b))] => {
                    Value::Int(op.integer(*a, *b, fuel).map_err(Error::ScalarFault)?)
                }
                _ => return Err(Error::Arguments),
            }
        }
        "exp" | "log" | "log2" | "log10" => {
            let [Data::Scalar(Value::Number(value))] = args else {
                return Err(Error::Arguments);
            };
            let op = match name {
                "exp" => Approximation::Exp,
                "log" => Approximation::Log,
                "log2" => Approximation::Log2,
                _ => Approximation::Log10,
            };
            let n = op
                .apply(f64::from_bits(*value), fuel)
                .map_err(Error::ScalarFault)?;
            Value::Number(n.to_bits())
        }
        "power" => {
            let [
                Data::Scalar(Value::Number(base)),
                Data::Scalar(Value::Number(exponent)),
            ] = args
            else {
                return Err(Error::Arguments);
            };
            let n = numeric::power(f64::from_bits(*base), f64::from_bits(*exponent), fuel)
                .map_err(Error::ScalarFault)?;
            Value::Number(n.to_bits())
        }
        _ => return Err(Error::UnknownOperation),
    };
    Ok(Data::Scalar(value))
}
