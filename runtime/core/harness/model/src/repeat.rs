//! The check that a response repeats none of the credential it was sent
//! (RUN-21).
//!
//! What a response hands to the loop is stored and shown, so a response
//! that repeats an API key, an access token, or a refresh token fails its
//! attempt. The text of a stream is shown before the response is complete.
//! [`Held`] stands between the stream and the followers, and keeps back
//! the end of the text for as long as it could be the start of a secret.

use std::sync::{Mutex, MutexGuard, PoisonError};

use harness_loop::Parts;
use serde_json::{Value, json};

use crate::{
    responses::Read,
    secret::{Redactor, Secret},
};

/// The length in bytes from which a secret is looked for in a successful
/// response. A shorter one is a placeholder, such as the key `dummy` of a
/// gateway that asks for none, and would match ordinary text. Failures and
/// what a tap is shown are redacted for a secret of any length.
pub(crate) const CHECKED_FROM: usize = 16;

/// The text of `text` with the escapes of JSON read, wherever they stand.
/// Arguments that are not JSON keep theirs, and a string may hold JSON.
fn unescaped(text: &str) -> String {
    let mut read = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(place) = rest.find('\\') {
        read.push_str(&rest[..place]);
        // An escape is two characters, or six, or twelve for a pair.
        let escape = [12, 6, 2].into_iter().find_map(|length| {
            let escape = rest.get(place..place + length)?;
            let one: String = serde_json::from_str(&format!("\"{escape}\"")).ok()?;
            (one.chars().count() == 1).then_some((one, length))
        });
        let (one, length) = escape.unwrap_or_else(|| ("\\".into(), 1));
        read.push_str(&one);
        rest = &rest[place + length..];
    }
    read.push_str(rest);
    read
}

/// Whether the bytes of a response repeat `secret`, also where the escapes of
/// JSON, at any of several depths, stand between them (TOOL-41, RUN-21). A
/// short secret is a placeholder and is not looked for.
pub fn repeats(secret: &Secret, body: &[u8]) -> bool {
    Guard::new([secret.clone()]).holds_escaped(&String::from_utf8_lossy(body))
}

/// The secrets of an attempt that its response may not repeat.
pub(crate) struct Guard {
    secrets: Vec<Secret>,
    finder: Redactor,
}

impl Guard {
    pub(crate) fn new(secrets: impl IntoIterator<Item = Secret>) -> Self {
        let secrets: Vec<Secret> = secrets
            .into_iter()
            .filter(|secret| secret.expose().len() >= CHECKED_FROM)
            .collect();
        Self {
            finder: Redactor::new(secrets.iter().cloned()),
            secrets,
        }
    }

    /// A guard that looks for a secret of any length, for what is written
    /// to a file.
    pub(crate) fn of_any_length(secrets: impl IntoIterator<Item = Secret>) -> Self {
        let secrets: Vec<Secret> = secrets.into_iter().collect();
        Self {
            finder: Redactor::new(secrets.iter().cloned()),
            secrets,
        }
    }

    fn holds_escaped(&self, text: &str) -> bool {
        let mut text = text.to_owned();
        // A string can hold JSON whose strings hold JSON. Each round reads
        // one level.
        for _ in 0..4 {
            if self.finder.finds(&text) {
                return true;
            }
            let read = unescaped(&text);
            if read == text {
                return false;
            }
            text = read;
        }
        self.finder.finds(&text)
    }

    /// Whether a string, a name, or a number of `value` holds a secret.
    pub(crate) fn holds_value(&self, value: &Value) -> bool {
        match value {
            Value::String(text) => self.holds_escaped(text),
            Value::Array(items) => items.iter().any(|item| self.holds_value(item)),
            Value::Object(members) => members
                .iter()
                .any(|(name, member)| self.holds_escaped(name) || self.holds_value(member)),
            // A key can be all digits.
            Value::Number(number) => self.finder.finds(&number.to_string()),
            _ => false,
        }
    }

    /// Whether anything a response hands to the loop holds a secret.
    pub(crate) fn repeated(&self, read: &Read) -> bool {
        if self.secrets.is_empty() {
            return false;
        }
        let calls = read
            .calls
            .iter()
            .any(|call| self.holds_value(&json!([call.tool, call.input])));
        let texts = [&read.text, &read.reported_model];
        let values = [&read.continuation, &read.evidence];
        calls
            || texts
                .into_iter()
                .flatten()
                .any(|text| self.holds_escaped(text))
            || values
                .into_iter()
                .flatten()
                .any(|value| self.holds_value(value))
    }

    /// Where the end of `text` starts that could be the start of a secret,
    /// or the end of `text`.
    fn safe(&self, text: &str) -> usize {
        let longest = |secret: &Secret| {
            let secret = secret.expose().as_bytes();
            (1..secret.len().min(text.len() + 1))
                .rev()
                .find(|length| text.as_bytes().ends_with(&secret[..*length]))
        };
        let held = self.secrets.iter().filter_map(longest).max();
        text.len() - held.unwrap_or(0)
    }
}

#[derive(Default)]
struct State {
    /// The text that arrived and that no follower has been shown.
    kept: String,
    repeated: bool,
}

