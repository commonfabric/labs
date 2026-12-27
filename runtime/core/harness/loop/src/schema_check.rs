//! A check of a JSON value against a JSON Schema, for a tool's input, a
//! run's result, and a child's return (AGENT-14, AGENT-16, AGENT-42).
//!
//! The check applies the keywords listed in [`KEYWORDS`]. A schema that
//! holds another keyword that constrains a value cannot be checked, and
//! [`unsupported`] finds it, so that a session is not offered a tool whose
//! inputs the loop could not hold to their schema.
//!
//! What a check costs depends on the value too. A check of a supported schema
//! that reaches the bound on its steps ([`STEPS`]) or on the text it searches
//! ([`SEARCHED_BYTES`]) refuses the value, and says which bound it reached.

use std::{cell::Cell, cmp::Ordering, collections::HashSet};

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

/// The names that a `type` can hold.
const TYPES: &[&str] = &[
    "object", "array", "string", "boolean", "null", "number", "integer",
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

/// How many steps one check takes at most. A step is a value held to a
/// schema, with the keywords that take the same time for each value. It is
/// also a member of an object, a name in a `required` or a `type`, a pair of
/// values that `enum` or `const` compares, or `STEP_BYTES` of a text that one
/// of these reads.
///
/// References that branch lead to one place on many paths, so a short schema
/// can ask for more steps than a check could ever take.
const STEPS: usize = 1 << 20;
const STEP_BYTES: usize = 1024;

/// The steps that `value` takes by itself wherever it is held to a schema.
fn size(value: &Value) -> usize {
    match value {
        Value::String(text) => text.len() / STEP_BYTES,
        Value::Object(members) => members.keys().map(|name| 1 + name.len() / STEP_BYTES).sum(),
        _ => 0,
    }
}

/// How many of the places that do not match a check names: the first ones. A
/// short schema can have more of them than there is memory for their texts.
pub(crate) const NAMED: usize = 16;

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

/// How much text the patterns of a schema are searched for in, in one check,
/// in bytes. A text counts once for each pattern.
const SEARCHED_BYTES: usize = 64 * 1024;

/// What a search counts at least, since it compiles the pattern.
const SEARCH_LEAST_BYTES: usize = 16;

/// The characters of ECMAScript's `\s`, as members of a class.
const SPACE: &str = concat!(
    r"\t-\r\x20\xA0\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}",
    r"\x{202F}\x{205F}\x{3000}\x{FEFF}"
);

/// The characters of ECMAScript's `\S`: all that `SPACE` does not hold.
const NOT_SPACE: &str = concat!(
    r"\x00-\x08\x0E-\x1F\x21-\x9F\xA1-\x{167F}\x{1681}-\x{1FFF}",
    r"\x{200B}-\x{2027}\x{202A}-\x{202E}\x{2030}-\x{205E}",
    r"\x{2060}-\x{2FFF}\x{3001}-\x{FEFE}\x{FF00}-\x{10FFFF}"
);

/// The regular expression of a `pattern`, which is found anywhere in a text.
/// JSON Schema takes the syntax of ECMAScript. The part of it that a search
/// in linear time has no form for, such as a back reference, is not
/// supported, and neither is a pattern of more than `PATTERN_BYTES`.
fn expression(value: &Value) -> Option<Regex> {
    let pattern = value.as_str()?;
    let compiled = |pattern: &str| {
        RegexBuilder::new(pattern)
            .size_limit(PATTERN_BYTES)
            .build()
            .ok()
    };
    // A pattern with a class as the end of a range is refused as it stands.
    // Written out, the range could end at the first member of the class.
    compiled(pattern)?;
    compiled(&written_out(pattern)?)
}

/// `pattern` with `\s`, `\S`, and `.` written out as the characters they stand
/// for in ECMAScript, since `regex-lite` reads them otherwise. It also reads a
/// `[` in brackets otherwise, and a `]` that is the first member of a class. A
/// pattern that holds one of these has no form here.
fn written_out(pattern: &str) -> Option<String> {
    let mut written = String::with_capacity(pattern.len());
    let mut in_class = false;
    let mut rest = pattern.chars().peekable();
    while let Some(next) = rest.next() {
        match next {
            '\\' => {
                let members = match rest.next()? {
                    's' => SPACE,
                    'S' => NOT_SPACE,
                    escaped => {
                        written.extend(['\\', escaped]);
                        continue;
                    }
                };
                if in_class {
                    written.push_str(members);
                } else {
                    written.extend(["[", members, "]"]);
                }
            }
            '.' if !in_class => written.push_str(r"[^\n\r\x{2028}\x{2029}]"),
            '[' if in_class => return None,
            '[' => {
                in_class = true;
                written.push('[');
                written.extend(rest.next_if_eq(&'^'));
                if rest.peek() == Some(&']') {
                    return None;
                }
            }
            _ => {
                in_class &= next != ']';
                written.push(next);
            }
        }
    }
    Some(written)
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
    let type_name = |value: &Value| value.as_str().is_some_and(|name| TYPES.contains(&name));
    match keyword {
        "type" => match value {
            Value::Array(names) => names.iter().all(type_name),
            name => type_name(name),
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

/// Checks `value` against `schema`, and returns the first [`NAMED`] of what
/// does not match, each with the JSON Pointer of the place. A check that could
/// not decide returns one text, which says why: it reached a bound, or it met
/// a part of the schema that [`unsupported`] finds. The texts hold names of
/// the schema and none of the value's content.
pub(crate) fn check(schema: &Value, value: &Value) -> Result<(), Vec<String>> {
    check_within(STEPS, schema, value)
}

fn check_within(most_steps: usize, schema: &Value, value: &Value) -> Result<(), Vec<String>> {
    let mut found = Found::default();
    let check = Check {
        root: schema,
        searched: Cell::new(0),
        steps: Cell::new(0),
        most_steps,
    };
    if let Err(Unchecked(why)) = check.walk(schema, value, "", 0, &mut found) {
        return Err(vec![why]);
    }
    if found.0.is_empty() {
        Ok(())
    } else {
        Err(found.0)
    }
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

/// Why the check could not decide whether the value matches, with the place.
/// This is not a mismatch, which inside a `not` or a `oneOf` lets the value
/// match, so it ends the whole check and refuses the value.
struct Unchecked(String);

/// The first `NAMED` of what does not match.
#[derive(Default)]
struct Found(Vec<String>);

impl Found {
    fn push(&mut self, mismatch: std::fmt::Arguments) {
        if self.0.len() < NAMED {
            self.0.push(mismatch.to_string());
        }
    }
}

struct Check<'a> {
    root: &'a Value,
    /// How much text the patterns were searched for in, in bytes.
    searched: Cell<usize>,
    /// How many steps the check took, and how many it may take.
    steps: Cell<usize>,
    most_steps: usize,
}

impl Check<'_> {
    fn step(&self, steps: usize, place: &str) -> Result<(), Unchecked> {
        self.steps.set(self.steps.get().saturating_add(steps));
        if self.steps.get() > self.most_steps {
            return Err(Unchecked(format!(
                "{place}: needs more than {} steps to check",
                self.most_steps
            )));
        }
        Ok(())
    }

    /// Whether two JSON values are equal as JSON Schema compares them: a
    /// number by its value, so that `1` and `1.0` are equal, an array by its
    /// items in order, and an object by its members in any order.
    fn equal(&self, a: &Value, b: &Value, place: &str) -> Result<bool, Unchecked> {
        self.step(1, place)?;
        match (a, b) {
            (Value::String(a), Value::String(b)) if a.len() == b.len() => {
                self.step(a.len() / STEP_BYTES, place)?;
                Ok(a == b)
            }
            (Value::Number(a), Value::Number(b)) => Ok(compare(a, b) == Some(Ordering::Equal)),
            (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
                for (a, b) in a.iter().zip(b) {
                    if !self.equal(a, b, place)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            (Value::Object(a), Value::Object(b)) if a.len() == b.len() => {
                for (name, a) in a {
                    self.step(name.len() / STEP_BYTES, place)?;
                    match b.get(name) {
                        Some(b) if self.equal(a, b, place)? => {}
                        _ => return Ok(false),
                    }
                }
                Ok(true)
            }
            _ => Ok(a == b),
        }
    }

    fn matches(
        &self,
        schema: &Value,
        value: &Value,
        at: &str,
        depth: u32,
    ) -> Result<bool, Unchecked> {
        let mut found = Found::default();
        self.walk(schema, value, at, depth, &mut found)?;
        Ok(found.0.is_empty())
    }

    /// Adds to `found` what of `value` does not match `schema`. `depth`
    /// counts the references followed since the walk last moved into the
    /// value.
    fn walk(
        &self,
        schema: &Value,
        value: &Value,
        at: &str,
        depth: u32,
        found: &mut Found,
    ) -> Result<(), Unchecked> {
        let place = if at.is_empty() { "the value" } else { at };
        let unchecked = |why: &str| Err(Unchecked(format!("{place}: {why}")));
        self.step(1 + size(value) + at.len() / STEP_BYTES, place)?;
        let object = match schema {
            Value::Bool(true) => return Ok(()),
            Value::Bool(false) => {
                found.push(format_args!("{place}: nothing is allowed here"));
                return Ok(());
            }
            Value::Object(object) => object,
            _ => return unchecked("the schema holds something else than a schema here"),
        };
        if let Some(reference) = object.get("$ref").and_then(Value::as_str) {
            self.step(reference.len() / STEP_BYTES, place)?;
            match referenced(self.root, reference) {
                Some(schema) if depth < REFERENCE_DEPTH => {
                    self.walk(schema, value, at, depth + 1, found)?;
                }
                _ => return unchecked("the schema's reference cannot be followed"),
            }
        }
        let type_names = object.get("type").and_then(Value::as_array);
        self.step(type_names.map_or(0, Vec::len), place)?;
        match object.get("type") {
            Some(Value::String(name)) if !type_matches(name, value) => {
                found.push(format_args!("{place}: is not of the type `{name}`"));
                return Ok(());
            }
            Some(Value::Array(names))
                if !names
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|name| type_matches(name, value)) =>
            {
                found.push(format_args!("{place}: is of none of the types allowed"));
                return Ok(());
            }
            _ => {}
        }
        if let Some(allowed) = object.get("enum").and_then(Value::as_array) {
            let mut listed = false;
            for allowed in allowed {
                if self.equal(allowed, value, place)? {
                    listed = true;
                    break;
                }
            }
            if !listed {
                found.push(format_args!("{place}: is not one of the values allowed"));
            }
        }
        if let Some(constant) = object.get("const")
            && !self.equal(constant, value, place)?
        {
            found.push(format_args!("{place}: is not the one value allowed"));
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
                found.push(format_args!("{place}: is below the minimum"));
            }
            if order("maximum") == Some(Ordering::Greater)
                || order("exclusiveMaximum").is_some_and(|order| order != Ordering::Less)
            {
                found.push(format_args!("{place}: is above the maximum"));
            }
        }
        // A count is compared as a whole number.
        let bound = |keyword: &str| object.get(keyword).and_then(Value::as_u64);
        if let Some(text) = value.as_str() {
            let length = text.chars().count() as u64;
            if bound("minLength").is_some_and(|minimum| length < minimum) {
                found.push(format_args!("{place}: is shorter than the least length"));
            }
            if bound("maxLength").is_some_and(|maximum| length > maximum) {
                found.push(format_args!("{place}: is longer than the greatest length"));
            } else if let Some(pattern) = object.get("pattern") {
                let searched = self.searched.get() + text.len().max(SEARCH_LEAST_BYTES);
                if searched > SEARCHED_BYTES {
                    return unchecked(&format!(
                        "brings the text to search for a `pattern` over {SEARCHED_BYTES} bytes"
                    ));
                }
                self.searched.set(searched);
                let Some(pattern) = expression(pattern) else {
                    return unchecked("the schema's `pattern` cannot be searched for");
                };
                if !pattern.is_match(text) {
                    found.push(format_args!(
                        "{place}: does not match the schema's `pattern`"
                    ));
                }
            }
        }
        if let Some(items) = value.as_array() {
            let length = items.len() as u64;
            if bound("minItems").is_some_and(|minimum| length < minimum) {
                found.push(format_args!(
                    "{place}: holds fewer items than the least number"
                ));
            }
            if bound("maxItems").is_some_and(|maximum| length > maximum) {
                found.push(format_args!(
                    "{place}: holds more items than the greatest number"
                ));
            }
            if let Some(schema) = object.get("items") {
                for (index, item) in items.iter().enumerate() {
                    self.walk(schema, item, &format!("{at}/{index}"), 0, found)?;
                }
            }
        }
        if let Some(members) = value.as_object() {
            let length = members.len() as u64;
            if bound("minProperties").is_some_and(|minimum| length < minimum) {
                found.push(format_args!(
                    "{place}: holds fewer members than the least number"
                ));
            }
            if bound("maxProperties").is_some_and(|maximum| length > maximum) {
                found.push(format_args!(
                    "{place}: holds more members than the greatest number"
                ));
            }
            let properties = object.get("properties").and_then(Value::as_object);
            let required = object.get("required").and_then(Value::as_array);
            for name in required.into_iter().flatten().filter_map(Value::as_str) {
                self.step(1 + name.len() / STEP_BYTES, place)?;
                if !members.contains_key(name) {
                    found.push(format_args!("{place}: lacks the member `{name}`"));
                }
            }
            for (name, member) in members {
                match properties.and_then(|properties| properties.get(name)) {
                    Some(schema) => {
                        let name = name.replace('~', "~0").replace('/', "~1");
                        self.walk(schema, member, &format!("{at}/{name}"), 0, found)?;
                    }
                    // The member's name is the model's text, so the place
                    // is stated and the name is not.
                    None => match object.get("additionalProperties") {
                        None => {}
                        Some(Value::Bool(false)) => found.push(format_args!(
                            "{place}: holds a member the schema does not list"
                        )),
                        Some(schema) => self.walk(schema, member, &format!("{at}/*"), 0, found)?,
                    },
                }
            }
        }
        let members = |keyword: &str| object.get(keyword).and_then(Value::as_array);
        if let Some(all) = members("allOf") {
            for schema in all {
                self.walk(schema, value, at, depth, found)?;
            }
        }
        if let Some(any) = members("anyOf") {
            let mut matched = false;
            for schema in any {
                // What follows the first alternative that matches decides
                // nothing, so it is not read.
                if self.matches(schema, value, at, depth)? {
                    matched = true;
                    break;
                }
            }
            if !matched {
                found.push(format_args!("{place}: matches none of the alternatives"));
            }
        }
        if let Some(one) = members("oneOf") {
            let mut matched = 0;
            for schema in one {
                matched += u32::from(self.matches(schema, value, at, depth)?);
            }
            if matched != 1 {
                found.push(format_args!(
                    "{place}: does not match exactly one alternative"
                ));
            }
        }
        if let Some(not) = object.get("not")
            && self.matches(not, value, at, depth)?
        {
            found.push(format_args!("{place}: matches what the schema excludes"));
        }
        Ok(())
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
    fn a_pattern_is_read_as_ecmascript_reads_it() {
        let found = |pattern: &str, text: &str| {
            let schema = json!({ "pattern": pattern });
            assert_eq!(unsupported(&schema), None, "{pattern}");
            check(&schema, &json!(text)).is_ok()
        };
        let every = ('\0'..='\u{3100}')
            .chain('\u{fe00}'..='\u{ffff}')
            .chain([char::MAX]);
        let space = |char: char| {
            matches!(char, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
                | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
        };
        let line_end = |char: char| matches!(char, '\n' | '\r' | '\u{2028}' | '\u{2029}');
        for (pattern, holds) in [
            (r"\s", &space as &dyn Fn(char) -> bool),
            (r"[\s]", &space),
            (r"[^\S]", &space),
            (r"\S", &|char| !space(char)),
            (r"[\S]", &|char| !space(char)),
            (r"[^\s]", &|char| !space(char)),
            (r"[\s\S]", &|_| true),
            (r"[\Sx ]", &|char| !space(char) || char == ' '),
            (".", &|char| !line_end(char)),
            (r"[.]", &|char| char == '.'),
            (r"\.", &|char| char == '.'),
        ] {
            let regex = expression(&json!(pattern)).unwrap();
            for char in every.clone() {
                let found = regex.is_match(char.encode_utf8(&mut [0; 4]));
                assert_eq!(found, holds(char), "{pattern} {char:?}");
            }
        }
        // What is around a class keeps its meaning.
        assert!(found(r"^\\s[\s\-]+\S$", "\\s \u{a0}-x"));
        assert!(!found(r"^\S+$", "rye\u{a0}bread"));
        // Forms that ECMAScript reads otherwise, and a class as the end of a
        // range, are not supported.
        for pattern in [
            "[]a]",
            "[^]a]",
            "[[:alpha:]]",
            r"[\x00-\s]",
            r"[\s-z]",
            "a\\",
        ] {
            assert_eq!(
                unsupported(&json!({ "pattern": pattern })),
                Some("/pattern: the keyword's value is not of its form".into()),
                "{pattern}"
            );
        }
    }

    #[test]
    fn the_patterns_of_a_schema_are_searched_for_in_a_bounded_text() {
        let more = "brings the text to search for a `pattern` over 65536 bytes";
        let long = "a".repeat(SEARCHED_BYTES);
        let each = json!({ "items": { "pattern": "a" } });
        assert_eq!(check(&each, &json!([long])), Ok(()));
        assert_eq!(
            check(&each, &json!([long, "a", 7])).unwrap_err(),
            [format!("/1: {more}")]
        );
        // A text counts for each pattern, wherever the pattern stands.
        let two = json!({ "pattern": "a", "allOf": [{ "pattern": "a$" }] });
        assert_eq!(check(&two, &json!("a")), Ok(()));
        assert_eq!(check(&two, &json!(long)).unwrap_err().len(), 1);
        // A short text counts more than its length.
        let many = vec!["a"; SEARCHED_BYTES / SEARCH_LEAST_BYTES + 1];
        assert_eq!(check(&each, &json!(many[1..])), Ok(()));
        assert_eq!(check(&each, &json!(many)).unwrap_err().len(), 1);
        // A text over its greatest length is refused without a search, and
        // one that no pattern is searched for in has no bound.
        let short = json!({ "items": { "maxLength": 3, "pattern": "b" } });
        assert_eq!(
            check(&short, &json!([long, "b"])).unwrap_err(),
            ["/0: is longer than the greatest length"]
        );
        assert_eq!(
            check(&json!({ "type": "string" }), &json!(long + "a")),
            Ok(())
        );
    }

    #[test]
    fn what_cannot_be_checked_is_refused_whatever_stands_around_it() {
        let long = json!("a".repeat(SEARCHED_BYTES + 1));
        let over = "brings the text to search for a `pattern` over 65536 bytes";
        let reference = "the schema's reference cannot be followed";
        for (part, value, why, offered) in [
            (json!({ "pattern": "a" }), &long, over, true),
            (
                json!({ "$ref": "#/$defs/loop" }),
                &json!(1),
                reference,
                true,
            ),
            (
                json!({ "$ref": "#/$defs/none" }),
                &json!(1),
                reference,
                false,
            ),
            (
                json!({ "pattern": "(" }),
                &json!("a"),
                "the schema's `pattern` cannot be searched for",
                false,
            ),
            (
                json!(7),
                &json!(1),
                "the schema holds something else than a schema here",
                false,
            ),
        ] {
            for around in [
                part.clone(),
                json!({ "not": part }),
                json!({ "not": { "not": part } }),
                json!({ "allOf": [true, part] }),
                json!({ "allOf": [part, false] }),
                json!({ "anyOf": [part, true] }),
                json!({ "anyOf": [false, part] }),
                json!({ "oneOf": [part, true] }),
                json!({ "oneOf": [true, part] }),
                json!({ "not": { "oneOf": [part, true] } }),
            ] {
                let schema = json!({
                    "$defs": { "loop": { "$ref": "#/$defs/loop" } },
                    "items": around,
                });
                assert_eq!(
                    check(&schema, &json!([value])).unwrap_err(),
                    [format!("/0: {why}")],
                    "{around}"
                );
                assert_eq!(unsupported(&schema).is_none(), offered, "{around}");
            }
            // An alternative that matches decides an `anyOf`, and what
            // follows it is not read.
            let schema = json!({ "anyOf": [true, part] });
            assert_eq!(check(&schema, value), Ok(()), "{part}");
        }
    }

    /// A schema of `levels` definitions in which each refers twice to the
    /// next, and the last matches nothing.
    fn branching(levels: usize) -> Value {
        let mut definitions = serde_json::Map::new();
        for level in 0..levels {
            let next = json!({ "$ref": format!("#/$defs/{}", level + 1) });
            definitions.insert(level.to_string(), json!({ "anyOf": [next, next] }));
        }
        definitions.insert(levels.to_string(), json!(false));
        json!({ "$defs": definitions, "$ref": "#/$defs/0" })
    }

    #[test]
    fn a_check_takes_a_bounded_number_of_steps() {
        // Each level doubles the steps, and the depth of the references is
        // within its own bound.
        assert_eq!(
            check(&branching(10), &json!(1)).unwrap_err(),
            ["the value: matches none of the alternatives"]
        );
        let schema = branching(REFERENCE_DEPTH as usize - 1);
        assert_eq!(unsupported(&schema), None);
        let excluded = json!({ "$defs": schema["$defs"], "not": schema });
        for schema in [&schema, &excluded] {
            assert_eq!(
                check(schema, &json!(1)).unwrap_err(),
                ["the value: needs more than 1048576 steps to check"]
            );
        }
    }

    #[test]
    fn a_step_counts_what_the_check_looks_at() {
        let text = |bytes: usize| json!("a".repeat(bytes));
        let long = "a".repeat(STEP_BYTES * 3);
        let named = json!({ &long: 1 });
        let members: serde_json::Map<_, _> = (0..5).map(|n| (n.to_string(), json!(n))).collect();
        let required: Vec<_> = members.keys().cloned().collect();
        let list = json!([1, 2, 3, 4]);
        for (schema, value, steps) in [
            (json!(true), json!(1), 1),
            (
                json!({ "$ref": "#/$defs/a", "$defs": { "a": true } }),
                json!(1),
                2,
            ),
            (
                json!({ "$ref": format!("#/$defs/{long}"), "$defs": { &long: true } }),
                json!(1),
                5,
            ),
            (json!({ "items": true }), list.clone(), 5),
            (json!({ "allOf": [true, true] }), json!(1), 3),
            (json!({ "type": ["null", "number"] }), json!(1), 3),
            (json!({ "maxLength": 9999 }), text(STEP_BYTES - 1), 1),
            (json!({ "maxLength": 9999 }), text(STEP_BYTES * 3), 4),
            (json!({}), json!(members), 6),
            (json!({}), named.clone(), 5),
            (json!({ "required": required }), json!(members), 11),
            (json!({ "required": [&long] }), named.clone(), 9),
            // The place of the member is as long as its name.
            (json!({ "properties": { &long: true } }), named.clone(), 9),
            (json!({ "const": 1 }), json!(1), 2),
            (json!({ "const": &long }), json!(long), 8),
            // Texts of different lengths differ at once.
            (json!({ "not": { "const": &long } }), json!("b"), 3),
            (json!({ "const": list }), list.clone(), 6),
            (json!({ "const": members }), json!(members), 12),
            (json!({ "const": named }), named.clone(), 10),
            (json!({ "enum": ["x", "y", list] }), list.clone(), 8),
            // What follows the first match is not read.
            (json!({ "enum": ["x", "y", list, "z"] }), list.clone(), 8),
            (json!({ "anyOf": [false, true, true] }), json!(1), 3),
        ] {
            assert_eq!(check_within(steps, &schema, &value), Ok(()), "{steps}");
            assert_eq!(
                check_within(steps - 1, &schema, &value).unwrap_err().len(),
                1,
                "{steps}"
            );
        }
    }

    #[test]
    fn a_check_names_the_first_places_that_do_not_match() {
        let schema = json!({ "items": false });
        let value = json!(vec![0; 100]);
        let places: Vec<_> = (0..NAMED)
            .map(|index| format!("/{index}: nothing is allowed here"))
            .collect();
        assert_eq!(check(&schema, &value).unwrap_err(), places);

        // Nor does it name more of one object's members.
        let names: Vec<_> = (0..100).map(|name| name.to_string()).collect();
        let lacking = check(&json!({ "required": names }), &json!({})).unwrap_err();
        assert_eq!(lacking.len(), NAMED);

        // What the check does not name is still a mismatch.
        assert_eq!(check(&json!({ "not": schema }), &value), Ok(()));
        assert_eq!(
            check(&json!({ "anyOf": [schema] }), &value).unwrap_err(),
            ["the value: matches none of the alternatives"]
        );
        let twice = json!({ "allOf": [schema, schema] });
        assert_eq!(check(&twice, &value).unwrap_err(), places);
        assert_eq!(check(&json!({ "not": twice }), &value), Ok(()));
    }

    #[test]
    fn a_number_equals_another_of_its_value() {
        let exact = 9_007_199_254_740_993_u64;
        for (a, b, equal) in [
            (json!(1), json!(1.0), true),
            (json!(-0.0), json!(0), true),
            (json!(1), json!(1.5), false),
            (json!([1, { "a": 2.0 }]), json!([1.0, { "a": 2 }]), true),
            (
                json!({ "a": 1, "b": 2 }),
                json!({ "b": 2.0, "a": 1.0 }),
                true,
            ),
            (json!([1, 2]), json!([2.0, 1.0]), false),
            (json!([1]), json!([1, 1]), false),
            (json!({ "a": 1 }), json!({ "b": 1 }), false),
            (json!({ "a": 1 }), json!({ "a": 1, "b": 1 }), false),
            (json!(1), json!("1"), false),
            (json!(1), json!(true), false),
            (json!("a"), json!("a"), true),
            (json!(null), json!(null), true),
            // An integer is not rounded. A number written with a fraction is
            // a float when it is read, so this one was rounded by then.
            (json!(exact), json!(exact - 1), false),
            (json!(exact), json!(9_007_199_254_740_992.0), false),
            (json!(exact - 1), json!(9_007_199_254_740_992.0), true),
        ] {
            for (a, b) in [(&a, &b), (&b, &a)] {
                for schema in [json!({ "const": a }), json!({ "enum": ["x", a] })] {
                    assert_eq!(check(&schema, b).is_ok(), equal, "{a} {b}");
                    let not = json!({ "not": schema });
                    assert_eq!(check(&not, b).is_ok(), !equal, "{a} {b}");
                }
            }
        }
    }

    #[test]
    fn a_type_of_another_name_is_not_supported() {
        for name in [json!("text"), json!(["string", "text"]), json!(1)] {
            let schema = json!({ "not": { "type": name } });
            assert_eq!(
                unsupported(&schema),
                Some("/not/type: the keyword's value is not of its form".into())
            );
        }
        for name in TYPES {
            assert_eq!(unsupported(&json!({ "type": name })), None);
            assert_eq!(unsupported(&json!({ "type": ["null", name] })), None);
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
