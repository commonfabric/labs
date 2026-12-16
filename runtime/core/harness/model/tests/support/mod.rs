//! What the tests of the model gateway share: a configuration that points
//! at a loopback address, a request the loop would make, and a server whose
//! every byte a test decides. No test sends a request anywhere but to this
//! machine, and every credential here is made up (HTEST-14).

#![allow(dead_code)]

use std::{
    collections::BTreeMap,
    io::{Read as _, Write as _},
    net::{TcpListener, TcpStream},
    num::NonZeroU32,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use harness_loop::{
    Attachments, Canceled, ContextCall, ContextItem, Fault, Gateway, GatewayFailure, Gateways,
    ModelRequest, ModelResponse, OfferedTool, Parts, Purpose,
};
use harness_model::{
    Configuration, CredentialFile, Environment, Exchange, Format as _, ModelGateways, Tap,
    WireFormat,
};
use harness_records::{
    AttemptId, Attribution, Boundary, CallId, Class, Digest, Disposition, ModelChoice, PromptRole,
    RunId, SessionId, ShownOutcome, ShownView, ToolName,
};
use serde_json::{Map, Value, json};

/// The API key of the tests. It is made up.
pub const KEY: &str = "sk-made-up-0123456789abcdef";

/// The name of the tests' gateway entry and of its model.
pub const GATEWAY: &str = "main";
pub const MODEL: &str = "example-large";

/// An environment with the variables and the time a test states.
#[derive(Default)]
pub struct Env {
    pub variables: BTreeMap<String, String>,
    pub now_ms: Mutex<u64>,
}

impl Environment for Env {
    fn variable(&self, name: &str) -> Option<String> {
        self.variables.get(name).cloned()
    }

    fn now_ms(&self) -> u64 {
        *self.now_ms.lock().unwrap()
    }
}

/// An environment whose variable `MODEL_KEY` holds [`KEY`].
pub fn keyed() -> Arc<Env> {
    Arc::new(Env {
        variables: BTreeMap::from([("MODEL_KEY".to_owned(), KEY.to_owned())]),
        now_ms: Mutex::new(1_800_000_000_000),
    })
}

/// The name of the adapter that speaks `format`.
pub fn adapter_of(format: WireFormat) -> &'static str {
    match format {
        WireFormat::CodexResponses => "codex",
        _ => "openai-compatible",
    }
}

/// The entry of a gateway at `url` that speaks `format`, with an API key
/// from the variable `MODEL_KEY`. `change` replaces members of the entry.
pub fn entry(format: WireFormat, url: &str, change: Value) -> Value {
    let mut entry = json!({
        "adapter": adapter_of(format),
        "format": format.name(),
        "address": url,
        "service": harness_records::Label::default(),
        "credential": { "kind": "api-key", "variable": "MODEL_KEY" },
        "models": { MODEL: { "context_tokens": 200000 } },
        "bounds": { "retry_delay_ms": 10 },
    });
    for (name, value) in change.as_object().cloned().unwrap_or_default() {
        entry[name] = value;
    }
    entry
}

/// A configuration whose one gateway is `entry`.
pub fn configuration(entry: Value) -> Configuration {
    serde_json::from_value(json!({ "gateways": { GATEWAY: entry } })).unwrap()
}

/// The gateways of a configuration whose one gateway is `entry`, with a
/// credential file in `home`.
pub fn gateways_in(home: &Path, entry: Value, environment: Arc<Env>) -> ModelGateways {
    ModelGateways::new(
        &configuration(entry),
        CredentialFile::new(home.join("credentials.json")),
        environment,
    )
    .unwrap()
}

/// The model of the tests' gateway entry.
pub fn model() -> ModelChoice {
    ModelChoice {
        gateway: GATEWAY.into(),
        model: MODEL.into(),
        controls: Map::new(),
        native_tools: Vec::new(),
    }
}

/// Selects the tests' model at a gateway of the adapter for `format` at
/// `url`, with an API key.
pub fn select(format: WireFormat, url: &str, change: Value) -> Arc<dyn Gateway> {
    let home = tempfile::tempdir().unwrap();
    gateways_in(home.path(), entry(format, url, change), keyed())
        .gateway(&model(), None)
        .unwrap()
}

