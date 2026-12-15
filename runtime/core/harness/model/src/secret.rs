//! Secret values, and the removal of them from text an operator reads.

use std::fmt;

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

/// Removes the secrets an adapter holds from text that came from outside
/// it: an error of the transport, or what a model service stated.
#[derive(Clone, Default)]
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

    /// `text` with each secret replaced.
    pub(crate) fn redact(&self, text: &str) -> String {
        let mut redacted = text.to_owned();
        for secret in &self.0 {
            if redacted.contains(secret.expose()) {
                redacted = redacted.replace(secret.expose(), "[redacted]");
            }
        }
        redacted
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
}
