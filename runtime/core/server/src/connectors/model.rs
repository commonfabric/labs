//! Model requests in the chat completions format, to one address. An answer
//! settles as a compact JSON object: the one that the schema of the request asks
//! for, or `{"text": …}`.

use std::sync::Arc;

use axum::http::{HeaderName, HeaderValue, Request, StatusCode, header::CONTENT_TYPE};
use commonfabric_core_exec::outbox::{Failure, SinkId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    Connector, Delivery, Reply,
    http::{Endpoint, ExchangeFailure, HttpConfig, Response, reserved},
    note, note_refusal,
};

/// The length of an answer to a request that states none. Some providers write
/// nothing without a limit.
const MAX_TOKENS: u32 = 16_384;

/// A text turn in a model dialog.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub content: String,
    pub role: String,
}

/// The payload of a model effect. Serialize with compact serde_json. Supply
/// either a prompt or a dialog. The optional schema describes the answer.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ModelRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<Message>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
}

impl ModelRequest {
    /// The body of the chat completions request.
    fn body(&self) -> Completion<'_> {
        let turn = |role: &str, content: &str| json!({ "role": role, "content": content });
        let system = self.system.iter().map(|text| turn("system", text));
        let dialog = self.messages.iter().map(|m| turn(&m.role, &m.content));
        let prompt = self.prompt.iter().map(|text| turn("user", text));
        let format = |schema: &Map<String, Value>| {
            let schema = Value::Object(schema.clone());
            let strict = requires_every_property(&schema);
            json!({
                "type": "json_schema",
                "json_schema": { "name": "answer", "schema": schema, "strict": strict },
            })
        };
        Completion {
            max_completion_tokens: self.max_tokens.unwrap_or(MAX_TOKENS),
            messages: system.chain(dialog).chain(prompt).collect(),
            model: self.model.as_deref(),
            response_format: self.schema.as_ref().map(format),
            stream: self.stream,
        }
    }
}

/// What the address receives.
#[derive(Serialize)]
struct Completion<'a> {
    max_completion_tokens: u32,
    messages: Vec<Value>,
    model: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<Value>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    stream: bool,
}

/// Whether a provider can hold the answer to the schema. Providers refuse that
/// for an object with an optional property, or with others than it names.
fn requires_every_property(schema: &Value) -> bool {
    let required = schema["required"].as_array();
    let required = |name: &String| required.is_some_and(|names| names.iter().any(|n| n == name));
    let here = match schema["properties"].as_object() {
        Some(properties) => {
            properties.keys().all(required) && schema["additionalProperties"] == false
        }
        None => true,
    };
    here && match schema {
        Value::Object(fields) => fields.values().all(requires_every_property),
        Value::Array(items) => items.iter().all(requires_every_property),
        _ => true,
    }
}

/// An address and the names of the models that a pattern may choose there.
pub struct ModelConnector {
    endpoint: Arc<Endpoint>,

    /// The first one answers a request that names none.
    models: Vec<String>,

    /// A header that repeats the name of the model.
    header: Option<HeaderName>,
}

impl ModelConnector {
    /// Needs at least one model.
    pub fn new(
        config: HttpConfig,
        models: Vec<String>,
        header: Option<HeaderName>,
    ) -> Result<Self, Failure> {
        let taken = |name: &HeaderName| {
            name == CONTENT_TYPE
                || *name == config.idempotency_header
                || config.headers.contains_key(name)
                || reserved(name)
        };
        if models.is_empty()
            || models.iter().any(|name| name.trim().is_empty())
            || config.headers.contains_key(CONTENT_TYPE)
            || header.as_ref().is_some_and(taken)
            || header.is_some()
                && models
                    .iter()
                    .any(|name| HeaderValue::from_str(name).is_err())
        {
            return Err(Failure::Destination);
        }
        Ok(Self {
            endpoint: Endpoint::new(config)?,
            models,
            header,
        })
    }

    /// Reads a payload that names a model of this service or none. The error is a
    /// reason for the log.
    fn parse(&self, bytes: &[u8]) -> Result<ModelRequest, String> {
        let input = serde_json::from_slice::<ModelRequest>(bytes);
        let mut input = input
            .ok()
            .filter(|input| input.prompt.is_some() == input.messages.is_empty())
            .ok_or("it answers models, and this is another request")?;
        let name = input.model.get_or_insert_with(|| self.models[0].clone());
        if !self.models.contains(name) {
            // The name can be a text of the space, so the log does not get it.
            return Err("its \"models\" do not list the one that the request names".into());
        }
        Ok(input)
    }

