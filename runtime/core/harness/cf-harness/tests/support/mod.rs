//! A harness process over a home of its own, with the kit's scripted gateway
//! and the kit's tool endpoint, for tests that state what a scenario cannot:
//! several connections, the socket, the commands, and a changed store.

#![allow(dead_code)]

use std::{
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::Mutex,
    time::Duration,
};

use harness_kit::{
    binary::{self, Connection, Place, SUBJECT, SURFACE},
    driver::{Captures, Setup},
    endpoint::{Endpoint, EndpointScript},
    expect::Export,
    gateway::{Gateway, Script},
    http::{Address, Bind},
    names::NameTable,
    scenario::{Part, Tier, kit_base_profile, merge},
    temp::TempDir,
    wire::WireFormat,
};
use harness_records::{
    Call, ConnectParams, ConnectResult, ConnectionSecret, EventsFollowParams, ExportParams,
    IdempotencyKey, Profile, ProfileChoice, ProfileSet, ProtocolError, SessionId,
    SessionOpenParams, SessionParams, SessionResult, SessionState, TurnResult, TurnStartParams,
};
use serde_json::{Value, json};

/// A bound on a wait that ends on what it waits for.
pub const LIMIT: Duration = Duration::from_secs(60);

/// The captures of every client of a test's process, so that two clients'
/// commands are two captures (AGENT-50).
static CAPTURES: Mutex<Option<Captures>> = Mutex::new(None);

// The server's signed fixture runs the same worker built by the paired
// worker test target, alongside the row server.
pub const BINARY: &str = match option_env!("CARGO_BIN_EXE_cf-harness") {
    Some(path) => path,
    None => "cf-harness",
};

pub struct World {
    pub gateway: Gateway,
    pub endpoint: Option<Endpoint>,
    pub profile: Profile,
    pub place: Place,
    root: TempDir,
}

/// A step of the gateway's script that responds with `text`.
pub fn says(text: &str) -> Value {
    json!({ "respond": { "message": { "text": text } } })
}

/// A step that calls `tool`.
pub fn calls(tool: &str, input: Value) -> Value {
    json!({ "respond": { "message": { "calls": [{ "tool": tool, "input": input }] } } })
}

pub fn held(mut step: Value) -> Value {
    step["hold"] = json!(true);
    step
}

/// A tool endpoint with one tool that changes something and one that reads.
pub fn bakery() -> EndpointScript {
    let label = json!({ "confidentiality": [], "integrity": [] });
    let tool = |name: &str, effect: &str| {
        json!({ "name": name, "title": name, "description": format!("The kit's tool {name}."),
                "input_schema": { "type": "object" }, "effect": effect, "concurrent": false,
                "runs_in": "service", "label": label })
    };
    let returns = |name: &str, text: &str| {
        json!({ "tool": name, "outcome": { "disposition": { "state": "ok" },
                "view": { "text": [{ "text": text }] }, "label": label } })
    };
    serde_json::from_value(json!({
        "name": "bakery",
        "secret": "the-kits-endpoint-secret",
        "tools": [tool("list_flavors", "read"), tool("place_order", "change")],
        "calls": [returns("list_flavors", "rye, spelt"), returns("place_order", "placed")],
    }))
    .unwrap()
}

impl World {
    /// A world whose gateway serves `steps`. `change` is a merge patch of
    /// the kit's base profile.
    pub fn new(steps: Vec<Value>, change: Value) -> Self {
        Self::with_format(steps, change, WireFormat::Responses)
    }

    pub fn with_format(steps: Vec<Value>, change: Value, format: WireFormat) -> Self {
        Self::with(steps, change, None, Tier::First, format)
    }

    pub fn sandbox(steps: Vec<Value>, change: Value) -> Self {
        Self::with(steps, change, None, Tier::Second, WireFormat::Responses)
    }

    pub fn with_bakery(steps: Vec<Value>) -> Self {
        Self::with_endpoint(steps, bakery(), 0)
    }

    /// A world with the bakery's endpoint, where `change` is a merge patch of
    /// the kit's base profile.
    pub fn with_changed_bakery(steps: Vec<Value>, change: Value) -> Self {
        let endpoint = Some((bakery(), Duration::ZERO));
        Self::with(steps, change, endpoint, Tier::First, WireFormat::Responses)
    }

