//! The driver of the harness's own binary.
//!
//! It starts `cf-harness serve --stdio` over a home of its own, with a
//! configuration that names the scripted gateway and the kit's surface, and
//! speaks the control protocol on the process's standard input and output.
//! It writes the profile, its child profiles, and the prompt parts of a
//! scenario as the records crate does, and reads back the messages as the
//! JSON the harness sent.
//!
//! The kit is a surface of RUN-26 (HTEST-10): the configuration names it and
//! the subject it speaks for, and the kit, which started the process, may
//! give its commands. It writes the evidence of each prompt part whose
//! `evidence` is `kit`, and sends any other part as the scenario states it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, OpenOptionsExt},
        process::{CommandExt, ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitStatus, Stdio},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

use harness_records::{
    Attachment, Call, CapabilityDescription, ConnectParams, ConnectResult, Digest,
    EventsFollowParams, EventsReadParams, ExportParams, FilePutParams, FilePutResult,
    IdempotencyKey, PartContent, Profile, ProfileChoice, PromptPart, ProtocolError, ProviderSource,
    Request, RequestId, SessionId, SessionOpenParams, SessionParams, SessionResult,
    TurnMessageParams, TurnResult, TurnStartParams,
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::{
    driver::{Accepted, Captures, Driver, DriverError, Session, Setup},
    expect::Export,
    names::NameTable,
    scenario::{Evidence, Part, merge},
    schema,
    wire::WireFormat,
};

/// The name of the kit's surface in the configuration it writes.
pub const SURFACE: &str = "kit";

/// The subject the kit's surface may speak for (RUN-26). A scenario that
/// binds a command to another subject states one the surface may not.
pub const SUBJECT: &str = "did:key:z6MkKitOwner";

/// The variable that holds the API key the configuration names, and the key.
/// The scripted gateway takes any key.
const KEY_VARIABLE: &str = "HARNESS_KIT_MODEL_KEY";

/// The API key of the scripted gateway, which is in no request a model is
/// shown, no event, and no export (RUN-21).
pub const MODEL_KEY: &str = "the-kits-own-model-key-0001";

/// How long the driver waits for a response. Each wait ends on the response
/// or on the end of the process.
const RESPONSE_LIMIT: Duration = Duration::from_secs(120);

/// How long the harness has to end once its input has ended.
const STOP_LIMIT: Duration = Duration::from_secs(20);

/// The key under which the driver opens its session, so that a process the
/// driver starts again finds it (RUN-12).
const SESSION_KEY: &str = "kit-session";

/// The driver of the harness's own binary.
#[derive(Clone, Debug)]
pub struct Binary {
    /// The binary.
    pub path: PathBuf,
    /// The defects a build with the feature `faults` is started with, each a
    /// name its option `--fault` takes (HTEST-8, T-HTEST-2).
    pub faults: Vec<String>,
}

impl Binary {
    /// The driver of the binary at `path`, with no defect.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            faults: Vec::new(),
        }
    }
}

fn failed(what: impl std::fmt::Display) -> DriverError {
    DriverError::Failed(what.to_string())
}

/// The places of one run's harness.
#[derive(Clone, Debug)]
pub struct Place {
    real_sandbox: bool,
    home: PathBuf,
    exports: PathBuf,
}

impl Place {
    /// The harness's home.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The directory the configuration lets a connection export under.
    pub fn exports(&self) -> &Path {
        &self.exports
    }
}

/// The prompt part a scenario states, as it is sent, with the bytes of the
/// file an image part names, which are put first. The files an image names
/// are in `workspace`, and `captures` are those of the session.
pub fn part(
    captures: &mut Captures,
    part: &Part,
    workspace: &Path,
) -> Result<(PromptPart, Option<Vec<u8>>), DriverError> {
    let (content, data) = match &part.image {
        None => (PartContent::Text(part.text.clone()), None),
        Some(image) => {
            let bytes = fs::read(workspace.join(&image.file))
                .map_err(|error| failed(format!("{}: {error}", image.file)))?;
            let attachment = Attachment {
                digest: Digest::of(&bytes),
                media_type: image.media_type.clone(),
                bytes: bytes.len() as u64,
            };
            (PartContent::Image(attachment), Some(bytes))
        }
    };
    let evidence = match &part.evidence {
        None => None,
        Some(Evidence::Record(record)) => Some((**record).clone()),
        Some(Evidence::Kit {
            subject,
            capture,
            no_capture,
        }) => Some(captures.evidence(
            SURFACE,
            subject,
            capture.as_deref(),
            *no_capture,
            &part.text,
        )),
    };
    Ok((
        PromptPart {
            role: part.role,
            content,
            label: part.label.clone(),
            evidence,
        },
        data,
    ))
}

/// The source of a mount that stands for the scenario's workspace.
const WORKSPACE: &str = "kit:workspace";

/// `profile` with the run's workspace as the source of its mounts.
pub fn placed(profile: &Profile, workspace: &Path) -> Profile {
    let mut profile = profile.clone();
    for mount in &mut profile.mounts {
        if let Some(rest) = mount.source.strip_prefix(WORKSPACE) {
            mount.source = format!("{}{rest}", workspace.display());
        }
    }
    profile
}

