//! The failures of an attempt: which may be sent again, which fail at
//! once, and that none of them holds a credential (AGENT-17, AGENT-18,
//! AGENT-22, RUN-21).

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::time::Duration;

use harness_kit::{
    gateway::{Gateway as Kit, RawReply, Respond, Script, StatusReply, Step},
    names::NameTable,
    wire::{ModelReply, WireFormat as KitFormat},
};
use harness_loop::GatewayFailure;
use harness_model::WireFormat;
use harness_records::Class;
use serde_json::{Value, json};
use support::*;

const FORMATS: [WireFormat; 2] = [WireFormat::Responses, WireFormat::ChatCompletions];

fn kit_format(format: WireFormat) -> KitFormat {
    match format {
        WireFormat::Responses => KitFormat::Responses,
        WireFormat::ChatCompletions => KitFormat::ChatCompletions,
        WireFormat::CodexResponses => KitFormat::CodexResponses,
    }
}

fn scripted(format: WireFormat, replies: Vec<(Respond, bool)>) -> Kit {
    let steps = replies
        .into_iter()
        .map(|(respond, hold)| Step {
            format: None,
            capture: Vec::new(),
            hold,
            respond,
        })
        .collect();
    let script = Script {
        format: kit_format(format),
        steps,
    };
    Kit::start(script, NameTable::same()).unwrap()
}

fn sse(events: &[Value]) -> Respond {
    Respond::Raw(stream_prefix(events))
}

fn stream_prefix(events: &[Value]) -> RawReply {
    let body: String = events
        .iter()
        .map(|event| match event {
            Value::String(text) => format!("data: {text}\n\n"),
            other => format!("data: {other}\n\n"),
        })
        .collect();
    RawReply {
        status: 200,
        content_type: "text/event-stream".into(),
        body,
    }
}

/// Checks what every failure of a gateway has: its class, and
/// nothing of the credential in any of its text.
fn checked(failure: GatewayFailure) -> GatewayFailure {
    // A refused credential has a class of its own, and it alone.
    let refused = failure.message == "The model gateway refused the credential.";
    let class = if refused {
        Class::new(harness_model::CREDENTIAL_REFUSED).unwrap()
    } else {
        Class::gateway()
    };
    assert_eq!(failure.class, class, "{failure:?}");
    assert!(!failure_text(&failure).contains(KEY), "{failure:?}");
    failure
}

/// An event of a stream of `format` that holds text of the model and is
/// not the stream's last.
fn delta_event(format: WireFormat) -> Value {
    match format {
        WireFormat::ChatCompletions => {
            json!({ "choices": [{ "index": 0, "delta": { "content": "Wor" } }] })
        }
        _ => json!({ "type": "response.output_text.delta", "output_index": 0, "delta": "Wor" }),
    }
}

#[tokio::test]
async fn a_status_of_408_429_or_500_and_above_may_be_sent_again_and_any_other_fails_at_once() {
    let retried = [408, 429, 500, 502, 503, 504, 529];
    let at_once = [400, 401, 402, 403, 404, 409, 413, 422];
    for format in FORMATS {
        for stream in [false, true] {
            let replies = retried
                .iter()
                .chain(&at_once)
                .map(|code| {
                    let body = json!({ "error": {
                        "type": "invalid_request_error",
                        "message": format!("Refused for the key {KEY}."),
                    } });
                    (Respond::Status(StatusReply { code: *code, body }), false)
                })
                .collect();
            let kit = scripted(format, replies);
            let gateway = select(format, &kit.url(), json!({ "stream": stream }));
            for (number, status) in retried.iter().chain(&at_once).enumerate() {
                let ask = Ask {
                    number: 2,
                    ..Ask::default()
                };
                let failure = checked(ask.send(&*gateway).await.unwrap_err());
                let detail = failure.detail.clone().unwrap();
                assert!(detail.contains(&format!("the status {status}")), "{detail}");
                // What the service stated is the operator's detail, with
                // the credential it repeated removed.
                assert!(
                    detail.contains("Refused for the key [redacted]."),
                    "{detail}"
                );
                assert!(!failure.message.contains("Refused for"), "{failure:?}");
                if retried.contains(status) {
                    // The entry's delay, doubled for the second attempt.
                    assert_eq!(failure.retry_after_ms, Some(20), "{format:?} {status}");
                } else {
                    assert_eq!(failure.retry_after_ms, None, "{format:?} {status}");
                }
                // One attempt is one request.
                assert_eq!(kit.recorded().len(), number + 1);
            }
            assert_eq!(kit.problems(), Vec::<String>::new());
        }
    }
}

#[tokio::test]
async fn the_wait_a_gateway_states_is_the_wait_before_the_next_attempt() {
    let server = Server::start(|number, _| {
        let body = json!({ "error": { "type": "rate_limit_error", "message": "Slow down." } });
        let headers: &[(&str, &str)] = match number {
            0 => &[("retry-after", "7")],
            1 => &[("retry-after-ms", "250")],
            2 => &[
                ("retry-after", "Tue, 15 Dec 2026 10:00:30 GMT"),
                ("date", "Tue, 15 Dec 2026 10:00:00 GMT"),
            ],
            _ => &[("retry-after", "later")],
        };
        let mut headers = headers.to_vec();
        headers.push(("content-type", "application/json"));
        whole(429, &headers, &body.to_string())
    });
    let gateway = select(WireFormat::Responses, &server.url(), json!({}));
    for expected in [7000, 250, 30_000, 10] {
        let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
        assert_eq!(failure.retry_after_ms, Some(expected));
        assert_eq!(
            failure.message,
            "The model gateway returned the status 429."
        );
    }
}

#[tokio::test]
async fn a_token_ceiling_fails_at_once_whatever_wait_it_states() {
    let server = Server::start(|_, _| {
        let body = json!({ "type": "error", "error": {
            "type": "rate_limit_error",
            "code": "token_ceiling",
            "message": "This service has used the AI tokens of this period.",
        } });
        let headers = [
            ("retry-after", "3600"),
            ("content-type", "application/json"),
        ];
        whole(429, &headers, &body.to_string())
    });
    for format in FORMATS {
        let gateway = select(format, &server.url(), json!({}));
        let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
        assert_eq!(failure.retry_after_ms, None, "{format:?}");
        assert_eq!(
            failure.message,
            "The model gateway's token ceiling is reached."
        );
        let detail = failure.detail.unwrap();
        assert!(
            detail.contains("This service has used the AI tokens"),
            "{detail}"
        );
    }
}

