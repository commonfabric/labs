//! Recorded traffic: one request to a model service and its response, in a
//! form a test replays (HTEST-14, HTEST-16, T-HTEST-6).
//!
//! A recording holds what the adapter was asked to send, the request it
//! wrote, the response the service returned, and what the adapter read from
//! it. It holds no credential: a [`Tap`] is never shown a header that
//! carries one. Identifiers and times are left out of a recording before it
//! is kept, so two recordings of one exchange are the same file.

use std::collections::BTreeMap;

use harness_loop::{
    ContextCall, ContextItem, GatewayFailure, ModelResponse, OfferedTool, RequestedCall,
};
use harness_records::{
    Attribution, CallId, CostGap, ModelChoice, PromptRole, ShownOutcome, TokenCounts, ToolName,
    WireFormat,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    config::Format,
    gateways::ModelGateways,
    repeat::Guard,
    secret::{Redactor, Secret},
};

/// One request an adapter sent and the response it got, as a [`Tap`] sees
/// them.
///
/// The secrets of the attempt are removed from every part of it, because a
/// gateway may repeat the credential it was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exchange {
    /// The path the request was sent to, under the gateway's address.
    pub path: String,
    /// The request's headers, without those that carry a credential.
    pub request_headers: Vec<(String, String)>,
    /// The request's body.
    pub request_body: Vec<u8>,
    /// The response's status, where one arrived.
    pub status: Option<u16>,
    /// The response's headers that say how its body is read and when the
    /// request may be sent again.
    pub response_headers: Vec<(String, String)>,
    /// The response's body, as far as it arrived.
    pub response_body: Vec<u8>,
    /// Whether the gateway read the body as events, even without a media type.
    pub(crate) streamed: bool,
    /// Whether the response repeated a secret of the attempt, which was
    /// removed here. What the adapter read from it may still hold one.
    pub repeats_secret: bool,
    /// The secrets that were removed, which a recording of the exchange is
    /// checked against.
    pub(crate) secrets: Redactor,
}

impl Exchange {
    /// Removes the secrets of the attempt from everything a tap is shown.
    pub(crate) fn redact(&mut self, redactor: &Redactor) {
        self.secrets = redactor.clone();
        self.path = redactor.redact(&self.path);
        for (_, value) in &mut self.request_headers {
            *value = redactor.redact(value);
        }
        self.request_body = redactor.redact_body(&self.request_body);
        for (_, value) in &mut self.response_headers {
            let redacted = redactor.redact(value);
            self.repeats_secret |= redacted != *value;
            *value = redacted;
        }
        let redacted = redactor.redact_body(&self.response_body);
        self.repeats_secret |= redacted != self.response_body;
        self.response_body = redacted;
    }
}

/// Receives each exchange of the gateways it is given to. The tool that
/// records traffic is one.
pub trait Tap: Send + Sync {
    /// One exchange, after its response was read or failed.
    fn exchange(&self, exchange: &Exchange);
}

/// The response headers a tap is shown.
pub(crate) const SHOWN_RESPONSE_HEADERS: [&str; 3] =
    ["content-type", "retry-after", "retry-after-ms"];

/// Where a recording comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Origin {
    /// The response was received from a model service.
    Recorded,
    /// The response was written by hand, from the source the recording
    /// names.
    Constructed,
}

/// One item of a recorded request's context.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum RecordedItem {
    /// A part of a prompt that is text.
    Prompt {
        /// The part's role.
        role: PromptRole,
        /// The part's text.
        text: String,
    },
    /// A response of the model.
    Model {
        /// The text the model wrote.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// The calls the model requested.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        calls: Vec<RecordedCall>,
        /// What the adapter returned with the response for the next
        /// request.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        continuation: Option<Value>,
    },
    /// The outcome of a call.
    Outcome {
        /// The call's identifier.
        call: String,
        /// The tool's name.
        tool: String,
        /// The outcome, as the model is shown it.
        outcome: ShownOutcome,
    },
    /// A summary that replaced the earlier conversation.
    Summary {
        /// The summary.
        text: String,
    },
}

/// One call of a recorded response.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedCall {
    /// The identifier the harness gave the call. A response's own calls
    /// have none yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<String>,
    /// The tool's name.
    pub tool: String,
    /// The call's input.
    pub input: Value,
}

/// One tool a recorded request offers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedTool {
    /// The tool's name.
    pub name: String,
    /// The tool's description.
    pub description: String,
    /// The schema of the tool's input.
    pub input_schema: Value,
}

