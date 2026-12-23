//! The provider against the kit's tool endpoint, and against servers that
//! break the protocol (TOOL-39 to TOOL-44).

#![cfg(not(target_arch = "wasm32"))]

use std::{sync::Arc, time::Duration};

use harness_external_tools::{Bounds, ExternalTools};
use harness_kit::{
    endpoint::{Endpoint, EndpointScript, ScriptedOutcome},
    http::{Address, Bind},
    temp::TempDir,
};
use harness_loop::{
    BoxFuture, Call, Canceled, Fault, Files, Opening, Progress, Provider, Reference,
};
use harness_records::{
    CallContext, Content, Digest, Disposition, EffectClass, FileRef, HeldValue, Label,
    ProviderEntry, Referent, SecretDigest, SessionId, SnapshotProfile, Timestamp, ToolName,
    ToolOutcome,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

const SECRET: &str = "a secret of the kit's endpoint";

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

fn tool(name: &str, runs_in: &str) -> Value {
    json!({
        "name": name, "title": name, "description": format!("The kit's tool {name}."),
        "input_schema": { "type": "object" }, "effect": "read", "concurrent": false,
        "runs_in": runs_in,
    })
}

fn outcome(disposition: Value, text: &str) -> ToolOutcome {
    decode(json!({
        "disposition": disposition,
        "view": { "text": [{ "text": text }] },
        "label": { "confidentiality": [], "integrity": [] },
    }))
}

fn ok(text: &str) -> ToolOutcome {
    outcome(json!({ "state": "ok" }), text)
}

fn scripted(tool: &str, outcome: ToolOutcome, then: Option<ToolOutcome>) -> ScriptedOutcome {
    ScriptedOutcome {
        tool: ToolName::new(tool).unwrap(),
        outcome,
        then,
        repeats_input: false,
        hold: false,
        fails: false,
        takes_ms: 0,
        attachments: Vec::new(),
    }
}

fn script() -> EndpointScript {
    EndpointScript {
        name: "bakery".into(),
        secret: SECRET.into(),
        tools: vec![
            decode(tool("list_flavors", "service")),
            decode(tool("confirm_order", "service")),
        ],
        tools_body: None,
        later_tools: None,
        health: None,
        calls: vec![
            scripted("list_flavors", ok("rye"), None),
            scripted(
                "confirm_order",
                decode(json!({ "disposition": { "state": "pending", "on": "person" } })),
                Some(ok("confirmed")),
            ),
        ],
    }
}

fn entry(connect: Value, secret: &str) -> ProviderEntry {
    decode(json!({
        "name": "bakery",
        "source": { "tool_endpoint": {
            "connect": connect, "secret": { "value": secret },
            "spaces": ["did:key:z6MkBakery"], "caller": { "shop": "north" },
        } },
        "trust": "mediator", "required": true, "tools": ["list_flavors", "confirm_order"],
    }))
}

fn connect(endpoint: &Endpoint) -> Value {
    match endpoint.address() {
        Address::Loopback(address) => json!({ "loopback": address.to_string() }),
        Address::Unix(path) => json!({ "unix": path }),
    }
}

fn bounds() -> Bounds {
    Bounds {
        respond: Duration::from_secs(10),
        pending: Duration::from_secs(10),
        again: Duration::from_millis(5),
        failures: 3,
        body_bytes: 4096,
        ..Bounds::default()
    }
}

fn provider(connect: Value, secret: &str) -> Result<ExternalTools, Fault> {
    ExternalTools::with_bounds(&entry(connect, secret), bounds())
}

async fn open(provider: &ExternalTools) -> Result<Vec<String>, Fault> {
    let profile: SnapshotProfile = harness_kit::scenario::kit_base_profile()
        .unwrap()
        .map_secrets(|_| SecretDigest {
            digest: Digest::of(b""),
        });
    let held: harness_records::ProviderEntry<SecretDigest> = decode(json!({
        "name": "bakery", "source": { "built_in": { "provider": "none" } },
        "trust": "mediator", "required": true, "tools": [],
    }));
    let session = SessionId::from("ses_1");
    let opening = Opening {
        session: &session,
        profile: &profile,
        entry: &held,
        workspace: "/workspace",
        parent: None,
    };
    let described = provider.open(opening).await?;
    Ok(described
        .into_iter()
        .map(|tool| tool.descriptor.name.to_string())
        .collect())
}

struct NoFiles;

impl Files for NoFiles {
    fn put(&self, _: Vec<u8>, _: Option<String>) -> BoxFuture<'_, Result<FileRef, Fault>> {
        unreachable!("no file should be written")
    }

    fn read(&self, _: &Digest) -> Result<Vec<u8>, Fault> {
        unreachable!("the tests pass no value that is a file")
    }
}

