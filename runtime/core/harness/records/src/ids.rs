//! Identifiers, and the strings whose form a schema states.

use std::{borrow::Cow, fmt};

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// Declares an identifier: a string the harness assigns and never changes
/// (RUN-4, AH-INT-1).
macro_rules! identifier {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(
            Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
        )]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// The identifier's text.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<&str> for $name {
            fn from(text: &str) -> Self {
                Self(text.into())
            }
        }

        impl From<String> for $name {
            fn from(text: String) -> Self {
                Self(text)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

identifier!(
    /// The identifier of a session.
    SessionId
);
identifier!(
    /// The identifier of a turn: one prompt to a session and the work that
    /// follows from it.
    TurnId
);
identifier!(
    /// The identifier of a run: the execution of one turn.
    RunId
);
identifier!(
    /// The identifier a caller gives a request of the control protocol, which
    /// the response repeats (RUN-6).
    RequestId
);
identifier!(
    /// The identifier of a stored event.
    EventId
);
identifier!(
    /// The identifier of a tool call, derived from the run's identifier, the
    /// identifier of the model's response, and the call's ordinal in it
    /// (AGENT-12).
    CallId
);
identifier!(
    /// The identifier of one attempt of a model request (AGENT-23).
    AttemptId
);
identifier!(
    /// The identifier of a model's response.
    ResponseId
);
identifier!(
    /// A key a caller states so that a request delivered twice starts one
    /// session or one turn (RUN-4).
    IdempotencyKey
);
identifier!(
    /// The name of a profile in the configuration.
    ProfileName
);
identifier!(
    /// The name a profile gives one of its providers.
    ProviderName
);
identifier!(
    /// A short token by which a model names something the session holds
    /// (AGENT-35). A model is shown handles and never addresses.
    Handle
);

/// A time, in milliseconds since the Unix epoch.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct Timestamp(pub u64);

/// A string that failed the form its type requires.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidText {
    /// What the string was to be, as the phrase "a tool name".
    pub expected: &'static str,
    /// The pattern the string does not match.
    pub pattern: &'static str,
    /// The string.
    pub text: String,
}

impl fmt::Display for InvalidText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown: String = self.text.chars().take(80).collect();
        write!(
            formatter,
            "{shown:?} is not {}: it does not match `{}`",
            self.expected, self.pattern
        )
    }
}

impl std::error::Error for InvalidText {}

/// Declares a string whose form a pattern states. Decoding refuses a string
/// that does not match, so the type and its schema accept the same strings.
macro_rules! formed_string {
    (
        $(#[$doc:meta])*
        $name:ident, $expected:literal, $pattern:literal, $max_length:expr, $matches:expr
    ) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            /// The regular expression every value matches, as the schema
            /// states it.
            pub const PATTERN: &'static str = $pattern;

            /// The greatest length of a value in characters, where the form
            /// bounds it.
            pub const MAX_LENGTH: Option<usize> = $max_length;

            /// Whether `text` has the form this type requires.
            pub fn matches(text: &str) -> bool {
                let matches: fn(&str) -> bool = $matches;
                matches(text)
            }

            /// Returns `text` as a value, or the refusal where it does not
            /// have the form.
            pub fn new(text: impl Into<String>) -> Result<Self, InvalidText> {
                Self::try_from(text.into())
            }

            /// The value's text.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = InvalidText;

            fn try_from(text: String) -> Result<Self, InvalidText> {
                if Self::matches(&text) {
                    Ok(Self(text))
                } else {
                    Err(InvalidText {
                        expected: $expected,
                        pattern: $pattern,
                        text,
                    })
                }
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> String {
                value.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                let mut schema = json_schema!({
                    "description": concat!("A string that is ", $expected, "."),
                    "type": "string",
                    "pattern": $pattern,
                });
                if let Some(length) = Self::MAX_LENGTH {
                    schema.insert("maxLength".into(), length.into());
                }
                schema
            }
        }
    };
}

fn lower_or_digit(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit()
}

fn lower_hexadecimal(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

fn starts_lower_then(text: &str, rest: fn(u8) -> bool) -> bool {
    let bytes = text.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_lowercase) && bytes[1..].iter().all(|&byte| rest(byte))
}

formed_string!(
    /// The name of a tool, unique in a session (TOOL-3).
    ToolName,
    "a tool name",
    "^[a-z][a-z0-9_]*$",
    None,
    |text| starts_lower_then(text, |byte| lower_or_digit(byte) || byte == b'_')
);

formed_string!(
    /// The class of a failure, a refusal, or an error: a short name a program
    /// compares. The classes the specification names are constants of this
    /// type, and a provider or a server may state others.
    Class,
    "a class",
    "^[a-z][a-z0-9-]*$",
    None,
    |text| starts_lower_then(text, |byte| lower_or_digit(byte) || byte == b'-')
);