    fn request(&self, input: &ModelRequest) -> Option<Request<Vec<u8>>> {
        let mut request =
            Request::post(self.endpoint.config.url.path()).header(CONTENT_TYPE, "application/json");
        if let Some(name) = &self.header {
            request = request.header(name, input.model.as_deref()?);
        }
        let body = serde_json::to_vec(&input.body()).ok()?;
        request.body(body).ok()
    }
}

impl Connector for ModelConnector {
    fn sink_id(&self) -> SinkId {
        self.endpoint.config.sink_id
    }

    fn accepts(&self, bytes: &[u8]) -> bool {
        self.parse(bytes)
            .inspect_err(|reason| note_refusal(&self.endpoint.config.name, reason))
            .is_ok()
    }

    fn send(&mut self, delivery: Delivery<'_>) -> Reply {
        let input = self.parse(delivery.bytes).ok();
        let request = input.as_ref().and_then(|input| self.request(input));
        let asked = Asked {
            service: self.endpoint.config.name.clone(),
            structured: input.as_ref().is_some_and(|input| input.schema.is_some()),
            limited: input
                .as_ref()
                .is_some_and(|input| input.max_tokens.is_some()),
            model: input.and_then(|input| input.model).unwrap_or_default(),
        };
        self.endpoint
            .send(delivery, request, move |response| asked.answer(response))
    }

    fn decodes(&self, bytes: &[u8]) -> bool {
        self.endpoint.valid(bytes) && object(bytes).is_ok_and(|encoded| encoded == bytes)
    }

    fn complete_end_frame(&self) -> bool {
        true
    }
}

/// Encodes an object without spaces.
fn object(bytes: &[u8]) -> Result<Vec<u8>, ExchangeFailure> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ExchangeFailure::DecodeError)?;
    if !value.is_object() {
        return Err(ExchangeFailure::DecodeError);
    }
    serde_json::to_vec(&value).map_err(|_| ExchangeFailure::DecodeError)
}

/// Encodes what the model wrote. An answer to a schema is itself an object.
fn settled(content: &str, structured: bool) -> Result<Vec<u8>, ExchangeFailure> {
    if structured {
        return object(content.as_bytes());
    }
    serde_json::to_vec(&json!({ "text": content })).map_err(|_| ExchangeFailure::DecodeError)
}

/// What a model wrote.
struct Written {
    text: String,
    end: End,
}

/// Why a model wrote no further.
#[derive(Clone, Copy, Default, PartialEq)]
enum End {
    #[default]
    Finished,

    /// It reached the limit of the request.
    Limit,

    /// A filter of the service stopped it.
    Filter,
}

/// The text of a chat completion.
fn completion(bytes: &[u8]) -> Result<Written, ExchangeFailure> {
    let mut value: Value =
        serde_json::from_slice(bytes).map_err(|_| ExchangeFailure::DecodeError)?;
    let end = end(&value["choices"][0]).unwrap_or_default();
    let content = value
        .pointer_mut("/choices/0/message/content")
        .map(Value::take);
    match content {
        Some(Value::String(text)) if value.get("error").is_none_or(Value::is_null) => {
            Ok(Written { text, end })
        }
        _ if end == End::Filter => Ok(Written {
            text: String::new(),
            end,
        }),
        _ => Err(ExchangeFailure::DecodeError),
    }
}

/// Gateways have several names for an answer that is finished.
fn end(choice: &Value) -> Option<End> {
    Some(match choice["finish_reason"].as_str()? {
        "length" => End::Limit,
        "content_filter" => End::Filter,
        _ => End::Finished,
    })
}

/// What the answer to one request has to be, and the names for the log.
struct Asked {
    service: String,
    model: String,
    structured: bool,

    /// Whether the request states its own limit. Its text can then end there.
    limited: bool,
}

/// Distinguishes a refused request from a provider that can answer later.
pub(super) fn check_status(status: StatusCode) -> Result<(), ExchangeFailure> {
    if status.is_success() {
        return Ok(());
    }
    let later = [
        StatusCode::REQUEST_TIMEOUT,
        StatusCode::TOO_EARLY,
        StatusCode::TOO_MANY_REQUESTS,
    ];
    Err(if status.is_client_error() && !later.contains(&status) {
        ExchangeFailure::Refused
    } else {
        ExchangeFailure::Transport
    })
}

