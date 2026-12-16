//! The adapter for today's harness (HTEST-16): a driver that starts
//! `runtime/cf-harness` as a separate process, speaks its chat service over
//! standard input and output, and translates between that service and the
//! kit's driver interface. Nothing of today's harness is changed for it.
//!
//! The adapter is deleted with today's harness.
//!
//! What the adapter translates:
//!
//! - The profile's model, its limit on model requests, its enforcement mode,
//!   its loop tools, the tools of its built-in providers, and its child
//!   profiles become the parameters of `start_session` and the options of
//!   the process. A profile that states anything else today's harness cannot
//!   be given is refused as unsupported, so that no scenario passes over a
//!   setting that was dropped. The other limits, the mounts, and the working
//!   directory cannot be given either, and every profile states them, so
//!   the adapter takes the ones of the kit's base profile and refuses a
//!   profile that changes one.
//! - A turn of one prompt part becomes `start_turn`. Evidence that the kit
//!   binds becomes the prompt-slot binding of the turn's policy, which is
//!   how a caller of today's harness states a direct command.
//! - Each event of the chat service that has a counterpart becomes an event
//!   in the control protocol's form, with the members that today's event
//!   holds. Tool names are written as this design writes them.
//!
//! The sandbox runtime is a script that does nothing and exits with 0, so a
//! turn starts without `runsc`. A scenario that needs a tool to run in the
//! sandbox is of the second tier and does not run through this adapter.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Read, Write},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

use harness_records::{
    AttachmentBounds, ContextReplacement, Digest, EnforcementMode, LoopTool, NetworkPosture,
    Profile, ProfileOwed, PromptRole, ProviderSource,
};
use serde_json::{Value, json};

use crate::{
    driver::{Accepted, Driver, DriverError, Session, Setup},
    expect::Export,
    names::NameTable,
    scenario::{Evidence, Part},
    wire::WireFormat,
};

/// How many times today's harness sends one model request: the first
/// attempt and its three retries of a transient failure.
const TODAY_MODEL_ATTEMPTS: u32 = 4;

/// How long the adapter waits for a response of the chat service. The first
/// start in a checkout fetches and compiles the harness's modules.
const RESPONSE_LIMIT: Duration = Duration::from_secs(300);

/// The type of a prompt-slot binding in today's harness.
const PROMPT_SLOT_BOUND: &str = "https://commonfabric.org/cfc/atom/PromptSlotBound";

/// The session identifier the adapter gives each session. It is fixed, so
/// that it is the same bytes in both worlds of a paired scenario.
const SESSION: &str = "kit-session";

/// The driver of today's harness.
#[derive(Clone, Debug)]
pub struct Today {
    /// The `deno` binary.
    pub deno: PathBuf,
    /// The directory of `runtime/cf-harness`.
    pub harness: PathBuf,
}

impl Today {
    /// The driver for the checkout this crate is in. The `deno` binary is
    /// the one `HARNESS_KIT_DENO` names, or the first on `PATH`.
    pub fn in_this_checkout() -> Self {
        let harness = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../cf-harness");
        Self {
            deno: std::env::var_os("HARNESS_KIT_DENO").map_or_else(|| "deno".into(), PathBuf::from),
            harness: harness.canonicalize().unwrap_or(harness),
        }
    }

    /// Whether the `deno` binary can be run.
    pub fn available(&self) -> bool {
        Command::new(&self.deno)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
}

/// The format today's harness sends a model's requests in. It chooses by the
/// model's name, which AGENT-21 changes to the gateway's configuration.
fn format_of_model(model: &str) -> WireFormat {
    if model.starts_with("gpt-") {
        WireFormat::Responses
    } else {
        WireFormat::ChatCompletions
    }
}

fn unsupported<T>(what: impl Into<String>) -> Result<T, DriverError> {
    Err(DriverError::Unsupported(what.into()))
}

fn failed(what: impl Into<String>) -> DriverError {
    DriverError::Failed(what.into())
}

fn enforcement(mode: EnforcementMode) -> &'static str {
    match mode {
        EnforcementMode::Disabled => "disabled",
        EnforcementMode::Observe => "observe",
        EnforcementMode::EnforceExplicit => "enforce-explicit",
        EnforcementMode::EnforceStrict => "enforce-strict",
    }
}

