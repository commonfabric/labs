//! The check of what a harness writes against the committed schemas
//! (T-RUN-8): each message of the control protocol that the kit sends or
//! receives, each call of an endpoint, and each file of an export.

use std::sync::LazyLock;

use serde_json::Value;

use crate::expect::Export;

/// The validator of the records crate's own tests, which refuses a keyword it
/// does not apply.
#[allow(dead_code)]
#[path = "../../records/tests/support/mod.rs"]
mod validator;

fn committed(text: &str) -> Value {
    serde_json::from_str(text).expect("a committed schema file is JSON")
}

static BUNDLE: LazyLock<Value> = LazyLock::new(|| {
    committed(include_str!(
        "../../records/schemas/harness-records.schema.json"
    ))
});

static INDEX: LazyLock<Value> =
    LazyLock::new(|| committed(include_str!("../../records/schemas/index.json")));

/// The entry of the list `list` of the index whose member `key` is `value`.
fn listed(list: &str, key: &str, value: &str) -> Option<&'static Value> {
    INDEX[list]
        .as_array()?
        .iter()
        .find(|entry| entry[key] == value)
}

/// How `value` breaks the schema of the record `record`, where it does.
pub fn breach(record: &str, value: &Value) -> Option<String> {
    validator::Validator { bundle: &BUNDLE }
        .check(record, value)
        .err()
        .map(|why| format!("a `{record}` breaks its committed schema: {why}"))
}

/// How a message of the control protocol breaks its schema. `method` is the
/// method of the request that a response is to.
pub fn message_breach(message: &Value, method: Option<&str>) -> Option<String> {
    breach("Message", message).or_else(|| {
        let result = message.get("result")?;
        let record = listed("methods", "name", method?)?["result"].as_str()?;
        breach(record, result)
    })
}

/// Each way a file of an export breaks the schema the index gives it. A file
/// the index does not list breaks it too. The files of a child's directory
/// are those of an export.
pub fn export_breaches(export: &Export) -> Vec<String> {
    let mut breaches = Vec::new();
    for (path, bytes) in export {
        let mut name = path.as_str();
        while let Some(rest) = name.strip_prefix("children/") {
            name = rest.split_once('/').map_or("", |(_, rest)| rest);
        }
        if name.starts_with("outputs/") {
            continue;
        }
        let Some(entry) = listed("export_files", "path", name) else {
            breaches.push(format!("the index lists no file `{path}` of an export"));
            continue;
        };
        let record = entry["schema"].as_str().unwrap_or_default();
        let documents: Vec<&[u8]> = if entry["form"] == "lines" {
            bytes
                .split(|byte| *byte == b'\n')
                .filter(|line| !line.is_empty())
                .collect()
        } else {
            vec![bytes]
        };
        for document in documents {
            let found = match serde_json::from_slice(document) {
                Ok(value) => breach(record, &value),
                Err(error) => Some(format!("it is not JSON: {error}")),
            };
            breaches.extend(found.map(|why| format!("the export's file `{path}`: {why}")));
        }
    }
    breaches
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn t_run_8_a_message_and_a_file_outside_their_schemas_are_found() {
        let response = |result: Value| json!({ "id": "1", "result": result });
        let turn = json!({ "turn": "ses-1-t1", "run": "ses-1-r1" });
        assert_eq!(
            message_breach(&response(turn.clone()), Some("turn.start")),
            None
        );
        assert!(message_breach(&response(json!({})), Some("turn.start")).is_some());
        assert!(message_breach(&json!({ "id": 1, "result": turn }), None).is_some());

        let export = |path: &str, text: &str| -> Export {
            [(path.to_owned(), text.as_bytes().to_vec())].into()
        };
        let table = r#"{"schema":{"name":"HandleTable","revision":1},"session":"s","entries":[]}"#;
        for path in ["handles.json", "children/child-1/handles.json"] {
            assert_eq!(export_breaches(&export(path, table)), Vec::<String>::new());
            assert_eq!(export_breaches(&export(path, "{}")).len(), 1);
        }
        assert_eq!(export_breaches(&export("more.json", "{}")).len(), 1);
        assert!(export_breaches(&export("outputs/abc", "text")).is_empty());
    }
}
