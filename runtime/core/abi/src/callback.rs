//! Executes closed, verified scalar callbacks over detached dense arrays.

use commonfabric_core_ir::function::{FunctionId, Type, Value};
use commonfabric_core_oplib::{Fuel, collections::Data, value::ScalarValue};
use commonfabric_core_reference::{ConfidentialityKernel, Labeled, RunFault, interpret};
use commonfabric_core_verify::{InstalledProgram, VerifiedFunction};

pub(super) type Result<T> = std::result::Result<T, &'static str>;

const MAX_MODULE_BYTES: usize = 4096;

pub(super) fn run(operation: &str, inputs: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let mut inputs = inputs.into_iter();
    let (Some(Data::Array(values)), Some(module), Some(Data::Scalar(ScalarValue::Int(entry)))) =
        (inputs.next(), inputs.next(), inputs.next())
    else {
        return Err("invalid_operands");
    };
    let bytes = module_bytes(module, fuel)?;
    let program = InstalledProgram::install(&bytes).map_err(|_| "invalid_callback")?;
    let callback = program
        .entry(FunctionId(
            u16::try_from(entry).map_err(|_| "invalid_callback")?,
        ))
        .ok_or("invalid_callback")?;
    let parameters = &callback.function().parameters;
    let result_type = callback.function().result;
    let initial = inputs.next();
    if inputs.next().is_some() {
        return Err("invalid_operands");
    }
    let predicate = matches!(
        operation,
        "find" | "findIndex" | "findLast" | "findLastIndex" | "filter" | "some" | "every"
    );
    let mapping = matches!(operation, "map" | "Array.from");
    let folding = matches!(operation, "reduce" | "reduceRight");
    let sorting = matches!(operation, "sort" | "toSorted");
    if !predicate && !mapping && !folding && !sorting {
        return Err("unknown_operation");
    }
    let (item_type, accumulator_type) = match parameters.as_slice() {
        [item] | [item, Type::Number] if (predicate && result_type == Type::Bool) || mapping => {
            (*item, None)
        }
        [acc, item] | [acc, item, Type::Number] if folding && *acc == result_type => {
            (*item, Some(*acc))
        }
        [a, b] if sorting && a == b && result_type == Type::Number => (*a, None),
        _ => return Err("invalid_callback"),
    };
    if initial.is_some() && !folding {
        return Err("invalid_operands");
    }
    if let Some(acc) = accumulator_type {
        if let Some(initial) = &initial {
            require_type(initial, acc)?;
        } else if item_type != acc {
            return Err("invalid_callback");
        }
    }
    charge(fuel, values.len() as u64)?;
    for value in &values {
        require_type(value, item_type)?;
    }

    let call = Callback { callback };
    if sorting {
        return sort(values, &call, fuel).map(Data::Array);
    }
    let reverse = matches!(operation, "findLast" | "findLastIndex" | "reduceRight");
    let length = values.len();
    let mut items = values.into_iter().enumerate();
    let mut result = Vec::new();
    let mut accumulator = initial;
    for _ in 0..length {
        let (index, item) = if reverse {
            items.next_back()
        } else {
            items.next()
        }
        .expect("one iteration per item");
        charge(fuel, 1)?;
        if folding {
            accumulator = Some(if let Some(current) = accumulator {
                call.at(&[&current, &item], index, fuel)?
            } else {
                item
            });
            continue;
        }
        let value = call.at(&[&item], index, fuel)?;
        if mapping {
            result.push(value);
            continue;
        }
        match (operation, value) {
            ("every", Data::Scalar(ScalarValue::Bool(false))) => return Ok(boolean(false)),
            ("some", Data::Scalar(ScalarValue::Bool(true))) => return Ok(boolean(true)),
            ("find" | "findLast", Data::Scalar(ScalarValue::Bool(true))) => return Ok(item),
            ("findIndex" | "findLastIndex", Data::Scalar(ScalarValue::Bool(true))) => {
                return Ok(Data::number(index as f64));
            }
            ("filter", Data::Scalar(ScalarValue::Bool(true))) => result.push(item),
            _ => {}
        }
    }
    match operation {
        "find" | "findLast" => Ok(Data::Scalar(ScalarValue::Unit)),
        "findIndex" | "findLastIndex" => Ok(Data::number(-1.0)),
        "some" => Ok(boolean(false)),
        "every" => Ok(boolean(true)),
        "map" | "Array.from" | "filter" => Ok(Data::Array(result)),
        "reduce" | "reduceRight" => accumulator.ok_or("invalid_operands"),
        _ => unreachable!("checked operation"),
    }
}

