//! The three wire formats of AGENT-21 as the scripted gateway speaks them:
//! reading a request into the parts the format defines, and writing a
//! scripted reply as the model service would.
//!
//! A request is read into a [`RequestView`]: the instructions, the tools
//! offered, and the messages, tool calls, and tool outputs in order. The
//! view holds what the format defines and leaves out identifiers: a tool
//! call is named by its ordinal among the calls of the request, and its
//! output names that ordinal (HTEST-16).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::http::{Body, Response};

pub use harness_records::WireFormat;

/// Every format, in the order AGENT-21 names them.
pub const FORMATS: [WireFormat; 3] = [
    WireFormat::Responses,
    WireFormat::ChatCompletions,
    WireFormat::CodexResponses,
];

/// The path a request of `format` is sent to. The Codex Responses stream
/// takes the Responses request and answers it as a stream of server-sent
/// events.
pub fn path(format: WireFormat) -> &'static str {
    match format {
        WireFormat::Responses => "/v1/responses",
        WireFormat::ChatCompletions => "/v1/chat/completions",
        WireFormat::CodexResponses => "/backend-api/codex/responses",
    }
}

/// The endpoint for service-side context replacement (AGENT-19).
pub const COMPACT: &str = "/v1/responses/compact";

/// The format whose requests are sent to `at`.
pub fn format_at(at: &str) -> Option<WireFormat> {
    if at == COMPACT {
        return Some(WireFormat::Responses);
    }
    FORMATS.into_iter().find(|format| path(*format) == at)
}

/// The format's name as a scenario writes it.
pub fn name(format: WireFormat) -> &'static str {
    match format {
        WireFormat::Responses => "responses",
        WireFormat::ChatCompletions => "chat-completions",
        WireFormat::CodexResponses => "codex-responses",
    }
}

//
// What a request shows a model
//

/// A tool as a request offers it to the model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ToolView {
    /// The tool's name.
    pub name: String,
    /// The description the model is given.
    pub description: String,
    /// The schema of the input.
    pub parameters: Value,
}

/// One item of a request's conversation, in the order the request gives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Item {
    /// A message with a role.
    Message {
        /// The role, as the format writes it: `system`, `developer`, `user`,
        /// or `assistant`.
        role: String,
        /// The message's text parts, joined.
        text: String,
        /// The message's images, each as the URL the request gives, which
        /// for an image sent with the request is a `data:` URL.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<String>,
        /// How many parts of the message are neither text nor an image.
        other_parts: usize,
    },
    /// A tool call an earlier response of the model made.
    Call {
        /// The call's ordinal among the calls of this request, from 0.
        ordinal: usize,
        /// The tool's name, as the model wrote it.
        tool: String,
        /// The arguments, as the text the model wrote.
        arguments: String,
    },
    /// The output of a tool call.
    Output {
        /// The ordinal of the call this is the output of, where the request
        /// holds that call.
        of: Option<usize>,
        /// The name of the tool that was called, where the request holds the
        /// call.
        tool: Option<String>,
        /// The output's text.
        text: String,
    },
    /// An item of a type the view does not read, such as a model's
    /// reasoning.
    Other {
        /// The item's type, as the format writes it.
        kind: String,
    },
}

/// What a request shows a model, as its format defines it, with identifiers
/// left out (HTEST-16).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RequestView {
    /// The model the request names.
    pub model: Option<String>,
    /// The instructions the format carries apart from the conversation: the
    /// `instructions` member of a Responses request.
    pub instructions: Option<String>,
    /// The tools offered that the harness defines, in order.
    pub tools: Vec<ToolView>,
    /// The types of the tools offered that the model service defines, such as
    /// a search it runs itself.
    pub native_tools: Vec<String>,
    /// The conversation.
    pub items: Vec<Item>,
    /// Whether the request asks for a stream.
    pub stream: bool,
}

