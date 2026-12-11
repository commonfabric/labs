//! Checks declared external link arguments before evaluating an authored event.

use std::collections::BTreeSet;

use axum::http::Uri;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{Failure, Result};

use super::{Program, public_item_window::identifier};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    verb: String,
    url: String,
    label: String,
    kind: String,
    kinds: Vec<String>,
}

impl Binding {
    pub(super) fn verify(display: &Value, program: &Program) -> Result<Self> {
        let invalid = || Failure::new(409, "Invalid checked web link input");
        let input: Self =
            serde_json::from_value(display["webLinkInput"].clone()).map_err(|_| invalid())?;
        let fields = [&input.url, &input.label, &input.kind];
        let args = &display["verbs"][&input.verb]["args"];
        if program.predict
            || !identifier(&input.verb)
            || !program.plan["events"][&input.verb].is_array()
            || fields.iter().collect::<BTreeSet<_>>().len() != fields.len()
            || fields.into_iter().any(|field| {
                !identifier(field)
                    || args[field]["type"] != "string"
                    || args[field]["required"] != true
            })
            || !(1..=16).contains(&input.kinds.len())
            || input.kinds.iter().collect::<BTreeSet<_>>().len() != input.kinds.len()
            || input.kinds.iter().any(|kind| !valid_kind(kind))
        {
            return Err(invalid());
        }
        Ok(input)
    }

    pub(super) fn blocks(&self, verb: &str, args: &Map<String, Value>) -> bool {
        verb == self.verb
            && !valid(
                args,
                &self.url,
                &self.label,
                &self.kind,
                self.kinds.iter().map(String::as_str),
            )
    }
}

fn valid_kind(kind: &str) -> bool {
    let mut bytes = kind.bytes();
    kind.is_empty()
        || (kind.len() <= 32
            && bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
            && bytes.all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
            }))
}

pub(super) fn valid<'a>(
    args: &Map<String, Value>,
    url_field: &str,
    label_field: &str,
    kind_field: &str,
    mut kinds: impl Iterator<Item = &'a str>,
) -> bool {
    let Some(url) = args.get(url_field).and_then(Value::as_str).map(str::trim) else {
        return false;
    };
    let Some(label) = args.get(label_field).and_then(Value::as_str).map(str::trim) else {
        return false;
    };
    let Some(kind) = args.get(kind_field).and_then(Value::as_str) else {
        return false;
    };
    if url.len() > 2048
        || label.len() > 160
        || url.contains(|c: char| c.is_control() || c.is_whitespace() || c == '\\')
        || !kinds.any(|allowed| allowed == kind)
    {
        return false;
    }
    url.split('#')
        .next()
        .and_then(|part| part.parse::<Uri>().ok())
        .is_some_and(|uri| {
            matches!(uri.scheme_str(), Some("http" | "https"))
                && uri.authority().is_some_and(|authority| {
                    !authority.host().is_empty() && !authority.as_str().contains('@')
                })
        })
}
