//! Drives durable effects over loopback. The peer controls the exact HTTP
//! boundaries and can hold the stream open between dispatcher ticks.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::Command,
    time::Duration,
};

use axum::http::{HeaderMap, HeaderValue, Method, header::AUTHORIZATION};
use commonfabric_core_exec::outbox::{
    Failure, OutboxCheck, OutboxRequest, OutboxResponse, Recipient, RequestId, SinkId, SinkSpec,
    State,
};
use commonfabric_core_ir::identity::SiteId;
use commonfabric_core_kernel::{Atom, IntegrityAtom, Label};
use commonfabric_core_server::{
    auth::did,
    connectors::{
        Connector, OutboxDispatcher, Progress,
        http::{HttpConfig, HttpConnector, HttpRequest, HttpResponse},
        model::ModelConnector,
    },
};
use commonfabric_core_store::{
    binding::Store,
    events::{AdmissionConfig, EventAdmission, EventTarget, PrincipalId, pending_internal},
    labels::LabelStore,
    log::EventOutcome,
    members::{Role, Subject},
    sequencer::{BatchLimits, BatchOptions, EventOverlay, QueuedEvent, Sequencer},
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

const OWNER: PrincipalId = PrincipalId([1; 32]);
const SINK: SinkId = [3; 32];
const NOW: i64 = 1000;
const END: i64 = NOW + 30_000;
const AUTH: &str = "Bearer host-only-token";

fn label() -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(did(&OWNER.0))]],
        integrity: vec![IntegrityAtom::PolicyCertified {
            policy_id: "provider".into(),
            enforcer: None,
        }],
    }
}

fn sinks() -> BTreeMap<SinkId, SinkSpec> {
    BTreeMap::from([(
        SINK,
        SinkSpec {
            sink_id: SINK,
            integrity: label().integrity,
            repeatable: true,
            idempotent: true,
            max_retries: 0,
            max_requests: 64,
            max_response_bytes: 4096,
            recipient: Recipient::Service,
        },
    )])
}

fn open(dir: &Path) -> OutboxDispatcher {
    OutboxDispatcher::open(Store::open(dir.join("space")).unwrap(), sinks()).unwrap()
}

struct Effect {
    d: OutboxDispatcher,
    id: RequestId,
    dir: TempDir,
}

impl Effect {
    /// Commits a request that only its person may read.
    fn commit(payload: Vec<u8>) -> Self {
        Self::labeled(payload, 1)
    }