struct NoProgress;

impl Progress for NoProgress {
    fn report(&self, _: &str) {}
}

/// Everything a [`Call`] borrows.
struct Made {
    context: CallContext,
    tool: ToolName,
    input: Value,
    references: Vec<Reference>,
    canceled: Canceled,
}

impl Made {
    fn new(id: &str, tool: &str) -> Self {
        Self {
            context: CallContext {
                call: id.into(),
                session: "ses_1".into(),
                run: "run_1".into(),
                ceiling: Label::default(),
                conversation: Label::default(),
                evidence: Vec::new(),
                delegate: None,
                deadline: Timestamp(u64::MAX / 2),
            },
            tool: ToolName::new(tool).unwrap(),
            input: json!({}),
            references: Vec::new(),
            canceled: Canceled::new(),
        }
    }

    fn refers_to(mut self, space: Option<&str>, held: Option<HeldValue>) -> Self {
        self.input = json!({ "order": "of:order-1" });
        self.references.push(Reference {
            pointer: "/order".into(),
            referent: Referent {
                identity: "of:order-1".into(),
                kind: "order".into(),
                space: space.map(str::to_owned),
                label: None,
                shape: "an order".into(),
            },
            held,
            fetches: Vec::new(),
        });
        self
    }

    fn call(&self) -> Call<'_> {
        Call {
            observations: None,
            ifc: None,
            context: &self.context,
            tool: &self.tool,
            input: &self.input,
            references: &self.references,
            canceled: &self.canceled,
            files: &NoFiles,
            progress: &NoProgress,
            commands: &[],
            beyond: harness_loop::Beyond::BOTH,
        }
    }
}

/// A server that answers each connection with `response`, whole, and
/// returns the address it listens on.
async fn answering(response: String) -> Value {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut head = [0; 4096];
            let _ = stream.read(&mut head).await;
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
    });
    json!({ "loopback": address.to_string() })
}

/// A server that answers a request for a path with the next of the
/// responses of the first route whose prefix the path has, the last of them
/// again once the others are given, and any other request with 404. An
/// empty response closes the connection unanswered, and a request without
/// the secret is refused.
async fn routed(mut routes: Vec<(String, Vec<Vec<u8>>)>) -> Value {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut head = [0; 4096];
            let read = stream.read(&mut head).await.unwrap_or(0);
            let head = String::from_utf8_lossy(&head[..read]).into_owned();
            let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
            let response = if !head.contains(&format!("Bearer {SECRET}")) {
                raw("401 Unauthorized", b"")
            } else {
                routes
                    .iter_mut()
                    .find(|(prefix, _)| path.starts_with(prefix.as_str()))
                    .map_or_else(
                        || raw("404 Not Found", b""),
                        |(_, responses)| match responses.len() {
                            1 => responses[0].clone(),
                            _ => responses.remove(0),
                        },
                    )
            };
            let _ = stream.write_all(&response).await;
            let _ = stream.shutdown().await;
        }
    });
    json!({ "loopback": address.to_string() })
}

fn raw(status: &str, body: &[u8]) -> Vec<u8> {
    [
        format!(
            "HTTP/1.1 {status}\r\ncontent-length: {}\r\n\r\n",
            body.len()
        )
        .as_bytes(),
        body,
    ]
    .concat()
}

const SAMPLE: &[u8] = include_bytes!("../../reference-endpoint/sample.png");

