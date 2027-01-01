//! The files of an export (RUN-18), and the store's record that a session's
//! records were removed (RUN-20).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    ids::{CallId, Digest, RunId, SessionId, Timestamp},
    prompt::{PartContent, PromptRole},
    run::ShownOutcome,
    schema::Stamp,
    tool::Content,
    usage::RunUsageEntry,
};

/// How a file of an export holds its records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileForm {
    /// One JSON document.
    Document,
    /// One JSON document on each line, in order.
    Lines,
    /// A directory.
    Directory,
}

/// One file of an export.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ExportFile {
    /// The file's path in the export's directory.
    pub path: &'static str,
    /// How it holds its records.
    pub form: FileForm,
    /// The schema of each record, where the file holds records.
    pub schema: Option<&'static str>,
    /// What the file holds.
    pub holds: &'static str,
}

/// The files of an export of one session (RUN-18). A file appears under
/// its name only when it is complete.
pub const EXPORT_FILES: &[ExportFile] = &[
    ExportFile {
        path: "seal.json",
        form: FileForm::Document,
        schema: Some("ExportSeal"),
        holds: "The root session's signature over the files of the whole tree.",
    },
    ExportFile {
        path: "snapshot.json",
        form: FileForm::Document,
        schema: Some("Snapshot"),
        holds: "The snapshot.",
    },
    ExportFile {
        path: "events.jsonl",
        form: FileForm::Lines,
        schema: Some("Event"),
        holds: "The events in order, each with its labels and its raw members.",
    },
    ExportFile {
        path: "transcript.jsonl",
        form: FileForm::Lines,
        schema: Some("TranscriptEntry"),
        holds: "The transcript read from the events.",
    },
    ExportFile {
        path: "decisions.jsonl",
        form: FileForm::Lines,
        schema: Some("Event"),
        holds: "The events of the kind `decision`, with the labels and the evidence each was \
                made on.",
    },
    ExportFile {
        path: "handles.json",
        form: FileForm::Document,
        schema: Some("HandleTable"),
        holds: "The handle table.",
    },
    ExportFile {
        path: "usage.json",
        form: FileForm::Document,
        schema: Some("UsageLedger"),
        holds: "The usage of each run.",
    },
    ExportFile {
        path: "reports.jsonl",
        form: FileForm::Lines,
        schema: Some("TerminalReport"),
        holds: "The terminal report of each run, in order.",
    },
    ExportFile {
        path: "outputs",
        form: FileForm::Directory,
        schema: None,
        holds: "The files of outputs and of attachments, each named by the digest of its \
                content.",
    },
    ExportFile {
        path: "children",
        form: FileForm::Directory,
        schema: None,
        holds: "One directory for each child, named by the child's session and laid out as \
                this one is.",
    },
];

/// A tool call of a model's message, with its whole input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptCall {
    /// The call.
    pub call: CallId,
    /// The tool, as the model named it.
    pub tool: String,
    /// The whole input.
    pub input: Content,
}

/// The kind and the body of an entry of a transcript.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "body", rename_all = "kebab-case")]
pub enum TranscriptBody {
    /// A prompt part the model was shown.
    Prompt {
        /// The role the loop gave the part.
        role: PromptRole,
        /// The part's text or its image.
        #[serde(flatten)]
        content: PartContent,
    },
    /// A message of the model.
    Model {
        /// The message's text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// The message's tool calls.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        calls: Vec<TranscriptCall>,
    },
    /// The outcome of a tool call, as the model was shown it.
    Tool {
        /// The call.
        call: CallId,
        /// The outcome.
        outcome: ShownOutcome,
    },
    /// The summary that replaced the context (AGENT-19).
    Summary {
        /// The summary.
        text: String,
    },
}

/// One entry of a session's transcript, read from an event of its log
/// (AGENT-45).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptEntry {
    /// The record's schema.
    pub schema: Stamp<TranscriptEntry>,
    /// The session.
    pub session: SessionId,
    /// The position of the event the entry was read from.
    pub position: u64,
    /// When that event was recorded.
    pub time: Timestamp,
    /// The run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunId>,
    /// The kind and the body.
    #[serde(flatten)]
    pub body: TranscriptBody,
}

/// The usage of a session, run by run (AH-USAGE-1, AH-USAGE-2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageLedger {
    /// The record's schema.
    pub schema: Stamp<UsageLedger>,
    /// The session.
    pub session: SessionId,
    /// The session's runs, in order.
    pub runs: Vec<RunUsageEntry>,
}

/// The store's record that a closed session's records were removed
/// (RUN-20).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionRemoval {
    /// The record's schema.
    pub schema: Stamp<SessionRemoval>,
    /// The session whose records were removed.
    pub session: SessionId,
    /// When they were removed.
    pub removed: Timestamp,
    /// The directory they were exported to first, where the configuration
    /// asks for an export.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exported_to: Option<String>,
}