/// The files of attachments, by digest.
#[derive(Default)]
pub struct Files(pub BTreeMap<String, Vec<u8>>);

impl Attachments for Files {
    fn read(&self, digest: &Digest) -> Result<Vec<u8>, Fault> {
        self.0.get(digest.as_str()).cloned().ok_or_else(|| Fault {
            boundary: Boundary::Store,
            class: Class::not_found(),
            message: "The attachment's file is not there.".into(),
            detail: None,
        })
    }
}

/// The parts of a response, as a follower receives them, and how often the
/// adapter said that a response had begun.
#[derive(Default)]
pub struct Heard(pub Mutex<Vec<String>>, pub std::sync::atomic::AtomicUsize);

impl Parts for Heard {
    fn arrived(&self) {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    fn text(&self, text: &str) {
        self.0.lock().unwrap().push(text.to_owned());
    }
}

impl Heard {
    /// How often the adapter said that a response had begun.
    pub fn arrived(&self) -> usize {
        self.1.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn parts(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

/// What a request refers to. A test changes the members it is about.
pub struct Ask {
    pub session: SessionId,
    pub run: RunId,
    pub attempt: AttemptId,
    pub number: u32,
    pub purpose: Purpose,
    pub model: ModelChoice,
    pub instructions: Option<String>,
    pub tools: Vec<OfferedTool>,
    pub context: Vec<ContextItem>,
    pub attribution: Attribution,
    pub files: Files,
    pub canceled: Canceled,
    pub heard: Heard,
}

impl Default for Ask {
    fn default() -> Self {
        Self {
            session: SessionId::from("session-1"),
            run: RunId::from("run-1"),
            attempt: AttemptId::from("run-1-s1-a1"),
            number: 1,
            purpose: Purpose::Step,
            model: model(),
            instructions: Some("Work in the files of the project.".into()),
            tools: vec![tool("read_file", "Reads a file of the project.")],
            context: vec![command("List the files.")],
            attribution: Attribution::default(),
            files: Files::default(),
            canceled: Canceled::new(),
            heard: Heard::default(),
        }
    }
}

impl Ask {
    pub fn request(&self) -> ModelRequest<'_> {
        ModelRequest {
            session: &self.session,
            run: &self.run,
            attempt: &self.attempt,
            number: NonZeroU32::new(self.number).unwrap(),
            purpose: self.purpose,
            model: &self.model,
            instructions: self.instructions.as_deref(),
            tools: &self.tools,
            context: &self.context,
            attribution: &self.attribution,
            attachments: &self.files,
            canceled: &self.canceled,
        }
    }

    /// Makes one attempt.
    pub async fn send(&self, gateway: &dyn Gateway) -> Result<ModelResponse, GatewayFailure> {
        gateway.send(self.request(), &self.heard).await
    }
}

/// A tool a request offers.
pub fn tool(name: &str, description: &str) -> OfferedTool {
    OfferedTool {
        name: ToolName::new(name).unwrap(),
        description: description.into(),
        input_schema: json!({
            "type": "object",
            "properties": { "path": { "type": "string" } },
            "required": ["path"],
        }),
    }
}

pub fn command(text: &str) -> ContextItem {
    ContextItem::Prompt {
        role: PromptRole::DirectCommand,
        text: text.into(),
        attachments: Vec::new(),
    }
}

pub fn prompt(role: PromptRole, text: &str) -> ContextItem {
    ContextItem::Prompt {
        role,
        text: text.into(),
        attachments: Vec::new(),
    }
}

/// A part of a prompt that is an image, as the loop passes it.
pub fn image(role: PromptRole, digest: &str) -> ContextItem {
    ContextItem::Prompt {
        role,
        text: String::new(),
        attachments: vec![harness_records::Attachment {
            digest: Digest::new(digest).unwrap(),
            media_type: "image/png".into(),
            bytes: 19,
        }],
    }
}

/// A response of the model in a context, as the loop keeps it: the calls
/// with the identifiers the loop gave them.
pub fn said(response: &ModelResponse, calls: &[&str]) -> ContextItem {
    ContextItem::Model {
        text: response.text.clone(),
        calls: response
            .calls
            .iter()
            .zip(calls)
            .map(|(call, id)| ContextCall {
                call: CallId::from(*id),
                tool: call.tool.clone(),
                input: call.input.clone(),
            })
            .collect(),
        continuation: response.continuation.clone(),
    }
}

/// The result of a call.
pub fn result(call: &str, tool: &str, text: &str) -> ContextItem {
    outcome(call, tool, Disposition::Ok, text)
}

pub fn outcome(call: &str, tool: &str, disposition: Disposition, text: &str) -> ContextItem {
    ContextItem::Outcome {
        call: CallId::from(call),
        tool: tool.into(),
        outcome: ShownOutcome {
            disposition,
            view: Some(ShownView {
                text: text.into(),
                fields: None,
                attachments: Vec::new(),
                cut: None,
            }),
        },
    }
}

/// Every text of a failure that a person, a log, or a record can come to
/// hold: its members and its `Debug` form.
pub fn failure_text(failure: &GatewayFailure) -> String {
    format!(
        "{} {} {failure:?}",
        failure.message,
        failure.detail.as_deref().unwrap_or_default()
    )
}

/// One request a [`Server`] received.
#[derive(Clone, Debug)]
pub struct Seen {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

/// What a [`Server`] does with a connection after it read a request.
pub enum Act {
    /// Writes these bytes.
    Write(Vec<u8>),
    /// Waits this long.
    Wait(Duration),
    /// Keeps the connection open, sending nothing, until the peer closes
    /// it, and then says so on the server's `closed` list.
    UntilClosed,
}

/// The whole of a response with a body of a known length.
pub fn whole(status: u16, headers: &[(&str, &str)], body: &str) -> Vec<Act> {
    let mut head = format!(
        "HTTP/1.1 {status} Status\r\ncontent-length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    vec![Act::Write(
        format!("{head}connection: close\r\n\r\n{body}").into_bytes(),
    )]
}

/// A JSON response.
pub fn json_response(status: u16, body: &Value) -> Vec<Act> {
    whole(
        status,
        &[("content-type", "application/json")],
        &body.to_string(),
    )
}

/// The head of a stream of server-sent events, which the bytes of its
/// events follow until the connection closes.
pub fn stream_head() -> Act {
    Act::Write(
        b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n".to_vec(),
    )
}

/// One server-sent event.
pub fn event(data: &Value) -> Act {
    Act::Write(format!("data: {data}\n\n").into_bytes())
}

type Respond = dyn Fn(usize, &Seen) -> Vec<Act> + Send + Sync;

/// A server on a loopback address whose response to each request a test
/// decides, byte by byte.
pub struct Server {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
    closed: Arc<Mutex<Vec<usize>>>,
}

fn read_request(stream: &mut TcpStream) -> Option<Seen> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    let end = loop {
        if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break end;
        }
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(read) => bytes.extend_from_slice(&buffer[..read]),
        }
    };
    let head = String::from_utf8_lossy(&bytes[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?.to_owned(), first.next()?.to_owned());
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    let mut body = bytes[end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(read) => body.extend_from_slice(&buffer[..read]),
        }
    }
    Some(Seen {
        method,
        target,
        headers,
        body,
    })
}

