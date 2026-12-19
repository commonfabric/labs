//! T-HTEST-6: each wire format's adapter against recorded traffic.
//!
//! Each file under `recordings/` holds one request to a model service and
//! its response. The test asks the adapter for the recorded request, serves
//! the recorded response from a loopback address, and checks the request
//! the adapter wrote and the message and usage it read. No model is called
//! (HTEST-14). The crate's README says how a recording is made.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use harness_loop::{Gateways, Purpose};
use harness_model::{
    Format as _, WireFormat,
    recording::{Expected, Origin, Recording},
};
use serde_json::{Value, json};
use support::*;

/// The variable that makes the test rewrite the `sent` and `expect` members
/// of each recording from what the adapter does now. The response of a
/// recording is never rewritten.
const UPDATE: &str = "HARNESS_MODEL_UPDATE_RECORDINGS";

const FORMATS: [WireFormat; 3] = [
    WireFormat::Responses,
    WireFormat::ChatCompletions,
    WireFormat::CodexResponses,
];

fn directory(format: WireFormat) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("recordings")
        .join(format.name())
}

fn recordings(format: WireFormat) -> Vec<(PathBuf, Recording)> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(directory(format))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).unwrap();
            let recording = serde_json::from_str(&text)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            (path, recording)
        })
        .collect()
}

/// Replays one recording and returns the body the adapter wrote and what
/// it read.
async fn replay(recording: &Recording) -> (Value, Expected) {
    let response = recording.response.clone();
    let server = Server::start(move |_, _| {
        let (kind, body) = response.body();
        let mut headers: Vec<(&str, &str)> = response
            .headers
            .iter()
            .filter(|(name, _)| name.as_str() != "content-type")
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        headers.push(("content-type", &kind));
        whole(response.status, &headers, &String::from_utf8(body).unwrap())
    });
    let request = &recording.request;
    let mut change = json!({ "models": { request.model.model.as_str(): {} } });
    for (name, value) in recording.entry.as_object().cloned().unwrap_or_default() {
        change[name] = value;
    }
    let home = tempfile::tempdir().unwrap();
    let tokens = Server::start(|_, _| json_response(200, &tokens("made-up-account", "1", 3600)));
    let gateways = if recording.format == WireFormat::CodexResponses {
        let entry = codex_entry(&server.url(), &tokens.url(), change);
        let gateways = gateways_in(home.path(), entry, keyed());
        sign_in(&gateways, "alice").await;
        gateways
    } else {
        gateways_in(
            home.path(),
            entry(recording.format, &server.url(), change),
            keyed(),
        )
    };
    let gateway = gateways.gateway(&request.model, None).unwrap();
    let ask = Ask {
        session: request.session.as_str().into(),
        purpose: if request.summary {
            Purpose::Summary
        } else {
            Purpose::Step
        },
        model: request.model.clone(),
        instructions: request.instructions.clone(),
        tools: request.tools().unwrap(),
        context: request.context(),
        attribution: request.attribution.clone(),
        ..Ask::default()
    };
    let result = ask.send(&*gateway).await;
    let seen = server.seen();
    assert_eq!(seen.len(), 1, "one attempt is one request");
    assert_eq!(seen[0].target, recording.path);
    (seen[0].json(), Expected::of(&result, &ask.heard.parts()))
}

/// The usage object of a recorded response, as the service wrote it.
fn raw_usage(recording: &Recording) -> Option<Value> {
    let found = |value: &Value| {
        value
            .get("usage")
            .or_else(|| value.pointer("/response/usage"))
            .filter(|usage| usage.is_object())
            .cloned()
    };
    if let Some(body) = &recording.response.json {
        return found(body);
    }
    recording
        .response
        .events
        .iter()
        .flatten()
        .rev()
        .find_map(found)
}

