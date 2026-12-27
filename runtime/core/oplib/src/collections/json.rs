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

/// Says which values of a document are read as text. A form is a place in the
/// type that the document is read as.
pub trait Forms {
    /// Whether a value of this form is read as text.
    fn is_text(&self, form: u32) -> bool;
    /// The form of an array's element.
    fn element(&self, form: u32, index: usize) -> Option<u32>;
    /// The form of an object's field.
    fn field(&self, form: u32, name: &[u16], fuel: &mut Fuel) -> Result<Option<u32>>;
}

/// A parsed document. JSON has no integer type, so an `Int` in `data` is the
/// index in `texts` of a value that is read as text. The text is the one that
/// [`canonical_json`] writes for the value.
pub struct Document {
    pub data: Data,
    pub texts: Vec<Vec<u16>>,
}

/// Parses ECMAScript JSON. A failure carries the number of code units read
/// before parsing stopped.
pub fn read_json(units: &[u16], fuel: &mut Fuel) -> std::result::Result<Data, (Error, usize)> {
    Ok(read_json_as(units, None, fuel)?.data)
}

/// Parses ECMAScript JSON as [`read_json`] does, and gives the values that
/// `forms` names as text. `forms` comes with the form of the whole document.
pub fn read_json_as(
    units: &[u16],
    forms: Option<(&dyn Forms, u32)>,
    fuel: &mut Fuel,
) -> std::result::Result<Document, (Error, usize)> {
    let mut parser = Parser {
        length: units.len(),
        rest: units,
        fuel,
        output_bytes: 0,
        forms: forms.map(|(forms, _)| forms),
        texts: vec![],
    };
    match parser.document(forms.map(|(_, form)| form)) {
        Ok(data) => Ok(Document {
            data,
            texts: parser.texts,
        }),
        Err(error) => Err((error, parser.read())),
    }
}

/// Writes JSON as `JSON.stringify` does. An absent element is written as
/// `null`, and an absent field is left out.
pub fn stringify_json(value: Data, fuel: &mut Fuel) -> Result<Vec<u16>> {
    let mut output = Vec::new();
    write(value, Names::Created, &mut output, fuel)?;
    Ok(output)
}

/// Writes JSON as [`stringify_json`] does, but with the names of each object
/// in ascending order, so equal values have equal texts.
pub fn canonical_json(value: Data, fuel: &mut Fuel) -> Result<Vec<u16>> {
    let mut output = Vec::new();
    write(value, Names::Ascending, &mut output, fuel)?;
    Ok(output)
}

/// The order of an object's names. Array indexes come first in both.
#[derive(Clone, Copy)]
enum Names {
    Created,
    Ascending,
}

struct Parser<'a> {
    length: usize,
    rest: &'a [u16],
    fuel: &'a mut Fuel,
    output_bytes: usize,
    forms: Option<&'a dyn Forms>,
    texts: Vec<Vec<u16>>,
}

impl<'a> Parser<'a> {
    /// The number of code units read so far.
    fn read(&self) -> usize {
        self.length - self.rest.len()
    }

    fn document(&mut self, form: Option<u32>) -> Result<Data> {
        if self.rest.len() > crate::text::MAX_STRING_UNITS {
            return Err(Fault::Range.into());
        }
        self.fuel.charge(self.rest.len().max(1) as u64)?;
        let value = self.value(0, form)?;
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

    fn value(&mut self, depth: usize, form: Option<u32>) -> Result<Data> {
        if depth > MAX_DEPTH {
            return Err(Fault::Range.into());
        }
        self.reserve(VALUE_HEADER, 8)?;
        if let (Some(forms), Some(form)) = (self.forms, form)
            && forms.is_text(form)
        {
            let mut text = vec![];
            self.rewrite(depth, &mut text)?;
            self.reserve(2 * text.len(), 0)?;
            self.texts.push(text);
            let index = self.texts.len() - 1;
            return Ok(Data::Scalar(ScalarValue::Int(index as i64)));
        }
        match self.next().first().copied() {
            Some(91) => self.array(depth, form),
            Some(123) => self.object(depth, form),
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

    /// Reads a value and writes the text that [`canonical_json`] gives for it.
    /// Only an object is held in parts, because its fields can change places.
    fn rewrite(&mut self, depth: usize, out: &mut Vec<u16>) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Fault::Range.into());
        }
        match self.next().first().copied() {
            Some(91) => {
                let mut count = 0;
                out.push(91);
                self.entries(b']', &mut |parser| {
                    count += 1;
                    elements(count)?;
                    if count > 1 {
                        out.push(44);
                    }
                    parser.rewrite(depth + 1, out)
                })?;
                out.push(93);
            }
            Some(123) => {
                let mut fields = Entries::new();
                self.entries(b'}', &mut |parser| {
                    let key = parser.string()?;
                    parser.colon()?;
                    let mut field = vec![];
                    escape(&mut field, &key);
                    field.push(58);
                    parser.rewrite(depth + 1, &mut field)?;
                    fields.insert(key, field, parser.fuel)
                })?;
                out.push(123);
                for (index, (_, field)) in fields
                    .ordered(Names::Ascending, self.fuel)?
                    .iter()
                    .enumerate()
                {
                    if index > 0 {
                        out.push(44);
                    }
                    self.fuel.charge(field.len() as u64 / 8)?;
                    out.extend_from_slice(field);
                }
                out.push(125);
            }
            Some(34) => {
                let units = self.string()?;
                escape(out, &units);
            }
            Some(116 | 102 | 110 | 45 | 48..=57) => {
                let value = self.value(depth, None)?;
                write(value, Names::Ascending, out, self.fuel)?;
            }
            _ => return Err(Fault::Syntax.into()),
        }
        Ok(())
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

    /// Reads the entries of an array or object after its opening bracket.
    fn entries(&mut self, close: u8, entry: &mut dyn FnMut(&mut Self) -> Result<()>) -> Result<()> {
        self.take()?;
        if self.eat(close) {
            return Ok(());
        }
        loop {
            entry(self)?;
            if self.eat(close) {
                return Ok(());
            }
            if !self.eat(b',') {
                return Err(Fault::Syntax.into());
            }
        }
    }

    fn colon(&mut self) -> Result<()> {
        if self.eat(b':') {
            Ok(())
        } else {
            Err(Fault::Syntax.into())
        }
    }

    fn array(&mut self, depth: usize, form: Option<u32>) -> Result<Data> {
        let mut values = Vec::new();
        self.entries(b']', &mut |parser| {
            elements(values.len() + 1)?;
            let form = parser
                .forms
                .zip(form)
                .and_then(|(forms, form)| forms.element(form, values.len()));
            values.push(parser.value(depth + 1, form)?);
            Ok(())
        })?;
        Ok(Data::Array(values))
    }

    fn object(&mut self, depth: usize, form: Option<u32>) -> Result<Data> {
        let mut fields = Entries::new();
        self.entries(b'}', &mut |parser| {
            let key = parser.string()?;
            parser.colon()?;
            let form = match parser.forms.zip(form) {
                Some((forms, form)) => forms.field(form, &key, parser.fuel)?,
                None => None,
            };
            let value = parser.value(depth + 1, form)?;
            fields.insert(key, value, parser.fuel)
        })?;
        Ok(Data::Record(fields.ordered(Names::Created, self.fuel)?))
    }
}

/// The fields of an object, whose later value for a name replaces the earlier.
struct Entries<T> {
    fields: Vec<(Vec<u16>, T)>,
    positions: Positions<Vec<u16>>,
}

impl<T> Entries<T> {
    fn new() -> Self {
        Self {
            fields: vec![],
            positions: Positions::new(),
        }
    }

