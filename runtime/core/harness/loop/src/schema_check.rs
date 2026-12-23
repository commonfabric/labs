//! A check of a JSON value against a JSON Schema, for a tool's input, a
//! run's result, and a child's return (AGENT-14, AGENT-16, AGENT-42).
//!
//! The check applies the keywords listed in [`KEYWORDS`]. A schema that
//! holds another keyword that constrains a value cannot be checked, and
//! [`unsupported`] finds it, so that a session is not offered a tool whose
//! inputs the loop could not hold to their schema.

use std::{cmp::Ordering, collections::HashSet};

use regex_lite::{Regex, RegexBuilder};
use serde_json::{Number, Value};

/// The keywords the check applies. A `$ref` is followed where it names a
/// schema position in its own document.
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
    "pattern",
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

/// The greatest size of a compiled `pattern`, in bytes. A search takes time
/// in proportion to this size and to the length of the text, and the author
/// of the schema may be a stranger to whoever runs the harness.
const PATTERN_BYTES: usize = 64 * 1024;

/// The regular expression of a `pattern`, which is found anywhere in a text.
/// JSON Schema takes the syntax of ECMAScript. The part of it that a search
/// in linear time has no form for, such as a back reference, is not
/// supported, and neither is a pattern of more than `PATTERN_BYTES`. `\s` is
/// the white space of ASCII.
fn expression(value: &Value) -> Option<Regex> {
    RegexBuilder::new(value.as_str()?)
        .size_limit(PATTERN_BYTES)
        .build()
        .ok()
}