impl RequestView {
    /// Every text the request shows the model: the instructions, each tool's
    /// name and description, and the text of each item.
    pub fn texts(&self) -> Vec<&str> {
        let mut texts: Vec<&str> = self.instructions.iter().map(String::as_str).collect();
        for tool in &self.tools {
            texts.push(&tool.name);
            texts.push(&tool.description);
        }
        for item in &self.items {
            match item {
                Item::Message { text, .. } | Item::Output { text, .. } => texts.push(text),
                Item::Call {
                    tool, arguments, ..
                } => {
                    texts.push(tool);
                    texts.push(arguments);
                }
                Item::Other { .. } => {}
            }
        }
        texts
    }

    /// The names of the tools offered.
    pub fn tool_names(&self) -> Vec<&str> {
        self.tools.iter().map(|tool| tool.name.as_str()).collect()
    }
}

/// The text parts of a tool output's content, joined, and the number of
/// its parts that are not text.
fn text_of(content: Option<&mut Value>) -> (String, usize) {
    let (text, images, others) = parts_of(content);
    (text, images.len() + others)
}

/// The text parts of a message's content, joined; its images; and the
/// number of its other parts. The Responses format writes an image as
/// `{ "type": "input_image", "image_url": URL }`, and the Chat Completions
/// format as `{ "type": "image_url", "image_url": { "url": URL } }`.
fn parts_of(content: Option<&mut Value>) -> (String, Vec<String>, usize) {
    match content {
        Some(Value::String(text)) => (std::mem::take(text), Vec::new(), 0),
        Some(Value::Array(parts)) => {
            let mut text = String::new();
            let mut images = Vec::new();
            let mut others = 0;
            for part in parts {
                let image = match part.get("type").and_then(Value::as_str) {
                    Some("input_image") => part.get("image_url").and_then(Value::as_str),
                    Some("image_url") => part.pointer("/image_url/url").and_then(Value::as_str),
                    _ => None,
                };
                if let Some(image) = image {
                    images.push(image.to_owned());
                } else if let Some(Value::String(part)) = part.get_mut("text") {
                    if text.is_empty() {
                        text = std::mem::take(part);
                    } else {
                        text.push_str(part);
                    }
                } else {
                    others += 1;
                }
            }
            (text, images, others)
        }
        _ => (String::new(), Vec::new(), 0),
    }
}

