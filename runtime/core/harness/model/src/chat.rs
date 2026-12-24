//! The chat completions format: what a request holds and how a response is
//! read.

use std::collections::{BTreeMap, HashMap};

use harness_loop::{ContextItem, GatewayFailure, ModelRequest, Parts, Purpose, RequestedCall};
use harness_records::{Attachment, CallId, PromptRole, WireFormat};
use serde_json::{Map, Value, json};

use crate::{
    config::{Format, ModelEntry},
    evidence::Evidence,
    failure::{self, Stated},
    render,
    responses::{self, FailedRead, Read, ServiceReport},
};

/// The controls a profile may state for this format.
pub(crate) const CONTROLS: [&str; 2] = ["max_output_tokens", "reasoning_effort"];

/// What is wrong with a response whose message is not the model's.
const OTHER_ROLE: &str = "the message of the response states a role other than `assistant`";

/// The identifiers and the arguments a continuation holds for the calls of
/// one response, in the order of the calls.
fn continuation_of<'a>(continuation: Option<&'a Value>, model: &str) -> &'a [Value] {
    continuation
        .filter(|continuation| {
            continuation.get("format").and_then(Value::as_str)
                == Some(WireFormat::ChatCompletions.name())
                && continuation.get("model").and_then(Value::as_str) == Some(model)
        })
        .and_then(|continuation| continuation.get("calls")?.as_array())
        .map_or(&[], Vec::as_slice)
}

/// A file as a part of a message.
fn file(request: &ModelRequest<'_>, attachment: &Attachment) -> Result<Value, GatewayFailure> {
    let url = render::data_url(attachment, request.attachments)?;
    Ok(if render::is_image(attachment) {
        json!({ "type": "image_url", "image_url": { "url": url } })
    } else {
        json!({ "type": "file", "file": {
            "filename": render::file_name(attachment),
            "file_data": url,
        } })
    })
}

/// The content of a part of a prompt, which is one message of the user.
fn prompt(
    request: &ModelRequest<'_>,
    role: PromptRole,
    text: &str,
    attachments: &[Attachment],
) -> Result<Value, GatewayFailure> {
    if attachments.is_empty() {
        return Ok(if role == PromptRole::Quote {
            render::quote(text).into()
        } else {
            text.into()
        });
    }
    let mut parts: Vec<Value> = render::before_files(role, text, attachments)
        .into_iter()
        .map(|text| json!({ "type": "text", "text": text }))
        .collect();
    for attachment in attachments {
        parts.push(file(request, attachment)?);
    }
    Ok(parts.into())
}

/// The `messages` of a request: the instructions and the context.
fn messages(request: &ModelRequest<'_>) -> Result<Vec<Value>, GatewayFailure> {
    let mut messages = Vec::new();
    if let Some(instructions) = request.instructions {
        messages.push(json!({ "role": "system", "content": instructions }));
    }
    if let Some(owed) = request.owed_result {
        messages.push(json!({ "role": "system", "content": owed }));
    }
    let user = |text: String| json!({ "role": "user", "content": text });
    let mut call_ids: HashMap<&CallId, String> = HashMap::new();
    // The format wants the outputs of one response's calls next to each
    // other, so the attachments of an outcome follow the last of them.
    let mut attached: Vec<Value> = Vec::new();
    for item in request.context {
        if !matches!(item, ContextItem::Outcome { .. }) && !attached.is_empty() {
            messages.push(json!({ "role": "user", "content": std::mem::take(&mut attached) }));
        }
        match item {
            ContextItem::Prompt {
                role,
                text,
                attachments,
            } => messages.push(json!({
                "role": "user",
                "content": prompt(request, *role, text, attachments)?,
            })),
            ContextItem::Summary { text } => messages.push(user(render::summary(text))),
            ContextItem::Model {
                text,
                calls,
                continuation,
            } => {
                let stated = continuation_of(continuation.as_ref(), &request.model.model);
                let mut message = Map::new();
                message.insert("role".into(), "assistant".into());
                message.insert(
                    "content".into(),
                    text.as_deref().map_or(Value::Null, Value::from),
                );
                let made: Vec<Value> = calls
                    .iter()
                    .enumerate()
                    .map(|(ordinal, call)| {
                        let member = |name: &str| stated.get(ordinal)?.get(name)?.as_str();
                        let id = member("id").unwrap_or(call.call.as_str()).to_owned();
                        call_ids.insert(&call.call, id.clone());
                        json!({
                            "id": id,
                            "type": "function",
                            "function": {
                                "name": call.tool,
                                "arguments": render::arguments(&call.input, member("arguments")),
                            },
                        })
                    })
                    .collect();
                if !made.is_empty() {
                    message.insert("tool_calls".into(), made.into());
                } else if text.as_deref().is_none_or(str::is_empty) {
                    // A response with neither text nor a call is nothing
                    // the format can carry.
                    continue;
                }
                messages.push(Value::Object(message));
            }
            ContextItem::Outcome {
                call,
                tool,
                outcome,
            } => {
                let id = call_ids
                    .get(call)
                    .cloned()
                    .unwrap_or_else(|| call.as_str().to_owned());
                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": id,
                    "content": render::outcome(tool, outcome),
                }));
                let attachments = render::attachments(outcome);
                if !attachments.is_empty() {
                    attached.push(json!({
                        "type": "text",
                        "text": render::attachments_note(tool),
                    }));
                }
                for attachment in attachments {
                    attached.push(file(request, attachment)?);
                }
            }
        }
    }
    if !attached.is_empty() {
        messages.push(json!({ "role": "user", "content": attached }));
    }
    if request.purpose == Purpose::Summary {
        messages.push(user(render::SUMMARY_REQUEST.to_owned()));
    }
    Ok(messages)
}

