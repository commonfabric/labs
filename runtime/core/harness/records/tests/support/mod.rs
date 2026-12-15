//! A validator for the part of JSON Schema that the committed schemas use.
//!
//! It refuses a keyword it does not implement, so a schema cannot come to
//! rely on one that the tests skip. It also reports which properties and
//! which alternatives an instance exercised.

use std::collections::BTreeSet;

use harness_records::{AttributionValue, Class, Digest, EvidenceSignature, ToolName};
use serde_json::Value;

/// Keywords that say nothing about whether an instance is valid.
const ANNOTATIONS: &[&str] = &[
    "$schema",
    "$defs",
    "title",
    "description",
    "format",
    "default",
];

/// The schema positions an instance exercised: a property that was present,
/// or an alternative that was taken.
pub type Marks = BTreeSet<String>;

pub struct Validator<'a> {
    pub bundle: &'a Value,
}

impl Validator<'_> {
    /// Validates `instance` against the definition named `name`.
    pub fn check(&self, name: &str, instance: &Value) -> Result<Marks, String> {
        let path = format!("#/$defs/{name}");
        self.validate(self.resolve(&path)?, &path, instance, "")
    }

    fn resolve(&self, reference: &str) -> Result<&Value, String> {
        reference
            .strip_prefix("#/$defs/")
            .and_then(|name| self.bundle["$defs"].get(name))
            .ok_or_else(|| format!("{reference} is not a definition of the bundle"))
    }

    fn validate(
        &self,
        schema: &Value,
        path: &str,
        instance: &Value,
        at: &str,
    ) -> Result<Marks, String> {
        let schema = match schema {
            Value::Bool(true) => return Ok(Marks::new()),
            Value::Bool(false) => return Err(format!("{at}: {path} admits nothing")),
            Value::Object(schema) => schema,
            other => return Err(format!("{path} is not a schema: {other}")),
        };
        let fail = |what: String| Err(format!("{at}: {what} ({path})"));
        let mut marks = Marks::new();
        for (keyword, rule) in schema {
            match keyword.as_str() {
                "$ref" => {
                    let target = rule.as_str().ok_or("a reference is a string")?;
                    marks.extend(self.validate(self.resolve(target)?, target, instance, at)?);
                }
                "type" => {
                    let admits = |name: &Value| match name.as_str() {
                        Some("null") => instance.is_null(),
                        Some("boolean") => instance.is_boolean(),
                        Some("string") => instance.is_string(),
                        Some("array") => instance.is_array(),
                        Some("object") => instance.is_object(),
                        Some("number") => instance.is_number(),
                        Some("integer") => instance.is_i64() || instance.is_u64(),
                        _ => panic!("{path}: unknown type {name}"),
                    };
                    let admitted = match rule {
                        Value::Array(names) => names.iter().any(admits),
                        name => admits(name),
                    };
                    if !admitted {
                        return fail(format!("{instance} is not of the type {rule}"));
                    }
                }
                "const" if instance != rule => {
                    return fail(format!("{instance} is not {rule}"));
                }
                "const" => {}
                "enum" => {
                    if !rule
                        .as_array()
                        .is_some_and(|values| values.contains(instance))
                    {
                        return fail(format!("{instance} is not one of {rule}"));
                    }
                }
                "properties" => {
                    let Some(object) = instance.as_object() else {
                        continue;
                    };
                    for (name, property) in rule.as_object().ok_or("properties is an object")? {
                        if let Some(value) = object.get(name) {
                            let path = format!("{path}/properties/{name}");
                            marks.extend(self.validate(
                                property,
                                &path,
                                value,
                                &format!("{at}/{name}"),
                            )?);
                            marks.insert(path);
                        }
                    }
                }
                "required" => {
                    let Some(object) = instance.as_object() else {
                        continue;
                    };
                    for name in rule.as_array().ok_or("required is an array")? {
                        if !object.contains_key(name.as_str().unwrap()) {
                            return fail(format!("the required member {name} is absent"));
                        }
                    }
                }
                "additionalProperties" => {
                    let Some(object) = instance.as_object() else {
                        continue;
                    };
                    let known = schema.get("properties").and_then(Value::as_object);
                    for (name, value) in object {
                        if known.is_some_and(|known| known.contains_key(name)) {
                            continue;
                        }
                        let path = format!("{path}/additionalProperties");
                        marks.extend(
                            self.validate(rule, &path, value, &format!("{at}/{name}"))
                                .map_err(|error| {
                                    format!("{error}; {name:?} is not a known member")
                                })?,
                        );
                    }
                }
                "items" => {
                    let Some(items) = instance.as_array() else {
                        continue;
                    };
                    for (index, item) in items.iter().enumerate() {
                        let path = format!("{path}/items");
                        marks.extend(self.validate(rule, &path, item, &format!("{at}/{index}"))?);
                    }
                }
                "minItems" | "maxItems" => {
                    let Some(items) = instance.as_array() else {
                        continue;
                    };
                    let bound = rule.as_u64().ok_or("a count is a number")? as usize;
                    let within = if keyword == "minItems" {
                        items.len() >= bound
                    } else {
                        items.len() <= bound
                    };
                    if !within {
                        return fail(format!("{} items break {keyword} {bound}", items.len()));
                    }
                }
                "not" => {
                    if self
                        .validate(rule, &format!("{path}/not"), instance, at)
                        .is_ok()
                    {
                        return fail(format!("{instance} is what the schema excludes"));
                    }
                }
                "minimum" | "maximum" | "exclusiveMinimum" => {
                    let Some(number) = instance.as_f64() else {
                        continue;
                    };
                    let bound = rule.as_f64().ok_or("a bound is a number")?;
                    let within = match keyword.as_str() {
                        "minimum" => number >= bound,
                        "maximum" => number <= bound,
                        _ => number > bound,
                    };
                    if !within {
                        return fail(format!("{number} breaks {keyword} {bound}"));
                    }
                }
                "maxLength" => {
                    let Some(text) = instance.as_str() else {
                        continue;
                    };
                    let bound = rule.as_u64().ok_or("a length is a number")? as usize;
                    if text.chars().count() > bound {
                        return fail(format!("{text:?} is longer than {bound}"));
                    }
                }
                "pattern" => {
                    let Some(text) = instance.as_str() else {
                        continue;
                    };
                    let pattern = rule.as_str().ok_or("a pattern is a string")?;
                    if !pattern_matches(pattern, text) {
                        return fail(format!("{text:?} does not match {pattern}"));
                    }
                }
                "oneOf" | "anyOf" => {
                    let alternatives = rule.as_array().ok_or("alternatives are an array")?;
                    let mut taken = Vec::new();
                    let mut refusals = Vec::new();
                    for (index, alternative) in alternatives.iter().enumerate() {
                        let path = format!("{path}/{keyword}/{index}");
                        match self.validate(alternative, &path, instance, at) {
                            Ok(mut found) => {
                                found.insert(path);
                                taken.push(found);
                            }
                            Err(refusal) => refusals.push(refusal),
                        }
                    }
                    if taken.is_empty() {
                        return fail(format!(
                            "no alternative of {keyword} admits the value:\n  {}",
                            refusals.join("\n  ")
                        ));
                    }
                    if keyword == "oneOf" && taken.len() > 1 {
                        return fail(format!(
                            "{} alternatives of oneOf admit the value",
                            taken.len()
                        ));
                    }
                    marks.extend(taken.swap_remove(0));
                }
                "allOf" => {
                    for (index, part) in rule
                        .as_array()
                        .ok_or("allOf is an array")?
                        .iter()
                        .enumerate()
                    {
                        let path = format!("{path}/allOf/{index}");
                        marks.extend(self.validate(part, &path, instance, at)?);
                    }
                }
                annotation if ANNOTATIONS.contains(&annotation) => {}
                unknown => panic!("{path}: the validator does not implement `{unknown}`"),
            }
        }
        Ok(marks)
    }

    /// Every position of the bundle that an instance can exercise, outside
    /// the definitions named in `exempt`.
    pub fn positions(&self, exempt: &[&str]) -> Marks {
        let mut positions = Marks::new();
        for (name, schema) in self.bundle["$defs"].as_object().unwrap() {
            if !exempt.contains(&name.as_str()) {
                collect(schema, &format!("#/$defs/{name}"), &mut positions);
            }
        }
        positions
    }
}

