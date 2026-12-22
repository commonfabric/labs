//! Converts between JSON text and the values of a type with a JSON shape.

use std::fmt::Write;

use commonfabric_core_oplib::{
    Fault, Fuel,
    collections::{self, Data, Error, MAX_DEPTH, MAX_ELEMENTS, MAX_VALUE_BYTES},
    numeric,
    value::ScalarValue,
};

use super::*;

/// The most alternatives that one message lists.
const MAX_LISTED: usize = 8;

/// The most characters in one message. Its end can be cut, not its place.
const MAX_MESSAGE: usize = 500;

/// The reason that a JSON conversion gave no value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum JsonError {
    /// The run is out of fuel, or the plan does not fit the value.
    Operation(Error),
    /// The text is not JSON of the declared type. The message names the place
    /// and the kinds of value, and never repeats the text.
    Refused(Text),
}

impl From<Error> for JsonError {
    fn from(error: Error) -> Self {
        Self::Operation(error)
    }
}

impl From<Fault> for JsonError {
    fn from(fault: Fault) -> Self {
        Self::Operation(fault.into())
    }
}

type Result<T, E = JsonError> = std::result::Result<T, E>;

impl ExecutablePlan {
    /// Reads JSON text as a value of the type that `shape` describes. An object
    /// may hold fields that the type does not declare. They are not kept.
    pub fn parse_json(&self, shape: ConstantId, text: &Text, fuel: &mut Fuel) -> Result<Literal> {
        let data = collections::read_json(&text.to_utf16(), fuel).map_err(|(error, read)| {
            let problem = match error {
                Error::Fault(Fault::Syntax) => "the text is not valid JSON".into(),
                Error::Fault(Fault::Range) => format!(
                    "the value exceeds a limit of {MAX_ELEMENTS} entries in one array or object, \
                     {MAX_DEPTH} levels of nesting, or {} MiB",
                    MAX_VALUE_BYTES >> 20
                ),
                error => return JsonError::Operation(error),
            };
            refusal("", &format!("{problem} near character {}", read + 1))
        })?;
        Reader {
            plan: self,
            fuel,
            path: vec![],
        }
        .read(shape, data)
    }

    /// Writes a value of the type that `shape` describes as JSON text. The
    /// fields of an object are in ascending order of their names.
    pub fn stringify_json(
        &self,
        shape: ConstantId,
        value: Literal,
        fuel: &mut Fuel,
    ) -> Result<Text, Error> {
        let data = self.json_data(shape, value, fuel)?;
        Ok(Text::from_utf16(&collections::stringify_json(data, fuel)?))
    }

    fn json(&self, id: ConstantId) -> Result<(&TypeDef, &JsonShape), Error> {
        match self.constants.get(id.0 as usize) {
            Some(Constant::Json { ty, shape }) => self
                .types
                .get(ty.0 as usize)
                .map(|ty| (ty, shape))
                .ok_or(Error::InvalidOperands),
            _ => Err(Error::InvalidOperands),
        }
    }

    /// Reports whether a record always has this field, with a literal value.
    fn is_tag(&self, record: &TypeDef, slot: usize, field: &JsonField) -> Result<bool, Error> {
        let TypeDef::Record { fields } = record else {
            return Err(Error::InvalidOperands);
        };
        Ok(
            matches!(self.json(field.shape)?.1, JsonShape::Literals { .. })
                && fields
                    .get(&(slot as u32))
                    .is_some_and(|field| !field.optional),
        )
    }

