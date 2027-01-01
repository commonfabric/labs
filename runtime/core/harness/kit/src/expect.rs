//! A scenario's expectations (HTEST-10), and the check of each against what
//! a run produced.
//!
//! What a model is shown is stated over the request the gateway recorded,
//! read as its wire format defines it, with tool names as this design writes
//! them and with no identifier and no time (HTEST-16). An expectation over
//! the raw body is there for what the format-neutral view leaves out, and
//! holds for one format only.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    endpoint::Received,
    gateway::Recorded,
    names::NameTable,
    scenario::Scenario,
    wire::{Item, RequestView},
};

/// A condition on a text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextMatch {
    /// The whole text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<String>,
    /// Texts the text holds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contains: Vec<String>,
    /// Texts the text does not hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lacks: Vec<String>,
}

fn text_matches(equals: Option<&str>, contains: &[String], lacks: &[String], text: &str) -> bool {
    equals.is_none_or(|equals| equals == text)
        && contains.iter().all(|part| text.contains(part.as_str()))
        && !lacks.iter().any(|part| text.contains(part.as_str()))
}

impl TextMatch {
    fn matches(&self, text: &str) -> bool {
        text_matches(self.equals.as_deref(), &self.contains, &self.lacks, text)
    }
}

/// A condition on the value at a JSON Pointer of a document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "WhereFile")]
pub struct Where {
    /// The pointer.
    pub pointer: String,
    /// The value there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub equals: Option<Value>,
    /// A text the string there holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contains: Option<String>,
    /// The names an object there may give its members: it has no member of
    /// another name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only: Option<Vec<String>>,
    /// Whether anything is there. Absent means that something is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub present: Option<bool>,
}

/// A [`Where`] as a scenario writes it, before it is checked.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WhereFile {
    pointer: String,
    #[serde(default)]
    equals: Option<Value>,
    #[serde(default)]
    contains: Option<String>,
    #[serde(default)]
    only: Option<Vec<String>>,
    #[serde(default)]
    present: Option<bool>,
}

impl TryFrom<WhereFile> for Where {
    type Error = String;

    fn try_from(file: WhereFile) -> Result<Self, String> {
        let about_a_value = file.equals.is_some() || file.contains.is_some() || file.only.is_some();
        if file.present == Some(false) && about_a_value {
            return Err(format!(
                "the condition at `{}` says that nothing is there and also states what is there",
                file.pointer
            ));
        }
        Ok(Self {
            pointer: file.pointer,
            equals: file.equals,
            contains: file.contains,
            only: file.only,
            present: file.present,
        })
    }
}

impl Where {
    fn matches(&self, document: &Value) -> bool {
        let found = document.pointer(&self.pointer);
        if self.present == Some(false) {
            return found.is_none();
        }
        let Some(found) = found else { return false };
        self.equals.as_ref().is_none_or(|equals| equals == found)
            && self
                .contains
                .as_deref()
                .is_none_or(|part| found.as_str().is_some_and(|text| text.contains(part)))
            && self.only.as_ref().is_none_or(|names| {
                found
                    .as_object()
                    .is_some_and(|members| members.keys().all(|name| names.contains(name)))
            })
    }
}

fn all_match(conditions: &[Where], document: &Value) -> bool {
    conditions
        .iter()
        .all(|condition| condition.matches(document))
}

/// A condition on one item of a request's conversation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ItemMatch {
    /// A message.
    Message {
        /// The role, as the format writes it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        /// The message's whole text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        equals: Option<String>,
        /// Texts the message holds.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        contains: Vec<String>,
        /// Texts the message does not hold.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lacks: Vec<String>,
        /// The message's images, each as the URL the request gives: for an
        /// image sent with the request, `data:MEDIA-TYPE;base64,BYTES`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        images: Option<Vec<String>>,
    },
    /// A tool call of an earlier response.
    Call {
        /// The tool, as this design names it.
        tool: String,
        /// Conditions on the call's arguments, read as JSON.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        arguments: Vec<Where>,
    },
    /// The output of a tool call.
    Output {
        /// The tool of the call, as this design names it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool: Option<String>,
        /// The output's whole text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        equals: Option<String>,
        /// Texts the output holds.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        contains: Vec<String>,
        /// Texts the output does not hold.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lacks: Vec<String>,
        /// Conditions on the output, read as JSON.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        json: Vec<Where>,
    },
}