    fn labeled(payload: Vec<u8>, request_label: u32) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        store
            .set_member(Subject::Principal(OWNER), Some(Role::Owner))
            .unwrap();
        LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| {
                tx.intern_class(Label {
                    confidentiality: label().confidentiality,
                    ..Default::default()
                })
            })
            .unwrap();
        let target = EventTarget {
            instance: [6; 32],
            handler: 7,
            owning_row: None,
        };
        let mut admission =
            EventAdmission::open(store, AdmissionConfig::default(), 0, |_| Ok(())).unwrap();
        admission.admit(OWNER, target, None, NOW, NOW).unwrap();
        drop(admission);
        let mut d = open(dir.path());
        let request = OutboxRequest {
            sink_id: SINK,
            person: OWNER,
            site: SiteId([5; 32]),
            ordinal: 0,
            payload_bytes: payload,
            replay_key: vec![],
            request_label,
            expires_at_ms: END,
            response_role: None,
            response_plan: None,
            response_target: target,
        };
        let event = QueuedEvent {
            ingress: 1,
            principal: OWNER.0,
            target: vec![6; 32],
            retry_key: None,
            plan_hash: [7; 32],
            arguments: vec![],
            evidence: None,
            admitted_at_ms: NOW,
            random_seed: [8; 32],
            provenance: None,
        };
        let check = OutboxCheck { sinks: &sinks() };
        let mut seq = Sequencer::open(d.store_mut(), BatchLimits::default()).unwrap();
        let report = check
            .submit(
                &mut seq,
                vec![event],
                BatchOptions {
                    coarse_time_ms: NOW,
                    ..Default::default()
                },
                |_, _| {
                    Ok((
                        EventOverlay::new(EventOutcome::Accepted(vec![])),
                        vec![request.clone()],
                    ))
                },
            )
            .unwrap();
        assert_eq!(report.accepted, 1);
        let id = report.outbox[0].idempotency_key;
        assert_eq!(d.outbox().ready().unwrap(), [id]);
        assert_eq!(
            d.outbox().request(id).unwrap().unwrap().payload_bytes,
            request.payload_bytes
        );
        Self { d, id, dir }
    }

    fn restart(self) -> Self {
        drop(self.d);
        Self {
            d: open(self.dir.path()),
            ..self
        }
    }

    /// From now on everyone can read what the service receives. The space has
    /// this role for everyone.
    fn publish(&mut self, everyone: Option<Role>) {
        self.d.sinks_mut().get_mut(&SINK).unwrap().recipient = Recipient::Everyone;
        let store = self.d.store_mut();
        store.set_member(Subject::Everyone, everyone).unwrap();
    }

    fn dispatch(&mut self, connector: &mut dyn Connector) {
        self.d.dispatch(connector, NOW).unwrap();
    }

    // next_frame is the nonblocking host tick. Yield to the socket task
    // between ticks and keep the logical clock fixed.
    async fn next(&mut self, connector: &dyn Connector) -> Progress {
        loop {
            match self.d.next_frame(self.id, connector, NOW).unwrap() {
                Progress::Pending => tokio::task::yield_now().await,
                Progress::Chunk(bytes, stamp) => {
                    assert_eq!(stamp, label());
                    assert!(self.d.outbox().response(self.id).unwrap().is_none());
                    assert!(self.d.outbox().egress(self.id, 1).unwrap().is_none());
                    return Progress::Chunk(bytes, stamp);
                }
                Progress::End => return Progress::End,
            }
        }
    }

    fn outcome(&self) -> OutboxResponse {
        let outbox = self.d.outbox();
        assert!(outbox.ready().unwrap().is_empty());
        let event = outbox.response(self.id).unwrap().unwrap();
        let pending = outbox
            .store()
            .reader()
            .unwrap()
            .read(pending_internal)
            .unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].event.ingress(), event.ingress);
        let labels = LabelStore::open(outbox.store()).unwrap();
        let stamp = labels.class_shape(event.label).unwrap();
        assert_eq!(stamp.integrity(), label().integrity);
        // The answer has the readers of its request.
        let request = outbox.request(self.id).unwrap().unwrap();
        let asked = labels.class_shape(request.request_label);
        let readers = asked.map_or(&[][..], |label| label.confidentiality());
        assert_eq!(stamp.confidentiality(), readers);
        event.response
    }

    async fn finish(&mut self, connector: &dyn Connector) -> Vec<u8> {
        assert_eq!(self.next(connector).await, Progress::End);
        let OutboxResponse::Ok(bytes) = self.outcome() else {
            panic!("expected a response")
        };
        assert!(connector.decodes(&bytes));
        assert_eq!(
            self.d
                .outbox()
                .egress(self.id, 1)
                .unwrap()
                .unwrap()
                .response,
            OutboxResponse::Ok(bytes.clone())
        );
        bytes
    }
}

fn config(url: &str) -> HttpConfig {
    HttpConfig {
        name: "test".into(),
        sink_id: SINK,
        url: url.parse().unwrap(),
        headers: HeaderMap::from_iter([(AUTHORIZATION, HeaderValue::from_static(AUTH))]),
        idempotency_header: "x-request-key".parse().unwrap(),
        timeout: Duration::from_secs(30),
        max_response_bytes: 4096,
    }
}

struct Peer(TcpListener);

impl Peer {
    async fn bind() -> Self {
        Self(TcpListener::bind("127.0.0.1:0").await.unwrap())
    }

    fn config(&self, path: &str) -> HttpConfig {
        config(&format!("http://{}{path}", self.0.local_addr().unwrap()))
    }

    fn http(&self) -> HttpConnector {
        listing(HttpConnector::new(
            self.config("/"),
            vec![Method::GET, Method::POST],
        ))
    }

    fn model(&self) -> ModelConnector {
        ModelConnector::new(
            self.config("/generate"),
            vec!["small".into(), "large".into()],
            None,
        )
        .unwrap()
    }

    async fn receive(&self, id: RequestId, path: &str, expected: &[u8]) -> (TcpStream, String) {
        let (stream, _) = self.0.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut first = String::new();
        reader.read_line(&mut first).await.unwrap();
        assert_eq!(first, format!("POST {path} HTTP/1.1\r\n"));
        let mut headers = BTreeMap::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            if line == "\r\n" {
                break;
            }
            let (name, value) = line.trim_end().split_once(": ").unwrap();
            assert!(
                headers
                    .insert(name.to_ascii_lowercase(), value.to_owned())
                    .is_none()
            );
        }
        assert_eq!(headers["host"], self.0.local_addr().unwrap().to_string());
        assert_eq!(headers["authorization"], AUTH);
        assert_eq!(headers["x-request-key"], hex::encode(id));
        assert_eq!(headers["content-length"], expected.len().to_string());
        assert_eq!(headers["content-type"], "application/json");
        let mut body = vec![0; expected.len()];
        reader.read_exact(&mut body).await.unwrap();
        assert_eq!(body, expected);
        (
            reader.into_inner(),
            headers.remove("x-request-key").unwrap(),
        )
    }
}

