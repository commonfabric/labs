//! What the loop needs that the records crate does not hold yet.
//!
//! Each item states where it belongs in the records crate. The module is
//! kept apart so that an item moves there with its doc comment and leaves
//! nothing behind.

use std::num::NonZeroU32;

use commonfabric_core_kernel as kernel;
use harness_records::{
    Handle, Label, LoopTool, ProfileName, ReferencePosition, RunsIn, ToolDescriptor, ToolEffect,
    ToolName,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A tool as a provider describes it, with the label of its description.
///
/// Belongs in `ToolDescriptor` as a member `label`: a description enters the
/// model's context, its label joins the conversation's, and a tool whose
/// description is above the ceiling is not offered (AGENT-28, TOOL-16).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Described {
    /// The descriptor.
    pub descriptor: ToolDescriptor,
    /// The label of the description. What the loop does with it depends on
    /// the provider's trust kind, as for an outcome's label (TOOL-8).
    pub label: Option<Label>,
}

/// The origin a provider states for an outcome's content, as the kernel
/// reads one for an external ingest.
///
/// Belongs in `ToolOutcome` as a member `origin`, in a form that serializes:
/// TOOL-8 has the loop assign "the label the kernel gives an external ingest
/// of the origin the provider states", and an outcome has no member that
/// states one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatedOrigin {
    /// Where the content came from.
    pub origin: kernel::IngestOrigin,
    /// The origin the provider authenticated, which the kernel compares with
    /// `origin`. A fetch of a URL authenticates none.
    pub authenticated: Option<kernel::IngestOrigin>,
    /// When the provider received the content, as RFC 3339 in UTC.
    pub received_at: String,
    /// The SHA-256 digest of the content.
    pub value_digest: [u8; 32],
}

/// The limits of a run that `Limits` has no member for.
///
/// Belongs in `Limits` as a member `model_attempts`: AGENT-17 says the
/// profile's limits state how many times a model request is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttemptLimit {
    /// The greatest number of attempts of one model request.
    pub model_attempts: NonZeroU32,
}

/// How a turn ended, as the model states it with `finish` (AGENT-16).
///
/// Belongs beside `LoopTool`, and in `RunOutcome::Completed` as a member
/// that tells a caller a completed turn from one that ended with a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FinishHow {
    /// The model did what the turn asked.
    Completed,
    /// The model asks the caller a question and waits for the next turn.
    Question,
    /// The model could not do what the turn asked.
    GaveUp,
}

/// The input of `finish` (AGENT-16).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishInput {
    /// A message for the caller.
    pub message: String,
    /// How the turn ended.
    pub how: FinishHow,
}

/// The input of `submit_result` (AGENT-16).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmitResultInput {
    /// The result, which is checked against the schema the run owes.
    pub result: Value,
}

/// The input of `report_progress` (AGENT-16).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportProgressInput {
    /// A message for the caller.
    pub message: String,
}

/// The input of `delegate` (AGENT-16, AGENT-40).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegateInput {
    /// What the child is to do. It becomes the child's prompt, as context
    /// (AGENT-55).
    pub goal: String,
    /// The name of the child's profile.
    pub profile: ProfileName,
    /// The handles the child is to hold.
    #[serde(default)]
    pub handles: Vec<Handle>,
}

/// The name of one of the loop's tools, as a model writes it.
pub fn loop_tool_name(tool: LoopTool) -> &'static str {
    match tool {
        LoopTool::Finish => "finish",
        LoopTool::SubmitResult => "submit_result",
        LoopTool::ReportProgress => "report_progress",
        LoopTool::Delegate => "delegate",
    }
}

/// The four tools the loop implements itself.
pub const LOOP_TOOLS: [LoopTool; 4] = [
    LoopTool::Finish,
    LoopTool::SubmitResult,
    LoopTool::ReportProgress,
    LoopTool::Delegate,
];