fn string_of(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

/// Collects the calls and outputs of a request, pairing each output with its
/// call by the identifier the format uses and then forgetting it.
#[derive(Default)]
struct Calls {
    ordinals: BTreeMap<String, (usize, String)>,
    next: usize,
}

impl Calls {
    fn call(&mut self, id: Option<&str>, tool: String, arguments: String) -> Item {
        let ordinal = self.next;
        self.next += 1;
        if let Some(id) = id {
            self.ordinals.insert(id.to_owned(), (ordinal, tool.clone()));
        }
        Item::Call {
            ordinal,
            tool,
            arguments,
        }
    }

    fn output(&self, id: Option<&str>, text: String) -> Item {
        let call = id.and_then(|id| self.ordinals.get(id));
        Item::Output {
            of: call.map(|(ordinal, _)| *ordinal),
            tool: call.map(|(_, tool)| tool.clone()),
            text,
        }
    }
}

fn read_tools(body: &Value, view: &mut RequestView) {
    let Some(tools) = body.get("tools").and_then(Value::as_array) else {
        return;
    };
    for tool in tools {
        let kind = tool.get("type").and_then(Value::as_str).unwrap_or_default();
        // Chat completions nests a function's definition, and Responses
        // writes it beside the type.
        let function = tool.get("function").unwrap_or(tool);
        match function.get("name").and_then(Value::as_str) {
            Some(name) if kind == "function" => view.tools.push(ToolView {
                name: name.to_owned(),
                description: string_of(function.get("description")),
                parameters: function.get("parameters").cloned().unwrap_or(Value::Null),
            }),
            _ => view.native_tools.push(kind.to_owned()),
        }
    }
}

fn read_responses(body: &mut Value, view: &mut RequestView) {
    view.instructions = body
        .get("instructions")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let mut calls = Calls::default();
    match body.get_mut("input") {
        Some(Value::String(text)) => view.items.push(Item::Message {
            role: "user".into(),
            text: std::mem::take(text),
            images: Vec::new(),
            other_parts: 0,
        }),
        Some(Value::Array(items)) => {
            for item in items {
                let kind = item.get("type").and_then(Value::as_str);
                view.items.push(match kind {
                    Some("function_call") => calls.call(
                        item.get("call_id").and_then(Value::as_str),
                        string_of(item.get("name")),
                        string_of(item.get("arguments")),
                    ),
                    Some("function_call_output") => {
                        let (text, _) = text_of(item.get_mut("output"));
                        calls.output(item.get("call_id").and_then(Value::as_str), text)
                    }
                    None | Some("message") => {
                        let (text, images, other_parts) = parts_of(item.get_mut("content"));
                        Item::Message {
                            role: string_of(item.get("role")),
                            text,
                            images,
                            other_parts,
                        }
                    }
                    Some(other) => Item::Other { kind: other.into() },
                });
            }
        }
        _ => {}
    }
}

fn read_chat_completions(body: &mut Value, view: &mut RequestView) {
    let mut calls = Calls::default();
    let messages = body.get_mut("messages").and_then(Value::as_array_mut);
    for message in messages.into_iter().flatten() {
        let role = string_of(message.get("role"));
        let (text, images, other_parts) = parts_of(message.get_mut("content"));
        if role == "tool" {
            let id = message.get("tool_call_id").and_then(Value::as_str);
            view.items.push(calls.output(id, text));
            continue;
        }
        let made = message.get("tool_calls").and_then(Value::as_array);
        if !text.is_empty() || !images.is_empty() || other_parts > 0 || made.is_none() {
            view.items.push(Item::Message {
                role,
                text,
                images,
                other_parts,
            });
        }
        for call in made.into_iter().flatten() {
            let function = call.get("function");
            view.items.push(calls.call(
                call.get("id").and_then(Value::as_str),
                string_of(function.and_then(|function| function.get("name"))),
                string_of(function.and_then(|function| function.get("arguments"))),
            ));
        }
    }
}

/// Reads the body of a request of `format` into what it shows a model.
pub fn read_request(format: WireFormat, body: &[u8]) -> Result<RequestView, String> {
    let mut body: Value = serde_json::from_slice(body)
        .map_err(|error| format!("the request's body is not JSON: {error}"))?;
    if !body.is_object() {
        return Err("the request's body is not a JSON object".into());
    }
    let mut view = RequestView {
        model: body.get("model").and_then(Value::as_str).map(str::to_owned),
        stream: body.get("stream").and_then(Value::as_bool).unwrap_or(false),
        ..RequestView::default()
    };
    read_tools(&body, &mut view);
    match format {
        WireFormat::Responses | WireFormat::CodexResponses => read_responses(&mut body, &mut view),
        WireFormat::ChatCompletions => read_chat_completions(&mut body, &mut view),
    }
    Ok(view)
}

//
// What a scripted model replies
//

/// One tool call of a scripted reply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptedCall {
    /// The tool's name, as this design names it. The gateway writes the name
    /// the harness under test uses (HTEST-16).
    pub tool: String,
    /// The input, written as the JSON text of the call's arguments.
    #[serde(default)]
    pub input: Value,
    /// The arguments as text, in place of `input`, for a call whose
    /// arguments are not JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments_text: Option<String>,
}

/// The usage a scripted reply reports. A counter that is absent here is
/// absent from the reply (AGENT-23).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptedUsage {
    /// Input tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    /// Output tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Input tokens read from a cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
    /// Input tokens written to a cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    /// Output tokens spent on reasoning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
}

/// A complete message of a scripted model, in no wire format. The gateway
/// writes it in the format of the request it replies to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelReply {
    /// The message's text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The tool calls, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<ScriptedCall>,
    /// The usage the model service reports. Absent means the reply reports
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<ScriptedUsage>,
    /// The model the reply names. Absent means the model the request named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

fn arguments_of(call: &ScriptedCall) -> String {
    call.arguments_text
        .clone()
        .unwrap_or_else(|| call.input.to_string())
}

