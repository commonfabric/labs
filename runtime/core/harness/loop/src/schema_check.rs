//! A check of a JSON value against a JSON Schema, for a tool's input, a
//! run's result, and a child's return (AGENT-14, AGENT-16, AGENT-42).
//!
//! The check applies the keywords listed in [`KEYWORDS`]. A schema that
//! holds another keyword that constrains a value cannot be checked, and
//! [`unsupported`] finds it, so that a session is not offered a tool whose
//! inputs the loop could not hold to their schema.

use serde_json::Value;

/// The keywords the check applies. A `$ref` is followed where it names a
/// place in its own schema.
const KEYWORDS: &[&str] = &[
    "type",
    "enum",
    "const",
    "properties",
    "required",
    "additionalProperties",
    "minProperties",
    "maxProperties",
    "items",
    "minItems",
    "maxItems",
    "minLength",
    "maxLength",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "anyOf",
    "oneOf",
    "allOf",
    "not",
    "$ref",
];

/// The keywords that describe a schema and constrain nothing.
const ANNOTATIONS: &[&str] = &[
    "$schema",
    "$id",
    "$comment",
    "title",
    "description",
    "default",
    "examples",
    "deprecated",
    "readOnly",
    "writeOnly",
    "format",
];

/// The keywords whose members are schemas that a `$ref` names.
const DEFINITIONS: &[&str] = &["$defs", "definitions"];

/// How many references the check follows without reading any of the value.
/// A schema whose references lead back to themselves reaches it.
const REFERENCE_DEPTH: u32 = 32;

/// The schema that the reference `reference` names inside `root`.
fn referenced<'a>(root: &'a Value, reference: &str) -> Option<&'a Value> {
    root.pointer(reference.strip_prefix('#')?)
}

/// The first keyword of `schema` that the check does not apply, with where
/// it is.
pub(crate) fn unsupported(schema: &Value) -> Option<String> {
    fn members(root: &Value, value: &Value, below: &str) -> Option<String> {
        value
            .as_object()
            .into_iter()
            .flatten()
            .find_map(|(name, member)| walk(root, member, &format!("{below}/{name}")))
    }
    fn walk(root: &Value, schema: &Value, at: &str) -> Option<String> {
        let object = match schema {
            Value::Bool(_) => return None,
            Value::Object(object) => object,
            _ => return Some(format!("{at}: a schema is an object or a boolean")),
        };
        for (keyword, value) in object {
            let below = format!("{at}/{keyword}");
            let found = match keyword.as_str() {
                "properties" => members(root, value, &below),
                keyword if DEFINITIONS.contains(&keyword) => members(root, value, &below),
                "items" | "additionalProperties" | "not" => walk(root, value, &below),
                "anyOf" | "oneOf" | "allOf" => value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .find_map(|(index, member)| walk(root, member, &format!("{below}/{index}"))),
                "$ref" => value
                    .as_str()
                    .and_then(|reference| referenced(root, reference))
                    .is_none()
                    .then(|| format!("{below}: names no place in this schema")),
                keyword if KEYWORDS.contains(&keyword) || ANNOTATIONS.contains(&keyword) => None,
                _ => Some(below),
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }
    walk(schema, schema, "")
}

/// Checks `value` against `schema`, and returns what does not match, each
/// with the JSON Pointer of the place. The texts hold names of the schema
/// and none of the value's content.
pub(crate) fn check(schema: &Value, value: &Value) -> Result<(), Vec<String>> {
    let mut found = Vec::new();
    Check { root: schema }.walk(schema, value, "", 0, &mut found);
    if found.is_empty() { Ok(()) } else { Err(found) }
}

fn type_matches(name: &str, value: &Value) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "number" => value.is_number(),
        "integer" => {
            value.is_i64()
                || value.is_u64()
                || value.as_f64().is_some_and(|number| number.fract() == 0.0)
        }
        _ => false,
    }
}

struct Check<'a> {
    root: &'a Value,
}