#[tokio::test]
async fn a_connection_that_fails_or_is_dropped_may_be_sent_again() {
    for format in FORMATS {
        // The gateway reads the request and closes the connection.
        let kit = scripted(format, vec![(Respond::Drop, false)]);
        let gateway = select(format, &kit.url(), json!({}));
        let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
        assert_eq!(failure.retry_after_ms, Some(10), "{failure:?}");
        assert_eq!(failure.message, "The model gateway could not be reached.");
        assert_eq!(kit.recorded().len(), 1);
    }

    // Nothing listens at the address.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let gateway = select(WireFormat::Responses, &url, json!({}));
    let ask = Ask {
        number: 3,
        ..Ask::default()
    };
    let failure = checked(ask.send(&*gateway).await.unwrap_err());
    assert_eq!(failure.retry_after_ms, Some(40));
    assert_eq!(failure.message, "The model gateway could not be reached.");
}

#[tokio::test]
async fn a_stream_that_ends_before_its_last_event_may_be_sent_again() {
    for format in [
        WireFormat::Responses,
        WireFormat::ChatCompletions,
        WireFormat::CodexResponses,
    ] {
        if format == WireFormat::CodexResponses {
            // The Codex adapter reads its stream with the reader of the
            // Responses format, which the first case covers. Its own
            // failures are in the credential tests.
            continue;
        }
        let delta = delta_event(format);
        // The body ends cleanly after an event that is not the last.
        let kit = scripted(format, vec![(sse(std::slice::from_ref(&delta)), false)]);
        let gateway = select(format, &kit.url(), json!({}));
        let ask = Ask::default();
        let failure = checked(ask.send(&*gateway).await.unwrap_err());
        assert_eq!(failure.retry_after_ms, Some(10), "{format:?}");
        assert_eq!(
            failure.message,
            "The model gateway's response ended before it was complete."
        );
        // What arrived before the end reached the followers, which is why
        // the loop numbers the attempts.
        assert_eq!(ask.heard.parts(), ["Wor"]);

        // The connection closes in the middle of an event.
        let cut = delta.clone();
        let server = Server::start(move |_, _| {
            vec![
                stream_head(),
                event(&cut),
                Act::Write(b"data: {\"type\":\"response.output_te".to_vec()),
            ]
        });
        let gateway = select(format, &server.url(), json!({}));
        let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
        assert_eq!(failure.retry_after_ms, Some(10), "{format:?}");
        assert_eq!(
            failure.detail.as_deref(),
            Some("the stream ended inside an event")
        );
    }
}

#[tokio::test]
async fn agent_23_an_adapter_says_that_a_response_began_where_a_part_of_one_arrived() {
    for format in [WireFormat::Responses, WireFormat::ChatCompletions] {
        let cut = sse(&[delta_event(format)]);
        let overloaded = Respond::Status(StatusReply {
            code: 503,
            body: json!({ "error": { "message": "Too many." } }),
        });
        for (response, begun) in [(Respond::Drop, 0), (overloaded, 0), (cut, 1)] {
            let kit = scripted(format, vec![(response, false)]);
            let gateway = select(format, &kit.url(), json!({}));
            let ask = Ask::default();
            let failure = ask.send(&*gateway).await.unwrap_err();
            assert_eq!(ask.heard.arrived(), begun, "{format:?}: {failure:?}");
        }
    }
}