/// Writes the harness's home for a run: its configuration, which names the
/// scripted gateway, the kit's surface, and what a connection may do, and for a gateway that takes a sign-in, the credential file.
pub fn prepare(setup: &Setup<'_>) -> std::io::Result<Place> {
    let place = Place {
        real_sandbox: setup.tier == crate::scenario::Tier::Second,
        home: setup.state.join("home"),
        exports: setup.state.join("exports"),
    };
    for directory in [&place.home, &place.exports] {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)?;
    }
    write_private(
        &place.home.join("configuration.json"),
        &configuration(setup, &place),
    )?;
    if setup.format == WireFormat::CodexResponses {
        write_private(
            &place.home.join("model-credentials.json"),
            &json!({ "version": 2, "salt": "the-kits-salt", "owners": { "kit": { &setup.profile.model.gateway: {
                "origin": setup.gateway,
                "kind": "sign-in",
                "issuer": setup.gateway,
                "access_token": MODEL_KEY,
                "refresh_token": "the-kits-own-refresh-token-0001",
                "expires_at_ms": 4_102_444_800_000_u64,
                "account": "kit-account",
            } } } }),
        )?;
    }
    Ok(place)
}

fn write_private(path: &Path, value: &Value) -> std::io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?
        .write_all(value.to_string().as_bytes())
}

/// The configuration of a run.
pub fn configuration(setup: &Setup<'_>, place: &Place) -> Value {
    let mut gateways: BTreeMap<&str, Value> = BTreeMap::new();
    let adapter = match setup.format {
        WireFormat::Responses | WireFormat::ChatCompletions => "openai-compatible",
        WireFormat::CodexResponses => "codex",
    };
    let nothing = json!({ "confidentiality": [], "integrity": [] });
    for profile in std::iter::once(setup.profile).chain(setup.profiles.values()) {
        let gateway = gateways.entry(&profile.model.gateway).or_insert_with(|| {
            let mut entry = json!({
                "adapter": adapter,
                "format": setup.format,
                "address": setup.gateway,
                // A session's ceiling is within the label of its model
                // service (AGENT-26).
                "service": setup.profile.ceiling,
                "models": {},
                "attribution": adapter == "openai-compatible",
                "bounds": { "retry_delay_ms": 1 },
            });
            if setup.format == WireFormat::CodexResponses {
                entry["credential"] = json!({ "kind": "sign-in", "owner": "kit" });
                entry["sign_in"] = json!({ "address": setup.gateway, "client_id": "harness-kit" });
            } else {
                entry["credential"] = json!({
                        "kind": "api-key", "variable": KEY_VARIABLE, "owner": "kit" });
            }
            entry
        });
        // A session with no model is refused before any request, and no
        // gateway has a model with no name (AGENT-6).
        if profile.model.model.is_empty() {
            continue;
        }
        let native: Map<String, Value> = profile
            .model
            .native_tools
            .iter()
            .map(|name| {
                let tool = json!({ "tool": { "type": name }, "destination": nothing });
                (name.clone(), tool)
            })
            .collect();
        gateway["models"][&profile.model.model] = json!({ "native_tools": native });
    }
    let mut gateways = json!(gateways);
    merge(&mut gateways, &Value::Object(setup.gateways.clone()));
    json!({
        "gateways": gateways,
        "surfaces": { SURFACE: [SUBJECT] },
        "destinations": { "open_internet": nothing, "tool_endpoint": nothing },
        "connections": {
            "standard_io": { "inline_profiles": true, "default_label": nothing,
                             "export_roots": [&place.exports] },
        },
    })
}

/// A command of the binary over the home of `place`. Only the second
/// tier inherits the operator's sandbox paths.
pub fn command(path: &Path, place: &Place, name: &str) -> Command {
    let mut command = Command::new(path);
    command
        .arg(name)
        .arg("--home")
        .arg(&place.home)
        .env_clear()
        .env(KEY_VARIABLE, MODEL_KEY)
        // The harness and everything it starts are one group of processes,
        // by which the kit finds what a run left.
        .process_group(0);
    if place.real_sandbox {
        for key in [
            "HOME",
            "PATH",
            "CFC_VM_HOME",
            "CF_HARNESS_RUNSC_BINARY",
            "CF_HARNESS_SANDBOX_ROOTFS",
            "CF_HARNESS_RUNSC_CFC_POLICY",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
    } else {
        // Tier one checks descriptors and refusals. A call that reaches
        // the driver must fail, even on a machine with runsc installed.
        let stub = if Path::new("/usr/bin/false").is_file() {
            "/usr/bin/false"
        } else {
            "/bin/false"
        };
        command
            .env("CF_HARNESS_RUNSC_BINARY", stub)
            .env("CF_HARNESS_SANDBOX_ROOTFS", &place.exports)
            .env(
                "CF_HARNESS_RUNSC_CFC_POLICY",
                place.home.join("configuration.json"),
            );
    }
    // `LLVM_PROFILE_FILE` is where an instrumented binary writes its coverage.
    for key in ["TMPDIR", "LLVM_PROFILE_FILE"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command
}

/// How many processes of the group `group` there are.
pub fn processes_of(group: u32) -> std::io::Result<usize> {
    let listed = Command::new("ps")
        .args(["-A", "-o", "pgid=,stat="])
        .output()?;
    Ok(String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| line.trim().split_once(char::is_whitespace))
        // A process that has ended and that its parent has not waited for
        // runs nothing.
        .filter(|(of, state)| of.parse() == Ok(group) && !state.trim().starts_with('Z'))
        .count())
}

/// How many processes a harness that has ended left in its group `group`. It
/// ends them, since the kit started the harness and nothing else will.
pub fn left_running(group: u32) -> std::io::Result<usize> {
    let left = processes_of(group)?;
    if left > 0 {
        Command::new("kill")
            .args(["-9", "--", &format!("-{group}")])
            .status()?;
    }
    Ok(left)
}

/// Waits until `child` has ended. One that has not within `limit` is a
/// failure, which says so.
pub fn exit(child: &mut Child, limit: Duration) -> Result<ExitStatus, DriverError> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            return Ok(status);
        }
        if started.elapsed() > limit {
            return Err(failed(format!(
                "the process {} has not ended {limit:?} after it was to",
                child.id()
            )));
        }
        thread::sleep(Duration::from_millis(2));
    }
}

