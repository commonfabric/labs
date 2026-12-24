//! The claim that a person gave a text as a command (CFC §18.3.1).

/// A `PromptSlotBound` record with the role `direct-command`, kept with the
/// text that a person approved by pressing a control. The server makes it when
/// it has checked the press. It holds for this text alone, and only the server
/// that made it can rely on it.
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
    /// The plan, the template and the node of the control.
    pub surface: String,
    /// The instance that the person pressed the control for. An agent run that
    /// another instance asks for gets the text without this claim (LABEL-129).
    pub instance: [u8; 32],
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