/// The parameters of `start_session` that state the profile, or the first
/// member of the profile today's harness cannot be given. `base` is the
/// kit's base profile.
fn policy_of(
    profile: &Profile,
    base: &Profile,
    names: NameTable,
    profiles: &BTreeMap<String, Profile>,
) -> Result<Value, DriverError> {
    // Today's harness holds its child profiles itself. The kit states the
    // one named `default` as `scenarios/profiles/child.json`, and a child of
    // today's harness runs under its parent's enforcement mode. A scenario
    // that states another child would run with today's own.
    for name in &profile.child_profiles {
        let mut child = crate::scenario::kit_child_profile().map_err(failed)?;
        child.enforcement = profile.enforcement;
        let same = |stated: &Profile| {
            // A child of today's harness returns its last message, checked
            // against a schema its parent's call states (`adapt_call`), and
            // is reminded of nothing. So a child may owe one result, with no
            // reminder.
            let mut stated = stated.clone();
            if returned_schema(&stated).is_some() && stated.owed_reminders == Some(0) {
                stated.owes.clear();
                stated.owed_reminders = None;
            }
            serde_json::to_value(&stated).ok() == serde_json::to_value(&child).ok()
        };
        if name.as_str() != "default" || !profiles.get(name.as_str()).is_some_and(same) {
            return unsupported(
                "a child profile other than `default` as `scenarios/profiles/child.json` states \
                 it, with its parent's enforcement mode",
            );
        }
    }
    if profile.instructions.is_some() {
        return unsupported("a profile's instructions");
    }
    // Today's harness sends one model request at most four times, the first
    // included, and takes no other number from its caller (AGENT-17).
    if profile.limits.model_attempts.get() != TODAY_MODEL_ATTEMPTS {
        return unsupported("a number of model attempts other than today's four");
    }
    // The limit on model requests is an option of the process. Today's
    // harness takes no other limit, no table of mounts, and no working
    // directory from its caller, so a scenario that changes one of them
    // would run under today's own and not under what it states.
    let unforwarded = |profile: &Profile| {
        let mut limits = profile.limits.clone();
        limits.model_requests = 0;
        (
            serde_json::to_value(limits).ok(),
            serde_json::to_value(&profile.mounts).ok(),
            profile.working_directory.clone(),
        )
    };
    let ((limits, mounts, directory), (base_limits, base_mounts, base_directory)) =
        (unforwarded(profile), unforwarded(base));
    if limits != base_limits {
        return unsupported(
            "a limit other than the one on model requests that differs from the base profile's",
        );
    }
    if mounts != base_mounts || directory != base_directory {
        return unsupported("mounts or a working directory that differ from the base profile's");
    }
    if !profile.model.controls.is_empty() || !profile.model.native_tools.is_empty() {
        return unsupported("a profile's model controls and native tools");
    }
    if !profile.ceiling.is_public() {
        return unsupported("a profile's ceiling");
    }
    if !matches!(profile.context_replacement, ContextReplacement::Never {}) {
        return unsupported("a profile's context replacement");
    }
    if !matches!(profile.network, NetworkPosture::None {}) {
        return unsupported("a profile's network posture");
    }
    if !profile.skills.is_empty()
        || !profile.owes.is_empty()
        || profile.owed_reminders.is_some()
        || profile
            .attachments
            .as_ref()
            .is_some_and(|bounds| !same_bounds(bounds, &today_attachment_bounds()))
        || profile.idle_ms.is_some()
        || profile.pending_ms.is_some()
    {
        return unsupported(
            "a profile's skills, owed items, attachment bounds other than today's, and idle and \
             pending times",
        );
    }
    let mut tools: Vec<&str> = profile
        .loop_tools
        .iter()
        .map(|tool| match tool {
            LoopTool::Finish => "finish",
            LoopTool::SubmitResult => "submit_result",
            LoopTool::ReportProgress => "report_progress",
            LoopTool::Delegate => "delegate",
        })
        .map(|tool| names.to_harness(tool))
        .collect();
    for provider in &profile.providers {
        if !matches!(provider.source, ProviderSource::BuiltIn { .. }) {
            return unsupported("a tool endpoint");
        }
        tools.extend(
            provider
                .tools
                .iter()
                .map(|tool| names.to_harness(tool.as_str())),
        );
    }
    Ok(json!({
        "type": "cf-harness.chat-policy",
        "toolMode": "workspace-write",
        "allowedToolIds": tools,
        "allowedSubagentProfiles":
            profile.child_profiles.iter().map(|name| name.as_str()).collect::<Vec<_>>(),
        "cfcEnforcementMode": enforcement(profile.enforcement),
    }))
}

/// Whether two profiles' bounds admit the same attachments. The order of the
/// media types says nothing.
fn same_bounds(one: &AttachmentBounds, other: &AttachmentBounds) -> bool {
    let types = |bounds: &AttachmentBounds| -> BTreeSet<String> {
        bounds.media_types.iter().cloned().collect()
    };
    one.max_bytes == other.max_bytes && types(one) == types(other)
}

/// The bounds today's harness tests an image against, which it takes from no
/// caller.
fn today_attachment_bounds() -> AttachmentBounds {
    AttachmentBounds {
        media_types: ["image/png", "image/jpeg", "image/gif", "image/webp"]
            .map(str::to_owned)
            .into(),
        max_bytes: 20 * 1024 * 1024,
    }
}