#[derive(Default)]
struct Lines {
    /// Each message the harness sent, as it was sent.
    received: Vec<Value>,
    arrivals: Vec<Duration>,
    /// Original framing for byte comparisons of event streams (T-RUN-6).
    frames: Vec<String>,
    /// Each line that was no JSON.
    malformed: Vec<String>,
    /// A final JSON prefix without a line terminator. A SIGKILL can
    /// interrupt the writer anywhere inside a control frame.
    truncated: Option<String>,
    /// Whether the harness's standard output has ended.
    ended: bool,
}

struct Shared {
    lines: Mutex<Lines>,
    changed: Condvar,
    errors: Mutex<String>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Lines> {
        self.lines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn errors(&self) -> String {
        self.errors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// A process of the harness that speaks the control protocol on its
/// standard input and output, or a connection to its socket.
pub struct Connection {
    writer: Option<Box<dyn Write + Send>>,
    shared: Arc<Shared>,
    requests: u64,
    /// The method of each request sent, by its identifier.
    methods: BTreeMap<String, &'static str>,
    /// How a request the kit sent breaks the committed schema.
    breaches: Vec<String>,
}

impl Connection {
    /// Arrival times on the kit clock in the order returned by received.
    pub fn arrivals(&self) -> Vec<Duration> {
        self.shared.lock().arrivals.clone()
    }

    /// A client of the control protocol on two streams.
    pub fn new(writer: impl Write + Send + 'static, reader: impl Read + Send + 'static) -> Self {
        let shared = Arc::new(Shared {
            lines: Mutex::new(Lines::default()),
            changed: Condvar::new(),
            errors: Mutex::new(String::new()),
        });
        thread::spawn({
            let shared = shared.clone();
            move || {
                let mut reader = BufReader::new(reader);
                loop {
                    let mut line = String::new();
                    let Ok(1..) = reader.read_line(&mut line) else {
                        break;
                    };
                    let whole = line.ends_with('\n');
                    if whole {
                        line.pop();
                        if line.ends_with('\r') {
                            line.pop();
                        }
                    }
                    let arrived = crate::clock::now();
                    match serde_json::from_str(&line) {
                        Ok(value) => {
                            let mut lines = shared.lock();
                            lines.arrivals.push(arrived);
                            lines.received.push(value);
                            if lines
                                .received
                                .last()
                                .is_some_and(|v| v.get("follow").is_some())
                            {
                                lines.frames.push(line);
                            }
                        }
                        Err(error) if !whole && error.is_eof() => {
                            shared.lock().truncated = Some(line)
                        }
                        Err(_) => shared.lock().malformed.push(line),
                    }
                    shared.changed.notify_all();
                }
                shared.lock().ended = true;
                shared.changed.notify_all();
            }
        });
        Self {
            writer: Some(Box::new(writer)),
            shared,
            requests: 0,
            methods: BTreeMap::new(),
            breaches: Vec::new(),
        }
    }

    /// Waits until `found` returns something of the messages received so
    /// far. `None` where the harness's output ended or `limit` passed first.
    pub fn until<T>(&self, limit: Duration, found: impl Fn(&[Value]) -> Option<T>) -> Option<T> {
        let deadline = Instant::now() + limit;
        let mut lines = self.shared.lock();
        loop {
            if let Some(found) = found(&lines.received) {
                return Some(found);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if lines.ended || left.is_zero() {
                return None;
            }
            lines = self
                .shared
                .changed
                .wait_timeout(lines, left)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }

    /// Every message the harness has sent on this connection.
    pub fn received(&self) -> Vec<Value> {
        self.shared.lock().received.clone()
    }

    /// The original lines of the event and notice frames.
    pub fn frames(&self) -> Vec<String> {
        self.shared.lock().frames.clone()
    }

    /// Sends one line as it is.
    pub fn send_line(&mut self, line: &str) -> Result<(), DriverError> {
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| failed("the connection's input is closed"))?;
        let written = writer
            .write_all(line.as_bytes())
            .and_then(|()| writer.write_all(b"\n"))
            .and_then(|()| writer.flush());
        if let Err(error) = written {
            // The peer is gone, and its output ends too.
            self.until(STOP_LIMIT, |_| None::<()>);
            return Err(failed(format!("a request could not be sent: {error}")));
        }
        Ok(())
    }

    /// Puts `bytes` as a file of `session` with `file.put`, the bytes
    /// following the request as they are.
    pub fn put(
        &mut self,
        session: &SessionId,
        media_type: &str,
        bytes: &[u8],
    ) -> Result<Result<FilePutResult, ProtocolError>, DriverError> {
        let call = Call::FilePut(FilePutParams {
            session: session.clone(),
            media_type: media_type.into(),
            bytes: bytes.len() as u64,
        });
        let id = self.send(&call)?;
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| failed("the connection's input is closed"))?;
        // A harness may end the connection when it refuses the request, so a
        // write can fail after the refusal was sent.
        let written = writer.write_all(bytes).and_then(|()| writer.flush());
        match (self.response(&id), written) {
            (Ok(Err(refused)), _) => Ok(Err(refused)),
            (_, Err(error)) => Err(failed(format!("a file could not be sent: {error}"))),
            (Err(error), Ok(())) => Err(error),
            (Ok(Ok(result)), Ok(())) => serde_json::from_value(result)
                .map(Ok)
                .map_err(|error| failed(format!("the result of `file.put`: {error}"))),
        }
    }

    /// Sends a request and returns its identifier.
    pub fn send(&mut self, call: &Call) -> Result<RequestId, DriverError> {
        self.requests += 1;
        let id = RequestId(format!("kit-{}", self.requests));
        let request = Request::new(id.clone(), call).map_err(failed)?;
        let line = serde_json::to_string(&request).map_err(failed)?;
        let sent = serde_json::from_str(&line).map_err(failed)?;
        self.breaches.extend(schema::message_breach(&sent, None));
        self.methods.insert(id.to_string(), call.method());
        self.send_line(&line)?;
        Ok(id)
    }

    /// Each way a message of this connection, sent or received, breaks its
    /// committed schema (T-RUN-8). A line sent as text is not among them.
    pub fn breaches(&self) -> Vec<String> {
        self.frame_breaches(false)
    }

    fn frame_breaches(&self, killed: bool) -> Vec<String> {
        let lines = self.shared.lock();
        let mut breaches = self.breaches.clone();
        breaches.extend(
            lines
                .malformed
                .iter()
                .chain(lines.truncated.iter().filter(|_| !killed))
                .map(|line| format!("the harness sent a line that is no JSON: {line}")),
        );
        breaches.extend(lines.received.iter().filter_map(|message| {
            let method = message["id"].as_str().and_then(|id| self.methods.get(id));
            schema::message_breach(message, method.copied())
        }));
        breaches
    }

    /// Waits for the response to the request `id`.
    pub fn response(&self, id: &RequestId) -> Result<Result<Value, ProtocolError>, DriverError> {
        let response = self
            .until(RESPONSE_LIMIT, |received| {
                received
                    .iter()
                    .find(|message| {
                        message["id"] == id.as_str()
                            && (message.get("result").is_some() || message.get("error").is_some())
                    })
                    .cloned()
            })
            .ok_or_else(|| failed(format!("the request {id} got no response")))?;
        match response.get("error") {
            Some(error) => serde_json::from_value(error.clone())
                .map(Err)
                .map_err(failed),
            None => Ok(Ok(response["result"].clone())),
        }
    }

    /// Sends a request and reads its result.
    pub fn request<T: DeserializeOwned>(
        &mut self,
        call: &Call,
    ) -> Result<Result<T, ProtocolError>, DriverError> {
        let id = self.send(call)?;
        match self.response(&id)? {
            Err(refused) => Ok(Err(refused)),
            // The result is read from text, which keeps the bytes of a
            // caller's record.
            Ok(result) => serde_json::from_str(&result.to_string())
                .map(Ok)
                .map_err(|error| failed(format!("the result of `{}`: {error}", call.method()))),
        }
    }

    /// Sends a request that the harness is expected to accept.
    pub fn accepted<T: DeserializeOwned>(&mut self, call: &Call) -> Result<T, DriverError> {
        self.request(call)?.map_err(|refused| {
            failed(format!(
                "`{}` was refused: {}: {}",
                call.method(),
                refused.class,
                refused.message
            ))
        })
    }

    /// Ends the connection's input.
    pub fn end(&mut self) {
        self.writer = None;
    }
}

struct Process {
    child: Child,
    connection: Connection,
}

impl Process {
    /// Kills the process and waits until everything it wrote has been read.
    fn kill(&mut self) {
        // The child is this process's own, started in `spawn`.
        let _ = self.child.kill();
        self.ended();
    }

    fn ended(&mut self) {
        let _ = self.child.wait();
        let shared = &self.connection.shared;
        let _ = shared
            .changed
            .wait_timeout_while(shared.lock(), STOP_LIMIT, |lines| !lines.ended);
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}

fn spawn(binary: &Binary, place: &Place, halt: Option<usize>) -> Result<Process, DriverError> {
    let mut command = command(&binary.path, place, "serve");
    command.arg("--stdio");
    for fault in &binary.faults {
        command.arg("--fault").arg(fault);
    }
    if let Some(count) = halt {
        command
            .arg("--fault")
            .arg(format!("halt-after-events={count}"));
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            failed(format!(
                "{} cannot be started: {error}",
                binary.path.display()
            ))
        })?;
    let input: ChildStdin = child.stdin.take().expect("the input is piped");
    let output = child.stdout.take().expect("the output is piped");
    let connection = Connection::new(input, output);
    let mut errors = child.stderr.take().expect("the errors are piped");
    thread::spawn({
        let shared = connection.shared.clone();
        move || {
            let mut buffer = [0u8; 4096];
            while let Ok(read @ 1..) = errors.read(&mut buffer) {
                let text = String::from_utf8_lossy(&buffer[..read]).into_owned();
                shared
                    .errors
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push_str(&text);
            }
        }
    });
    Ok(Process { child, connection })
}

/// What `cf-harness describe` prints.
pub fn capabilities(path: &Path, place: &Place) -> Result<CapabilityDescription, DriverError> {
    let printed = command(path, place, "describe")
        .output()
        .map_err(|error| failed(format!("{} cannot be started: {error}", path.display())))?;
    serde_json::from_slice(&printed.stdout)
        .map_err(|error| failed(format!("`describe` printed no description: {error}")))
}

impl Driver for Binary {
    fn name(&self) -> &'static str {
        "the harness binary"
    }

    fn names(&self) -> NameTable {
        NameTable::same()
    }

    fn minted_headers(&self) -> &'static [&'static str] {
        // It holds a short form of the name of the session's group, which
        // is the session's identifier where a caller names none (AGENT-24).
        &["user-agent"]
    }

    fn halts_after_events(&self) -> bool {
        // A build without the feature `faults` refuses the option, so the
        // answer is the binary's.
        Command::new(&self.path)
            .args(["serve", "--fault"])
            .env_clear()
            .output()
            .is_ok_and(|output| {
                String::from_utf8_lossy(&output.stderr).contains("`--fault` takes a value")
            })
    }

    fn start(&self, setup: &Setup<'_>) -> Result<Box<dyn Session>, DriverError> {
        let place =
            prepare(setup).map_err(|error| failed(format!("the harness's home: {error}")))?;
        // A scenario that needs a provider the binary has not got yet cannot
        // be run against it.
        let built_in = capabilities(&self.path, &place)?.providers;
        let missing = std::iter::once(setup.profile)
            .chain(setup.profiles.values())
            .flat_map(|profile| &profile.providers)
            .find_map(|entry| match &entry.source {
                ProviderSource::BuiltIn { provider, .. } if !built_in.contains(provider) => {
                    Some(provider.clone())
                }
                _ => None,
            });
        let mut session = BinarySession {
            prompt: setup.profile.prompt_confidentiality.clone(),
            binary: self.clone(),
            process: spawn(self, &place, setup.halt_after_events)?,
            place,
            workspace: setup.workspace.to_owned(),
            captures: Captures::default(),
            session: SessionId::from(""),
            may_halt: setup.halt_after_events.is_some(),
            identifiers: BTreeSet::new(),
            exports: 0,
            turns: 0,
            canceled: false,
            groups_earlier: Vec::new(),
            breaches: Vec::new(),
            held: Vec::new(),
        };
        let child_profiles = setup
            .profiles
            .iter()
            .map(|(name, profile)| {
                let profile = placed(profile, setup.workspace);
                (name.as_str().into(), profile)
            })
            .collect();
        let open = Call::SessionOpen(SessionOpenParams {
            prompt_confidentiality: None,
            profile: ProfileChoice::Inline(Box::new(placed(setup.profile, setup.workspace))),
            child_profiles,
            idempotency_key: Some(IdempotencyKey::from(SESSION_KEY)),
            credential_owner: None,
            attribution: None,
            caller: None,
        });
        match session.process.connection.request::<SessionResult>(&open) {
            Ok(Ok(opened)) => {
                session.session = opened.session.session;
                if let Some(provider) = missing {
                    return Err(DriverError::Unsupported(format!(
                        "the built-in provider `{provider}`, which the binary does not list"
                    )));
                }
                session.follow()?;
                Ok(Box::new(session))
            }
            Ok(Err(refused)) => {
                // The session's own provider is one the binary has not got.
                let own = refused
                    .field
                    .as_deref()
                    .is_some_and(|field| field.starts_with("providers."))
                    && refused.message.contains("no built-in provider");
                match missing {
                    Some(provider) if own => Err(DriverError::Unsupported(format!(
                        "the built-in provider `{provider}`, which the binary does not list"
                    ))),
                    _ => Err(DriverError::Refused {
                        class: refused.class.to_string(),
                        message: refused.message,
                        field: refused.field,
                    }),
                }
            }
            Err(_) if session.halted()? => Ok(Box::new(session)),
            Err(error) => Err(error),
        }
    }
}

struct BinarySession {
    prompt: Option<harness_records::Confidentiality>,
    binary: Binary,
    process: Process,
    place: Place,
    workspace: PathBuf,
    captures: Captures,
    session: SessionId,
    /// Whether the process is one that ends itself at a stored event.
    may_halt: bool,
    identifiers: BTreeSet<String>,
    exports: usize,
    /// How many turns the harness has accepted.
    turns: usize,
    /// Whether the run in flight was canceled.
    canceled: bool,
    /// The process group of each process that has ended. What such a
    /// process started may still be there.
    groups_earlier: Vec<u32>,
    /// What broke a committed schema, in the processes that have ended and
    /// in the exports.
    breaches: Vec<String>,
    /// The events the processes that ended sent. A process that is started
    /// again is followed from the position after them (RUN-8).
    held: Vec<Value>,
}

/// The events among `received`, in the order they were sent.
fn events_of(received: &[Value]) -> impl Iterator<Item = &Value> {
    received.iter().filter_map(|message| message.get("event"))
}

/// The first place at which `events` hold an event of another position.
fn out_of_order(events: &[Value]) -> Option<usize> {
    events
        .iter()
        .enumerate()
        .position(|(place, event)| event["position"] != place)
}

/// Adds each identifier `value` holds: the members in which the records of
/// the harness write what it minted.
fn collect(value: &Value, found: &mut BTreeSet<String>) {
    const MEMBERS: [&str; 9] = [
        "id", "session", "turn", "run", "response", "attempt", "call", "delegate", "handle",
    ];
    match value {
        Value::Array(items) => items.iter().for_each(|item| collect(item, found)),
        Value::Object(members) => {
            for (name, member) in members {
                match member {
                    Value::String(text) if MEMBERS.contains(&name.as_str()) => {
                        found.insert(text.clone());
                    }
                    other => collect(other, found),
                }
            }
        }
        _ => {}
    }
}

impl BinarySession {
    /// Follows the session's events from the position after the last one the
    /// driver holds.
    fn follow(&mut self) -> Result<(), DriverError> {
        let follow = Call::EventsFollow(EventsFollowParams {
            session: self.session.clone(),
            from: self.held.len() as u64,
            ceiling: None,
        });
        self.process.connection.accepted::<Value>(&follow)?;
        Ok(())
    }