#[tokio::test]
async fn t_htest_6_each_adapter_reads_its_recorded_traffic() {
    let update = std::env::var_os(UPDATE).is_some();
    let mut counts = BTreeMap::new();
    for format in FORMATS {
        for (path, mut recording) in recordings(format) {
            let name = path.display().to_string();
            assert_eq!(recording.format, format, "{name}");
            assert!(
                !recording.about.is_empty() && !recording.source.is_empty(),
                "{name}"
            );
            let (sent, read) = replay(&recording).await;
            if update {
                recording.sent = sent;
                recording.expect = read;
                let mut text = serde_json::to_string_pretty(&recording).unwrap();
                text.push('\n');
                std::fs::write(&path, text).unwrap();
                continue;
            }
            // The request the adapter writes is the recorded request,
            // member for member.
            assert_eq!(sent, recording.sent, "{name}: the request");
            // The message and the usage it reads are the recorded ones.
            assert_eq!(read, recording.expect, "{name}: what the adapter read");

            // The counters are the service's own, each in its own field: a
            // counter the response does not report is absent, and the
            // cached tokens are neither added to nor taken from the input
            // tokens.
            let raw = raw_usage(&recording);
            assert_eq!(raw.is_some(), read.tokens.is_some(), "{name}");
            if let (Some(raw), Some(tokens)) = (raw, &read.tokens) {
                let (input, output, input_details, output_details) = match format {
                    WireFormat::ChatCompletions => (
                        "prompt_tokens",
                        "completion_tokens",
                        "prompt_tokens_details",
                        "completion_tokens_details",
                    ),
                    _ => (
                        "input_tokens",
                        "output_tokens",
                        "input_tokens_details",
                        "output_tokens_details",
                    ),
                };
                let counter = |pointer: String| raw.pointer(&pointer).and_then(Value::as_u64);
                assert_eq!(tokens.input, counter(format!("/{input}")), "{name}");
                assert_eq!(tokens.output, counter(format!("/{output}")), "{name}");
                assert_eq!(
                    tokens.cache_read,
                    counter(format!("/{input_details}/cached_tokens")),
                    "{name}"
                );
                assert_eq!(
                    tokens.cache_write,
                    counter(format!("/{input_details}/cache_write_tokens")),
                    "{name}"
                );
                assert_eq!(
                    tokens.reasoning,
                    counter(format!("/{output_details}/reasoning_tokens")),
                    "{name}"
                );
            }
            let counted = counts.entry((format.name(), recording.origin)).or_insert(0);
            *counted += 1;
        }
    }
    assert!(
        !update,
        "the recordings were rewritten; run the test again without {UPDATE}"
    );
    for format in FORMATS {
        let constructed = counts
            .get(&(format.name(), Origin::Constructed))
            .copied()
            .unwrap_or(0);
        let recorded = counts
            .get(&(format.name(), Origin::Recorded))
            .copied()
            .unwrap_or(0);
        assert!(
            constructed + recorded > 0,
            "{} has no recording",
            format.name()
        );
    }
}

/// Pair the upstream service's events with what a compatible gateway sent
/// on the wire. Both sides are fixtures, so the adapter under test has no
/// hand in translating the service's counters.
async fn paired(native: &str, gateway: &str) -> (Vec<Value>, Expected) {
    let native: Value = serde_json::from_str(native).unwrap();
    let gateway: Recording = serde_json::from_str(gateway).unwrap();
    assert_eq!(native["origin"], "constructed");
    let (_, read) = replay(&gateway).await;
    assert_eq!(read, gateway.expect);
    assert_eq!(read.calls.len(), 1);
    (native["events"].as_array().unwrap().clone(), read)
}

#[tokio::test]
async fn anthropic_cache_counts_are_beside_input_and_the_last_output_count_is_cumulative() {
    let (events, read) = paired(
        include_str!("../recordings/anthropic-messages/streamed-tool.json"),
        include_str!("../recordings/chat-completions/anthropic-messages.json"),
    )
    .await;
    let start = &events[0]["message"]["usage"];
    let last = events
        .iter()
        .rev()
        .find(|e| e["type"] == "message_delta")
        .unwrap();
    let counts = read.tokens.unwrap();
    assert_eq!(counts.input, start["input_tokens"].as_u64());
    assert_eq!(counts.cache_read, start["cache_read_input_tokens"].as_u64());
    assert_eq!(
        counts.cache_write,
        start["cache_creation_input_tokens"].as_u64()
    );
    assert_eq!(counts.output, last["usage"]["output_tokens"].as_u64());
    // Thinking is part of output. The stream gives no separate count.
    assert_eq!(counts.reasoning, None);
    assert_eq!(read.context_tokens, Some(3172));

    let deltas = |field: &str| {
        events
            .iter()
            .filter_map(|event| event["delta"][field].as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(read.parts, deltas("text"));
    let name = events
        .iter()
        .find_map(|event| event["content_block"]["name"].as_str())
        .unwrap();
    assert_eq!(read.calls[0].tool, name);
    let input: Value = serde_json::from_str(&deltas("partial_json").concat()).unwrap();
    assert_eq!(read.calls[0].input, input);
}

#[tokio::test]
async fn gemini_cached_tokens_are_in_the_prompt_and_thoughts_are_separate_from_candidates() {
    let (events, read) = paired(
        include_str!("../recordings/gemini-generate-content/streamed-tool.json"),
        include_str!("../recordings/responses/gemini-generate-content.json"),
    )
    .await;
    let usage = &events.last().unwrap()["usageMetadata"];
    let counts = read.tokens.unwrap();
    assert_eq!(counts.input, usage["promptTokenCount"].as_u64());
    assert_eq!(counts.cache_read, usage["cachedContentTokenCount"].as_u64());
    assert_eq!(counts.cache_write, None);
    assert_eq!(counts.output, usage["candidatesTokenCount"].as_u64());
    assert_eq!(counts.reasoning, usage["thoughtsTokenCount"].as_u64());
    assert_eq!(read.context_tokens, usage["totalTokenCount"].as_u64());

    let parts: Vec<_> = events
        .iter()
        .flat_map(|event| {
            event["candidates"][0]["content"]["parts"]
                .as_array()
                .unwrap()
        })
        .collect();
    assert_eq!(
        read.parts,
        parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
    );
    let call = parts
        .iter()
        .find_map(|part| part.get("functionCall"))
        .unwrap();
    assert_eq!(read.calls[0].tool, call["name"]);
    assert_eq!(read.calls[0].input, call["args"]);
}