impl Server {
    /// Starts a server. `respond` is given the number of the request, from
    /// 0, and the request.
    pub fn start(respond: impl Fn(usize, &Seen) -> Vec<Act> + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let closed = Arc::new(Mutex::new(Vec::new()));
        let respond: Arc<Respond> = Arc::new(respond);
        let (all, ended) = (seen.clone(), closed.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let (all, ended, respond) = (all.clone(), ended.clone(), respond.clone());
                std::thread::spawn(move || {
                    let Some(request) = read_request(&mut stream) else {
                        return;
                    };
                    let number = {
                        let mut all = all.lock().unwrap();
                        all.push(request.clone());
                        all.len() - 1
                    };
                    for act in respond(number, &request) {
                        match act {
                            Act::Write(bytes) => {
                                if stream
                                    .write_all(&bytes)
                                    .and_then(|()| stream.flush())
                                    .is_err()
                                {
                                    // A write fails once the peer has
                                    // closed the connection.
                                    ended.lock().unwrap().push(number);
                                    return;
                                }
                            }
                            Act::Wait(time) => std::thread::sleep(time),
                            Act::UntilClosed => {
                                let mut buffer = [0u8; 64];
                                while !matches!(stream.read(&mut buffer), Ok(0) | Err(_)) {}
                                ended.lock().unwrap().push(number);
                                return;
                            }
                        }
                    }
                });
            }
        });
        Self { port, seen, closed }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    /// Waits until the server saw that the peer closed the connection of
    /// request `number`: at an [`Act::UntilClosed`], or at a write that
    /// failed.
    pub fn wait_for_close(&self, number: usize, limit: Duration) -> bool {
        let started = std::time::Instant::now();
        while started.elapsed() < limit {
            if self.closed.lock().unwrap().contains(&number) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }
}