/// A binding that returns the headers of `fetch`.
fn listing(connector: Result<HttpConnector, Failure>) -> HttpConnector {
    let names = ["Content-Type", "Link", "Retry-After"].map(String::from);
    connector.unwrap().with_response_headers(names).unwrap()
}

fn fetch() -> Vec<u8> {
    HttpRequest {
        method: "POST".into(),
        path: "/items?q=one".into(),
        headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
        response_headers: ["content-type", "link", "retry-after"]
            .map(String::from)
            .into(),
    }
    .encode(b"{}")
}

fn generate() -> Vec<u8> {
    br#"{"prompt":"test"}"#.to_vec()
}

const MODEL_BODY: &[u8] = br#"{"max_completion_tokens":16384,"messages":[{"content":"test","role":"user"}],"model":"small"}"#;

/// The event of a stream with this part of the text.
fn part(text: &str) -> String {
    let choice = json!({ "delta": { "content": text }, "index": 0 });
    format!("data: {}\n\n", json!({ "choices": [choice] }))
}

/// The complete answer of a model.
fn completion(text: &str) -> String {
    let message = json!({ "content": text, "role": "assistant" });
    json!({ "choices": [{ "finish_reason": "stop", "message": message }] }).to_string()
}

async fn chunk(socket: &mut TcpStream, bytes: &[u8]) {
    socket
        .write_all(format!("{:x}\r\n", bytes.len()).as_bytes())
        .await
        .unwrap();
    socket.write_all(bytes).await.unwrap();
    socket.write_all(b"\r\n").await.unwrap();
}

#[tokio::test]
async fn fetch_commits_one_encoded_response_after_a_deduplicated_restart() {
    if let Some(dir) = std::env::var_os("CONNECTOR_CRASH_DIR") {
        let mut dispatcher = open(Path::new(&dir));
        let mut http = listing(HttpConnector::new(
            config(&std::env::var("CONNECTOR_URL").unwrap()),
            vec![Method::POST],
        ));
        let id = dispatcher.outbox().ready().unwrap()[0];
        dispatcher.dispatch(&mut http, NOW).unwrap();
        loop {
            match dispatcher.next_frame(id, &http, NOW).unwrap() {
                Progress::Pending => tokio::task::yield_now().await,
                Progress::Chunk(..) => std::process::exit(79),
                Progress::End => panic!("unexpected settlement"),
            }
        }
    }
    let peer = Peer::bind().await;
    let Effect { d, id, dir } = Effect::commit(fetch());
    drop(d);
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap()])
        .env("CONNECTOR_CRASH_DIR", dir.path())
        .env("CONNECTOR_URL", peer.config("/").url.to_string())
        .spawn()
        .unwrap();
    let (mut first, key) = peer.receive(id, "/items?q=one", b"{}").await;
    let mut executed = BTreeSet::from([key]);
    first
        .write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 5\r\n\r\nabc")
        .await
        .unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(79));
    let mut effect = Effect {
        d: open(dir.path()),
        id,
        dir,
    };
    assert_eq!(
        effect.d.outbox().request(id).unwrap().unwrap().state,
        State::Reserved
    );
    assert!(effect.d.outbox().egress(id, 1).unwrap().is_none());
    let mut connector = peer.http();
    effect.dispatch(&mut connector);
    let (mut socket, key) = peer.receive(id, "/items?q=one", b"{}").await;
    assert!(!executed.insert(key));
    socket.write_all(b"HTTP/1.1 201 Created\r\nContent-Type: application/octet-stream\r\nX-Author: Jos\xc3\xa9\r\nRetry-After: \xe9\r\nLink: </2>; rel=\"next\"\r\nETag: \"unlisted\"\r\nlink: </9>; rel=\"last\"\r\nSet-Cookie: host-only-token\r\nAuthorization: Bearer host-only-token\r\nTransfer-Encoding: chunked\r\n\r\n").await.unwrap();
    for bytes in [b"abc".as_slice(), b"\xff\0"] {
        chunk(&mut socket, bytes).await;
        assert_eq!(
            effect.next(&connector).await,
            Progress::Chunk(bytes.to_vec(), label())
        );
    }
    chunk(&mut socket, b"").await;
    let bytes = effect.finish(&connector).await;
    let (head, body) = HttpResponse::decode(&bytes).unwrap();
    assert_eq!(head.status, 201);
    assert_eq!(
        head.headers,
        BTreeMap::from([
            ("content-type".into(), "application/octet-stream".into()),
            (
                "link".into(),
                r#"</2>; rel="next", </9>; rel="last""#.into()
            ),
            ("retry-after".into(), "é".into()),
        ])
    );
    assert_eq!(body, b"abc\xff\0");
    assert_eq!(effect.restart().outcome(), OutboxResponse::Ok(bytes));
    assert_eq!(executed.len(), 1);
}