/// A public key as a JSON Web Key (RFC 7517), with its required members
/// alone, in the order of their names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Jwk {
    /// The algorithm the key signs with.
    pub alg: String,
    /// The key type.
    pub kty: String,
    /// The public key, in base64url.
    #[serde(rename = "pub")]
    pub public: String,
}

/// The header of a seal's signature that the signature does not cover.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SealHeader {
    /// The signing key. The signer's DID is derived from it.
    pub jwk: Jwk,
}

/// A signature over the complete export, written last. The signer identifies
/// the session key so a reader can compare it with a previously pinned key.
///
/// `protected`, `header` and `signature` are the members of a JSON Web
/// Signature (RFC 7515) in its flattened form. Its payload is detached: it
/// is what [`ExportSeal::statement`] returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExportSeal {
    /// The record's schema.
    pub schema: Stamp<ExportSeal>,
    /// The root session.
    pub session: SessionId,
    /// The last link of the chain over all files except this one.
    pub digest: Digest,
    /// The signing key's DID.
    pub signer: String,
    /// The header the signature covers, which names the algorithm, in
    /// base64url.
    pub protected: String,
    /// The header the signature does not cover.
    pub header: SealHeader,
    /// The signature alone, in base64url.
    pub signature: String,
}

impl ExportSeal {
    /// Bind each path and its bytes in lexicographic path order. Each
    /// link consists of three fixed-width SHA-256 digests.
    pub fn chain(files: &std::collections::BTreeMap<String, Digest>) -> Digest {
        files.iter().fold(
            Digest::of(b"commonfabric/harness/export"),
            |prior, (path, content)| {
                Digest::of(
                    &[
                        prior.to_bytes(),
                        Digest::of(path.as_bytes()).to_bytes(),
                        content.to_bytes(),
                    ]
                    .concat(),
                )
            },
        )
    }

    /// The domain-separated bytes that are the payload of the exporter's
    /// signature.
    pub fn statement(&self) -> Vec<u8> {
        format!(
            "commonfabric/harness/export/v2/{}/{}",
            self.session, self.digest
        )
        .into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Call, CallError, ExportParams, ExportResult, Request, Response};
    use serde_json::json;
    use std::error::Error;

    #[test]
    fn a_transfer_in_a_child_belongs_to_that_child_in_the_export() {
        let mut seal: ExportSeal =
            serde_json::from_str(include_str!("../examples/ExportSeal.session.json")).unwrap();
        let event = Digest::of(include_bytes!("../examples/Event.sink.json"));
        seal.digest =
            ExportSeal::chain(&[("children/one/events.jsonl".into(), event.clone())].into());
        let statement = seal.statement();
        seal.digest = ExportSeal::chain(&[("events.jsonl".into(), event)].into());
        assert_ne!(statement, seal.statement());
        let other = seal.statement();
        seal.session = "another".into();
        assert_ne!(other, seal.statement());
    }

    #[test]
    fn a_transfer_export_keeps_the_revision_it_was_written_with() {
        let current = Stamp::<ExportSeal>::default();
        assert_eq!(current.name(), "ExportSeal");
        let read = |revision| {
            serde_json::from_value::<Stamp<ExportSeal>>(
                json!({"name":"ExportSeal","revision":revision}),
            )
        };
        assert!(read(0).is_err());
        let earlier = read(1).unwrap();
        assert_ne!(earlier, current);
        assert_eq!(format!("{earlier:?}"), "ExportSeal@1");
    }

    #[test]
    fn a_transfer_export_request_keeps_its_session_and_refuses_missing_parameters() {
        let call = Call::Export(ExportParams {
            session: "one".into(),
            directory: "out".into(),
        });
        let mut request = Request::new("first".into(), &call).unwrap();
        assert_eq!(request.call().unwrap(), call);
        let result = ExportResult {
            directory: "out".into(),
            files: vec!["children/one/events.jsonl".into()],
        };
        let response = Response::result(request.id.clone(), &result).unwrap();
        assert_eq!(response.id, request.id);
        assert_eq!(
            response.result.unwrap().decode::<ExportResult>().unwrap(),
            result
        );

        request.params = crate::RawJson::encode(&json!({"directory":"out"})).unwrap();
        let params = request.call().unwrap_err();
        assert!(matches!(params, CallError::Params(_)));
        assert!(params.source().is_some());
        assert!(params.to_string().contains("session"));
        request.method = "unknown".into();
        let method = request.call().unwrap_err();
        assert!(matches!(method, CallError::UnknownMethod(_)));
        assert!(method.source().is_none());
        assert!(method.to_string().contains("unknown"));
    }
}
