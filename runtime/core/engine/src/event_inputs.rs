//! Checks closed argument shapes and verifier-resolved event field paths.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::expression::{array, field, record, string, verify_keys};
use crate::{FieldType, Result, Row, failure, invalid, safe_integer};

const MAX_DEPTH: usize = 6;
const MAX_FIELDS: usize = 32;
pub(super) const MAX_ARRAY: usize = 128;
const MAX_NODES: usize = 4_096;
const MAX_BYTES: usize = 256 * 1024;

pub(super) type EventFields = BTreeMap<String, InputField>;

pub(super) struct InputField {
    required: bool,
    shape: Shape,
}

pub(super) enum Shape {
    Scalar { kind: FieldType, nullable: bool },
    Record(EventFields),
    Tagged(String, Vec<(String, EventFields)>),
    Array(Box<Shape>),
}

fn name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !matches!(value, "__proto__" | "constructor" | "prototype")
}

pub(super) fn compile_fields(value: &Value) -> Result<EventFields> {
    let mut remaining = MAX_NODES;
    compile_record(value, 0, &mut remaining)
}

fn compile_record(value: &Value, depth: usize, remaining: &mut usize) -> Result<EventFields> {
    let fields = record(value)?;
    if fields.len() > MAX_FIELDS || depth >= MAX_DEPTH {
        return Err(invalid(
            "Event input shape exceeds its depth or field budget",
        ));
    }
    let mut compiled = EventFields::new();
    for (key, value) in fields {
        if !name(key) {
            return Err(invalid("Invalid event input field name"));
        }
        let value = record(value)?;
        verify_keys(value, &["required", "shape"])?;
        let required = field(value, "required")?
            .as_bool()
            .ok_or_else(|| invalid("Event input required must be Boolean"))?;
        let shape = compile_shape(field(value, "shape")?, depth + 1, remaining)?;
        compiled.insert(key.clone(), InputField { required, shape });
    }
    Ok(compiled)
}

fn compile_shape(value: &Value, depth: usize, remaining: &mut usize) -> Result<Shape> {
    if depth > MAX_DEPTH || *remaining == 0 {
        return Err(invalid(
            "Event input shape exceeds its depth or node budget",
        ));
    }
    *remaining -= 1;
    let value = record(value)?;
    match string(value, "type")? {
        "record" => {
            verify_keys(value, &["type", "fields"])?;
            Ok(Shape::Record(compile_record(
                field(value, "fields")?,
                depth,
                remaining,
            )?))
        }
        "tagged" => {
            verify_keys(value, &["type", "tag", "variants"])?;
            let tag = string(value, "tag")?;
            let entries = record(field(value, "variants")?)?;
            if !name(tag) || !(2..=8).contains(&entries.len()) {
                return Err(invalid("Invalid event input discriminator"));
            }
            let mut variants = Vec::with_capacity(entries.len());
            for (label, schema) in entries {
                let fields = compile_record(schema, depth, remaining)?;
                if label.is_empty()
                    || label.len() > 128
                    || fields.len() >= MAX_FIELDS
                    || fields.contains_key(tag)
                {
                    return Err(invalid("Invalid event input variant"));
                }
                variants.push((label.clone(), fields));
            }
            Ok(Shape::Tagged(tag.to_owned(), variants))
        }
        "array" => {
            verify_keys(value, &["type", "items"])?;
            Ok(Shape::Array(Box::new(compile_shape(
                field(value, "items")?,
                depth + 1,
                remaining,
            )?)))
        }
        ty => {
            verify_keys(value, &["type", "nullable"])?;
            let nullable = value
                .get("nullable")
                .map(|flag| {
                    flag.as_bool()
                        .ok_or_else(|| invalid("Event input nullable must be Boolean"))
                })
                .transpose()?
                .unwrap_or_default();
            let kind = match ty {
                "boolean" => FieldType::Boolean,
                "integer" => FieldType::Integer,
                "string" => FieldType::String,
                _ => return Err(invalid("Unknown event input type")),
            };
            Ok(Shape::Scalar { kind, nullable })
        }
    }
}

pub(super) fn validate(fields: &EventFields, args: &Row) -> Result<()> {
    let mut budget = Budget {
        nodes: MAX_NODES,
        bytes: MAX_BYTES,
    };
    if budget.fields(fields, args, None) {
        Ok(())
    } else {
        Err(failure(
            "invalid_args",
            "Event arguments do not match their declared shape or budget",
        ))
    }
}

struct Budget {
    nodes: usize,
    bytes: usize,
}

impl Budget {
    fn fields(&mut self, fields: &EventFields, actual: &Row, tag: Option<&str>) -> bool {
        actual.len() <= fields.len() + usize::from(tag.is_some())
            && fields
                .iter()
                .all(|(name, field)| !field.required || actual.contains_key(name))
            && actual.iter().all(|(name, value)| {
                self.charge_bytes(name.len())
                    && (fields
                        .get(name)
                        .is_some_and(|field| self.value(&field.shape, value))
                        || (tag == Some(name.as_str()) && self.value(&TAG, value)))
            })
    }

    fn charge_bytes(&mut self, count: usize) -> bool {
        let Some(remaining) = self.bytes.checked_sub(count) else {
            return false;
        };
        self.bytes = remaining;
        true
    }

