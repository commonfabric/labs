//! JSON syntax and typed boundary validation for inert local data.

use crate::{Fault, Fuel, numeric, text::Text, value::ScalarValue};

use super::{
    Data, Error, MAX_DEPTH, Positions, Result, UNDEFINED, VALUE_HEADER, boolean, bytes_add,
    elements, record, text,
};

pub(super) fn run(op: &str, args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let [value]: [Data; 1] = args.try_into().map_err(|_| Error::InvalidOperands)?;
    match op {
        "parse number array" => parse_json(text(&value)?, fuel, |value, fuel| {
            let Data::Array(values) = value else {
                return Ok(false);
            };
            fuel.charge(values.len() as u64)?;
            Ok(values
                .iter()
                .all(|value| matches!(value, Data::Scalar(ScalarValue::Number(_)))))
        }),
        "stringify" if value == UNDEFINED => Ok(UNDEFINED),
        "stringify" => Ok(Data::Scalar(ScalarValue::String(stringify_json(
            value, fuel,
        )?))),
        _ => Err(Error::UnknownOperation),
    }
}

/// Parses ECMAScript JSON and checks the result against a caller's declared
/// boundary type. The validator uses the same fuel budget.
pub fn parse_json(
    units: &[u16],
    fuel: &mut Fuel,
    validate: impl FnOnce(&Data, &mut Fuel) -> Result<bool>,
) -> Result<Data> {
    let value = read_json(units, fuel).map_err(|(error, _)| error)?;
    if !validate(&value, fuel)? {
        return Err(Fault::Syntax.into());
    }
    Ok(value)
}

/// Parses ECMAScript JSON. A failure carries the number of code units read
/// before parsing stopped.
pub fn read_json(units: &[u16], fuel: &mut Fuel) -> std::result::Result<Data, (Error, usize)> {
    let mut parser = Parser {
        rest: units,
        fuel,
        output_bytes: 0,
    };
    parser
        .document()
        .map_err(|error| (error, units.len() - parser.rest.len()))
}

/// Writes JSON as `JSON.stringify` does. An absent element is written as
/// `null`, and an absent field is left out.
pub fn stringify_json(value: Data, fuel: &mut Fuel) -> Result<Vec<u16>> {
    let mut output = Vec::new();
    write(value, &mut output, fuel)?;
    Ok(output)
}

struct Parser<'a> {
    rest: &'a [u16],
    fuel: &'a mut Fuel,
    output_bytes: usize,
}

