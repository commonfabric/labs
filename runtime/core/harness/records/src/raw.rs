//! JSON that is kept as the bytes it arrived in.

use std::{borrow::Cow, fmt};

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{
    Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned, de::Error as _,
};
use serde_json::{Value, value::RawValue};

/// Decodes an optional member that holds any JSON value. A member that is
/// present and `null` is a JSON `null`, and only a member that is absent is
/// `None`, so a result of `null` is kept apart from no result.
pub(crate) fn present<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

/// Decodes a member that holds one JSON object, kept as text.
pub(crate) fn object<'de, D: Deserializer<'de>>(deserializer: D) -> Result<RawJson, D::Error> {
    let raw = RawJson::deserialize(deserializer)?;
    if raw.is_object() {
        Ok(raw)
    } else {
        Err(D::Error::custom("the member is not a JSON object"))
    }
}

/// One JSON value, kept as text. Encoding writes the text as it was read.
///
/// A type that holds one decodes from JSON text. Decoding it from a
/// `serde_json::Value` reads the value's own rendering and not the bytes a
/// sender wrote.
#[derive(Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RawJson(Box<RawValue>);

impl RawJson {
    /// Encodes `value` as JSON text.
    pub fn encode<T: Serialize + ?Sized>(value: &T) -> Result<Self, serde_json::Error> {
        serde_json::value::to_raw_value(value).map(Self)
    }

    /// Decodes the text as a `T`.
    pub fn decode<T: DeserializeOwned>(&self) -> Result<T, serde_json::Error> {
        serde_json::from_str(self.0.get())
    }

    /// The JSON text.
    pub fn text(&self) -> &str {
        self.0.get()
    }

    /// Whether the value is a JSON object.
    pub fn is_object(&self) -> bool {
        self.text().starts_with('{')
    }
}

impl PartialEq for RawJson {
    fn eq(&self, other: &Self) -> bool {
        self.text() == other.text()
    }
}

impl Eq for RawJson {}

impl fmt::Debug for RawJson {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.text())
    }
}

impl JsonSchema for RawJson {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "RawJson".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        Schema::from(true)
    }
}

/// The JSON Schema of a result, with the text its author wrote. The model is
/// shown the text (AGENT-15), and the loop checks a result against the value.
/// Decoding and encoding keep the text byte for byte.
#[derive(Clone)]
pub struct ResultSchema {
    text: RawJson,
    value: Value,
}

impl ResultSchema {
    /// The schema as its author wrote it.
    pub fn text(&self) -> &str {
        self.text.text()
    }

    /// The schema as a value.
    pub fn value(&self) -> &Value {
        &self.value
    }
}

impl TryFrom<RawJson> for ResultSchema {
    type Error = serde_json::Error;

    /// Refuses a text that JSON admits and a value cannot hold, such as a
    /// number that is out of range.
    fn try_from(text: RawJson) -> Result<Self, serde_json::Error> {
        let value = text.decode()?;
        Ok(Self { text, value })
    }
}

impl From<Value> for ResultSchema {
    fn from(value: Value) -> Self {
        let text = RawJson::encode(&value).expect("a JSON value encodes as JSON");
        Self { text, value }
    }
}

impl PartialEq for ResultSchema {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl Eq for ResultSchema {}

impl fmt::Debug for ResultSchema {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.text.fmt(formatter)
    }
}

impl Serialize for ResultSchema {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.text.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ResultSchema {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(RawJson::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

impl JsonSchema for ResultSchema {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "ResultSchema".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        Schema::from(true)
    }
}

/// The greatest size of a caller's record, in bytes (RUN-11).
pub const CALLER_RECORD_MAX_BYTES: usize = 16 * 1024;

/// A caller's record: one JSON object of at most 16 KiB that the harness
/// stores with the snapshot and never reads (RUN-11). A caller puts its own
/// identifiers there. Decoding and encoding keep it byte for byte.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct CallerRecord(RawJson);

impl CallerRecord {
    /// The record's JSON text, as the caller sent it.
    pub fn text(&self) -> &str {
        self.0.text()
    }
}

impl TryFrom<RawJson> for CallerRecord {
    type Error = InvalidCallerRecord;

    fn try_from(raw: RawJson) -> Result<Self, InvalidCallerRecord> {
        if !raw.is_object() {
            Err(InvalidCallerRecord::NotAnObject)
        } else if raw.text().len() > CALLER_RECORD_MAX_BYTES {
            Err(InvalidCallerRecord::TooLarge {
                bytes: raw.text().len(),
            })
        } else {
            Ok(Self(raw))
        }
    }
}

impl<'de> Deserialize<'de> for CallerRecord {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(RawJson::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

/// Why some JSON is not a caller's record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidCallerRecord {
    /// The JSON is not an object.
    NotAnObject,
    /// The object is larger than `CALLER_RECORD_MAX_BYTES`.
    TooLarge {
        /// The object's size in bytes.
        bytes: usize,
    },
}

impl fmt::Display for InvalidCallerRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnObject => formatter.write_str("a caller's record is one JSON object"),
            Self::TooLarge { bytes } => write!(
                formatter,
                "a caller's record of {bytes} bytes is over the bound of \
                 {CALLER_RECORD_MAX_BYTES} bytes"
            ),
        }
    }
}

impl std::error::Error for InvalidCallerRecord {}

impl JsonSchema for CallerRecord {
    fn schema_name() -> Cow<'static, str> {
        "CallerRecord".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A caller's record: one JSON object of at most 16 KiB that the \
                harness stores with the snapshot and never reads (RUN-11).",
            "type": "object",
        })
    }
}
