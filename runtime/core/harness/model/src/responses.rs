//! The Responses format: what a request holds and how a response is read.
//!
//! Two adapters speak it. The gateway adapter sends it to `/v1/responses`
//! and reads a JSON body or a stream. The Codex adapter sends it to the
//! Codex Responses stream, which differs in a few members of the request
//! and returns its items only in the events of the stream.

use std::collections::{BTreeMap, HashMap};

use harness_loop::{ContextItem, GatewayFailure, ModelRequest, Parts, Purpose, RequestedCall};
use harness_records::{Attachment, CallId, ModelChoice, PromptRole, WireFormat};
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
pub(crate) const CONTROLS: [&str; 5] = [
    "max_output_tokens",
    "reasoning_effort",
    "verbosity",
    "cache_affinity_key",
    "prompt_cache_key",
];

/// Checks both spellings before shortening the key for the Codex header.
pub(crate) fn affinity_override(model: &ModelChoice) -> Result<Option<&str>, String> {
    let mut selected = None;
    for name in ["cache_affinity_key", "prompt_cache_key"] {
        if let Some(value) = model.controls.get(name) {
            let Some(key) = value.as_str() else {
                return Err(format!("`{name}` is not a string"));
            };
            if key.is_empty() || !key.bytes().all(|b| b.is_ascii() && !b.is_ascii_control()) {
                return Err(format!(
                    "`{name}` must be a nonempty printable ASCII string"
                ));
            }
            if key.trim_ascii() != key {
                return Err(format!("`{name}` has leading or trailing ASCII whitespace"));
            }
            selected.get_or_insert(key);
        }
    }
    Ok(selected)
}

fn text_part(text: impl Into<String>) -> Value {
    Value::Object(Map::from_iter([
        ("type".into(), "input_text".into()),
        ("text".into(), Value::String(text.into())),
    ]))
}

fn user(text: impl Into<String>) -> Value {
    Value::Object(Map::from_iter([
        ("role".into(), "user".into()),
        ("content".into(), Value::Array(vec![text_part(text)])),
    ]))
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

/// Plain prompt text can stay in the context until it reaches the wire.
/// Compaction needs owned messages to compare with the retained window.
enum Item<'a> {
    Prompt(&'a str),
    Owned(Value),
}

impl Item<'_> {
    /// Compares a retained message using the same representation for
    /// borrowed and owned prompts.
    fn said(&self) -> Option<Said> {
        match self {
            Self::Prompt(text) => Said::of(&user(*text)),
            Self::Owned(item) => Said::of(item),
        }
    }

    /// Writes the same object as `user` without allocating a prompt copy.
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Self::Prompt(text) => {
                out.extend_from_slice(br#"{"content":[{"text":"#);
                render::encode_text(text, out);
                out.extend_from_slice(br#","type":"input_text"}],"role":"user"}"#);
            }
            Self::Owned(item) => render::encode(item, out),
        }
    }
}

/// Writes the items of the context.
struct Input<'a> {
    request: &'a ModelRequest<'a>,
    dialect: Dialect,
    items: Vec<Item<'a>>,
    /// The identifier the service knows each call by.
    call_ids: HashMap<&'a CallId, String>,
    /// The messages among the items, which a compaction may retain.
    messages: Vec<Sent>,
    compacting: bool,
}

/// A message of a request, as a compaction of the request is checked
/// against it.
pub(crate) struct Sent {
    said: Said,
    /// What a continuation keeps of the message, for [`Input::retained`].
    kept: Value,
}

/// What a message says: its role, and each of its parts by what it is.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Said {
    role: String,
    parts: Vec<(&'static str, String)>,
}

