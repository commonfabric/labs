//! The failure of a typed agent request travels with its caller's message.

/// Stable classes that a pattern can act on, independent of provider details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentFailure {
    Canceled,
    Configuration,
    Gateway,
    Limit,
    Other,
    Refused,
}

impl AgentFailure {
    /// String unions in the plan number their cases in lexical order.
    pub const ALL: [Self; 6] = [
        Self::Canceled,
        Self::Configuration,
        Self::Gateway,
        Self::Limit,
        Self::Other,
        Self::Refused,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Limit => "limit",
            Self::Gateway => "gateway",
            Self::Canceled => "canceled",
            Self::Configuration => "configuration",
            Self::Refused => "refused",
            Self::Other => "other",
        }
    }

    /// The leading exclamation point keeps a failure distinct from every JSON
    /// result, including a string or record that looks like an error.
    pub fn encode(self, message: &str) -> String {
        format!("!{}\n{message}", self.name())
    }

    /// A worker may supply just the message. Keep it intact in that case.
    pub fn decode(text: &str) -> (Self, &str) {
        if let Some((name, message)) = text.strip_prefix('!').and_then(|s| s.split_once('\n'))
            && let Some(class) = Self::ALL.into_iter().find(|c| c.name() == name)
        {
            return (class, message);
        }
        (Self::Other, text)
    }
}
