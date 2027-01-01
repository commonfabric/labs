//! Execution-profile operation names mapped to the shared operation library.

use std::rc::Rc;

use commonfabric_core_ir::plan::{
    Bytes, Constant, ConstantId, ExecutablePlan, JsonError, LibraryOpId, Text,
};
use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_oplib::{
    Fuel,
    collections::{self, Data, Error, Family},
    numeric as ops,
    profile::{BootstrapLibraryOp, operation},
    value::ScalarValue,
};

use super::{
    Datum, RunFault, Value,
    numeric::{as_number, fault, number},
};

/// The operation assigned to a library ID by the loaded execution profile.
#[derive(Clone, Copy)]
pub enum LibraryOp {
    Numeric(&'static str),
    String(&'static str),
    RegExp(&'static str),
    Collection(Family, &'static str),
    Search(&'static str),
    Bytes(BootstrapLibraryOp),
}

impl LibraryOp {
    /// Reports whether the operation reads its texts in place, and charges for
    /// the part that it reads.
    pub(super) fn reads_in_place(self) -> bool {
        matches!(
            self,
            Self::String(
                "length"
                    | "concat"
                    | "charAt"
                    | "index"
                    | "at"
                    | "charCodeAt"
                    | "codePointAt"
                    | "slice"
                    | "substring"
                    | "indexOf"
                    | "lastIndexOf"
                    | "includes"
                    | "startsWith"
                    | "endsWith"
            )
        )
    }

    /// Delegates payload work and its fuel costs to the operation library.
    pub(super) fn run(
        self,
        arguments: &[Datum],
        regex: Option<&Constant>,
        label: &TimedLabel,
        fuel: &mut Fuel,
    ) -> Result<Value, RunFault> {
        fuel.charge(1).map_err(fault)?;
        if regex.is_some() && !matches!(self, Self::RegExp(_)) {
            return Err(RunFault::InvalidPlan);
        }
        match self {
            Self::Numeric(op) => numeric(op, arguments, fuel),
            Self::String(op) => string(op, arguments, label, fuel),
            Self::Collection(Family::Json, "parse") => {
                let [argument] = arguments else {
                    return Err(RunFault::InvalidValue);
                };
                let units = text(&argument.value)?.to_utf16();
                let decoded = collections::parse_json(&units, fuel, |_, _| Ok(true))
                    .map_err(library_fault)?;
                from_data(decoded, label)
            }
            Self::Bytes(op) => {
                let data = arguments.iter().map(to_data).collect::<Result<_, _>>()?;
                let op = operation(op as u32).ok_or(RunFault::UnknownLibraryOperation)?;
                from_data(op.run(data, None, fuel).map_err(library_fault)?, label)
            }
            Self::Collection(family, op) => {
                let data = arguments.iter().map(to_data).collect::<Result<_, _>>()?;
                from_data(
                    collections::run(family, op, data, fuel).map_err(library_fault)?,
                    label,
                )
            }
            Self::Search(op) => {
                let data = arguments.iter().map(to_data).collect::<Result<_, _>>()?;
                from_data(
                    collections::run_search(op, data, fuel).map_err(library_fault)?,
                    label,
                )
            }
            Self::RegExp(op) => {
                let (source, flags) = regex
                    .and_then(Constant::regexp)
                    .ok_or(RunFault::InvalidPlan)?;
                fuel.charge(source.index_key().len() as u64)
                    .map_err(fault)?;
                let mut data = arguments
                    .iter()
                    .map(to_data)
                    .collect::<Result<Vec<_>, _>>()?;
                if data.is_empty() {
                    return Err(RunFault::InvalidValue);
                }
                data.insert(0, Data::Scalar(ScalarValue::String(source.to_utf16())));
                data.insert(1, Data::Scalar(ScalarValue::String(flags)));
                let found = collections::run_text(op, data, fuel).map_err(library_fault)?;
                let input = &arguments[0].value;
                let datum = |value| Datum::new(value, label.clone());
                Ok(match (op, found) {
                    ("exec" | "match", Data::Null) => Value::Union {
                        tag: 0,
                        payload: datum(Value::Null),
                    },
                    ("exec" | "match", found) => Value::Union {
                        tag: 1,
                        payload: datum(matched(found, input, label)?),
                    },
                    ("matchAll", Data::Array(items)) => {
                        let items = items
                            .into_iter()
                            .map(|item| matched(item, input, label).map(datum));
                        Value::Array(items.collect::<Result<_, _>>()?)
                    }
                    (_, found) => from_data(found, label)?,
                })
            }
        }
    }
}

/// Runs an operation that only chooses and orders elements, see
/// [`BootstrapLibraryOp::choose`].
pub(super) fn choose(id: LibraryOpId, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data, RunFault> {
    fuel.charge(1).map_err(fault)?;
    BootstrapLibraryOp::choose(id.0, args, fuel).map_err(library_fault)
}

/// Runs a JSON operation whose constant operand is the shape of its type.
pub(super) fn json(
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

pub(super) fn to_data(datum: &Datum) -> Result<Data, RunFault> {
    Ok(match &*datum.value {
        Value::Undefined => collections::UNDEFINED,
        Value::Null => Data::Null,
        Value::Some(value) => return to_data(value),
        Value::Bool(value) => Data::Scalar(ScalarValue::Bool(*value)),
        Value::Int(value) => Data::Scalar(ScalarValue::Int(*value)),
        Value::Number(value) => Data::Scalar(ScalarValue::Number(value.bits())),
        Value::Text(value) => Data::Scalar(ScalarValue::String(value.to_utf16())),
        Value::Bytes(value) => Data::Bytes(value.0.clone()),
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
        Data::Bytes(value) => Value::Bytes(Bytes(value)),
        Data::Scalar(ScalarValue::Unit) => Value::Undefined,
        Data::Scalar(ScalarValue::Bool(v)) => Value::Bool(v),
        Data::Scalar(ScalarValue::Int(v)) => Value::Int(v),
        Data::Scalar(ScalarValue::Number(v)) => number(f64::from_bits(v)),
        Data::Scalar(ScalarValue::String(v)) => Value::Text(Text::from_utf16(&v)),
        Data::Array(values) => {
            Value::Array(values.into_iter().map(child).collect::<Result<_, _>>()?)
        }
        Data::Record(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| Ok((Text::from_utf16(&key), child(value)?)))
                .collect::<Result<_, RunFault>>()?,
        ),
    })
}

/// Numbers the parts of a match in their order.
fn matched(data: Data, input: &Rc<Value>, label: &TimedLabel) -> Result<Value, RunFault> {
    let Data::Record(parts) = data else {
        return from_data(data, label);
    };
    let parts = (0..).zip(parts).map(|(id, (name, part))| {
        // The library leaves out the text of a match, which its caller has.
        let mut part = Datum::new(numbered(part, label)?, label.clone());
        if name.iter().copied().eq("input".encode_utf16()) {
            part.value = input.clone();
        }
        Ok((id, part))
    });
    Ok(Value::Record(parts.collect::<Result<_, RunFault>>()?))
}

/// Numbers the named groups of a match, which are a record, in their order.
fn numbered(part: Data, label: &TimedLabel) -> Result<Value, RunFault> {
    let Data::Record(groups) = part else {
        return from_data(part, label);
    };
    let groups = (0..).zip(groups).map(|(id, (_, group))| {
        let group = from_data(group, label)?;
        Ok((id, Datum::new(group, label.clone())))
    });
    Ok(Value::Record(groups.collect::<Result<_, RunFault>>()?))
}

fn text(value: &Value) -> Result<&Text, RunFault> {
    match value {
        Value::Text(value) => Ok(value),
        _ => Err(RunFault::InvalidValue),
    }
}

fn numeric(op: &str, args: &[Datum], fuel: &mut Fuel) -> Result<Value, RunFault> {
    let arg = |index: usize| {
        args.get(index)
            .map(|v| &*v.value)
            .ok_or(RunFault::InvalidValue)
    };
    let n = |index| as_number(arg(index)?);
    let string = |index| text(arg(index)?);
    let unary = match op {
        "abs" => Some(ops::Unary::Abs),
        "ceil" => Some(ops::Unary::Ceil),
        "floor" => Some(ops::Unary::Floor),
        "round" => Some(ops::Unary::Round),
        "trunc" => Some(ops::Unary::Trunc),
        "sign" => Some(ops::Unary::Sign),
        "sqrt" => Some(ops::Unary::Sqrt),
        _ => None,
    };
    if let Some(unary) = unary {
        return unary.apply(n(0)?, fuel).map(number).map_err(fault);
    }
    let approx = match op {
        "exp" => Some(ops::Approximation::Exp),
        "log" => Some(ops::Approximation::Log),
        "log2" => Some(ops::Approximation::Log2),
        "log10" => Some(ops::Approximation::Log10),
        _ => None,
    };
    if let Some(approx) = approx {
        return approx.apply(n(0)?, fuel).map(number).map_err(fault);
    }
    let predicate = match op {
        "isFinite" => Some(ops::Predicate::Finite),
        "isInteger" => Some(ops::Predicate::Integer),
        "isNaN" => Some(ops::Predicate::Nan),
        "isSafeInteger" => Some(ops::Predicate::SafeInteger),
        _ => None,
    };
    if let Some(predicate) = predicate {
        let value = match arg(0)? {
            Value::Undefined => None,
            Value::Some(inner) => Some(as_number(&inner.value)?),
            value => Some(as_number(value)?),
        };
        return predicate
            .test_optional(value, fuel)
            .map(Value::Bool)
            .map_err(fault);
    }
    match op {
        "pow" => ops::power(n(0)?, n(1)?, fuel).map(number),
        "hypot" | "min" | "max" => {
            let values = args
                .iter()
                .map(|v| as_number(&v.value))
                .collect::<Result<Vec<_>, _>>()?;
            if op == "hypot" {
                ops::hypot(&values, fuel)
            } else {
                ops::extremum(&values, op == "max", fuel)
            }
            .map(number)
        }
        "parseFloat" => ops::parse_float(string(0)?, fuel).map(number),
        "parseInt" => {
            ops::parse_int(string(0)?, if args.len() > 1 { n(1)? } else { 0.0 }, fuel).map(number)
        }
        "Number" => {
            if matches!(arg(0)?, Value::Null) {
                return ops::number_from_number(0.0, fuel)
                    .map(number)
                    .map_err(fault);
            }
            let Data::Scalar(value) = to_data(args.first().ok_or(RunFault::InvalidValue)?)? else {
                return Ok(number(f64::NAN));
            };
            ops::number_from_scalar(&value, fuel).map(number)
        }
        "BigInt" => {
            let Data::Scalar(value) = to_data(args.first().ok_or(RunFault::InvalidValue)?)? else {
                return Err(RunFault::InvalidValue);
            };
            ops::integer_from_scalar(&value, fuel).map(Value::Int)
        }
        "toFixed" => {
            ops::to_fixed(n(0)?, if args.len() > 1 { n(1)? } else { 0.0 }, fuel).map(Value::Text)
        }
        "toString" => {
            if let Value::Int(value) = arg(0)? {
                return ops::format_integer(*value, fuel)
                    .map(|s| Value::Text(Text::from_utf16(&s.encode_utf16().collect::<Vec<_>>())))
                    .map_err(fault);
            }
            ops::to_radix(n(0)?, if args.len() > 1 { n(1)? } else { 10.0 }, fuel)
                .and_then(|value| value.ok_or(commonfabric_core_oplib::Fault::Range))
                .map(Value::Text)
        }
        _ => return Err(RunFault::UnknownLibraryOperation),
    }
    .map_err(fault)
}

fn string(
    op: &str,
    args: &[Datum],
    label: &TimedLabel,
    fuel: &mut Fuel,
) -> Result<Value, RunFault> {
    let first = args.first().ok_or(RunFault::InvalidValue)?;
    let source = text(&first.value)?;
    let txt = |index: usize| {
        args.get(index)
            .filter(|v| *v.value != Value::Undefined)
            .map(|v| text(&v.value))
            .transpose()
    };
    let required = |index| txt(index)?.ok_or(RunFault::InvalidValue);
    let n = |index: usize| {
        args.get(index)
            .filter(|v| *v.value != Value::Undefined)
            .map(|v| as_number(&v.value))
            .transpose()
    };
    let index = || n(1).map(|n| n.unwrap_or(0.0));
    match op {
        "length" => source.length(fuel).map(|n| number(n as f64)),
        "less" | "greater" => source.compare(required(1)?, fuel).map(|order| {
            Value::Bool(if op == "less" {
                order.is_lt()
            } else {
                order.is_gt()
            })
        }),
        "compare" => source
            .compare(required(1)?, fuel)
            .map(|o| Value::Int(o as i64)),
        "index" | "at" => {
            let value = if op == "at" {
                source.at(index()?, fuel)
            } else {
                source.index(index()?, fuel)
            };
            value.map(|text| text.map_or(Value::Undefined, Value::Text))
        }
        "charAt" => source.char_at(index()?, fuel).map(Value::Text),
        "charCodeAt" => source
            .char_code_at(index()?, fuel)
            .map(|value| number(value.map_or(f64::NAN, f64::from))),
        "codePointAt" => source
            .code_point_at(index()?, fuel)
            .map(|value| value.map_or(Value::Undefined, |n| number(f64::from(n)))),
        "slice" => source.slice(index()?, n(2)?, fuel).map(Value::Text),
        "substring" => source.substring(index()?, n(2)?, fuel).map(Value::Text),
        "indexOf" | "includes" => source
            .index_of(required(1)?, n(2)?.unwrap_or(0.0), fuel)
            .map(|value| {
                if op == "includes" {
                    Value::Bool(value.is_some())
                } else {
                    number(value.map_or(-1.0, |n| n as f64))
                }
            }),
        "lastIndexOf" => source
            .last_index_of(required(1)?, n(2)?, fuel)
            .map(|value| number(value.map_or(-1.0, |n| n as f64))),
        "startsWith" => source
            .starts_with(required(1)?, n(2)?.unwrap_or(0.0), fuel)
            .map(Value::Bool),
        "endsWith" => source.ends_with(required(1)?, n(2)?, fuel).map(Value::Bool),
        "concat" => {
            let parts = args
                .iter()
                .map(|argument| text(&argument.value))
                .collect::<Result<Vec<_>, _>>()?;
            Text::join(&parts, fuel).map(Value::Text)
        }
        "repeat" => source.repeat(index()?, fuel).map(Value::Text),
        "padStart" | "padEnd" => source
            .pad(index()?, txt(2)?, op == "padStart", fuel)
            .map(Value::Text),
        "split" => source
            .split(
                txt(1)?,
                n(2)?.map(|n| n.trunc().rem_euclid(4_294_967_296.0) as u32),
                fuel,
            )
            .map(|texts| {
                Value::Array(
                    texts
                        .into_iter()
                        .map(|text| Datum::new(Value::Text(text), label.clone()))
                        .collect(),
                )
            }),
        "characters" => source.characters(fuel).map(|texts| {
            Value::Array(
                texts
                    .into_iter()
                    .map(|text| Datum::new(Value::Text(text), label.clone()))
                    .collect(),
            )
        }),
        "replace" | "replaceAll" => source
            .replace(required(1)?, required(2)?, op == "replaceAll", fuel)
            .map(Value::Text),
        "toUpperCase" | "toLowerCase" => source.case(op == "toUpperCase", fuel).map(Value::Text),
        "trim" | "trimStart" | "trimEnd" => source
            .trim(op != "trimEnd", op != "trimStart", fuel)
            .map(Value::Text),
        "normalize" => {
            return from_data(
                collections::run_text(
                    op,
                    args.iter().map(to_data).collect::<Result<_, _>>()?,
                    fuel,
                )
                .map_err(library_fault)?,
                label,
            );
        }
        _ => return Err(RunFault::UnknownLibraryOperation),
    }
    .map_err(fault)
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::LabelDictionary;

    #[test]
    fn a_match_has_numbered_parts_and_a_tag_for_null() {
        let public = LabelDictionary::new().public();
        let datum = |value| Datum::new(value, public.clone());
        let text = |text: &str| datum(Value::Text(text.into()));
        let find = |op, input: &str, global| {
            let regex = Constant::Regex {
                source: "(?<first>a)?(?<input>b)".into(),
                global,
                ignore_case: false,
                multiline: false,
                dot_all: false,
                unicode: false,
            };
            let fuel = &mut Fuel::new(65536);
            let run = LibraryOp::RegExp(op);
            datum(
                run.run(&[text(input)], Some(&regex), &public, fuel)
                    .unwrap(),
            )
        };
        let absent = datum(Value::Undefined);
        let texts = Value::Array(vec![text("b"), absent.clone(), text("b")]);
        let groups = Value::Record([(0, absent), (1, text("b"))].into());
        let parts = [datum(texts), datum(number(1.)), text("xb"), datum(groups)];
        let found = datum(Value::Record((0..).zip(parts).collect()));
        let nullable = |tag, payload| datum(Value::Union { tag, payload });
        for op in ["exec", "match"] {
            assert_eq!(find(op, "xb", false), nullable(1, found.clone()));
            assert_eq!(find(op, "x", false), nullable(0, datum(Value::Null)));
        }
        let texts = datum(Value::Array(vec![text("b")]));
        assert_eq!(find("match", "xb", true), nullable(1, texts));
        assert_eq!(
            find("matchAll", "xb", true),
            datum(Value::Array(vec![found]))
        );
        assert_eq!(find("search", "xb", false), datum(number(1.)));
    }
}