pub(super) fn charge(fuel: &mut Fuel, amount: u64) -> Result<()> {
    fuel.charge(amount).map_err(|_| "fuel_exhausted")
}

fn module_bytes(module: Data, fuel: &mut Fuel) -> Result<Vec<u8>> {
    let Data::Scalar(ScalarValue::String(units)) = module else {
        return Err("invalid_callback");
    };
    if units.len() % 2 != 0 || units.len() > MAX_MODULE_BYTES * 2 {
        return Err("invalid_callback");
    }
    charge(fuel, (units.len() * 8).max(1) as u64)?;
    fn nibble(unit: u16) -> Result<u8> {
        Ok(match unit {
            48..=57 => (unit - 48) as u8,
            97..=102 => (unit - 87) as u8,
            _ => return Err("invalid_callback"),
        })
    }
    units
        .chunks_exact(2)
        .map(|pair| Ok(nibble(pair[0])? << 4 | nibble(pair[1])?))
        .collect()
}

pub(super) fn require_type(data: &Data, ty: Type) -> Result<()> {
    match data {
        Data::Scalar(value) if value.ty() == ty => Ok(()),
        _ => Err("invalid_operands"),
    }
}

fn boolean(flag: bool) -> Data {
    Data::Scalar(ScalarValue::Bool(flag))
}

pub(super) struct Callback<'a> {
    pub(super) callback: VerifiedFunction<'a>,
}

impl Callback<'_> {
    fn at(&self, args: &[&Data], index: usize, fuel: &mut Fuel) -> Result<Data> {
        if args.len() == self.callback.function().parameters.len() {
            self.call(args, fuel)
        } else {
            let index = Data::number(index as f64);
            match args {
                [value] => self.call(&[value, &index], fuel),
                [accumulator, value] => self.call(&[accumulator, value, &index], fuel),
                _ => unreachable!("checked arity"),
            }
        }
    }

    pub(super) fn call(&self, args: &[&Data], fuel: &mut Fuel) -> Result<Data> {
        let arguments = args
            .iter()
            .map(|data| {
                let Data::Scalar(value) = data else {
                    return Err("invalid_operands");
                };
                charge(fuel, data.weight().map_err(|_| "range_error")? as u64)?;
                Ok(Labeled {
                    value: value.clone(),
                    label: Vec::new(),
                })
            })
            .collect::<Result<Vec<Labeled<Value, _>>>>()?;
        let outcome = interpret(
            &self.callback,
            &arguments,
            fuel.remaining(),
            &ConfidentialityKernel,
        )
        .map_err(|_| "invalid_operands")?;
        charge(fuel, outcome.fuel.value)?;
        let output = outcome.result.map_err(|fault| match fault.value {
            RunFault::FuelExhausted => "fuel_exhausted",
            _ => "callback_fault",
        })?;
        let result = Data::Scalar(output.value);
        charge(fuel, result.weight().map_err(|_| "range_error")? as u64)?;
        Ok(result)
    }
}

fn sort(values: Vec<Data>, callback: &Callback<'_>, fuel: &mut Fuel) -> Result<Vec<Data>> {
    // Stable merge sort. Each comparison may refuse; the interpreter needs
    // neither an unwind nor a fallback comparator in that case.
    fn merge(values: Vec<Data>, callback: &Callback<'_>, fuel: &mut Fuel) -> Result<Vec<Data>> {
        let mut left = values;
        if left.len() < 2 {
            return Ok(left);
        }
        let right = left.split_off(left.len() / 2);
        let mut left = merge(left, callback, fuel)?.into_iter().peekable();
        let mut right = merge(right, callback, fuel)?.into_iter().peekable();
        let mut ordered = Vec::new();
        while let (Some(a), Some(b)) = (left.peek(), right.peek()) {
            let Data::Scalar(ScalarValue::Number(bits)) = callback.call(&[b, a], fuel)? else {
                unreachable!("verified number result");
            };
            let iter = if f64::from_bits(bits) < 0.0 {
                &mut right
            } else {
                &mut left
            };
            ordered.extend(iter.next());
        }
        ordered.extend(left);
        ordered.extend(right);
        Ok(ordered)
    }
    charge(fuel, (values.len() * 16) as u64)?;
    merge(values, callback, fuel)
}
