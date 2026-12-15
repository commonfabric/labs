//! Prompt parts and the evidence of a direct command (AGENT-8, AGENT-50).

use commonfabric_core_kernel as kernel;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};

use crate::{
    ids::{Digest, EvidenceSignature, SessionId},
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

    /// The message a surface signs to state that it captured this command for
    /// `session` (RUN-26): the whole of the evidence, with a name that no
    /// other signed message starts with, and the session the command is for.
    ///
    /// The message is a sequence of fields, each its length in bytes as 8
    /// bytes, the most significant first, and then its bytes: the name
    /// `commonfabric.harness.prompt-evidence`; the session; the source; the
    /// role as a record writes it; the kernel's name; the surface; the
    /// subject; the capture; the 32 bytes of the slot's digest and of the
    /// value's; the snapshot's digest; the target path; and the label as its
    /// JSON text with no space between tokens. Each field that can be absent
    /// (the capture, the snapshot's digest, and the target path) is one byte
    /// 0 where it is absent, and one byte 1 followed by its bytes where it is
    /// present.
    pub fn signed_message(&self, session: &SessionId) -> Vec<u8> {
        let influence = &self.influence.0;
        let optional = |value: Option<&[u8]>| match value {
            None => vec![0],
            Some(bytes) => [&[1], bytes].concat(),
        };
        let role = match influence.role {
            kernel::PromptSlotRole::DirectCommand => "direct-command",
            kernel::PromptSlotRole::Context => "context",
            kernel::PromptSlotRole::Quote => "quote",
        };
        let capture = optional(influence.event_id.as_deref().map(str::as_bytes));
        let snapshot = optional(influence.snapshot_digest.as_ref().map(|digest| &digest[..]));
        let target = optional(influence.target_path.as_deref().map(str::as_bytes));
        let label = serde_json::to_string(&self.label).expect("a label encodes as JSON");
        let fields: [&[u8]; 13] = [
            b"commonfabric.harness.prompt-evidence",
            session.as_str().as_bytes(),
            self.source.as_bytes(),
            role.as_bytes(),
            influence.kernel_name.as_bytes(),
            influence.surface.as_bytes(),
            influence.subject.as_bytes(),
            &capture,
            &influence.slot_digest,
            &influence.value_digest,
            &snapshot,
            &target,
            label.as_bytes(),
        ];
        let mut message = Vec::new();
        for field in fields {
            message.extend_from_slice(&(field.len() as u64).to_be_bytes());
            message.extend_from_slice(field);
        }
        message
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
    /// The role the sender states. The loop gives a part with no accepted
    /// evidence the role `context`, whatever is stated here.
    pub role: PromptRole,
    /// The part's text or its image. The evidence's digest is of the bytes
    /// of either.
    #[serde(flatten)]
    pub content: PartContent,
    /// The label the sender states for the part. The harness joins it with
    /// the default label of the connection (RUN-26).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
    /// The evidence of a direct command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<PromptEvidence>,
    /// The signature of the surface the evidence names, over
    /// `PromptEvidence::signed_message`. Evidence whose signature is absent
    /// or does not verify is not accepted, and the part is context (RUN-26).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<EvidenceSignature>,
    /// For a part that is an image: the image's bytes. A sender leaves them
    /// out where the session already holds the file `image` names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<ImageData>,
}

/// The bytes of an image a prompt part carries, in the standard base64
/// alphabet with padding. The harness stores them as the file the part's
/// `image` names, and no record holds them.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct ImageData(pub String);

impl std::fmt::Debug for ImageData {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "ImageData({} characters)", self.0.len())
    }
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
    /// The evidence the part arrived with, whether or not it was accepted.
    /// Its `influence` is the `PromptSlotInfluence` atom of AGENT-54.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<PromptEvidence>,
}
