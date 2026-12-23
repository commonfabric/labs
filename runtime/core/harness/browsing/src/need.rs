//! A stated need (CFC §13.13.19.13, BD31 and BD32; agent browsing,
//! "The declassifiers and the release"): what the task needs of the person's,
//! at what precision, in what form, for what, and to where. Code checks the
//! form a need states and splits a released value by it: its closed forms
//! are read, and every other string travels by reference.

use serde_json::{Map, Value, json};

/// Where a need's value goes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum To {
    /// Every site the task visits (R-need).
    Task,
    /// One site (R-declassify).
    Site(String),
}

/// A need, as the stating agent wrote it.
#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    pub what: String,
    pub level: String,
    pub schema: Value,
    pub why: String,
    pub to: To,
    /// A site whose signed-in session shows the value (BD36).
    pub at: Option<String>,
}

impl Need {
    /// The need an agent stated, where its schema is one code can check,
    /// with each card number in its words or its schema replaced by words
    /// that say one was there (AGENT-59). A need for a date at the level of
    /// its month or its year has no schema of a whole date, since code
    /// reduces the date to a part of one (BD32).
    pub fn read(input: &Value) -> Option<Self> {
        let text = |name: &str| input[name].as_str().map(without_cards);
        let to = match &input["to"] {
            Value::String(task) if task == "task" => To::Task,
            Value::Object(to) => To::Site(to.get("site")?.as_str().filter(|s| site(s))?.to_owned()),
            _ => return None,
        };
        let at = match &input["at"] {
            Value::Null => None,
            at => Some(at["site"].as_str().filter(|s| site(s))?.to_owned()),
        };
        let need = Self {
            what: text("what")?,
            level: text("level")?,
            schema: masked(&input["schema"]),
            why: text("why")?,
            to,
            at,
        };
        let whole_date = need.schema["format"] == "date";
        (checked(&need.schema) && !(whole_date && date_part(&need.level).is_some())).then_some(need)
    }

    /// The need as its evidence holds it.
    pub fn value(&self) -> Value {
        json!({
            "what": self.what, "level": self.level, "schema": self.schema, "why": self.why,
            "to": match &self.to { To::Task => json!("task"), To::Site(site) => json!({"site": site}) },
            "at": self.at.as_ref().map(|site| json!({"site": site})),
        })
    }
}

/// Whether `schema` is one code relies on: it admits no property or item it
/// does not name, every string in it states a maximum length or is one of a
/// list, and it states nothing [`fits`] does not check beyond a title and a
/// description (§13.13.19.13, "The schema").
pub fn checked(schema: &Value) -> bool {
    let has = |key: &str| schema.get(key).is_some();
    let (keys, sound): (&[&str], bool) = match schema["type"].as_str() {
        Some("boolean" | "number" | "integer") => (&[], true),
        Some("string") => (
            &["maxLength", "enum", "format"],
            (schema["maxLength"].is_u64() || !has("maxLength") && listed(schema))
                && (!has("enum") || listed(schema))
                && (!has("format") || schema["format"] == "date"),
        ),
        Some("array") => (
            &["maxItems", "items"],
            schema["maxItems"].is_u64() && checked(&schema["items"]),
        ),
        Some("object") => (
            &["properties", "required", "additionalProperties"],
            schema["additionalProperties"] == json!(false)
                && schema["properties"]
                    .as_object()
                    .is_some_and(|p| p.values().all(checked))
                && (!has("required")
                    || schema["required"]
                        .as_array()
                        .is_some_and(|r| r.iter().all(Value::is_string))),
        ),
        _ => return false,
    };
    sound
        && schema.as_object().is_some_and(|o| {
            o.keys().all(|k| {
                matches!(k.as_str(), "type" | "title" | "description") || keys.contains(&k.as_str())
            })
        })
}

fn listed(schema: &Value) -> bool {
    schema["enum"]
        .as_array()
        .is_some_and(|e| !e.is_empty() && e.iter().all(Value::is_string))
}