#[tokio::test]
async fn a_body_cut_short_of_its_stated_length_may_be_sent_again() {
    let server = Server::start(|_, _| {
        vec![Act::Write(
            b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 500\r\n\r\n{\"status\":"
                .to_vec(),
        )]
    });
    let gateway = select(
        WireFormat::Responses,
        &server.url(),
        json!({ "stream": false }),
    );
    let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
    assert_eq!(failure.retry_after_ms, Some(10), "{failure:?}");
    assert_eq!(
        failure.message,
        "The model gateway's response ended before it was complete."
    );
}

#[tokio::test]
async fn a_failure_a_stream_states_is_retried_only_where_waiting_can_clear_it() {
    let transient = json!({ "type": "error", "code": "server_is_overloaded",
        "message": format!("Our servers are overloaded, {KEY}.") });
    let lasting = json!({ "type": "error", "code": "invalid_prompt", "message": "No." });
    let failed = |code: &str| {
        json!({ "type": "response.failed", "response": {
        "status": "failed", "model": format!("{MODEL}-dated"), "error": { "code": code, "message": "The response failed." },
        "usage": { "input_tokens": 11, "output_tokens": 0 } } })
    };
    let cases = [
        (transient, true),
        (lasting, false),
        (failed("server_error"), true),
        (failed("invalid_prompt"), false),
    ];
    let replies = cases
        .iter()
        .map(|(event, _)| (sse(std::slice::from_ref(event)), false));
    let kit = scripted(WireFormat::Responses, replies.collect());
    let gateway = select(WireFormat::Responses, &kit.url(), json!({}));
    for (event, retried) in &cases {
        let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
        assert_eq!(failure.retry_after_ms.is_some(), *retried, "{event}");
        if event["type"] == "response.failed" {
            // A response that failed after it used tokens still reports
            // them.
            let usage = failure.usage.as_ref().unwrap();
            assert_eq!(usage.tokens.input, Some(11));
            assert_eq!(usage.model, MODEL);
            assert_eq!(usage.observed_model, Some(format!("{MODEL}-dated")));
        }
    }

    // Chat completions states a failure as a chunk with an `error` member.
    let cases = [
        (
            json!({ "error": { "type": "server_error", "message": "Try again." } }),
            true,
        ),
        (
            json!({ "error": { "type": "invalid_request_error", "message": "No." } }),
            false,
        ),
    ];
    let replies: Vec<(Respond, bool)> = cases
        .iter()
        .map(|(event, _)| (sse(std::slice::from_ref(event)), false))
        .collect();
    let kit = scripted(WireFormat::ChatCompletions, replies);
    let gateway = select(WireFormat::ChatCompletions, &kit.url(), json!({}));
    for (event, retried) in &cases {
        let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
        assert_eq!(failure.retry_after_ms.is_some(), *retried, "{event}");
    }
}

#[tokio::test]
async fn a_response_cut_at_the_services_limit_of_output_fails_with_a_class_of_its_own() {
    let incomplete = |reason: &str| {
        json!({ "status": "incomplete", "incomplete_details": { "reason": reason },
            "output": [{ "type": "message", "content": [{ "type": "output_text", "text": "Cut" }] }],
            "usage": { "input_tokens": 11, "output_tokens": 64 } })
    };
    let finished = |reason: &str| {
        json!({ "choices": [{ "index": 0, "message": { "role": "assistant", "content": "Cut" },
            "finish_reason": reason }],
            "usage": { "prompt_tokens": 11, "completion_tokens": 64 } })
    };
    let chunk = |reason: &str| json!({ "choices": [{ "index": 0, "delta": { "content": "Cut" }, "finish_reason": reason }] });
    let whole = |body: Value| {
        Respond::Raw(RawReply {
            status: 200,
            content_type: "application/json".into(),
            body: body.to_string(),
        })
    };
    // For each format, whole and as a stream: the limit of output, the
    // content filter, and for Responses a reason the adapter does not know.
    let cases: Vec<(WireFormat, Respond, &str)> = vec![
        (
            WireFormat::Responses,
            whole(incomplete("max_output_tokens")),
            "limit",
        ),
        (
            WireFormat::Responses,
            whole(incomplete("content_filter")),
            "filter",
        ),
        (
            WireFormat::Responses,
            whole(incomplete("another_reason")),
            "other",
        ),
        (
            WireFormat::Responses,
            sse(&[json!({ "type": "response.incomplete",
                "response": incomplete("max_output_tokens") })]),
            "limit",
        ),
        (
            WireFormat::Responses,
            sse(&[json!({ "type": "response.incomplete",
                "response": incomplete("content_filter") })]),
            "filter",
        ),
        (
            WireFormat::ChatCompletions,
            whole(finished("length")),
            "limit",
        ),
        (
            WireFormat::ChatCompletions,
            whole(finished("content_filter")),
            "filter",
        ),
        (
            WireFormat::ChatCompletions,
            sse(&[chunk("length"), json!("[DONE]")]),
            "limit",
        ),
        (
            WireFormat::ChatCompletions,
            sse(&[chunk("content_filter"), json!("[DONE]")]),
            "filter",
        ),
    ];
    for (number, (format, reply, kind)) in cases.into_iter().enumerate() {
        let kit = scripted(format, vec![(reply, false)]);
        let gateway = select(format, &kit.url(), json!({}));
        let failure = Ask::default().send(&*gateway).await.unwrap_err();
        assert!(!failure_text(&failure).contains(KEY));
        // None of them is sent again: the same request stops at the same
        // place.
        assert_eq!(failure.retry_after_ms, None, "case {number}: {failure:?}");
        let (class, message) = match kind {
            "limit" => (
                Class::new(harness_model::OUTPUT_LIMIT).unwrap(),
                "The model's response reached the model service's limit of output before it \
                 was complete.",
            ),
            "filter" => (
                Class::gateway(),
                "The model service's content filter stopped the response.",
            ),
            _ => (
                Class::gateway(),
                "The model's response stopped before it was complete.",
            ),
        };
        assert_eq!(failure.class, class, "case {number}");
        assert_eq!(failure.message, message, "case {number}");
        // What the cut response used is still reported, where the service
        // reported it with the response.
        if let Some(usage) = &failure.usage {
            assert_eq!(usage.tokens.input, Some(11), "case {number}");
            assert_eq!(usage.tokens.output, Some(64), "case {number}");
        } else {
            assert_eq!(format, WireFormat::ChatCompletions, "case {number}");
        }
    }
    assert_eq!(harness_model::OUTPUT_LIMIT, "output-limit");
}

#[tokio::test]
async fn a_response_that_is_not_what_its_format_defines_fails_at_once() {
    let raw = |content_type: &str, body: &str| {
        (
            Respond::Raw(RawReply {
                status: 200,
                content_type: content_type.into(),
                body: body.into(),
            }),
            false,
        )
    };
    let responses = vec![
        raw("application/json", "<html>not json</html>"),
        raw("application/json", "[1, 2]"),
        raw("application/json", "{\"status\":\"completed\"}"),
        raw("application/json", "{\"status\":\"queued\",\"output\":[]}"),
        raw(
            "application/json",
            "{\"status\":\"completed\",\"output\":[{\"type\":\"function_call\",\"name\":\"read_file\"}]}",
        ),
        raw(
            "application/json",
            "{\"output\":[\
             {\"type\":\"function_call\",\"call_id\":\"c\",\"name\":\"read_file\",\"arguments\":\"{}\"},\
             {\"type\":\"function_call\",\"call_id\":\"c\",\"name\":\"write_file\",\"arguments\":\"{}\"}]}",
        ),
        raw("text/event-stream", "data: {not json}\n\n"),
        raw("text/event-stream", "data: 12\n\n"),
    ];
    let count = responses.len();
    let kit = scripted(WireFormat::Responses, responses);
    let gateway = select(WireFormat::Responses, &kit.url(), json!({}));
    for number in 0..count {
        let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
        assert_eq!(
            failure.retry_after_ms, None,
            "response {number}: {failure:?}"
        );
        assert_eq!(
            failure.message, "The model gateway's response could not be read.",
            "response {number}"
        );
    }

    let chats = vec![
        raw("application/json", "{\"choices\":[]}"),
        raw(
            "application/json",
            "{\"choices\":[{\"message\":{\"tool_calls\":[{\"id\":\"c\",\"function\":{\"arguments\":\"{}\"}}]}}]}",
        ),
        raw("text/event-stream", "data: {not json}\n\n"),
    ];
    let count = chats.len();
    let kit = scripted(WireFormat::ChatCompletions, chats);
    let gateway = select(WireFormat::ChatCompletions, &kit.url(), json!({}));
    for number in 0..count {
        let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
        assert_eq!(
            failure.retry_after_ms, None,
            "response {number}: {failure:?}"
        );
    }
}

#[tokio::test]
async fn an_item_a_service_repeats_is_one_call() {
    let call = json!({ "type": "function_call", "call_id": "c", "name": "read_file",
        "arguments": "{\"path\":\"a\"}" });
    let body = json!({ "status": "completed", "output": [call, call] });
    let reply = Respond::Raw(RawReply {
        status: 200,
        content_type: "application/json".into(),
        body: body.to_string(),
    });
    let kit = scripted(WireFormat::Responses, vec![(reply, false)]);
    let gateway = select(WireFormat::Responses, &kit.url(), json!({}));
    let response = Ask::default().send(&*gateway).await.unwrap();
    assert_eq!(response.calls.len(), 1);
}

#[tokio::test]
async fn a_response_larger_than_the_bound_fails_at_once() {
    let bounds = json!({ "bounds": { "response_bytes": 2048, "retry_delay_ms": 10 } });
    for format in FORMATS {
        // A body of a stated length, and a stream that never ends.
        let large = "x".repeat(4096);
        let delta = delta_event(format);
        let server = Server::start(move |number, _| {
            if number == 0 {
                return json_response(200, &json!({ "output_text": large }));
            }
            let mut acts = vec![stream_head()];
            acts.extend((0..200).map(|_| event(&delta)));
            acts.push(Act::UntilClosed);
            acts
        });
        let gateway = select(format, &server.url(), bounds.clone());
        for number in 0..2 {
            let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
            assert_eq!(
                failure.retry_after_ms, None,
                "{format:?} {number}: {failure:?}"
            );
            assert_eq!(
                failure.message,
                "The model gateway's response is larger than the bound of 2048 bytes."
            );
        }
        // The adapter stopped reading at the bound and closed the
        // connection.
        assert!(server.wait_for_close(1, Duration::from_secs(5)));
    }
}

#[tokio::test]
async fn the_body_of_a_refusal_is_read_no_longer_than_the_gateway_may_send_nothing() {
    let bounds = json!({ "stream": false, "bounds": { "idle_ms": 200, "retry_delay_ms": 10 } });
    let server = Server::start(|_, _| {
        // A body of which one byte arrives every 50 milliseconds, for
        // 15 seconds: no pause is as long as the bound.
        let head = "HTTP/1.1 503 Status\r\ncontent-type: text/plain\r\ncontent-length: 300\r\n\r\n";
        let mut acts = vec![Act::Write(head.as_bytes().to_vec())];
        for _ in 0..300 {
            acts.push(Act::Wait(Duration::from_millis(50)));
            acts.push(Act::Write(b"x".to_vec()));
        }
        acts
    });
    let gateway = select(WireFormat::Responses, &server.url(), bounds);
    let started = std::time::Instant::now();
    let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(failure.retry_after_ms, Some(10), "{failure:?}");
    assert!(server.wait_for_close(0, Duration::from_secs(5)));
}

#[tokio::test]
async fn the_same_stream_prefix_can_expire_at_the_idle_bound_or_end_short() {
    let format = WireFormat::Responses;
    let prefix = stream_prefix(&[delta_event(format)]);
    let kit = scripted(
        format,
        vec![
            (Respond::Silent(prefix.clone()), false),
            (Respond::Short(prefix), false),
        ],
    );
    let bounds = json!({ "bounds": { "idle_ms": 250, "retry_delay_ms": 10 } });
    let gateway = select(format, &kit.url(), bounds);
    for message in [
        "The model gateway sent nothing for 250 milliseconds.",
        "The model gateway's response ended before it was complete.",
    ] {
        let ask = Ask::default();
        let failure = checked(ask.send(&*gateway).await.unwrap_err());
        assert_eq!(ask.heard.parts(), ["Wor"]);
        assert_eq!(failure.message, message);
        assert_eq!(failure.retry_after_ms, Some(10));
    }
    assert!(kit.problems().is_empty());
}

#[tokio::test]
async fn a_gateway_that_sends_nothing_for_too_long_may_be_sent_again() {
    let bounds = json!({ "bounds": { "idle_ms": 100, "retry_delay_ms": 10 } });
    for format in FORMATS {
        let delta = delta_event(format);
        let server = Server::start(move |number, _| match number {
            // Nothing after the request.
            0 => vec![Act::UntilClosed],
            // A stream that stops after its first event.
            _ => vec![stream_head(), event(&delta), Act::UntilClosed],
        });
        let gateway = select(format, &server.url(), bounds.clone());
        for number in 0..2 {
            let ask = Ask::default();
            let failure = checked(ask.send(&*gateway).await.unwrap_err());
            assert_eq!(failure.retry_after_ms, Some(10), "{format:?} {number}");
            assert_eq!(
                failure.message,
                "The model gateway sent nothing for 100 milliseconds."
            );
            assert!(server.wait_for_close(number, Duration::from_secs(5)));
            assert_eq!(ask.heard.parts().len(), number);
        }
    }
}

#[tokio::test]
async fn canceling_a_run_closes_the_connection_of_a_slow_stream_at_once() {
    for format in FORMATS {
        let delta = delta_event(format);
        let server = Server::start(move |_, _| {
            vec![
                stream_head(),
                event(&delta),
                Act::Wait(Duration::from_millis(30)),
                event(&delta),
                Act::UntilClosed,
            ]
        });
        let gateway = select(format, &server.url(), json!({}));
        let ask = Ask::default();
        let started = std::time::Instant::now();
        let cancel = async {
            // The stream is under way: two of its parts arrived.
            until_at_least(2, || ask.heard.parts().len()).await;
            ask.canceled.cancel();
        };
        let (result, ()) = tokio::join!(ask.send(&*gateway), cancel);
        let failure = checked(result.unwrap_err());
        assert!(failure.canceled);
        assert_eq!(failure.message, "The model request was canceled.");
        assert_eq!(failure.retry_after_ms, None);
        assert!(started.elapsed() < Duration::from_secs(5));
        // The service sees the connection close, so it stops producing a
        // response nobody will read (AGENT-18).
        assert!(
            server.wait_for_close(0, Duration::from_secs(5)),
            "{format:?}"
        );
        assert_eq!(server.seen().len(), 1);
    }
}

#[tokio::test]
async fn canceling_a_run_closes_a_request_the_gateway_has_not_responded_to() {
    for format in FORMATS {
        let reply = Respond::Message(ModelReply {
            text: Some("Too late.".into()),
            ..ModelReply::default()
        });
        let kit = scripted(format, vec![(reply, true)]);
        let gateway = select(format, &kit.url(), json!({}));
        let ask = Ask::default();
        let cancel = async {
            until_at_least(1, || kit.recorded().len()).await;
            ask.canceled.cancel();
        };
        let (result, ()) = tokio::join!(ask.send(&*gateway), cancel);
        let failure = checked(result.unwrap_err());
        assert_eq!(failure.retry_after_ms, None);
        assert!(kit.wait_for_close(0, Duration::from_secs(5)), "{format:?}");
        kit.abandon(0);
    }

    // A run that is already canceled sends nothing.
    let kit = scripted(WireFormat::Responses, Vec::new());
    let gateway = select(WireFormat::Responses, &kit.url(), json!({}));
    let ask = Ask::default();
    ask.canceled.cancel();
    checked(ask.send(&*gateway).await.unwrap_err());
    assert!(kit.recorded().is_empty());
}

#[tokio::test]
async fn a_redirect_is_not_followed_and_the_credential_goes_nowhere_else() {
    let other = Server::start(|_, _| json_response(200, &json!({ "output": [] })));
    let location = format!("{}/v1/responses", other.url());
    for status in [301, 302, 307, 308] {
        let location = location.clone();
        let server = Server::start(move |_, _| whole(status, &[("location", &location)], ""));
        let gateway = select(WireFormat::Responses, &server.url(), json!({}));
        let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
        assert_eq!(failure.retry_after_ms, None);
        assert_eq!(
            failure.message,
            "The model gateway returned a redirect, and the harness follows none."
        );
        assert_eq!(server.seen().len(), 1);
    }
    assert!(other.seen().is_empty());
}

#[tokio::test]
async fn a_refused_credential_fails_the_run_and_no_other_gateway_is_asked() {
    let refusing = scripted(
        WireFormat::Responses,
        vec![(
            Respond::Status(StatusReply {
                code: 401,
                body: json!({ "error": { "code": "invalid_api_key",
                    "message": format!("Incorrect API key provided: {KEY}.") } }),
            }),
            false,
        )],
    );
    let other = scripted(WireFormat::Responses, Vec::new());
    let home = tempfile::tempdir().unwrap();
    let configuration = serde_json::from_value(json!({ "gateways": {
        GATEWAY: entry(WireFormat::Responses, &refusing.url(), json!({})),
        "other": entry(WireFormat::Responses, &other.url(), json!({})),
    } }))
    .unwrap();
    let gateways = harness_model::ModelGateways::new(
        &configuration,
        harness_model::CredentialFile::new(home.path().join("credentials.json")),
        keyed(),
    )
    .unwrap();
    let gateway = harness_loop::Gateways::gateway(&gateways, &model(), None).unwrap();
    let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
    assert_eq!(failure.message, "The model gateway refused the credential.");
    assert_eq!(failure.class.as_str(), "credential-refused");
    assert_eq!(failure.retry_after_ms, None);
    assert_eq!(refusing.recorded().len(), 1);
    assert!(other.recorded().is_empty());
}

#[tokio::test]
async fn no_text_of_a_failure_or_of_a_refused_configuration_holds_the_credential() {
    // A server that repeats the credential wherever a service could: in the
    // body of a refusal, in a header, in an event of a stream, and in a
    // body that is not JSON.
    let server = Server::start(|number, seen| {
        let key = seen
            .header("authorization")
            .unwrap()
            .trim_start_matches("Bearer ")
            .to_owned();
        let stated = json!({ "error": { "type": key, "code": key, "message": key } });
        match number {
            0 => json_response(400, &stated),
            1 => json_response(401, &stated),
            2 => json_response(429, &stated),
            3 => json_response(500, &stated),
            4 => whole(
                503,
                &[("x-request-id", &key), ("content-type", "text/plain")],
                &key,
            ),
            5 => whole(
                302,
                &[("location", &format!("http://127.0.0.1:1/?key={key}"))],
                &key,
            ),
            6 => vec![
                stream_head(),
                event(&json!({ "type": "error", "code": key, "message": key })),
            ],
            7 => vec![
                stream_head(),
                event(&json!({ "type": "response.failed", "response": {
                "status": "failed", "model": format!("{MODEL}-dated"), "error": { "code": key, "message": key } } })),
            ],
            8 => vec![
                stream_head(),
                event(&json!({ "type": "response.incomplete", "response": {
                "status": "incomplete", "incomplete_details": { "reason": key } } })),
            ],
            9 => json_response(200, &json!({ "status": key, "output": [] })),
            10 => json_response(200, &json!({ "error": { "message": key } })),
            11 => whole(200, &[("content-type", "application/json")], &key),
            12 => vec![
                stream_head(),
                Act::Write(format!("data: {key}").into_bytes()),
            ],
            _ => vec![Act::Write(
                format!("HTTP/1.1 200 {key}\r\n{key}").into_bytes(),
            )],
        }
    });
    let gateway = select(WireFormat::Responses, &server.url(), json!({}));
    let mut texts = Vec::new();
    for number in 0..14 {
        let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
        // Every request did carry the credential.
        assert_eq!(
            server.seen()[number].header("authorization"),
            Some(format!("Bearer {KEY}").as_str())
        );
        texts.push(failure_text(&failure));
    }
    // The service's words did reach the operator's detail, with the
    // credential removed from them.
    assert!(
        texts
            .iter()
            .filter(|text| text.contains("[redacted]"))
            .count()
            >= 6,
        "{texts:#?}"
    );

    // The texts of a configuration that is refused name the variable and
    // never its value.
    let home = tempfile::tempdir().unwrap();
    let gateways = gateways_in(
        home.path(),
        entry(WireFormat::Responses, &server.url(), json!({})),
        keyed(),
    );
    let fault = harness_loop::Gateways::gateway(&gateways, &model(), Some("someone-else"))
        .err()
        .expect("the variable's key is the deployment's alone");
    texts.push(format!("{fault:?}"));
    let unset = std::sync::Arc::new(Env::default());
    let gateways = gateways_in(
        home.path(),
        entry(WireFormat::Responses, &server.url(), json!({})),
        unset,
    );
    let fault = harness_loop::Gateways::gateway(&gateways, &model(), None)
        .err()
        .expect("the variable is not set");
    assert_eq!(fault.class, Class::configuration());
    assert!(fault.message.contains("MODEL_KEY"));
    texts.push(format!("{fault:?}"));
    for text in &texts {
        assert!(!text.contains(KEY), "{text}");
    }
}

#[tokio::test]
async fn a_long_statement_is_cut_after_the_credential_is_removed_from_it() {
    // The credential stands across the place where the detail is cut.
    let before = "x".repeat(2000);
    let server = Server::start(move |number, _| {
        let pad = &before[..1950 + number * 5];
        json_response(
            400,
            &json!({ "error": { "message": format!("{pad}{KEY} and on") } }),
        )
    });
    let gateway = select(WireFormat::Responses, &server.url(), json!({}));
    for _ in 0..10 {
        let failure = checked(Ask::default().send(&*gateway).await.unwrap_err());
        let detail = failure.detail.unwrap();
        assert!(detail.len() <= 2048);
        assert!(!detail.contains(&KEY[..4]), "{detail}");
    }
}

#[tokio::test]
async fn a_content_type_is_read_without_regard_to_case() {
    let server = Server::start(|_, _| {
        let last = json!({ "type": "response.completed", "response": {
            "status": "completed", "output": [{ "type": "message", "content": [
                { "type": "output_text", "text": "Done." }] }] } });
        whole(
            200,
            &[("content-type", "Text/Event-Stream; charset=utf-8")],
            &format!("data: {last}\n\n"),
        )
    });
    let gateway = select(WireFormat::Responses, &server.url(), json!({}));
    let response = Ask::default().send(&*gateway).await.unwrap();
    assert_eq!(response.text.as_deref(), Some("Done."));
}

/// A response that holds `secret` in one place of what it hands to the
/// loop. `None` is a place the format does not have.
fn repeating(format: WireFormat, stream: bool, place: &str, secret: &str) -> Option<Vec<Act>> {
    let (text, tool, input) = match place {
        "text" => (format!("It is {secret}."), "read_file", json!({})),
        "tool" => ("Hm.".into(), secret, json!({})),
        "argument" => ("Hm.".into(), "read_file", json!({ "path": [secret] })),
        "argument name" => ("Hm.".into(), "read_file", json!({ secret: 1 })),
        _ => ("Hm.".into(), "read_file", json!({})),
    };
    // An escape of JSON inside the arguments, which are a JSON text.
    let escaped = format!("\\u{:04x}{}", u32::from(secret.as_bytes()[0]), &secret[1..]);
    let arguments = match place {
        "escaped argument" => format!("{{\"path\":\"{escaped}\"}}"),
        "broken arguments" => format!("{{\"path\":\"{escaped}"),
        _ => input.to_string(),
    };
    let model = if place == "model" { secret } else { MODEL };
    let url = if place == "source" {
        format!("https://example.test/?key={secret}")
    } else {
        "https://example.test/".into()
    };
    let chat = format == WireFormat::ChatCompletions;
    if chat && matches!(place, "reasoning" | "search" | "item identifier") {
        return None;
    }
    let id = if place.ends_with("identifier") {
        secret
    } else {
        "call_1"
    };
    if chat {
        let sources = json!([{ "type": "url_citation",
            "url_citation": { "url": url, "title": "A title" } }]);
        let calls = json!([{ "index": 0, "id": id, "type": "function",
            "function": { "name": tool, "arguments": arguments } }]);
        let usage = json!({ "prompt_tokens": 9, "completion_tokens": 4 });
        if !stream {
            return Some(json_response(
                200,
                &json!({ "model": model, "usage": usage,
                "choices": [{ "index": 0, "finish_reason": "tool_calls", "message": {
                    "role": "assistant", "content": text, "annotations": sources,
                    "tool_calls": calls } }] }),
            ));
        }
        let mut acts = vec![stream_head()];
        for letter in text.chars() {
            acts.push(event(&json!({ "model": model, "choices": [{ "index": 0,
                "delta": { "content": letter.to_string() } }] })));
        }
        acts.push(event(
            &json!({ "model": model, "usage": usage, "choices": [{ "index": 0,
            "delta": { "annotations": sources, "tool_calls": calls },
            "finish_reason": "tool_calls" }] }),
        ));
        acts.push(Act::Write(b"data: [DONE]\n\n".to_vec()));
        return Some(acts);
    }
    let encrypted = if place == "reasoning" {
        secret
    } else {
        "ciphertext"
    };
    let query = if place == "search" { secret } else { "weather" };
    let response = json!({ "status": "completed", "model": model,
        "usage": { "input_tokens": 9, "output_tokens": 4 }, "output": [
        { "type": "reasoning", "id": "rs_1", "encrypted_content": encrypted },
        { "type": "web_search_call", "id": "ws_1", "action": { "query": query } },
        { "type": "message", "role": "assistant", "content": [{ "type": "output_text",
            "text": text, "annotations": [
                { "type": "url_citation", "url": url, "title": "A title" }] }] },
        { "type": "function_call", "call_id": id, "name": tool, "arguments": arguments } ] });
    if !stream {
        return Some(json_response(200, &response));
    }
    let mut acts = vec![stream_head()];
    for letter in text.chars() {
        acts.push(event(
            &json!({ "type": "response.output_text.delta", "output_index": 2,
            "delta": letter.to_string() }),
        ));
    }
    acts.push(event(
        &json!({ "type": "response.completed", "response": response }),
    ));
    Some(acts)
}

const PLACES: [&str; 12] = [
    "text",
    "tool",
    "argument",
    "argument name",
    "escaped argument",
    "broken arguments",
    "model",
    "source",
    "identifier",
    "item identifier",
    "reasoning",
    "search",
];

#[tokio::test]
async fn a_response_that_repeats_the_key_fails_and_hands_nothing_on() {
    for format in FORMATS {
        for stream in [false, true] {
            for place in PLACES {
                let Some(acts) = repeating(format, stream, place, KEY) else {
                    continue;
                };
                let acts = std::sync::Mutex::new(Some(acts));
                let server = Server::start(move |_, _| acts.lock().unwrap().take().unwrap());
                let gateway = select(format, &server.url(), json!({ "stream": stream }));
                let ask = Ask::default();
                let case = format!("{format:?} {stream} {place}");
                let failure = ask.send(&*gateway).await.expect_err(&case);
                assert_eq!(failure.class.as_str(), "credential-repeated", "{case}");
                assert_eq!(failure.retry_after_ms, None, "{case}");
                assert_eq!(failure.detail, None, "{case}");
                assert!(!format!("{failure:?}").contains(KEY), "{case}");
                // The followers saw what came before the key and no letter
                // of it.
                let heard = ask.heard.parts().concat();
                let before = match (stream, place) {
                    (false, _) => "",
                    (true, "text") => "It is ",
                    (true, _) => "Hm.",
                };
                assert_eq!(heard, before, "{case}");
                // What the attempt used is counted where the response came
                // to its end.
                if place != "text" || !stream {
                    let usage = failure.usage.expect(&case);
                    assert_eq!(usage.tokens.input, Some(9), "{case}");
                    assert_eq!(usage.observed_model, None, "{case}");
                }
                assert_eq!(server.seen().len(), 1, "{case}");
            }
        }
    }
}

#[tokio::test]
async fn text_that_is_almost_the_key_is_passed_on_whole_and_in_order() {
    let near = format!("{}X and {}", &KEY[..KEY.len() - 1], &KEY[..KEY.len() - 1]);
    for format in FORMATS {
        for stream in [false, true] {
            let acts = repeating(format, stream, "text", &near).unwrap();
            let acts = std::sync::Mutex::new(Some(acts));
            let server = Server::start(move |_, _| acts.lock().unwrap().take().unwrap());
            let gateway = select(format, &server.url(), json!({ "stream": stream }));
            let ask = Ask::default();
            let response = ask.send(&*gateway).await.unwrap();
            let text = format!("It is {near}.");
            assert_eq!(response.text.as_deref(), Some(text.as_str()));
            if stream {
                assert_eq!(ask.heard.parts().concat(), text);
            }
        }
    }
}

#[tokio::test]
async fn the_end_of_a_text_that_could_have_become_the_key_is_passed_on_with_the_response() {
    for format in FORMATS {
        let text = format!("It starts with {}", &KEY[..9]);
        let pieces = match format {
            WireFormat::ChatCompletions => vec![
                event(
                    &json!({ "choices": [{ "index": 0, "delta": { "content": text },
                    "finish_reason": "stop" }] }),
                ),
                Act::Write(b"data: [DONE]\n\n".to_vec()),
            ],
            _ => vec![
                event(
                    &json!({ "type": "response.output_text.delta", "output_index": 0,
                    "delta": text }),
                ),
                event(&json!({ "type": "response.completed", "response": {
                    "status": "completed", "output": [{ "type": "message", "content": [
                        { "type": "output_text", "text": text }] }] } })),
            ],
        };
        let mut acts = vec![stream_head()];
        acts.extend(pieces);
        let acts = std::sync::Mutex::new(Some(acts));
        let server = Server::start(move |_, _| acts.lock().unwrap().take().unwrap());
        let gateway = select(format, &server.url(), json!({}));
        let ask = Ask::default();
        let response = ask.send(&*gateway).await.unwrap();
        assert_eq!(response.text.as_deref(), Some(text.as_str()));
        assert_eq!(ask.heard.parts(), ["It starts with ", &KEY[..9]]);
    }
}

#[tokio::test]
async fn a_stream_that_repeats_the_key_is_left_at_once() {
    for format in FORMATS {
        let server = Server::start(move |_, _| {
            let mut acts = vec![stream_head()];
            for piece in [&KEY[..9], &KEY[9..], "more"] {
                acts.push(event(&match format {
                    WireFormat::ChatCompletions => {
                        json!({ "choices": [{ "index": 0, "delta": { "content": piece } }] })
                    }
                    _ => json!({ "type": "response.output_text.delta", "output_index": 0,
                        "delta": piece }),
                }));
            }
            // The stream has no last event, which alone would let the
            // request be sent again.
            acts.push(Act::UntilClosed);
            acts
        });
        let gateway = select(format, &server.url(), json!({}));
        let ask = Ask::default();
        let sent = tokio::time::timeout(Duration::from_secs(5), ask.send(&*gateway)).await;
        let failure = sent.expect("the stream is not waited on").unwrap_err();
        assert_eq!(failure.class.as_str(), "credential-repeated");
        assert_eq!(failure.retry_after_ms, None);
        assert!(ask.heard.parts().is_empty());
        assert!(server.wait_for_close(0, Duration::from_secs(5)));
    }
}

#[tokio::test]
async fn a_short_key_is_left_alone_in_a_response_and_removed_from_a_failure() {
    for format in FORMATS {
        for stream in [false, true] {
            for place in PLACES {
                let Some(acts) = repeating(format, stream, place, "dummy") else {
                    continue;
                };
                let refusal = json!({ "error": { "message": "The key dummy is wrong." } });
                let replies = std::sync::Mutex::new(vec![json_response(400, &refusal), acts]);
                let server = Server::start(move |_, _| replies.lock().unwrap().pop().unwrap());
                let environment = std::sync::Arc::new(Env {
                    variables: [("MODEL_KEY".to_owned(), "dummy".to_owned())].into(),
                    ..Env::default()
                });
                let home = tempfile::tempdir().unwrap();
                let entry = entry(format, &server.url(), json!({ "stream": stream }));
                let gateways = gateways_in(home.path(), entry, environment);
                let gateway = harness_loop::Gateways::gateway(&gateways, &model(), None).unwrap();
                let response = Ask::default().send(&*gateway).await.unwrap();
                // Arguments that are not JSON keep the escape of the first letter.
                assert!(format!("{response:?}").contains("ummy"), "{place}");
                let failure = Ask::default().send(&*gateway).await.unwrap_err();
                assert!(!failure_text(&failure).contains("dummy"), "{failure:?}");
            }
        }
    }
}

#[tokio::test]
async fn a_tap_is_shown_nothing_of_a_credential_the_gateway_repeats() {
    let (head, tail) = KEY.split_at(9);
    let text = |text: &str| json!({ "type": "response.output_text.delta", "output_index": 0, "delta": text });
    let last = |text: &str| {
        json!({ "type": "response.completed", "response": { "status": "completed",
            "model": text,
            "output": [{ "type": "message", "content": [
                { "type": "output_text", "text": text }] }] } })
    };
    let bytes = event(&last(KEY));
    let Act::Write(bytes) = bytes else {
        unreachable!()
    };
    let cut = String::from_utf8_lossy(&bytes).find(KEY).unwrap() + 5;
    let (first, second) = bytes.split_at(cut);
    let headers = [("x-request-id", KEY), ("content-type", "application/json")];
    let exchanges = vec![
        // A response that is whole, with the key in a header too.
        whole(200, &headers, &last(KEY)["response"].to_string()),
        // A stream with the key cut by the connection's own chunks.
        vec![
            stream_head(),
            Act::Write(first.to_vec()),
            Act::Wait(Duration::from_millis(50)),
            Act::Write(second.to_vec()),
        ],
        // A stream with the key cut by its events, and no last event.
        vec![stream_head(), event(&text(head)), event(&text(tail))],
        // The same, with a last event.
        vec![
            stream_head(),
            event(&text(head)),
            event(&text(tail)),
            event(&last("Done.")),
        ],
        // Refusals: as it is, and with an escape of JSON.
        whole(
            400,
            &headers,
            &json!({ "error": { "message": KEY } }).to_string(),
        ),
        whole(
            401,
            &headers,
            &format!("{{\"error\":{{\"message\":\"\\u0073{}\"}}}}", &KEY[1..]),
        ),
        whole(503, &headers, KEY),
        whole(302, &[("location", KEY)], KEY),
    ];
    let count = exchanges.len();
    let exchanges = std::sync::Mutex::new(exchanges.into_iter());
    let server = Server::start(move |_, _| exchanges.lock().unwrap().next().unwrap());
    let kept = std::sync::Arc::new(Kept::default());
    let home = tempfile::tempdir().unwrap();
    let gateways = gateways_in(
        home.path(),
        entry(WireFormat::Responses, &server.url(), json!({})),
        keyed(),
    )
    .with_tap(kept.clone());
    let gateway = harness_loop::Gateways::gateway(&gateways, &model(), None).unwrap();
    for _ in 0..count {
        // The request holds the key too: a person may have written it.
        let ask = Ask {
            context: vec![command(&format!("What is {KEY}?"))],
            ..Ask::default()
        };
        if let Ok(response) = ask.send(&*gateway).await {
            assert_ne!(response.model.as_deref(), Some(KEY));
        }
    }
    let shown = kept.0.lock().unwrap().clone();
    assert_eq!(shown.len(), count);
    for (number, exchange) in shown.iter().enumerate() {
        let text = [
            exchange.path.clone(),
            format!("{:?}", exchange.request_headers),
            String::from_utf8_lossy(&exchange.request_body).into_owned(),
            format!("{:?}", exchange.response_headers),
            String::from_utf8_lossy(&exchange.response_body).into_owned(),
        ]
        .concat();
        assert!(!text.contains(KEY), "{number}: {text}");
        assert!(!text.contains(tail), "{number}: {text}");
        assert!(text.contains("What is [redacted]?"), "{number}: {text}");
        assert!(exchange.repeats_secret, "{number}: {text}");
        assert!(exchange.status.is_some());
    }
}

#[tokio::test]
async fn a_tap_is_shown_each_exchange_without_the_credential() {
    let kit = scripted(
        WireFormat::Responses,
        vec![(
            Respond::Message(ModelReply {
                text: Some("Done.".into()),
                ..ModelReply::default()
            }),
            false,
        )],
    );
    let kept = std::sync::Arc::new(Kept::default());
    let home = tempfile::tempdir().unwrap();
    let gateways = gateways_in(
        home.path(),
        entry(WireFormat::Responses, &kit.url(), json!({})),
        keyed(),
    )
    .with_tap(kept.clone());
    let gateway = harness_loop::Gateways::gateway(&gateways, &model(), None).unwrap();
    Ask::default().send(&*gateway).await.unwrap();
    let exchanges = kept.0.lock().unwrap().clone();
    assert_eq!(exchanges.len(), 1);
    let exchange = &exchanges[0];
    assert_eq!(exchange.path, "/v1/responses");
    assert_eq!(exchange.status, Some(200));
    assert_eq!(exchange.request_body, kit.recorded()[0].body);
    assert!(String::from_utf8_lossy(&exchange.response_body).contains("response.completed"));
    assert!(!exchange.repeats_secret);
    assert!(!format!("{exchange:?}").contains(KEY));
    assert!(
        exchange
            .request_headers
            .iter()
            .all(|(name, _)| name != "authorization")
    );
}

#[tokio::test]
async fn streaming_and_non_streaming_idle_bounds_apply_independently_to_delayed_first_response() {
    let bounds_cfg = |stream: bool| {
        json!({
            "stream": stream,
            "bounds": { "idle_ms": 600, "stream_idle_ms": 100, "retry_delay_ms": 10 }
        })
    };
    let json_body = json!({
        "id": "resp_delayed",
        "model": "gpt-test",
        "status": "completed",
        "output": [{
            "type": "message",
            "role": "assistant",
            "content": [{"type": "output_text", "text": "Delayed reply"}]
        }]
    });
    let completed_event = json!({
        "type": "response.completed",
        "response": { "id": "resp_stream", "model": "gpt-test", "status": "completed", "output": [] }
    });

    // 1. Streaming request with a 220 ms delay before the first response byte
    //    times out at `stream_idle_ms` (100 ms) rather than `idle_ms` (600 ms).
    let completed = completed_event.clone();
    let stream_server = Server::start(move |_, _| {
        vec![
            Act::Wait(Duration::from_millis(220)),
            stream_head(),
            event(&delta_event(WireFormat::Responses)),
            event(&completed),
        ]
    });
    let stream_gw = select(
        WireFormat::Responses,
        &stream_server.url(),
        bounds_cfg(true),
    );
    let stream_err = checked(Ask::default().send(&*stream_gw).await.unwrap_err());
    assert_eq!(
        stream_err.message,
        "The model gateway sent nothing for 100 milliseconds."
    );
    assert_eq!(stream_err.retry_after_ms, Some(10));

    // 2. Streaming response whose headers arrive promptly but whose first SSE
    //    event stalls 220 ms also times out at `stream_idle_ms` (100 ms).
    let completed = completed_event.clone();
    let stream_body_server = Server::start(move |_, _| {
        vec![
            stream_head(),
            Act::Wait(Duration::from_millis(220)),
            event(&delta_event(WireFormat::Responses)),
            event(&completed),
        ]
    });
    let stream_body_gw = select(
        WireFormat::Responses,
        &stream_body_server.url(),
        bounds_cfg(true),
    );
    let stream_body_err = checked(Ask::default().send(&*stream_body_gw).await.unwrap_err());
    assert_eq!(
        stream_body_err.message,
        "The model gateway sent nothing for 100 milliseconds."
    );

    // 3. Non-streaming request with the exact same 220 ms delay before the
    //    first response byte succeeds under the wider non-streaming `idle_ms` (600 ms).
    let non_stream_server = Server::start(move |_, _| {
        let mut acts = vec![Act::Wait(Duration::from_millis(220))];
        acts.extend(json_response(200, &json_body));
        acts
    });
    let non_stream_gw = select(
        WireFormat::Responses,
        &non_stream_server.url(),
        bounds_cfg(false),
    );
    let ok = Ask::default().send(&*non_stream_gw).await.unwrap();
    assert_eq!(ok.text.as_deref(), Some("Delayed reply"));
}
