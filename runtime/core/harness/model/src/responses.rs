//! The Responses format: what a request holds and how a response is read.
//!
//! Two adapters speak it. The gateway adapter sends it to `/v1/responses`
//! and reads a JSON body or a stream. The Codex adapter sends it to the
//! Codex Responses stream, which differs in a few members of the request
//! and returns its items only in the events of the stream.

use std::collections::{BTreeMap, HashMap};

use harness_loop::{ContextItem, GatewayFailure, ModelRequest, Parts, Purpose, RequestedCall};
use harness_records::{Attachment, CallId, PromptRole, WireFormat};
use serde_json::{Map, Value, json};

use crate::{
    config::{Format, ModelEntry},
    evidence::Evidence,
    failure::{self, Stated},
    render,
};

/// Which adapter writes the request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dialect {
    Gateway,
    Codex,
}

impl Dialect {
    fn format(self) -> WireFormat {
        match self {
            Self::Gateway => WireFormat::Responses,
            Self::Codex => WireFormat::CodexResponses,
        }
    }
}

/// The controls a profile may state for this format.
pub(crate) const CONTROLS: [&str; 3] = ["max_output_tokens", "reasoning_effort", "verbosity"];

fn text_part(text: impl Into<String>) -> Value {
    json!({ "type": "input_text", "text": text.into() })
}

fn user(text: impl Into<String>) -> Value {
    json!({ "role": "user", "content": [text_part(text)] })
}

/// What a continuation holds for this format: the items of a response that
/// go back to the service as they were, and for each call the identifiers
/// the service gave it.
fn continuation_of<'a>(
    continuation: Option<&'a Value>,
    dialect: Dialect,
    model: &str,
) -> Option<&'a Vec<Value>> {
    let continuation = continuation?;
    // Reasoning a service encrypted is read only by the model that wrote
    // it, in the format it was written in. A continuation of another model
    // or format is left out, and the conversation goes on without it.
    let same = continuation.get("format").and_then(Value::as_str) == Some(dialect.format().name())
        && continuation.get("model").and_then(Value::as_str) == Some(model);
    same.then(|| continuation.get("output")?.as_array())?
}

/// Writes the items of the context.
struct Input<'a> {
    request: &'a ModelRequest<'a>,
    dialect: Dialect,
    items: Vec<Value>,
    /// The identifier the service knows each call by.
    call_ids: HashMap<&'a CallId, String>,
}

impl<'a> Input<'a> {
    fn message(&mut self, text: &str) {
        let index = self.items.len();
        self.items.push(json!({
            "type": "message",
            "id": format!("msg_cf_{index}"),
            "role": "assistant",
            "status": "completed",
            "content": [{ "type": "output_text", "text": text, "annotations": [] }],
        }));
    }

    fn call(&mut self, call: &'a harness_loop::ContextCall, marker: Option<&Value>) {
        let stated = |name: &str| marker?.get(name)?.as_str();
        let call_id = stated("call_id").unwrap_or(call.call.as_str()).to_owned();
        let mut item = Map::new();
        item.insert("type".into(), "function_call".into());
        if let Some(id) = stated("id") {
            item.insert("id".into(), id.into());
        }
        item.insert("call_id".into(), call_id.clone().into());
        item.insert("name".into(), call.tool.clone().into());
        item.insert(
            "arguments".into(),
            render::arguments(&call.input, stated("arguments")).into(),
        );
        self.items.push(Value::Object(item));
        self.call_ids.insert(&call.call, call_id);
    }

    /// Writes a response of the model: the items its continuation keeps,
    /// in their order, with the text and the calls in the places the
    /// response had them.
    fn model(
        &mut self,
        text: Option<&'a str>,
        calls: &'a [harness_loop::ContextCall],
        continuation: Option<&'a Value>,
    ) {
        let mut text = text.filter(|text| !text.is_empty());
        let mut calls = calls.iter();
        let model = self.request.model.model.as_str();
        for item in continuation_of(continuation, self.dialect, model)
            .into_iter()
            .flatten()
        {
            match item.get("type").and_then(Value::as_str) {
                Some("message") => {
                    if let Some(text) = text.take() {
                        // A message kept whole carries the sources of a
                        // search. It goes back as it was while its text is
                        // still the text of the response, and is written
                        // anew without them where the text was changed.
                        if message_text(item) == text && item.get("content").is_some() {
                            self.items.push(item.clone());
                        } else {
                            self.message(text);
                        }
                    }
                }
                Some("function_call") => {
                    if let Some(call) = calls.next() {
                        self.call(call, Some(item));
                    }
                }
                Some(_) => self.items.push(item.clone()),
                None => {}
            }
        }
        if let Some(text) = text.take() {
            self.message(text);
        }
        for call in calls {
            self.call(call, None);
        }
    }