impl Parser<'_> {
    fn document(&mut self) -> Result<Data> {
        if self.rest.len() > crate::text::MAX_STRING_UNITS {
            return Err(Fault::Range.into());
        }
        self.fuel.charge(self.rest.len().max(1) as u64)?;
        let value = self.value(0)?;
        if !self.next().is_empty() {
            return Err(Fault::Syntax.into());
        }
        Ok(value)
    }

    fn next(&mut self) -> &[u16] {
        let whitespace = self
            .rest
            .iter()
            .take_while(|unit| matches!(unit, 9 | 10 | 13 | 32))
            .count();
        self.rest = &self.rest[whitespace..];
        self.rest
    }

    fn eat(&mut self, unit: u8) -> bool {
        if self.next().first() != Some(&u16::from(unit)) {
            return false;
        }
        self.rest = &self.rest[1..];
        true
    }

    fn reserve(&mut self, bytes: usize, work: u64) -> Result<()> {
        self.output_bytes = bytes_add(self.output_bytes, bytes)?;
        Ok(self.fuel.charge(work)?)
    }

    fn value(&mut self, depth: usize) -> Result<Data> {
        if depth > MAX_DEPTH {
            return Err(Fault::Range.into());
        }
        self.reserve(VALUE_HEADER, 8)?;
        match self.next().first().copied() {
            Some(91) => self.array(depth),
            Some(123) => self.object(depth),
            Some(34) => self
                .string()
                .map(|units| Data::Scalar(ScalarValue::String(units))),
            Some(116) => self.keyword(b"true", boolean(true)),
            Some(102) => self.keyword(b"false", boolean(false)),
            Some(110) => self.keyword(b"null", Data::Null),
            Some(45 | 48..=57) => self.number(),
            _ => Err(Fault::Syntax.into()),
        }
    }

    fn keyword(&mut self, literal: &[u8], value: Data) -> Result<Data> {
        for byte in literal {
            if self.take()? != u16::from(*byte) {
                return Err(Fault::Syntax.into());
            }
        }
        Ok(value)
    }

    fn take(&mut self) -> Result<u16> {
        let (&unit, rest) = self.rest.split_first().ok_or(Fault::Syntax)?;
        self.rest = rest;
        Ok(unit)
    }

    fn string(&mut self) -> Result<Vec<u16>> {
        if !self.eat(b'"') {
            return Err(Fault::Syntax.into());
        }
        let mut output = Vec::new();
        loop {
            let unit = match self.take()? {
                34 => return Ok(output),
                92 => match self.take()? {
                    unit @ (34 | 47 | 92) => unit,
                    98 => 8,
                    102 => 12,
                    110 => 10,
                    114 => 13,
                    116 => 9,
                    117 => {
                        let mut hex = 0;
                        for _ in 0..4 {
                            let digit = char::from_u32(self.take()?.into())
                                .and_then(|c| c.to_digit(16))
                                .ok_or(Fault::Syntax)?;
                            hex = (hex << 4) | digit as u16;
                        }
                        hex
                    }
                    _ => return Err(Fault::Syntax.into()),
                },
                0..=31 => return Err(Fault::Syntax.into()),
                unit => unit,
            };
            // The charge for the document covers one copy of its text.
            self.reserve(2, 0)?;
            output.push(unit);
        }
    }

    fn number(&mut self) -> Result<Data> {
        let start = self.rest;
        self.rest = self.rest.strip_prefix(&[45]).unwrap_or(self.rest);
        if let Some(tail) = self.rest.strip_prefix(&[48]) {
            self.rest = tail;
        } else {
            self.digits()?;
        }
        if let Some(tail) = self.rest.strip_prefix(&[46]) {
            self.rest = tail;
            self.digits()?;
        }
        if let [69 | 101, tail @ ..] = self.rest {
            self.rest = match tail {
                [43 | 45, after_sign @ ..] => after_sign,
                _ => tail,
            };
            self.digits()?;
        }
        let units = &start[..start.len() - self.rest.len()];
        self.fuel.charge(units.len() as u64)?;
        Ok(Data::number(numeric::number_from_text(
            &Text::from_utf16(units),
            self.fuel,
        )?))
    }

    fn digits(&mut self) -> Result<()> {
        let count = self
            .rest
            .iter()
            .take_while(|unit| matches!(unit, 48..=57))
            .count();
        if count == 0 {
            return Err(Fault::Syntax.into());
        }
        self.rest = &self.rest[count..];
        Ok(())
    }

    fn array(&mut self, depth: usize) -> Result<Data> {
        self.take()?;
        let mut values = Vec::new();
        if !self.eat(b']') {
            loop {
                elements(values.len() + 1)?;
                values.push(self.value(depth + 1)?);
                if self.eat(b']') {
                    break;
                }
                if !self.eat(b',') {
                    return Err(Fault::Syntax.into());
                }
            }
        }
        Ok(Data::Array(values))
    }

    fn object(&mut self, depth: usize) -> Result<Data> {
        self.take()?;
        let mut fields: Vec<(Vec<u16>, Data)> = Vec::new();
        let mut positions = Positions::new();
        if !self.eat(b'}') {
            loop {
                let key = self.string()?;
                if !self.eat(b':') {
                    return Err(Fault::Syntax.into());
                }
                let value = self.value(depth + 1)?;
                // The search compares part of the key at each step, and the
                // browser's table moves the keys after a new one.
                let compared = steps(fields.len()) * (1 + key.len() as u64 / 8);
                self.fuel.charge(compared + fields.len() as u64 / 16)?;
                if let Some(&index) = positions.get(&key) {
                    let field: &mut (Vec<u16>, Data) = &mut fields[index];
                    field.1 = value;
                } else {
                    elements(fields.len() + 1)?;
                    positions.insert(key.clone(), fields.len());
                    fields.push((key, value));
                }
                if self.eat(b'}') {
                    break;
                }
                if !self.eat(b',') {
                    return Err(Fault::Syntax.into());
                }
            }
        }
        order(&mut fields, self.fuel)?;
        Ok(Data::Record(fields))
    }
}

/// The comparisons that a sorted table of this length needs for one key.
pub fn steps(length: usize) -> u64 {
    1 + u64::from(usize::BITS - length.leading_zeros())
}

fn order(fields: &mut Vec<(Vec<u16>, Data)>, fuel: &mut Fuel) -> Result<()> {
    fuel.charge(fields.len() as u64 * steps(fields.len()))?;
    record::order(fields);
    Ok(())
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
        Data::Scalar(ScalarValue::Int(_)) | Data::Bytes(_) => Err(Error::InvalidOperands),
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
            order(&mut fields, fuel)?;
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