fn collect(schema: &Value, path: &str, positions: &mut Marks) {
    let Some(schema) = schema.as_object() else {
        return;
    };
    for (keyword, rule) in schema {
        match keyword.as_str() {
            "properties" => {
                for (name, property) in rule.as_object().unwrap() {
                    let path = format!("{path}/properties/{name}");
                    collect(property, &path, positions);
                    positions.insert(path);
                }
            }
            "items" | "additionalProperties" => {
                collect(rule, &format!("{path}/{keyword}"), positions);
            }
            "oneOf" | "anyOf" | "allOf" => {
                for (index, alternative) in rule.as_array().unwrap().iter().enumerate() {
                    let path = format!("{path}/{keyword}/{index}");
                    collect(alternative, &path, positions);
                    // An absent optional member is written by leaving it out,
                    // and a value of an enumeration is not a field.
                    let null = alternative.get("type").is_some_and(|name| name == "null");
                    let value =
                        alternative.get("const").is_some() || alternative.get("enum").is_some();
                    if keyword != "allOf" && !null && !value {
                        positions.insert(path);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Whether `text` matches a pattern the schemas state. Each pattern is that
/// of one type, and the type's own check decides.
fn pattern_matches(pattern: &str, text: &str) -> bool {
    match pattern {
        ToolName::PATTERN => ToolName::matches(text),
        Class::PATTERN => Class::matches(text),
        Digest::PATTERN => Digest::matches(text),
        EvidenceSignature::PATTERN => EvidenceSignature::matches(text),
        AttributionValue::PATTERN => AttributionValue::matches(text),
        unknown => panic!("the validator knows no pattern {unknown}"),
    }
}