    /// The events the session's store holds, once the follow has sent each.
    fn followed(&mut self) -> Result<Vec<Value>, DriverError> {
        let get = Call::SessionGet(SessionParams {
            resume: None,
            session: self.session.clone(),
        });
        let stored: SessionResult = self.process.connection.accepted(&get)?;
        let count = stored.session.next_position as usize;
        let connection = &self.process.connection;
        let events = connection
            .until(RESPONSE_LIMIT, |received| {
                let events: Vec<Value> = self
                    .held
                    .iter()
                    .chain(events_of(received))
                    .cloned()
                    .collect();
                let astray = out_of_order(&events).is_some();
                (astray || events.len() >= count).then_some(events)
            })
            .ok_or_else(|| {
                failed(format!(
                    "the follow did not send the session's {count} events; the harness wrote: {}",
                    connection.shared.errors()
                ))
            })?;
        // A follow sends each event once, in order (RUN-8).
        match out_of_order(&events) {
            Some(place) => Err(failed(format!(
                "the follow sent the event at position {} where the one at {place} follows",
                events[place]["position"]
            ))),
            None => Ok(events),
        }
    }

    /// The prompt parts `parts` state, after the file of each image is put.
    fn parts(&mut self, parts: &[Part]) -> Result<Vec<PromptPart>, DriverError> {
        let mut sent = Vec::with_capacity(parts.len());
        for part in parts {
            let (part, bytes) = self::part(&mut self.captures, part, &self.workspace)?;
            if let (Some(bytes), Some(image)) = (bytes, part.content.as_image()) {
                let session = self.session.clone();
                self.process
                    .connection
                    .put(&session, &image.media_type, &bytes)?
                    .map_err(|refused| {
                        failed(format!("`file.put` was refused: {}", refused.message))
                    })?;
            }
            sent.push(part);
        }
        Ok(sent)
    }