/// The body of a request for a model's next step, or for a summary.
pub(crate) fn body(
    request: &ModelRequest<'_>,
    entry: &ModelEntry,
    stream: bool,
) -> Result<Value, GatewayFailure> {
    let mut tools: Vec<Value> = request
        .tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "function": {
                    "name": tool.name.as_str(),
                    "description": tool.description,
                    "parameters": tool.input_schema,
                },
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
    body.insert("messages".into(), messages(request)?.into());
    if !tools.is_empty() {
        body.insert("tools".into(), tools.into());
        body.insert("tool_choice".into(), "auto".into());
    }
    if let Some(effort) = request.model.controls.get("reasoning_effort") {
        body.insert("reasoning_effort".into(), effort.clone());
    }
    if let Some(bound) = request.model.controls.get("max_output_tokens") {
        body.insert("max_completion_tokens".into(), bound.clone());
    }
    if stream {
        body.insert("stream".into(), true.into());
        // Without this the service reports no usage for a stream.
        body.insert("stream_options".into(), json!({ "include_usage": true }));
    }
    Ok(Value::Object(body))
}

/// One call of a response, as the service wrote it.
#[derive(Default)]
struct Call {
    id: Option<String>,
    name: String,
    arguments: String,
}

/// Why a response stopped where the model did not end it itself. A
/// response cut at the service's limit of output is not a message
/// (AGENT-20).
fn stopped_early(reason: Option<&str>) -> Option<GatewayFailure> {
    match reason? {
        "length" => Some(failure::output_limit()),
        "content_filter" => Some(failure::filtered()),
        _ => None,
    }
}

fn finish(
    text: String,
    calls: Vec<Call>,
    model: &str,
    usage: Option<Value>,
    reported_model: Option<String>,
    evidence: Evidence,
) -> Result<Read, GatewayFailure> {
    let mut requested = Vec::new();
    let mut stated = Vec::new();
    for call in calls {
        if call.name.is_empty() {
            return Err(failure::unreadable("a tool call lacks its name"));
        }
        let input = render::parse_arguments(&call.arguments);
        let mut entry = Map::new();
        if let Some(id) = call.id {
            entry.insert("id".into(), id.into());
        }
        if render::arguments(&input, None) != call.arguments {
            entry.insert("arguments".into(), call.arguments.into());
        }
        stated.push(Value::Object(entry));
        requested.push(RequestedCall {
            tool: call.name,
            input,
        });
    }
    Ok(Read {
        text: (!text.is_empty()).then_some(text),
        continuation: (!requested.is_empty()).then(|| {
            json!({
                "format": WireFormat::ChatCompletions.name(),
                "model": model,
                "calls": stated,
            })
        }),
        calls: requested,
        usage,
        reported_model,
        evidence: evidence.finish(),
    })
}

/// The text of a message's content: a string, or the text parts of a list.
fn content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect(),
        _ => String::new(),
    }
}