/// The counts of input tokens read from and written to a cache, as both
/// formats write them in the details of the input tokens, or nothing where
/// the reply reports neither.
fn input_details(usage: &ScriptedUsage) -> Option<Value> {
    let mut details = Map::new();
    if let Some(tokens) = usage.cached_input_tokens {
        details.insert("cached_tokens".into(), tokens.into());
    }
    if let Some(tokens) = usage.cache_write_tokens {
        details.insert("cache_write_tokens".into(), tokens.into());
    }
    (!details.is_empty()).then_some(Value::Object(details))
}

fn responses_usage(usage: &ScriptedUsage) -> Value {
    let mut object = Map::new();
    if let Some(tokens) = usage.input_tokens {
        object.insert("input_tokens".into(), tokens.into());
    }
    if let Some(details) = input_details(usage) {
        object.insert("input_tokens_details".into(), details);
    }
    if let Some(tokens) = usage.output_tokens {
        object.insert("output_tokens".into(), tokens.into());
    }
    if let Some(tokens) = usage.reasoning_tokens {
        object.insert(
            "output_tokens_details".into(),
            json!({ "reasoning_tokens": tokens }),
        );
    }
    if let (Some(input), Some(output)) = (usage.input_tokens, usage.output_tokens) {
        object.insert("total_tokens".into(), (input + output).into());
    }
    Value::Object(object)
}

fn chat_usage(usage: &ScriptedUsage) -> Value {
    let mut object = Map::new();
    if let Some(tokens) = usage.input_tokens {
        object.insert("prompt_tokens".into(), tokens.into());
    }
    if let Some(details) = input_details(usage) {
        object.insert("prompt_tokens_details".into(), details);
    }
    if let Some(tokens) = usage.output_tokens {
        object.insert("completion_tokens".into(), tokens.into());
    }
    if let Some(tokens) = usage.reasoning_tokens {
        object.insert(
            "completion_tokens_details".into(),
            json!({ "reasoning_tokens": tokens }),
        );
    }
    if let (Some(input), Some(output)) = (usage.input_tokens, usage.output_tokens) {
        object.insert("total_tokens".into(), (input + output).into());
    }
    Value::Object(object)
}

/// The output items of a Responses reply. `step` numbers the reply, so the
/// identifiers of its items are the same every time the script runs.
fn responses_items(reply: &ModelReply, step: usize) -> Vec<Value> {
    let mut items = Vec::new();
    if let Some(text) = &reply.text {
        items.push(json!({
            "type": "message",
            "id": format!("msg_kit_{step}"),
            "role": "assistant",
            "status": "completed",
            "content": [{ "type": "output_text", "text": text, "annotations": [] }],
        }));
    }
    for (ordinal, call) in reply.calls.iter().enumerate() {
        items.push(json!({
            "type": "function_call",
            "id": format!("fc_kit_{step}_{ordinal}"),
            "call_id": format!("call_kit_{step}_{ordinal}"),
            "name": call.tool,
            "arguments": arguments_of(call),
            "status": "completed",
        }));
    }
    items
}

fn responses_object(reply: &ModelReply, step: usize, model: &str, output: Vec<Value>) -> Value {
    let mut response = json!({
        "id": format!("resp_kit_{step}"),
        "object": "response",
        "created_at": 0,
        "status": "completed",
        "model": reply.model.as_deref().unwrap_or(model),
        "output": output,
    });
    if let Some(usage) = &reply.usage {
        response["usage"] = responses_usage(usage);
    }
    response
}

fn chat_message(reply: &ModelReply, step: usize) -> Value {
    let mut message = json!({ "role": "assistant", "content": reply.text });
    if !reply.calls.is_empty() {
        let calls: Vec<Value> = reply
            .calls
            .iter()
            .enumerate()
            .map(|(ordinal, call)| {
                json!({
                    "id": format!("call_kit_{step}_{ordinal}"),
                    "type": "function",
                    "function": { "name": call.tool, "arguments": arguments_of(call) },
                })
            })
            .collect();
        message["tool_calls"] = Value::Array(calls);
    }
    message
}