/// Whether a value of `schema` is a closed form, which an agent may read: a
/// boolean, a number, a date, one string from a list, and a record or a list
/// of these.
pub fn closed(schema: &Value) -> bool {
    match schema["type"].as_str() {
        Some("boolean" | "number" | "integer") => true,
        Some("string") => listed(schema) || schema["format"] == "date",
        Some("array") => closed(&schema["items"]),
        Some("object") => schema["properties"]
            .as_object()
            .is_some_and(|p| p.values().all(closed)),
        _ => false,
    }
}

/// Whether `value` has the form `schema`, a schema [`checked`] admits,
/// states.
pub fn fits(schema: &Value, value: &Value) -> bool {
    match (schema["type"].as_str(), value) {
        (Some("boolean"), Value::Bool(_)) => true,
        (Some("number"), Value::Number(_)) => true,
        (Some("integer"), Value::Number(n)) => n.is_i64() || n.is_u64(),
        (Some("string"), Value::String(text)) => {
            schema["enum"].as_array().is_none_or(|e| e.contains(value))
                && (schema["format"] != "date" || date(text))
                && schema["maxLength"]
                    .as_u64()
                    .is_none_or(|max| text.chars().count() as u64 <= max)
        }
        (Some("array"), Value::Array(items)) => {
            schema["maxItems"]
                .as_u64()
                .is_some_and(|max| items.len() as u64 <= max)
                && items.iter().all(|item| fits(&schema["items"], item))
        }
        (Some("object"), Value::Object(fields)) => {
            let required = schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str);
            fields.iter().all(|(name, field)| {
                schema["properties"]
                    .get(name)
                    .is_some_and(|s| fits(s, field))
            }) && required.into_iter().all(|name| fields.contains_key(name))
        }
        _ => false,
    }
}

/// `value` of `schema` with each string that is no closed form taken out:
/// the value with a position number in its place, and each string with its
/// JSON Pointer, in order.
pub fn split(schema: &Value, value: &Value) -> (Value, Vec<(String, String)>) {
    let mut strings = Vec::new();
    let shown = walk(schema, value, String::new(), &mut strings);
    (shown, strings)
}

fn walk(schema: &Value, value: &Value, at: String, strings: &mut Vec<(String, String)>) -> Value {
    match value {
        Value::String(text) if !closed(schema) => {
            strings.push((at, text.clone()));
            json!(strings.len() - 1)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, item)| walk(&schema["items"], item, format!("{at}/{i}"), strings))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(name, field)| {
                    let pointer = format!("{at}/{}", name.replace('~', "~0").replace('/', "~1"));
                    (
                        name.clone(),
                        walk(&schema["properties"][name], field, pointer, strings),
                    )
                })
                .collect::<Map<_, _>>(),
        ),
        other => other.clone(),
    }
}

/// `text` with each payment card number in it replaced by words that say
/// one was there: a number in words the person did not consent to, which
/// no consent holds and nothing enters (AGENT-59).
pub fn without_cards(text: &str) -> String {
    harness_records::cards::replaced(text, |_| "[a card number was here]".to_owned())
}

/// The part of a date that `level` asks for, where code has a rule for it:
/// its month or its year (BD32).
fn date_part(level: &str) -> Option<usize> {
    let level = level.trim().to_ascii_lowercase();
    match level.strip_prefix("the ").unwrap_or(&level) {
        "month" => Some(7),
        "year" => Some(4),
        _ => None,
    }
}

/// `value` reduced to `level` by code, where code has a rule for its form
/// and the level: a date to its month, as `YYYY-MM`, or to its year, as
/// `YYYY` (BD32). The rules are a way to reduce, and no list of what may be
/// released.
pub fn reduced(level: &str, value: &Value) -> Option<Value> {
    let text = value.as_str().filter(|text| date(text))?;
    Some(Value::String(text[..date_part(level)?].to_owned()))
}

/// `value` at a need's `level`, with the evidence of that (BD32): reduced by
/// code where code has a rule for its form, and otherwise as `by` wrote it
/// from what `input` digests. A value already at the level keeps it.
pub fn generalized(
    level: &str,
    value: Value,
    by: &str,
    input: &str,
) -> (Value, commonfabric_core_kernel::IntegrityAtom) {
    let digest = |v: &Value| {
        harness_records::Digest::of(v.to_string().as_bytes())
            .as_str()
            .to_owned()
    };
    let (value, by, input_digest) = match reduced(level, &value) {
        Some(reduced) => {
            let input = digest(&value);
            (reduced, "code", input)
        }
        None => (value, by, input.to_owned()),
    };
    let atom = commonfabric_core_kernel::IntegrityAtom::Generalized {
        level: level.to_owned(),
        by: by.to_owned(),
        input_digest,
        value_digest: digest(&value),
    };
    (value, atom)
}

