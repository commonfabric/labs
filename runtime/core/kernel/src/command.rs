//! The claim that a person gave a text as a command (CFC §18.3.1.1).

/// A `PromptSlotBound` record with the role `direct-command`, kept with the
/// text that a person approved by pressing a control. The server makes it when
/// it has checked the press. It holds for this text alone.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(serde::Deserialize, serde::Serialize),
    serde(deny_unknown_fields)
)]
pub struct CommandCapture {
    /// The kind of program that checked the press.
    pub kernel_name: String,
    /// The person who pressed the control.
    pub subject: String,
    /// Which control it was, as a JSON array of the names of its surface and of
    /// its action, its plan, its template and its node.
    pub surface: String,
    /// The event of the press.
    pub event_id: String,
    /// The SHA-256 digest of the text in UTF-8.
    pub value_digest: [u8; 32],
}

impl CommandCapture {
    /// Whether `subject` gave the text with this digest as a command.
    pub fn commands(&self, subject: &str, value_digest: [u8; 32]) -> bool {
        self.subject == subject && self.value_digest == value_digest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_matches_only_the_person_and_text_of_the_press() {
        let capture = CommandCapture {
            kernel_name: "bakery.test".into(),
            subject: "did:ada".into(),
            surface: r#"["Bakery","Order","1f","2e",0]"#.into(),
            event_id: "press".into(),
            value_digest: [1; 32],
        };
        assert!(capture.commands("did:ada", [1; 32]));
        assert!(!capture.commands("did:ben", [1; 32]));
        let mut other = capture.value_digest;
        other[31] = 2;
        assert!(!capture.commands("did:ada", other));
    }
}