fn event_stream(events: Vec<Vec<u8>>) -> Response {
    Response {
        status: 200,
        headers: vec![("content-type".into(), "text/event-stream".into())],
        body: Body::Chunks(events),
    }
}

fn sse(event: &Value) -> Vec<u8> {
    let name = event.get("type").and_then(Value::as_str);
    let mut text = String::new();
    if let Some(name) = name {
        text.push_str(&format!("event: {name}\n"));
    }
    text.push_str(&format!("data: {event}\n\n"));
    text.into_bytes()
}

/// The events of a Responses stream for `reply`. With `items_in_terminal`
/// false, the terminal event's `output` is empty and the items are in the
/// `response.output_item.done` events alone, as the Codex service sends
/// them.
fn responses_stream(
    reply: &ModelReply,
    step: usize,
    model: &str,
    items_in_terminal: bool,
) -> Response {
    let items = responses_items(reply, step);
    let mut started = responses_object(reply, step, model, Vec::new());
    started["status"] = "in_progress".into();
    started.as_object_mut().map(|object| object.remove("usage"));
    let mut events = vec![sse(
        &json!({ "type": "response.created", "response": started }),
    )];
    for (index, item) in items.iter().enumerate() {
        if let Some(text) = item
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
        {
            events.push(sse(&json!({
                "type": "response.output_text.delta",
                "output_index": index,
                "content_index": 0,
                "item_id": item["id"],
                "delta": text,
            })));
        }
        events.push(sse(&json!({
            "type": "response.output_item.done",
            "output_index": index,
            "item": item,
        })));
    }
    let terminal = if items_in_terminal { items } else { Vec::new() };
    events.push(sse(&json!({
        "type": "response.completed",
        "response": responses_object(reply, step, model, terminal),
    })));
    event_stream(events)
}

fn chat_stream(reply: &ModelReply, step: usize, model: &str) -> Response {
    let id = format!("chatcmpl_kit_{step}");
    let model = reply.model.as_deref().unwrap_or(model);
    let chunk = |delta: Value, finish: Value| {
        let chunk = json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": 0,
            "model": model,
            "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }],
        });
        format!("data: {chunk}\n\n").into_bytes()
    };
    let mut events = vec![chunk(json!({ "role": "assistant" }), Value::Null)];
    if let Some(text) = &reply.text {
        events.push(chunk(json!({ "content": text }), Value::Null));
    }
    for (ordinal, call) in reply.calls.iter().enumerate() {
        events.push(chunk(
            json!({ "tool_calls": [{
                "index": ordinal,
                "id": format!("call_kit_{step}_{ordinal}"),
                "type": "function",
                "function": { "name": call.tool, "arguments": arguments_of(call) },
            }] }),
            Value::Null,
        ));
    }
    let finish = if reply.calls.is_empty() {
        "stop"
    } else {
        "tool_calls"
    };
    events.push(chunk(json!({}), finish.into()));
    if let Some(usage) = &reply.usage {
        let chunk = json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": 0,
            "model": model,
            "choices": [],
            "usage": chat_usage(usage),
        });
        events.push(format!("data: {chunk}\n\n").into_bytes());
    }
    events.push(b"data: [DONE]\n\n".to_vec());
    event_stream(events)
}