    fn json_data(&self, id: ConstantId, value: Literal, fuel: &mut Fuel) -> Result<Data, Error> {
        fuel.charge(1)?;
        let (ty, shape) = self.json(id)?;
        Ok(match (shape, value) {
            (JsonShape::Optional { .. }, Literal::None) => collections::UNDEFINED,
            (JsonShape::Optional { value: shape }, Literal::Some { value }) => {
                self.json_data(*shape, *value, fuel)?
            }
            (JsonShape::Optional { value: shape }, value) => self.json_data(*shape, value, fuel)?,
            (JsonShape::Array { element }, Literal::Array { elements }) => Data::Array(
                elements
                    .into_iter()
                    .map(|value| self.json_data(*element, value, fuel))
                    .collect::<Result<_, _>>()?,
            ),
            (JsonShape::Record { fields }, Literal::Record { fields: values }) => Data::Record(
                values
                    .into_iter()
                    .map(|entry| {
                        let field = fields
                            .get(entry.field as usize)
                            .ok_or(Error::InvalidOperands)?;
                        fuel.charge(field.name.index_key().len() as u64)?;
                        Ok((
                            field.name.to_utf16(),
                            self.json_data(field.shape, entry.value, fuel)?,
                        ))
                    })
                    .collect::<Result<_, Error>>()?,
            ),
            (JsonShape::Tuple { elements }, Literal::Record { fields })
                if elements.len() == fields.len() =>
            {
                Data::Array(
                    elements
                        .iter()
                        .zip(fields)
                        .map(|(shape, entry)| self.json_data(*shape, entry.value, fuel))
                        .collect::<Result<_, _>>()?,
                )
            }
            (JsonShape::Union { cases }, Literal::Union { tag, payload }) => {
                let case = cases.get(tag as usize).ok_or(Error::InvalidOperands)?;
                self.json_data(*case, *payload, fuel)?
            }
            (JsonShape::Scalar | JsonShape::Literals { .. }, value) => {
                Data::Scalar(match (ty, value) {
                    (TypeDef::Bool, Literal::Bool { value }) => ScalarValue::Bool(value),
                    (TypeDef::Number, Literal::Number { value }) => {
                        ScalarValue::Number(value.bits())
                    }
                    (TypeDef::String, Literal::String { value }) => {
                        ScalarValue::String(value.to_utf16())
                    }
                    (TypeDef::Enum { cases }, Literal::Enum { tag }) => ScalarValue::String(
                        cases.get(&tag).ok_or(Error::InvalidOperands)?.to_utf16(),
                    ),
                    _ => return Err(Error::InvalidOperands),
                })
            }
            _ => return Err(Error::InvalidOperands),
        })
    }
}

enum Step<'a> {
    Field(&'a Text),
    Element(usize),
}

struct Reader<'a, 'f> {
    plan: &'a ExecutablePlan,
    fuel: &'f mut Fuel,
    path: Vec<Step<'a>>,
}