/// What the adapter was asked to send.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedRequest {
    /// The session's identifier.
    pub session: String,
    /// Whether the request asks for a summary and not for a step.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub summary: bool,
    /// The model, its controls, and the native tools turned on.
    pub model: ModelChoice,
    /// The instructions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// The tools offered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<RecordedTool>,
    /// The context.
    pub context: Vec<RecordedItem>,
    /// The session's attribution.
    #[serde(default)]
    pub attribution: Attribution,
}

/// The response of a recorded exchange.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedResponse {
    /// The status.
    pub status: u16,
    /// The headers a tap is shown.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// The body, where it is one JSON value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json: Option<Value>,
    /// The body, where it is a stream: the data of each event, as JSON or
    /// as the text it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events: Option<Vec<Value>>,
    /// The body, where it is neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// What the adapter read from a recorded response.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expected {
    /// The text the model wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The calls the model requested.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<RecordedCall>,
    /// The parts of the text, in the order followers received them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    /// The counters the response reported. A counter it did not report is
    /// absent here and is absent from the record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<TokenCounts>,
    /// The cost the response reported, in US dollars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_cost: Option<f64>,
    /// The cost estimated from the price table of the recording's entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_cost: Option<f64>,
    /// Why no cost was estimated, where the recording's entry has a price
    /// table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_gap: Option<CostGap>,
    /// The model the response says the service used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// What a search the service ran returned as evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_evidence: Option<Value>,
    /// The tokens the context held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// Whether the adapter returned data for the next request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub continuation: bool,
    /// The failure, where the attempt failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ExpectedFailure>,
}

/// The failure of a recorded attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedFailure {
    /// The failure's class.
    pub class: String,
    /// Whether the request may be sent again.
    pub retried: bool,
    /// The wait before it is sent again, in milliseconds: the wait the
    /// service stated, or the entry's own delay for the attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
}

/// One recorded exchange.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recording {
    /// What the recording shows, in a sentence.
    pub about: String,
    /// Whether the response was received from a model service.
    pub origin: Origin,
    /// Where the response comes from: the test or the document a
    /// constructed one was taken from, or the service and the date of a
    /// recorded one.
    pub source: String,
    /// The wire format.
    pub format: WireFormat,
    /// Members of the gateway's entry that differ from the replay's own,
    /// such as `stream` or the model's `compaction`.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub entry: Value,
    /// What the adapter was asked to send.
    pub request: RecordedRequest,
    /// The path the request was sent to.
    pub path: String,
    /// The body of the request the adapter wrote.
    pub sent: Value,
    /// The response.
    pub response: RecordedResponse,
    /// What the adapter read.
    pub expect: Expected,
}

impl RecordedRequest {
    /// The tools the request offers, as the loop passes them.
    pub fn tools(&self) -> Result<Vec<OfferedTool>, String> {
        self.tools
            .iter()
            .map(|tool| {
                Ok(OfferedTool {
                    name: ToolName::new(tool.name.clone())
                        .map_err(|_| format!("`{}` is not the name of a tool", tool.name))?,
                    description: tool.description.clone(),
                    input_schema: tool.input_schema.clone(),
                })
            })
            .collect()
    }

    /// The context of the request, as the loop passes it. A call with no
    /// identifier gets one from its place in the context.
    pub fn context(&self) -> Vec<ContextItem> {
        let mut made = 0;
        self.context
            .iter()
            .map(|item| match item {
                RecordedItem::Prompt { role, text } => ContextItem::Prompt {
                    role: *role,
                    text: text.clone(),
                    attachments: Vec::new(),
                },
                RecordedItem::Model {
                    text,
                    calls,
                    continuation,
                } => ContextItem::Model {
                    text: text.clone(),
                    calls: calls
                        .iter()
                        .map(|call| {
                            made += 1;
                            let id = call.call.clone().unwrap_or_else(|| format!("call-{made}"));
                            ContextCall {
                                call: CallId::from(id),
                                tool: call.tool.clone(),
                                input: call.input.clone(),
                            }
                        })
                        .collect(),
                    continuation: continuation.clone(),
                },
                RecordedItem::Outcome {
                    call,
                    tool,
                    outcome,
                } => ContextItem::Outcome {
                    call: CallId::from(call.as_str()),
                    tool: tool.clone(),
                    outcome: outcome.clone(),
                },
                RecordedItem::Summary { text } => ContextItem::Summary { text: text.clone() },
            })
            .collect()
    }
}

