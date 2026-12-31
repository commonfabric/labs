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

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|class| class.name() == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_failure_names_and_plan_numbers_agree() {
        for (number, name) in [
            "canceled",
            "configuration",
            "gateway",
            "limit",
            "other",
            "refused",
        ]
        .into_iter()
        .enumerate()
        {
            let class = AgentFailure::ALL[number];
            assert_eq!(class as usize, number);
            assert_eq!(class.name(), name);
            assert_eq!(AgentFailure::named(name), Some(class));
        }
        assert_eq!(AgentFailure::named("unknown"), None);
    }
}
