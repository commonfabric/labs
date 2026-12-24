//! The evidence that a person gave a text by a press (CFC §18.3.1).

/// A `PromptSlotBound` record with the role `direct-command`, kept with the
/// text that a person approved by pressing a control. It is about this text
/// alone. Nothing makes it yet (LABEL-129).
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
