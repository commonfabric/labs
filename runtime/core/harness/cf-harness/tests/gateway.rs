//! Model attempts, credentials, and context replacement through cf-harness
//! and the kit's loopback services (T-AGENT-3, T-AGENT-16, T-AGENT-18).

#![cfg(not(target_arch = "wasm32"))]

mod support;

use harness_kit::{
    binary::MODEL_KEY,
    gateway::Recorded,
    http::Response,
    sign_in::{TokenEndpoint, tokens},
    wire::{self, WireFormat},
};
use serde_json::{Value, json};
use support::*;

fn turn(world: &World) -> Vec<Value> {
    let mut serving = world.serve();
    let session = serving.client.open(None).unwrap().session;
    serving.client.say(&session, "Say hello.").unwrap();
    let events = serving.client.after_runs(&session, 1);
    assert!(serving.end().success());
    assert_eq!(world.gateway.problems(), Vec::<String>::new());
    assert_eq!(world.gateway.steps_left(), 0);
    events
}

fn attempts(events: &[Value]) -> Vec<&Value> {
    events
        .iter()
        .filter(|e| e["kind"] == "model-attempt")
        .map(|e| &e["body"]["result"])
        .collect()
}

fn bearer(request: &Recorded, value: &str) {
    let headers: Vec<_> = request
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(headers, [format!("Bearer {value}")]);
}

#[test]
fn a_stored_key_reaches_only_its_origin_even_on_a_redirect() {
    let other = World::new(vec![], json!({}));
    let location = format!("{}/v1/responses", other.gateway.url());
    let world = World::new(vec![json!({"respond":{"redirect":location}})], json!({}));
    world.configure(&json!({"gateways":{"kit":{"credential":{"variable":null}}}}));
    let key = "the-test-origin-key-12345";
    store_key(&world, "kit", key);
    let events = turn(&world);
    assert_eq!(events.last().unwrap()["kind"], "run-failed");
    assert_eq!(attempts(&events).len(), 1);
    assert_eq!(attempts(&events)[0]["retried"], false);
    bearer(&world.gateway.recorded()[0], key);
    assert!(other.gateway.recorded().is_empty());

    world.configure(&json!({"gateways":{"kit":{"address":other.gateway.url()}}}));
    let mut serving = world.serve();
    let refusal = serving.client.open(None).unwrap_err();
    assert_eq!(refusal.class.as_str(), "configuration");
    assert!(refusal.message.contains("another address"), "{refusal:?}");
    assert!(serving.end().success());
    assert!(other.gateway.recorded().is_empty());
    assert_eq!(world.gateway.recorded().len(), 1);
}