    /// A file as a part of a message or of an output.
    fn file(&self, attachment: &Attachment) -> Result<Value, GatewayFailure> {
        let url = render::data_url(attachment, self.request.attachments)?;
        Ok(if render::is_image(attachment) {
            json!({ "type": "input_image", "detail": "auto", "image_url": url })
        } else {
            json!({
                "type": "input_file",
                "filename": render::file_name(attachment),
                "file_data": url,
            })
        })
    }

    /// Writes a part of a prompt as one message of the user.
    fn prompt(
        &mut self,
        role: PromptRole,
        text: &str,
        attachments: &[Attachment],
    ) -> Result<(), GatewayFailure> {
        let item = if !attachments.is_empty() {
            let texts = render::before_files(role, text, attachments);
            let mut parts: Vec<Value> = texts.into_iter().map(text_part).collect();
            for attachment in attachments {
                parts.push(self.file(attachment)?);
            }
            json!({ "role": "user", "content": parts })
        } else if role == PromptRole::Quote {
            user(render::quote(text))
        } else {
            user(text)
        };
        self.items.push(item);
        Ok(())
    }

    fn outcome(
        &mut self,
        call: &'a CallId,
        tool: &str,
        outcome: &harness_records::ShownOutcome,
    ) -> Result<(), GatewayFailure> {
        let call_id = self
            .call_ids
            .get(call)
            .cloned()
            .unwrap_or_else(|| call.as_str().to_owned());
        let text = render::outcome(tool, outcome);
        let attachments = render::attachments(outcome);
        let output = if attachments.is_empty() {
            Value::String(text)
        } else {
            let mut parts = vec![text_part(text)];
            for attachment in attachments {
                parts.push(self.file(attachment)?);
            }
            Value::Array(parts)
        };
        self.items.push(json!({
            "type": "function_call_output",
            "call_id": call_id,
            "output": output,
        }));
        Ok(())
    }
}

/// The `input` of a request: the context, item by item.
fn input(request: &ModelRequest<'_>, dialect: Dialect) -> Result<Vec<Value>, GatewayFailure> {
    let mut input = Input {
        request,
        dialect,
        items: Vec::new(),
        call_ids: HashMap::new(),
    };
    for item in request.context {
        match item {
            ContextItem::Prompt {
                role,
                text,
                attachments,
            } => input.prompt(*role, text, attachments)?,
            ContextItem::Summary { text } => input.items.push(user(render::summary(text))),
            ContextItem::Model {
                text,
                calls,
                continuation,
            } => input.model(text.as_deref(), calls, continuation.as_ref()),
            ContextItem::Outcome {
                call,
                tool,
                outcome,
            } => input.outcome(call, tool, outcome)?,
        }
    }
    Ok(input.items)
}

fn control<'a>(request: &'a ModelRequest<'_>, name: &str) -> Option<&'a Value> {
    request.model.controls.get(name)
}