/// The context a recording is made from, checked before its request is
/// sent.
pub struct Recorder {
    recording: Recording,
    secrets: Vec<Secret>,
}

/// Refuses a recording that holds a secret, of any length and in any part.
fn without_secrets(
    recording: &Recording,
    secrets: impl IntoIterator<Item = Secret>,
) -> Result<(), String> {
    let written = serde_json::to_value(recording).map_err(|error| error.to_string())?;
    if Guard::of_any_length(secrets).holds_value(&written) {
        return Err("the recording would hold the credential, so it is not made".into());
    }
    Ok(())
}

impl Recorder {
    /// Prepares a recording of the request that `request` holds, to be sent
    /// to its gateway among `gateways` with the credential of `owner`.
    /// `source` names the service and the date. The recording's entry is
    /// taken from the configuration, so a replay reads the response as it
    /// was read here. A request that holds the credential is refused. The
    /// error says what cannot be used.
    pub fn new(
        mut request: Recording,
        gateways: &ModelGateways,
        owner: Option<&str>,
        source: &str,
    ) -> Result<Self, String> {
        if source.trim().is_empty() {
            return Err("the source of the recording is empty".into());
        }
        let model = &request.request.model;
        let Some(entry) = gateways.configured(&model.gateway) else {
            return Err(format!(
                "the configuration names no gateway `{}`",
                model.gateway
            ));
        };
        if entry.format != request.format {
            return Err(format!(
                "the recording is of the format `{}` and the gateway `{}` speaks `{}`",
                request.format.name(),
                model.gateway,
                entry.format.name()
            ));
        }
        let Some(of_model) = entry.models.get(&model.model) else {
            return Err(format!(
                "the gateway `{}` has no model `{}`",
                model.gateway, model.model
            ));
        };
        request.request.tools()?;
        let written = |value| serde_json::to_value(value).map_err(|error| error.to_string());
        let whole = written(entry)?;
        let mut kept = Map::new();
        // What of an entry decides the request the adapter writes and what
        // it reads. The address, the credential, and the label of the
        // service do not, and name the deployment.
        for name in ["stream", "prices", "cache_counters", "bounds"] {
            if let Some(value) = whole.get(name) {
                kept.insert(name.into(), value.clone());
            }
        }
        let mut models = Map::new();
        models.insert(
            model.model.clone(),
            serde_json::to_value(of_model).map_err(|error| error.to_string())?,
        );
        kept.insert("models".into(), models.into());
        request.entry = kept.into();
        request.origin = Origin::Recorded;
        request.source = source.to_owned();
        // What the file held of an earlier exchange is replaced.
        request.sent = Value::Null;
        request.response = RecordedResponse::default();
        request.expect = Expected::default();
        let secrets = gateways
            .secrets(&request.request.model.gateway, owner)
            .map_err(|fault| fault.message)?;
        without_secrets(&request, secrets.iter().cloned())?;
        Ok(Self {
            recording: request,
            secrets,
        })
    }

    /// What the adapter is to be asked to send.
    pub fn request(&self) -> &RecordedRequest {
        &self.recording.request
    }

    /// The recording of an exchange, with what the adapter read from it.
    /// An exchange with no response is none, and neither is one whose
    /// response repeated the credential: what the adapter read holds what
    /// the exchange no longer does. The whole recording is checked once
    /// more, against the credential the request was sent with too, which a
    /// renewal may have replaced.
    pub fn finish(
        mut self,
        exchange: &Exchange,
        result: &Result<ModelResponse, GatewayFailure>,
        parts: &[String],
    ) -> Result<Recording, String> {
        if exchange.status.is_none() {
            return Err("the gateway returned no response".into());
        }
        if exchange.repeats_secret {
            return Err("the gateway's response repeats the credential it was sent".into());
        }
        self.recording.path.clone_from(&exchange.path);
        self.recording.sent = serde_json::from_slice(&exchange.request_body)
            .map_err(|_| "the request holds the credential, so it cannot be kept")?;
        self.recording.response = RecordedResponse::of(exchange)?;
        self.recording.expect = Expected::of(result, parts);
        without_secrets(
            &self.recording,
            self.secrets.into_iter().chain(exchange.secrets.secrets()),
        )?;
        Ok(self.recording)
    }
}

