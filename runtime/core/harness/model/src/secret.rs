//! Secret values, and the removal of them from text an operator reads.

use std::{collections::BTreeMap, fmt};

use serde_json::Value;

use crate::sse::Events;

/// A secret: an API key, a token, or an account's identifier. Its `Debug`
/// form shows no part of it, and it has no `Display` and no serialized
/// form, so it reaches a record or a log line only where code asks for its
/// text by name (RUN-21).
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// A secret with this text.
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The secret's text, for the one place that sends or stores it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Secret(..)")
    }
}

/// What stands where a secret stood.
const REDACTED: &str = "[redacted]";

/// Removes the secrets an adapter holds from text that came from outside
/// it: an error of the transport, what a model service stated, or a whole
/// exchange that a tap is shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Redactor(Vec<Secret>);

impl Redactor {
    pub(crate) fn new(secrets: impl IntoIterator<Item = Secret>) -> Self {
        Self(
            secrets
                .into_iter()
                .filter(|secret| !secret.expose().is_empty())
                .collect(),
        )
    }

    /// Where the secrets are in `text`, in order, with the places that
    /// overlap or touch made one. Every place is looked for in the text as
    /// it came, so a secret that holds another leaves no part of itself.
    fn spans(&self, text: &[u8]) -> Vec<(usize, usize)> {
        let mut found: Vec<(usize, usize)> = Vec::new();
        for secret in &self.0 {
            let secret = secret.expose().as_bytes();
            let places = text.windows(secret.len()).enumerate();
            found.extend(
                places
                    .filter(|(_, window)| *window == secret)
                    .map(|(start, _)| (start, start + secret.len())),
            );
        }
        found.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (start, end) in found {
            match merged.last_mut() {
                Some(last) if start <= last.1 => last.1 = last.1.max(end),
                _ => merged.push((start, end)),
            }
        }
        merged
    }

    /// The secrets that are removed.
    pub(crate) fn secrets(&self) -> impl Iterator<Item = Secret> + '_ {
        self.0.iter().cloned()
    }

    /// Whether `text` holds a secret.
    pub(crate) fn finds(&self, text: &str) -> bool {
        self.0.iter().any(|secret| text.contains(secret.expose()))
    }

    fn redact_bytes(&self, text: &[u8]) -> Vec<u8> {
        let mut redacted = Vec::with_capacity(text.len());
        let mut copied = 0;
        for (start, end) in self.spans(text) {
            redacted.extend_from_slice(&text[copied..start]);
            redacted.extend_from_slice(REDACTED.as_bytes());
            copied = end;
        }
        redacted.extend_from_slice(&text[copied..]);
        redacted
    }

    /// `text` with each secret replaced.
    pub(crate) fn redact(&self, text: &str) -> String {
        String::from_utf8_lossy(&self.redact_bytes(text.as_bytes())).into_owned()
    }

    /// A body with each secret replaced. A secret can also stand in a body
    /// where no run of its bytes is the secret: written with the escapes of
    /// JSON, or in pieces over several events of a stream. Such a body is
    /// left out whole.
    pub(crate) fn redact_body(&self, body: &[u8]) -> Vec<u8> {
        let redacted = self.redact_bytes(body);
        if self.spelled_out(&redacted) {
            return REDACTED.into();
        }
        redacted
    }

    /// Whether the strings of a body hold a secret once they are read: a
    /// body that is JSON, or the events of a stream, where the strings of
    /// one member are put together over the events.
    fn spelled_out(&self, body: &[u8]) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let mut strings = BTreeMap::new();
        if let Ok(value) = serde_json::from_slice::<Value>(body) {
            gather(&value, &mut String::new(), &mut strings);
        } else {
            let mut events = Events::default();
            events.push(body);
            // A stream that was cut may lack the blank line of its last
            // event.
            events.push(b"\n\n");
            while let Some(data) = events.next() {
                if let Ok(event) = serde_json::from_str::<Value>(&data) {
                    // The events of one kind and of one item are the pieces
                    // of one text.
                    let mut path = format!("{:?}", (event.get("type"), event.get("output_index")));
                    gather(&event, &mut path, &mut strings);
                }
            }
        }
        strings
            .values()
            .any(|text| !self.spans(text.as_bytes()).is_empty())
    }
}

/// Adds each string of `value` to the text of its member, by the path of
/// the member.
fn gather(value: &Value, path: &mut String, strings: &mut BTreeMap<String, String>) {
    let length = path.len();
    match value {
        Value::String(text) => strings.entry(path.clone()).or_default().push_str(text),
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                path.push_str(&format!("/{index}"));
                gather(item, path, strings);
                path.truncate(length);
            }
        }
        Value::Object(members) => {
            for (name, member) in members {
                // A member's name is text of the body too.
                strings
                    .entry(format!("{path}/{name}#"))
                    .or_insert_with(|| name.clone());
                path.push('/');
                path.push_str(name);
                gather(member, path, strings);
                path.truncate(length);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_shows_nothing_of_itself_when_debugged() {
        let secret = Secret::new("sk-made-up-0123456789");
        assert_eq!(format!("{secret:?}"), "Secret(..)");
        assert_eq!(format!("{:?}", Some(&secret)), "Some(Secret(..))");
    }

    #[test]
    fn a_redactor_replaces_each_secret_and_leaves_other_text() {
        let redactor = Redactor::new([Secret::new("sk-made-up"), Secret::new("")]);
        assert_eq!(
            redactor.redact("Bearer sk-made-up was refused, sk-made-up again"),
            "Bearer [redacted] was refused, [redacted] again"
        );
        assert_eq!(redactor.redact("nothing here"), "nothing here");
    }

    #[test]
    fn a_secret_that_holds_or_overlaps_another_leaves_nothing_of_itself() {
        let redactor =
            Redactor::new(["made-up", "sk-made-up-0123", "0123-tail", "abab"].map(Secret::new));
        assert_eq!(redactor.redact("a sk-made-up-0123 b"), "a [redacted] b");
        assert_eq!(
            redactor.redact("a sk-made-up-0123-tail b"),
            "a [redacted] b"
        );
        assert_eq!(redactor.redact("a ababab b"), "a [redacted] b");
        assert_eq!(redactor.redact("a made-up b"), "a [redacted] b");
    }

    #[test]
    fn a_body_that_spells_a_secret_out_is_left_out_whole() {
        let redactor = Redactor::new([Secret::new("sk-made/up")]);
        let body = |text: &str| String::from_utf8(redactor.redact_body(text.as_bytes())).unwrap();
        assert_eq!(body("{\"a\":\"sk-made/up\"}"), "{\"a\":\"[redacted]\"}");
        assert_eq!(body("{\"a\":\"sk-made\\/up\"}"), "[redacted]");
        assert_eq!(body("{\"a\":\"\\u0073k-made/up\"}"), "[redacted]");
        assert_eq!(body("{\"sk-made\\/up\":1}"), "[redacted]");
        assert_eq!(
            body("data: {\"delta\":\"x sk-ma\"}\n\ndata: {\"n\":1,\"delta\":\"de/up\"}"),
            "[redacted]"
        );
        let plain = "data: {\"delta\":\"sk-ma\"}\n\ndata: {\"other\":\"de/up\"}\n\n";
        assert_eq!(body(plain), plain);
        assert_eq!(body("not JSON"), "not JSON");
    }
}
