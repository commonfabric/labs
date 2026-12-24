//! The four tools the loop implements itself (AGENT-16): their descriptors,
//! the inputs they take, and the classes the loop gives a failure, a
//! refusal, and a withheld outcome of its own.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    ids::{Class, Handle, ProfileName, ToolName},
    profile::LoopTool,
    tool::{ReferencePosition, RunsIn, ToolDescriptor, ToolEffect},
};

/// How a turn ended, as the model states it with `finish` (AGENT-16).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Ending {
    /// The model did what the turn asked.
    Completed,
    /// The model asks the caller a question and waits for the next turn.
    Question,
    /// The model could not do what the turn asked. The run completes: a
    /// model that gives up has not failed the harness.
    GaveUp,
}

/// The input of `finish` (AGENT-16).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FinishInput {
    /// A message for the caller.
    pub message: String,
    /// How the turn ended.
    pub how: Ending,
}

/// The input of `submit_result` (AGENT-16).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SubmitResultInput {
    /// The result, which is checked against the schema the run owes.
    pub result: Value,
}

/// The input of `report_progress` (AGENT-16).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReportProgressInput {
    /// A message for the caller.
    pub message: String,
}

/// The input of `delegate` (AGENT-16, AGENT-40).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DelegateInput {
    /// What the child is to do. It becomes the child's prompt, as context
    /// (AGENT-55).
    pub goal: String,
    /// The name of the child's profile.
    pub profile: ProfileName,
    /// The handles the child is to hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handles: Vec<Handle>,
}

impl LoopTool {
    /// The four tools the loop implements itself.
    pub const ALL: [Self; 4] = [
        Self::Finish,
        Self::SubmitResult,
        Self::ReportProgress,
        Self::Delegate,
    ];

    /// The tool's name, as a model writes it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Finish => "finish",
            Self::SubmitResult => "submit_result",
            Self::ReportProgress => "report_progress",
            Self::Delegate => "delegate",
        }
    }

    /// The tool a model names `name`, where it is one of the loop's.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.name() == name)
    }

    /// The name of the top-level schema of the tool's input.
    pub const fn input(self) -> &'static str {
        match self {
            Self::Finish => "FinishInput",
            Self::SubmitResult => "SubmitResultInput",
            Self::ReportProgress => "ReportProgressInput",
            Self::Delegate => "DelegateInput",
        }
    }

    /// The tool's descriptor in a session that is offered the tools
    /// `offered`. Its input schema is the schema of the tool's input written
    /// without a reference, so that a model service can be sent it whole, and
    /// it refuses a member it does not name, which the record of the input
    /// tolerates as every record does. The `result` of `submit_result` takes
    /// any value here, and the loop checks it against the schema of the result
    /// the run owes. The description of `submit_result` says that an accepted
    /// submission ends the run where no `finish` is offered.
    pub fn descriptor(self, offered: &[Self]) -> ToolDescriptor {
        let text = json!({ "type": "string" });
        let (title, description, input_schema, effect, references) = match self {
            Self::Finish => (
                "Finish the turn",
                "Ends the turn. `message` is shown to the caller. `how` says how the turn \
                 ended: `completed` when the work is done, `question` when you need an answer \
                 from the caller before you can go on, and `gave-up` when the work cannot be \
                 done.",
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
            Self::SubmitResult => (
                "Submit the result",
                if offered.contains(&Self::Finish) {
                    "Submit this run's whole structured result as `result`, validated against \
                     the run's configured schema; a refusal returns `invalid_result` with the \
                     reason. Call it alone in its model turn."
                } else {
                    "Submit this run's whole structured result as `result`, validated against \
                     the run's configured schema; a refusal returns `invalid_result` with the \
                     reason, and an accepted submission ends the run after this turn. Call it \
                     alone in its model turn."
                },
                json!({
                    "type": "object",
                    "properties": { "result": {} },
                    "required": ["result"],
                    "additionalProperties": false,
                }),
                ToolEffect::Read,
                Vec::new(),
            ),
            Self::ReportProgress => (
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
            Self::Delegate => (
                "Delegate to a child run",
                "Starts a child run with the profile named `profile` and waits for what it \
                 returns. `goal` is all the child is told: it starts with an empty context. \
                 `handles` are the handles the child is to hold, and it holds no other. \
                 Children that only read run at the same time where one response starts \
                 several in a row.",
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
                // The class of a call is the widest class the child's
                // profile grants, so it depends on the input (AGENT-55).
                ToolEffect::ByInput,
                vec![ReferencePosition {
                    pointer: "/handles".into(),
                    kind: None,
                }],
            ),
        };
        ToolDescriptor {
            name: ToolName::new(self.name()).expect("a loop tool's name is a tool name"),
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
}

/// Declares the loop's classes: the type, its wire names, and the list of
/// them all.
macro_rules! loop_classes {
    ($($(#[$doc:meta])* $variant:ident = $name:literal),* $(,)?) => {
        /// A class the loop gives a failure of a run, a refusal of a call
        /// or of a request, or a withheld outcome, beside the classes that
        /// are constants of `Class`. It is written as its name, and a
        /// `Class` holds it as the same text.
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema,
        )]
        pub enum LoopClass {
            $(
                $(#[$doc])*
                #[serde(rename = $name)]
                $variant,
            )*
        }

        impl LoopClass {
            /// Every class the loop gives.
            pub const ALL: &[Self] = &[$(Self::$variant),*];

            /// The class's name, as it is written.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }
        }
    };
}

loop_classes!(
    /// A run ended at one of its limits (AGENT-10).
    Limit = "limit",
    /// A run ended while it owed something (AGENT-15).
    Owed = "owed",
    /// The model returned a response with no text and no tool call, after
    /// it was told of one or in every attempt of a request (AGENT-17).
    EmptyResponse = "empty-response",
    /// Prompt parts or a request to cancel arrived for a session with no
    /// run in flight: the run's terminal state is stored (AGENT-11,
    /// AGENT-18).
    Ended = "ended",
    /// A label is above the ceiling it was tested against (AGENT-27,
    /// AGENT-39, AGENT-50).
    Ceiling = "ceiling",
    /// An outcome has no label where its provider's trust kind requires one
    /// (TOOL-8).
    Unlabeled = "unlabeled",
    /// A reference position holds something that is not a handle of the
    /// session (AGENT-36).
    Handle = "handle",
    /// The conversation's label does not flow to a destination (AGENT-56).
    Destination = "destination",
    /// A call was canceled with its run (AGENT-18).
    Cancelled = "cancelled",
    /// A call of a response was not run: its run ended first, or the call
    /// was to end the turn and a caller's message that no request had held
    /// arrived before it (AGENT-11).
    NotRun = "not-run",
    /// A child run did not complete (AGENT-42).
    Child = "child",
    /// A turn was started while the session's run was in flight (RUN-3).
    Busy = "busy",
    /// The store failed (AGENT-45).
    Store = "store",
    /// The session is closed or failed (RUN-7).
    Closed = "closed",
);

impl From<LoopClass> for Class {
    fn from(class: LoopClass) -> Self {
        Self::new(class.name()).expect("a loop class's name has the form of a class")
    }
}

impl PartialEq<LoopClass> for Class {
    fn eq(&self, class: &LoopClass) -> bool {
        self.as_str() == class.name()
    }
}
