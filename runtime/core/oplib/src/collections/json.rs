//! JSON for dense number arrays and inert local data without host callbacks.

use crate::{Fault, Fuel, numeric, text::Text, value::ScalarValue};

use super::{Data, Error, Result, UNDEFINED, bytes_add, elements, record, text};

pub(super) fn run(op: &str, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let [value]: [Data; 1] = args.try_into().map_err(|_| Error::InvalidOperands)?;
    match op {
        "parse number array" => parse(text(&value)?, fuel),
        "stringify" if value == UNDEFINED => Ok(UNDEFINED),
        "stringify" => {
            let mut output = Vec::new();
            write(value, &mut output, fuel)?;
            Ok(Data::Scalar(ScalarValue::String(output)))
        }
        _ => Err(Error::UnknownOperation),
    }
}

fn trim(value: &str) -> &str {
    value.trim_matches([' ', '\t', '\r', '\n'])
}

fn parse(units: &[u16], fuel: &mut Fuel) -> Result<Data> {
    let text = String::from_utf16(units).map_err(|_| Fault::Syntax)?;
    let body = trim(&text)
        .strip_prefix('[')
        .and_then(|array| array.strip_suffix(']'))
        .ok_or(Fault::Syntax)?;
    let mut values = Vec::new();
    if !trim(body).is_empty() {
        for token in body.split(',') {
            elements(values.len() + 1)?;
            let token = trim(token);
            if !is_json_number(token.as_bytes()) {
                return Err(Fault::Syntax.into());
            }
            values.push(Data::number(numeric::number_from_text(
                &Text::from(token),
                fuel,
            )?));
        }
    }
    Ok(Data::Array(values))
}

fn is_json_number(bytes: &[u8]) -> bool {
    fn digits(mut bytes: &[u8]) -> Option<&[u8]> {
        if !bytes.first().is_some_and(u8::is_ascii_digit) {
            return None;
        }
        while bytes.first().is_some_and(u8::is_ascii_digit) {
            bytes = &bytes[1..];
        }
        Some(bytes)
    }

    let bytes = bytes.strip_prefix(b"-").unwrap_or(bytes);
    let mut rest = if let Some(rest) = bytes.strip_prefix(b"0") {
        rest
    } else if let Some(rest) = digits(bytes) {
        rest
    } else {
        return false;
    };
    if let Some(fraction) = rest.strip_prefix(b".") {
        let Some(next) = digits(fraction) else {
            return false;
        };
        rest = next;
    }
    if let [b'e' | b'E', exponent @ ..] = rest {
        let exponent = match exponent {
            [b'+' | b'-', rest @ ..] => rest,
            other => other,
        };
        let Some(next) = digits(exponent) else {
            return false;
        };
        rest = next;
    }
    rest.is_empty()
}

fn append(out: &mut Vec<u16>, part: &[u16], fuel: &mut Fuel) -> Result<()> {
    bytes_add(out.len() * 2, part.len() * 2)?;
    fuel.charge((part.len() * 2).max(1) as u64)?;
    out.extend_from_slice(part);
    Ok(())
}

fn ascii(out: &mut Vec<u16>, value: &str, fuel: &mut Fuel) -> Result<()> {
    bytes_add(out.len() * 2, value.len() * 2)?;
    fuel.charge((value.len() * 2).max(1) as u64)?;
    out.extend(value.bytes().map(u16::from));
    Ok(())
}

fn quote(out: &mut Vec<u16>, units: &[u16], fuel: &mut Fuel) -> Result<()> {
    const HEX: &[u8] = b"0123456789abcdef";
    ascii(out, "\"", fuel)?;
    let mut units = units.iter().copied().peekable();
    while let Some(unit) = units.next() {
        let escape = match unit {
            8 => "\\b",
            9 => "\\t",
            10 => "\\n",
            12 => "\\f",
            13 => "\\r",
            34 => "\\\"",
            92 => "\\\\",
            0xd800..=0xdbff if units.peek().is_some_and(|u| (0xdc00..=0xdfff).contains(u)) => {
                append(out, &[unit, units.next().unwrap()], fuel)?;
                continue;
            }
            0..=31 | 0xd800..=0xdfff => {
                let digit = |shift| u16::from(HEX[usize::from((unit >> shift) & 15_u16)]);
                append(
                    out,
                    &[92, 117, digit(12), digit(8), digit(4), digit(0)],
                    fuel,
                )?;
                continue;
            }
            unit => {
                append(out, &[unit], fuel)?;
                continue;
            }
        };
        ascii(out, escape, fuel)?;
    }
    ascii(out, "\"", fuel)
}

fn write(value: Data, out: &mut Vec<u16>, fuel: &mut Fuel) -> Result<()> {
    match value {
        Data::Null | UNDEFINED => ascii(out, "null", fuel),
        Data::Scalar(ScalarValue::Bool(value)) => {
            ascii(out, if value { "true" } else { "false" }, fuel)
        }
        Data::Scalar(ScalarValue::Number(bits)) => {
            let value = f64::from_bits(bits);
            if value.is_finite() {
                let units = numeric::to_decimal(value, fuel)?.to_utf16();
                append(out, &units, fuel)
            } else {
                ascii(out, "null", fuel)
            }
        }
        Data::Scalar(ScalarValue::Int(_)) => Err(Error::InvalidOperands),
        Data::Scalar(ScalarValue::String(units)) => quote(out, &units, fuel),
        Data::Array(values) => {
            ascii(out, "[", fuel)?;
            for (index, value) in values.into_iter().enumerate() {
                if index > 0 {
                    ascii(out, ",", fuel)?;
                }
                write(value, out, fuel)?;
            }
            ascii(out, "]", fuel)
        }
        Data::Record(mut fields) => {
            record::enumerate(&mut fields, fuel)?;
            ascii(out, "{", fuel)?;
            for (index, (key, value)) in fields
                .into_iter()
                .filter(|(_, value)| *value != UNDEFINED)
                .enumerate()
            {
                if index > 0 {
                    ascii(out, ",", fuel)?;
                }
                quote(out, &key, fuel)?;
                ascii(out, ":", fuel)?;
                write(value, out, fuel)?;
            }
            ascii(out, "}", fuel)
        }
    }
}
