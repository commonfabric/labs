//! Converts between JSON text and the values of a type with a JSON shape.

use std::collections::BTreeMap;

use commonfabric_core_oplib::{
    Fault, Fuel,
    collections::{self, Data, Error, Forms, MAX_DEPTH, MAX_ELEMENTS, MAX_VALUE_BYTES, steps},
    numeric,
    text::MAX_STRING_UNITS,
    value::ScalarValue,
};

use super::*;

/// The most alternatives that one message lists.
const MAX_LISTED: usize = 8;

/// The most characters in one message.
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
        self.read_json("JSON.parse", shape, &text.to_utf16(), fuel)
    }

    /// Reads a value of type `unknown`, which holds its JSON text.
    pub fn decode_json(&self, shape: ConstantId, item: &Bytes, fuel: &mut Fuel) -> Result<Literal> {
        self.read_json("decode", shape, &units(item)?, fuel)
    }

    /// Reads JSON for the function `name`, which the message of a refusal names.
    fn read_json(
        &self,
        name: &str,
        shape: ConstantId,
        units: &[u16],
        fuel: &mut Fuel,
    ) -> Result<Literal> {
        let text_places = TextPlaces { plan: self };
        let holds = text_places.held_by(shape, &mut BTreeMap::new(), fuel)?;
        let forms = holds.then_some((&text_places as &dyn Forms, shape.0));
        let read = collections::read_json_as(units, forms, fuel).map_err(|(error, read)| {
            let problem = match error {
                Error::Fault(Fault::Syntax) => "the text is not valid JSON".into(),
                Error::Fault(Fault::Range) => format!(
                    "the value exceeds a limit of {MAX_STRING_UNITS} characters, {MAX_ELEMENTS} \
                     entries in one array or object, {MAX_DEPTH} levels of nesting, or {} MiB",
                    MAX_VALUE_BYTES >> 20
                ),
                error => return JsonError::Operation(error),
            };
            let mut message = Message::new(name);
            message.push(&format!(": {problem} near "));
            message.push(&match read {
                read if read < units.len() => format!("character {}", read + 1),
                _ => "the end".into(),
            });
            JsonError::Refused(message.text.as_str().into())
        })?;
        Reader {
            name,
            plan: self,
            fuel,
            path: vec![],
            texts: read.texts,
        }
        .read(shape, read.data)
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

    /// Returns the shape of the field that tells one case of a tagged union
    /// from the others.
    fn tag(
        &self,
        case: ConstantId,
        name: &Text,
        fuel: &mut Fuel,
    ) -> Result<(&TypeDef, &JsonShape), Error> {
        let JsonShape::Record { fields } = self.json(case)?.1 else {
            return Err(Error::InvalidOperands);
        };
        fuel.charge(steps(fields.len()) * (1 + name.index_key().len() as u64 / 8))?;
        let slot = fields
            .binary_search_by(|field| field.name.cmp(name))
            .map_err(|_| Error::InvalidOperands)?;
        self.json(fields[slot].shape)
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
            (JsonShape::Tuple { elements }, Literal::Record { fields }) => {
                // An absent element leaves out its slot. JSON keeps the place.
                let mut fields = fields.into_iter().peekable();
                let items = elements
                    .iter()
                    .zip(0..)
                    .map(
                        |(shape, slot)| match fields.next_if(|entry| entry.field == slot) {
                            Some(entry) => self.json_data(*shape, entry.value, fuel),
                            None => Ok(collections::UNDEFINED),
                        },
                    )
                    .collect::<Result<_, _>>()?;
                if fields.next().is_some() {
                    return Err(Error::InvalidOperands);
                }
                Data::Array(items)
            }
            (
                JsonShape::Union { cases } | JsonShape::Tagged { cases, .. },
                Literal::Union { tag, payload },
            ) => {
                let case = cases.get(tag as usize).ok_or(Error::InvalidOperands)?;
                self.json_data(*case, *payload, fuel)?
            }
            (JsonShape::Nullable { value: shape }, Literal::Union { tag: 1, payload }) => {
                self.json_data(*shape, *payload, fuel)?
            }
            (JsonShape::Nullable { .. }, Literal::Union { tag: 0, payload })
                if *payload == Literal::Null =>
            {
                Data::Null
            }
            (JsonShape::Scalar, Literal::Null) if is_null(ty) => Data::Null,
            (JsonShape::Scalar, Literal::Opaque { value }) if *ty == TypeDef::Opaque => {
                collections::read_json(&units(&value)?, fuel).map_err(|(error, _)| match error {
                    // Only a value that no JSON text gave is not JSON.
                    Error::Fault(Fault::Syntax) => Error::InvalidOperands,
                    error => error,
                })?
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

/// The places in a shape whose values are read as text, because their type is
/// `unknown`. In a tagged union the place of a value depends on the other
/// fields, so such a value is first read as data.
struct TextPlaces<'a> {
    plan: &'a ExecutablePlan,
}

impl TextPlaces<'_> {
    fn shape(&self, id: ConstantId) -> Option<(ConstantId, &TypeDef, &JsonShape)> {
        let (ty, shape) = self.plan.json(id).ok()?;
        match shape {
            // An absent field has no text, and `null` holds none.
            JsonShape::Optional { value } | JsonShape::Nullable { value } => self.shape(*value),
            _ => Some((id, ty, shape)),
        }
    }

    /// Whether a shape has such a place. Each shape is visited once.
    fn held_by(
        &self,
        id: ConstantId,
        known: &mut BTreeMap<ConstantId, bool>,
        fuel: &mut Fuel,
    ) -> Result<bool, Error> {
        if let Some(&holds) = known.get(&id) {
            return Ok(holds);
        }
        fuel.charge(1)?;
        let mut holds = false;
        match self.shape(id) {
            Some((_, TypeDef::Opaque, JsonShape::Scalar)) => holds = true,
            Some((_, _, JsonShape::Array { element })) => {
                holds = self.held_by(*element, known, fuel)?;
            }
            Some((_, _, JsonShape::Tuple { elements })) => {
                fuel.charge(elements.len() as u64)?;
                for element in elements {
                    holds |= self.held_by(*element, known, fuel)?;
                }
            }
            Some((_, _, JsonShape::Record { fields })) => {
                fuel.charge(fields.len() as u64)?;
                for field in fields {
                    holds |= self.held_by(field.shape, known, fuel)?;
                }
            }
            _ => {}
        }
        known.insert(id, holds);
        Ok(holds)
    }
}

impl Forms for TextPlaces<'_> {
    fn is_text(&self, form: u32) -> bool {
        matches!(
            self.shape(ConstantId(form)),
            Some((_, TypeDef::Opaque, JsonShape::Scalar))
        )
    }

    fn element(&self, form: u32, index: usize) -> Option<u32> {
        match self.shape(ConstantId(form))?.2 {
            JsonShape::Array { element } => Some(element.0),
            JsonShape::Tuple { elements } => elements.get(index).map(|id| id.0),
            _ => None,
        }
    }

    fn field(&self, form: u32, name: &[u16], fuel: &mut Fuel) -> Result<Option<u32>, Error> {
        let Some((_, _, JsonShape::Record { fields })) = self.shape(ConstantId(form)) else {
            return Ok(None);
        };
        fuel.charge(steps(fields.len()) * (1 + name.len() as u64 / 8))?;
        let name = Text::from_utf16(name);
        let slot = fields.binary_search_by(|field| field.name.cmp(&name));
        Ok(slot.ok().map(|slot| fields[slot].shape.0))
    }
}