fn response(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    )
}

#[tokio::test]
async fn tool_40_a_call_is_sent_with_its_context_the_secret_and_the_callers_object() {
    let directory = TempDir::new("tools").unwrap();
    for bind in [Bind::Loopback, Bind::Unix(directory.path().join("e"))] {
        let endpoint = Endpoint::start(script(), bind).unwrap();
        let provider = provider(connect(&endpoint), SECRET).unwrap();

        assert_eq!(
            open(&provider).await.unwrap(),
            ["list_flavors", "confirm_order"]
        );
        assert!(provider.health().await.reachable);
        let made = Made::new("call-1", "list_flavors");
        assert_eq!(provider.invoke(made.call()).await.unwrap(), ok("rye"));

        let received = endpoint.received();
        assert!(received.iter().all(|request| request.authorized));
        let call = received[2].call().unwrap();
        assert_eq!(call.context, made.context);
        assert_eq!(call.caller.unwrap()["shop"], "north");
        assert!(call.values.is_empty());
    }
}

#[tokio::test]
async fn tool_12_a_pending_call_returns_the_outcome_the_endpoint_gives_later() {
    let endpoint = Arc::new(Endpoint::start(script(), Bind::Loopback).unwrap());
    let provider = provider(connect(&endpoint), SECRET).unwrap();
    let made = Made::new("call-1", "confirm_order");
    let pending = provider.invoke(made.call()).await.unwrap();
    assert!(matches!(pending.disposition, Disposition::Pending { .. }));

    let resolving = tokio::task::spawn_blocking({
        let endpoint = endpoint.clone();
        move || {
            // The request that waits on the call has arrived.
            assert!(endpoint.wait_for_requests(2, Duration::from_secs(10)));
            assert!(endpoint.resolve(&"call-1".into()));
        }
    });
    assert_eq!(
        provider.settled(made.call()).await.unwrap(),
        ok("confirmed")
    );
    resolving.await.unwrap();

    // Another process asks for the call by its identifier.
    let later = ExternalTools::with_bounds(&entry(connect(&endpoint), SECRET), bounds()).unwrap();
    assert_eq!(
        later.outcome(made.call()).await.unwrap(),
        Some(ok("confirmed"))
    );
    let unknown = Made::new("call-2", "confirm_order");
    assert_eq!(later.outcome(unknown.call()).await.unwrap(), None);
    // A pending call the endpoint no longer holds fails the run.
    assert!(later.settled(unknown.call()).await.is_err());
}

#[tokio::test]
async fn tool_40_canceling_a_call_sends_its_deletion() {
    let endpoint = Endpoint::start(script(), Bind::Loopback).unwrap();
    let provider = provider(connect(&endpoint), SECRET).unwrap();
    let made = Made::new("call-1", "confirm_order");
    provider.invoke(made.call()).await.unwrap();

    provider.cancel(&made.context.call).await;

    assert!(endpoint.canceled(&made.context.call));
}

#[tokio::test]
async fn tool_41_a_wrong_secret_is_refused_and_is_in_no_failure() {
    let endpoint = Endpoint::start(script(), Bind::Loopback).unwrap();
    let wrong = "another secret of twenty bytes";
    let provider = provider(connect(&endpoint), wrong).unwrap();

    let refused = open(&provider).await.unwrap_err();

    assert_eq!(refused.class.as_str(), "authority");
    assert!(!format!("{refused:?}").contains(wrong));
    let health = provider.health().await;
    assert!(!health.reachable && !health.detail.unwrap().contains(wrong));
}

#[test]
fn tool_41_an_endpoint_on_another_machine_is_refused_before_anything_is_sent() {
    for connect in [
        json!({ "loopback": "192.0.2.1:80" }),
        json!({ "loopback": "endpoint.example:80" }),
        json!({ "unix": "relative.sock" }),
    ] {
        let refused = provider(connect.clone(), SECRET).err().unwrap();
        assert_eq!(refused.class.as_str(), "configuration", "{connect}");
    }
}