/// Writes `reply` as the response of a model service of `format` to a
/// request that named `model` and asked for a stream or did not. `step`
/// numbers the reply within its script.
pub fn write_reply(
    format: WireFormat,
    reply: &ModelReply,
    step: usize,
    model: &str,
    stream: bool,
) -> Response {
    match format {
        WireFormat::CodexResponses => responses_stream(reply, step, model, false),
        WireFormat::Responses if stream => responses_stream(reply, step, model, true),
        WireFormat::Responses => Response::json(
            200,
            &responses_object(reply, step, model, responses_items(reply, step)),
        ),
        WireFormat::ChatCompletions if stream => chat_stream(reply, step, model),
        WireFormat::ChatCompletions => {
            let finish = if reply.calls.is_empty() {
                "stop"
            } else {
                "tool_calls"
            };
            let mut completion = json!({
                "id": format!("chatcmpl_kit_{step}"),
                "object": "chat.completion",
                "created": 0,
                "model": reply.model.as_deref().unwrap_or(model),
                "choices": [{
                    "index": 0,
                    "finish_reason": finish,
                    "message": chat_message(reply, step),
                }],
            });
            if let Some(usage) = &reply.usage {
                completion["usage"] = chat_usage(usage);
            }
            Response::json(200, &completion)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply() -> ModelReply {
        ModelReply {
            text: Some("On it.".into()),
            calls: vec![ScriptedCall {
                tool: "list_flavors".into(),
                input: json!({ "season": "winter" }),
                arguments_text: None,
            }],
            usage: Some(ScriptedUsage {
                input_tokens: Some(40),
                output_tokens: Some(8),
                cached_input_tokens: None,
                cache_write_tokens: None,
                reasoning_tokens: None,
            }),
            model: None,
        }
    }

    /// Reads the data of each server-sent event of `response`.
    fn events(response: &Response) -> Vec<String> {
        String::from_utf8(response.bytes())
            .unwrap()
            .split("\n\n")
            .filter_map(|event| {
                event
                    .lines()
                    .find_map(|line| line.strip_prefix("data: "))
                    .map(str::to_owned)
            })
            .collect()
    }

    #[test]
    fn a_responses_request_is_read_into_messages_calls_and_outputs() {
        let body = json!({
            "model": "example-large",
            "instructions": "You help the bakery.",
            "input": [
                { "role": "user", "content": [{ "type": "input_text", "text": "Which flavors?" }] },
                { "type": "reasoning", "id": "rs_1", "summary": [] },
                { "type": "function_call", "call_id": "call_9", "name": "list_flavors",
                  "arguments": "{\"season\":\"winter\"}" },
                { "type": "function_call_output", "call_id": "call_9", "output": "rye, spelt" },
            ],
            "tools": [
                { "type": "function", "name": "list_flavors", "description": "Lists flavors.",
                  "parameters": { "type": "object" } },
                { "type": "web_search" },
            ],
        });
        let view = read_request(WireFormat::Responses, body.to_string().as_bytes()).unwrap();
        assert_eq!(view.model.as_deref(), Some("example-large"));
        assert_eq!(view.instructions.as_deref(), Some("You help the bakery."));
        assert_eq!(view.tool_names(), ["list_flavors"]);
        assert_eq!(view.native_tools, ["web_search"]);
        assert_eq!(
            view.items,
            [
                Item::Message {
                    role: "user".into(),
                    text: "Which flavors?".into(),
                    images: Vec::new(),
                    other_parts: 0
                },
                Item::Other {
                    kind: "reasoning".into()
                },
                Item::Call {
                    ordinal: 0,
                    tool: "list_flavors".into(),
                    arguments: "{\"season\":\"winter\"}".into()
                },
                Item::Output {
                    of: Some(0),
                    tool: Some("list_flavors".into()),
                    text: "rye, spelt".into()
                },
            ]
        );
    }

    #[test]
    fn a_chat_completions_request_is_read_into_the_same_view() {
        let body = json!({
            "model": "example-large",
            "messages": [
                { "role": "system", "content": "You help the bakery." },
                { "role": "user", "content": [
                    { "type": "text", "text": "Which flavors?" },
                    { "type": "image_url", "image_url": { "url": "data:image/png;base64,AA==" } },
                ] },
                { "role": "assistant", "content": null, "tool_calls": [
                    { "id": "call_9", "type": "function",
                      "function": { "name": "list_flavors", "arguments": "{}" } },
                ] },
                { "role": "tool", "tool_call_id": "call_9", "content": "rye, spelt" },
                { "role": "tool", "tool_call_id": "call_unknown", "content": "stray" },
            ],
            "tools": [{ "type": "function", "function": {
                "name": "list_flavors", "description": "Lists flavors.", "parameters": {} } }],
            "stream": true,
        });
        let view = read_request(WireFormat::ChatCompletions, body.to_string().as_bytes()).unwrap();
        assert!(view.stream);
        assert_eq!(view.instructions, None);
        assert_eq!(view.tool_names(), ["list_flavors"]);
        assert_eq!(
            view.items,
            [
                Item::Message {
                    role: "system".into(),
                    text: "You help the bakery.".into(),
                    images: Vec::new(),
                    other_parts: 0
                },
                Item::Message {
                    role: "user".into(),
                    text: "Which flavors?".into(),
                    images: vec!["data:image/png;base64,AA==".into()],
                    other_parts: 0
                },
                Item::Call {
                    ordinal: 0,
                    tool: "list_flavors".into(),
                    arguments: "{}".into()
                },
                Item::Output {
                    of: Some(0),
                    tool: Some("list_flavors".into()),
                    text: "rye, spelt".into()
                },
                Item::Output {
                    of: None,
                    tool: None,
                    text: "stray".into()
                },
            ]
        );
    }

    #[test]
    fn a_body_that_is_not_a_json_object_is_refused() {
        assert!(read_request(WireFormat::Responses, b"[]").is_err());
        assert!(read_request(WireFormat::Responses, b"not json").is_err());
    }

    #[test]
    fn a_responses_reply_holds_the_message_the_call_and_the_usage() {
        let response = write_reply(WireFormat::Responses, &reply(), 3, "example-large", false);
        let body: Value = serde_json::from_slice(&response.bytes()).unwrap();
        assert_eq!(body["model"], "example-large");
        assert_eq!(body["output"][0]["content"][0]["text"], "On it.");
        assert_eq!(body["output"][1]["name"], "list_flavors");
        assert_eq!(body["output"][1]["call_id"], "call_kit_3_0");
        assert_eq!(body["output"][1]["arguments"], "{\"season\":\"winter\"}");
        assert_eq!(
            body["usage"],
            json!({ "input_tokens": 40, "output_tokens": 8, "total_tokens": 48 })
        );
    }

    #[test]
    fn a_reply_reports_each_counter_of_its_usage_and_no_other() {
        let reply = ModelReply {
            usage: Some(ScriptedUsage {
                input_tokens: Some(120),
                output_tokens: None,
                cached_input_tokens: Some(100),
                cache_write_tokens: Some(20),
                reasoning_tokens: Some(7),
            }),
            ..reply()
        };
        let body = |format| -> Value {
            serde_json::from_slice(&write_reply(format, &reply, 1, "m", false).bytes()).unwrap()
        };
        assert_eq!(
            body(WireFormat::Responses)["usage"],
            json!({ "input_tokens": 120,
                "input_tokens_details": { "cached_tokens": 100, "cache_write_tokens": 20 },
                "output_tokens_details": { "reasoning_tokens": 7 } })
        );
        assert_eq!(
            body(WireFormat::ChatCompletions)["usage"],
            json!({ "prompt_tokens": 120,
                "prompt_tokens_details": { "cached_tokens": 100, "cache_write_tokens": 20 },
                "completion_tokens_details": { "reasoning_tokens": 7 } })
        );
    }

    #[test]
    fn a_reply_with_no_usage_reports_none() {
        let reply = ModelReply {
            usage: None,
            ..reply()
        };
        for format in [WireFormat::Responses, WireFormat::ChatCompletions] {
            let response = write_reply(format, &reply, 1, "m", false);
            let body: Value = serde_json::from_slice(&response.bytes()).unwrap();
            assert!(body.get("usage").is_none(), "{format:?}");
        }
    }

    #[test]
    fn a_chat_completions_reply_holds_the_message_the_call_and_the_usage() {
        let response = write_reply(WireFormat::ChatCompletions, &reply(), 1, "m", false);
        let body: Value = serde_json::from_slice(&response.bytes()).unwrap();
        let choice = &body["choices"][0];
        assert_eq!(choice["finish_reason"], "tool_calls");
        assert_eq!(choice["message"]["content"], "On it.");
        assert_eq!(
            choice["message"]["tool_calls"][0]["function"]["name"],
            "list_flavors"
        );
        assert_eq!(
            body["usage"],
            json!({ "prompt_tokens": 40, "completion_tokens": 8, "total_tokens": 48 })
        );
    }

    #[test]
    fn a_codex_reply_streams_each_item_and_ends_with_an_empty_output() {
        let response = write_reply(WireFormat::CodexResponses, &reply(), 2, "m", true);
        assert_eq!(response.header("content-type"), Some("text/event-stream"));
        let events: Vec<Value> = events(&response)
            .iter()
            .map(|data| serde_json::from_str(data).unwrap())
            .collect();
        let kinds: Vec<&str> = events
            .iter()
            .map(|event| event["type"].as_str().unwrap())
            .collect();
        assert_eq!(
            kinds,
            [
                "response.created",
                "response.output_text.delta",
                "response.output_item.done",
                "response.output_item.done",
                "response.completed",
            ]
        );
        assert_eq!(events[3]["item"]["name"], "list_flavors");
        let terminal = &events[4]["response"];
        assert_eq!(terminal["output"], json!([]));
        assert_eq!(terminal["usage"]["input_tokens"], 40);
    }

    #[test]
    fn a_streamed_responses_reply_repeats_the_items_in_its_terminal_event() {
        let response = write_reply(WireFormat::Responses, &reply(), 2, "m", true);
        let last: Value = serde_json::from_str(events(&response).last().unwrap()).unwrap();
        assert_eq!(last["response"]["output"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_streamed_chat_completions_reply_ends_with_done() {
        let response = write_reply(WireFormat::ChatCompletions, &reply(), 1, "m", true);
        let events = events(&response);
        assert_eq!(events.last().map(String::as_str), Some("[DONE]"));
        let call: Value = serde_json::from_str(&events[2]).unwrap();
        assert_eq!(
            call["choices"][0]["delta"]["tool_calls"][0]["function"]["name"],
            "list_flavors"
        );
        let finish: Value = serde_json::from_str(&events[3]).unwrap();
        assert_eq!(finish["choices"][0]["finish_reason"], "tool_calls");
    }

    #[test]
    fn arguments_that_are_not_json_are_written_as_given() {
        let reply = ModelReply {
            calls: vec![ScriptedCall {
                tool: "list_flavors".into(),
                input: Value::Null,
                arguments_text: Some("{not json".into()),
            }],
            ..ModelReply::default()
        };
        let response = write_reply(WireFormat::Responses, &reply, 1, "m", false);
        let body: Value = serde_json::from_slice(&response.bytes()).unwrap();
        assert_eq!(body["output"][0]["arguments"], "{not json");
    }

    #[test]
    fn each_format_is_found_by_its_path() {
        for format in FORMATS {
            assert_eq!(format_at(path(format)), Some(format));
        }
        assert_eq!(format_at("/v1/models"), None);
    }

    #[test]
    fn an_image_of_a_message_is_read_in_each_format() {
        let responses = json!({ "model": "example-large", "input": [{ "role": "user", "content": [
            { "type": "input_text", "text": "What is this?" },
            { "type": "input_image", "detail": "auto", "image_url": "data:image/png;base64,AAEC" },
        ] }] });
        let chat = json!({ "model": "example-large", "messages": [{ "role": "user", "content": [
            { "type": "text", "text": "What is this?" },
            { "type": "image_url", "image_url": { "url": "data:image/png;base64,AAEC" } },
        ] }] });
        // The Codex format's requests are those of the Responses format.
        for (format, body) in [
            (WireFormat::Responses, responses.clone()),
            (WireFormat::ChatCompletions, chat),
            (WireFormat::CodexResponses, responses),
        ] {
            let view = read_request(format, body.to_string().as_bytes()).unwrap();
            assert_eq!(
                view.items,
                [Item::Message {
                    role: "user".into(),
                    text: "What is this?".into(),
                    images: vec!["data:image/png;base64,AAEC".into()],
                    other_parts: 0
                }]
            );
        }
    }
}