#[tokio::test]
async fn model_reuses_the_key_on_retry_and_commits_a_canonical_object() {
    let peer = Peer::bind().await;
    let mut connector = peer.model();
    let closed = json!({
        "additionalProperties": false, "properties": { "a": { "type": "boolean" } },
        "required": ["a"], "type": "object",
    });
    let payload =
        json!({ "maxTokens": 9, "prompt": "test", "schema": closed, "system": "Be short" });
    let expected = json!({
        "max_completion_tokens": 9,
        "messages": [
            { "content": "Be short", "role": "system" },
            { "content": "test", "role": "user" },
        ],
        "model": "small",
        "response_format": {
            "json_schema": { "name": "answer", "schema": closed, "strict": true },
            "type": "json_schema",
        },
    });
    let expected = expected.to_string();
    let expected = expected.as_bytes();
    let mut effect = Effect::commit(payload.to_string().into_bytes());
    effect.d.sinks_mut().get_mut(&SINK).unwrap().max_retries = 1;
    effect.dispatch(&mut connector);
    let (socket, first) = peer.receive(effect.id, "/generate", expected).await;
    drop(socket);
    assert_eq!(effect.next(&connector).await, Progress::End);
    let attempt = effect.d.outbox().egress(effect.id, 1).unwrap().unwrap();
    assert_eq!(attempt.response, OutboxResponse::Error(Failure::Closed));
    assert!(attempt.retry);
    effect.dispatch(&mut connector);
    let (mut socket, second) = peer.receive(effect.id, "/generate", expected).await;
    assert_eq!(first, second);
    let body = completion(r#"{ "z": [2], "a": true }"#);
    socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
    assert_eq!(effect.next(&connector).await, Progress::End);
    assert_eq!(
        effect.outcome(),
        OutboxResponse::Ok(br#"{"a":true,"z":[2]}"#.to_vec())
    );
}

#[tokio::test]
async fn model_streams_labeled_deltas_before_the_next_event_and_settles_once() {
    let peer = Peer::bind().await;
    let mut connector = peer.model();
    let payload = br#"{"messages":[{"content":"hi","role":"user"}],"model":"large","stream":true}"#;
    let mut effect = Effect::commit(payload.to_vec());
    effect.dispatch(&mut connector);
    let sent = br#"{"max_completion_tokens":16384,"messages":[{"content":"hi","role":"user"}],"model":"large","stream":true}"#;
    let (mut socket, _) = peer.receive(effect.id, "/generate", sent).await;
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nTransfer-Encoding: chunked\r\n\r\n";
    socket.write_all(head.as_bytes()).await.unwrap();
    let role = r#"data: {"choices":[{"delta":{"role":"assistant"}}]}"#;
    let first = format!(": keepalive\r\n{role}\r\n\r\n{}", part("Hé"));
    let (left, right) = first.as_bytes().split_at(first.find('é').unwrap() + 1);
    chunk(&mut socket, left).await;
    chunk(&mut socket, right).await;
    assert_eq!(
        effect.next(&connector).await,
        Progress::Chunk("Hé".as_bytes().to_vec(), label())
    );
    let usage = r#"data: {"choices":[],"usage":{"total_tokens":2}}"#;
    let second = format!("{}{usage}\n\ndata: [DONE]\n\n", part("llo"));
    chunk(&mut socket, second.as_bytes()).await;
    assert_eq!(
        effect.next(&connector).await,
        Progress::Chunk(b"llo".to_vec(), label())
    );
    chunk(&mut socket, b"").await;
    let bytes = effect.finish(&connector).await;
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"text":"Héllo"})
    );
}

/// The page reads an error that a second try would not change, and not the part
/// of the text that the filter let through.
#[tokio::test]
async fn an_answer_that_a_filter_stopped_is_not_an_answer() {
    let peer = Peer::bind().await;
    let mut connector = peer.model();
    let whole = completion("Once upon").replace("stop", "content_filter");
    let empty = json!({
        "choices": [{ "finish_reason": "content_filter", "message": { "content": null } }],
    });
    let end = json!({ "choices": [{ "delta": {}, "finish_reason": "content_filter" }] });
    for (kind, answer) in [
        ("application/json", whole),
        ("application/json", empty.to_string()),
        (
            "text/event-stream",
            format!("{}data: {end}\n\ndata: [DONE]\n\n", part("Once upon")),
        ),
        ("text/event-stream", format!("data: {end}\n\n")),
    ] {
        let mut effect = Effect::commit(generate());
        effect.dispatch(&mut connector);
        let (mut socket, _) = peer.receive(effect.id, "/generate", MODEL_BODY).await;
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n",
            answer.len()
        );
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(answer.as_bytes()).await.unwrap();
        while effect.next(&connector).await != Progress::End {}
        let expected = OutboxResponse::Error(Failure::Destination);
        assert_eq!(effect.outcome(), expected, "{answer}");
    }
}