    /// A world whose endpoint holds each response for `delay` milliseconds.
    pub fn with_endpoint(steps: Vec<Value>, script: EndpointScript, delay: u64) -> Self {
        let delay = std::time::Duration::from_millis(delay);
        Self::with(
            steps,
            json!({}),
            Some((script, delay)),
            Tier::First,
            WireFormat::Responses,
        )
    }

    fn with(
        steps: Vec<Value>,
        change: Value,
        endpoint: Option<(EndpointScript, std::time::Duration)>,
        tier: Tier,
        format: WireFormat,
    ) -> Self {
        let script: Script =
            serde_json::from_value(json!({ "format": format, "steps": steps })).unwrap();
        let gateway = Gateway::start(script, NameTable::same()).unwrap();
        let endpoint = endpoint
            .map(|(script, delay)| Endpoint::start_delayed(script, Bind::Loopback, delay).unwrap());
        let root = TempDir::new("b").unwrap();
        let workspace = root.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let mut profile = serde_json::to_value(kit_base_profile().unwrap()).unwrap();
        merge(&mut profile, &change);
        if let Some(endpoint) = &endpoint {
            let Address::Loopback(address) = endpoint.address() else {
                unreachable!("the endpoint was bound to a loopback address");
            };
            profile["providers"] = json!([{
                "name": "bakery",
                "source": { "tool_endpoint": { "recipient":"deployment",
                    "connect": { "loopback": address.to_string() },
                    "secret": { "value": bakery().secret },
                } },
                "trust": "mediator", "required": true,
                "tools": ["list_flavors", "place_order"],
            }]);
        }
        let profile = binary::placed(&serde_json::from_value(profile).unwrap(), &workspace);
        let url = gateway.url();
        let place = binary::prepare(&Setup {
            tier,
            profile: &profile,
            profiles: &Default::default(),
            gateway: url.trim_end_matches('/'),
            format,
            gateways: &Default::default(),
            workspace: &workspace,
            state: root.path(),
            halt_after_events: None,
        })
        .unwrap();
        let world = Self {
            gateway,
            endpoint,
            profile,
            place,
            root,
        };
        world.write_profiles();
        world
    }

    /// Checks that model request `index` gives `reason` for a refused call.
    pub fn refused(&self, index: usize, reason: &str) {
        let asked = String::from_utf8_lossy(&self.gateway.recorded()[index].body).into_owned();
        assert!(asked.contains(reason), "{asked}");
    }

    /// Writes the profile into the home under the name `main`.
    pub fn write_profiles(&self) {
        let set = ProfileSet {
            profiles: [("main".into(), self.profile.clone())].into(),
        };
        self.write("profiles.json", &serde_json::to_value(set).unwrap());
    }

    /// Writes these profiles into the home, each under its name.
    pub fn write_named(&self, profiles: &[(&str, &harness_records::Profile)]) {
        let set = ProfileSet {
            profiles: profiles
                .iter()
                .map(|(name, profile)| ((*name).into(), (*profile).clone()))
                .collect(),
        };
        self.write("profiles.json", &serde_json::to_value(set).unwrap());
    }

    pub fn write(&self, name: &str, value: &Value) {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        std::fs::File::options()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(self.place.home().join(name))
            .unwrap()
            .write_all(value.to_string().as_bytes())
            .unwrap();
    }

    /// Changes the home's configuration by a merge patch.
    pub fn configure(&self, patch: &Value) {
        let path = self.place.home().join("configuration.json");
        let mut configuration = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        merge(&mut configuration, patch);
        self.write("configuration.json", &configuration);
    }

    pub fn command(&self, name: &str) -> Command {
        let path = match option_env!("CARGO_BIN_EXE_commonfabric-row-server") {
            Some(server) => {
                let path = Path::new(server).with_file_name(BINARY);
                assert!(
                    path.is_file(),
                    "Missing `{}`. Run `cargo build --locked --workspace --bin cf-harness` before the server worker tests.",
                    path.display()
                );
                path
            }
            None if BINARY == "cf-harness" => {
                std::env::current_exe().unwrap().with_file_name(BINARY)
            }
            None => PathBuf::from(BINARY),
        };
        binary::command(&path, &self.place, name)
    }

    pub fn output(&self, name: &str, arguments: &[&str]) -> Output {
        self.command(name).args(arguments).output().unwrap()
    }

    /// Starts `serve --stdio`.
    pub fn serve(&self) -> Serving {
        self.serve_command(self.command("serve"))
    }