#[tokio::test]
async fn tool_43_an_address_is_sent_to_an_endpoint_whose_entry_admits_its_space() {
    let endpoint = Endpoint::start(script(), Bind::Loopback).unwrap();
    let provider = provider(connect(&endpoint), SECRET).unwrap();

    // A referent whose space is not known is admitted by no entry.
    for space in [Some("did:key:z6MkOther"), None] {
        let outside = Made::new("call-1", "list_flavors").refers_to(space, None);
        let refused = provider.invoke(outside.call()).await.unwrap();
        assert!(matches!(refused.disposition, Disposition::Refused { .. }));
        assert!(endpoint.received().is_empty());
    }

    let inside = Made::new("call-2", "list_flavors").refers_to(Some("did:key:z6MkBakery"), None);
    assert_eq!(provider.invoke(inside.call()).await.unwrap(), ok("rye"));
}

#[tokio::test]
async fn agent_38_a_value_passed_by_handle_is_sent_with_its_label_and_no_address() {
    let endpoint = Endpoint::start(script(), Bind::Loopback).unwrap();
    let provider = provider(connect(&endpoint), SECRET).unwrap();
    let label: Label = decode(json!({
        "confidentiality": [[{ "user": "did:key:z6MkAda" }]], "integrity": [],
    }));
    let held = HeldValue {
        label_assumed: false,
        label: label.clone(),
        content: Content::Inline(json!({
            "view": {
                "text": [{ "text": "Two loaves, see " }, { "referent": 0 }],
                "fields": { "order": "of:order-9", "note": "as of:order-9 says" },
                "field_referents": [{ "pointer": "/order", "referent": 0 }],
            },
            "referents": [{ "identity": "of:order-9", "kind": "order",
                            "space": "did:key:z6MkOther", "shape": "an order" }],
        })),
    };
    let made = Made::new("call-1", "list_flavors").refers_to(None, Some(held));

    provider.invoke(made.call()).await.unwrap();

    let received = endpoint.received();
    let sent = &received[0].call().unwrap().values[0];
    assert_eq!(sent.pointer, "/order");
    assert_eq!(sent.label, label);
    assert_eq!(sent.text, "Two loaves, see [reference]");
    assert_eq!(
        sent.fields,
        Some(json!({ "order": "[reference]", "note": "as [reference] says" }))
    );
    assert!(!String::from_utf8_lossy(&received[0].body).contains("of:order-9"));
}

#[tokio::test]
async fn tool_11_a_descriptor_that_says_a_tool_runs_in_the_sandbox_is_refused() {
    for runs_in in ["sandbox", "process"] {
        let tools = json!({ "tools": [tool("list_flavors", runs_in)] }).to_string();
        let provider = provider(answering(response("200 OK", &tools)).await, SECRET).unwrap();
        let refused = open(&provider).await.unwrap_err();
        assert!(refused.detail.unwrap().contains("list_flavors"));
    }
}