impl Check<'_> {
    fn matches(&self, schema: &Value, value: &Value, depth: u32) -> bool {
        let mut found = Vec::new();
        self.walk(schema, value, "", depth, &mut found);
        found.is_empty()
    }

    /// Adds to `found` what of `value` does not match `schema`. `depth`
    /// counts the references followed since the walk last moved into the
    /// value.
    fn walk(&self, schema: &Value, value: &Value, at: &str, depth: u32, found: &mut Vec<String>) {
        let place = if at.is_empty() { "the value" } else { at };
        let object = match schema {
            Value::Bool(true) => return,
            Value::Object(object) => object,
            _ => {
                found.push(format!("{place}: nothing is allowed here"));
                return;
            }
        };
        if let Some(reference) = object.get("$ref").and_then(Value::as_str) {
            match referenced(self.root, reference) {
                Some(schema) if depth < REFERENCE_DEPTH => {
                    self.walk(schema, value, at, depth + 1, found);
                }
                _ => found.push(format!(
                    "{place}: the schema's reference cannot be followed"
                )),
            }
        }
        match object.get("type") {
            Some(Value::String(name)) if !type_matches(name, value) => {
                found.push(format!("{place}: is not of the type `{name}`"));
                return;
            }
            Some(Value::Array(names))
                if !names
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|name| type_matches(name, value)) =>
            {
                found.push(format!("{place}: is of none of the types allowed"));
                return;
            }
            _ => {}
        }
        if let Some(allowed) = object.get("enum").and_then(Value::as_array)
            && !allowed.contains(value)
        {
            found.push(format!("{place}: is not one of the values allowed"));
        }
        if let Some(constant) = object.get("const")
            && constant != value
        {
            found.push(format!("{place}: is not the one value allowed"));
        }
        let bound = |keyword: &str| object.get(keyword).and_then(Value::as_f64);
        if let Some(number) = value.as_f64() {
            if bound("minimum").is_some_and(|minimum| number < minimum)
                || bound("exclusiveMinimum").is_some_and(|minimum| number <= minimum)
            {
                found.push(format!("{place}: is below the minimum"));
            }
            if bound("maximum").is_some_and(|maximum| number > maximum)
                || bound("exclusiveMaximum").is_some_and(|maximum| number >= maximum)
            {
                found.push(format!("{place}: is above the maximum"));
            }
        }
        if let Some(text) = value.as_str() {
            let length = text.chars().count() as f64;
            if bound("minLength").is_some_and(|minimum| length < minimum) {
                found.push(format!("{place}: is shorter than the least length"));
            }
            if bound("maxLength").is_some_and(|maximum| length > maximum) {
                found.push(format!("{place}: is longer than the greatest length"));
            }
        }
        if let Some(items) = value.as_array() {
            let length = items.len() as f64;
            if bound("minItems").is_some_and(|minimum| length < minimum) {
                found.push(format!("{place}: holds fewer items than the least number"));
            }
            if bound("maxItems").is_some_and(|maximum| length > maximum) {
                found.push(format!(
                    "{place}: holds more items than the greatest number"
                ));
            }
            if let Some(schema) = object.get("items") {
                for (index, item) in items.iter().enumerate() {
                    self.walk(schema, item, &format!("{at}/{index}"), 0, found);
                }
            }
        }
        if let Some(members) = value.as_object() {
            let length = members.len() as f64;
            if bound("minProperties").is_some_and(|minimum| length < minimum) {
                found.push(format!(
                    "{place}: holds fewer members than the least number"
                ));
            }
            if bound("maxProperties").is_some_and(|maximum| length > maximum) {
                found.push(format!(
                    "{place}: holds more members than the greatest number"
                ));
            }
            let properties = object.get("properties").and_then(Value::as_object);
            for name in object
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !members.contains_key(name) {
                    found.push(format!("{place}: lacks the member `{name}`"));
                }
            }
            for (name, member) in members {
                let below = format!("{at}/{}", name.replace('~', "~0").replace('/', "~1"));
                match properties.and_then(|properties| properties.get(name)) {
                    Some(schema) => self.walk(schema, member, &below, 0, found),
                    None => match object.get("additionalProperties") {
                        None => {}
                        // The member's name is the model's text, so the
                        // place is stated and the name is not.
                        Some(Value::Bool(false)) => {
                            found.push(format!("{place}: holds a member the schema does not list"))
                        }
                        Some(schema) => self.walk(schema, member, &below, 0, found),
                    },
                }
            }
        }
        let members = |keyword: &str| object.get(keyword).and_then(Value::as_array);
        if let Some(all) = members("allOf") {
            for schema in all {
                self.walk(schema, value, at, depth, found);
            }
        }
        if let Some(any) = members("anyOf")
            && !any.iter().any(|schema| self.matches(schema, value, depth))
        {
            found.push(format!("{place}: matches none of the alternatives"));
        }
        if let Some(one) = members("oneOf")
            && one
                .iter()
                .filter(|schema| self.matches(schema, value, depth))
                .count()
                != 1
        {
            found.push(format!("{place}: does not match exactly one alternative"));
        }
        if let Some(not) = object.get("not")
            && self.matches(not, value, depth)
        {
            found.push(format!("{place}: matches what the schema excludes"));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_value_of_the_schema_matches() {
        let schema = json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "minLength": 1 },
                "count": { "type": "integer", "minimum": 0, "maximum": 10 },
                "tags": { "type": "array", "items": { "enum": ["a", "b"] }, "maxItems": 2 },
            },
            "required": ["name"],
            "additionalProperties": false,
        });

        assert_eq!(unsupported(&schema), None);
        assert_eq!(
            check(&schema, &json!({ "name": "x", "count": 3, "tags": ["a"] })),
            Ok(())
        );
    }

    #[test]
    fn what_does_not_match_is_named_by_its_place() {
        let schema = json!({
            "type": "object",
            "properties": {
                "name": { "type": "string" },
                "count": { "type": "integer", "maximum": 10 },
                "kind": { "anyOf": [{ "const": "a" }, { "type": "null" }] },
            },
            "required": ["name"],
            "additionalProperties": false,
        });

        let found = check(
            &schema,
            &json!({ "count": 11.5, "kind": "b", "secret text": 1 }),
        )
        .unwrap_err();

        assert_eq!(
            found,
            [
                "the value: lacks the member `name`",
                "/count: is not of the type `integer`",
                "/kind: matches none of the alternatives",
                "the value: holds a member the schema does not list",
            ]
        );
    }

    #[test]
    fn a_keyword_the_check_does_not_apply_is_found() {
        let schema = json!({
            "type": "object",
            "properties": { "name": { "type": "string", "pattern": "^a" } },
        });

        assert_eq!(
            unsupported(&schema),
            Some("/properties/name/pattern".into())
        );
        assert_eq!(
            unsupported(&json!({ "description": "x", "format": "uri" })),
            None
        );
        assert_eq!(
            unsupported(&json!({ "$ref": "https://example.com/schema" })),
            Some("/$ref: names no place in this schema".into())
        );
    }

    #[test]
    fn a_reference_into_the_schema_is_followed() {
        let schema = json!({
            "type": "object",
            "properties": { "child": { "$ref": "#/$defs/node" } },
            "$defs": {
                "node": {
                    "type": "object",
                    "properties": { "next": { "$ref": "#/$defs/node" }, "value": { "type": "integer" } },
                    "required": ["value"],
                },
                "loop": { "$ref": "#/$defs/loop" },
            },
        });

        assert_eq!(unsupported(&schema), None);
        assert_eq!(
            check(
                &schema,
                &json!({ "child": { "value": 1, "next": { "value": 2 } } })
            ),
            Ok(())
        );
        assert_eq!(
            check(&schema, &json!({ "child": { "value": 1, "next": {} } })).unwrap_err(),
            ["/child/next: lacks the member `value`"]
        );
        assert_eq!(
            check(
                &json!({ "$ref": "#/$defs/loop", "$defs": schema["$defs"] }),
                &json!(1)
            )
            .unwrap_err(),
            ["the value: the schema's reference cannot be followed"]
        );
    }
}