impl<'a> Reader<'a, '_> {
    fn read(&mut self, id: ConstantId, data: Data) -> Result<Literal> {
        self.fuel.charge(1)?;
        let plan = self.plan;
        let (ty, shape) = plan.json(id)?;
        Ok(match (shape, data) {
            (JsonShape::Optional { value }, data) => Literal::Some {
                value: Box::new(self.read(*value, data)?),
            },
            (JsonShape::Array { element }, Data::Array(items)) => Literal::Array {
                elements: items
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| self.step(Step::Element(index), *element, item))
                    .collect::<Result<_>>()?,
            },
            (JsonShape::Tuple { elements }, Data::Array(items))
                if elements.len() == items.len() =>
            {
                Literal::Record {
                    fields: elements
                        .iter()
                        .zip(items)
                        .enumerate()
                        .map(|(index, (shape, item))| {
                            Ok(LiteralField {
                                field: index as u32,
                                value: self.step(Step::Element(index), *shape, item)?,
                            })
                        })
                        .collect::<Result<_>>()?,
                }
            }
            (JsonShape::Record { fields }, Data::Record(entries)) => {
                let TypeDef::Record { fields: types } = ty else {
                    return Err(Error::InvalidOperands.into());
                };
                Literal::Record {
                    fields: self.fields(fields, types, entries)?,
                }
            }
            (JsonShape::Union { cases }, data) => {
                for (tag, case) in cases.iter().enumerate() {
                    if self.accepts(*case, &data)? {
                        return Ok(Literal::Union {
                            tag: tag as u32,
                            payload: Box::new(self.read(*case, data)?),
                        });
                    }
                }
                return Err(self.mismatch(id, Some(&data)));
            }
            (JsonShape::Scalar | JsonShape::Literals { .. }, Data::Scalar(value)) => {
                match self.scalar(ty, shape, &value)? {
                    Some(value) => value,
                    None => return Err(self.mismatch(id, Some(&Data::Scalar(value)))),
                }
            }
            (_, data) => return Err(self.mismatch(id, Some(&data))),
        })
    }

    fn step(&mut self, step: Step<'a>, shape: ConstantId, data: Data) -> Result<Literal> {
        self.path.push(step);
        let value = self.read(shape, data)?;
        self.path.pop();
        Ok(value)
    }

    fn fields(
        &mut self,
        fields: &'a [JsonField],
        types: &PlanTable<u32, FieldType>,
        entries: Vec<(Vec<u16>, Data)>,
    ) -> Result<Vec<LiteralField>> {
        self.fuel.charge(fields.len() as u64)?;
        let mut found: Vec<Option<Data>> = fields.iter().map(|_| None).collect();
        for (name, data) in entries {
            // A binary search compares the name with one field per bit.
            let comparisons = 1 + u64::from(usize::BITS - fields.len().leading_zeros());
            self.fuel.charge((1 + name.len() as u64) * comparisons)?;
            let name = Text::from_utf16(&name);
            if let Ok(slot) = fields.binary_search_by(|field| field.name.cmp(&name)) {
                found[slot] = Some(data);
            }
        }
        let mut values = Vec::with_capacity(fields.len());
        for (slot, (field, data)) in fields.iter().zip(found).enumerate() {
            let slot = slot as u32;
            if let Some(data) = data {
                values.push(LiteralField {
                    field: slot,
                    value: self.step(Step::Field(&field.name), field.shape, data)?,
                });
            } else if !types.get(&slot).is_some_and(|field| field.optional) {
                self.path.push(Step::Field(&field.name));
                return Err(self.mismatch(field.shape, None));
            }
        }
        Ok(values)
    }

    /// Decides a union case without a full read. A record case accepts an
    /// object that has each of its required literal fields, such as its tag.
    fn accepts(&mut self, id: ConstantId, data: &Data) -> Result<bool> {
        self.fuel.charge(1)?;
        let plan = self.plan;
        let (ty, shape) = plan.json(id)?;
        Ok(match (shape, data) {
            (JsonShape::Record { fields }, Data::Record(entries)) => {
                for (slot, field) in fields.iter().enumerate() {
                    if !plan.is_tag(ty, slot, field)? {
                        continue;
                    }
                    self.fuel.charge(entries.len() as u64)?;
                    let name = field.name.to_utf16();
                    let Some((_, value)) = entries.iter().find(|(key, _)| *key == name) else {
                        return Ok(false);
                    };
                    if !self.accepts(field.shape, value)? {
                        return Ok(false);
                    }
                }
                true
            }
            (JsonShape::Array { .. } | JsonShape::Tuple { .. }, Data::Array(_)) => true,
            (JsonShape::Scalar | JsonShape::Literals { .. }, Data::Scalar(value)) => {
                self.scalar(ty, shape, value)?.is_some()
            }
            _ => false,
        })
    }

    fn scalar(
        &mut self,
        ty: &TypeDef,
        shape: &JsonShape,
        value: &ScalarValue,
    ) -> Result<Option<Literal>> {
        let value = match (ty, value) {
            (TypeDef::Bool, ScalarValue::Bool(value)) => Literal::Bool { value: *value },
            (TypeDef::Number, ScalarValue::Number(bits)) => Literal::Number {
                value: Number::new(f64::from_bits(*bits)),
            },
            (TypeDef::String, ScalarValue::String(units)) => Literal::String {
                value: Text::from_utf16(units),
            },
            (TypeDef::Enum { cases }, ScalarValue::String(units)) => {
                self.fuel.charge(cases.len() as u64)?;
                let name = Text::from_utf16(units);
                let tag = cases.iter().find(|(_, case)| **case == name);
                return Ok(tag.map(|(&tag, _)| Literal::Enum { tag }));
            }
            _ => return Ok(None),
        };
        if let JsonShape::Literals { values } = shape {
            self.fuel.charge(values.len() as u64)?;
            if !values.iter().any(|literal| same(literal, &value)) {
                return Ok(None);
            }
        }
        Ok(Some(value))
    }

    fn mismatch(&self, id: ConstantId, found: Option<&Data>) -> JsonError {
        let mut place = String::new();
        for step in &self.path {
            match step {
                Step::Element(index) => write!(place, "[{index}]"),
                Step::Field(name) => {
                    let dot = if place.is_empty() { "" } else { "." };
                    let quoted = quoted(name);
                    let name = &quoted[1..quoted.len() - 1];
                    if name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                        write!(place, "{dot}{name}")
                    } else {
                        write!(place, "[{quoted}]")
                    }
                }
            }
            .expect("writing to a string succeeds");
        }
        if !place.is_empty() {
            place.insert_str(0, " at ");
        }
        let expected = match self.expected(id) {
            Ok(expected) => expected,
            Err(error) => return error.into(),
        };
        let same_kind = found.is_some_and(|data| self.kind(id) == Some(kind(data)));
        let found = match found.map(kind) {
            None => "nothing".into(),
            Some(kind) if same_kind => format!("another {kind}"),
            Some("null") => "null".into(),
            Some(kind @ ("array" | "object")) => format!("an {kind}"),
            Some(kind) => format!("a {kind}"),
        };
        refusal(&place, &format!("expected {expected}, found {found}"))
    }

    /// Returns the JSON kind when every value of the shape has it.
    fn kind(&self, id: ConstantId) -> Option<&'static str> {
        let (ty, shape) = self.plan.json(id).ok()?;
        Some(match shape {
            JsonShape::Array { .. } | JsonShape::Tuple { .. } => "array",
            JsonShape::Record { .. } => "object",
            JsonShape::Optional { value } => return self.kind(*value),
            JsonShape::Union { cases } => {
                let first = self.kind(*cases.first()?)?;
                return cases
                    .iter()
                    .all(|case| self.kind(*case) == Some(first))
                    .then_some(first);
            }
            JsonShape::Scalar | JsonShape::Literals { .. } => match ty {
                TypeDef::Bool => "boolean",
                TypeDef::Number => "number",
                _ => "string",
            },
        })
    }

    /// Names a union case by what tells it from the others.
    fn expected_case(&self, id: ConstantId) -> Result<String, Error> {
        let mut text = self.expected(id)?;
        let (ty, shape) = self.plan.json(id)?;
        if let JsonShape::Record { fields } = shape {
            let mut join = " with";
            for (slot, field) in fields.iter().enumerate() {
                if self.plan.is_tag(ty, slot, field)? {
                    let name = quoted(&field.name);
                    write!(text, "{join} {name} set to {}", self.expected(field.shape)?)
                        .expect("writing to a string succeeds");
                    join = " and";
                }
            }
        }
        Ok(text)
    }

    fn expected(&self, id: ConstantId) -> Result<String, Error> {
        let (ty, shape) = self.plan.json(id)?;
        Ok(match shape {
            JsonShape::Array { .. } => "an array".into(),
            JsonShape::Tuple { elements } => format!("an array of length {}", elements.len()),
            JsonShape::Optional { value } => self.expected(*value)?,
            JsonShape::Record { .. } => "an object".into(),
            JsonShape::Union { cases } => alternatives(
                cases
                    .iter()
                    .map(|case| self.expected_case(*case))
                    .collect::<Result<_, _>>()?,
            ),
            JsonShape::Literals { values } => alternatives(
                values
                    .iter()
                    .map(|value| {
                        Ok(match value {
                            Literal::Bool { value } => value.to_string(),
                            Literal::Number { value } => {
                                let value = f64::from_bits(value.bits());
                                plain(&numeric::to_decimal(value, &mut Fuel::new(4096))?)
                            }
                            Literal::String { value } => quoted(value),
                            _ => return Err(Error::InvalidOperands),
                        })
                    })
                    .collect::<Result<_, Error>>()?,
            ),
            JsonShape::Scalar => match ty {
                TypeDef::Bool => "a boolean".into(),
                TypeDef::Number => "a number".into(),
                TypeDef::Enum { cases } => alternatives(cases.values().map(quoted).collect()),
                _ => "a string".into(),
            },
        })
    }
}

