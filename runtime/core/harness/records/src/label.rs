//! Labels, in the serialized form of the kernel.
//!
//! The kernel's types carry no JSON Schema, so each schema here is written by
//! hand to describe what the kernel's `serde` implementation reads and
//! writes. The crate's label test serializes every variant of the kernel's
//! atoms and fails when one stops matching.

use std::borrow::Cow;

use commonfabric_core_kernel as kernel;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A label: the kernel's `Label`, in the kernel's serialized form (AGENT-3).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Label(#[serde(deserialize_with = "label_object")] pub kernel::Label);

// JSON structs also accept positional arrays unless the decoder requires a map.
fn label_object<'de, D: serde::Deserializer<'de>>(decoder: D) -> Result<kernel::Label, D::Error> {
    struct Object;
    impl<'de> serde::de::Visitor<'de> for Object {
        type Value = kernel::Label;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a label object")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
            kernel::Label::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    decoder.deserialize_struct("Label", &["confidentiality", "integrity"], Object)
}

impl Label {
    /// Whether this is the public label: no confidentiality clause and no
    /// integrity atom, which is how a label written
    /// `{"confidentiality": [], "integrity": []}` reads. Content with this
    /// label may be shown to anyone and nothing vouches for it.
    pub fn is_public(&self) -> bool {
        self.0 == kernel::Label::default()
    }
}

impl From<kernel::Label> for Label {
    fn from(label: kernel::Label) -> Self {
        Self(label)
    }
}

impl From<Label> for kernel::Label {
    fn from(label: Label) -> Self {
        label.0
    }
}

/// Which prompt slot shaped an invocation: the kernel's
/// `PromptSlotInfluence`, in the kernel's serialized form (AGENT-54).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PromptInfluence(pub kernel::PromptSlotInfluence);

impl From<kernel::PromptSlotInfluence> for PromptInfluence {
    fn from(influence: kernel::PromptSlotInfluence) -> Self {
        Self(influence)
    }
}

impl From<PromptInfluence> for kernel::PromptSlotInfluence {
    fn from(influence: PromptInfluence) -> Self {
        influence.0
    }
}

/// The names under which the kernel's forms are committed. The examples need
/// not exercise them, because the label test covers every variant.
pub const KERNEL_FORMS: &[&str] = &[
    "Label",
    "Atom",
    "IntegrityAtom",
    "RuntimeEnvironment",
    "PolicyRef",
    "Operation",
    "ExternalIngest",
    "PromptSlotInfluence",
];

/// Declares a type that exists only to place one of the kernel's forms under
/// `$defs` by name.
macro_rules! kernel_form {
    ($marker:ident, $name:literal, |$generator:ident| $schema:expr) => {
        enum $marker {}

        impl JsonSchema for $marker {
            fn schema_name() -> Cow<'static, str> {
                $name.into()
            }

            fn json_schema($generator: &mut SchemaGenerator) -> Schema {
                $schema
            }
        }
    };
}

/// The form of a `[u8; 32]`, which `serde` writes as an array of numbers.
fn bytes32() -> Value {
    json!({
        "type": "array",
        "items": { "type": "integer", "minimum": 0, "maximum": 255 },
        "minItems": 32,
        "maxItems": 32,
    })
}

/// An object with exactly the one key `tag`, which is how `serde` writes a
/// variant that holds data.
fn variant(tag: &str, content: Value) -> Value {
    json!({
        "type": "object",
        "properties": { tag: content },
        "required": [tag],
        "additionalProperties": false,
    })
}

/// An object with the given properties, of which `required` must be present.
/// `closed` states whether the kernel refuses a field it does not know.
fn object(properties: Value, required: &[&str], closed: bool) -> Value {
    let mut schema = json!({
        "type": "object",
        "properties": properties,
        "required": required,
    });
    if closed {
        schema["additionalProperties"] = false.into();
    }
    schema
}

fn string() -> Value {
    json!({ "type": "string" })
}

fn optional_string() -> Value {
    json!({ "type": ["string", "null"] })
}

fn unsigned() -> Value {
    json!({ "type": "integer", "format": "uint64", "minimum": 0 })
}

impl JsonSchema for Label {
    fn schema_name() -> Cow<'static, str> {
        "Label".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let atom = generator.subschema_for::<AtomForm>();
        let integrity = generator.subschema_for::<IntegrityAtomForm>();
        json_schema!({
            "description": "A label in the kernel's serialized form: a conjunction of clauses, \
                each a disjunction of confidentiality atoms, and a set of integrity atoms.",
            "type": "object",
            "properties": {
                "confidentiality": {
                    "type": "array",
                    "items": { "type": "array", "items": atom },
                },
                "integrity": { "type": "array", "items": integrity },
            },
            "required": ["confidentiality", "integrity"],
            "additionalProperties": false,
        })
    }
}