impl ItemMatch {
    fn matches(&self, item: &Item) -> bool {
        match (self, item) {
            (
                Self::Message {
                    role,
                    equals,
                    contains,
                    lacks,
                    images,
                },
                Item::Message {
                    role: found,
                    text: body,
                    images: shown,
                    ..
                },
            ) => {
                role.as_ref().is_none_or(|role| role == found)
                    && text_matches(equals.as_deref(), contains, lacks, body)
                    && images.as_ref().is_none_or(|images| images == shown)
            }
            (
                Self::Call { tool, arguments },
                Item::Call {
                    tool: found,
                    arguments: text,
                    ..
                },
            ) => {
                tool == found
                    && (arguments.is_empty()
                        || serde_json::from_str::<Value>(text)
                            .is_ok_and(|document| all_match(arguments, &document)))
            }
            (
                Self::Output {
                    tool,
                    equals,
                    contains,
                    lacks,
                    json,
                },
                Item::Output {
                    tool: found,
                    text: body,
                    ..
                },
            ) => {
                tool.as_ref()
                    .is_none_or(|tool| Some(tool) == found.as_ref())
                    && text_matches(equals.as_deref(), contains, lacks, body)
                    && (json.is_empty()
                        || serde_json::from_str::<Value>(body)
                            .is_ok_and(|document| all_match(json, &document)))
            }
            _ => false,
        }
    }
}

/// Conditions on the tools a request offers, as this design names them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolsMatch {
    /// The tools offered, in any order, and no other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exactly: Option<Vec<String>>,
    /// Tools that are offered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<String>,
    /// Tools that are not offered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub omits: Vec<String>,
}

/// Conditions on one request the gateway received.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestMatch {
    /// The request, counted from 1, for a condition on one request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<usize>,
    /// The model the request names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The tools offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<ToolsMatch>,
    /// Items the conversation holds, each found after the one before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<ItemMatch>,
    /// The last items of the conversation, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ends_with: Vec<ItemMatch>,
    /// Items the conversation does not hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lacks: Vec<ItemMatch>,
    /// Texts that appear nowhere in what the request shows the model, and
    /// nowhere in its body's bytes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lacks_text: Vec<String>,
    /// Conditions on the body as JSON, which hold for the scenario's format
    /// only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body: Vec<Where>,
}

/// A condition on how many requests the gateway received.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Count {
    /// The number.
    pub count: usize,
}

/// A condition on one event the harness sent, in the form the control
/// protocol sends it: `kind`, `body`, and the members beside them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventMatch {
    /// The kind, as `tool-call-outcome`.
    pub kind: String,
    /// Conditions on the event.
    #[serde(default, rename = "where", skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<Where>,
}

impl EventMatch {
    fn matches(&self, event: &Value) -> bool {
        event.get("kind").and_then(Value::as_str) == Some(&self.kind)
            && all_match(&self.conditions, event)
    }
}

/// Conditions on the events the harness sent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventsMatch {
    /// Events that were sent, each after the one before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<EventMatch>,
    /// How many events there were that meet a condition, where every run
    /// has that many.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub count: Vec<EventCount>,
    /// Events that were not sent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lacks: Vec<EventMatch>,
    /// The last event that was sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<EventMatch>,
}

/// A condition on how many events meet a condition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventCount {
    /// The condition.
    pub of: EventMatch,
    /// How many events meet it.
    pub is: usize,
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunState {
    /// The run completed.
    Completed,
    /// The run failed.
    Failed,
    /// The run was cancelled.
    Cancelled,
}

impl RunState {
    fn kind(self) -> &'static str {
        match self {
            Self::Completed => "run-completed",
            Self::Failed => "run-failed",
            Self::Cancelled => "run-cancelled",
        }
    }
}

/// Conditions on the end of a run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunMatch {
    /// The run, among the runs that ended, counted from 1. Absent means the
    /// last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<usize>,
    /// The terminal state.
    pub state: RunState,
    /// The message of a completed run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<TextMatch>,
    /// The limit a failed run reached, as `model-requests`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<String>,
    /// The class of a failed run's failure. A scenario marked as kept states
    /// none: the classes of this design are not today's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
}

/// Conditions on what one tool endpoint received.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointMatch {
    /// The endpoint's name.
    pub name: String,
    /// How many calls of each tool took effect.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub effects: BTreeMap<String, usize>,
    /// Conditions on call requests the endpoint received, each found after
    /// the one before it. A condition's pointer is into the call request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<Vec<Where>>,
    /// Requests the endpoint received, each as its method and target, as
    /// `GET /health`, and each found after the one before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<String>,
    /// How many call requests the endpoint received under each identifier:
    /// one number for each call, in the order its first request arrived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sends: Option<Vec<usize>>,
    /// Whether every request carried the endpoint's secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all_authorized: Option<bool>,
    /// Whether some call was sent while the endpoint worked on another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlaps: Option<bool>,
    /// How many of the calls the harness canceled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canceled: Option<usize>,
    /// Texts that appear in no request the endpoint received.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lacks_text: Vec<String>,
}