fn refusal(place: &str, problem: &str) -> JsonError {
    let message: String = format!("JSON.parse{place}: {problem}")
        .chars()
        .take(MAX_MESSAGE)
        .collect();
    JsonError::Refused(message.as_str().into())
}

fn plain(text: &Text) -> String {
    String::from_utf16_lossy(&text.to_utf16())
}

fn quoted(text: &Text) -> String {
    format!("\"{}\"", plain(text))
}

fn alternatives(mut names: Vec<String>) -> String {
    if names.len() > MAX_LISTED {
        let rest = names.len() - MAX_LISTED;
        names.truncate(MAX_LISTED);
        names.push(format!("{rest} more"));
    }
    names.join(" or ")
}

fn same(left: &Literal, right: &Literal) -> bool {
    match (left, right) {
        (Literal::Number { value: left }, Literal::Number { value: right }) => {
            f64::from_bits(left.bits()) == f64::from_bits(right.bits())
        }
        _ => left == right,
    }
}

fn kind(data: &Data) -> &'static str {
    match data {
        Data::Null => "null",
        Data::Array(_) => "array",
        Data::Record(_) => "object",
        Data::Scalar(ScalarValue::Bool(_)) => "boolean",
        Data::Scalar(ScalarValue::Number(_)) => "number",
        Data::Scalar(_) => "string",
    }
}