/// The descriptor of one of the loop's tools, with the schema of its input.
///
/// Belongs in the records crate with the committed schemas: AGENT-16 says
/// the schema of each input is there.
pub fn loop_tool(tool: LoopTool) -> ToolDescriptor {
    let text = json!({ "type": "string" });
    let (title, description, input_schema, effect, references) = match tool {
        LoopTool::Finish => (
            "Finish the turn",
            "Ends the turn. `message` is shown to the caller. `how` says how the turn ended: \
             `completed` when the work is done, `question` when you need an answer from the \
             caller before you can go on, and `gave-up` when the work cannot be done.",
            json!({
                "type": "object",
                "properties": {
                    "message": text,
                    "how": { "type": "string", "enum": ["completed", "question", "gave-up"] },
                },
                "required": ["message", "how"],
                "additionalProperties": false,
            }),
            ToolEffect::Read,
            Vec::new(),
        ),
        LoopTool::SubmitResult => (
            "Submit the result",
            "Supplies the result of the run. `result` is checked against the schema the run \
             was given, and a result that does not match is refused with what does not match.",
            json!({
                "type": "object",
                "properties": { "result": {} },
                "required": ["result"],
                "additionalProperties": false,
            }),
            ToolEffect::Read,
            Vec::new(),
        ),
        LoopTool::ReportProgress => (
            "Report progress",
            "Sends `message` to the caller while the turn goes on.",
            json!({
                "type": "object",
                "properties": { "message": text },
                "required": ["message"],
                "additionalProperties": false,
            }),
            ToolEffect::Read,
            Vec::new(),
        ),
        LoopTool::Delegate => (
            "Delegate to a child run",
            "Starts a child run with the profile named `profile` and waits for what it \
             returns. `goal` is all the child is told: it starts with an empty context. \
             `handles` are the handles the child is to hold, and it holds no other.",
            json!({
                "type": "object",
                "properties": {
                    "goal": text,
                    "profile": text,
                    "handles": { "type": "array", "items": text },
                },
                "required": ["goal", "profile"],
                "additionalProperties": false,
            }),
            // The class of a call is the widest class the child's profile
            // grants, so it depends on the input (AGENT-55).
            ToolEffect::ByInput,
            vec![ReferencePosition {
                pointer: "/handles".into(),
                kind: None,
            }],
        ),
    };
    ToolDescriptor {
        name: ToolName::new(loop_tool_name(tool)).expect("a loop tool's name is a tool name"),
        title: title.into(),
        description: description.into(),
        input_schema,
        effect,
        references,
        concurrent: false,
        repeatable_for_ms: None,
        runs_in: RunsIn::Process,
        owes: Vec::new(),
        view_bytes: None,
    }
}

/// The classes the loop gives a failure, a refusal, and a withheld outcome,
/// beside those the records crate names.
///
/// Belongs in `Class` as constructors, so that a caller compares a class
/// with a name the records crate publishes.
pub mod class {
    use harness_records::Class;

    fn named(name: &str) -> Class {
        Class::new(name).expect("the loop's classes have the form of a class")
    }

    /// A run ended at one of its limits (AGENT-10).
    pub fn limit() -> Class {
        named("limit")
    }

    /// A run ended while it owed something (AGENT-15).
    pub fn owed() -> Class {
        named("owed")
    }

    /// The model ended the turn and said it could not do the work
    /// (AGENT-16).
    pub fn gave_up() -> Class {
        named("gave-up")
    }

    /// A label is above the ceiling it was tested against (AGENT-27,
    /// AGENT-39, AGENT-50).
    pub fn ceiling() -> Class {
        named("ceiling")
    }

    /// An outcome has no label where its provider's trust kind requires one
    /// (TOOL-8).
    pub fn unlabeled() -> Class {
        named("unlabeled")
    }

    /// A reference position holds something that is not a handle of the
    /// session (AGENT-36).
    pub fn handle() -> Class {
        named("handle")
    }

    /// The conversation's label does not flow to a destination (AGENT-56).
    pub fn destination() -> Class {
        named("destination")
    }

    /// A call was canceled with its run (AGENT-18).
    pub fn cancelled() -> Class {
        named("cancelled")
    }

    /// A call of a response was not run, because its run ended first.
    pub fn not_run() -> Class {
        named("not-run")
    }

    /// A child run did not complete (AGENT-42).
    pub fn child() -> Class {
        named("child")
    }

    /// A turn was started while the session's run was in flight (RUN-3).
    pub fn busy() -> Class {
        named("busy")
    }

    /// The store failed (AGENT-45).
    pub fn store() -> Class {
        named("store")
    }

    /// The session is closed or failed (RUN-7).
    pub fn closed() -> Class {
        named("closed")
    }
}