/// The first keyword of `schema` that the check does not apply, with where
/// it is.
pub(crate) fn unsupported(schema: &Value) -> Option<String> {
    fn walk<'a>(
        schema: &'a Value,
        at: &str,
        positions: &mut HashSet<String>,
        pending: &mut Vec<(&'a str, String)>,
    ) -> Option<String> {
        positions.insert(format!("#{at}"));
        let object = match schema {
            Value::Bool(_) => return None,
            Value::Object(object) => object,
            _ => return Some(format!("{at}: a schema is an object or a boolean")),
        };
        for (keyword, value) in object {
            let below = format!("{at}/{keyword}");
            if !well_formed(keyword, value) {
                return Some(format!("{below}: the keyword's value is not of its form"));
            }
            let found = match keyword.as_str() {
                name if name == "properties" || DEFINITIONS.contains(&name) => value
                    .as_object()
                    .into_iter()
                    .flatten()
                    .find_map(|(name, member)| {
                        let name = name.replace('~', "~0").replace('/', "~1");
                        walk(member, &format!("{below}/{name}"), positions, pending)
                    }),
                "items" | "additionalProperties" | "not" => walk(value, &below, positions, pending),
                "anyOf" | "oneOf" | "allOf" => {
                    value.as_array().into_iter().flatten().enumerate().find_map(
                        |(index, member)| {
                            walk(member, &format!("{below}/{index}"), positions, pending)
                        },
                    )
                }
                "$ref" => {
                    pending.push((value.as_str().unwrap(), below));
                    None
                }
                keyword if KEYWORDS.contains(&keyword) || ANNOTATIONS.contains(&keyword) => None,
                _ => Some(below),
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    // Only schema positions participate in rebasing. Check references after
    // the walk so forward and recursive references can name any such position.
    let mut positions = HashSet::new();
    let mut pending = Vec::new();
    if let Some(problem) = walk(schema, "", &mut positions, &mut pending) {
        return Some(problem);
    }
    for (reference, at) in pending {
        if !positions.contains(reference) {
            return Some(format!("{at}: expected a local schema reference"));
        }
    }
    None
}

/// Whether the value of a keyword the check applies has the form the
/// keyword takes. A keyword of another form constrains nothing the check
/// could hold a value to, so a schema that holds one is unsupported.
fn well_formed(keyword: &str, value: &Value) -> bool {
    let schema = |value: &Value| value.is_object() || value.is_boolean();
    match keyword {
        "type" => match value {
            Value::String(_) => true,
            Value::Array(names) => names.iter().all(Value::is_string),
            _ => false,
        },
        "enum" => value.is_array(),
        "properties" => value
            .as_object()
            .is_some_and(|members| members.values().all(schema)),
        "required" => value
            .as_array()
            .is_some_and(|names| names.iter().all(Value::is_string)),
        "additionalProperties" | "items" | "not" => schema(value),
        "minProperties" | "maxProperties" | "minItems" | "maxItems" | "minLength" | "maxLength" => {
            value.is_u64()
        }
        "pattern" => expression(value).is_some(),
        "minimum" | "maximum" | "exclusiveMinimum" | "exclusiveMaximum" => value.is_number(),
        "anyOf" | "oneOf" | "allOf" => value
            .as_array()
            .is_some_and(|members| !members.is_empty() && members.iter().all(schema)),
        "$ref" => value.is_string(),
        keyword if DEFINITIONS.contains(&keyword) => value
            .as_object()
            .is_some_and(|members| members.values().all(schema)),
        _ => true,
    }
}

/// The order of two JSON numbers, compared exactly: an integer is not
/// rounded to the nearest float, so integers above 2^53 that differ
/// compare as different.
fn compare(a: &Number, b: &Number) -> Option<Ordering> {
    let integer = |number: &Number| {
        number
            .as_i64()
            .map(i128::from)
            .or_else(|| number.as_u64().map(i128::from))
    };
    match (integer(a), integer(b)) {
        (Some(a), Some(b)) => Some(a.cmp(&b)),
        (Some(a), None) => against_float(a, b.as_f64()?),
        (None, Some(b)) => against_float(b, a.as_f64()?).map(Ordering::reverse),
        (None, None) => a.as_f64()?.partial_cmp(&b.as_f64()?),
    }
}

/// The order of the integer `integer` and the float `float`, exactly.
fn against_float(integer: i128, float: f64) -> Option<Ordering> {
    if float.is_nan() {
        return None;
    }
    // Every i128 lies strictly between these two floats.
    const ABOVE: f64 = 1.8e38;
    if float >= ABOVE {
        return Some(Ordering::Less);
    }
    if float <= -ABOVE {
        return Some(Ordering::Greater);
    }
    let floor = float.floor();
    match integer.cmp(&(floor as i128)) {
        Ordering::Equal if float > floor => Some(Ordering::Less),
        order => Some(order),
    }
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
        if let Value::Number(number) = value {
            let order = |keyword: &str| {
                object
                    .get(keyword)
                    .and_then(Value::as_number)
                    .and_then(|bound| compare(number, bound))
            };
            if order("minimum") == Some(Ordering::Less)
                || order("exclusiveMinimum").is_some_and(|order| order != Ordering::Greater)
            {
                found.push(format!("{place}: is below the minimum"));
            }
            if order("maximum") == Some(Ordering::Greater)
                || order("exclusiveMaximum").is_some_and(|order| order != Ordering::Less)
            {
                found.push(format!("{place}: is above the maximum"));
            }
        }
        // A count is compared as a whole number.
        let bound = |keyword: &str| object.get(keyword).and_then(Value::as_u64);
        if let Some(text) = value.as_str() {
            let length = text.chars().count() as u64;
            if bound("minLength").is_some_and(|minimum| length < minimum) {
                found.push(format!("{place}: is shorter than the least length"));
            }
            if bound("maxLength").is_some_and(|maximum| length > maximum) {
                found.push(format!("{place}: is longer than the greatest length"));
            }
            if let Some(pattern) = object.get("pattern")
                && !expression(pattern).is_some_and(|pattern| pattern.is_match(text))
            {
                found.push(format!("{place}: does not match the schema's `pattern`"));
            }
        }
        if let Some(items) = value.as_array() {
            let length = items.len() as u64;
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
            let length = members.len() as u64;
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
                    // The member's name is the model's text, so the place
                    // is stated and the name is not.
                    None => match object.get("additionalProperties") {
                        None => {}
                        Some(Value::Bool(false)) => {
                            found.push(format!("{place}: holds a member the schema does not list"))
                        }
                        Some(schema) => self.walk(schema, member, &format!("{at}/*"), 0, found),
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
            "properties": { "names": { "type": "array", "uniqueItems": true } },
        });

        assert_eq!(
            unsupported(&schema),
            Some("/properties/names/uniqueItems".into())
        );
        assert_eq!(
            unsupported(&json!({ "description": "x", "format": "uri" })),
            None
        );
        assert_eq!(
            unsupported(&json!({ "$ref": "https://example.com/schema" })),
            Some("/$ref: expected a local schema reference".into())
        );
    }

    #[test]
    fn references_can_only_target_schema_positions() {
        for map in ["$defs", "definitions"] {
            let literal = json!({ "$ref": "#/properties/result" });
            let mut schema = json!({
                "properties": { "result": true },
                (map): { "A": {
                    "default": literal, "const": literal, "enum": [literal], "examples": [literal],
                    "properties": { "default": { "anyOf": [true] } }
                } },
                "$ref": format!("#/{map}/A/properties/default/anyOf/0"),
            });
            assert_eq!(unsupported(&schema), None);
            for path in ["default", "const", "enum/0", "examples/0"] {
                schema["$ref"] = json!(format!("#/{map}/A/{path}"));
                assert_eq!(
                    unsupported(&schema),
                    Some("/$ref: expected a local schema reference".into())
                );
            }
        }
    }

    #[test]
    fn admission_accepts_mutually_recursive_references() {
        let schema = json!({
            "$ref": "#/$defs/A",
            "$defs": {
                "A": { "properties": { "child": { "$ref": "#/$defs/B" } } },
                "B": { "properties": { "parent": { "$ref": "#/$defs/A" } } },
            },
        });
        assert_eq!(unsupported(&schema), None);
    }

    #[test]
    fn what_does_not_match_holds_no_word_of_the_value() {
        let schema = json!({
            "properties": { "loaves": { "type": "integer" } },
            "additionalProperties": { "properties": { "count": { "type": "integer" } } },
        });
        assert_eq!(
            check(
                &schema,
                &json!({ "loaves": "forty", "rye bread": { "count": "seven" } })
            )
            .unwrap_err(),
            [
                "/loaves: is not of the type `integer`",
                "/*/count: is not of the type `integer`"
            ]
        );
    }

    #[test]
    fn a_text_is_held_to_its_pattern() {
        let schema = json!({ "properties": {
            "loaf": { "type": "string", "pattern": "^loaf:\\S+$" },
            "color": { "pattern": "#[0-9a-f]{6}" },
        } });
        assert_eq!(unsupported(&schema), None);
        // A pattern without anchors is found anywhere, and holds only a text.
        for value in [
            json!({ "loaf": "loaf:rye", "color": "crust #c08040" }),
            json!({ "color": 7 }),
        ] {
            assert_eq!(check(&schema, &value), Ok(()), "{value}");
        }
        for loaf in ["loaf:", "loaf:rye bread", "a loaf:rye", "loaf:rye\n"] {
            assert_eq!(
                check(&schema, &json!({ "loaf": loaf })).unwrap_err(),
                ["/loaf: does not match the schema's `pattern`"]
            );
        }
    }

    #[test]
    fn a_pattern_that_compiles_to_too_much_is_not_supported() {
        for pattern in ["^sha256:[0-9a-f]{64}$", "^[A-Za-z0-9][A-Za-z0-9.-]{0,254}$"] {
            assert_eq!(unsupported(&json!({ "pattern": pattern })), None);
        }
        for pattern in ["(a{100}){100}", "((a{9}){9}){9}{9}"] {
            // Each is a pattern that would compile without the limit.
            assert!(Regex::new(pattern).is_ok(), "{pattern}");
            assert_eq!(
                unsupported(&json!({ "pattern": pattern })),
                Some("/pattern: the keyword's value is not of its form".into())
            );
        }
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

    #[test]
    fn numbers_are_compared_exactly() {
        let at_least = json!({ "type": "integer", "minimum": 9007199254740993_u64 });
        assert!(check(&at_least, &json!(9007199254740992_u64)).is_err());
        assert_eq!(check(&at_least, &json!(9007199254740993_u64)), Ok(()));
        let below = json!({ "exclusiveMaximum": 9007199254740993_u64 });
        assert!(check(&below, &json!(9007199254740993_u64)).is_err());
        assert_eq!(check(&below, &json!(9007199254740992_u64)), Ok(()));
        // An integer and a float compare as numbers.
        assert!(check(&json!({ "minimum": 1.5 }), &json!(1)).is_err());
        assert_eq!(check(&json!({ "minimum": 1.5 }), &json!(2)), Ok(()));
        assert!(check(&json!({ "maximum": 2 }), &json!(2.25)).is_err());
        assert!(check(&json!({ "exclusiveMinimum": -1 }), &json!(-1.0)).is_err());
    }

    #[test]
    fn a_keyword_whose_value_is_not_of_its_form_is_unsupported() {
        for schema in [
            json!({ "anyOf": "bad" }),
            json!({ "oneOf": [] }),
            json!({ "allOf": [1] }),
            json!({ "properties": "bad" }),
            json!({ "properties": { "a": 1 } }),
            json!({ "required": [1] }),
            json!({ "type": 1 }),
            json!({ "enum": "a" }),
            json!({ "minLength": -1 }),
            json!({ "maxItems": 1.5 }),
            json!({ "minimum": "1" }),
            json!({ "pattern": 1 }),
            json!({ "pattern": "(" }),
            json!({ "pattern": "(a)\\1" }),
            json!({ "items": 1 }),
            json!({ "$defs": { "a": 1 } }),
            json!({ "properties": { "a": { "anyOf": "bad" } } }),
        ] {
            assert!(unsupported(&schema).is_some(), "{schema}");
        }
    }
}