/// The schema of the one result a profile says its run owes, where it owes
/// that and nothing else.
fn returned_schema(profile: &Profile) -> Option<&Value> {
    match &profile.owes[..] {
        [ProfileOwed::Result { schema }] => Some(schema),
        _ => None,
    }
}

/// Translates one event of the chat service. Returns nothing for an event
/// with no counterpart in the control protocol.
fn translate(event: &Value, names: NameTable) -> Option<Value> {
    let kind = event.get("kind")?.as_str()?;
    let text = |pointer: &str| event.pointer(pointer).and_then(Value::as_str);
    let translated = match kind {
        "session_started" => json!({ "kind": "session-opened", "body": {} }),
        "session_closed" => json!({ "kind": "session-closed", "body": {} }),
        "turn_started" => json!({ "kind": "turn-started", "body": {} }),
        "assistant_completed" if event.get("subagent").is_none() => {
            json!({ "kind": "model-message", "body": { "text": text("/text") } })
        }
        "tool_completed" if event.get("subagent").is_none() => {
            let summary = text("/resultSummary").unwrap_or_default();
            let shown: Value = serde_json::from_str(summary).unwrap_or(Value::Null);
            let disposition = match (text("/status"), text_of(&shown, "/type")) {
                (Some("denied"), _) => json!({ "state": "refused" }),
                (Some("failed"), _) => json!({ "state": "failed" }),
                (_, Some("cf-harness.invalid-tool-call")) => {
                    json!({ "state": "failed", "correctable": true })
                }
                _ => json!({ "state": "ok" }),
            };
            json!({ "kind": "tool-call-outcome", "body": { "record": {
                "tool": names.to_design(text("/tool/toolId").unwrap_or_default()),
                "outcome": { "disposition": disposition, "view": { "text": summary } },
            } } })
        }
        "subagent_started" => json!({ "kind": "child-started", "body": { "child": {
            "profile": text("/subagent/profile"),
        } } }),
        "subagent_completed" => json!({ "kind": "child-completed", "body": { "child": {
            "profile": text("/subagent/profile"),
            "state": text("/status"),
        } } }),
        "turn_usage" => json!({ "kind": "usage", "body": { "usage": { "tokens": {
            "input": event.pointer("/usage/inputTokens"),
            "output": event.pointer("/usage/outputTokens"),
            "cache_read": event.pointer("/usage/cachedInputTokens"),
            "cache_write": event.pointer("/usage/cacheWriteTokens"),
            "reasoning": event.pointer("/usage/reasoningTokens"),
        } } } }),
        // The usage of a completed turn is the total over the turn's own
        // model requests and its children's. Today's chat service sends no
        // figure without the children.
        "turn_completed" => json!({ "kind": "run-completed", "body": { "report": {
            "outcome": { "state": "completed", "message": text("/finalText") },
            "usage": event.get("usage").map(|usage| json!({ "with_children": {
                "tokens": [{ "tokens": {
                    "input": usage.get("inputTokens"),
                    "output": usage.get("outputTokens"),
                    "cache_read": usage.get("cachedInputTokens"),
                    "cache_write": usage.get("cacheWriteTokens"),
                    "reasoning": usage.get("reasoningTokens"),
                } }],
            } })),
        } } }),
        "turn_failed" => json!({ "kind": "run-failed", "body": { "report": { "outcome": {
            "state": "failed",
            "failure": { "message": text("/error/message") },
        } } } }),
        "turn_canceled" => json!({ "kind": "run-cancelled", "body": { "report": { "outcome": {
            "state": "cancelled",
        } } } }),
        _ => return None,
    };
    Some(without_nulls(translated))
}

/// Removes each member that is null: a member today's event does not hold
/// is absent from the translated event.
fn without_nulls(value: Value) -> Value {
    match value {
        Value::Object(members) => Value::Object(
            members
                .into_iter()
                .filter(|(_, member)| !member.is_null())
                .map(|(name, member)| (name, without_nulls(member)))
                .collect(),
        ),
        other => other,
    }
}

fn text_of<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str)
}

#[derive(Default)]
struct Lines {
    /// Each line of the chat service's standard output that is JSON.
    received: Vec<Value>,
    /// Whether the standard output has ended.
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
}

struct Process {
    child: Child,
    stdin: Option<ChildStdin>,
    shared: Arc<Shared>,
}

/// How long the adapter waits, after the harness's process has ended, for
/// the last of its output to be read.
const DRAIN_LIMIT: Duration = Duration::from_secs(10);