#[tokio::test]
async fn a_response_that_breaks_the_protocol_is_a_fault_that_holds_no_secret() {
    let repeated = format!(r#"{{"tools":[],"note":"{SECRET}"}}"#);
    let large = format!(r#"{{"tools":[],"note":"{}"}}"#, "x".repeat(5000));
    let elsewhere = answering(response("200 OK", r#"{"tools":[]}"#)).await;
    // The same secret behind one escape of JSON, behind two, and in a name.
    let escaped: String = SECRET
        .chars()
        .map(|character| format!("\\u{:04x}", character as u32))
        .collect();
    let once = format!(r#"{{"tools":[],"note":"{escaped}"}}"#);
    let twice = format!(
        r#"{{"tools":[],"note":"{}"}}"#,
        escaped.replace('\\', "\\\\")
    );
    let name = format!(r#"{{"tools":[],"{escaped}":1}}"#);
    let redirect = format!(
        "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://{}/tools\r\ncontent-length: 0\r\n\r\n",
        elsewhere["loopback"].as_str().unwrap()
    );
    for (broken, said) in [
        (response("200 OK", "not JSON"), "does not decode"),
        (
            response("200 OK", r#"{"tools":[{"name":"X"}]}"#),
            "does not decode",
        ),
        (response("200 OK", &repeated), "repeats the secret"),
        (response("200 OK", &once), "repeats the secret"),
        (response("200 OK", &twice), "repeats the secret"),
        (response("200 OK", &name), "repeats the secret"),
        (response("200 OK", &large), "larger than its bound"),
        (redirect, "status 307"),
        (
            response(
                "500 Internal Server Error",
                r#"{"class":"fault","message":"No."}"#,
            ),
            "class `fault`: No.",
        ),
        (String::new(), "the connection failed"),
    ] {
        let provider = provider(answering(broken).await, SECRET).unwrap();
        let fault = open(&provider).await.unwrap_err();
        assert!(!fault.message.contains("127.0.0.1"), "{}", fault.message);
        let detail = fault.detail.unwrap();
        assert!(detail.contains(said), "{detail}");
        assert!(!detail.contains(SECRET), "{detail}");
        assert!(!provider.health().await.reachable);
    }
}

#[tokio::test]
async fn an_endpoint_that_stops_responding_fails_a_call_at_its_deadline() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let connect = json!({ "loopback": listener.local_addr().unwrap().to_string() });
    let provider = provider(connect, SECRET).unwrap();
    let mut made = Made::new("call-1", "list_flavors");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    made.context.deadline = Timestamp(now.as_millis() as u64 + 50);

    let fault = provider.invoke(made.call()).await.unwrap_err();

    assert!(fault.detail.unwrap().contains("did not respond in time"));
    drop(listener);
}

#[tokio::test]
async fn a_wait_on_a_pending_call_ends_after_its_bound_of_failures() {
    let provider = provider(answering(String::new()).await, SECRET).unwrap();
    let made = Made::new("call-1", "confirm_order");
    let fault = provider.settled(made.call()).await.unwrap_err();
    assert_eq!(fault.boundary, harness_records::Boundary::Tool);
}

#[test]
fn a_call_whose_class_depends_on_its_input_has_the_widest_class() {
    let provider = provider(json!({ "unix": "/run/e" }), SECRET).unwrap();
    let tool = ToolName::new("list_flavors").unwrap();
    assert_eq!(provider.effect_of(&tool, &json!({})), EffectClass::External);
}

#[tokio::test]
async fn tool_6_an_invalid_attachment_fails_before_any_file_is_written() {
    let file = json!({"digest": Digest::of(b"loaf"), "bytes": 4, "media_type": "text/plain"});
    let other = json!({"digest": Digest::of(b"rye"), "bytes": 3, "media_type": "text/plain"});
    let repeated = json!({"digest": Digest::of(SECRET.as_bytes()), "bytes": SECRET.len(), "media_type":"text/plain"});
    let huge = |bytes: u64| json!({"digest": Digest::of(b"loaf"), "bytes": bytes, "media_type": "text/plain"});
    let at = |digest: &Value| format!("/calls/call-1/attachments/{}", digest.as_str().unwrap());
    for (files, served) in [
        // An attachment whose bytes the endpoint does not serve.
        (json!([file]), vec![]),
        // Bytes of another digest, and of another size.
        (json!([file]), vec![(at(&file["digest"]), b"rye".to_vec())]),
        (json!([file]), vec![(at(&file["digest"]), b"roll".to_vec())]),
        // More than a body's bound together, which nothing fetches, and a
        // sum past the greatest number.
        (json!([huge(bounds().body_bytes as u64 + 1)]), vec![]),
        (json!([huge(u64::MAX), huge(u64::MAX)]), vec![]),
        // The first file is sound and the second is not served.
        (
            json!([file, other]),
            vec![(at(&file["digest"]), b"loaf".to_vec())],
        ),
        (
            json!([repeated]),
            vec![(at(&repeated["digest"]), SECRET.as_bytes().to_vec())],
        ),
    ] {
        let body = json!({"disposition":{"state":"ok"}, "view":{"attachments":files}});
        let mut routes: Vec<(String, Vec<Vec<u8>>)> = served
            .into_iter()
            .map(|(path, bytes)| (path, vec![raw("200 OK", &bytes)]))
            .collect();
        routes.push((
            "/calls".into(),
            vec![raw("200 OK", body.to_string().as_bytes())],
        ));
        let provider = provider(routed(routes).await, SECRET).unwrap();
        let made = Made::new("call-1", "list_flavors");
        let fault = provider.invoke(made.call()).await.unwrap_err();
        assert!(!format!("{fault:?}").contains(SECRET));
        let expected = if files[0] == repeated {
            "repeats the secret"
        } else if files[0]["bytes"].as_u64() > Some(bounds().body_bytes as u64) {
            "bound"
        } else {
            "attachment"
        };
        assert!(fault.detail.unwrap().contains(expected), "{files}");
    }
}

#[tokio::test]
async fn tool_6_settled_and_recovered_outcomes_store_the_same_attachment() {
    use std::sync::Mutex;

    #[derive(Default)]
    struct Saved(Mutex<Vec<FileRef>>);

    impl Files for Saved {
        fn put(
            &self,
            bytes: Vec<u8>,
            media_type: Option<String>,
        ) -> BoxFuture<'_, Result<FileRef, Fault>> {
            let file = FileRef {
                digest: Digest::of(&bytes),
                bytes: bytes.len() as u64,
                media_type,
            };
            self.0.lock().unwrap().push(file.clone());
            Box::pin(async move { Ok(file) })
        }

        fn read(&self, _: &Digest) -> Result<Vec<u8>, Fault> {
            unreachable!("the call passes no files")
        }
    }

    let body = include_str!("../../records/examples/ToolOutcome.attachment.json");
    let serving = |bytes: Vec<Vec<u8>>| {
        routed(vec![
            (
                format!("/calls/call-1/attachments/{}", Digest::of(SAMPLE)),
                bytes,
            ),
            ("/calls".into(), vec![raw("200 OK", body.as_bytes())]),
        ])
    };
    let saved = Saved::default();
    let made = Made::new("call-1", "show_sample");
    let call = Call {
        observations: None,
        ifc: None,
        files: &saved,
        ..made.call()
    };
    let expected: ToolOutcome = serde_json::from_str(body).unwrap();
    let file = FileRef {
        digest: Digest::of(SAMPLE),
        bytes: SAMPLE.len() as u64,
        media_type: Some("image/png".into()),
    };
    let served = provider(serving(vec![raw("200 OK", SAMPLE)]).await, SECRET).unwrap();
    assert_eq!(served.settled(call).await.unwrap(), expected);
    assert_eq!(served.outcome(call).await.unwrap(), Some(expected));
    assert_eq!(*saved.0.lock().unwrap(), [file.clone(), file]);

    // A request for the bytes that is dropped fails the call, or the wait on
    // it, with the reason, and is not sent again, though the endpoint would
    // serve the bytes to a later request.
    for wait in [false, true] {
        let dropped = provider(
            serving(vec![Vec::new(), raw("200 OK", SAMPLE)]).await,
            SECRET,
        )
        .unwrap();
        let fault = if wait {
            dropped.settled(call).await.unwrap_err()
        } else {
            dropped.invoke(call).await.unwrap_err()
        };
        assert!(fault.detail.unwrap().contains("the connection failed"));
        assert_eq!(saved.0.lock().unwrap().len(), 2);
    }
    assert_eq!(saved.0.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn pending_attachments_are_rejected_before_any_file_is_written() {
    let mut body: Value = serde_json::from_str(include_str!(
        "../../records/examples/ToolOutcome.attachment.json"
    ))
    .unwrap();
    body["disposition"] = json!({"state":"pending","on":"person"});
    let address = answering(response("200 OK", &body.to_string())).await;
    let provider = provider(address, SECRET).unwrap();
    let made = Made::new("call-1", "confirm_order");
    for fault in [
        provider.invoke(made.call()).await.unwrap_err(),
        provider.outcome(made.call()).await.unwrap_err(),
    ] {
        assert!(fault.detail.unwrap().contains("pending"));
    }
}