/// The followers of a response, who are shown its text as far as it cannot
/// be part of a secret.
pub(crate) struct Held<'a> {
    guard: &'a Guard,
    parts: &'a dyn Parts,
    state: Mutex<State>,
}

impl<'a> Held<'a> {
    pub(crate) fn new(guard: &'a Guard, parts: &'a dyn Parts) -> Self {
        Self {
            guard,
            parts,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the text so far holds a secret. The followers have been
    /// shown nothing of it, and are shown nothing more.
    pub(crate) fn repeated(&self) -> bool {
        self.state().repeated
    }

    /// Shows what was kept back, once the response is complete and holds no
    /// secret.
    pub(crate) fn release(&self) {
        let kept = std::mem::take(&mut self.state().kept);
        if !kept.is_empty() {
            self.parts.text(&kept);
        }
    }
}

impl Parts for Held<'_> {
    fn arrived(&self) {
        self.parts.arrived();
    }

    fn text(&self, text: &str) {
        let mut state = self.state();
        if state.repeated {
            return;
        }
        state.kept.push_str(text);
        if self.guard.finder.finds(&state.kept) {
            state.repeated = true;
            state.kept.clear();
            return;
        }
        let safe = self.guard.safe(&state.kept);
        let shown: String = state.kept.drain(..safe).collect();
        drop(state);
        if !shown.is_empty() {
            self.parts.text(&shown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "sk-sk-0123456789";

    #[derive(Default)]
    struct Shown(Mutex<Vec<String>>);

    impl Parts for Shown {
        fn arrived(&self) {}

        fn text(&self, text: &str) {
            self.0.lock().unwrap().push(text.into());
        }
    }

    /// What the followers are shown of `pieces`, and whether a secret was
    /// found.
    fn shown(secrets: &[&str], pieces: &[&str]) -> (String, bool) {
        let guard = Guard::new(secrets.iter().map(|secret| Secret::new(*secret)));
        let shown = Shown::default();
        let held = Held::new(&guard, &shown);
        for piece in pieces {
            held.text(piece);
        }
        if !held.repeated() {
            held.release();
        }
        let text = shown.0.lock().unwrap().concat();
        (text, held.repeated())
    }

    #[test]
    fn a_secret_is_held_back_wherever_the_stream_cuts_it() {
        let text = format!("é before {SECRET} after");
        let places: Vec<usize> = text.char_indices().map(|(place, _)| place).collect();
        for first in &places {
            for second in places.iter().filter(|second| *second >= first) {
                let pieces = [&text[..*first], &text[*first..*second], &text[*second..]];
                let (seen, repeated) = shown(&[SECRET], &pieces);
                assert!(repeated, "{pieces:?}");
                assert!("é before ".starts_with(&seen), "{pieces:?}: {seen}");
            }
        }
        let letters: Vec<String> = text.chars().map(String::from).collect();
        let letters: Vec<&str> = letters.iter().map(String::as_str).collect();
        assert_eq!(shown(&[SECRET], &letters), ("é before ".into(), true));
    }

    #[test]
    fn text_that_only_starts_like_a_secret_is_shown_whole_and_in_order() {
        for text in [
            "sk-sk-sk-012345678X and sk-",
            "a sk-sk-012345678",
            "sk-sk-é0123456789",
            "",
        ] {
            let letters: Vec<String> = text.chars().map(String::from).collect();
            let letters: Vec<&str> = letters.iter().map(String::as_str).collect();
            assert_eq!(shown(&[SECRET], &letters), (text.into(), false));
            assert_eq!(shown(&[SECRET], &[text]), (text.into(), false));
        }
        // The start of a secret inside the start of it is found.
        assert!(shown(&[SECRET], &["sk-", "sk-sk-0123", "456789"]).1);
        // The longest start of any secret is kept back.
        let other = "k-0123456789-abcdef";
        let pieces = ["x sk-sk-01234567", "89-abcdef"];
        assert_eq!(shown(&[SECRET, other], &pieces), ("x ".into(), true));
    }

    #[test]
    fn a_secret_shorter_than_the_bound_is_not_looked_for() {
        let short = &SECRET[..CHECKED_FROM - 1];
        assert_eq!(shown(&[short], &[short]), (short.into(), false));
        assert!(shown(&[SECRET], &[SECRET]).1);
    }

    #[test]
    fn the_escapes_of_json_hide_no_secret() {
        let guard = Guard::new([Secret::new("sk-made/up-0123456789")]);
        for text in [
            "sk-made/up-0123456789",
            "{\"a\": \"sk-made\\/up-0123456789",
            "\\u0073k-made/up-0123456789",
            "\\\\u0073k-made\\\\/up-0123456789",
        ] {
            assert!(guard.holds_escaped(text), "{text}");
            assert!(guard.holds_value(&json!({ "a": [{ "b": text }] })));
            let mut named = serde_json::Map::new();
            named.insert(text.into(), Value::Null);
            assert!(guard.holds_value(&Value::Object(named)));
        }
        assert!(!guard.holds_escaped("sk-made\\up-0123456789 \\u00"));
        assert_eq!(unescaped("\\ud83d\\ude00\\n\\x\\"), "😀\n\\x\\");
        let digits = Guard::new([Secret::new("1234567890123456")]);
        assert!(digits.holds_value(&json!([1_234_567_890_123_456_u64])));
    }
}