    fn prompt(&mut self, call: &Call) -> Result<Accepted, DriverError> {
        Ok(match self.process.connection.request::<TurnResult>(call)? {
            Ok(_) => Accepted::Accepted,
            Err(refused) => Accepted::Refused {
                class: refused.class.to_string(),
                message: refused.message,
            },
        })
    }

    /// Writes an export and reads its files.
    fn exported(&mut self) -> Result<Export, DriverError> {
        let directory = self.export_directory();
        let export = Call::Export(ExportParams {
            session: self.session.clone(),
            directory: directory.to_string_lossy().into_owned(),
        });
        self.process.connection.accepted::<Value>(&export)?;
        self.audited(&directory)
    }

    /// A directory for the next export, which the harness makes.
    fn export_directory(&mut self) -> PathBuf {
        self.exports += 1;
        self.place.exports.join(format!("export-{}", self.exports))
    }

    /// Reads the files of the export in `directory`, and notes what breaks
    /// a committed schema or fails the audit.
    fn audited(&mut self, directory: &Path) -> Result<Export, DriverError> {
        // HTEST-13 applies to every export, including that of a log a
        // process left with its run in flight. The audit runs outside the
        // kit.
        let result = Command::new(&self.binary.path)
            .arg("audit")
            .arg(directory)
            .output()
            .map_err(failed)?;
        if !result.status.success() {
            self.breaches.push(format!(
                "HTEST-13: {}",
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        let mut files = Export::new();
        read_files(directory, "", &mut files)
            .map_err(|error| failed(format!("the export: {error}")))?;
        self.breaches.extend(schema::export_breaches(&files));
        Ok(files)
    }
}

/// Reads every file under `directory` into `files`, each under its path
/// from the export's own directory.
pub fn read_files(directory: &Path, prefix: &str, files: &mut Export) -> std::io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if entry.file_type()?.is_dir() {
            read_files(&entry.path(), &format!("{name}/"), files)?;
        } else {
            files.insert(name, fs::read(entry.path())?);
        }
    }
    Ok(())
}

impl Session for BinarySession {
    fn start_turn(&mut self, parts: &[Part]) -> Result<Accepted, DriverError> {
        // Turns are serial, and a request to cancel is answered before its
        // run has ended, also by a process that resumes the run (RUN-7).
        if std::mem::take(&mut self.canceled) && !self.await_run_end(RESPONSE_LIMIT)? {
            return Err(failed("the canceled run did not end"));
        }
        let start = Call::TurnStart(TurnStartParams {
            prompt_confidentiality: self.prompt.clone(),
            session: self.session.clone(),
            parts: self.parts(parts)?,
            idempotency_key: None,
        });
        let accepted = self.prompt(&start)?;
        if accepted == Accepted::Accepted {
            self.turns += 1;
        }
        Ok(accepted)
    }