impl Expected {
    /// What an attempt returned, and the parts its followers received, in
    /// the form a recording keeps.
    pub fn of(result: &Result<ModelResponse, GatewayFailure>, parts: &[String]) -> Self {
        let usage = match result {
            Ok(response) => response.usage.as_ref(),
            Err(failure) => failure.usage.as_deref(),
        };
        let mut expected = Self {
            parts: parts.to_vec(),
            tokens: usage.map(|usage| usage.tokens.clone()),
            reported_cost: usage
                .and_then(|usage| usage.reported_cost.as_ref())
                .map(|cost| cost.amount),
            estimated_cost: usage
                .and_then(|usage| usage.estimated_cost.as_ref())
                .map(|cost| cost.amount),
            estimate_gap: usage.and_then(|usage| usage.estimate_gap),
            ..Self::default()
        };
        match result {
            Ok(response) => {
                expected.text.clone_from(&response.text);
                expected.calls = response.calls.iter().map(RecordedCall::of).collect();
                expected.context_tokens = response.context_tokens;
                expected.model.clone_from(&response.model);
                expected
                    .native_evidence
                    .clone_from(&response.native_evidence);
                expected.continuation = response.continuation.is_some();
            }
            Err(failure) => {
                expected.failure = Some(ExpectedFailure {
                    class: failure.class.as_str().to_owned(),
                    retried: failure.retry_after_ms.is_some(),
                    retry_after_ms: failure.retry_after_ms,
                });
            }
        }
        expected
    }
}

impl RecordedCall {
    fn of(call: &RequestedCall) -> Self {
        Self {
            call: None,
            tool: call.tool.clone(),
            input: call.input.clone(),
        }
    }
}

/// The members of a body whose values are identifiers or times: they
/// differ between two recordings of one exchange and say nothing of what
/// the adapter read (HTEST-16).
const VOLATILE: [&str; 7] = [
    "created",
    "created_at",
    "completed_at",
    "system_fingerprint",
    "service_tier",
    "sequence_number",
    "obfuscation",
];

/// Whether a string is an identifier a service assigned that no later
/// request names: a response's, a message's, or a completion's. The
/// identifier of a call or of a reasoning item is kept, because a later
/// request sends it back.
fn assigned(name: &str, text: &str) -> bool {
    matches!(name, "id" | "item_id" | "response_id")
        && ["resp", "msg_", "chatcmpl", "req_"]
            .iter()
            .any(|prefix| text.starts_with(prefix))
}

/// Leaves the identifiers and times out of a recorded body.
pub fn scrub(value: &mut Value) {
    match value {
        Value::Object(members) => {
            members.retain(|name, member| {
                !VOLATILE.contains(&name.as_str())
                    && !member.as_str().is_some_and(|text| assigned(name, text))
            });
            members.values_mut().for_each(scrub);
        }
        Value::Array(items) => items.iter_mut().for_each(scrub),
        _ => {}
    }
}

impl RecordedResponse {
    /// Reads the response of an exchange into the form a recording keeps,
    /// with identifiers and times left out. An exchange with no status has
    /// no response.
    pub fn of(exchange: &Exchange) -> Result<Self, String> {
        let status = exchange.status.ok_or("the gateway returned no response")?;
        let headers: BTreeMap<String, String> = exchange.response_headers.iter().cloned().collect();
        let mut response = Self {
            status,
            headers,
            json: None,
            events: None,
            text: None,
        };
        if exchange.streamed {
            let mut events = crate::sse::Events::default();
            events.push(&exchange.response_body);
            let mut read = Vec::new();
            while let Some(data) = events.next() {
                read.push(match serde_json::from_str::<Value>(&data) {
                    Ok(mut event) => {
                        scrub(&mut event);
                        event
                    }
                    Err(_) => Value::String(data),
                });
            }
            response.events = Some(read);
        } else if let Ok(mut body) = serde_json::from_slice::<Value>(&exchange.response_body) {
            scrub(&mut body);
            response.json = Some(body);
        } else {
            response.text = Some(String::from_utf8_lossy(&exchange.response_body).into_owned());
        }
        Ok(response)
    }