/// The request that states its own limit asked for a text of that length.
#[tokio::test]
async fn a_text_that_ends_at_the_default_limit_is_not_an_answer() {
    let peer = Peer::bind().await;
    let mut connector = peer.model();
    let body = completion("Once upon").replace("stop", "length");
    let part = part("Once upon").replace("\"index\"", "\"finish_reason\":\"length\",\"index\"");
    let answers = [
        ("application/json", body),
        ("text/event-stream", format!("{part}data: [DONE]\n\n")),
    ];
    for (kind, answer) in answers {
        for limit in [None, Some(2)] {
            let mut payload = json!({ "prompt": "test" });
            let mut sent: Value = serde_json::from_slice(MODEL_BODY).unwrap();
            if let Some(limit) = limit {
                payload["maxTokens"] = json!(limit);
                sent["max_completion_tokens"] = json!(limit);
            }
            let mut effect = Effect::commit(payload.to_string().into_bytes());
            effect.dispatch(&mut connector);
            let sent = sent.to_string();
            let (mut socket, _) = peer.receive(effect.id, "/generate", sent.as_bytes()).await;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n",
                answer.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(answer.as_bytes()).await.unwrap();
            while effect.next(&connector).await != Progress::End {}
            let expected = match limit {
                None => OutboxResponse::Error(Failure::Decode),
                Some(_) => OutboxResponse::Ok(br#"{"text":"Once upon"}"#.to_vec()),
            };
            assert_eq!(effect.outcome(), expected, "{kind} {limit:?}");
        }
    }
}

/// A gateway can choose the provider by a header.
#[tokio::test]
async fn a_header_repeats_the_model_and_an_open_schema_is_not_strict() {
    let peer = Peer::bind().await;
    let header = Some("x-model".parse().unwrap());
    let models = vec!["small".into()];
    let mut connector = ModelConnector::new(peer.config("/generate"), models, header).unwrap();
    let optional = json!({
        "additionalProperties": false, "properties": { "a": { "type": "string" } },
        "type": "object",
    });
    let others = json!({
        "properties": { "a": { "type": "string" } }, "required": ["a"], "type": "object",
    });
    let misnamed = json!({
        "additionalProperties": false, "properties": { "a": { "type": "string" } },
        "required": ["b"], "type": "object",
    });
    for schema in [optional, others, misnamed] {
        let payload = json!({ "prompt": "test", "schema": schema }).to_string();
        let mut effect = Effect::commit(payload.into_bytes());
        effect.dispatch(&mut connector);
        let (socket, _) = peer.0.accept().await.unwrap();
        let mut lines = BufReader::new(socket).lines();
        let mut head = vec![];
        while let Some(line) = lines
            .next_line()
            .await
            .unwrap()
            .filter(|line| !line.is_empty())
        {
            head.push(line);
        }
        assert!(head.contains(&"x-model: small".into()), "{head:?}");
        let length = head
            .iter()
            .find_map(|line| line.strip_prefix("Content-Length: "));
        let mut body = vec![0; length.unwrap().parse().unwrap()];
        lines.get_mut().read_exact(&mut body).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body["response_format"]["json_schema"]["strict"], false,
            "{schema}"
        );
    }
}

/// A model can refuse what it cannot do, such as an answer to a schema. Then the
/// page reads another error than for a service that is down for the moment.
#[tokio::test]
async fn a_request_that_the_service_refuses_is_not_reported_as_an_outage() {
    let peer = Peer::bind().await;
    let mut connector = peer.model();
    for (status, reason) in [
        ("400 Bad Request", Failure::Destination),
        ("404 Not Found", Failure::Destination),
        ("408 Request Timeout", Failure::Closed),
        ("429 Too Many Requests", Failure::Closed),
        ("500 Internal Server Error", Failure::Closed),
        ("302 Found", Failure::Closed),
    ] {
        let mut effect = Effect::commit(generate());
        effect.dispatch(&mut connector);
        let (mut socket, _) = peer.receive(effect.id, "/generate", MODEL_BODY).await;
        let answer = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n");
        socket.write_all(answer.as_bytes()).await.unwrap();
        assert_eq!(effect.next(&connector).await, Progress::End);
        assert_eq!(effect.outcome(), OutboxResponse::Error(reason), "{status}");
    }
}