    fn value(&mut self, shape: &Shape, value: &Value) -> bool {
        let Some(remaining) = self.nodes.checked_sub(1) else {
            return false;
        };
        self.nodes = remaining;
        match shape {
            Shape::Scalar { kind, nullable } => {
                if *nullable && value.is_null() {
                    return true;
                }
                match kind {
                    FieldType::Boolean => value.is_boolean(),
                    FieldType::Integer => safe_integer(value).is_some(),
                    FieldType::String => value
                        .as_str()
                        .is_some_and(|text| self.charge_bytes(text.len())),
                    FieldType::Json => false,
                }
            }
            Shape::Record(fields) => value
                .as_object()
                .is_some_and(|row| self.fields(fields, row, None)),
            Shape::Tagged(tag, variants) => value.as_object().is_some_and(|row| {
                let Some(label) = row.get(tag).and_then(Value::as_str) else {
                    return false;
                };
                variants
                    .iter()
                    .find(|(name, _)| name == label)
                    .is_some_and(|(_, fields)| self.fields(fields, row, Some(tag)))
            }),
            Shape::Array(item) => value.as_array().is_some_and(|values| {
                values.len() <= MAX_ARRAY && values.iter().all(|value| self.value(item, value))
            }),
        }
    }
}

static TAG: Shape = Shape::Scalar {
    kind: FieldType::String,
    nullable: false,
};

pub(super) struct Variant<'a> {
    pub selector: &'a Access,
    pub label: &'a str,
    pub outer: Option<&'a Variant<'a>>,
}

/// An immutable lexical callback binding, independent of handler iteration.
pub(super) struct Callback<'a, T> {
    pub slot: u8,
    pub value: &'a T,
    pub outer: Option<&'a Self>,
}

impl<'a, T> Callback<'a, T> {
    fn get(mut scope: Option<&'a Self>, slot: u8) -> Option<&'a T> {
        while let Some(frame) = scope {
            if frame.slot == slot {
                return Some(frame.value);
            }
            scope = frame.outer;
        }
        None
    }
}

pub(super) const MAX_CALLBACK_DEPTH: u8 = 4;

pub(super) struct Access {
    argument: Option<String>,
    callback: Option<u8>,
    path: Vec<String>,
}

impl Access {
    pub(super) fn compile(object: &Row, inputs: crate::expression::InputScope<'_>) -> Result<Self> {
        verify_keys(object, &["$", "arg", "callback", "path"])?;
        let access = Self::path(object)?;
        if access.shape(inputs).is_none() {
            return Err(invalid("Unknown event field path or iteration item"));
        }
        Ok(access)
    }

    pub(super) fn path(object: &Row) -> Result<Self> {
        let argument = object
            .get("arg")
            .map(|_| string(object, "arg").map(str::to_owned))
            .transpose()?;
        let callback = object
            .get("callback")
            .map(|value| {
                value
                    .as_u64()
                    .filter(|&slot| slot < u64::from(MAX_CALLBACK_DEPTH) && argument.is_none())
                    .map(|slot| slot as u8)
                    .ok_or_else(|| invalid("Invalid array callback binding"))
            })
            .transpose()?;
        let path = array(object, "path")?;
        if path.len() > MAX_DEPTH {
            return Err(invalid("Event field path exceeds its depth budget"));
        }
        let mut fields = Vec::with_capacity(path.len());
        for part in path {
            let field = part
                .as_str()
                .filter(|part| name(part))
                .ok_or_else(|| invalid("Invalid event field path"))?;
            fields.push(field.to_owned());
        }
        Ok(Self {
            argument,
            callback,
            path: fields,
        })
    }

    pub(super) fn shape<'a>(
        &self,
        inputs: crate::expression::InputScope<'a>,
    ) -> Option<(&'a Shape, bool)> {
        let (mut shape, mut required) = if let Some(argument) = &self.argument {
            let field = inputs.fields?.get(argument)?;
            (&field.shape, field.required)
        } else if let Some(slot) = self.callback {
            (Callback::get(inputs.callback, slot)?, true)
        } else {
            (inputs.item?, true)
        };
        for (index, part) in self.path.iter().enumerate() {
            let fields = match shape {
                Shape::Record(fields) => fields,
                Shape::Tagged(tag, _) if tag == part => {
                    shape = &TAG;
                    continue;
                }
                Shape::Tagged(tag, variants) => {
                    let mut facts = inputs.variant;
                    let label = loop {
                        let fact = facts?;
                        let selector = fact.selector;
                        if selector.argument == self.argument
                            && selector.callback == self.callback
                            && selector.path.len() == index + 1
                            && selector.path[index] == *tag
                            && selector.path[..index] == self.path[..index]
                        {
                            break fact.label;
                        }
                        facts = fact.outer;
                    };
                    &variants.iter().find(|(name, _)| name == label)?.1
                }
                _ => return None,
            };
            let field = fields.get(part)?;
            required &= field.required;
            shape = &field.shape;
        }
        Some((shape, required))
    }

    pub(super) fn reads_item(&self) -> bool {
        self.argument.is_none() && self.callback.is_none()
    }

    pub(super) fn callback_text<'a>(
        &self,
        callback: Option<&'a Callback<'a, crate::expression::LocalRef<'a>>>,
    ) -> Option<&'a commonfabric_core_oplib::text::Text> {
        if !self.path.is_empty() {
            return None;
        }
        Callback::get(callback, self.callback?)?.as_text()
    }

    pub(super) fn read<'a>(
        &self,
        args: &'a Row,
        item: Option<&'a Value>,
        callback: Option<&'a Callback<'a, crate::expression::LocalRef<'a>>>,
    ) -> Option<&'a Value> {
        let mut value = if let Some(argument) = &self.argument {
            args.get(argument)?
        } else if let Some(slot) = self.callback {
            Callback::get(callback, slot)?.as_json()?
        } else {
            item?
        };
        for field in &self.path {
            value = value.get(field)?;
        }
        Some(value)
    }
}
