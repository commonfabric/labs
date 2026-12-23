//! The types of every record of an agent harness run, of every message of the
//! control protocol, and of every body of the external tools protocol, with
//! the JSON Schema of each (RUN-17).
//!
//! The crate holds no behavior beyond encoding and decoding. `README.md`
//! says how the schemas are committed and how a record is added.
//!
//! A label that records prompt influence exists only in the kernel's native
//! build, so the crate is empty on WebAssembly.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

use schemars::{SchemaGenerator, generate::SchemaSettings};
use serde_json::{Value, json};

pub mod address;
pub mod cards;
pub mod control;
pub mod event;
pub mod export;
pub mod external;
pub mod ids;
pub mod label;
pub mod loop_tools;
pub mod profile;
pub mod prompt;
pub mod raw;
pub mod run;
pub mod schema;
pub mod sent;
pub mod snapshot;
pub mod tool;
pub mod usage;
pub mod worker;

pub use control::*;
pub use event::*;
pub use export::*;
pub use external::*;
pub use ids::*;
pub use label::{Confidentiality, Label, Listed, PromptInfluence, Sink, WriteLabel};
pub use loop_tools::*;
pub use profile::*;
pub use prompt::*;
pub use raw::*;
pub use run::*;
pub use schema::{Record, SchemaRevision, Stamp};
pub use sent::*;
pub use snapshot::*;
pub use tool::*;
pub use usage::*;
pub use worker::*;

/// The file under `schemas/` that holds every schema, each under `$defs` by
/// its name.
pub const BUNDLE_FILE: &str = "harness-records.schema.json";

/// The file under `schemas/` that lists the top-level schemas with their
/// revisions, the methods of the control protocol, the requests of the
/// external tools protocol, and the files of an export.
pub const INDEX_FILE: &str = "index.json";

/// A document that does not decode as the schema it was read as.
#[derive(Debug)]
pub enum ReencodeError {
    /// No top-level schema has this name.
    UnknownSchema(String),
    /// The document is not of the schema.
    Decode(serde_json::Error),
}

impl std::fmt::Display for ReencodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownSchema(name) => {
                let shown: String = name.chars().take(80).collect();
                write!(formatter, "{shown:?} is not the name of a top-level schema")
            }
            Self::Decode(error) => write!(formatter, "the document does not decode: {error}"),
        }
    }
}

impl std::error::Error for ReencodeError {}

/// Declares the top-level types: the name and the revision of each, the list
/// of them all, and decoding by name.
macro_rules! records {
    ($($type:ident = $revision:literal),* $(,)?) => {
        $(
            impl Record for $type {
                const NAME: &'static str = stringify!($type);
                const REVISION: u32 = $revision;
            }
        )*

        /// Every top-level schema: its name, and its revision.
        pub const RECORDS: &[(&str, u32)] = &[$((stringify!($type), $revision)),*];

        /// Decodes `text` as the top-level type named `schema` and encodes
        /// it again.
        pub fn reencode(schema: &str, text: &str) -> Result<String, ReencodeError> {
            match schema {
                $(stringify!($type) => serde_json::from_str::<$type>(text)
                    .and_then(|value| serde_json::to_string(&value))
                    .map_err(ReencodeError::Decode),)*
                unknown => Err(ReencodeError::UnknownSchema(unknown.into())),
            }
        }

        fn add_records(generator: &mut SchemaGenerator) {
            $(
                let reference = generator.subschema_for::<$type>();
                debug_assert_eq!(
                    reference.get("$ref").and_then(Value::as_str),
                    Some(concat!("#/$defs/", stringify!($type))),
                );
            )*
        }
    };
}

records!(
    // The control protocol.
    Message = 8,
    Request = 8,
    Response = 2,
    EventFrame = 6,
    NoticeFrame = 1,
    ConnectParams = 1,
    ConnectResult = 1,
    DescribeParams = 7,
    CapabilityDescription = 3,
    SessionOpenParams = 7,
    SessionParams = 4,
    SessionListParams = 1,
    SessionResult = 3,
    SessionListResult = 1,
    TurnStartParams = 6,
    TurnMessageParams = 6,
    TurnResult = 1,
    EventsReadParams = 2,
    EventsReadResult = 6,
    EventsFollowParams = 2,
    EventsFollowResult = 1,
    EventsStopParams = 1,
    EventsStopResult = 1,
    ExportParams = 1,
    ExportResult = 1,
    FilePutParams = 1,
    FilePutResult = 1,
    // Events and notices.
    Event = 9,
    SentEvent = 6,
    Notice = 1,
    // The records of a session.
    Snapshot = 7,
    TerminalReport = 2,
    Failure = 2,
    HandleTable = 4,
    UsageLedger = 2,
    TranscriptEntry = 2,
    SessionRemoval = 1,
    ExportSeal = 2,
    // Profiles.
    Profile = 6,
    ProfileSet = 6,
    // Tools and the external tools protocol.
    ToolDescriptor = 2,
    CallContext = 2,
    ToolOutcome = 6,
    Health = 1,
    ToolList = 5,
    CallRequest = 5,
    EndpointError = 1,
    // The loop's tools and its classes.
    FinishInput = 1,
    SubmitResultInput = 1,
    ReportProgressInput = 1,
    DelegateInput = 1,
    LoopClass = 1,
    // The worker.
    WorkerClaim = 1,
    WorkerResult = 1,
);

/// The schemas of records with their revisions, as the capability
/// description lists them (RUN-2).
pub fn schema_revisions() -> Vec<SchemaRevision> {
    RECORDS
        .iter()
        .map(|&(name, revision)| SchemaRevision {
            name: name.into(),
            revision,
        })
        .collect()
}

/// Generates the bundle that is committed as `schemas/harness-records.schema.json`:
/// one JSON Schema document that holds every type's schema under `$defs`.
pub fn bundle() -> Value {
    let mut generator = SchemaGenerator::new(SchemaSettings::draft2020_12());
    add_records(&mut generator);
    let mut definitions = Value::Object(generator.take_definitions(true));
    unwrap_descriptions(&mut definitions);
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "harness-records",
        "description": "Every record of an agent harness run, every message of the control \
            protocol, and every body of the external tools protocol. `index.json` lists the \
            top-level schemas, each of which is under `$defs` by its name.",
        "$defs": definitions,
    })
}

/// Joins the lines of each paragraph of every description, so that a
/// description does not change with the width of the source it was written
/// in.
fn unwrap_descriptions(schema: &mut Value) {
    match schema {
        Value::Object(object) => {
            for (keyword, value) in object {
                match value {
                    Value::String(text) if keyword == "description" => {
                        let paragraphs: Vec<String> = text
                            .split("\n\n")
                            .map(|paragraph| paragraph.replace('\n', " "))
                            .collect();
                        *text = paragraphs.join("\n\n");
                    }
                    other => unwrap_descriptions(other),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(unwrap_descriptions),
        _ => {}
    }
}

/// Generates the index that is committed as `schemas/index.json`.
pub fn index() -> Value {
    let methods: Vec<Value> = METHODS
        .iter()
        .map(|method| {
            json!({ "name": method.name, "params": method.params, "result": method.result })
        })
        .collect();
    let endpoint_requests: Vec<Value> = ENDPOINT_REQUESTS
        .iter()
        .map(|request| {
            json!({
                "method": request.method,
                "path": request.path,
                "body": request.body,
                "returns": request.returns,
            })
        })
        .collect();
    json!({
        "bundle": BUNDLE_FILE,
        "records": schema_revisions(),
        "methods": methods,
        "endpoint_requests": endpoint_requests,
        "export_files": EXPORT_FILES,
    })
}