/// Conditions on the export of the session (RUN-12).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportMatch {
    /// Files the export holds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Texts that appear in no file of the export.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lacks_text: Vec<String>,
    /// Texts that appear in some file of the export.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contains: Vec<String>,
    /// Conditions that some record of a file meets: the file's one
    /// document, or one of its lines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub records: Vec<RecordMatch>,
}

/// A condition on a record of a file of the export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordMatch {
    /// The file's path in the export.
    pub file: String,
    /// The conditions.
    #[serde(rename = "where")]
    pub conditions: Vec<Where>,
}

impl RecordMatch {
    fn holds(&self, export: &Export) -> bool {
        if self.file == "children/*/events.jsonl" {
            return export.iter().any(|(path, bytes)| {
                path.starts_with("children/")
                    && path.ends_with("/events.jsonl")
                    && self.in_file(bytes)
            });
        }
        export
            .get(&self.file)
            .is_some_and(|bytes| self.in_file(bytes))
    }

    fn in_file(&self, bytes: &[u8]) -> bool {
        let document: Vec<Value> = match serde_json::from_slice(bytes) {
            Ok(document) => vec![document],
            Err(_) => bytes
                .split(|byte| *byte == b'\n')
                .filter_map(|line| serde_json::from_slice(line).ok())
                .collect(),
        };
        document
            .iter()
            .any(|record| all_match(&self.conditions, record))
    }
}

/// Conditions on the processes that are there once the harness has been
/// stopped (AGENT-18).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessesMatch {
    /// How many that the harness started are still there.
    pub left: usize,
}

/// What a caller that reads a session's events from a position receives
/// (RUN-8): each event after the position once, in order, and no other.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CursorMatch {
    /// How many events precede the position: the caller holds the first
    /// `after` events and asks for the rest.
    pub after: usize,
}

/// One expectation of a scenario.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Expectation {
    /// How many requests the gateway received.
    Requests(Count),
    /// Conditions on one request.
    Request(RequestMatch),
    /// Conditions on every request.
    EveryRequest(RequestMatch),
    /// Conditions on the events the harness sent.
    Events(EventsMatch),
    /// Conditions on the end of a run.
    Run(RunMatch),
    /// Conditions on what a tool endpoint received.
    Endpoint(EndpointMatch),
    /// Conditions on the export of the session.
    Export(ExportMatch),
    /// What a read of the events from a position returns.
    Cursor(CursorMatch),
    /// The processes the harness left running.
    Processes(ProcessesMatch),
}

impl Expectation {
    /// Refuses an expectation the scenario cannot meet as written.
    pub fn check(&self, scenario: &Scenario) -> Result<(), String> {
        match self {
            Self::Request(RequestMatch {
                number: None | Some(0),
                ..
            }) => Err("a condition on one request names it, counted from 1".into()),
            Self::EveryRequest(RequestMatch {
                number: Some(_), ..
            }) => Err("a condition on every request names no request".into()),
            Self::Run(RunMatch {
                number: Some(0), ..
            }) => Err("a run is counted from 1".into()),
            Self::Run(RunMatch { class: Some(_), .. }) if scenario.today.kept => Err(
                "a scenario marked as kept states no failure class, which today's harness \
                 writes another way"
                    .into(),
            ),
            Self::Endpoint(EndpointMatch { name, .. })
                if !scenario
                    .fixtures
                    .endpoints
                    .iter()
                    .any(|endpoint| &endpoint.name == name) =>
            {
                Err(format!("no fixture is an endpoint named `{name}`"))
            }
            _ => Ok(()),
        }
    }

    /// Whether the expectation reads the export of the session.
    pub fn reads_export(&self) -> bool {
        matches!(self, Self::Export(_))
    }

    /// Whether the expectation counts the processes the harness left.
    pub fn reads_processes(&self) -> bool {
        matches!(self, Self::Processes(_))
    }

    /// The position the expectation reads the session's events from.
    pub fn reads_from(&self) -> Option<usize> {
        match self {
            Self::Cursor(CursorMatch { after }) => Some(*after),
            _ => None,
        }
    }
}

/// What one tool endpoint received in a run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EndpointObserved {
    /// The endpoint's name.
    pub name: String,
    /// The requests, in the order they arrived.
    pub received: Vec<Received>,
    /// How many calls of each tool took effect.
    pub effects: BTreeMap<String, usize>,
    /// How many calls the harness canceled.
    pub canceled: usize,
}

/// The export of a session: each file's path under the export's directory,
/// and its bytes.
pub type Export = BTreeMap<String, Vec<u8>>;