    pub fn serve_command(&self, mut command: Command) -> Serving {
        let mut child = command
            .arg("--stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let connection = Connection::new(child.stdin.take().unwrap(), child.stdout.take().unwrap());
        Serving {
            child,
            client: Client { connection },
        }
    }

    /// Starts `serve` on the home's socket, and returns once it listens.
    pub fn listen(&self) -> Listening {
        use std::io::{BufRead, BufReader};
        let mut child = self
            .command("serve")
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut errors = BufReader::new(child.stderr.take().unwrap());
        let mut line = String::new();
        // A run the process could not resume may be reported first.
        while !line.contains("listening") {
            assert!(errors.read_line(&mut line).unwrap() > 0, "{line}");
        }
        std::thread::spawn(move || std::io::copy(&mut errors, &mut std::io::sink()));
        Listening {
            child,
            socket: self.place.home().join("serve.sock"),
        }
    }

    pub fn store(&self) -> PathBuf {
        self.place.home().join("store/store.sqlite")
    }

    /// A directory an export may be written to.
    pub fn export_directory(&self, name: &str) -> PathBuf {
        self.place.exports().join(name)
    }
}

/// A process that serves its standard input and output.
pub struct Serving {
    pub child: Child,
    pub client: Client,
}

impl Serving {
    /// Ends the input, and returns the status the process exits with.
    pub fn end(mut self) -> std::process::ExitStatus {
        self.client.connection.end();
        binary::exit(&mut self.child, LIMIT).unwrap()
    }