enum Step<'a> {
    Field(&'a Text),
    Element(usize),
}

struct Reader<'a, 'f> {
    name: &'a str,
    plan: &'a ExecutablePlan,
    fuel: &'f mut Fuel,
    path: Vec<Step<'a>>,
    /// The values that were read as text.
    texts: Vec<Vec<u16>>,
}

impl<'a> Reader<'a, '_> {
    fn read(&mut self, id: ConstantId, data: Data) -> Result<Literal> {
        self.read_as(id, id, data)
    }

    /// Reads a value. A refusal names what fits the shape `whole`, which also
    /// admits `null` or absence.
    fn read_as(&mut self, whole: ConstantId, id: ConstantId, data: Data) -> Result<Literal> {
        self.fuel.charge(1)?;
        let plan = self.plan;
        let (ty, shape) = plan.json(id)?;
        Ok(match (shape, data) {
            (JsonShape::Optional { value }, data) => Literal::Some {
                value: Box::new(self.read_as(whole, *value, data)?),
            },
            (JsonShape::Nullable { .. }, Data::Null) => Literal::Union {
                tag: 0,
                payload: Box::new(Literal::Null),
            },
            (JsonShape::Nullable { value }, data) => Literal::Union {
                tag: 1,
                payload: Box::new(self.read_as(whole, *value, data)?),
            },
            (JsonShape::Scalar, Data::Null) if is_null(ty) => Literal::Null,
            (JsonShape::Scalar, data) if *ty == TypeDef::Opaque => {
                // The writer escapes unpaired surrogates, so its text is UTF-8.
                let text = match data {
                    Data::Scalar(ScalarValue::Int(index)) => usize::try_from(index)
                        .ok()
                        .and_then(|index| self.texts.get_mut(index))
                        .map(std::mem::take)
                        .ok_or(Error::InvalidOperands)?,
                    data => collections::canonical_json(data, self.fuel)?,
                };
                Literal::Opaque {
                    value: Bytes(String::from_utf16_lossy(&text).into_bytes()),
                }
            }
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
            (JsonShape::Tagged { tag, cases }, Data::Record(entries)) => {
                self.fuel
                    .charge((entries.len() + tag.index_key().len()) as u64)?;
                let name = tag.to_utf16();
                let found = entries.iter().find(|(key, _)| *key == name);
                let mut matching = None;
                if let Some((_, Data::Scalar(ScalarValue::String(units)))) = found {
                    let found = Literal::String {
                        value: Text::from_utf16(units),
                    };
                    for (index, case) in (0..).zip(cases) {
                        let (ty, shape) = plan.tag(*case, tag, self.fuel)?;
                        if self.admits(ty, shape, &found)?.is_some() {
                            matching = Some((index, *case));
                            break;
                        }
                    }
                }
                let data = Data::Record(entries);
                let Some((tag, case)) = matching else {
                    return Err(self.mismatch(whole, Some(&data)));
                };
                Literal::Union {
                    tag,
                    payload: Box::new(self.read(case, data)?),
                }
            }
            (
                JsonShape::Scalar | JsonShape::Literals { .. } | JsonShape::Union { .. },
                Data::Scalar(value),
            ) => {
                let found = match &value {
                    ScalarValue::Bool(value) => Literal::Bool { value: *value },
                    ScalarValue::Number(bits) => Literal::Number {
                        value: Number::new(f64::from_bits(*bits)),
                    },
                    ScalarValue::String(units) => Literal::String {
                        value: Text::from_utf16(units),
                    },
                    _ => return Err(Error::InvalidOperands.into()),
                };
                if let JsonShape::Union { cases } = shape {
                    for (tag, case) in (0..).zip(cases) {
                        let (ty, shape) = plan.json(*case)?;
                        if let Some(choice) = self.admits(ty, shape, &found)? {
                            return Ok(Literal::Union {
                                tag,
                                payload: Box::new(choice.unwrap_or(found)),
                            });
                        }
                    }
                } else if let Some(choice) = self.admits(ty, shape, &found)? {
                    return Ok(choice.unwrap_or(found));
                }
                return Err(self.mismatch(whole, Some(&Data::Scalar(value))));
            }
            (_, data) => return Err(self.mismatch(whole, Some(&data))),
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
            // The charge for the document covers one copy of the name.
            self.fuel
                .charge(steps(fields.len()) * (1 + name.len() as u64 / 8))?;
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

    /// Reports whether a scalar shape has this value. An enum value has its
    /// own literal. Any other value is the literal that was read.
    fn admits(
        &mut self,
        ty: &TypeDef,
        shape: &JsonShape,
        found: &Literal,
    ) -> Result<Option<Option<Literal>>> {
        self.fuel.charge(1)?;
        Ok(match (shape, ty, found) {
            (JsonShape::Literals { values }, ..) => {
                for value in values {
                    if self.same(value, found)? {
                        return Ok(Some(None));
                    }
                }
                None
            }
            (JsonShape::Scalar, TypeDef::Enum { cases }, Literal::String { value }) => {
                for (&tag, case) in cases {
                    if self.same_text(case, value)? {
                        return Ok(Some(Some(Literal::Enum { tag })));
                    }
                }
                None
            }
            (JsonShape::Scalar, TypeDef::Bool, Literal::Bool { .. })
            | (JsonShape::Scalar, TypeDef::Number, Literal::Number { .. })
            | (JsonShape::Scalar, TypeDef::String, Literal::String { .. }) => Some(None),
            _ => None,
        })
    }

    fn same(&mut self, left: &Literal, right: &Literal) -> Result<bool> {
        match (left, right) {
            (Literal::String { value: left }, Literal::String { value: right }) => {
                self.same_text(left, right)
            }
            (Literal::Number { value: left }, Literal::Number { value: right }) => {
                self.fuel.charge(1)?;
                Ok(f64::from_bits(left.bits()) == f64::from_bits(right.bits()))
            }
            _ => {
                self.fuel.charge(1)?;
                Ok(left == right)
            }
        }
    }

    /// Texts of different lengths compare without reading either.
    fn same_text(&mut self, left: &Text, right: &Text) -> Result<bool> {
        let length = left.index_key().len();
        let compare = length == right.index_key().len();
        self.fuel
            .charge(1 + if compare { length as u64 / 8 } else { 0 })?;
        Ok(compare && left == right)
    }

    fn mismatch(&mut self, id: ConstantId, found: Option<&Data>) -> JsonError {
        match self.describe(id, found) {
            Ok(message) => JsonError::Refused(message.text.as_str().into()),
            Err(error) => error,
        }
    }

    /// Names the place, the values that fit there, and the kind that was found.
    fn describe(&mut self, id: ConstantId, found: Option<&Data>) -> Result<Message> {
        self.fuel.charge(MAX_MESSAGE as u64)?;
        let mut message = Message::new(self.name);
        for (index, step) in self.path.iter().enumerate() {
            message.push(if index == 0 { " at " } else { "" });
            match step {
                Step::Element(index) => message.push(&format!("[{index}]")),
                Step::Field(_) if message.room == 0 => break,
                Step::Field(name) if simple(name) => {
                    message.push(if index == 0 { "" } else { "." });
                    message.name(name, self.fuel)?;
                }
                Step::Field(name) => {
                    message.push("[");
                    message.quote(name, self.fuel)?;
                    message.push("]");
                }
            }
        }
        message.push(": expected ");
        let mut expected = Expected::default();
        self.expected(id, &mut expected)?;
        for (index, name) in expected.names.iter().enumerate() {
            message.push(if index == 0 { "" } else { " or " });
            match name {
                Name::Kind(kind) => message.push(kind),
                Name::Tuple(length) => message.push(&format!("an array of length {length}")),
                Name::Text(text) => message.quote(text, self.fuel)?,
                Name::Tag(tag, text) => {
                    if index == 0 {
                        message.push("an object with ");
                        message.quote(tag, self.fuel)?;
                        message.push(" set to ");
                    }
                    message.quote(text, self.fuel)?;
                }
                Name::Literal(Literal::Bool { value }) => {
                    message.push(if *value { "true" } else { "false" })
                }
                Name::Literal(Literal::Number { value }) => {
                    let value = f64::from_bits(value.bits());
                    message.name(&numeric::to_decimal(value, self.fuel)?, self.fuel)?;
                }
                Name::Literal(Literal::String { value }) => message.quote(value, self.fuel)?,
                Name::Literal(_) => return Err(Error::InvalidOperands.into()),
            }
        }
        if expected.total > expected.names.len() {
            let rest = expected.total - expected.names.len();
            message.push(&format!(" or {rest} more"));
        }
        let found = found.map_or("nothing", kind);
        message.push(", found ");
        message.push(match found {
            "nothing" | "null" => "",
            kind if expected.kind == Some(kind) => "another ",
            "array" | "object" => "an ",
            _ => "a ",
        });
        message.push(found);
        Ok(message)
    }

    /// Collects the values that fit a shape. A union holds no other union, so
    /// this visits each of its cases once.
    fn expected(&mut self, id: ConstantId, expected: &mut Expected<'a>) -> Result<(), Error> {
        let plan = self.plan;
        let (ty, shape) = plan.json(id)?;
        match shape {
            JsonShape::Optional { value } => return self.expected(*value, expected),
            JsonShape::Nullable { value } => {
                self.expected(*value, expected)?;
                expected.add("null", 1, [Name::Kind("null")]);
            }
            JsonShape::Array { .. } => expected.add("array", 1, [Name::Kind("an array")]),
            JsonShape::Tuple { elements } => {
                expected.add("array", 1, [Name::Tuple(elements.len())])
            }
            JsonShape::Record { .. } => expected.add("object", 1, [Name::Kind("an object")]),
            JsonShape::Union { cases } => {
                self.fuel.charge(cases.len() as u64)?;
                for case in cases {
                    let (ty, shape) = plan.json(*case)?;
                    expected.scalar(ty, shape);
                }
            }
            JsonShape::Tagged { tag, cases } => {
                for case in cases {
                    let (_, JsonShape::Literals { values }) = plan.tag(*case, tag, self.fuel)?
                    else {
                        return Err(Error::InvalidOperands);
                    };
                    expected.add(
                        "object",
                        values.len(),
                        values.iter().filter_map(|value| match value {
                            Literal::String { value } => Some(Name::Tag(tag, value)),
                            _ => None,
                        }),
                    );
                }
            }
            JsonShape::Scalar | JsonShape::Literals { .. } => expected.scalar(ty, shape),
        }
        Ok(())
    }
}

/// One value or kind of value that fits a shape.
enum Name<'a> {
    Kind(&'static str),
    Tuple(usize),
    Text(&'a Text),
    Literal(&'a Literal),
    /// A value of the field that tells the cases of a union apart.
    Tag(&'a Text, &'a Text),
}

/// The first values that fit a shape, and how many there are.
#[derive(Default)]
struct Expected<'a> {
    names: Vec<Name<'a>>,
    total: usize,
    /// The JSON kind, when every value has the same one.
    kind: Option<&'static str>,
}

impl<'a> Expected<'a> {
    fn add(&mut self, kind: &'static str, count: usize, names: impl IntoIterator<Item = Name<'a>>) {
        self.kind = (self.total == 0 || self.kind == Some(kind)).then_some(kind);
        let room = MAX_LISTED - self.names.len();
        self.names.extend(names.into_iter().take(room));
        self.total += count;
    }

    fn scalar(&mut self, ty: &'a TypeDef, shape: &'a JsonShape) {
        let (kind, article) = match ty {
            TypeDef::Bool => ("boolean", "a boolean"),
            TypeDef::Number => ("number", "a number"),
            TypeDef::Opaque => ("value", "a value"),
            ty if is_null(ty) => ("null", "null"),
            _ => ("string", "a string"),
        };
        match (shape, ty) {
            (JsonShape::Literals { values }, _) => {
                self.add(kind, values.len(), values.iter().map(Name::Literal))
            }
            (_, TypeDef::Enum { cases }) => {
                self.add(kind, cases.len(), cases.values().map(Name::Text))
            }
            _ => self.add(kind, 1, [Name::Kind(article)]),
        }
    }
}

/// The text of a refusal. It stops growing at `MAX_MESSAGE` characters, so its
/// end can be cut, not its place.
struct Message {
    text: String,
    room: usize,
}

impl Message {
    fn new(name: &str) -> Self {
        let mut message = Self {
            text: String::new(),
            room: MAX_MESSAGE,
        };
        message.push(name);
        message
    }

    fn push(&mut self, part: &str) {
        for character in part.chars().take(self.room) {
            self.text.push(character);
            self.room -= 1;
        }
    }

    fn name(&mut self, text: &Text, fuel: &mut Fuel) -> Result<(), Fault> {
        if self.room > 0 {
            fuel.charge(text.index_key().len() as u64 / 8)?;
            self.push(&String::from_utf16_lossy(&text.to_utf16()));
        }
        Ok(())
    }

    /// Writes the text as JSON does, so that it cannot be read as part of the
    /// message.
    fn quote(&mut self, text: &Text, fuel: &mut Fuel) -> Result<(), Fault> {
        self.push("\"");
        if self.room > 0 {
            fuel.charge(text.index_key().len() as u64 / 8)?;
            for character in String::from_utf16_lossy(&text.to_utf16())
                .chars()
                .take(self.room)
            {
                match character {
                    '"' | '\\' => self.push(&format!("\\{character}")),
                    '\0'..='\x1f' => self.push(&format!("\\u{:04x}", character as u32)),
                    _ => self.push(character.encode_utf8(&mut [0; 4])),
                }
            }
        }
        self.push("\"");
        Ok(())
    }
}

/// Returns the text of a value of type `unknown`. Only a value that
/// `JSON.parse` did not make can hold other bytes than UTF-8.
fn units(item: &Bytes) -> Result<Vec<u16>, Error> {
    let text = std::str::from_utf8(&item.0).map_err(|_| Error::InvalidOperands)?;
    Ok(text.encode_utf16().collect())
}

fn is_null(ty: &TypeDef) -> bool {
    matches!(
        ty,
        TypeDef::FunctionLocal {
            ty: FunctionType::Null
        }
    )
}

/// Reports whether a path can name the field without quotes.
fn simple(name: &Text) -> bool {
    let name = name.index_key();
    !name.is_empty() && name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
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
