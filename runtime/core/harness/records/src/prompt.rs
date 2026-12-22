//! Prompt parts and the evidence of a direct command (AGENT-8, AGENT-50).

use commonfabric_core_kernel as kernel;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};

use crate::{
    ids::Digest,
    label::{Label, PromptInfluence},
    tool::Attachment,
};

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

impl From<PromptRole> for kernel::PromptSlotRole {
    fn from(role: PromptRole) -> Self {
        match role {
            PromptRole::DirectCommand => Self::DirectCommand,
            PromptRole::Context => Self::Context,
            PromptRole::Quote => Self::Quote,
        }
    }
}

/// Evidence that a surface captured a prompt part: the fields of the
/// kernel's `PromptSlotBound` record (AGENT-50, AH-CFC-3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PromptEvidence {
    /// The source the surface captured the value at.
    pub source: String,
    /// The kernel's name, the subject, the surface, the
    /// role, and the digest of the part's bytes.
    pub influence: PromptInfluence,
    /// The label of the captured value.
    pub label: Label,
}

/// What a surface holds of a command it captured, apart from the command's
/// bytes (AGENT-50).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedCommand {
    /// What the command was captured as, such as `prompt`.
    pub source: String,
    /// The kernel's name.
    pub kernel_name: String,
    /// The surface that captured the command.
    pub surface: String,
    /// The subject who gave the command.
    pub subject: String,
    /// The identifier of the capture. A capture authorizes one turn.
    pub capture: String,
    /// The digest of the slot the command was typed into.
    pub slot_digest: [u8; 32],
    /// The label of the captured value.
    pub label: Label,
}

impl PromptEvidence {
    /// The evidence that `text` is the direct command `captured` describes:
    /// the record with the SHA-256 digest of `text`'s bytes as the value's
    /// digest. No key is involved. The loop accepts the record only where
    /// the surface's own capture equals it (AGENT-50).
    pub fn direct_command(captured: CapturedCommand, text: &str) -> Self {
        kernel::PromptSlotBound {
            source: captured.source,
            influence: kernel::PromptSlotInfluence {
                role: kernel::PromptSlotRole::DirectCommand,
                kernel_name: captured.kernel_name,
                surface: captured.surface,
                subject: captured.subject,
                event_id: Some(captured.capture),
                slot_digest: captured.slot_digest,
                value_digest: Digest::of(text.as_bytes()).to_bytes(),
                snapshot_digest: None,
                target_path: None,
            },
            label: captured.label.into(),
        }
        .into()
    }

    /// The identifier of the surface's capture, where the evidence names
    /// one. Evidence that names none is not accepted (AGENT-50).
    pub fn capture(&self) -> Option<&str> {
        self.influence.0.event_id.as_deref()
    }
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

/// What a part of a prompt holds: text, or an image (AGENT-50). The
/// alternative is a member of the part itself, `text` or `image`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PartContent {
    /// Text. Its bytes are the text's UTF-8 encoding, and their type is
    /// plain text.
    Text(String),
    /// An image: a file of the session named by the digest of its bytes,
    /// with its media type and its size. It is an attachment, and is tested
    /// against the profile's bounds before a model is shown it (AGENT-48).
    Image(Attachment),
}

impl PartContent {
    /// The text, where the part is text.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Image(_) => None,
        }
    }

    /// The image, where the part is one.
    pub fn as_image(&self) -> Option<&Attachment> {
        match self {
            Self::Text(_) => None,
            Self::Image(image) => Some(image),
        }
    }

    /// The SHA-256 digest of the part's bytes, which is what the evidence
    /// of a direct command is over (AGENT-50).
    pub fn digest(&self) -> Digest {
        match self {
            Self::Text(text) => Digest::of(text.as_bytes()),
            Self::Image(image) => image.digest.clone(),
        }
    }
}

impl<'de> Deserialize<'de> for PartContent {
    /// Reads the one of `text` and `image` that a part holds. A part with
    /// both, or with neither, is refused, as the schema refuses it.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Members {
            #[serde(default)]
            text: Option<String>,
            #[serde(default)]
            image: Option<Attachment>,
        }
        match Members::deserialize(deserializer)? {
            Members {
                text: Some(text),
                image: None,
            } => Ok(Self::Text(text)),
            Members {
                text: None,
                image: Some(image),
            } => Ok(Self::Image(image)),
            _ => Err(D::Error::custom(
                "a prompt part holds one of `text` and `image`",
            )),
        }
    }
}

impl From<&str> for PartContent {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for PartContent {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

/// One part of a prompt, as a caller sends it with `turn.start` and
/// `turn.message` (RUN-7, AGENT-50).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PromptPart {
    /// A direct command without an accepted binding becomes context.
    pub role: PromptRole,
    /// The part's text or its image. The evidence's digest is of the bytes
    /// of either.
    #[serde(flatten)]
    pub content: PartContent,
    /// The label the sender states for the part. The harness joins it with
    /// the default label of the connection (RUN-26).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
    /// The binding of this part to a captured prompt slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<PromptEvidence>,
}

/// One part of a prompt as the harness recorded it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordedPart {
    /// The role the loop gave the part.
    pub role: PromptRole,
    /// The part's text or its image.
    #[serde(flatten)]
    pub content: PartContent,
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
    /// The evidence the part arrived with, where it was accepted. A part
    /// whose evidence was not has none.
    /// Its `influence` is the `PromptSlotInfluence` atom of AGENT-54.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<PromptEvidence>,
    /// Where the loop replaced payment card numbers in the part's words
    /// after it accepted the evidence over the words as given (AGENT-59):
    /// the binding it minted for the masked words (CFC §8.10.5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masked: Option<MaskedWords>,
}

/// The binding the loop mints for a direct command whose card numbers it
/// replaced (AGENT-59, CFC §8.10.5). Value-bound evidence stops matching
/// after a transform that is not an exact copy unless trusted code mints new
/// evidence for the transformed value, and the loop is that code: it has just
/// accepted the evidence over the words as given. The part's `evidence` is
/// then that evidence minted again over the masked words, which differs from
/// the accepted evidence only in the digest of the value, and this binding
/// names the evidence it came from.
///
/// The digest of the words as given is not kept: the masked words stand
/// beside it, so the digits alone would be unknown, and a number of 13 to 19
/// digits whose issuer is known falls to a search of a billion digests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MaskedWords {
    /// The capture the accepted evidence named.
    pub capture: String,
    /// How many card numbers the loop replaced.
    pub numbers: u32,
    /// The SHA-256 digest, as hex, of the masked words, which the minted
    /// evidence binds.
    pub value_digest: String,
}