    fn message(&mut self, parts: &[Part]) -> Result<Accepted, DriverError> {
        let message = Call::TurnMessage(TurnMessageParams {
            prompt_confidentiality: self.prompt.clone(),
            session: self.session.clone(),
            parts: self.parts(parts)?,
        });
        self.prompt(&message)
    }

    fn cancel(&mut self) -> Result<(), DriverError> {
        let cancel = Call::TurnCancel(SessionParams {
            resume: None,
            session: self.session.clone(),
        });
        self.canceled = true;
        match self.process.connection.request::<TurnResult>(&cancel)? {
            Ok(_) => Ok(()),
            // The run ended before the request arrived, as it does where the
            // request is made again after it was stored.
            Err(refused) if refused.class.as_str() == "ended" => Ok(()),
            Err(refused) => Err(failed(format!(
                "`turn.cancel` was refused: {}: {}",
                refused.class, refused.message
            ))),
        }
    }

    fn close(&mut self) -> Result<(), DriverError> {
        let close = Call::SessionClose(SessionParams {
            resume: None,
            session: self.session.clone(),
        });
        self.process
            .connection
            .accepted::<SessionResult>(&close)
            .map(|_| ())
    }

    fn await_run_end(&mut self, limit: Duration) -> Result<bool, DriverError> {
        let turns = self.turns;
        let held = &self.held;
        Ok(self
            .process
            .connection
            .until(limit, |received| {
                let started: Vec<&Value> = held
                    .iter()
                    .chain(events_of(received))
                    .filter(|event| event["kind"] == "turn-started")
                    .collect();
                let run = &started.last()?["body"]["run"];
                let ended = held.iter().chain(events_of(received)).any(|event| {
                    matches!(
                        event["kind"].as_str(),
                        Some("run-completed" | "run-failed" | "run-cancelled")
                    ) && event["body"]["report"]["run"] == *run
                });
                (started.len() >= turns && ended).then_some(())
            })
            .is_some())
    }