/// Reads a response that arrived whole, as one JSON object.
pub(crate) fn read_whole(response: &Value, model: &str, wait: u64) -> Result<Read, FailedRead> {
    let usage = response
        .get("usage")
        .filter(|usage| usage.is_object())
        .cloned();
    let failed = |failure| FailedRead {
        failure,
        reported: Box::new(ServiceReport {
            usage: usage.clone(),
            model: responses::reported_model(response),
        }),
    };
    let message = response.pointer("/choices/0/message");
    let Some(message) = message.filter(|message| message.is_object()) else {
        return Err(failed(match response.get("error").and_then(Stated::of) {
            Some(stated) => failure::stated(&stated, wait),
            None => failure::unreadable("the response holds no message"),
        }));
    };
    let reason = response
        .pointer("/choices/0/finish_reason")
        .and_then(Value::as_str);
    if let Some(failure) = stopped_early(reason) {
        return Err(failed(failure));
    }
    if !failure::of_the_model(message) {
        return Err(failed(failure::unreadable(OTHER_ROLE)));
    }
    let mut text = content_text(message.get("content"));
    if let Some(refusal) = message.get("refusal").and_then(Value::as_str) {
        text.push_str(refusal);
    }
    let mut evidence = Evidence::default();
    evidence.annotations(message.get("annotations"));
    let made = message.get("tool_calls").and_then(Value::as_array);
    let calls = made
        .into_iter()
        .flatten()
        .map(|call| {
            let function = |name: &str| call.get("function")?.get(name)?.as_str();
            Call {
                id: call.get("id").and_then(Value::as_str).map(str::to_owned),
                name: function("name").unwrap_or_default().to_owned(),
                arguments: function("arguments").unwrap_or_default().to_owned(),
            }
        })
        .collect();
    finish(
        text,
        calls,
        model,
        usage.clone(),
        responses::reported_model(response),
        evidence,
    )
    .map_err(failed)
}

/// Reads the chunks of a chat completions stream as they arrive.
#[derive(Default)]
pub(crate) struct Stream {
    text: String,
    calls: BTreeMap<u64, Call>,
    usage: Option<Value>,
    reason: Option<String>,
    /// The model the chunks name.
    reported_model: Option<String>,
    evidence: Evidence,
    done: bool,
}

impl Stream {
    /// Whether the stream's last event has arrived.
    pub(crate) fn ended(&self) -> bool {
        self.done
    }

    /// Reads one event. Text the model wrote goes to `parts` as it arrives
    /// (AGENT-25).
    pub(crate) fn event(
        &mut self,
        data: &str,
        parts: &dyn Parts,
        wait: u64,
    ) -> Result<(), FailedRead> {
        if data == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        if data.is_empty() {
            return Ok(());
        }
        let chunk: Value = serde_json::from_str(data)
            .map_err(|_| failure::unreadable("an event of the stream is not JSON"))?;
        if !chunk.is_object() {
            return Err(failure::unreadable("an event of the stream is not a JSON object").into());
        }
        if let Some(usage) = chunk.get("usage").filter(|usage| usage.is_object()) {
            self.usage = Some(usage.clone());
        }
        if let Some(model) = responses::reported_model(&chunk) {
            self.reported_model = Some(model);
        }
        let Some(choice) = chunk.pointer("/choices/0") else {
            return match chunk.get("error").and_then(Stated::of) {
                Some(stated) => Err(FailedRead {
                    failure: failure::stated(&stated, wait),
                    reported: Box::new(ServiceReport {
                        usage: self.usage.clone(),
                        model: self.reported_model.clone(),
                    }),
                }),
                // The chunk that reports the usage has no choice.
                None => Ok(()),
            };
        };
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.reason = Some(reason.to_owned());
        }
        let Some(delta) = choice.get("delta") else {
            return Ok(());
        };
        if !failure::of_the_model(delta) {
            return Err(failure::unreadable(OTHER_ROLE).into());
        }
        self.evidence.annotations(delta.get("annotations"));
        for name in ["content", "refusal"] {
            let written = content_text(delta.get(name));
            if !written.is_empty() {
                parts.text(&written);
                self.text.push_str(&written);
            }
        }
        let made = delta.get("tool_calls").and_then(Value::as_array);
        for (position, piece) in made.into_iter().flatten().enumerate() {
            let index = piece
                .get("index")
                .and_then(Value::as_u64)
                .unwrap_or(position as u64);
            let call = self.calls.entry(index).or_default();
            if let Some(id) = piece.get("id").and_then(Value::as_str) {
                call.id = Some(id.to_owned());
            }
            let function = |name: &str| piece.get("function")?.get(name)?.as_str();
            if let Some(name) = function("name") {
                call.name.push_str(name);
            }
            if let Some(arguments) = function("arguments") {
                call.arguments.push_str(arguments);
            }
        }
        Ok(())
    }

    /// What the stream held, once its last event has arrived.
    pub(crate) fn finish(self, model: &str, wait: u64) -> Result<Read, FailedRead> {
        let (usage, reported_model) = (self.usage, self.reported_model);
        let failed = |failure| FailedRead {
            failure,
            reported: Box::new(ServiceReport {
                usage: usage.clone(),
                model: reported_model.clone(),
            }),
        };
        if !self.done {
            return Err(failed(failure::cut_short(
                "the stream ended before its last event",
                wait,
            )));
        }
        if let Some(failure) = stopped_early(self.reason.as_deref()) {
            return Err(failed(failure));
        }
        finish(
            self.text,
            self.calls.into_values().collect(),
            model,
            usage.clone(),
            reported_model.clone(),
            self.evidence,
        )
        .map_err(failed)
    }
}