/// A tap that keeps each exchange.
#[derive(Default)]
pub struct Kept(pub Mutex<Vec<Exchange>>);

impl Tap for Kept {
    fn exchange(&self, exchange: &Exchange) {
        self.0.lock().unwrap().push(exchange.clone());
    }
}

/// A token in the form of a JWT whose claims name `account`. It is made up
/// and signed by nobody.
pub fn token(account: &str, mark: &str) -> String {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    let claims = json!({
        "https://api.openai.com/auth": { "chatgpt_account_id": account },
        "mark": mark,
    });
    format!(
        "{}.{}.made-up-signature-{mark}",
        URL_SAFE_NO_PAD.encode("{\"alg\":\"none\"}"),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

/// The body of a token response of a sign-in service.
pub fn tokens(account: &str, mark: &str, expires_in: u64) -> Value {
    json!({
        "access_token": token(account, &format!("access-{mark}")),
        "refresh_token": format!("made-up-refresh-{mark}"),
        "id_token": token(account, &format!("identity-{mark}")),
        "expires_in": expires_in,
    })
}

/// The fields of a form body.
pub fn form(body: &[u8]) -> BTreeMap<String, String> {
    String::from_utf8_lossy(body)
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (name.to_owned(), unescape(value)))
        .collect()
}

fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            decoded.push(u8::from_str_radix(&text[at + 1..at + 3], 16).unwrap());
            at += 3;
        } else {
            decoded.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(decoded).unwrap()
}

/// The entry of a Codex gateway at `url` whose sign-in service is at
/// `sign_in`, with the sign-in of `alice`.
pub fn codex_entry(url: &str, sign_in: &str, change: Value) -> Value {
    let mut change = change;
    let mut entry = json!({
        "credential": { "kind": "sign-in", "owner": "alice" },
        "sign_in": { "address": sign_in, "client_id": "app_made_up", "callback_port": 0 },
    });
    for (name, value) in change
        .as_object_mut()
        .map(std::mem::take)
        .unwrap_or_default()
    {
        entry[name] = value;
    }
    self::entry(WireFormat::CodexResponses, url, entry)
}

/// Signs `owner` in at the tests' gateway: starts a sign-in in a browser,
/// reads the redirect a browser would make, and stores the tokens the
/// sign-in service returns for the code.
pub async fn sign_in(gateways: &ModelGateways, owner: &str) {
    let service = gateways.sign_in(GATEWAY).unwrap();
    let authorization = service.authorization().await.unwrap();
    let state = authorization
        .url
        .split('&')
        .find_map(|pair| pair.strip_prefix("state="))
        .unwrap();
    let code = authorization
        .code(&format!("/auth/callback?code=made-up-code&state={state}"))
        .unwrap();
    let tokens = service.exchange(&authorization, &code).await.unwrap();
    gateways
        .store_sign_in(GATEWAY, owner, tokens)
        .await
        .unwrap();
}

/// How long a test waits for something an adapter does. Each wait ends on
/// what it waits for.
const WAIT: Duration = Duration::from_secs(60);

/// Waits until `state` returns at least `count`. A wait that passes its
/// bound fails the test with what it last saw.
pub async fn until_at_least(count: usize, state: impl Fn() -> usize) {
    let started = std::time::Instant::now();
    loop {
        let seen = state();
        if seen >= count {
            return;
        }
        assert!(
            started.elapsed() < WAIT,
            "the test waited {WAIT:?} for {count}, and last saw {seen}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