/// An atom a mediator listed in a session's ceiling, which the ceiling
/// holds as a clause of its own (AGENT-60): the kernel's confidentiality
/// atom, in the kernel's serialized form.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Listed(pub kernel::Atom);

impl JsonSchema for Listed {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "Listed".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        generator.subschema_for::<AtomForm>()
    }
}

kernel_form!(AtomForm, "Atom", |generator| {
    let policy = generator.subschema_for::<PolicyRefForm>();
    let environment = generator.subschema_for::<RuntimeEnvironmentForm>();
    json_schema!({
        "description": "A confidentiality atom of the kernel.",
        "oneOf": [
            variant("user", string()),
            variant("service", string()),
            variant("displayable_to_user", string()),
            variant("expires", unsigned()),
            variant("ttl", unsigned()),
            variant("module_policy", json!(policy)),
            variant(
                "space_reader",
                object(
                    json!({ "space": bytes32(), "principal": string() }),
                    &["space", "principal"],
                    false,
                ),
            ),
            { "type": "string", "const": "custody_seal" },
            variant(
                "runtime",
                object(json!({ "environment": environment }), &["environment"], false),
            ),
            variant(
                "redacted",
                object(json!({ "digest": bytes32() }), &["digest"], false),
            ),
            variant(
                "resource",
                object(
                    json!({
                        "class": string(),
                        "subject": string(),
                        "scope": { "type": "object", "additionalProperties": string() },
                    }),
                    &["class", "subject", "scope"],
                    false,
                ),
            ),
            variant(
                "caveat",
                object(
                    json!({ "kind": string(), "source": variant("web_page", string()) }),
                    &["kind", "source"],
                    false,
                ),
            ),
        ],
    })
});

kernel_form!(PolicyRefForm, "PolicyRef", |_generator| {
    Schema::try_from(object(
        json!({
            "module": bytes32(),
            "symbol": string(),
            "digest": bytes32(),
            "space": bytes32(),
        }),
        &["module", "symbol", "digest", "space"],
        true,
    ))
    .expect("an object is a schema")
});

kernel_form!(RuntimeEnvironmentForm, "RuntimeEnvironment", |_generator| {
    let kind = |name: &str| json!({ "type": "string", "const": name });
    json_schema!({
        "description": "A runtime principal's environment, as the kernel writes it.",
        "oneOf": [
            object(
                json!({
                    "kind": kind("local"),
                    "device_id": string(),
                    "platform": optional_string(),
                    "app_id": optional_string(),
                    "attestation": optional_string(),
                }),
                &["kind", "device_id"],
                true,
            ),
            object(
                json!({
                    "kind": kind("confidential"),
                    "tee": string(),
                    "provider": string(),
                    "image_hash": string(),
                    "attestation": string(),
                }),
                &["kind", "tee", "provider", "image_hash", "attestation"],
                true,
            ),
            object(
                json!({
                    "kind": kind("server"),
                    "operator": string(),
                    "image_hash": optional_string(),
                    "attestation": optional_string(),
                }),
                &["kind", "operator"],
                true,
            ),
        ],
    })
});