fn refused(connector: &mut dyn Connector, payload: Vec<u8>, reason: Failure) {
    let mut effect = Effect::commit(payload);
    if reason == Failure::Denied {
        effect.publish(Some(Role::Reader));
    }
    effect.dispatch(connector);
    assert_eq!(
        effect
            .d
            .outbox()
            .request(effect.id)
            .unwrap()
            .unwrap()
            .attempt,
        0
    );
    assert_eq!(effect.outcome(), OutboxResponse::Error(reason));
}

/// Everybody could read the space when the request was made.
#[tokio::test]
async fn a_service_of_everyone_gets_nothing_from_a_space_that_became_private() {
    let peer = Peer::bind().await;
    let mut http = peer.http();
    for reader in [Some(Role::Reader), None] {
        let mut effect = Effect::labeled(fetch(), 0);
        effect.publish(reader);
        effect.dispatch(&mut http);
        let request = effect.d.outbox().request(effect.id).unwrap().unwrap();
        assert_eq!(request.attempt > 0, reader.is_some());
        if reader.is_none() {
            let failure = OutboxResponse::Error(Failure::Canceled);
            assert_eq!(effect.outcome(), failure);
        }
    }
}

#[tokio::test]
async fn destination_changes_and_a_private_value_stop_both_connectors_before_reservation() {
    let peer = Peer::bind().await;
    let mut http = peer.http();
    let mut model = peer.model();
    refused(&mut http, fetch(), Failure::Denied);
    refused(&mut model, generate(), Failure::Denied);
    let mut request = HttpRequest {
        method: "GET".into(),
        path: "/".into(),
        headers: BTreeMap::new(),
        response_headers: BTreeSet::new(),
    };
    for path in [
        "http://other/",
        "//other/",
        "/\\other",
        "/\r\nHost: other",
        "/%0d%0aHost:other",
        "/a#b",
    ] {
        request.path = path.into();
        assert!(!http.accepts(&request.encode(&[])));
    }
    request.path = "//other".into();
    refused(&mut http, request.encode(&[]), Failure::Destination);
    request.path = "/".into();
    for name in [
        "Host",
        "authorization",
        "connection",
        "transfer-encoding",
        "cookie",
        "content-length",
        "x-request-key",
        "X-Api-Key",
    ] {
        request.headers = BTreeMap::from([(name.into(), "other".into())]);
        let bytes = request.encode(&[]);
        assert!(!http.accepts(&bytes));
        if matches!(name, "Host" | "authorization") {
            refused(&mut http, bytes, Failure::Destination);
        }
    }
    request.headers = BTreeMap::from([("accept".into(), "text/plain\r\nHost: other".into())]);
    assert!(!http.accepts(&request.encode(&[])));
    request.headers.clear();
    for name in ["etag", "Link", "set-cookie", "www-authenticate"] {
        request.response_headers = [name.into()].into();
        assert!(!http.accepts(&request.encode(&[])), "{name}");
    }
    request.response_headers.clear();
    assert!(http.accepts(&request.encode(&[])));
    request.method = "DELETE".into();
    assert!(!http.accepts(&request.encode(&[])));
    for payload in [
        json!({"prompt":"test","url":"http://other/"}),
        json!({"prompt":"test","headers":{"Authorization":"other"}}),
        json!({"prompt":"test","apiKey":"other"}),
        json!({"prompt":"test","model":"unbound"}),
    ] {
        refused(
            &mut model,
            serde_json::to_vec(&payload).unwrap(),
            Failure::Destination,
        );
    }
    assert!(
        peer.0.into_std().unwrap().accept().unwrap_err().kind() == std::io::ErrorKind::WouldBlock
    );
}

#[tokio::test]
async fn cancellation_closes_an_in_flight_model_stream_and_records_no_partial_result() {
    let peer = Peer::bind().await;
    let mut connector = peer.model();
    let mut effect = Effect::commit(generate());
    effect.dispatch(&mut connector);
    let (mut socket, _) = peer.receive(effect.id, "/generate", MODEL_BODY).await;
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
    let response = format!("{head}{}", part("abc"));
    socket.write_all(response.as_bytes()).await.unwrap();
    assert_eq!(
        effect.next(&connector).await,
        Progress::Chunk(b"abc".to_vec(), label())
    );
    assert!(effect.d.cancel(effect.id).unwrap());
    assert_eq!(effect.next(&connector).await, Progress::End);
    assert_eq!(effect.outcome(), OutboxResponse::Error(Failure::Canceled));
    assert_eq!(socket.read(&mut [0; 1]).await.unwrap(), 0);
}