/// The body of a request for a model's next step, or for a summary where
/// the service does not compact a context itself.
pub(crate) fn body(
    request: &ModelRequest<'_>,
    dialect: Dialect,
    entry: &ModelEntry,
    stream: bool,
) -> Result<Value, GatewayFailure> {
    let mut input = input(request, dialect)?;
    if request.purpose == Purpose::Summary {
        input.push(json!({
            "role": "developer",
            "content": [text_part(render::SUMMARY_REQUEST)],
        }));
    }
    let mut tools: Vec<Value> = request
        .tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "name": tool.name.as_str(),
                "description": tool.description,
                "parameters": tool.input_schema,
                "strict": null,
            })
        })
        .collect();
    if request.purpose == Purpose::Step {
        for name in &request.model.native_tools {
            if let Some(native) = entry.native_tools.get(name) {
                tools.push(Value::Object(native.tool.clone()));
            }
        }
    }

    let mut body = Map::new();
    body.insert("model".into(), request.model.model.clone().into());
    if let Some(bound) = control(request, "max_output_tokens") {
        body.insert("max_output_tokens".into(), bound.clone());
    }
    body.insert("store".into(), false.into());
    if stream {
        body.insert("stream".into(), true.into());
    }
    match (request.instructions, dialect) {
        (Some(instructions), _) => {
            body.insert("instructions".into(), instructions.into());
        }
        (None, Dialect::Codex) => {
            // The Codex service refuses a request with no instructions.
            body.insert("instructions".into(), render::DEFAULT_INSTRUCTIONS.into());
        }
        (None, Dialect::Gateway) => {}
    }
    body.insert("input".into(), input.into());
    if !tools.is_empty() {
        body.insert("tools".into(), tools.into());
    }
    if let Some(verbosity) = control(request, "verbosity") {
        body.insert("text".into(), json!({ "verbosity": verbosity }));
    }
    body.insert("include".into(), json!(["reasoning.encrypted_content"]));
    body.insert(
        "prompt_cache_key".into(),
        render::affinity_key(request.session).into(),
    );
    match (control(request, "reasoning_effort"), dialect) {
        (Some(effort), _) => {
            body.insert(
                "reasoning".into(),
                json!({ "effort": effort, "summary": "auto" }),
            );
        }
        (None, Dialect::Codex) => {
            body.insert("reasoning".into(), json!({ "summary": "auto" }));
        }
        (None, Dialect::Gateway) => {}
    }
    body.insert("tool_choice".into(), "auto".into());
    body.insert("parallel_tool_calls".into(), true.into());
    Ok(Value::Object(body))
}

/// The body of a request that asks the service to compact the context
/// (AGENT-19).
pub(crate) fn compaction_body(request: &ModelRequest<'_>) -> Result<Value, GatewayFailure> {
    let mut body = Map::new();
    body.insert("model".into(), request.model.model.clone().into());
    if let Some(instructions) = request.instructions {
        body.insert("instructions".into(), instructions.into());
    }
    body.insert("input".into(), input(request, Dialect::Gateway)?.into());
    Ok(Value::Object(body))
}

/// What a response holds, before its usage is read.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Read {
    pub(crate) text: Option<String>,
    pub(crate) calls: Vec<RequestedCall>,
    pub(crate) continuation: Option<Value>,
    pub(crate) usage: Option<Value>,
    /// The model the service says it used. A service often names a more
    /// specific one than the request did, such as a dated variant.
    pub(crate) reported_model: Option<String>,
    /// What a search the service ran returned as evidence.
    pub(crate) evidence: Option<Value>,
}

/// The model a response or an event of a stream names.
pub(crate) fn reported_model(payload: &Value) -> Option<String> {
    const BOUND: usize = 128;
    payload
        .get("model")
        .and_then(Value::as_str)
        .filter(|model| !model.is_empty() && model.len() <= BOUND)
        .map(str::to_owned)
}

/// The text of a message item: its text parts and its refusals, in order.
fn message_text(item: &Value) -> String {
    let parts = item.get("content").and_then(Value::as_array);
    let mut text = String::new();
    for part in parts.into_iter().flatten() {
        let written = match part.get("type").and_then(Value::as_str) {
            Some("output_text") => part.get("text"),
            Some("refusal") => part.get("refusal"),
            _ => None,
        };
        text.push_str(written.and_then(Value::as_str).unwrap_or_default());
    }
    text
}

/// Whether a part of a message item has annotations, which is where a
/// service writes the sources of a search it ran.
fn cites(item: &Value) -> bool {
    let parts = item.get("content").and_then(Value::as_array);
    parts.into_iter().flatten().any(|part| {
        part.get("annotations")
            .and_then(Value::as_array)
            .is_some_and(|annotations| !annotations.is_empty())
    })
}

/// Whether an item goes back to the service as it was: reasoning or a
/// compaction the service encrypted, which it accepts only whole.
fn replayable(item: &Value) -> bool {
    matches!(
        item.get("type").and_then(Value::as_str),
        Some("reasoning" | "compaction")
    ) && item.get("encrypted_content").is_some_and(Value::is_string)
}