impl Asked {
    /// Logs a failure that the operator can repair. The log gets nothing that
    /// the service wrote, because that can repeat the request.
    async fn answer(self, response: Response) -> Result<Vec<u8>, ExchangeFailure> {
        let Self { service, model, .. } = &self;
        let status = response.status;
        if !status.is_success() {
            note(format!(
                "The service {service:?} answered {status} to a request for the model {model:?}"
            ));
            check_status(status)?;
        }
        let written = generate(response).await;
        let (fault, failure) = match written {
            Ok(Written {
                end: End::Filter, ..
            }) => (
                "stopped its answer at a filter for content".into(),
                ExchangeFailure::Refused,
            ),
            Ok(Written {
                end: End::Limit, ..
            }) if !self.limited => (
                format!("wrote more than {MAX_TOKENS} tokens"),
                ExchangeFailure::DecodeError,
            ),
            Ok(Written { text, .. }) => match settled(&text, self.structured) {
                Ok(answer) => return Ok(answer),
                Err(failure) => (
                    "did not answer in the form of the schema. It does not accept one, or its \
                     answer was too long"
                        .into(),
                    failure,
                ),
            },
            Err(failure @ ExchangeFailure::DecodeError) => {
                ("sent an answer without text".into(), failure)
            }
            Err(failure) => return Err(failure),
        };
        note(format!(
            "The model {model:?} of the service {service:?} {fault}"
        ));
        Err(failure)
    }
}

/// Reads the text that the model wrote.
async fn generate(mut response: Response) -> Result<Written, ExchangeFailure> {
    let mime = response
        .headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "application/json" => {
            let mut bytes = Vec::new();
            while let Some(part) = response.read().await? {
                bytes.extend(part);
            }
            completion(&bytes)
        }
        "text/event-stream" => stream(response).await,
        _ => Err(ExchangeFailure::DecodeError),
    }
}

/// The parts of a streamed completion, each a server-sent event.
#[derive(Default)]
struct Stream {
    /// The data lines of the current event.
    data: String,
    text: Vec<u8>,
    done: bool,
    received: bool,
    end: End,
}

impl Stream {
    async fn line(&mut self, response: &mut Response, line: &[u8]) -> Result<(), ExchangeFailure> {
        let line = std::str::from_utf8(line)
            .map_err(|_| ExchangeFailure::DecodeError)?
            .trim_end_matches('\r');
        if line.is_empty() {
            if !self.data.is_empty() {
                let data = std::mem::take(&mut self.data);
                self.event(response, &data).await?;
            }
        } else if let Some(data) = line.strip_prefix("data:") {
            if !self.data.is_empty() {
                self.data.push('\n');
            }
            self.data.push_str(data.strip_prefix(' ').unwrap_or(data));
        } else if line.strip_prefix("event:").map(str::trim) == Some("error")
            || ![":", "id:", "event:", "retry:"]
                .iter()
                .any(|field| line.starts_with(field))
        {
            return Err(ExchangeFailure::DecodeError);
        }
        Ok(())
    }

    async fn event(&mut self, response: &mut Response, data: &str) -> Result<(), ExchangeFailure> {
        if self.done {
            return Err(ExchangeFailure::DecodeError);
        }
        if data.trim() == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let event: Value = serde_json::from_str(data).map_err(|_| ExchangeFailure::DecodeError)?;
        if !event["error"].is_null() || !event["choices"].is_array() {
            return Err(ExchangeFailure::DecodeError);
        }
        if let Some(end) = end(&event["choices"][0]) {
            self.end = end;
        }
        if let Some(part) = event["choices"][0]["delta"]["content"].as_str() {
            self.received = true;
            response.publish(&mut self.text, part.as_bytes()).await?;
        }
        Ok(())
    }
}

async fn stream(mut response: Response) -> Result<Written, ExchangeFailure> {
    let mut stream = Stream::default();
    let mut pending = Vec::new();
    while let Some(part) = response.read().await? {
        for piece in part.split_inclusive(|b| *b == b'\n') {
            if let Some(tail) = piece.strip_suffix(b"\n") {
                pending.extend_from_slice(tail);
                stream.line(&mut response, &pending).await?;
                pending.clear();
            } else {
                pending.extend_from_slice(piece);
            }
        }
    }
    stream.line(&mut response, &pending).await?;
    stream.line(&mut response, b"").await?;
    if !stream.received && stream.end != End::Filter {
        return Err(ExchangeFailure::DecodeError);
    }
    response.flush(&stream.text).await?;
    let text = String::from_utf8(stream.text).map_err(|_| ExchangeFailure::DecodeError)?;
    Ok(Written {
        text,
        end: stream.end,
    })
}