#[tokio::test]
async fn both_the_host_timeout_and_remaining_delivery_lifetime_bound_an_unresponsive_peer() {
    for host_timeout in [true, false] {
        let peer = Peer::bind().await;
        let mut config = peer.config("/");
        if host_timeout {
            config.timeout = Duration::from_millis(25);
        }
        let mut connector = listing(HttpConnector::new(config, vec![Method::POST]));
        let mut effect = Effect::commit(fetch());
        effect
            .d
            .dispatch(&mut connector, if host_timeout { NOW } else { END - 25 })
            .unwrap();
        assert_eq!(effect.next(&connector).await, Progress::End);
        assert_eq!(effect.outcome(), OutboxResponse::Error(Failure::Timeout));
    }
}

#[tokio::test]
async fn an_http_response_can_be_as_large_as_the_limit() {
    let peer = Peer::bind().await;
    let mut connector = peer.http();
    let head = br#"{"headers":{},"status":200}"#.len() + 1;
    for (size, whole) in [(3072, true), (4096 - head, true), (4097 - head, false)] {
        let mut effect = Effect::commit(fetch());
        effect.dispatch(&mut connector);
        let (mut socket, _) = peer.receive(effect.id, "/items?q=one", b"{}").await;
        let body = "a".repeat(size);
        let response = format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n\r\n{body}");
        socket.write_all(response.as_bytes()).await.unwrap();
        while let Progress::Chunk(..) = effect.next(&connector).await {}
        match effect.outcome() {
            OutboxResponse::Ok(bytes) if whole => {
                assert_eq!(HttpResponse::decode(&bytes).unwrap().1, body.as_bytes());
            }
            outcome => assert_eq!(
                (outcome, whole),
                (OutboxResponse::Error(Failure::Decode), false),
                "{size}"
            ),
        }
    }
}

/// The limit holds for the bytes that the model's server sends.
#[tokio::test]
async fn a_streamed_model_response_can_be_as_large_as_the_limit() {
    let peer = Peer::bind().await;
    let mut connector = peer.model();
    let around = 2 * part("").len();
    for (size, whole) in [(3072, true), (4096 - around, true), (4097 - around, false)] {
        let mut effect = Effect::commit(generate());
        effect.dispatch(&mut connector);
        let (mut socket, _) = peer.receive(effect.id, "/generate", MODEL_BODY).await;
        let text = "a".repeat(size);
        let (first, second) = text.split_at(size / 2);
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close";
        let response = format!("{head}\r\n\r\n{}{}", part(first), part(second));
        socket.write_all(response.as_bytes()).await.unwrap();
        drop(socket);
        while let Progress::Chunk(..) = effect.next(&connector).await {}
        let expected = if whole {
            OutboxResponse::Ok(serde_json::to_vec(&json!({ "text": text })).unwrap())
        } else {
            OutboxResponse::Error(Failure::Decode)
        };
        assert_eq!(effect.outcome(), expected, "{size}");
    }
}

