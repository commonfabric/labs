//! JSON model requests to one configured POST endpoint. A settled response is
//! a compact JSON object. A stream settles to an object with a single text field.

use std::{collections::BTreeSet, sync::Arc};

use axum::http::{Request, header::CONTENT_TYPE};
use commonfabric_core_exec::outbox::{Failure, SinkId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    Connector, Delivery, Reply,
    http::{Endpoint, ExchangeFailure, HttpConfig, Response},
};

/// A text turn in a model dialog.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub content: String,
    pub role: String,
}

/// Serialize with compact serde_json. Supply either a prompt or a dialog.
/// The optional schema describes a structured output.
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

/// A provider endpoint and its host-authorized model names.
pub struct ModelConnector {
    endpoint: Arc<Endpoint>,
    default: String,
    allowed: BTreeSet<String>,
}

impl ModelConnector {
    /// The default must be a member of the allowed set.
    pub fn new(
        config: HttpConfig,
        default: String,
        allowed: BTreeSet<String>,
    ) -> Result<Self, Failure> {
        if !allowed.contains(&default)
            || allowed.iter().any(|s| s.trim().is_empty())
            || config.headers.contains_key(CONTENT_TYPE)
        {
            return Err(Failure::Destination);
        }
        Ok(Self {
            endpoint: Endpoint::new(config)?,
            default,
            allowed,
        })
    }

    fn parse(&self, bytes: &[u8]) -> Option<ModelRequest> {
        let mut input: ModelRequest = serde_json::from_slice(bytes).ok()?;
        if input.prompt.is_some() != input.messages.is_empty() {
            return None;
        }
        let name = input.model.get_or_insert_with(|| self.default.clone());
        self.allowed.contains(name).then_some(input)
    }
}

impl Connector for ModelConnector {
    fn sink_id(&self) -> SinkId {
        self.endpoint.config.sink_id
    }

    fn accepts(&self, bytes: &[u8]) -> bool {
        self.parse(bytes).is_some()
    }

    fn send(&mut self, delivery: Delivery<'_>) -> Reply {
        let request = self.parse(delivery.bytes).and_then(|input| {
            Request::post(self.endpoint.config.url.path())
                .header(CONTENT_TYPE, "application/json")
                .body(serde_json::to_vec(&input).ok()?)
                .ok()
        });
        self.endpoint.send(delivery, request, generate)
    }

    fn decodes(&self, bytes: &[u8]) -> bool {
        self.endpoint.valid(bytes) && object(bytes).is_ok_and(|encoded| encoded == bytes)
    }

    fn complete_end_frame(&self) -> bool {
        true
    }
}

fn object(bytes: &[u8]) -> Result<Vec<u8>, ExchangeFailure> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ExchangeFailure::DecodeError)?;
    if !value.is_object() || value.get("error").is_some() {
        return Err(ExchangeFailure::DecodeError);
    }
    serde_json::to_vec(&value).map_err(|_| ExchangeFailure::DecodeError)
}

async fn generate(mut response: Response) -> Result<Vec<u8>, ExchangeFailure> {
    if !response.status.is_success() {
        return Err(ExchangeFailure::Transport);
    }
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
            object(&bytes)
        }
        "text/event-stream" | "application/x-ndjson" | "application/ndjson" => {
            stream(response, mime == "text/event-stream").await
        }
        _ => Err(ExchangeFailure::DecodeError),
    }
}

/// SSE events may span several data lines. Some providers send one bare JSON
/// record per line with the event-stream media type.
#[derive(Default)]
struct Stream {
    data: String,
    text: Vec<u8>,
    done: bool,
    received: bool,
}

impl Stream {
    async fn line(
        &mut self,
        response: &mut Response,
        line: &[u8],
        sse: bool,
    ) -> Result<(), ExchangeFailure> {
        let line = std::str::from_utf8(line)
            .map_err(|_| ExchangeFailure::DecodeError)?
            .trim_end_matches('\r');
        if line.is_empty() {
            if !self.data.is_empty() {
                let data = std::mem::take(&mut self.data);
                self.record(response, &data).await?;
            }
        } else if sse && let Some(data) = line.strip_prefix("data:") {
            if !self.data.is_empty() {
                self.data.push('\n');
            }
            self.data.push_str(data.strip_prefix(' ').unwrap_or(data));
        } else if sse
            && [":", "id:", "event:", "retry:"]
                .iter()
                .any(|p| line.starts_with(p))
        {
            if line
                .strip_prefix("event:")
                .is_some_and(|kind| kind.trim() == "error")
            {
                return Err(ExchangeFailure::DecodeError);
            }
        } else if self.data.is_empty() {
            self.record(response, line).await?;
        } else {
            return Err(ExchangeFailure::DecodeError);
        }
        Ok(())
    }

    async fn record(&mut self, response: &mut Response, data: &str) -> Result<(), ExchangeFailure> {
        if self.done {
            return Err(ExchangeFailure::DecodeError);
        }
        if data.trim() == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let event: Value = serde_json::from_str(data).map_err(|_| ExchangeFailure::DecodeError)?;
        if event.get("error").is_some() || event["type"] == "error" {
            return Err(ExchangeFailure::DecodeError);
        }
        let delta = event["textDelta"]
            .as_str()
            .or_else(|| event["delta"].as_str())
            .or_else(|| event["delta"]["text"].as_str())
            .or_else(|| event["token"].as_str())
            .or_else(|| event["text"].as_str())
            .or_else(|| {
                event
                    .pointer("/choices/0/delta/content")
                    .and_then(Value::as_str)
            });
        if let Some(delta) = delta {
            self.received = true;
            response.publish(&mut self.text, delta.as_bytes()).await?;
        } else if event["type"] != "finish"
            && !event["choices"][0]["delta"]["role"].is_string()
            && !event["choices"][0]["finish_reason"].is_string()
            && !event["usage"].is_object()
            && event["done"] != true
        {
            return Err(ExchangeFailure::DecodeError);
        }
        Ok(())
    }
}

async fn stream(mut response: Response, sse: bool) -> Result<Vec<u8>, ExchangeFailure> {
    let mut stream = Stream::default();
    let mut pending = Vec::new();
    while let Some(part) = response.read().await? {
        for piece in part.split_inclusive(|b| *b == b'\n') {
            if let Some(tail) = piece.strip_suffix(b"\n") {
                pending.extend_from_slice(tail);
                stream.line(&mut response, &pending, sse).await?;
                pending.clear();
            } else {
                pending.extend_from_slice(piece);
            }
        }
    }
    stream.line(&mut response, &pending, sse).await?;
    stream.line(&mut response, b"", sse).await?;
    if !stream.received {
        return Err(ExchangeFailure::DecodeError);
    }
    response.flush(&stream.text).await?;
    let text = String::from_utf8(stream.text).map_err(|_| ExchangeFailure::DecodeError)?;
    serde_json::to_vec(&json!({ "text": text })).map_err(|_| ExchangeFailure::DecodeError)
}