formed_string!(
    /// The digest of some bytes: 32 bytes in lowercase hexadecimal. A file of
    /// an output or of an attachment is named by one (AGENT-48).
    Digest,
    "a digest of 64 lowercase hexadecimal digits",
    "^[0-9a-f]{64}$",
    None,
    |text| text.len() == 64
        && text.bytes().all(lower_hexadecimal)
);

formed_string!(
    /// The Ed25519 signature a surface makes over the evidence of a direct
    /// command, as `PromptEvidence::signed_message` writes it (RUN-26).
    EvidenceSignature,
    "an Ed25519 signature of 128 lowercase hexadecimal digits",
    "^[0-9a-f]{128}$",
    None,
    |text| text.len() == 128 && text.bytes().all(lower_hexadecimal)
);

formed_string!(
    /// One value of the attribution a model request carries: at most 48
    /// characters that cannot break a header (AGENT-24).
    AttributionValue,
    "an attribution value of at most 48 letters, digits, and `._:-`",
    "^[A-Za-z0-9._:-]+$",
    Some(48),
    |text| (1..=48).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
);

impl Digest {
    /// The SHA-256 digest of `bytes`.
    pub fn of(bytes: &[u8]) -> Self {
        Self::from_bytes(Sha256::digest(bytes).into())
    }

    /// The digest whose 32 bytes are `bytes`.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(hexadecimal(&bytes))
    }

    /// The digest's 32 bytes.
    pub fn to_bytes(&self) -> [u8; 32] {
        from_hexadecimal(&self.0)
    }
}

/// `bytes` in lowercase hexadecimal.
fn hexadecimal(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        text.push(DIGITS[usize::from(byte >> 4)] as char);
        text.push(DIGITS[usize::from(byte & 15)] as char);
    }
    text
}

/// The bytes `digits` denotes: `N` bytes as `2 * N` lowercase hexadecimal
/// digits, which a type's constructor has checked.
fn from_hexadecimal<const N: usize>(digits: &str) -> [u8; N] {
    let value = |digit: u8| match digit {
        b'0'..=b'9' => digit - b'0',
        _ => digit - b'a' + 10,
    };
    let digits = digits.as_bytes();
    std::array::from_fn(|index| value(digits[2 * index]) << 4 | value(digits[2 * index + 1]))
}

impl EvidenceSignature {
    /// The signature of these 64 bytes.
    pub fn from_bytes(bytes: [u8; 64]) -> Self {
        Self(hexadecimal(&bytes))
    }

    /// The signature's 64 bytes.
    pub fn to_bytes(&self) -> [u8; 64] {
        from_hexadecimal(&self.0)
    }
}

impl Class {
    fn named(name: &'static str) -> Self {
        debug_assert!(Self::matches(name));
        Self(name.into())
    }

    /// A method or a field the harness does not list (RUN-6, RUN-2).
    pub fn unsupported() -> Self {
        Self::named("unsupported")
    }

    /// A configuration that cannot be used (AGENT-6, RUN-14).
    pub fn configuration() -> Self {
        Self::named("configuration")
    }

    /// A model service or its gateway failed (AGENT-22).
    pub fn gateway() -> Self {
        Self::named("gateway")
    }

    /// An engine session was closed for want of authority (TOOL-13).
    pub fn authority() -> Self {
        Self::named("authority")
    }

    /// A run in flight when the process ended was not resumed (RUN-25).
    pub fn interrupted() -> Self {
        Self::named("interrupted")
    }

    /// Another claimant holds the request a run was serving (RUN-15).
    pub fn superseded() -> Self {
        Self::named("superseded")
    }

    /// A pending call reached the deadline its profile gives it (TOOL-12).
    pub fn timeout() -> Self {
        Self::named("timeout")
    }

    /// The server reported a fault (TOOL-18).
    pub fn fault() -> Self {
        Self::named("fault")
    }

    /// The plan of the instance a tool calls has changed (TOOL-18).
    pub fn plan_changed() -> Self {
        Self::named("plan-changed")
    }

    /// Whether a call took effect is not known (TOOL-18).
    pub fn unknown_effect() -> Self {
        Self::named("unknown-effect")
    }

    /// A person declined a proposal (TOOL-19).
    pub fn declined() -> Self {
        Self::named("declined")
    }

    /// A call lacked evidence of a direct command (TOOL-19, AGENT-30).
    pub fn evidence() -> Self {
        Self::named("evidence")
    }

    /// The server rejected an event the model can correct (TOOL-18).
    pub fn invalid() -> Self {
        Self::named("invalid")
    }

    /// What a call named does not exist (TOOL-18).
    pub fn not_found() -> Self {
        Self::named("not-found")
    }
}