impl Process {
    /// Kills the process and waits until everything it wrote to its
    /// standard output has been read, so that what the adapter reads next
    /// holds every line the process sent.
    fn kill(&mut self) {
        // The child is this process's own, started in `spawn`.
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = self
            .shared
            .changed
            .wait_timeout_while(self.shared.lock(), DRAIN_LIMIT, |lines| !lines.ended);
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}

struct TodaySession {
    today: Today,
    names: NameTable,
    state: PathBuf,
    workspace: PathBuf,
    gateway: String,
    model: String,
    model_requests: u64,
    policy: Value,
    process: Process,
    /// The events of processes that were killed, already translated.
    earlier: Vec<Value>,
    /// The identifiers that processes that were killed minted.
    minted_earlier: Vec<String>,
    /// The process group of each process that was killed. What such a
    /// process started may still be there.
    groups_earlier: Vec<u32>,
    requests: u64,
    turns: u64,
    turn: Option<String>,
}

impl Driver for Today {
    fn name(&self) -> &'static str {
        "today's harness"
    }

    fn names(&self) -> NameTable {
        NameTable::today()
    }

    fn minted_headers(&self) -> &'static [&'static str] {
        // Each holds a short name of the principal and of the session that
        // today's harness derives for the run.
        &[
            "user-agent",
            "x-cf-harness-principal",
            "x-cf-harness-session",
        ]
    }

    fn adapt_call(&self, tool: &str, input: &mut Value, profiles: &BTreeMap<String, Profile>) {
        // `finish_task` names the way a turn ended `outcome`, and `finish`
        // names it `how` (AGENT-16).
        if tool == "finish" {
            if let Some(input) = input.as_object_mut()
                && let Some(how) = input.remove("how")
            {
                input.insert("outcome".into(), how);
            }
            return;
        }
        // Today's harness checks a child's return against the schema its
        // parent's `delegate_task` call states. This design takes the schema
        // from the result the child's profile owes (AGENT-42).
        if tool != "delegate" {
            return;
        }
        let name = text_of(input, "/profile").unwrap_or("default");
        let schema = profiles.get(name).and_then(returned_schema).cloned();
        if let (Some(schema), Some(input)) = (schema, input.as_object_mut()) {
            input.insert("returnSchema".into(), schema);
        }
    }

    fn start(&self, setup: &Setup<'_>) -> Result<Box<dyn Session>, DriverError> {
        if !setup.gateways.is_empty() {
            return unsupported("a gateway's entry of the configuration");
        }
        let names = self.names();
        let profile = setup.profile;
        let base = crate::scenario::kit_base_profile().map_err(failed)?;
        let policy = policy_of(profile, &base, names, setup.profiles)?;
        let model = profile.model.model.clone();
        // A session with no model is refused before any request, so the
        // format of its requests states nothing.
        if !model.trim().is_empty() && format_of_model(&model) != setup.format {
            return unsupported(format!(
                "the format `{}` for a model named `{model}`: today's harness chooses the \
                 format by the model's name",
                crate::wire::name(setup.format)
            ));
        }
        prepare(setup.state).map_err(|error| failed(format!("the state directory: {error}")))?;
        let mut session = TodaySession {
            today: self.clone(),
            names,
            state: setup.state.to_owned(),
            workspace: setup.workspace.to_owned(),
            gateway: setup.gateway.to_owned(),
            model,
            model_requests: profile.limits.model_requests,
            policy,
            process: spawn(
                self,
                setup.state,
                setup.gateway,
                profile.limits.model_requests,
            )?,
            earlier: Vec::new(),
            minted_earlier: Vec::new(),
            groups_earlier: Vec::new(),
            requests: 0,
            turns: 0,
            turn: None,
        };
        session.open()?;
        Ok(Box::new(session))
    }
}

/// Writes the files today's harness reads at its start: its private home
/// with the provider's settings, the script that stands for `runsc`, and the
/// sandbox's root and policy.
fn prepare(state: &Path) -> std::io::Result<()> {
    use std::{
        fs,
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    let home = state.join("home");
    fs::create_dir_all(&home)?;
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700))?;
    let mut config = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(home.join("config.json"))?;
    config.write_all(br#"{"version":1,"modelProvider":"openai-compatible-gateway"}"#)?;
    fs::create_dir_all(state.join("rootfs"))?;
    fs::create_dir_all(state.join("artifacts"))?;
    fs::write(state.join("policy.json"), "{}")?;
    let runsc = state.join("runsc");
    fs::write(&runsc, "#!/bin/sh\nexit 0\n")?;
    fs::set_permissions(&runsc, fs::Permissions::from_mode(0o700))
}