#[test]
fn an_unencrypted_non_loopback_address_fails_configuration() {
    let world = World::new(vec![], json!({}));
    world.configure(&json!({"gateways":{"kit":{"address":"http://example.invalid"}}}));
    let output = world.output("config", &["check"]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(error.contains("plaintext"), "{error}");
    assert!(world.gateway.recorded().is_empty());
}

fn credentials(world: &World) -> Value {
    let path = world.place.home().join("model-credentials.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Bind the kit's sign-in to a separate issuer so the test can distinguish
/// model traffic from renewals, including a request to the wrong origin.
fn signed_in(issuer: &TokenEndpoint, steps: Vec<Value>) -> World {
    let world = World::with_format(steps, json!({}), WireFormat::CodexResponses);
    world.configure(&json!({"gateways":{"kit":{"sign_in":{"address":issuer.url()}}}}));
    let mut file = credentials(&world);
    file["owners"]["kit"]["kit"]["issuer"] = json!(issuer.url());
    world.write("model-credentials.json", &file);
    world
}

fn refused() -> Value {
    json!({"respond":{"status":{"code":401}}})
}

fn renewals(issuer: &TokenEndpoint, count: usize) {
    let seen = issuer.recorded();
    assert_eq!(seen.len(), count);
    for request in seen {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/oauth/token");
        assert_eq!(request.header("authorization"), None);
        let body = String::from_utf8(request.body).unwrap();
        let mut fields: Vec<_> = body.split('&').collect();
        fields.sort();
        assert_eq!(
            fields,
            [
                "client_id=harness-kit",
                "grant_type=refresh_token",
                "refresh_token=the-kits-own-refresh-token-0001"
            ]
        );
    }
}

#[test]
fn a_refused_renewal_or_a_different_account_ends_the_run() {
    for (invalid, response) in [
        (true, Response::json(400, &json!({"error":"invalid_grant"}))),
        (
            false,
            Response::json(200, &tokens("another-account", "other", 3600)),
        ),
    ] {
        let issuer = TokenEndpoint::start(vec![Some(response)]).unwrap();
        let world = signed_in(&issuer, vec![refused()]);
        let before = credentials(&world);
        let events = turn(&world);
        assert_eq!(events.last().unwrap()["kind"], "run-failed");
        assert_eq!(
            attempts(&events),
            [&json!({"state":"failed","class":"credential-refused","retried":false})]
        );
        renewals(&issuer, 1);
        assert_eq!(world.gateway.recorded().len(), 1);
        bearer(&world.gateway.recorded()[0], MODEL_KEY);
        let after = credentials(&world);
        if invalid {
            assert_eq!(after["owners"]["kit"]["kit"]["sign_in_again"], true);
        } else {
            assert_eq!(before, after);
        }
    }
}

#[test]
fn a_dropped_renewal_costs_an_attempt_and_a_renewed_token_gets_one_try() {
    for accepted in [true, false] {
        let renewed = tokens("kit-account", "renewed", 3600);
        let issuer = TokenEndpoint::start(vec![None, Some(Response::json(200, &renewed))]).unwrap();
        let last = if accepted { says("Hello.") } else { refused() };
        let world = signed_in(&issuer, vec![refused(), refused(), last]);
        let events = turn(&world);
        renewals(&issuer, 2);
        let results = attempts(&events);
        assert_eq!(results.len(), 3);
        for result in &results[..2] {
            assert_eq!(result["retried"], true);
        }
        if accepted {
            assert_eq!(events.last().unwrap()["kind"], "run-completed");
            assert_eq!(results[2]["state"], "responded");
        } else {
            assert_eq!(events.last().unwrap()["kind"], "run-failed");
            assert_eq!(results[2]["retried"], false);
        }
        let requests = world.gateway.recorded();
        bearer(&requests[0], MODEL_KEY);
        bearer(&requests[1], MODEL_KEY);
        bearer(&requests[2], renewed["access_token"].as_str().unwrap());
        assert_eq!(
            credentials(&world)["owners"]["kit"]["kit"]["access_token"],
            renewed["access_token"]
        );
    }
}

#[test]
fn the_threshold_selects_service_compaction_or_a_summary_for_each_format() {
    let item = json!({"type":"compaction","id":"cmp_1","encrypted_content":"opaque-window"});
    for (format, share, method) in [
        (WireFormat::Responses, 0.8, None),
        (WireFormat::Responses, 0.5, Some("service")),
        (WireFormat::ChatCompletions, 0.5, Some("summary")),
        (WireFormat::CodexResponses, 0.5, Some("summary")),
    ] {
        // The same 6,000 tokens in a 10,000-token window straddle the
        // two thresholds. The second prompt fits in either margin.
        let policy = json!({"when":"at-share","share":share});
        let mut steps = vec![json!({"respond":{"message":{
            "text":"Earlier answer.", "usage":{"input_tokens":5900,"output_tokens":100}
        }}})];
        if method == Some("service") {
            steps.push(json!({"respond":{"compaction":{
                "object":"response.compaction",
                "output":[item,{"type":"message","role":"user",
                    "content":[{"type":"input_text","text":"Continue."}]}],
                "usage":{"input_tokens":6020,"output_tokens":45}
            }}}));
        } else if method.is_some() {
            steps.push(says("Earlier summary."));
        }
        steps.push(says("Done."));
        let world = World::with_format(
            steps,
            json!({
                "instructions":"Help with bread.", "context_replacement":policy
            }),
            format,
        );
        world.configure(&json!({"gateways":{"kit":{"models":{"gpt-kit":{
            "context_tokens":10000, "compaction":format == WireFormat::Responses
        }}}}}));
        let mut serving = world.serve();
        let client = &mut serving.client;
        let described = client.raw("profile", "describe", json!({"profile":{"name":"main"}}));
        assert_eq!(
            described["result"]["profile"]["context_replacement"], policy,
            "{described}"
        );
        let session = client.open(None).unwrap().session;
        client.say(&session, "Begin.").unwrap();
        client.after_runs(&session, 1);
        client.say(&session, "Continue.").unwrap();
        let events = client.after_runs(&session, 2);
        assert_eq!(
            events.last().unwrap()["kind"],
            "run-completed",
            "{events:?}"
        );
        let export = client.export(&session, &world.export_directory("context"));
        let snapshot: Value = serde_json::from_slice(&export["snapshot.json"]).unwrap();
        assert_eq!(snapshot["profile"]["context_replacement"], policy);
        assert_eq!(snapshot["model"]["context_tokens"], 10000);
        assert!(serving.end().success());
        assert_eq!(world.gateway.problems(), Vec::<String>::new());
        assert_eq!(world.gateway.steps_left(), 0);
        let methods: Vec<_> = events
            .iter()
            .filter(|event| event["kind"] == "context-replaced")
            .map(|event| event["body"]["method"].as_str().unwrap())
            .collect();
        assert_eq!(methods, method.as_slice());
        let seen = world.gateway.recorded();
        let last = seen.last().unwrap();
        assert_eq!(last.target, wire::path(format));
        let body: Value = serde_json::from_slice(&last.body).unwrap();
        assert!(body.to_string().contains("Continue."));
        assert_eq!(
            body.to_string().contains("Earlier answer."),
            method.is_none()
        );
        if method == Some("service") {
            assert_eq!(seen[1].target, wire::COMPACT);
            let compact: Value = serde_json::from_slice(&seen[1].body).unwrap();
            assert_eq!(compact["instructions"], "Help with bread.");
            assert!(compact["input"].to_string().contains("Earlier answer."));
            assert!(compact.get("tools").is_none());
            assert_eq!(body["instructions"], compact["instructions"]);
            assert_eq!(body["input"], json!([item, compact["input"][2]]));
            assert!(events.iter().any(|event| event["kind"] == "usage"
                && event["body"]["usage"]["tokens"] == json!({"input":6020,"output":45})));
        } else if method.is_some() {
            assert_eq!(seen[1].target, wire::path(format));
            assert!(String::from_utf8_lossy(&seen[1].body).contains("Write a summary"));
            assert!(body.to_string().contains("Earlier summary."));
        }
    }
}

#[test]
fn t_tool_29_search_is_a_gateway_feature_and_never_a_function_tool() {
    for enabled in [true, false] {
        let native = if enabled { vec!["web_search"] } else { vec![] };
        let world = World::new(
            vec![says("Done.")],
            json!({"model":{"native_tools":native}}),
        );
        let mut serving = world.serve();
        let client = &mut serving.client;
        let session = client.open(None).unwrap().session;
        client.say(&session, "Look it up.").unwrap();
        let events = client.after_runs(&session, 1);
        assert_eq!(
            events.last().unwrap()["kind"],
            "run-completed",
            "{events:#?}"
        );
        assert!(serving.end().success());
        assert!(
            world.gateway.problems().is_empty(),
            "{:?}",
            world.gateway.problems()
        );
        let first: Value = serde_json::from_slice(&world.gateway.recorded()[0].body).unwrap();
        let tools = first["tools"].as_array().cloned().unwrap_or_default();
        assert_eq!(tools.iter().any(|t| t["type"] == "web_search"), enabled);
        assert!(!tools.iter().any(|t| t["name"] == "web_search"));
    }
}