/// Reads the output items of a response.
pub(crate) fn read_output(
    items: &[Value],
    dialect: Dialect,
    model: &str,
) -> Result<Read, GatewayFailure> {
    let mut text = String::new();
    let mut calls = Vec::new();
    let mut kept = Vec::new();
    let mut carries = false;
    let mut evidence = Evidence::default();
    let mut seen: BTreeMap<String, (String, String)> = BTreeMap::new();
    for item in items {
        match item.get("type").and_then(Value::as_str) {
            Some("message") => {
                text.push_str(&message_text(item));
                let parts = item.get("content").and_then(Value::as_array);
                for part in parts.into_iter().flatten() {
                    evidence.annotations(part.get("annotations"));
                }
                // A message that cites what a search of the service found
                // is kept whole, so the sources stay with the text. Any
                // other message is kept as its place among the items.
                if cites(item) {
                    kept.push(item.clone());
                    carries = true;
                } else {
                    kept.push(json!({ "type": "message" }));
                }
            }
            Some("function_call") => {
                let member = |name: &str| item.get(name).and_then(Value::as_str);
                let (Some(call_id), Some(name), Some(arguments)) =
                    (member("call_id"), member("name"), member("arguments"))
                else {
                    return Err(failure::unreadable(
                        "a tool call lacks its identifier, its name, or its arguments",
                    ));
                };
                let call = (name.to_owned(), arguments.to_owned());
                match seen.get(call_id) {
                    // A service may repeat an item it already sent.
                    Some(earlier) if *earlier == call => continue,
                    Some(_) => {
                        return Err(failure::unreadable(
                            "two tool calls that differ have the same identifier",
                        ));
                    }
                    None => {
                        seen.insert(call_id.to_owned(), call);
                    }
                }
                let input = render::parse_arguments(arguments);
                let mut marker = Map::new();
                marker.insert("type".into(), "function_call".into());
                if let Some(id) = member("id") {
                    marker.insert("id".into(), id.into());
                }
                marker.insert("call_id".into(), call_id.into());
                if !input.is_object() {
                    marker.insert("arguments".into(), arguments.into());
                }
                kept.push(Value::Object(marker));
                carries = true;
                calls.push(RequestedCall {
                    tool: name.to_owned(),
                    input,
                });
            }
            Some("reasoning" | "compaction") if replayable(item) => {
                let mut item = item.clone();
                // The summary of reasoning is for a reader, and the service
                // does not need it back.
                if item.get("summary").is_some() {
                    item["summary"] = json!([]);
                }
                kept.push(item);
                carries = true;
            }
            // A search the service ran is kept with what it reported of
            // it, and goes back in its place among the items.
            Some("web_search_call") => {
                evidence.call(item);
                kept.push(item.clone());
                carries = true;
            }
            _ => {}
        }
    }
    Ok(Read {
        text: (!text.is_empty()).then_some(text),
        calls,
        continuation: carries.then(|| {
            json!({
                "format": dialect.format().name(),
                "model": model,
                "output": kept,
            })
        }),
        usage: None,
        reported_model: None,
        evidence: evidence.finish(),
    })
}

/// Checks the status of a response and returns its output items.
fn settled(response: &Value, wait: u64) -> Result<Vec<Value>, GatewayFailure> {
    match response.get("status").and_then(Value::as_str) {
        None | Some("completed") => {}
        Some("failed") => {
            return Err(match response.get("error").and_then(Stated::of) {
                Some(stated) => failure::stated(&stated, wait),
                None => failure::fails("The model service reported a failure.", None),
            });
        }
        Some("incomplete") => {
            let reason = response
                .pointer("/incomplete_details/reason")
                .and_then(Value::as_str);
            return Err(match reason {
                Some("max_output_tokens") => failure::output_limit(),
                Some("content_filter") => failure::filtered(),
                other => failure::stopped(other.unwrap_or("none")),
            });
        }
        Some("cancelled") => {
            return Err(failure::fails(
                "The model service canceled the response.",
                None,
            ));
        }
        Some(other) => {
            return Err(failure::unreadable(format!(
                "the response has the status `{}`, which the format does not define",
                other.chars().take(64).collect::<String>()
            )));
        }
    }
    response
        .get("output")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| failure::unreadable("the response has no list of output items"))
}