    fn insert(&mut self, key: Vec<u16>, value: T, fuel: &mut Fuel) -> Result<()> {
        // The search compares part of the key at each step, and the browser's
        // table moves the keys after a new one.
        let compared = steps(self.fields.len()) * (1 + key.len() as u64 / 8);
        fuel.charge(compared + self.fields.len() as u64 / 16)?;
        if let Some(&index) = self.positions.get(&key) {
            self.fields[index].1 = value;
        } else {
            elements(self.fields.len() + 1)?;
            self.positions.insert(key.clone(), self.fields.len());
            self.fields.push((key, value));
        }
        Ok(())
    }

    fn ordered(mut self, names: Names, fuel: &mut Fuel) -> Result<Vec<(Vec<u16>, T)>> {
        order(&mut self.fields, names, fuel)?;
        Ok(self.fields)
    }
}

/// The comparisons that a sorted table of this length needs for one key.
pub fn steps(length: usize) -> u64 {
    1 + u64::from(usize::BITS - length.leading_zeros())
}

fn order<T>(fields: &mut [(Vec<u16>, T)], names: Names, fuel: &mut Fuel) -> Result<()> {
    let compared = match names {
        Names::Created => fields.len(),
        Names::Ascending => fields.iter().map(|(name, _)| 1 + name.len() / 8).sum(),
    };
    fuel.charge(compared as u64 * steps(fields.len()))?;
    match names {
        Names::Created => record::order(fields),
        Names::Ascending => super::stable_sort_by(fields, |(a, _), (b, _)| {
            let index = |name| record::array_index(name).unwrap_or(u32::MAX);
            let indexes = index(a).cmp(&index(b));
            indexes.then_with(|| code_points(a).cmp(code_points(b)))
        }),
    }
    Ok(())
}

/// Two names compare by these as two `Text`s do.
fn code_points(name: &[u16]) -> impl Iterator<Item = u32> + '_ {
    char::decode_utf16(name.iter().copied())
        .map(|point| point.map_or_else(|unit| unit.unpaired_surrogate().into(), u32::from))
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
    let start = out.len();
    escape(out, units);
    let bytes = (out.len() - start) * 2;
    bytes_add(start * 2, bytes)?;
    Ok(fuel.charge(bytes as u64)?)
}

/// Writes a string of JSON. An unpaired surrogate becomes an escape.
fn escape(out: &mut Vec<u16>, units: &[u16]) {
    const HEX: &[u8] = b"0123456789abcdef";
    out.push(34);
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
                out.push(unit);
                out.extend(units.next());
                continue;
            }
            0..=31 | 0xd800..=0xdfff => {
                let digit = |shift| u16::from(HEX[usize::from((unit >> shift) & 15_u16)]);
                out.extend([92, 117, digit(12), digit(8), digit(4), digit(0)]);
                continue;
            }
            unit => {
                out.push(unit);
                continue;
            }
        };
        out.extend(escape.bytes().map(u16::from));
    }
    out.push(34);
}

fn write(value: Data, names: Names, out: &mut Vec<u16>, fuel: &mut Fuel) -> Result<()> {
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
                write(value, names, out, fuel)?;
            }
            ascii(out, "]", fuel)
        }
        Data::Record(mut fields) => {
            order(&mut fields, names, fuel)?;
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
                write(value, names, out, fuel)?;
            }
            ascii(out, "}", fuel)
        }
    }
}
