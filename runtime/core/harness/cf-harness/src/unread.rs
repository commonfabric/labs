//! What is said of a document that could not be read. A profile holds
//! secrets, and a secret written where something else belongs is the value
//! that is refused. So no value is ever said: what is said is the place, the
//! name of the field, and what belongs there (RUN-21).

use serde::de::DeserializeOwned;

/// The kinds of a decoder's error that name a field.
const NAMED: [&str; 3] = ["unknown field `", "missing field `", "duplicate field `"];

/// The field the decoder's error `error` names, where it names one: one that
/// is unknown, missing, or there twice (RUN-14).
pub(crate) fn field(error: &str) -> Option<String> {
    NAMED.iter().find_map(|named| {
        let (field, _) = error.strip_prefix(named)?.split_once('`')?;
        Some(field.to_owned())
    })
}

/// `error`, a decoder's, with no value of the document.
pub(crate) fn said(error: &serde_json::Error) -> String {
    let text = error.to_string();
    let place = format!(" at line {} column {}", error.line(), error.column());
    let text = text.strip_suffix(&place).unwrap_or(&text);
    let what = if error.is_syntax() || error.is_eof() {
        // The decoder says what it looked for, and repeats nothing.
        text.to_owned()
    } else if let Some((named, field)) = NAMED
        .iter()
        .find(|named| text.starts_with(**named))
        .zip(field(text))
    {
        format!("{named}{field}`")
    } else {
        // What the decoder expected is its own text, and comes last. A
        // refused value before it can hold anything.
        let expected = ["invalid ", "unknown variant "]
            .iter()
            .any(|kind| text.starts_with(kind))
            .then(|| text.rsplit_once(", expected "))
            .flatten();
        match expected {
            Some((_, expected)) => {
                format!("a value is not what belongs there, which is {expected}")
            }
            None => "a value is not of the form that belongs there".into(),
        }
    };
    if error.line() == 0 {
        what
    } else {
        format!("{what}, at line {} column {}", error.line(), error.column())
    }
}

/// Reads `bytes` as one document. The failure says where in the document the
/// value at fault is.
pub(crate) fn read<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    let mut reader = serde_json::Deserializer::from_slice(bytes);
    let read = serde_path_to_error::deserialize(&mut reader).map_err(|error| {
        let path = error.path().to_string();
        let said = said(error.inner());
        if path == "." {
            said
        } else {
            format!("in `{path}`, {said}")
        }
    })?;
    reader.end().map_err(|error| said(&error))?;
    Ok(read)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use harness_records::{Profile, ToolName};
    use serde_json::json;

    use super::*;

    const SECRET: &str = "a-secret-in-the-wrong-place";

    #[test]
    fn run_21_a_document_that_is_refused_shows_no_value_and_names_its_field() {
        let mut profile =
            serde_json::to_value(harness_kit::scenario::kit_base_profile().unwrap()).unwrap();
        let mut provider = json!({
            "name": "bakery", "trust": "mediator", "required": true, "tools": ["list"],
            "source": { "tool_endpoint": { "recipient":"deployment", "connect": { "loopback": "127.0.0.1:1" },
                                           "secret": { "value": "kept" } } },
        });
        let spaced = format!("{SECRET} {SECRET}");
        for (pointer, value, field) in [
            ("/tools/0", json!(spaced), "providers[0].tools[0]"),
            ("/trust", json!(SECRET), "providers[0].trust"),
            (
                "/trust",
                json!(format!("{SECRET}, expected {SECRET}")),
                "providers[0].trust",
            ),
            ("/required", json!(SECRET), "providers[0].required"),
        ] {
            let held = provider.pointer(pointer).unwrap().clone();
            *provider.pointer_mut(pointer).unwrap() = value;
            profile["providers"] = json!([provider]);
            let refused = read::<Profile>(profile.to_string().as_bytes()).unwrap_err();
            assert!(!refused.contains(SECRET), "{refused}");
            assert!(refused.contains(field), "{refused}");
            *provider.pointer_mut(pointer).unwrap() = held;
        }
    }

    #[test]
    fn a_failure_says_what_belongs_there() {
        let refused = read::<BTreeMap<String, u64>>(b"{\"a\": \"held\"}").unwrap_err();
        assert_eq!(
            refused,
            "in `a`, a value is not what belongs there, which is u64, at line 1 column 12"
        );
        assert!(read::<ToolName>(b"\"list\" 1").is_err());
        assert_eq!(field("missing field `model`").as_deref(), Some("model"));
        assert_eq!(field("invalid: missing field `model`"), None);
    }
}