kernel_form!(IntegrityAtomForm, "IntegrityAtom", |generator| {
    let atom = generator.subschema_for::<AtomForm>();
    let operation = generator.subschema_for::<OperationForm>();
    let ingest = generator.subschema_for::<ExternalIngestForm>();
    let influence = generator.subschema_for::<PromptInfluence>();
    json_schema!({
        "description": "An integrity atom of the kernel.",
        "oneOf": [
            variant(
                "transformed_by",
                object(
                    json!({ "chain": { "type": "array", "items": operation } }),
                    &["chain"],
                    true,
                ),
            ),
            variant(
                "policy_certified",
                object(
                    json!({
                        "policy_id": string(),
                        "enforcer": { "anyOf": [atom, { "type": "null" }] },
                    }),
                    &["policy_id"],
                    true,
                ),
            ),
            variant(
                "authored_by",
                object(
                    json!({ "sender": string(), "message_id": optional_string() }),
                    &["sender"],
                    true,
                ),
            ),
            variant("external_ingest", json!(ingest)),
            variant(
                "network_provenance",
                object(
                    json!({
                        "host": string(),
                        "tls": { "type": "boolean" },
                        "code_hash": optional_string(),
                    }),
                    &["host", "tls"],
                    true,
                ),
            ),
            variant(
                "runtime_image",
                object(json!({ "image_hash": string() }), &["image_hash"], true),
            ),
            variant(
                "represents_principal",
                object(json!({ "subject": string() }), &["subject"], true),
            ),
            variant(
                "authored_for",
                object(
                    json!({ "principal": string(), "delegate": string() }),
                    &["principal", "delegate"],
                    true,
                ),
            ),
            variant("prompt_slot_influence", json!(influence)),
            variant(
                "release_decided",
                object(
                    json!({
                        "declassifier": string(),
                        "site": string(),
                        "intent_id": string(),
                        "value_digest": string(),
                    }),
                    &["declassifier", "site", "intent_id", "value_digest"],
                    true,
                ),
            ),
            variant(
                "answer_released",
                object(
                    json!({
                        "person": string(),
                        "site": string(),
                        "intent_id": string(),
                        "structure_digest": string(),
                    }),
                    &["person", "site", "intent_id", "structure_digest"],
                    true,
                ),
            ),
            variant(
                "need_released",
                object(
                    json!({
                        "need": string(),
                        "browsing_scope": string(),
                        "intent_id": string(),
                        "basis": string(),
                        "value_digest": string(),
                    }),
                    &["need", "browsing_scope", "intent_id", "basis", "value_digest"],
                    true,
                ),
            ),
            variant(
                "fetch_prompt_covered",
                object(
                    json!({
                        "text_digest": string(),
                        "conversation": string(),
                        "intent_id": string(),
                    }),
                    &["text_digest", "conversation", "intent_id"],
                    true,
                ),
            ),
            variant(
                "generalized",
                object(
                    json!({
                        "level": string(),
                        "by": string(),
                        "input_digest": string(),
                        "value_digest": string(),
                    }),
                    &["level", "by", "input_digest", "value_digest"],
                    true,
                ),
            ),
        ],
    })
});

kernel_form!(OperationForm, "Operation", |_generator| {
    json_schema!({
        "description": "One step of a verified chain of operations.",
        "oneOf": [
            variant(
                "verified",
                object(
                    json!({ "code_hash": bytes32(), "operation": string() }),
                    &["code_hash", "operation"],
                    true,
                ),
            ),
            { "type": "string", "const": "custody_seal" },
        ],
    })
});

kernel_form!(ExternalIngestForm, "ExternalIngest", |_generator| {
    let receipt = |fields: &[&str]| {
        let mut properties = serde_json::Map::new();
        for field in fields.iter().chain(&["received_at", "value_digest"]) {
            properties.insert((*field).into(), string());
        }
        let required: Vec<&str> = properties.keys().map(String::as_str).collect();
        object(Value::Object(properties.clone()), &required, true)
    };
    let mut fetch = receipt(&[]);
    fetch["properties"]["kind"] = json!({ "type": "string", "const": "fetch" });
    fetch["properties"]["pinned_source"] = object(
        json!({ "url": string(), "commit_sha": string() }),
        &["url", "commit_sha"],
        true,
    );
    fetch["required"] = json!(["kind", "pinned_source", "received_at", "value_digest"]);
    json_schema!({
        "description": "Evidence that a value was admitted from outside, by the route it came.",
        "oneOf": [
            receipt(&["channel", "audience"]),
            fetch,
            receipt(&["url", "final_url"]),
            receipt(&["skill", "endpoint", "audience"]),
        ],
    })
});