    /// The content type and the bytes of the response's body, for a replay.
    pub fn body(&self) -> (String, Vec<u8>) {
        let stated = self.headers.get("content-type").cloned();
        if let Some(events) = &self.events {
            let mut body = String::new();
            for event in events {
                let data = match event {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                if let Some(kind) = event.get("type").and_then(Value::as_str) {
                    body.push_str(&format!("event: {kind}\n"));
                }
                body.push_str(&format!("data: {data}\n\n"));
            }
            return (
                stated.unwrap_or_else(|| "text/event-stream".into()),
                body.into_bytes(),
            );
        }
        if let Some(json) = &self.json {
            return (
                stated.unwrap_or_else(|| "application/json".into()),
                json.to_string().into_bytes(),
            );
        }
        (
            stated.unwrap_or_else(|| "text/plain".into()),
            self.text.clone().unwrap_or_default().into_bytes(),
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use std::sync::Arc;

    use crate::{CredentialFile, Environment};

    use super::*;

    #[test]
    fn identifiers_and_times_are_left_out_and_the_identifier_of_a_call_is_kept() {
        let mut body = json!({
            "id": "resp_0a1b", "created_at": 1765000000, "status": "completed",
            "output": [
                { "type": "message", "id": "msg_9f", "content": [] },
                { "type": "function_call", "id": "fc_12", "call_id": "call_ab", "name": "read" },
            ],
            "usage": { "input_tokens": 3 },
        });
        scrub(&mut body);
        assert_eq!(
            body,
            json!({
                "status": "completed",
                "output": [
                    { "type": "message", "content": [] },
                    { "type": "function_call", "id": "fc_12", "call_id": "call_ab", "name": "read" },
                ],
                "usage": { "input_tokens": 3 },
            })
        );
    }

    #[test]
    fn a_streamed_response_is_kept_as_its_events_and_written_back_as_a_stream() {
        let exchange = Exchange {
            path: "/v1/chat/completions".into(),
            request_headers: Vec::new(),
            request_body: Vec::new(),
            status: Some(200),
            response_headers: vec![("content-type".into(), "text/event-stream".into())],
            response_body:
                b"data: {\"id\":\"chatcmpl-1\",\"created\":5,\"choices\":[]}\n\ndata: [DONE]\n\n"
                    .to_vec(),
            streamed: true,
            repeats_secret: false,
            secrets: Redactor::default(),
        };
        let response = RecordedResponse::of(&exchange).unwrap();
        assert_eq!(
            response.events,
            Some(vec![json!({ "choices": [] }), json!("[DONE]")])
        );
        let (kind, body) = response.body();
        assert_eq!(kind, "text/event-stream");
        assert_eq!(
            String::from_utf8(body).unwrap(),
            "data: {\"choices\":[]}\n\ndata: [DONE]\n\n"
        );
    }

    #[test]
    fn a_response_that_is_not_json_is_kept_as_text() {
        let exchange = Exchange {
            path: "/v1/responses".into(),
            request_headers: Vec::new(),
            request_body: Vec::new(),
            status: Some(502),
            response_headers: vec![("content-type".into(), "text/html".into())],
            response_body: b"<html>bad gateway</html>".to_vec(),
            streamed: false,
            repeats_secret: false,
            secrets: Redactor::default(),
        };
        let response = RecordedResponse::of(&exchange).unwrap();
        assert_eq!(response.text.as_deref(), Some("<html>bad gateway</html>"));
        assert_eq!(response.body().0, "text/html");
    }

    const KEY: &str = "made-up/key";

    struct Keyed;

    impl Environment for Keyed {
        fn variable(&self, _: &str) -> Option<String> {
            Some(KEY.into())
        }

        fn now_ms(&self) -> u64 {
            0
        }
    }

    fn prepared(change: Value, source: &str) -> Result<Recorder, String> {
        prepared_for(change, source, json!({}))
    }

    /// A recorder of a request with the members of `request` changed.
    fn prepared_for(change: Value, source: &str, request: Value) -> Result<Recorder, String> {
        let mut entry = json!({
            "adapter": "openai-compatible", "format": "responses",
            "address": "https://gateway.example", "stream": false,
            "service": { "confidentiality": [], "integrity": [] },
            "credential": { "kind": "api-key", "variable": "MODEL_KEY" },
            "models": { "example-large": { "compaction": true }, "example-small": {} },
            "bounds": { "retry_delay_ms": 7 },
        });
        for (name, value) in change.as_object().unwrap() {
            entry[name] = value.clone();
        }
        let configuration =
            serde_json::from_value(json!({ "gateways": { "main": entry } })).unwrap();
        let gateways = ModelGateways::new(
            &configuration,
            CredentialFile::new("no-directory/credentials.json"),
            Arc::new(Keyed),
        )
        .unwrap();
        let mut whole = json!({
            "about": "A message.", "origin": "constructed", "source": "a test",
            "format": "responses", "entry": { "stream": true },
            "request": { "session": "s", "context": [],
                "model": { "gateway": "main", "model": "example-large" } },
            "path": "/v1/responses", "sent": null, "response": { "status": 200 }, "expect": {},
        });
        for (name, value) in request.as_object().unwrap() {
            if name == "about" {
                whole[name] = value.clone();
            } else {
                whole["request"][name] = value.clone();
            }
        }
        Recorder::new(
            serde_json::from_value(whole).unwrap(),
            &gateways,
            None,
            source,
        )
    }

    #[test]
    fn a_recordings_entry_is_the_one_its_request_is_sent_with() {
        let recorder = prepared(json!({}), "a gateway, 2026-12-15").unwrap();
        let entry = &recorder.recording.entry;
        assert_eq!(entry["stream"], false);
        assert_eq!(entry["bounds"]["retry_delay_ms"], 7);
        assert_eq!(
            entry["models"],
            json!({ "example-large": { "compaction": true } })
        );
        assert_eq!(entry.get("address"), None);
        assert_eq!(entry.get("credential"), None);
        assert_eq!(recorder.recording.origin, Origin::Recorded);
        assert_eq!(recorder.recording.source, "a gateway, 2026-12-15");
    }

    #[test]
    fn a_recording_that_cannot_be_made_is_refused_before_its_request() {
        let refused = |change: Value, source: &str| prepared(change, source).err().unwrap();
        assert!(refused(json!({}), " ").contains("source"));
        assert!(
            refused(
                json!({ "format": "chat-completions", "models": { "example-large": {} } }),
                "x"
            )
            .contains("chat-completions")
        );
        assert!(refused(json!({ "models": {} }), "x").contains("example-large"));
    }

    #[test]
    fn a_request_that_holds_the_credential_is_refused_before_it_is_sent() {
        let said = format!("Why is {KEY} refused?");
        let escaped = format!("{{\"key\":\"{}", KEY.replace('/', "\\/"));
        for request in [
            json!({ "context": [{ "kind": "prompt", "role": "direct-command", "text": said }] }),
            json!({ "context": [{ "kind": "model",
                "calls": [{ "tool": "fetch", "input": escaped }] }] }),
            json!({ "context": [{ "kind": "model",
                "calls": [{ "tool": "fetch", "input": { KEY: 1 } }] }] }),
            json!({ "instructions": said }),
            json!({ "session": KEY }),
            json!({ "tools": [{ "name": "fetch", "description": said, "input_schema": {} }] }),
            json!({ "about": said }),
        ] {
            let problem = prepared_for(json!({}), "x", request.clone())
                .err()
                .unwrap_or_else(|| panic!("{request}"));
            assert!(problem.contains("credential"), "{problem}");
            assert!(!problem.contains(KEY));
        }
        assert!(prepared(json!({}), KEY).is_err());
        // With no credential there is nothing to find.
        let none = json!({ "credential": { "kind": "none" } });
        let request = json!({ "instructions": said });
        assert!(prepared_for(none, "x", request).is_ok());
    }

    #[test]
    fn an_exchange_without_a_response_or_with_the_credential_is_no_recording() {
        let exchange = Exchange {
            path: "/v1/responses".into(),
            request_headers: Vec::new(),
            request_body: b"{}".to_vec(),
            status: Some(200),
            response_headers: Vec::new(),
            response_body: b"{}".to_vec(),
            streamed: false,
            repeats_secret: false,
            secrets: Redactor::default(),
        };
        let result = Ok(ModelResponse::default());
        let finish = |exchange: &Exchange| {
            prepared(json!({}), "x")
                .unwrap()
                .finish(exchange, &result, &[])
        };
        assert_eq!(finish(&exchange).unwrap().response.status, 200);
        let silent = Exchange {
            status: None,
            ..exchange.clone()
        };
        assert!(finish(&silent).unwrap_err().contains("no response"));
        let repeating = Exchange {
            repeats_secret: true,
            ..exchange.clone()
        };
        assert!(finish(&repeating).unwrap_err().contains("credential"));
        // The whole recording is checked again, against the credential it
        // was prepared with and the one the request was sent with.
        let holding = Exchange {
            response_body: format!("{{\"a\":\"{KEY}\"}}").into_bytes(),
            ..exchange.clone()
        };
        assert!(finish(&holding).unwrap_err().contains("credential"));
        let renewed = Exchange {
            request_body: b"{\"a\":\"renewed\"}".to_vec(),
            secrets: Redactor::new([Secret::new("renewed")]),
            ..exchange
        };
        assert!(finish(&renewed).unwrap_err().contains("credential"));
    }
}