impl Said {
    /// Reads a message item. An item with a part of a kind no request of
    /// the adapter holds says nothing it could be compared with.
    fn of(item: &Value) -> Option<Self> {
        let role = item.get("role")?.as_str()?.to_owned();
        let mut parts = Vec::new();
        match item.get("content")? {
            Value::String(text) => parts.push(("text", text.clone())),
            Value::Array(content) => {
                for part in content {
                    let (kind, member) = match part.get("type")?.as_str()? {
                        "input_text" | "output_text" => ("text", "text"),
                        "refusal" => ("refusal", "refusal"),
                        "input_image" => ("image", "image_url"),
                        "input_file" => ("file", "file_data"),
                        _ => return None,
                    };
                    parts.push((kind, part.get(member)?.as_str()?.to_owned()));
                }
            }
            _ => return None,
        }
        Some(Self { role, parts })
    }
}

impl<'a> Input<'a> {
    /// Adds a message. `kept` is what a continuation keeps of it.
    fn add(&mut self, item: Value, kept: impl FnOnce() -> Value) {
        if self.compacting
            && let Some(said) = Said::of(&item)
        {
            self.messages.push(Sent { said, kept: kept() });
        }
        self.items.push(Item::Owned(item));
    }

    fn message(&mut self, text: &str) {
        let index = self.items.len();
        let item = json!({
            "type": "message",
            "id": format!("msg_cf_{index}"),
            "role": "assistant",
            "status": "completed",
            "content": [{ "type": "output_text", "text": text, "annotations": [] }],
        });
        self.add(item, || json!({ "kept": "message", "text": text }));
    }

    /// Writes the items a compaction left in the place of the context. They
    /// are the whole window the service returned, in its order. A part of
    /// the prompt the loop still sends is before them in the context, and
    /// where the window holds it too, it stands in the window's place alone.
    fn retained(&mut self, window: &[Value]) -> Result<(), GatewayFailure> {
        let before = std::mem::take(&mut self.items);
        let mut messages = std::mem::take(&mut self.messages);
        for item in window {
            let text = || item.get("text").and_then(Value::as_str).unwrap_or_default();
            match item.get("kept").and_then(Value::as_str) {
                Some("prompt") => {
                    let read = |name: &str| item.get(name).cloned().unwrap_or_default();
                    let role = serde_json::from_value(read("role"));
                    let attachments = serde_json::from_value(read("attachments"));
                    let (Ok(role), Ok(attachments)) = (role, attachments) else {
                        return Err(failure::fails(
                            "The compacted context could not be read.",
                            Some("a retained part of a prompt has another form".into()),
                        ));
                    };
                    let attachments: Vec<Attachment> = attachments;
                    self.prompt(role, text(), &attachments)?;
                }
                Some("summary") => self.summary(text()),
                Some("message") => self.message(text()),
                Some("cited") => {
                    let message = item.get("item").cloned().unwrap_or_default();
                    self.cited(&message);
                }
                _ => self.items.push(Item::Owned(item.clone())),
            }
        }
        let window = std::mem::replace(&mut self.items, before);
        for item in &window {
            let Some(said) = item.said() else {
                continue;
            };
            let same = |earlier: &Item| earlier.said().as_ref() == Some(&said);
            if let Some(place) = self.items.iter().position(same) {
                self.items.remove(place);
                if let Some(place) = messages.iter().position(|sent| sent.said == said) {
                    messages.remove(place);
                }
            }
        }
        self.items.extend(window);
        messages.append(&mut self.messages);
        self.messages = messages;
        Ok(())
    }

    fn summary(&mut self, text: &str) {
        self.add(
            user(render::summary(text)),
            || json!({ "kept": "summary", "text": text }),
        );
    }