impl JsonSchema for PromptInfluence {
    fn schema_name() -> Cow<'static, str> {
        "PromptSlotInfluence".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let optional_bytes32 = json!({ "anyOf": [bytes32(), { "type": "null" }] });
        let mut schema = object(
            json!({
                "role": { "type": "string", "enum": ["direct-command", "context", "quote"] },
                "kernel_name": string(),
                "surface": string(),
                "subject": string(),
                "event_id": optional_string(),
                "slot_digest": bytes32(),
                "value_digest": bytes32(),
                "snapshot_digest": optional_bytes32,
                "target_path": optional_string(),
            }),
            &[
                "role",
                "kernel_name",
                "surface",
                "subject",
                "slot_digest",
                "value_digest",
            ],
            true,
        );
        schema["description"] =
            "The kernel's record of the prompt slot that shaped an invocation.".into();
        Schema::try_from(schema).expect("an object is a schema")
    }
}

/// The host's confidentiality declaration. An empty list means public.
/// An omitted declaration gives no information.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Confidentiality(pub kernel::Confidentiality);

impl Confidentiality {
    /// Returns the declared label without adding integrity claims.
    pub fn label(&self) -> Label {
        Label(kernel::Label {
            confidentiality: self.0.clone(),
            integrity: Vec::new(),
        })
    }
}

impl JsonSchema for Confidentiality {
    fn schema_name() -> Cow<'static, str> {
        "Confidentiality".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let atom = generator.subschema_for::<AtomForm>();
        json_schema!({"type":"array","items":{"type":"array","minItems":1,"items":atom}})
    }
}

pub(crate) fn prompt<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Confidentiality>, D::Error> {
    let clauses = Confidentiality::deserialize(d)?;
    if clauses.0.iter().any(Vec::is_empty) {
        return Err(serde::de::Error::custom(
            "an empty prompt confidentiality clause",
        ));
    }
    Ok(Some(clauses))
}

/// A command's target. The host checks this promise at the actual write,
/// stores the input label and returns it on subsequent reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Value")]
pub struct Sink {
    pub confidentiality: Confidentiality,
    pub integrity: Vec<kernel::IntegrityAtom>,
}

impl TryFrom<Value> for Sink {
    type Error = serde_json::Error;

    fn try_from(mut value: Value) -> Result<Self, Self::Error> {
        use serde::de::Error;
        // A sink is a label object whose integrity floor defaults to empty.
        let fields = value
            .as_object_mut()
            .ok_or_else(|| Self::Error::custom("expected a sink object"))?;
        fields.entry("integrity").or_insert_with(|| json!([]));
        let Label(label) = serde_json::from_value(value)?;
        if label.confidentiality.iter().any(Vec::is_empty) {
            return Err(Self::Error::custom("an empty sink confidentiality clause"));
        }
        Ok(Self {
            confidentiality: Confidentiality(label.confidentiality),
            integrity: label.integrity,
        })
    }
}

impl JsonSchema for Sink {
    fn schema_name() -> Cow<'static, str> {
        "Sink".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let clauses = generator.subschema_for::<Confidentiality>();
        let integrity = generator.subschema_for::<IntegrityAtomForm>();
        json_schema!({"type":"object", "properties":{
            "confidentiality":clauses, "integrity":{"type":"array","items":integrity}
        }, "required":["confidentiality"], "additionalProperties":false})
    }
}

/// A sinked write's input. When incomplete, the host must store at least
/// the join with the target's label. It receives no integrity evidence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WriteLabel {
    #[serde(flatten)]
    pub label: Label,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complete: Option<bool>,
}