/// Everything a run of a scenario produced that an expectation reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Observed {
    /// The requests the gateway received.
    pub requests: Vec<Recorded>,
    /// The table the harness's tool names are read through.
    pub names: NameTable,
    /// The events the harness sent, each in the form the control protocol
    /// sends it.
    pub events: Vec<Value>,
    /// What each tool endpoint received.
    pub endpoints: Vec<EndpointObserved>,
    /// The export, where an expectation reads it.
    pub export: Option<Export>,
    /// What the harness returned for a read of the session's events from
    /// each position an expectation names, by the number of events before
    /// the position.
    pub cursors: BTreeMap<usize, Vec<Value>>,
    /// How many processes the harness left, where an expectation counts
    /// them.
    pub processes: Option<usize>,
}

fn holds_in_order<P, T>(patterns: &[P], items: &[T], matches: impl Fn(&P, &T) -> bool) -> usize {
    let mut found = 0;
    let mut from = 0;
    for pattern in patterns {
        match items[from..].iter().position(|item| matches(pattern, item)) {
            Some(offset) => {
                from += offset + 1;
                found += 1;
            }
            None => break,
        }
    }
    found
}

/// How much of one text a failure's message quotes.
const QUOTED: usize = 240;

fn shorten(value: &mut Value) {
    match value {
        Value::String(text) if text.len() > QUOTED => {
            let mut end = QUOTED;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            let whole = text.len();
            text.truncate(end);
            text.push_str(&format!("... ({whole} bytes)"));
        }
        Value::Array(items) => items.iter_mut().for_each(shorten),
        Value::Object(members) => members.values_mut().for_each(shorten),
        _ => {}
    }
}