/// Reads a response that arrived whole, as one JSON object.
pub(crate) fn read_whole(
    response: &Value,
    dialect: Dialect,
    model: &str,
    wait: u64,
) -> Result<Read, FailedRead> {
    let usage = response
        .get("usage")
        .filter(|usage| usage.is_object())
        .cloned();
    let failed = |failure| FailedRead {
        failure,
        reported: Box::new(ServiceReport {
            usage: usage.clone(),
            model: reported_model(response),
        }),
    };
    if !response.is_object() {
        return Err(failed(failure::unreadable(
            "the response is not a JSON object",
        )));
    }
    // A response that states an error and no output is a failure the
    // service wrote with a status of success.
    if response.get("output").is_none()
        && let Some(stated) = response.get("error").and_then(Stated::of)
    {
        return Err(failed(failure::stated(&stated, wait)));
    }
    let output = settled(response, wait).map_err(failed)?;
    let mut read = read_output(&output, dialect, model).map_err(failed)?;
    read.usage = usage.clone();
    read.reported_model = reported_model(response);
    Ok(read)
}

/// A response that could not be read, with the usage it reported.
#[derive(Debug)]
pub(crate) struct FailedRead {
    pub(crate) failure: GatewayFailure,
    pub(crate) reported: Box<ServiceReport>,
}

/// What a service reported of an attempt that failed.
#[derive(Clone, Debug, Default)]
pub(crate) struct ServiceReport {
    pub(crate) usage: Option<Value>,
    /// The model the service says it used.
    pub(crate) model: Option<String>,
}

impl From<GatewayFailure> for FailedRead {
    fn from(failure: GatewayFailure) -> Self {
        Self {
            failure,
            reported: Box::default(),
        }
    }
}

/// One output item of a stream, as the events so far describe it.
#[derive(Default)]
struct Partial {
    added: Option<Value>,
    done: Option<Value>,
    text: String,
    arguments: Option<String>,
}

impl Partial {
    /// The item: as its last event stated it, or built from the events
    /// that arrived where the stream sent no last event for it.
    fn item(self) -> Option<Value> {
        if self.done.is_some() {
            return self.done;
        }
        let mut item = self.added?;
        match item.get("type").and_then(Value::as_str) {
            Some("function_call") => {
                if let Some(arguments) = self.arguments {
                    item["arguments"] = arguments.into();
                }
            }
            Some("message") if !self.text.is_empty() => {
                item["content"] = json!([{ "type": "output_text", "text": self.text }]);
            }
            _ => {}
        }
        Some(item)
    }
}

/// Reads the events of a Responses stream as they arrive.
pub(crate) struct Stream {
    dialect: Dialect,
    items: BTreeMap<u64, Partial>,
    /// The items of events that state no index, in the order they arrived.
    unplaced: Vec<Value>,
    /// The response of the last event.
    terminal: Option<Value>,
}