    /// Writes a message of the model with the sources its text cites. It is
    /// the model's, whatever role a stored copy of it states.
    fn cited(&mut self, message: &Value) {
        let mut item = message.clone();
        item["role"] = "assistant".into();
        self.add(item.clone(), || json!({ "kept": "cited", "item": item }));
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
        self.items.push(Item::Owned(Value::Object(item)));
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
    ) -> Result<(), GatewayFailure> {
        let mut text = text.filter(|text| !text.is_empty());
        let mut calls = calls.iter();
        let model = self.request.model.model.as_str();
        if continuation.is_some_and(|continuation| continuation.get(COMPACTED).is_some())
            && let Some(window) = continuation_of(continuation, self.dialect, model)
        {
            return self.retained(window);
        }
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
                            self.cited(item);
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
                Some(_) => self.items.push(Item::Owned(item.clone())),
                None => {}
            }
        }
        if let Some(text) = text.take() {
            self.message(text);
        }
        for call in calls {
            self.call(call, None);
        }
        Ok(())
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
        let kept = || {
            json!({
                "kept": "prompt",
                "role": role,
                "text": text,
                "attachments": attachments,
            })
        };
        self.add(item, kept);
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
        self.items.push(Item::Owned(json!({
            "type": "function_call_output",
            "call_id": call_id,
            "output": output,
        })));
        Ok(())
    }
}

/// The `input` of a request: the context, item by item.
fn input<'a>(
    request: &'a ModelRequest<'a>,
    dialect: Dialect,
    compacting: bool,
) -> Result<Input<'a>, GatewayFailure> {
    let mut input = Input {
        request,
        dialect,
        items: Vec::new(),
        call_ids: HashMap::new(),
        messages: Vec::new(),
        compacting,
    };
    for item in request.context {
        match item {
            ContextItem::Prompt {
                role,
                text,
                attachments,
            } if !compacting && *role != PromptRole::Quote && attachments.is_empty() => {
                input.items.push(Item::Prompt(text));
            }
            ContextItem::Prompt {
                role,
                text,
                attachments,
            } => input.prompt(*role, text, attachments)?,
            ContextItem::Summary { text } => input.summary(text),
            ContextItem::Model {
                text,
                calls,
                continuation,
            } => input.model(text.as_deref(), calls, continuation.as_ref())?,
            ContextItem::Outcome {
                call,
                tool,
                outcome,
            } => input.outcome(call, tool, outcome)?,
        }
    }
    Ok(input)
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
    affinity: &str,
    out: &mut Vec<u8>,
) -> Result<(), GatewayFailure> {
    let mut input = input(request, dialect, false)?.items;
    if let Some(owed) = request.owed_result {
        let item = json!({ "role": "developer", "content": [text_part(owed)] });
        input.insert(0, Item::Owned(item));
    }
    if request.purpose == Purpose::Summary {
        input.push(Item::Owned(json!({
            "role": "developer",
            "content": [text_part(render::SUMMARY_REQUEST)],
        })));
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
    // Reserve the field's place in map order. The encoder writes its
    // borrowed items directly into the request buffer.
    body.insert("input".into(), Value::Null);
    if !tools.is_empty() {
        body.insert("tools".into(), tools.into());
    }
    if let Some(verbosity) = control(request, "verbosity") {
        body.insert("text".into(), json!({ "verbosity": verbosity }));
    }
    body.insert("include".into(), json!(["reasoning.encrypted_content"]));
    body.insert("prompt_cache_key".into(), affinity.into());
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
    render::encode_object(&body, out, |key, item, out| {
        if key == "input" {
            render::encode_array(&input, out, Item::encode);
        } else {
            render::encode(item, out);
        }
    });
    Ok(())
}

/// The body of a request that asks the service to compact the context
/// (AGENT-19), and the messages it holds.
pub(crate) fn compaction_body(
    request: &ModelRequest<'_>,
) -> Result<(Value, Vec<Sent>), GatewayFailure> {
    let input = input(request, Dialect::Gateway, true)?;
    let mut body = Map::new();
    body.insert("model".into(), request.model.model.clone().into());
    if let Some(instructions) = request.instructions {
        body.insert("instructions".into(), instructions.into());
    }
    let items = input.items.into_iter().map(|item| match item {
        Item::Owned(value) => value,
        Item::Prompt(text) => user(text),
    });
    body.insert("input".into(), Value::Array(items.collect()));
    Ok((Value::Object(body), input.messages))
}

/// The member of a continuation that says its items are the whole context
/// a compaction left, and not the items of one response.
const COMPACTED: &str = "compacted";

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
                // A response is the model's. A message of another role would
                // go back with the next request as words of that role.
                if !failure::of_the_model(item) {
                    return Err(failure::unreadable(
                        "a message of the response states a role other than `assistant`",
                    ));
                }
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
                if render::arguments(&input, None) != arguments {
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
                "the response has the status `{other}`, which the format does not define"
            )));
        }
    }
    response
        .get("output")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| failure::unreadable("the response has no list of output items"))
}