#[tokio::test]
async fn malformed_and_oversized_http_responses_and_split_credential_echoes_fail_closed() {
    let peer = Peer::bind().await;
    let mut config = peer.config("/");
    config.max_response_bytes = 80;
    let mut connector = listing(HttpConnector::new(config, vec![Method::POST]));
    assert!(!connector.decodes(b"garbage"));
    // JSON has several spellings of the same text.
    for (body, passes) in [
        (r#"{"a":"\u0068ost-only"}"#, true),
        (r#"{"a":"\u0068ost-only-token"}"#, false),
        (r#"{"a":"{\"b\":\"host\\u002Donly-token\"}"}"#, false),
        ("host-only-toke\\n", true),
        ("host\\-only-token\\", false),
    ] {
        let response = format!("{{\"headers\":{{}},\"status\":200}}\n{body}");
        assert_eq!(connector.decodes(response.as_bytes()), passes, "{body}");
    }
    assert!(!connector.decodes(b"{\"headers\":{\"set-cookie\":\"a=b\"},\"status\":200}\n"));
    for reply in [
        "Content-Length: 81\r\n\r\n",
        "Content-Length: 1\x0c\r\n\r\n1",
        "X-Empty: \t \r\nContent-Length: \x0c1\r\n\r\n1",
        "Content-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n",
        "Transfer-Encoding: chunked\r\n\r\nZZ\r\n",
        "Transfer-Encoding: chunked\r\n\r\n5\r\nhost-\r\na\r\nonly-token\r\n0\r\n\r\n",
    ] {
        let mut effect = Effect::commit(fetch());
        effect.dispatch(&mut connector);
        let (mut socket, _) = peer.receive(effect.id, "/items?q=one", b"{}").await;
        socket
            .write_all(format!("HTTP/1.1 200 OK\r\n{reply}").as_bytes())
            .await
            .unwrap();
        assert_eq!(effect.next(&connector).await, Progress::End);
        assert_eq!(effect.outcome(), OutboxResponse::Error(Failure::Decode));
    }
}

#[tokio::test]
async fn model_rejects_invalid_json_malformed_events_and_reflected_tokens_without_diagnostics() {
    let peer = Peer::bind().await;
    let mut connector = peer.model();
    assert!(!connector.decodes(b"[]"));
    assert!(!connector.decodes(br#"{"text":"host-only-token"}"#));
    let echo = completion("host-only-token");
    let split = format!("{}{}", part("host-"), part("only-token"));
    let error = format!(
        "data: {}\n\n",
        json!({ "choices": [], "error": "Bearer host-only-token" })
    );
    let named = format!("event: error\n{}data: [DONE]\n\n", part("some"));
    for (mime, body) in [
        ("application/json", "broken"),
        ("application/json", "[1,2]"),
        ("application/json", r#"{"error":"Bearer host-only-token"}"#),
        (
            "application/json",
            r#"{"choices":[{"message":{"content":null}}]}"#,
        ),
        ("application/json", &echo),
        ("text/event-stream", "data: {broken}\n\n"),
        ("text/event-stream", r#"{"choices":[]}"#),
        ("text/event-stream", "data: [DONE]\n\n"),
        ("text/event-stream", &error),
        ("text/event-stream", &split),
        ("text/event-stream", &named),
        ("application/x-ndjson", r#"{"choices":[]}"#),
    ] {
        let mut effect = Effect::commit(generate());
        effect.dispatch(&mut connector);
        let (mut socket, _) = peer.receive(effect.id, "/generate", MODEL_BODY).await;
        socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        assert_eq!(effect.next(&connector).await, Progress::End);
        assert_eq!(effect.outcome(), OutboxResponse::Error(Failure::Decode));
    }
}

#[test]
fn invalid_bindings_fail_before_connecting() {
    for url in [
        "ftp://example.org/",
        "https://user@example.org/",
        "https://example.org/?key=private",
        "http://user@example.org/",
        "http://example.org/?key=private",
    ] {
        assert!(matches!(
            HttpConnector::new(config(url), vec![Method::GET]),
            Err(Failure::Destination)
        ));
    }
    let url = "http://127.0.0.1/";
    for method in [Method::CONNECT, Method::TRACE] {
        assert!(HttpConnector::new(config(url), vec![method]).is_err());
    }
    for name in [
        "Set-Cookie",
        "WWW-Authenticate",
        "Proxy-Authorization",
        "a b",
    ] {
        let connector = HttpConnector::new(config(url), vec![Method::GET]).unwrap();
        let listed = connector.with_response_headers([name.into()]);
        assert!(listed.err().unwrap().contains(name), "{name}");
    }
    // JSON writes this token in another way, so an echo would not be found.
    let mut bound = config(url);
    let token = HeaderValue::from_static(r#"Bearer a"b"#);
    bound.headers.insert(AUTHORIZATION, token);
    assert!(HttpConnector::new(bound, vec![Method::GET]).is_err());
    let mut bound = config(url);
    bound.idempotency_header = AUTHORIZATION;
    assert!(HttpConnector::new(bound, vec![Method::GET]).is_err());
    let header = |name: &str| Some(name.parse().unwrap());
    let one = vec!["small".into()];
    assert!(ModelConnector::new(config(url), vec![], None).is_err());
    assert!(ModelConnector::new(config(url), vec![" ".into()], None).is_err());
    for name in ["authorization", "x-request-key", "content-type", "host"] {
        assert!(ModelConnector::new(config(url), one.clone(), header(name)).is_err());
    }
    assert!(ModelConnector::new(config(url), one, header("x-model")).is_ok());
}

#[tokio::test]
async fn a_model_stream_above_the_wire_budget_discards_the_preview() {
    let peer = Peer::bind().await;
    let mut config = peer.config("/generate");
    config.max_response_bytes = 2 * part("a").len() - 1;
    let mut connector = ModelConnector::new(config, vec!["small".into()], None).unwrap();
    let mut effect = Effect::commit(generate());
    effect.dispatch(&mut connector);
    let (mut socket, _) = peer.receive(effect.id, "/generate", MODEL_BODY).await;
    socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n").await.unwrap();
    chunk(&mut socket, part("a").as_bytes()).await;
    assert_eq!(
        effect.next(&connector).await,
        Progress::Chunk(b"a".to_vec(), label())
    );
    chunk(&mut socket, part("b").as_bytes()).await;
    assert_eq!(effect.next(&connector).await, Progress::End);
    assert_eq!(effect.outcome(), OutboxResponse::Error(Failure::Decode));
}