impl Stream {
    pub(crate) fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            items: BTreeMap::new(),
            unplaced: Vec::new(),
            terminal: None,
        }
    }

    /// Whether the stream's last event has arrived.
    pub(crate) fn ended(&self) -> bool {
        self.terminal.is_some()
    }

    /// Reads one event. Text the model wrote goes to `parts` as it arrives
    /// (AGENT-25).
    pub(crate) fn event(
        &mut self,
        data: &str,
        parts: &dyn Parts,
        wait: u64,
    ) -> Result<(), FailedRead> {
        if data.is_empty() || data == "[DONE]" {
            return Ok(());
        }
        let event: Value = serde_json::from_str(data)
            .map_err(|_| failure::unreadable("an event of the stream is not JSON"))?;
        if !event.is_object() {
            return Err(failure::unreadable("an event of the stream is not a JSON object").into());
        }
        let index = event.get("output_index").and_then(Value::as_u64);
        let text = |name: &str| event.get(name).and_then(Value::as_str);
        match text("type") {
            Some("response.output_item.added") => {
                if let (Some(index), Some(item)) = (index, event.get("item")) {
                    self.items.entry(index).or_default().added = Some(item.clone());
                }
            }
            Some("response.output_text.delta" | "response.refusal.delta") => {
                if let Some(delta) = text("delta").filter(|delta| !delta.is_empty()) {
                    parts.text(delta);
                    if let Some(index) = index {
                        self.items.entry(index).or_default().text.push_str(delta);
                    }
                }
            }
            Some("response.function_call_arguments.delta") => {
                if let (Some(index), Some(delta)) = (index, text("delta")) {
                    self.items
                        .entry(index)
                        .or_default()
                        .arguments
                        .get_or_insert_default()
                        .push_str(delta);
                }
            }
            Some("response.function_call_arguments.done") => {
                if let (Some(index), Some(arguments)) = (index, text("arguments")) {
                    self.items.entry(index).or_default().arguments = Some(arguments.to_owned());
                }
            }
            Some("response.output_item.done") => match (index, event.get("item")) {
                (Some(index), Some(item)) => {
                    self.items.entry(index).or_default().done = Some(item.clone());
                }
                // An item with no index follows the items that have one,
                // in the order it arrived.
                (None, Some(item)) => self.unplaced.push(item.clone()),
                (_, None) => {}
            },
            Some(
                "response.completed" | "response.done" | "response.incomplete" | "response.failed",
            ) => {
                let Some(response) = event
                    .get("response")
                    .filter(|response| response.is_object())
                else {
                    return Err(failure::unreadable(
                        "the last event of the stream holds no response",
                    )
                    .into());
                };
                let mut response = response.clone();
                // The event's type decides where the response states no
                // status of its own.
                if response.get("status").is_none() {
                    response["status"] = match text("type") {
                        Some("response.incomplete") => "incomplete",
                        Some("response.failed") => "failed",
                        _ => "completed",
                    }
                    .into();
                }
                self.terminal = Some(response);
            }
            Some("error") => {
                let failure = match Stated::of(&event) {
                    Some(stated) => failure::stated(&stated, wait),
                    None => failure::fails("The model service reported a failure.", None),
                };
                return Err(failure.into());
            }
            _ => {}
        }
        Ok(())
    }

    /// What the stream held, once its last event has arrived.
    pub(crate) fn finish(self, model: &str, wait: u64) -> Result<Read, FailedRead> {
        let Some(mut response) = self.terminal else {
            return Err(failure::cut_short("the stream ended before its last event", wait).into());
        };
        let usage = response
            .get("usage")
            .filter(|usage| usage.is_object())
            .cloned();
        let reported_model = reported_model(&response);
        let failed = |failure| FailedRead {
            failure,
            reported: Box::new(ServiceReport {
                usage: usage.clone(),
                model: reported_model.clone(),
            }),
        };
        // The last event's own output is the response where it holds any
        // item. A service that sends its items only as events leaves it
        // empty.
        let listed = response
            .get("output")
            .and_then(Value::as_array)
            .is_some_and(|output| !output.is_empty());
        if !listed {
            let mut streamed: Vec<Value> =
                self.items.into_values().filter_map(Partial::item).collect();
            streamed.extend(self.unplaced);
            response["output"] = streamed.into();
        }
        let output = settled(&response, wait).map_err(failed)?;
        let mut read = read_output(&output, self.dialect, model).map_err(failed)?;
        read.usage = usage.clone();
        read.reported_model.clone_from(&reported_model);
        Ok(read)
    }
}

/// Reads the response of a compaction request: the items that replace the
/// context, which go back to the service as they are (AGENT-19).
pub(crate) fn read_compaction(response: &Value, model: &str) -> Result<Read, FailedRead> {
    let usage = response
        .get("usage")
        .filter(|usage| usage.is_object())
        .cloned();
    let failed = |what: &str| FailedRead {
        failure: failure::unreadable(what),
        reported: Box::new(ServiceReport {
            usage: usage.clone(),
            model: reported_model(response),
        }),
    };
    let Some(output) = response.get("output").and_then(Value::as_array) else {
        return Err(failed("the compaction has no list of output items"));
    };
    let kept: Vec<Value> = output
        .iter()
        .filter(|item| replayable(item))
        .cloned()
        .collect();
    if kept.is_empty() {
        return Err(failed(
            "the compaction holds no item that can replace the context",
        ));
    }
    Ok(Read {
        text: None,
        calls: Vec::new(),
        continuation: Some(json!({
            "format": WireFormat::Responses.name(),
            "model": model,
            "output": kept,
        })),
        usage,
        reported_model: reported_model(response),
        evidence: None,
    })
}