/// The kind of a value of `schema`, in words code fixes, which name nothing
/// its author wrote.
pub fn kind_of(schema: &Value) -> &'static str {
    match schema["type"].as_str() {
        Some("boolean") => "a yes or no",
        Some("number" | "integer") => "a number",
        Some("string") if schema["format"] == "date" => "a calendar date",
        Some("string") => "a string",
        Some("array") => "a list",
        _ => "a record",
    }
}

/// `value` of `schema` as it goes to the task: each card number in its
/// strings replaced by words that say one was there (AGENT-59); None where
/// a closed form of it holds one, since no words could take that form's
/// place.
pub fn for_task(schema: &Value, value: &Value) -> Option<Value> {
    let (shown, _) = split(schema, value);
    if !harness_records::cards::numbers_in(&shown.to_string()).is_empty() {
        return None;
    }
    Some(masked(value))
}

fn masked(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(without_cards(text)),
        Value::Array(items) => Value::Array(items.iter().map(masked).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| (without_cards(k), masked(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Whether every value `value` holds is a string.
pub fn only_strings(value: &Value) -> bool {
    match value {
        Value::String(_) => true,
        Value::Array(items) => items.iter().all(only_strings),
        Value::Object(fields) => fields.values().all(only_strings),
        _ => false,
    }
}

/// `YYYY-MM-DD`, with a month and a day that can be.
pub(crate) fn date(text: &str) -> bool {
    let b = text.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    let number = |r: std::ops::Range<usize>| text[r].parse::<u32>().unwrap_or(0);
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && digits(0..4)
        && digits(5..7)
        && digits(8..10)
        && (1..=12).contains(&number(5..7))
        && (1..=days_in(number(0..4), number(5..7))).contains(&number(8..10))
}

/// The number of days in `month`, from 1 to 12, of `year`.
fn days_in(year: u32, month: u32) -> u32 {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    [
        31,
        28 + u32::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ][month as usize - 1]
}

/// An `https` site as the host names one: a scheme and a lowercase ASCII
/// host of dot-separated labels, and nothing else.
pub(crate) fn site(text: &str) -> bool {
    text.strip_prefix("https://").is_some_and(|host| {
        host.len() <= 253
            && host.contains('.')
            && host.split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn need(schema: Value, to: Value) -> Value {
        json!({"what": "where the person works", "level": "postal code", "schema": schema,
               "why": "find a dentist near it", "to": to})
    }

    #[test]
    fn a_need_states_a_form_code_can_check_and_a_destination() {
        let postal = json!({"type": "string", "maxLength": 12});
        let read = Need::read(&need(postal.clone(), json!("task"))).unwrap();
        assert_eq!(read.to, To::Task);
        assert_eq!(
            Need::read(&need(postal, json!({"site": "https://dentist.example"})))
                .unwrap()
                .to,
            To::Site("https://dentist.example".into())
        );
        for schema in [
            json!({"type": "string"}),
            json!({"type": "object", "properties": {"a": {"type": "boolean"}}}),
            json!({"type": "array", "items": {"type": "boolean"}}),
            json!({"type": "object", "additionalProperties": false,
                   "properties": {"a": {"type": "string"}}}),
            // Keywords no code checks would state a narrower form than goes.
            json!({"type": "string", "maxLength": 12, "pattern": "^[0-9]{5}$"}),
            json!({"type": "string", "maxLength": 12, "format": "email"}),
            json!({"type": "string", "maxLength": "12"}),
            json!({"type": "integer", "minimum": 0}),
            json!({"type": "integer", "enum": [1, 2]}),
            json!({"type": "array", "maxItems": 2, "minItems": 1, "items": {"type": "boolean"}}),
            json!({"type": "object", "additionalProperties": false, "required": "a",
                   "properties": {"a": {"type": "boolean"}}}),
        ] {
            assert_eq!(
                Need::read(&need(schema.clone(), json!("task"))),
                None,
                "{schema}"
            );
        }
        assert_eq!(
            Need::read(&need(json!({"type": "boolean"}), json!("everywhere"))),
            None
        );
        let described = json!({"type": "object", "additionalProperties": false,
            "title": "Where", "description": "Near work",
            "required": ["near"], "properties": {"near": {"type": "boolean"}}});
        assert!(Need::read(&need(described, json!("task"))).is_some());
    }

    #[test]
    fn a_need_names_only_an_https_site_as_its_destination_or_source() {
        let boolean = json!({"type": "boolean"});
        let site = "https://dentist.example";
        let mut at = need(boolean.clone(), json!("task"));
        at["at"] = json!({"site": site});
        assert_eq!(Need::read(&at).unwrap().at.as_deref(), Some(site));
        for site in [
            "http://dentist.example",
            "https://dentist.example/?q=1",
            "https://Dentist.example",
            "dentist.example",
        ] {
            assert_eq!(
                Need::read(&need(boolean.clone(), json!({"site": site}))),
                None,
                "{site}"
            );
            at["at"] = json!({"site": site});
            assert_eq!(Need::read(&at), None, "{site}");
        }
        at["at"] = json!("https://dentist.example");
        assert_eq!(Need::read(&at), None);
    }

    #[test]
    fn a_need_keeps_no_card_number_in_its_schema_keys() {
        let schema = json!({"type": "object", "additionalProperties": false,
            "properties": {"4111 1111 1111 1111": {"type": "boolean"}}});
        let read = Need::read(&need(schema, json!("task"))).unwrap();
        assert!(harness_records::cards::numbers_in(&read.value().to_string()).is_empty());
    }

    #[test]
    fn a_value_for_the_task_shows_no_card_number() {
        let schema = json!({"type": "object", "additionalProperties": false, "properties": {
            "note": {"type": "string", "maxLength": 100}, "n": {"type": "integer"}}});
        assert_eq!(
            for_task(
                &schema,
                &json!({"note": "card 4111 1111 1111 1111", "n": 2})
            ),
            Some(json!({"note": "card [a card number was here]", "n": 2}))
        );
        assert_eq!(
            for_task(&schema, &json!({"note": "", "n": 4111111111111111u64})),
            None
        );
    }

    #[test]
    fn a_string_of_the_date_format_fits_only_as_a_date() {
        let schema = json!({"type": "string", "maxLength": 500, "format": "date"});
        for text in ["2027-01-31", "2028-02-29", "2000-02-29", "2027-12-31"] {
            assert!(fits(&schema, &json!(text)), "{text}");
        }
        for text in [
            "Dear Alice, your mail body",
            "2027-13-01",
            "2027-1-31",
            "2027-00-10",
            "2027-01-00",
            "2027-02-29",
            "2027-02-31",
            "2027-04-31",
            "1900-02-29",
            "+027-01-31",
        ] {
            assert!(!fits(&schema, &json!(text)), "{text}");
        }
    }

    #[test]
    fn a_value_shows_its_closed_forms_and_hands_its_strings_by_reference() {
        let schema = json!({"type": "object", "additionalProperties": false, "properties": {
            "near": {"type": "boolean"},
            "zone": {"type": "string", "enum": ["north", "south"]},
            "postal": {"type": "string", "maxLength": 12},
            "streets": {"type": "array", "maxItems": 2, "items": {"type": "string", "maxLength": 40}}}});
        let (shown, strings) = split(
            &schema,
            &json!({"near": true, "zone": "north", "postal": "SW1A 1AA", "streets": ["Rye Lane", "Mill Road"]}),
        );
        assert_eq!(
            shown,
            json!({"near": true, "zone": "north", "postal": 0, "streets": [1, 2]})
        );
        assert_eq!(
            strings,
            [
                ("/postal".to_string(), "SW1A 1AA".to_string()),
                ("/streets/0".to_string(), "Rye Lane".to_string()),
                ("/streets/1".to_string(), "Mill Road".to_string()),
            ]
        );
    }
}
