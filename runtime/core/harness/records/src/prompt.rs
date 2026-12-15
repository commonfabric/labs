//! Prompt parts and the evidence of a direct command (AGENT-8, AGENT-50).

use commonfabric_core_kernel as kernel;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::label::{Label, PromptInfluence};

/// The role of a part of a prompt (AGENT-8). The values are those of the
/// kernel's `PromptSlotRole`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PromptRole {
    /// A command a person gave. Only this role can authorize a call that
    /// changes something, and only with accepted evidence.
    DirectCommand,
    /// Material the model may use and that authorizes nothing.
    Context,
    /// Text quoted from somewhere else, such as a tool's description or a
    /// result.
    Quote,
}

/// Evidence that a surface captured a direct command: the fields of the
/// kernel's `PromptSlotBound` record (AGENT-50, AH-CFC-3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PromptEvidence {
    /// The source the surface captured the value at.
    pub source: String,
    /// The kernel's name, the subject who gave the command, the surface, the
    /// role, and the digest of the part's bytes.
    pub influence: PromptInfluence,
    /// The label of the captured value.
    pub label: Label,
}

impl From<kernel::PromptSlotBound> for PromptEvidence {
    fn from(bound: kernel::PromptSlotBound) -> Self {
        Self {
            source: bound.source,
            influence: bound.influence.into(),
            label: bound.label.into(),
        }
    }
}

impl From<PromptEvidence> for kernel::PromptSlotBound {
    fn from(evidence: PromptEvidence) -> Self {
        Self {
            source: evidence.source,
            influence: evidence.influence.into(),
            label: evidence.label.into(),
        }
    }
}

/// One part of a prompt, as a caller sends it with `turn.start` and
/// `turn.message` (RUN-7, AGENT-50).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PromptPart {
    /// The role the sender states. The loop gives a part with no accepted
    /// evidence the role `context`, whatever is stated here.
    pub role: PromptRole,
    /// The part's text. Its bytes are the text's UTF-8 encoding, and the
    /// evidence's digest is of those bytes.
    pub text: String,
    /// The label the sender states for the part. The harness joins it with
    /// the default label of the connection (RUN-26).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
    /// The evidence of a direct command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<PromptEvidence>,
}

/// One part of a prompt as the harness recorded it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordedPart {
    /// The role the loop gave the part.
    pub role: PromptRole,
    /// The part's text.
    pub text: String,
    /// What the part was accepted on. It is in the store and in an export,
    /// and is never sent to a caller (RUN-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<RecordedPartRaw>,
}

/// The labels and the evidence of a recorded prompt part (AH-CFC-16).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordedPartRaw {
    /// The role the sender stated.
    pub stated_role: PromptRole,
    /// The label the sender stated, apart from what the bound prompt
    /// influenced (AGENT-54).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stated_label: Option<Label>,
    /// The label the part entered the context with: the stated label joined
    /// with the connection's default.
    pub label: Label,
    /// The evidence the part arrived with, whether or not it was accepted.
    /// Its `influence` is the `PromptSlotInfluence` atom of AGENT-54.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<PromptEvidence>,
}