    pub fn kill(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A process that serves a socket.
pub struct Listening {
    pub child: Child,
    pub socket: PathBuf,
}

impl Listening {
    pub fn secret(&self, entry: &str) -> String {
        std::fs::read_to_string(self.secret_file(entry)).unwrap()
    }

    pub fn secret_file(&self, entry: &str) -> PathBuf {
        self.socket
            .with_file_name(format!("serve.sock.{entry}.secret"))
    }

    /// A connection that has presented nothing.
    pub fn open(&self) -> Client {
        let stream = UnixStream::connect(&self.socket).unwrap();
        Client {
            connection: Connection::new(stream.try_clone().unwrap(), stream),
        }
    }

    /// A connection that presented the secret of `entry`.
    pub fn connect(&self, entry: &str) -> Client {
        let mut client = self.open();
        client.connect(Some(self.secret(entry)), &[]).unwrap();
        client
    }

    /// Asks the process to end, and waits for it.
    pub fn terminate(mut self) -> std::process::ExitStatus {
        let sent = Command::new("kill")
            .arg(self.child.id().to_string())
            .status()
            .unwrap();
        assert!(sent.success());
        binary::exit(&mut self.child, LIMIT).unwrap()
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A caller of the control protocol.
pub struct Client {
    pub connection: Connection,
}

impl Drop for Client {
    /// Every message of every test is of its committed schema (T-RUN-8).
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert_eq!(self.connection.breaches(), Vec::<String>::new());
        }
    }
}

impl Client {
    pub fn connect(
        &mut self,
        secret: Option<String>,
        keys: &[&str],
    ) -> Result<ConnectResult, ProtocolError> {
        self.request(&Call::Connect(ConnectParams {
            secret: secret.map(ConnectionSecret),
            keys: keys.iter().map(|key| IdempotencyKey::from(*key)).collect(),
        }))
    }

    pub fn request<T: serde::de::DeserializeOwned>(
        &mut self,
        call: &Call,
    ) -> Result<T, ProtocolError> {
        self.connection.request(call).unwrap()
    }

    /// Sends a request as JSON and returns its whole response.
    pub fn raw(&mut self, id: &str, method: &str, params: Value) -> Value {
        let line = json!({ "id": id, "method": method, "params": params });
        self.connection.send_line(&line.to_string()).unwrap();
        self.connection
            .until(LIMIT, |received| {
                received
                    .iter()
                    .find(|message| {
                        message["id"] == id
                            && (message.get("result").is_some() || message.get("error").is_some())
                    })
                    .cloned()
            })
            .unwrap()
    }

    pub fn open(&mut self, key: Option<&str>) -> Result<SessionState, ProtocolError> {
        self.request::<SessionResult>(&Call::SessionOpen(SessionOpenParams {
            prompt_confidentiality: None,
            profile: ProfileChoice::Name("main".into()),
            child_profiles: Default::default(),
            idempotency_key: key.map(IdempotencyKey::from),
            credential_owner: None,
            attribution: None,
            caller: None,
        }))
        .map(|opened| opened.session)
    }

    pub fn get(&mut self, session: &SessionId) -> Result<SessionState, ProtocolError> {
        self.request::<SessionResult>(&Call::SessionGet(SessionParams {
            resume: None,
            session: session.clone(),
        }))
        .map(|found| found.session)
    }

    /// Starts a turn whose prompt is `text` in the role of context.
    pub fn say(&mut self, session: &SessionId, text: &str) -> Result<TurnResult, ProtocolError> {
        self.start(session, json!({ "role": "context", "text": text }), None)
    }

    /// Starts a turn whose prompt is a command of the kit's subject.
    pub fn order(&mut self, session: &SessionId, text: &str) -> Result<TurnResult, ProtocolError> {
        let part = json!({ "role": "direct-command", "text": text,
                           "evidence": { "kit": { "subject": SUBJECT } } });
        self.start(session, part, None)
    }

    pub fn start(
        &mut self,
        session: &SessionId,
        part: Value,
        key: Option<&str>,
    ) -> Result<TurnResult, ProtocolError> {
        let part: Part = serde_json::from_value(part).unwrap();
        let part = {
            let mut captures = CAPTURES.lock().unwrap();
            let captures = captures.get_or_insert_default();
            binary::part(captures, &part, Path::new("/")).unwrap()
        };
        self.request(&Call::TurnStart(TurnStartParams {
            prompt_confidentiality: None,
            session: session.clone(),
            parts: vec![part],
            idempotency_key: key.map(IdempotencyKey::from),
        }))
    }

    /// Follows the session from `from`, and returns the follow's request.
    pub fn follow(&mut self, session: &SessionId, from: u64) -> String {
        let id = self
            .connection
            .send(&Call::EventsFollow(EventsFollowParams {
                session: session.clone(),
                from,
                ceiling: None,
            }))
            .unwrap();
        self.connection.response(&id).unwrap().unwrap();
        id.to_string()
    }

    /// The events sent for `follow` once `enough` holds of them.
    pub fn events(&self, follow: &str, enough: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        self.connection
            .until(LIMIT, |received| {
                let events: Vec<Value> = received
                    .iter()
                    .filter(|message| message["follow"] == follow)
                    .filter_map(|message| message.get("event").cloned())
                    .collect();
                enough(&events).then_some(events)
            })
            .expect("the follow sent the events the test waits for")
    }

    /// Waits for the end of the session's `count`th run, and returns the
    /// session's events.
    pub fn after_runs(&mut self, session: &SessionId, count: usize) -> Vec<Value> {
        let follow = self.follow(session, 0);
        let events = self.events(&follow, |events| {
            events.iter().filter(|event| is_end(event)).count() >= count
        });
        self.raw(
            &format!("stop-{follow}"),
            "events.stop",
            json!({ "follow": follow }),
        );
        events
    }

    pub fn export(&mut self, session: &SessionId, directory: &Path) -> Export {
        self.request::<Value>(&Call::Export(ExportParams {
            session: session.clone(),
            directory: directory.to_string_lossy().into_owned(),
        }))
        .unwrap();
        files(directory)
    }
}

/// The files under `directory`.
pub fn files(directory: &Path) -> Export {
    let mut files = Export::new();
    binary::read_files(directory, "", &mut files).unwrap();
    files
}

/// Whether `event` is the terminal event of a run.
pub fn is_end(event: &Value) -> bool {
    matches!(
        event["kind"].as_str(),
        Some("run-completed" | "run-failed" | "run-cancelled")
    )
}

/// The positions of `events`.
pub fn positions(events: &[Value]) -> Vec<u64> {
    events
        .iter()
        .map(|event| event["position"].as_u64().unwrap())
        .collect()
}

/// The kit's surface and subject, as a configuration names them.
pub fn kit_commands() -> Value {
    json!({ SURFACE: [SUBJECT] })
}

/// Stores `key` as the key of `owner` for the gateway `kit`.
pub fn store_key(world: &World, owner: &str, key: &str) {
    store_key_at(world, "kit", owner, key);
}

/// Stores `key` as the key of `owner` for `gateway`, with `auth key`.
pub fn store_key_at(world: &World, gateway: &str, owner: &str, key: &str) {
    use std::io::Write;
    let mut child = world
        .command("auth")
        .args(["key", gateway, "--owner", owner])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(key.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
}