    fn await_event(
        &self,
        limit: Duration,
        matches: &dyn Fn(&Value) -> bool,
    ) -> Result<bool, DriverError> {
        Ok(self
            .process
            .connection
            .until(limit, |received| {
                self.held
                    .iter()
                    .chain(events_of(received))
                    .any(matches)
                    .then_some(())
            })
            .is_some())
    }

    fn events(&mut self) -> Result<Vec<Value>, DriverError> {
        self.followed()
    }

    fn events_from(&mut self, after: usize) -> Result<Vec<Value>, DriverError> {
        let mut events = Vec::new();
        let mut from = after as u64;
        loop {
            // Two events at a time, so that the read goes on from a position
            // the harness returned.
            let read = Call::EventsRead(EventsReadParams {
                session: self.session.clone(),
                from,
                limit: Some(2),
                ceiling: None,
            });
            let page: Value = self.process.connection.accepted(&read)?;
            let found = page["events"].as_array().cloned().unwrap_or_default();
            if found.is_empty() {
                return Ok(events);
            }
            events.extend(found);
            from = page["next"]
                .as_u64()
                .ok_or_else(|| failed("`events.read` returned no position"))?;
        }
    }

    fn export(&mut self) -> Result<Export, DriverError> {
        self.exported()
    }

    fn stored_export(&mut self) -> Result<Export, DriverError> {
        if self.session.as_str().is_empty() {
            return Ok(Export::new());
        }
        let directory = self.export_directory();
        let written = command(&self.binary.path, &self.place, "export")
            .args(["--session", self.session.as_str(), "--to"])
            .arg(&directory)
            .output()
            .map_err(failed)?;
        if !written.status.success() {
            return Err(failed(format!(
                "the export of the ended process's store: {}",
                String::from_utf8_lossy(&written.stderr)
            )));
        }
        self.audited(&directory)
    }