/// The output items of a response that arrived whole, with the checks of
/// its status and of the error it may state.
fn whole_output(response: &Value, wait: u64) -> Result<Vec<Value>, GatewayFailure> {
    if !response.is_object() {
        return Err(failure::unreadable("the response is not a JSON object"));
    }
    // A response that states an error and no output is a failure the
    // service wrote with a status of success.
    if response.get("output").is_none()
        && let Some(stated) = response.get("error").and_then(Stated::of)
    {
        return Err(failure::stated(&stated, wait));
    }
    settled(response, wait)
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
    let output = whole_output(response, wait).map_err(failed)?;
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
/// context, in the order the service gave them (AGENT-19).
///
/// The service returns messages it retained beside the compaction. Each is
/// one of those that were `sent`, with its role, and is kept as the adapter
/// wrote it. Any other message fails the attempt, because the next request
/// would carry it as words of the person or of the model.
pub(crate) fn read_compaction(
    response: &Value,
    model: &str,
    sent: &[Sent],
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
    let unreadable = |what: &str| failed(failure::unreadable(what));
    let output = whole_output(response, wait).map_err(failed)?;
    let mut left: Vec<&Sent> = sent.iter().collect();
    let mut window = Vec::new();
    let mut compacted = false;
    for item in &output {
        match item.get("type").and_then(Value::as_str) {
            Some("compaction") if replayable(item) => {
                compacted = true;
                window.push(item.clone());
            }
            Some("reasoning") => {
                // Reasoning the service did not encrypt cannot go back.
                if replayable(item) {
                    window.push(item.clone());
                }
            }
            Some("message") => {
                // Each message that was sent is retained once at most.
                let said = Said::of(item);
                let place = left
                    .iter()
                    .position(|sent| Some(&sent.said) == said.as_ref())
                    .ok_or_else(|| {
                        unreadable("the compaction holds a message that was not sent to it")
                    })?;
                window.push(left.remove(place).kept.clone());
            }
            _ => {
                return Err(unreadable(
                    "the compaction holds an item that cannot go back to the service",
                ));
            }
        }
    }
    if !compacted {
        return Err(unreadable(
            "the compaction holds no item that can replace the context",
        ));
    }
    Ok(Read {
        text: None,
        calls: Vec::new(),
        continuation: Some(json!({
            "format": WireFormat::Responses.name(),
            "model": model,
            COMPACTED: true,
            "output": window,
        })),
        usage,
        reported_model: reported_model(response),
        evidence: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrowed_prompts_match_the_owned_wire_message_byte_for_byte() {
        for text in [
            "",
            "a\\b\\n\"c\u{0}é",
            &"x".repeat(256 * 1024),
            &"文\t".repeat(1024),
        ] {
            let mut encoded = Vec::new();
            Item::Prompt(text).encode(&mut encoded);
            assert_eq!(encoded, serde_json::to_vec(&user(text)).unwrap());
        }
    }

    #[test]
    fn cache_keys_require_printable_ascii_and_allow_only_interior_spaces() {
        for name in ["cache_affinity_key", "prompt_cache_key"] {
            let mut model = ModelChoice {
                gateway: "codex".into(),
                model: "test".into(),
                controls: Map::new(),
                native_tools: vec![],
            };
            for key in [" shared", "shared ", "   ", "\tshared", "shared\t", "café"] {
                model.controls.insert(name.into(), key.into());
                assert!(affinity_override(&model).is_err(), "{name} = {key:?}");
            }
            model.controls.insert(name.into(), "shared prefix".into());
            assert_eq!(affinity_override(&model), Ok(Some("shared prefix")));
        }
    }
}
