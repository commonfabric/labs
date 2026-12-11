//! Checks closed argument shapes and verifier-resolved event field paths.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::expression::{array, field, record, string, verify_keys};
use crate::{Result, Row, failure, invalid, safe_integer};

const MAX_DEPTH: usize = 6;
const MAX_FIELDS: usize = 32;
const MAX_ARRAY: usize = 128;
const MAX_NODES: usize = 4_096;
const MAX_BYTES: usize = 256 * 1024;

pub(super) type EventFields = BTreeMap<String, InputField>;

pub(super) struct InputField {
    required: bool,
    shape: Shape,
}

pub(super) enum Shape {
    Boolean,
    Integer,
    String,
    Record(EventFields),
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
    fields
        .iter()
        .map(|(key, value)| {
            if !name(key) {
                return Err(invalid("Invalid event input field name"));
            }
            let value = record(value)?;
            verify_keys(value, &["required", "shape"])?;
            let required = field(value, "required")?
                .as_bool()
                .ok_or_else(|| invalid("Event input required must be Boolean"))?;
            Ok((
                key.clone(),
                InputField {
                    required,
                    shape: compile_shape(field(value, "shape")?, depth + 1, remaining)?,
                },
            ))
        })
        .collect()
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
        "array" => {
            verify_keys(value, &["type", "items"])?;
            Ok(Shape::Array(Box::new(compile_shape(
                field(value, "items")?,
                depth + 1,
                remaining,
            )?)))
        }
        ty => {
            verify_keys(value, &["type"])?;
            match ty {
                "boolean" => Ok(Shape::Boolean),
                "integer" => Ok(Shape::Integer),
                "string" => Ok(Shape::String),
                _ => Err(invalid("Unknown event input type")),
            }
        }
    }
}

pub(super) fn validate(fields: &EventFields, args: &Row) -> Result<()> {
    let mut budget = Budget {
        nodes: MAX_NODES,
        bytes: MAX_BYTES,
    };
    if budget.fields(fields, args) {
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
    fn fields(&mut self, fields: &EventFields, actual: &Row) -> bool {
        actual.len() <= fields.len()
            && fields
                .iter()
                .all(|(name, field)| !field.required || actual.contains_key(name))
            && actual.iter().all(|(name, value)| {
                fields.get(name).is_some_and(|field| {
                    self.charge_bytes(name.len()) && self.value(&field.shape, value)
                })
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
            Shape::Boolean => value.is_boolean(),
            Shape::Integer => safe_integer(value).is_some(),
            Shape::String => value
                .as_str()
                .is_some_and(|text| self.charge_bytes(text.len())),
            Shape::Record(fields) => value
                .as_object()
                .is_some_and(|row| self.fields(fields, row)),
            Shape::Array(item) => value.as_array().is_some_and(|values| {
                values.len() <= MAX_ARRAY && values.iter().all(|value| self.value(item, value))
            }),
        }
    }
}

pub(super) struct Access {
    argument: Option<String>,
    path: Vec<String>,
}

impl Access {
    pub(super) fn compile(
        object: &Row,
        fields: Option<&EventFields>,
        item: Option<&Shape>,
    ) -> Result<Self> {
        verify_keys(object, &["$", "arg", "path"])?;
        let argument = object
            .get("arg")
            .map(|_| string(object, "arg").map(str::to_owned))
            .transpose()?;
        let path = array(object, "path")?;
        if path.len() > MAX_DEPTH {
            return Err(invalid("Event field path exceeds its depth budget"));
        }
        let path = path
            .iter()
            .map(|part| {
                part.as_str()
                    .filter(|part| name(part))
                    .map(str::to_owned)
                    .ok_or_else(|| invalid("Invalid event field path"))
            })
            .collect::<Result<_>>()?;
        let access = Self { argument, path };
        if access.shape(fields, item).is_none() {
            return Err(invalid("Unknown event field path or iteration item"));
        }
        Ok(access)
    }

    pub(super) fn shape<'a>(
        &self,
        fields: Option<&'a EventFields>,
        item: Option<&'a Shape>,
    ) -> Option<(&'a Shape, bool)> {
        let (mut shape, mut required) = if let Some(argument) = &self.argument {
            let field = fields?.get(argument)?;
            (&field.shape, field.required)
        } else {
            (item?, true)
        };
        for part in &self.path {
            let Shape::Record(fields) = shape else {
                return None;
            };
            let field = fields.get(part)?;
            required &= field.required;
            shape = &field.shape;
        }
        Some((shape, required))
    }

    pub(super) fn reads_item(&self) -> bool {
        self.argument.is_none()
    }

    pub(super) fn read<'a>(&self, args: &'a Row, item: Option<&'a Value>) -> Option<&'a Value> {
        let mut value = if let Some(argument) = &self.argument {
            args.get(argument)?
        } else {
            item?
        };
        for field in &self.path {
            value = value.get(field)?;
        }
        Some(value)
    }
}