    fn kill(&mut self) -> Result<(), DriverError> {
        self.process.kill();
        Ok(())
    }

    fn halted(&mut self) -> Result<bool, DriverError> {
        if !self.may_halt {
            return Ok(false);
        }
        // A process whose output has ended is ending, and its status is
        // there a moment later.
        let ending = self.process.connection.shared.lock().ended;
        let ended = match self.process.child.try_wait().map_err(failed)? {
            None if ending => Some(exit(&mut self.process.child, STOP_LIMIT)?),
            ended => ended,
        };
        // The process ends itself as a kill does. Any other end is a
        // failure of the harness.
        match ended {
            None => Ok(false),
            Some(status) if status.signal() == Some(9) => Ok(true),
            Some(status) => Err(failed(format!(
                "the harness ended with {status}; it wrote: {}",
                self.process.connection.shared.errors()
            ))),
        }
    }

    fn start_again(&mut self) -> Result<(), DriverError> {
        self.process.ended();
        self.groups_earlier.push(self.process.child.id());
        let killed = self
            .process
            .child
            .try_wait()
            .map_err(failed)?
            .is_some_and(|status| status.signal() == Some(9));
        self.breaches
            .extend(self.process.connection.frame_breaches(killed));
        let received = self.process.connection.received();
        self.held.extend(events_of(&received).cloned());
        for message in received {
            collect(&message, &mut self.identifiers);
        }
        self.may_halt = false;
        self.process = spawn(&self.binary, &self.place, None)?;
        let connect = Call::Connect(ConnectParams {
            secret: None,
            keys: vec![IdempotencyKey::from(SESSION_KEY)],
        });
        let connected: ConnectResult = self.process.connection.accepted(&connect)?;
        let [keyed] = &connected.sessions[..] else {
            return Err(failed(
                "the harness that was started again holds no session",
            ));
        };
        self.session = keyed.session.clone();
        self.follow()?;
        // The events of the process before are all sent before anything
        // else is asked, so a turn it accepted is seen.
        let events = self.followed()?;
        self.turns = events
            .iter()
            .filter(|event| event["kind"] == "turn-started")
            .count();
        Ok(())
    }

    fn identifiers(&mut self) -> Vec<String> {
        for message in self.process.connection.received() {
            collect(&message, &mut self.identifiers);
        }
        // The handles a session's model was shown are in its handle table,
        // and the name of a file is the digest of a content that may hold
        // any of these. The export alone has both (RUN-10).
        let export = self.exported().unwrap_or_else(|error| {
            // Without these two runs would be compared with less than they
            // hold, so the run fails.
            self.breaches
                .push(format!("the identifiers of the run are not known: {error}"));
            Export::new()
        });
        {
            for (path, bytes) in &export {
                if let Some((_, digest)) = path.rsplit_once("outputs/") {
                    self.identifiers.insert(digest.to_owned());
                }
                if path.ends_with("handles.json")
                    && let Ok(table) = serde_json::from_slice::<Value>(bytes)
                {
                    collect(&table, &mut self.identifiers);
                }
                if path.starts_with("children/") && path.ends_with("events.jsonl") {
                    for line in bytes.split(|byte| *byte == b'\n') {
                        if let Ok(event) = serde_json::from_slice::<Value>(line) {
                            collect(&event, &mut self.identifiers);
                        }
                    }
                }
            }
        }
        self.identifiers.iter().cloned().collect()
    }

    fn breaches(&mut self) -> Vec<String> {
        let mut breaches = std::mem::take(&mut self.breaches);
        breaches.extend(self.process.connection.breaches());
        breaches
    }

    fn stop(&mut self) -> String {
        self.process.connection.end();
        let ended = exit(&mut self.process.child, STOP_LIMIT);
        self.process.kill();
        let mut errors = self.process.connection.shared.errors();
        if let Err(problem) = ended {
            errors.push_str(&problem.to_string());
        }
        errors
    }

    fn left_running(&mut self) -> Result<usize, DriverError> {
        self.groups_earlier
            .iter()
            .chain([&self.process.child.id()])
            .map(|group| left_running(*group))
            .sum::<std::io::Result<usize>>()
            .map_err(failed)
    }
}

#[test]
fn a_kill_excuses_only_an_unterminated_json_prefix() {
    for (input, violations) in [
        ("{\"event\":", 0),
        ("{\"event\":\n", 1),
        ("!invalid", 1),
        ("!invalid\n{\"event\":", 1),
    ] {
        let connection = Connection::new(std::io::sink(), input.as_bytes());
        connection.until(STOP_LIMIT, |_| None::<()>);
        assert!(!connection.breaches().is_empty());
        assert_eq!(connection.frame_breaches(true).len(), violations);
    }
}