fn spawn(
    today: &Today,
    state: &Path,
    gateway: &str,
    model_requests: u64,
) -> Result<Process, DriverError> {
    let mut command = Command::new(&today.deno);
    command
        .arg("run")
        .arg("-A")
        // The lock file is read and never rewritten by a run of the kit.
        .arg("--frozen")
        .arg(
            today
                .harness
                .join(include_str!("../today-entry.txt").trim()),
        )
        .arg("interactive")
        .arg("--chat-session-db")
        .arg(state.join("chat.sqlite"))
        .arg("--max-model-turns")
        .arg(model_requests.to_string())
        .current_dir(&today.harness)
        .env_clear()
        .env("NO_COLOR", "1")
        .env("CF_HARNESS_HOME", state.join("home"))
        .env("CF_HARNESS_GATEWAY_BASE_URL", format!("{gateway}/"))
        .env("CF_HARNESS_GATEWAY_AUTH_MODE", "none")
        .env("CF_HARNESS_SANDBOX_RUNTIME", "runsc")
        .env("CF_HARNESS_RUNSC_BINARY", state.join("runsc"))
        .env("CF_HARNESS_SANDBOX_ROOTFS", state.join("rootfs"))
        .env("CF_HARNESS_RUNSC_CFC_POLICY", state.join("policy.json"))
        .env("CF_HARNESS_CHAT_ARTIFACT_ROOT", state.join("artifacts"))
        // The harness and everything it starts are one group of processes,
        // by which the kit finds what a run left.
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // The harness's own process needs the variables that find its cache and
    // its binaries, and none of the developer's settings for a harness.
    for name in ["PATH", "HOME", "DENO_DIR", "TMPDIR"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let mut child = command.spawn().map_err(|error| {
        failed(format!(
            "{} cannot be started: {error}",
            today.deno.display()
        ))
    })?;
    let shared = Arc::new(Shared {
        lines: Mutex::new(Lines::default()),
        changed: Condvar::new(),
        errors: Mutex::new(String::new()),
    });
    let output = child.stdout.take().expect("the output is piped");
    thread::spawn({
        let shared = shared.clone();
        move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                if let Ok(value) = serde_json::from_str(&line) {
                    shared.lock().received.push(value);
                    shared.changed.notify_all();
                }
            }
            shared.lock().ended = true;
            shared.changed.notify_all();
        }
    });
    let mut errors = child.stderr.take().expect("the errors are piped");
    thread::spawn({
        let shared = shared.clone();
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
    Ok(Process {
        stdin: child.stdin.take(),
        child,
        shared,
    })
}

impl TodaySession {
    /// Sends one request of the chat service and waits for its response.
    fn request(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Result<Value, Value>, DriverError> {
        self.requests += 1;
        let id = format!("kit-{}", self.requests);
        let line = json!({
            "type": "cf-harness.chat.request",
            "protocolVersion": 1,
            "requestId": id,
            "method": method,
            "params": params,
        });
        let stdin = self
            .process
            .stdin
            .as_mut()
            .ok_or_else(|| failed("the harness's input is closed"))?;
        writeln!(stdin, "{line}")
            .and_then(|()| stdin.flush())
            .map_err(|error| failed(format!("`{method}` could not be sent: {error}")))?;
        let shared = self.process.shared.clone();
        let response = |lines: &Lines| {
            lines
                .received
                .iter()
                .find(|line| {
                    text_of(line, "/type") == Some("cf-harness.chat.response")
                        && text_of(line, "/requestId") == Some(&id)
                })
                .cloned()
        };
        let (lines, _) = shared
            .changed
            .wait_timeout_while(shared.lock(), RESPONSE_LIMIT, |lines| {
                response(lines).is_none() && !lines.ended
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(response) = response(&lines) else {
            drop(lines);
            return Err(failed(format!(
                "`{method}` got no response; the harness wrote: {}",
                self.errors()
            )));
        };
        Ok(if response.get("ok") == Some(&Value::Bool(true)) {
            Ok(response.get("result").cloned().unwrap_or(Value::Null))
        } else {
            Err(response.get("error").cloned().unwrap_or(Value::Null))
        })
    }

    fn errors(&self) -> String {
        self.process
            .shared
            .errors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn open(&mut self) -> Result<(), DriverError> {
        let params = json!({
            "sessionId": SESSION,
            "workspace": { "hostPath": self.workspace },
            "model": self.model,
            "policy": self.policy,
        });
        match self.request("start_session", params)? {
            Ok(_) => Ok(()),
            Err(error) => Err(DriverError::Refused {
                class: text_of(&error, "/code").unwrap_or_default().to_owned(),
                message: text_of(&error, "/message").unwrap_or_default().to_owned(),
                field: None,
            }),
        }
    }

    /// Each identifier the current process minted that its output shows.
    fn minted(&self) -> Vec<String> {
        let lines = self.process.shared.lock();
        let mut identifiers = Vec::new();
        for line in &lines.received {
            for minted in minted_identifiers(&line.to_string()) {
                if !identifiers.contains(&minted) {
                    identifiers.push(minted);
                }
            }
        }
        identifiers
    }

    fn current(&self) -> Vec<Value> {
        let lines = self.process.shared.lock();
        lines
            .received
            .iter()
            .filter(|line| text_of(line, "/type") == Some("cf-harness.chat.event"))
            .filter_map(|line| translate(line.get("event")?, self.names))
            .collect()
    }

    /// The parameters of `start_turn` for these parts.
    fn turn_params(&self, parts: &[Part], turn: &str) -> Result<Value, DriverError> {
        // The chat service takes one text and a list of images for a
        // turn, with one binding for all of it.
        let (images, texts): (Vec<&Part>, Vec<&Part>) =
            parts.iter().partition(|part| part.image.is_some());
        let [part] = texts[..] else {
            return unsupported("a turn of more or fewer than one prompt part that is text");
        };
        if parts.iter().any(|part| part.label.is_some()) {
            return unsupported("a prompt part's label");
        }
        if images.iter().any(|image| image.evidence.is_some()) {
            return unsupported("evidence for a prompt part that is an image");
        }
        let mut attachments = Vec::new();
        for image in images.iter().filter_map(|part| part.image.as_ref()) {
            let path = self.workspace.join(&image.file);
            let bytes = std::fs::read(&path)
                .map_err(|error| failed(format!("the image `{}`: {error}", image.file)))?;
            attachments.push(json!({
                "type": "cf-harness.image-attachment",
                "hostPath": path,
                "mediaType": image.media_type,
                "bytes": bytes.len(),
                "digest": format!("sha256:{}", Digest::of(&bytes).as_str()),
            }));
        }
        let role = match part.role {
            PromptRole::DirectCommand => "direct-command",
            PromptRole::Context => "context",
            PromptRole::Quote => "quote",
        };
        let mut policy = self.policy.clone();
        match &part.evidence {
            Some(Evidence::Kit { subject, .. }) => {
                policy["promptSlot"] = json!({
                    "type": PROMPT_SLOT_BOUND,
                    "source": "harness-kit",
                    "role": role,
                    "kernelName": "harness-kit",
                    "surface": "harness-kit",
                    "subject": subject,
                });
            }
            Some(Evidence::Record(_)) => return unsupported("evidence written as a record"),
            None if part.role == PromptRole::DirectCommand => {
                return unsupported(
                    "a direct command without evidence: today's harness takes the caller's \
                     binding as the evidence",
                );
            }
            None => {}
        }
        let mut input = json!({ "text": part.text });
        if !attachments.is_empty() {
            input["imageAttachments"] = Value::Array(attachments);
        }
        Ok(json!({
            "sessionId": SESSION,
            "turnId": turn,
            "input": input,
            "policy": policy,
        }))
    }
}

/// Each identifier in `text` of the form today's harness mints: 32
/// hexadecimal digits in groups of 8, 4, 4, 4, and 12.
fn minted_identifiers(text: &str) -> Vec<String> {
    const GROUPS: [usize; 5] = [8, 4, 4, 4, 12];
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut start = 0;
    while start + 36 <= bytes.len() {
        let candidate = &bytes[start..start + 36];
        let mut at = 0;
        let matches = GROUPS.iter().enumerate().all(|(index, length)| {
            let digits = candidate[at..at + length]
                .iter()
                .all(|byte| byte.is_ascii_hexdigit());
            at += length;
            let separated = index == GROUPS.len() - 1 || candidate[at] == b'-';
            at += 1;
            digits && separated
        });
        if matches {
            found.push(String::from_utf8_lossy(candidate).into_owned());
            start += 36;
        } else {
            start += 1;
        }
    }
    found
}

fn refusal(error: &Value) -> Accepted {
    Accepted::Refused {
        class: text_of(error, "/code").unwrap_or_default().to_owned(),
        message: text_of(error, "/message").unwrap_or_default().to_owned(),
    }
}

impl Session for TodaySession {
    fn start_turn(&mut self, parts: &[Part]) -> Result<Accepted, DriverError> {
        let turn = format!("kit-turn-{}", self.turns + 1);
        let params = self.turn_params(parts, &turn)?;
        Ok(match self.request("start_turn", params)? {
            Ok(_) => {
                self.turns += 1;
                self.turn = Some(turn);
                Accepted::Accepted
            }
            Err(error) => refusal(&error),
        })
    }

    fn message(&mut self, _parts: &[Part]) -> Result<Accepted, DriverError> {
        unsupported("prompt parts for a run in flight: the chat service has no such request")
    }

    fn cancel(&mut self) -> Result<(), DriverError> {
        let params = json!({ "sessionId": SESSION, "turnId": self.turn });
        match self.request("cancel_turn", params)? {
            Ok(_) => Ok(()),
            Err(error) => Err(failed(format!("`cancel_turn` was refused: {error}"))),
        }
    }

    fn close(&mut self) -> Result<(), DriverError> {
        match self.request("close_session", json!({ "sessionId": SESSION }))? {
            Ok(_) => Ok(()),
            Err(error) => Err(failed(format!("`close_session` was refused: {error}"))),
        }
    }

    fn await_run_end(&mut self, limit: Duration) -> Result<bool, DriverError> {
        let Some(turn) = self.turn.clone() else {
            return Err(failed("no turn was started"));
        };
        let shared = self.process.shared.clone();
        // The chat service sends `turn_canceled` when it accepts the
        // cancellation, before the loop has stopped. The run has ended when
        // the session's status after that is no longer one of a run in
        // flight.
        let ended = |lines: &Lines| {
            let mut canceled = false;
            lines.received.iter().any(|line| {
                let kind = text_of(line, "/event/kind");
                if text_of(line, "/turnId") == Some(&turn) {
                    canceled |= kind == Some("turn_canceled");
                    if matches!(kind, Some("turn_completed" | "turn_failed")) {
                        return true;
                    }
                }
                canceled
                    && (kind == Some("session_closed")
                        || (kind == Some("status_changed")
                            && !matches!(
                                text_of(line, "/event/session/status"),
                                Some("turn_running" | "canceling")
                            )))
            })
        };
        let deadline = Instant::now() + limit;
        let mut lines = shared.lock();
        loop {
            if ended(&lines) {
                return Ok(true);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if lines.ended || left.is_zero() {
                return Ok(false);
            }
            lines = shared
                .changed
                .wait_timeout(lines, left)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }

    fn events(&mut self) -> Result<Vec<Value>, DriverError> {
        let mut events = self.earlier.clone();
        events.extend(self.current());
        Ok(events)
    }

    fn events_from(&mut self, after: usize) -> Result<Vec<Value>, DriverError> {
        if !self.earlier.is_empty() {
            return unsupported("reading events from a position after a restart");
        }
        // The chat service numbers every event it sends, and the kit's
        // events are those with a counterpart. The position after the first
        // `after` of the kit's events is the number of the last of them.
        let sequence = match after.checked_sub(1) {
            None => Some(0),
            Some(last) => {
                let lines = self.process.shared.lock();
                lines
                    .received
                    .iter()
                    .filter(|line| text_of(line, "/type") == Some("cf-harness.chat.event"))
                    .filter(|line| {
                        line.get("event")
                            .is_some_and(|event| translate(event, self.names).is_some())
                    })
                    .nth(last)
                    .and_then(|line| line.get("sequence")?.as_u64())
            }
        };
        let Some(sequence) = sequence else {
            return Ok(Vec::new());
        };
        let params = json!({ "sessionId": SESSION, "afterSequence": sequence });
        let listed = match self.request("list_events", params)? {
            Ok(listed) => listed,
            Err(error) => return Err(failed(format!("`list_events` was refused: {error}"))),
        };
        let events = listed
            .get("events")
            .and_then(Value::as_array)
            .ok_or_else(|| failed("`list_events` returned no list of events"))?;
        Ok(events
            .iter()
            .filter_map(|envelope| translate(envelope.get("event")?, self.names))
            .collect())
    }

    fn export(&mut self) -> Result<Export, DriverError> {
        unsupported("an export of the session: the chat service has no such request")
    }

    fn kill(&mut self) -> Result<(), DriverError> {
        self.process.kill();
        let current = self.current();
        self.earlier.extend(current);
        let minted = self.minted();
        self.minted_earlier.extend(minted);
        self.groups_earlier.push(self.process.child.id());
        Ok(())
    }

    fn start_again(&mut self) -> Result<(), DriverError> {
        self.process = spawn(&self.today, &self.state, &self.gateway, self.model_requests)?;
        // Today's harness restores the sessions of its store when it starts,
        // so the session is there already.
        let params = json!({ "sessionId": SESSION });
        match self.request("status", params)? {
            Ok(_) => Ok(()),
            Err(error) => Err(failed(format!("`status` was refused: {error}"))),
        }
    }

    fn identifiers(&mut self) -> Vec<String> {
        // The session and turn identifiers are fixed, and the two
        // directories are the same in both worlds. Each run of the loop has
        // an identifier the harness mints, which its output shows.
        let mut identifiers = self.minted_earlier.clone();
        for minted in self.minted() {
            if !identifiers.contains(&minted) {
                identifiers.push(minted);
            }
        }
        identifiers
    }

    fn stop(&mut self) -> String {
        self.process.stdin = None;
        self.process.kill();
        self.errors()
    }

    fn left_running(&mut self) -> Result<usize, DriverError> {
        self.groups_earlier
            .iter()
            .chain([&self.process.child.id()])
            .map(|group| crate::binary::left_running(*group))
            .sum::<std::io::Result<usize>>()
            .map_err(|error| DriverError::Failed(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_event_of_the_chat_service_with_a_counterpart_is_translated() {
        let names = NameTable::today();
        let denied = json!({ "kind": "tool_completed", "status": "denied",
            "tool": { "toolCallId": "c1", "toolId": "finish_task" },
            "resultSummary": "{\"type\":\"cf-harness.observation-denied\"}" });
        let translated = translate(&denied, names).unwrap();
        assert_eq!(translated["kind"], "tool-call-outcome");
        assert_eq!(translated["body"]["record"]["tool"], "finish");
        assert_eq!(
            translated["body"]["record"]["outcome"]["disposition"]["state"],
            "refused"
        );
        let invalid = json!({ "kind": "tool_completed", "status": "completed",
            "tool": { "toolCallId": "c1", "toolId": "no_such_tool" },
            "resultSummary": "{\"type\":\"cf-harness.invalid-tool-call\"}" });
        assert_eq!(
            translate(&invalid, names).unwrap()["body"]["record"]["outcome"]["disposition"],
            json!({ "state": "failed", "correctable": true })
        );
        let completed = json!({ "kind": "turn_completed", "turnId": "t", "finalText": "Done." });
        assert_eq!(
            translate(&completed, names).unwrap(),
            json!({ "kind": "run-completed", "body": { "report": { "outcome": {
                "state": "completed", "message": "Done." } } } })
        );
        assert_eq!(translate(&json!({ "kind": "status_changed" }), names), None);
    }

    #[test]
    fn a_profile_that_changes_what_cannot_be_forwarded_is_unsupported() {
        let base = crate::scenario::kit_base_profile().unwrap();
        let names = NameTable::today();
        let changed = |change: &dyn Fn(&mut Value)| {
            let mut profile = serde_json::to_value(&base).unwrap();
            change(&mut profile);
            let profile: Profile = serde_json::from_value(profile).unwrap();
            policy_of(&profile, &base, names, &BTreeMap::new())
        };
        assert!(changed(&|_| {}).is_ok());
        assert!(changed(&|profile| profile["limits"]["model_requests"] = json!(3)).is_ok());
        for change in [
            (&|profile: &mut Value| profile["limits"]["tool_calls"] = json!(2))
                as &dyn Fn(&mut Value),
            &|profile| profile["limits"]["elapsed_ms"] = json!(5),
            &|profile| profile["limits"]["output_bytes"] = json!(10),
            &|profile| profile["limits"]["model_attempts"] = json!(2),
            &|profile| profile["limits"]["context_tokens"] = json!(1000),
            &|profile| profile["mounts"][0]["writable"] = json!(false),
            &|profile| profile["working_directory"] = json!("/workspace/sub"),
        ] {
            assert!(matches!(changed(change), Err(DriverError::Unsupported(_))));
        }
    }

    #[test]
    fn minted_identifiers_are_found_in_text() {
        let text = "outputId 8adc94a7-849c-47d3-af1b-16e0515fb4a0:delegate_task:1 and \
                    e545e7eb-483a-44b0-b630-646966a0e86b, not 8adc94a7-849c-47d3-af1b";
        assert_eq!(
            minted_identifiers(text),
            [
                "8adc94a7-849c-47d3-af1b-16e0515fb4a0",
                "e545e7eb-483a-44b0-b630-646966a0e86b"
            ]
        );
    }

    #[test]
    fn the_format_follows_the_models_name() {
        assert_eq!(format_of_model("gpt-kit"), WireFormat::Responses);
        assert_eq!(format_of_model("kit-chat"), WireFormat::ChatCompletions);
    }

    #[test]
    fn a_delegate_call_states_the_schema_of_the_result_its_child_profile_owes() {
        let schema = json!({ "type": "object", "required": ["word"] });
        let mut owing = crate::scenario::kit_child_profile().unwrap();
        owing.owes = vec![ProfileOwed::Result {
            schema: schema.clone(),
        }];
        let profiles = BTreeMap::from([
            ("default".to_owned(), owing),
            (
                "plain".to_owned(),
                crate::scenario::kit_child_profile().unwrap(),
            ),
        ]);
        let today = Today::in_this_checkout();
        let adapted = |tool: &str, mut input: Value| {
            today.adapt_call(tool, &mut input, &profiles);
            input
        };
        assert_eq!(
            adapted("delegate", json!({ "goal": "Look." })),
            json!({ "goal": "Look.", "returnSchema": schema })
        );
        assert_eq!(
            adapted("delegate", json!({ "goal": "Look.", "profile": "plain" })),
            json!({ "goal": "Look.", "profile": "plain" })
        );
        assert_eq!(
            adapted("finish", json!({ "message": "Done." })),
            json!({ "message": "Done." })
        );
    }
}