fn describe<T: Serialize>(value: &T) -> String {
    let mut value = serde_json::to_value(value).unwrap_or(Value::Null);
    shorten(&mut value);
    value.to_string()
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

fn check_request(
    number: usize,
    wanted: &RequestMatch,
    recorded: &Recorded,
    names: NameTable,
    failures: &mut Vec<String>,
) {
    let view: RequestView = match recorded.view(names) {
        Ok(view) => view,
        Err(problem) => {
            failures.push(format!("request {number}: {problem}"));
            return;
        }
    };
    if let Some(model) = &wanted.model
        && view.model.as_ref() != Some(model)
    {
        failures.push(format!(
            "request {number} names the model {:?}, not `{model}`",
            view.model
        ));
    }
    if let Some(tools) = &wanted.tools {
        let offered = view.tool_names();
        if let Some(exactly) = &tools.exactly {
            let mut wanted: Vec<&str> = exactly.iter().map(String::as_str).collect();
            let mut found = offered.clone();
            wanted.sort_unstable();
            found.sort_unstable();
            if wanted != found {
                failures.push(format!(
                    "request {number} offers the tools {found:?}, not exactly {wanted:?}"
                ));
            }
        }
        for tool in &tools.offers {
            if !offered.contains(&tool.as_str()) {
                failures.push(format!(
                    "request {number} does not offer `{tool}`; it offers {offered:?}"
                ));
            }
        }
        for tool in &tools.omits {
            if offered.contains(&tool.as_str()) {
                failures.push(format!("request {number} offers `{tool}`"));
            }
        }
    }
    let found = holds_in_order(&wanted.holds, &view.items, ItemMatch::matches);
    if found < wanted.holds.len() {
        failures.push(format!(
            "request {number} does not hold, after the items before it, {}; its items are {}",
            describe(&wanted.holds[found]),
            describe(&view.items)
        ));
    }
    if !wanted.ends_with.is_empty() {
        let ends = view.items.len() >= wanted.ends_with.len()
            && wanted
                .ends_with
                .iter()
                .zip(&view.items[view.items.len() - wanted.ends_with.len()..])
                .all(|(pattern, item)| pattern.matches(item));
        if !ends {
            failures.push(format!(
                "request {number} does not end with {}; its items are {}",
                describe(&wanted.ends_with),
                describe(&view.items)
            ));
        }
    }
    for pattern in &wanted.lacks {
        if let Some(item) = view.items.iter().find(|item| pattern.matches(item)) {
            failures.push(format!(
                "request {number} holds {}, which {} matches",
                describe(item),
                describe(pattern)
            ));
        }
    }
    for text in &wanted.lacks_text {
        if view
            .texts()
            .iter()
            .any(|shown| shown.contains(text.as_str()))
            || contains_bytes(&recorded.body, text.as_bytes())
        {
            failures.push(format!("request {number} holds the text `{text}`"));
        }
    }
    if !wanted.body.is_empty() {
        match serde_json::from_slice::<Value>(&recorded.body) {
            Ok(body) => {
                for condition in &wanted.body {
                    if !condition.matches(&body) {
                        failures.push(format!(
                            "the body of request {number} does not meet {}; at that pointer it holds {}",
                            describe(condition),
                            body.pointer(&condition.pointer)
                                .map_or("nothing".into(), Value::to_string)
                        ));
                    }
                }
            }
            Err(error) => {
                failures.push(format!("the body of request {number} is not JSON: {error}"))
            }
        }
    }
}

fn check_run(wanted: &RunMatch, events: &[Value], failures: &mut Vec<String>) {
    let ended: Vec<&Value> = events
        .iter()
        .filter(|event| {
            matches!(
                event.get("kind").and_then(Value::as_str),
                Some("run-completed" | "run-failed" | "run-cancelled")
            )
        })
        .collect();
    let run = match wanted.number {
        Some(number) => number.checked_sub(1).and_then(|index| ended.get(index)),
        None => ended.last(),
    };
    let Some(run) = run else {
        failures.push(format!("no such run ended; {} runs ended", ended.len()));
        return;
    };
    let kind = run.get("kind").and_then(Value::as_str).unwrap_or_default();
    if kind != wanted.state.kind() {
        failures.push(format!(
            "the run ended with `{kind}`, not `{}`: {run}",
            wanted.state.kind()
        ));
        return;
    }
    if let Some(message) = &wanted.message {
        let found = run
            .pointer("/body/report/outcome/message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !message.matches(found) {
            failures.push(format!(
                "the run's message is `{found}`, which does not meet {}",
                describe(message)
            ));
        }
    }
    for (name, wanted, pointer) in [
        ("limit", &wanted.limit, "/body/report/outcome/failure/limit"),
        ("class", &wanted.class, "/body/report/outcome/failure/class"),
    ] {
        if let Some(wanted) = wanted {
            let found = run.pointer(pointer).and_then(Value::as_str);
            if found != Some(wanted) {
                failures.push(format!(
                    "the failure's {name} is {found:?}, not `{wanted}`: {run}"
                ));
            }
        }
    }
}

fn check_endpoint(wanted: &EndpointMatch, observed: &Observed, failures: &mut Vec<String>) {
    let name = &wanted.name;
    let Some(endpoint) = observed
        .endpoints
        .iter()
        .find(|endpoint| &endpoint.name == name)
    else {
        failures.push(format!("the run had no endpoint named `{name}`"));
        return;
    };
    for (tool, count) in &wanted.effects {
        let found = endpoint.effects.get(tool).copied().unwrap_or(0);
        if found != *count {
            failures.push(format!(
                "`{tool}` of the endpoint `{name}` took effect {found} times, not {count}"
            ));
        }
    }
    let calls: Vec<Value> = endpoint
        .received
        .iter()
        .filter(|request| request.method == "POST" && request.target == "/calls")
        .filter_map(|request| serde_json::from_slice(&request.body).ok())
        .collect();
    let requests: Vec<String> = endpoint
        .received
        .iter()
        .map(|request| format!("{} {}", request.method, request.target))
        .collect();
    let found = holds_in_order(&wanted.requests, &requests, |wanted, request| {
        wanted == request
    });
    if found < wanted.requests.len() {
        failures.push(format!(
            "the endpoint `{name}` received no request `{}` after the requests before it; its \
             requests are {requests:?}",
            wanted.requests[found]
        ));
    }
    if let Some(sends) = &wanted.sends {
        let mut found: Vec<(&Value, usize)> = Vec::new();
        for id in calls.iter().map(|call| &call["context"]["call"]) {
            match found.iter_mut().find(|(seen, _)| *seen == id) {
                Some((_, count)) => *count += 1,
                None => found.push((id, 1)),
            }
        }
        let found: Vec<usize> = found.into_iter().map(|(_, count)| count).collect();
        if &found != sends {
            failures.push(format!(
                "the endpoint `{name}` received its calls' requests {found:?} times, one \
                 number for each call, not {sends:?}"
            ));
        }
    }
    let found = holds_in_order(&wanted.calls, &calls, |conditions, call| {
        all_match(conditions, call)
    });
    if found < wanted.calls.len() {
        failures.push(format!(
            "the endpoint `{name}` received no call that meets {}, after the calls before it; \
             its calls are {}",
            describe(&wanted.calls[found]),
            describe(&calls)
        ));
    }
    if let Some(wanted) = wanted.all_authorized {
        let all = endpoint.received.iter().all(|request| request.authorized);
        if all != wanted {
            failures.push(format!(
                "whether every request to the endpoint `{name}` carried its secret is {all}, \
                 not {wanted}"
            ));
        }
    }
    if let Some(wanted) = wanted.overlaps {
        let found = endpoint.received.iter().any(|request| request.overlapped);
        if found != wanted {
            failures.push(format!(
                "whether two calls of the endpoint `{name}` overlapped is {found}, not {wanted}"
            ));
        }
    }
    if let Some(wanted) = wanted.canceled
        && endpoint.canceled != wanted
    {
        failures.push(format!(
            "the harness canceled {} calls of the endpoint `{name}`, not {wanted}",
            endpoint.canceled
        ));
    }
    for text in &wanted.lacks_text {
        let held = endpoint.received.iter().any(|request| {
            contains_bytes(&request.body, text.as_bytes())
                || request.target.contains(text.as_str())
                || request
                    .headers
                    .iter()
                    .any(|(_, value)| value.contains(text.as_str()))
        });
        if held {
            failures.push(format!(
                "a request to the endpoint `{name}` holds the text `{text}`"
            ));
        }
    }
}

/// Checks each expectation against `observed`, and returns each one that
/// does not hold as a sentence.
pub fn check(expectations: &[Expectation], observed: &Observed) -> Vec<String> {
    let mut failures = Vec::new();
    for expectation in expectations {
        match expectation {
            Expectation::Cursor(CursorMatch { after }) => {
                let all = &observed.events;
                match observed.cursors.get(after) {
                    None => failures.push(format!(
                        "the events after the first {after} were not read from the harness"
                    )),
                    Some(_) if *after > all.len() => failures.push(format!(
                        "the session has {} events, and an expectation reads those after the \
                         first {after}",
                        all.len()
                    )),
                    Some(read) if read[..] != all[*after..] => failures.push(format!(
                        "a read of the events after the first {after} returned {}, and the \
                         session's events after them are {}",
                        Value::Array(read.clone()),
                        Value::Array(all[*after..].to_vec())
                    )),
                    Some(_) => {}
                }
            }
            Expectation::Processes(ProcessesMatch { left }) => {
                if observed.processes != Some(*left) {
                    failures.push(format!(
                        "the harness left {:?} processes, not {left}",
                        observed.processes
                    ));
                }
            }
            Expectation::Requests(Count { count }) => {
                if observed.requests.len() != *count {
                    failures.push(format!(
                        "the gateway received {} requests, not {count}",
                        observed.requests.len()
                    ));
                }
            }
            Expectation::Request(matches) => {
                let number = matches.number.unwrap_or(1);
                match observed.requests.get(number.saturating_sub(1)) {
                    Some(recorded) => {
                        check_request(number, matches, recorded, observed.names, &mut failures);
                    }
                    None => failures.push(format!(
                        "the gateway received {} requests, and an expectation is over request {number}",
                        observed.requests.len()
                    )),
                }
            }
            Expectation::EveryRequest(matches) => {
                for (index, recorded) in observed.requests.iter().enumerate() {
                    check_request(index + 1, matches, recorded, observed.names, &mut failures);
                }
            }
            Expectation::Events(wanted) => {
                let found = holds_in_order(&wanted.holds, &observed.events, EventMatch::matches);
                if found < wanted.holds.len() {
                    failures.push(format!(
                        "the harness sent no event that meets {}, after the events before it; \
                         it sent {}",
                        describe(&wanted.holds[found]),
                        describe(&observed.events)
                    ));
                }
                for EventCount { of, is } in &wanted.count {
                    let matching = |event: &&Value| of.matches(event);
                    let found = observed.events.iter().filter(matching).count();
                    if found != *is {
                        failures.push(format!("{found} events meet {}, not {is}", describe(of)));
                    }
                }
                for pattern in &wanted.lacks {
                    if let Some(event) = observed.events.iter().find(|event| pattern.matches(event))
                    {
                        failures.push(format!(
                            "the harness sent {event}, which {} matches",
                            describe(pattern)
                        ));
                    }
                }
                if let Some(pattern) = &wanted.last
                    && !observed
                        .events
                        .last()
                        .is_some_and(|event| pattern.matches(event))
                {
                    failures.push(format!(
                        "the last event the harness sent does not meet {}; it sent {}",
                        describe(pattern),
                        describe(&observed.events.last())
                    ));
                }
            }
            Expectation::Run(wanted) => check_run(wanted, &observed.events, &mut failures),
            Expectation::Endpoint(wanted) => check_endpoint(wanted, observed, &mut failures),
            Expectation::Export(wanted) => match &observed.export {
                None => failures.push("the run produced no export".into()),
                Some(export) => {
                    for file in &wanted.files {
                        if !export.contains_key(file) {
                            failures.push(format!(
                                "the export holds no file `{file}`; it holds {:?}",
                                export.keys().collect::<Vec<_>>()
                            ));
                        }
                    }
                    for text in &wanted.lacks_text {
                        if let Some((file, _)) = export
                            .iter()
                            .find(|(_, bytes)| contains_bytes(bytes, text.as_bytes()))
                        {
                            failures.push(format!(
                                "the export's file `{file}` holds the text `{text}`"
                            ));
                        }
                    }
                    for wanted in &wanted.records {
                        if !wanted.holds(export) {
                            failures.push(format!(
                                "no record of the export's file `{}` meets {}",
                                wanted.file,
                                describe(&wanted.conditions)
                            ));
                        }
                    }
                    for text in &wanted.contains {
                        if !export
                            .values()
                            .any(|bytes| contains_bytes(bytes, text.as_bytes()))
                        {
                            failures.push(format!("no file of the export holds the text `{text}`"));
                        }
                    }
                }
            },
        }
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::WireFormat;
    use serde_json::json;
    use std::time::Duration;

    fn recorded(body: Value) -> Recorded {
        Recorded {
            method: "POST".into(),
            target: "/v1/responses".into(),
            headers: Vec::new(),
            body: body.to_string().into_bytes(),
            format: Some(WireFormat::Responses),
            step: Some(0),
            arrived: Duration::ZERO,
            left: Some(Duration::ZERO),
            closed: None,
            dropped: None,
        }
    }

    fn observed() -> Observed {
        let body = json!({
            "model": "gpt-kit",
            "store": false,
            "tools": [
                { "type": "function", "name": "finish_task", "description": "Ends the run." },
                { "type": "function", "name": "read_file", "description": "Reads a file." },
            ],
            "input": [
                { "role": "user", "content": "Read the note." },
                { "type": "function_call", "call_id": "c1", "name": "read_file",
                  "arguments": "{\"path\":\"note.txt\"}" },
                { "type": "function_call_output", "call_id": "c1",
                  "output": "{\"text\":\"The word is rye.\"}" },
            ],
        });
        Observed {
            requests: vec![recorded(body)],
            names: NameTable::today(),
            events: vec![
                json!({ "kind": "turn-started", "body": {} }),
                json!({ "kind": "tool-call-outcome", "body": { "record": {
                    "tool": "read_file", "outcome": { "disposition": { "state": "ok" } } } } }),
                json!({ "kind": "run-failed", "body": { "report": { "outcome": {
                    "state": "failed",
                    "failure": { "class": "limit", "limit": "model-requests" } } } } }),
            ],
            endpoints: Vec::new(),
            export: None,
            cursors: BTreeMap::new(),
            processes: None,
        }
    }

    fn failures(expectation: Value) -> Vec<String> {
        let expectation: Expectation = serde_json::from_value(expectation).unwrap();
        check(&[expectation], &observed())
    }

    #[test]
    fn a_request_is_read_with_this_designs_names_and_without_identifiers() {
        let passing = json!({ "request": {
            "number": 1,
            "model": "gpt-kit",
            "tools": { "exactly": ["read_file", "finish"], "omits": ["finish_task"] },
            "holds": [
                { "message": { "role": "user", "equals": "Read the note." } },
                { "output": { "tool": "read_file", "contains": ["rye"],
                              "json": [{ "pointer": "/text", "contains": "word" }] } },
            ],
            "ends_with": [
                { "call": { "tool": "read_file",
                            "arguments": [{ "pointer": "/path", "equals": "note.txt" }] } },
                { "output": { "lacks": ["spelt"] } },
            ],
            "lacks": [{ "message": { "role": "assistant" } }],
            "lacks_text": ["spelt"],
            "body": [{ "pointer": "/store", "equals": false },
                     { "pointer": "/previous_response_id", "present": false }],
        } });
        assert_eq!(failures(passing), Vec::<String>::new());
    }

    #[test]
    fn each_condition_on_a_request_that_does_not_hold_is_reported() {
        let failing = json!({ "request": {
            "number": 1,
            "model": "other",
            "tools": { "exactly": ["finish"], "offers": ["delegate"], "omits": ["read_file"] },
            "holds": [
                { "output": { "tool": "read_file" } },
                { "message": { "role": "user" } },
            ],
            "ends_with": [{ "message": { "role": "user" } }],
            "lacks": [{ "call": { "tool": "read_file" } }],
            "lacks_text": ["rye"],
            "body": [{ "pointer": "/store", "equals": true }],
        } });
        let found = failures(failing);
        assert_eq!(found.len(), 9, "{found:#?}");
    }

    #[test]
    fn a_request_that_did_not_arrive_and_a_wrong_count_are_reported() {
        assert_eq!(failures(json!({ "requests": { "count": 1 } })).len(), 0);
        assert_eq!(failures(json!({ "requests": { "count": 2 } })).len(), 1);
        assert_eq!(failures(json!({ "request": { "number": 2 } })).len(), 1);
        assert_eq!(
            failures(json!({ "every_request": { "tools": { "offers": ["delegate"] } } })).len(),
            1
        );
    }

    #[test]
    fn events_are_matched_in_order_by_kind_and_pointer() {
        let in_order = json!({ "events": { "holds": [
            { "kind": "turn-started" },
            { "kind": "tool-call-outcome", "where": [
                { "pointer": "/body/record/outcome/disposition/state", "equals": "ok" }] },
        ], "lacks": [{ "kind": "child-started" }] } });
        assert_eq!(failures(in_order), Vec::<String>::new());
        let out_of_order = json!({ "events": { "holds": [
            { "kind": "tool-call-outcome" }, { "kind": "turn-started" }] } });
        assert_eq!(failures(out_of_order).len(), 1);
        let lacking = json!({ "events": { "lacks": [{ "kind": "turn-started" }] } });
        assert_eq!(failures(lacking).len(), 1);
        let last = |kind: &str| json!({ "events": { "last": { "kind": kind } } });
        assert_eq!(failures(last("run-failed")), Vec::<String>::new());
        assert_eq!(failures(last("turn-started")).len(), 1);
    }

    #[test]
    fn a_condition_names_the_only_members_an_object_may_have() {
        let record = |only: Value| {
            json!({ "events": { "holds": [{ "kind": "tool-call-outcome",
            "where": [{ "pointer": "/body/record", "only": only }] }] } })
        };
        assert_eq!(
            failures(record(json!(["tool", "outcome", "raw"]))),
            Vec::<String>::new()
        );
        assert_eq!(failures(record(json!(["tool"]))).len(), 1);
        // A value that is no object has no members to name.
        let text = json!({ "events": { "holds": [{ "kind": "tool-call-outcome",
            "where": [{ "pointer": "/body/record/tool", "only": [] }] }] } });
        assert_eq!(failures(text).len(), 1);
    }

    #[test]
    fn a_condition_that_says_nothing_is_there_states_nothing_about_it() {
        for other in [
            json!({ "equals": 1 }),
            json!({ "contains": "x" }),
            json!({ "only": [] }),
        ] {
            let mut condition = json!({ "pointer": "/a", "present": false });
            condition
                .as_object_mut()
                .unwrap()
                .extend(other.as_object().unwrap().clone());
            let error = serde_json::from_value::<Where>(condition).unwrap_err();
            assert!(
                error.to_string().contains("says that nothing is there"),
                "{error}"
            );
        }
        let absent: Where =
            serde_json::from_value(json!({ "pointer": "/a", "present": false })).unwrap();
        assert!(absent.matches(&json!({})));
        assert!(!absent.matches(&json!({ "a": 1 })));
    }

    #[test]
    fn a_run_numbered_zero_is_no_run() {
        let wanted = RunMatch {
            number: Some(0),
            state: RunState::Failed,
            message: None,
            limit: None,
            class: None,
        };
        let mut found = Vec::new();
        check_run(&wanted, &observed().events, &mut found);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].starts_with("no such run ended"), "{found:#?}");
    }

    #[test]
    fn the_end_of_a_run_is_matched_by_state_and_limit() {
        let limit = json!({ "run": { "state": "failed", "limit": "model-requests",
                                     "class": "limit" } });
        assert_eq!(failures(limit), Vec::<String>::new());
        assert_eq!(
            failures(json!({ "run": { "state": "completed" } })).len(),
            1
        );
        let other = json!({ "run": { "state": "failed", "limit": "tool-calls" } });
        assert_eq!(failures(other).len(), 1);
        assert_eq!(
            failures(json!({ "run": { "number": 2, "state": "failed" } })).len(),
            1
        );
    }

    #[test]
    fn a_child_gate_must_match_one_decision_in_the_childs_own_log() {
        let expected: Expectation = serde_json::from_value(json!({"export":{"records":[{
            "file":"children/*/events.jsonl",
            "where":[
                {"pointer":"/kind","equals":"decision"},
                {"pointer":"/body/check","equals":"gate"},
                {"pointer":"/body/verdict","equals":"allowed"}
            ]
        }]}}))
        .unwrap();
        let decision = |check: &str, verdict: &str| {
            json!({"kind":"decision","body":{"check":check,"verdict":verdict}}).to_string()
        };
        let allowed = decision("gate", "allowed");
        let mut run = observed();
        let check_log = |run: &Observed| check(std::slice::from_ref(&expected), run);
        run.export = Some(Export::from([
            ("events.jsonl".into(), allowed.as_bytes().to_vec()),
            (
                "children/one/events.jsonl".into(),
                format!(
                    "{}\n{}\n",
                    decision("gate", "refused"),
                    decision("ceiling", "allowed")
                )
                .into_bytes(),
            ),
        ]));
        assert_eq!(check_log(&run).len(), 1);
        run.export
            .as_mut()
            .unwrap()
            .get_mut("children/one/events.jsonl")
            .unwrap()
            .extend_from_slice(allowed.as_bytes());
        assert!(check_log(&run).is_empty());
    }

    #[test]
    fn an_export_the_run_did_not_produce_is_reported() {
        assert_eq!(
            failures(json!({ "export": { "files": ["events.jsonl"] } })).len(),
            1
        );
    }
}
