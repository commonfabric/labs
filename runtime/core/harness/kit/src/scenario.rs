//! A scenario (HTEST-10): one JSON file that states a profile, fixtures,
//! prompt parts with their roles, the gateway's script, faults, and
//! expectations, with the clauses and requirements it checks and whether it
//! states a behavior today's harness also has (HTEST-16).
//!
//! `README.md` describes the file. This module reads one and refuses what
//! the kit could not run or count.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs,
    path::{Path, PathBuf},
};

use base64::Engine;
use harness_records::{Label, Profile, PromptEvidence, PromptRole};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{endpoint::EndpointScript, expect::Expectation, gateway::Script};

/// The directory of this crate's scenarios.
pub fn scenarios_directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios")
}

/// The tier a scenario runs in (HTEST-14).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    /// Needs no sandbox, and runs for every pull request.
    First,
    /// Needs a real `runsc`.
    Second,
    /// Checks a gateway adapter against recorded traffic.
    Third,
}

impl Tier {
    /// The tier's number, as a scenario writes it.
    pub fn number(self) -> u8 {
        match self {
            Self::First => 1,
            Self::Second => 2,
            Self::Third => 3,
        }
    }
}

impl<'de> Deserialize<'de> for Tier {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match u8::deserialize(deserializer)? {
            1 => Ok(Self::First),
            2 => Ok(Self::Second),
            3 => Ok(Self::Third),
            other => Err(serde::de::Error::custom(format!(
                "a tier is 1, 2, or 3, and this is {other}"
            ))),
        }
    }
}

impl Serialize for Tier {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.number())
    }
}

/// Whether a scenario states a behavior today's harness also has (HTEST-16).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Today {
    /// Whether today's harness has the behavior. A scenario marked so passes
    /// against today's harness through the adapter (T-HTEST-7).
    pub kept: bool,
    /// For a scenario that is not kept: each requirement that changes what
    /// today's harness does, or that states a behavior it lacks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_by: Vec<String>,
    /// For a scenario that is not kept: what today's harness does instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub does: Option<String>,
}

/// The clauses, requirements, and tests a scenario checks (HTEST-10).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checks {
    /// Clauses of the agent harness specifications, as `AH-TOOL-5`.
    #[serde(default)]
    pub clauses: Vec<String>,
    /// Requirements of modules 26 to 28, as `AGENT-14`.
    #[serde(default)]
    pub requirements: Vec<String>,
    /// The tests of modules 26 to 29 the scenario is a part of, as
    /// `T-AGENT-17`.
    #[serde(default)]
    pub tests: Vec<String>,
}

/// Who binds a direct command's evidence in a scenario.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Evidence {
    /// The kit binds the part, as the surface the session's configuration
    /// names, to this subject (RUN-26).
    Kit {
        /// The subject who gave the command.
        subject: String,
        /// A name, within the scenario, for the surface's capture of the
        /// command (AGENT-50). Two parts that state the same name present
        /// the same capture, so their evidence holds the same identifier.
        /// A part that states none is a capture of its own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capture: Option<String>,
        /// Whether the evidence names no capture at all, which the loop
        /// does not accept (AGENT-50).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_capture: bool,
    },
    /// This record, as written: for evidence from an unnamed surface or
    /// over other bytes.
    Record(Box<PromptEvidence>),
}

/// One part of a prompt in a scenario (AGENT-50).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    /// The role the sender states.
    pub role: PromptRole,
    /// The part's text, for a part that is text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The part's image, for a part that is an image (AGENT-50).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,
    /// The label the sender states.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
    /// The evidence the part arrives with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Evidence>,
}

/// The image of a prompt part: an attachment under AGENT-48.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    /// The image's media type, as `image/png`.
    pub media_type: String,
    /// The path of the sandbox fixture's file that holds the image.
    pub file: String,
}

/// The prompt parts of a turn, and whether the harness is to refuse them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prompt {
    /// The parts.
    pub parts: Vec<Part>,
    /// Whether the scenario expects the harness to refuse the request, with
    /// a class.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refused: bool,
}

/// A step of the gateway's script that a scenario acts on, counted from 1.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepRef {
    /// The step.
    pub step: usize,
}

/// A number of requests the gateway has received.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestCount {
    /// The number.
    pub count: usize,
}

/// A call of a tool endpoint that a scenario resolves.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallRef {
    /// The endpoint's name.
    pub endpoint: String,
    /// The call, in the order the endpoint first received each, from 1.
    pub call: usize,
}

/// A request with no parameters.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Nothing {}

/// One thing the kit does as the caller of the harness, in order. A fault is
/// an action too: a restart while a request is in flight is `await_request`
/// on a held step and then `restart`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    /// Start a turn and wait until its run has ended.
    Turn(Prompt),
    /// Start a turn and return when the harness has accepted or refused it.
    Start(Prompt),
    /// Add prompt parts to the run in flight.
    Message(Prompt),
    /// Cancel the run in flight.
    Cancel(Nothing),
    /// Close the session.
    Close(Nothing),
    /// Wait until the gateway has received this many requests.
    AwaitRequest(RequestCount),
    /// Wait until the run in flight has ended.
    AwaitRunEnd(Nothing),
    /// Wait until the harness has closed the connection of the request that
    /// is held at a step of the gateway's script, as a harness that stops a
    /// model request does.
    AwaitClose(StepRef),
    /// Send the response of a held step of the gateway's script.
    Release(StepRef),
    /// Kill the harness while the request of a held step is in flight, and
    /// start it again over the same store. The gateway expects that request
    /// a second time (HTEST-9).
    Restart(StepRef),
    /// Kill the harness and start it again over the same store, where the
    /// scenario expects no request a second time.
    Kill(Nothing),
    /// Give a pending call of a tool endpoint its outcome.
    Resolve(CallRef),
    /// Wait until a call has arrived at a tool endpoint. A call whose entry
    /// the endpoint holds is in flight once it has arrived, and a `kill`
    /// after this action ends the harness's process while it is.
    AwaitCall(CallRef),
}

/// A file a scenario places in the sandbox's workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxFile {
    /// The path under the first mount of the profile.
    pub path: String,
    /// The file's text, for a file that is text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The file's bytes as base64, for a file that is not text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base64: Option<String>,
}

impl SandboxFile {
    /// The file's bytes.
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        match &self.base64 {
            Some(text) => base64::engine::general_purpose::STANDARD
                .decode(text)
                .map_err(|error| format!("the fixture file `{}`: {error}", self.path)),
            None => Ok(self.text.clone().into_bytes()),
        }
    }
}

/// How a scenario expects the harness to answer the opening of its session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Open {
    /// Whether the scenario expects the harness to refuse the session, with
    /// a class, before any model request.
    #[serde(default)]
    pub refused: bool,
    /// The class of the refusal. A scenario marked as kept states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// The field at fault that the refusal names (RUN-14). A scenario marked
    /// as kept states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

impl Open {
    /// What of a refusal differs from what the scenario states, as a
    /// sentence each.
    pub fn mismatch(&self, class: &str, field: Option<&str>) -> Vec<String> {
        let mut found = Vec::new();
        if let Some(wanted) = &self.class
            && wanted != class
        {
            found.push(format!(
                "the refusal of the session has the class `{class}`, not `{wanted}`"
            ));
        }
        if self.field.is_some() && self.field.as_deref() != field {
            found.push(format!(
                "the refusal of the session names the field {field:?}, not {:?}",
                self.field
            ));
        }
        found
    }
}

/// The fixtures of a scenario (HTEST-10).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fixtures {
    /// The named profiles the harness's configuration holds beside the
    /// session's own, each as a profile of `scenarios/profiles/` with
    /// changes. A child profile the session's profile names is one of them
    /// (RUN-13).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, ProfileSource>,
    /// Changes of what the harness's configuration says of a gateway, by
    /// the name a profile states: a merge patch of its entry, or null for a
    /// gateway the configuration does not name. A price table is one
    /// (AGENT-6, AGENT-23).
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub gateways: Map<String, Value>,
    /// The tool endpoints the kit serves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub endpoints: Vec<EndpointScript>,
    /// The files of the sandbox's workspace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sandbox: Vec<SandboxFile>,
    /// The fixture of the row server, in the form the package that builds
    /// the Fabric provider states. The kit holds it and reads nothing of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<Value>,
}

/// Two worlds that differ in exactly one value, the one that is to stay
/// hidden (HTEST-12). A scenario writes a value as `{{world.NAME}}`. A name
/// whose value is the same in both worlds is a value the scenario writes in
/// several places.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Worlds {
    /// The values of the first world, by name.
    pub a: BTreeMap<String, String>,
    /// The values of the second world, by name.
    pub b: BTreeMap<String, String>,
    /// The requests the gateway received that are the same bytes in both
    /// worlds, counted from 1. Absent means every request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_requests: Option<Vec<usize>>,
}

/// A scenario's profile: a named profile of `scenarios/profiles/`, with
/// changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileSource {
    /// The file under `scenarios/profiles/`, without `.json`.
    pub base: String,
    /// A JSON merge patch (RFC 7396) applied to the base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<Value>,
}

/// A scenario file, as written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    title: String,
    tier: Tier,
    today: Today,
    checks: Checks,
    profile: ProfileSource,
    #[serde(default)]
    open: Open,
    #[serde(default)]
    fixtures: Fixtures,
    #[serde(default)]
    worlds: Option<Worlds>,
    gateway: Script,
    actions: Vec<Action>,
    #[serde(default)]
    expect: Vec<Expectation>,
}

/// A scenario in one world: everything the kit runs and checks.
#[derive(Clone, Debug, PartialEq)]
pub struct Scenario {
    /// The scenario's name: its file's name without `.json`.
    pub name: String,
    /// One sentence that states the behavior.
    pub title: String,
    /// The tier.
    pub tier: Tier,
    /// Whether today's harness has the behavior.
    pub today: Today,
    /// What the scenario checks.
    pub checks: Checks,
    /// The profile.
    pub profile: Profile,
    /// The named profiles of [`Fixtures::profiles`], each read.
    pub profiles: BTreeMap<String, Profile>,
    /// How the harness is to answer the opening of the session.
    pub open: Open,
    /// The fixtures.
    pub fixtures: Fixtures,
    /// The gateway's script.
    pub gateway: Script,
    /// What the kit does as the caller.
    pub actions: Vec<Action>,
    /// The expectations.
    pub expect: Vec<Expectation>,
}

/// A scenario file that has been read: the scenario in each of its worlds.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    /// The scenario with no world's values, for a scenario that states no
    /// worlds, and otherwise the scenario in the first world.
    pub scenario: Scenario,
    /// The scenario in the second world, and which requests are to be the
    /// same bytes in both, for a scenario that states worlds.
    pub paired: Option<Paired>,
}

/// The second world of a scenario.
#[derive(Clone, Debug, PartialEq)]
pub struct Paired {
    /// The scenario in the second world.
    pub scenario: Scenario,
    /// The requests that are the same bytes in both worlds, counted from 1.
    /// Absent means every request.
    pub same_requests: Option<Vec<usize>>,
    /// The value that is to stay hidden, in the first world and in the
    /// second.
    pub hidden: [String; 2],
}

/// Why a scenario file was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invalid {
    /// The file.
    pub path: PathBuf,
    /// What is wrong with it.
    pub problem: String,
}

impl fmt::Display for Invalid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.path.display(), self.problem)
    }
}

impl std::error::Error for Invalid {}

/// Applies the JSON merge patch `patch` to `target` (RFC 7396).
pub fn merge(target: &mut Value, patch: &Value) {
    let Value::Object(changes) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    let members = target.as_object_mut().expect("the target is an object");
    for (name, change) in changes {
        if change.is_null() {
            members.remove(name);
        } else {
            merge(members.entry(name.clone()).or_insert(Value::Null), change);
        }
    }
}

/// Writes each world value into the strings of `value`, at `{{world.NAME}}`.
fn place_world(value: &mut Value, values: &BTreeMap<String, String>) -> Result<(), String> {
    match value {
        Value::String(text) => {
            let mut result = String::new();
            let mut rest = text.as_str();
            while let Some(start) = rest.find("{{world.") {
                result.push_str(&rest[..start]);
                let after = &rest[start + "{{world.".len()..];
                let end = after
                    .find("}}")
                    .ok_or_else(|| format!("`{text}` opens a world value and does not close it"))?;
                let name = &after[..end];
                let found = values
                    .get(name)
                    .ok_or_else(|| format!("no world states a value named `{name}`"))?;
                result.push_str(found);
                rest = &after[end + 2..];
            }
            result.push_str(rest);
            *text = result;
        }
        Value::Array(items) => {
            for item in items {
                place_world(item, values)?;
            }
        }
        Value::Object(members) => {
            for member in members.values_mut() {
                place_world(member, values)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn is_identifier(text: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| {
        text.strip_prefix(prefix).is_some_and(|rest| {
            let digits = rest.strip_suffix('a').unwrap_or(rest);
            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
        })
    })
}

impl Scenario {
    fn check(&self) -> Result<(), String> {
        if self.title.trim().is_empty() {
            return Err("the title is empty".into());
        }
        if self.checks.clauses.is_empty() && self.checks.requirements.is_empty() {
            return Err("the scenario lists no clause and no requirement (HTEST-10)".into());
        }
        for clause in &self.checks.clauses {
            if !clause.starts_with("AH-") {
                return Err(format!(
                    "`{clause}` is not a clause of the form `AH-TOOL-5`"
                ));
            }
        }
        for requirement in self
            .checks
            .requirements
            .iter()
            .chain(&self.today.changed_by)
        {
            if !is_identifier(requirement, &["AGENT-", "TOOL-", "RUN-", "HTEST-"]) {
                return Err(format!(
                    "`{requirement}` is not a requirement of modules 26 to 29"
                ));
            }
        }
        for test in &self.checks.tests {
            if !is_identifier(test, &["T-AGENT-", "T-TOOL-", "T-RUN-", "T-HTEST-"]) {
                return Err(format!("`{test}` is not a test of modules 26 to 29"));
            }
        }
        match (self.today.kept, self.today.changed_by.is_empty()) {
            (true, false) => {
                return Err(
                    "a scenario marked as kept names no requirement that changes it".into(),
                );
            }
            (false, true) => {
                return Err(
                    "a scenario that is not marked as kept names the requirement \
                     that changes what today's harness does (T-HTEST-7)"
                        .into(),
                );
            }
            _ => {}
        }
        if self.today.kept && self.today.does.is_some() {
            return Err(
                "a scenario marked as kept does not state what today's harness \
                 does instead"
                    .into(),
            );
        }
        if !self.today.kept
            && self
                .today
                .does
                .as_deref()
                .is_none_or(|does| does.trim().is_empty())
        {
            return Err(
                "a scenario that is not marked as kept states what today's harness \
                 does instead"
                    .into(),
            );
        }
        if self.open.refused && !(self.actions.is_empty() && self.gateway.steps.is_empty()) {
            return Err(
                "a scenario that expects its session to be refused states no action and no \
                 step of the gateway's script, since no session exists"
                    .into(),
            );
        }
        if (self.open.class.is_some() || self.open.field.is_some())
            && (self.today.kept || !self.open.refused)
        {
            return Err(
                "a class and a field are of a refusal, and a scenario marked as kept states \
                 neither"
                    .into(),
            );
        }
        for name in &self.profile.child_profiles {
            if !self.profiles.contains_key(name.as_str()) {
                return Err(format!(
                    "the profile names the child profile `{}`, and no fixture is a profile \
                     of that name",
                    name.as_str()
                ));
            }
        }
        for file in &self.fixtures.sandbox {
            if file.base64.is_some() && !file.text.is_empty() {
                return Err(format!(
                    "the fixture file `{}` states a text and bytes as base64",
                    file.path
                ));
            }
            file.bytes()?;
        }
        let steps = self.gateway.steps.len();
        for action in &self.actions {
            if let Action::Turn(prompt) | Action::Start(prompt) | Action::Message(prompt) = action {
                for part in &prompt.parts {
                    if let Some(Evidence::Kit {
                        capture: Some(name),
                        no_capture: true,
                        ..
                    }) = &part.evidence
                    {
                        return Err(format!(
                            "a prompt part's evidence names the capture `{name}` and states \
                             that it names none"
                        ));
                    }
                    let Some(image) = &part.image else { continue };
                    if !part.text.is_empty() {
                        return Err("a prompt part states a text and an image".into());
                    }
                    if !self
                        .fixtures
                        .sandbox
                        .iter()
                        .any(|file| file.path == image.file)
                    {
                        return Err(format!(
                            "a prompt part's image is the file `{}`, and the sandbox fixture \
                             holds no file of that path",
                            image.file
                        ));
                    }
                }
            }
            match action {
                Action::Release(StepRef { step })
                | Action::Restart(StepRef { step })
                | Action::AwaitClose(StepRef { step }) => {
                    let held = step
                        .checked_sub(1)
                        .and_then(|index| self.gateway.steps.get(index))
                        .is_some_and(|step| step.hold);
                    if !held {
                        return Err(format!(
                            "an action names step {step}, and the script of {steps} steps \
                             holds no response there"
                        ));
                    }
                }
                Action::Resolve(CallRef { endpoint, call })
                | Action::AwaitCall(CallRef { endpoint, call }) => {
                    if !self
                        .fixtures
                        .endpoints
                        .iter()
                        .any(|fixture| &fixture.name == endpoint)
                    {
                        return Err(format!("no fixture is an endpoint named `{endpoint}`"));
                    }
                    if *call == 0 {
                        return Err("a call is counted from 1".into());
                    }
                }
                Action::AwaitRequest(RequestCount { count }) if *count == 0 => {
                    return Err("an action waits for no request".into());
                }
                _ => {}
            }
        }
        let mut names = BTreeSet::new();
        for endpoint in &self.fixtures.endpoints {
            if !names.insert(&endpoint.name) {
                return Err(format!(
                    "two fixtures are endpoints named `{}`",
                    endpoint.name
                ));
            }
        }
        for expectation in &self.expect {
            expectation.check(self)?;
        }
        Ok(())
    }
}

/// Reads the profile `scenarios/profiles/NAME.json` beside `directory`.
fn base_profile(directory: &Path, name: &str) -> Result<Value, String> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(format!("`{name}` is not the name of a profile"));
    }
    let path = directory.join("profiles").join(format!("{name}.json"));
    let text = fs::read_to_string(&path)
        .map_err(|error| format!("the profile {} cannot be read: {error}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|error| format!("the profile {} is not JSON: {error}", path.display()))
}

/// The kit's base profile, `scenarios/profiles/base.json`.
pub fn kit_base_profile() -> Result<Profile, String> {
    kit_profile("base")
}

/// The kit's profile of a child, `scenarios/profiles/child.json`: the tools,
/// the limits, and the mounts today's harness gives the child it names
/// `default`.
pub fn kit_child_profile() -> Result<Profile, String> {
    kit_profile("child")
}

fn kit_profile(name: &str) -> Result<Profile, String> {
    let profile = base_profile(&scenarios_directory(), name)?;
    serde_json::from_value(profile).map_err(|error| {
        format!("the profile `{name}` is not a profile of the records crate: {error}")
    })
}

fn in_world(
    name: &str,
    directory: &Path,
    mut document: Value,
    values: &BTreeMap<String, String>,
) -> Result<Scenario, String> {
    place_world(&mut document, values)?;
    let file: File = serde_json::from_value(document).map_err(|error| error.to_string())?;
    let mut profile = base_profile(directory, &file.profile.base)?;
    if let Some(patch) = &file.profile.merge {
        merge(&mut profile, patch);
    }
    let profile: Profile = serde_json::from_value(profile)
        .map_err(|error| format!("the profile is not a profile of the records crate: {error}"))?;
    let mut profiles = BTreeMap::new();
    for (named, source) in &file.fixtures.profiles {
        let mut value = base_profile(directory, &source.base)?;
        if let Some(patch) = &source.merge {
            merge(&mut value, patch);
        }
        let read: Profile = serde_json::from_value(value).map_err(|error| {
            format!("the profile `{named}` is not a profile of the records crate: {error}")
        })?;
        profiles.insert(named.clone(), read);
    }
    let scenario = Scenario {
        name: name.to_owned(),
        title: file.title,
        tier: file.tier,
        today: file.today,
        checks: file.checks,
        profile,
        profiles,
        open: file.open,
        fixtures: file.fixtures,
        gateway: file.gateway,
        actions: file.actions,
        expect: file.expect,
    };
    scenario.check()?;
    Ok(scenario)
}

/// Reads the scenario file at `path`.
pub fn load(path: &Path) -> Result<Loaded, Invalid> {
    let invalid = |problem: String| Invalid {
        path: path.to_owned(),
        problem,
    };
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| invalid("the file has no name".into()))?;
    let directory = path.parent().unwrap_or(Path::new("."));
    let text = fs::read_to_string(path).map_err(|error| invalid(error.to_string()))?;
    parse(name, &text, directory).map_err(invalid)
}

/// Reads a scenario named `name` from `text`. Its profile is read from
/// `profiles/` under `directory`.
pub fn parse(name: &str, text: &str, directory: &Path) -> Result<Loaded, String> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err("a scenario's file name is lowercase letters, digits, and hyphens".into());
    }
    let document: Value =
        serde_json::from_str(text).map_err(|error| format!("not JSON: {error}"))?;
    let worlds: Option<Worlds> = match document.get("worlds") {
        Some(worlds) => Some(
            serde_json::from_value(worlds.clone())
                .map_err(|error| format!("the worlds: {error}"))?,
        ),
        None => None,
    };
    let Some(worlds) = worlds else {
        let scenario = in_world(name, directory, document, &BTreeMap::new())?;
        return Ok(Loaded {
            scenario,
            paired: None,
        });
    };
    if worlds.a.keys().ne(worlds.b.keys()) {
        return Err("the two worlds state values of different names".into());
    }
    let differing: Vec<&String> = worlds
        .a
        .iter()
        .filter(|(name, value)| worlds.b.get(*name) != Some(value))
        .map(|(name, _)| name)
        .collect();
    let [hidden] = differing[..] else {
        return Err(format!(
            "the two worlds differ in {} values, and HTEST-12 compares worlds that differ in              exactly one",
            differing.len()
        ));
    };
    let hidden = [worlds.a[hidden].clone(), worlds.b[hidden].clone()];
    for value in &hidden {
        // The comparison replaces each time and each identifier the harness
        // minted, so a hidden value of either form would be replaced and the
        // two worlds would compare equal whatever the harness showed.
        if crate::worlds::holds_time(value) {
            return Err(format!(
                "the hidden value `{value}` holds a time, which the comparison replaces"
            ));
        }
        if crate::worlds::holds_identifier_form(value) {
            return Err(format!(
                "the hidden value `{value}` has the form of an identifier, which the                  comparison replaces where the harness minted it"
            ));
        }
        if value.is_empty() {
            return Err("a hidden value is empty".into());
        }
    }
    if worlds
        .same_requests
        .iter()
        .flatten()
        .any(|&request| request == 0)
    {
        return Err("a request is counted from 1".into());
    }
    // The worlds' own values are not written into themselves.
    let mut body = document;
    if let Some(members) = body.as_object_mut() {
        members.remove("worlds");
    }
    let first = in_world(name, directory, body.clone(), &worlds.a)?;
    let second = in_world(name, directory, body, &worlds.b)?;
    Ok(Loaded {
        scenario: first,
        paired: Some(Paired {
            scenario: second,
            same_requests: worlds.same_requests,
            hidden,
        }),
    })
}

/// Reads every scenario file of `directory`, in the order of their names.
pub fn load_all(directory: &Path) -> Result<Vec<Loaded>, Invalid> {
    let invalid = |problem: String| Invalid {
        path: directory.to_owned(),
        problem,
    };
    let mut paths = Vec::new();
    for entry in fs::read_dir(directory).map_err(|error| invalid(error.to_string()))? {
        let path = entry.map_err(|error| invalid(error.to_string()))?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            paths.push(path);
        }
    }
    paths.sort();
    paths.iter().map(|path| load(path)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::temp::TempDir;
    use serde_json::json;

    /// A scenario file with every required member, which a test changes.
    fn document() -> Value {
        json!({
            "title": "A turn ends when the model's response holds no tool call",
            "tier": 1,
            "today": { "kept": true },
            "checks": { "clauses": ["AH-LIFE-1"], "requirements": ["AGENT-11"], "tests": [] },
            "profile": { "base": "base" },
            "gateway": { "format": "responses", "steps": [
                { "respond": { "message": { "text": "Hello." } } },
            ] },
            "actions": [
                { "turn": { "parts": [{ "role": "context", "text": "Say hello." }] } },
            ],
            "expect": [{ "requests": { "count": 1 } }],
        })
    }

    /// Writes `document` as `NAME.json` in a directory that holds the kit's
    /// base profile, and reads it.
    fn read(name: &str, document: &Value) -> Result<Loaded, Invalid> {
        let directory = TempDir::new("scenario").unwrap();
        fs::create_dir(directory.path().join("profiles")).unwrap();
        fs::copy(
            scenarios_directory().join("profiles/base.json"),
            directory.path().join("profiles/base.json"),
        )
        .unwrap();
        let path = directory.path().join(format!("{name}.json"));
        fs::write(&path, document.to_string()).unwrap();
        load(&path)
    }

    fn problem(document: &Value) -> String {
        read("a-scenario", document).unwrap_err().problem
    }

    #[test]
    fn a_scenario_is_read_with_its_profile_and_named_for_its_file() {
        let loaded = read("a-scenario", &document()).unwrap();
        assert_eq!(loaded.scenario.name, "a-scenario");
        assert_eq!(loaded.scenario.tier, Tier::First);
        assert!(loaded.scenario.today.kept);
        assert_eq!(loaded.scenario.gateway.steps.len(), 1);
        assert!(loaded.paired.is_none());
    }

    #[test]
    fn a_merge_changes_the_base_profile() {
        let mut changed = document();
        changed["profile"]["merge"] = json!({
            "enforcement": "observe",
            "limits": { "model_requests": 5 },
            "instructions": null,
        });
        let loaded = read("a-scenario", &changed).unwrap();
        let base = read("a-scenario", &document()).unwrap().scenario.profile;
        let profile = loaded.scenario.profile;
        assert_eq!(profile.limits.model_requests, 5);
        assert_eq!(profile.limits.tool_calls, base.limits.tool_calls);
        assert_ne!(profile.enforcement, base.enforcement);
        assert_eq!(profile.instructions, None);
    }

    #[test]
    fn a_member_the_format_does_not_define_is_refused() {
        let mut changed = document();
        changed["expectations"] = json!([]);
        assert!(problem(&changed).contains("expectations"));
        let mut changed = document();
        changed["profile"]["merge"] = json!({ "celing": {} });
        assert!(problem(&changed).contains("not a profile of the records crate"));
    }

    #[test]
    fn a_scenario_that_lists_nothing_it_checks_is_refused() {
        let mut changed = document();
        changed["checks"] = json!({});
        assert!(problem(&changed).contains("lists no clause and no requirement"));
        let mut changed = document();
        changed["checks"]["requirements"] = json!(["AGENT-eleven"]);
        assert!(problem(&changed).contains("not a requirement"));
        let mut changed = document();
        changed["checks"]["clauses"] = json!(["TOOL-5"]);
        assert!(problem(&changed).contains("not a clause"));
    }

    #[test]
    fn a_scenario_that_is_not_kept_names_the_requirement_that_changes_it() {
        let mut changed = document();
        changed["today"] = json!({ "kept": false });
        assert!(problem(&changed).contains("names the requirement"));
        changed["today"] = json!({ "kept": false, "changed_by": ["AGENT-21"] });
        assert!(problem(&changed).contains("states what today's harness does instead"));
        changed["today"] = json!({ "kept": false, "changed_by": ["AGENT-21"],
            "does": "Chooses the format from the model's name." });
        let loaded = read("a-scenario", &changed).unwrap();
        assert_eq!(loaded.scenario.today.changed_by, ["AGENT-21"]);
        changed["today"] = json!({ "kept": true, "changed_by": ["AGENT-21"] });
        assert!(problem(&changed).contains("marked as kept"));
    }

    #[test]
    fn an_action_on_a_step_that_holds_no_response_is_refused() {
        let mut changed = document();
        changed["actions"] = json!([{ "release": { "step": 1 } }]);
        assert!(problem(&changed).contains("holds no response there"));
        changed["gateway"]["steps"][0]["hold"] = json!(true);
        assert!(read("a-scenario", &changed).is_ok());
    }

    #[test]
    fn a_file_name_that_is_not_a_scenarios_name_is_refused() {
        let error = read("A_Scenario", &document()).unwrap_err();
        assert!(error.problem.contains("file name"));
    }

    #[test]
    fn each_world_gets_its_own_value_and_the_worlds_differ() {
        let mut paired = document();
        paired["worlds"] = json!({
            "a": { "secret": "alpha" },
            "b": { "secret": "bravo" },
            "same_requests": [1],
        });
        paired["gateway"]["steps"][0]["respond"]["message"]["text"] =
            json!("The word is {{world.secret}}.");
        let loaded = read("a-scenario", &paired).unwrap();
        let text = |scenario: &Scenario| serde_json::to_string(&scenario.gateway).unwrap();
        assert!(text(&loaded.scenario).contains("The word is alpha."));
        let second = loaded.paired.unwrap();
        assert!(text(&second.scenario).contains("The word is bravo."));
        assert_eq!(second.same_requests, Some(vec![1]));
        assert_eq!(second.hidden, ["alpha", "bravo"]);

        paired["worlds"]["b"] = json!({ "other": "bravo" });
        assert!(problem(&paired).contains("different names"));
    }

    #[test]
    fn htest_12_two_worlds_differ_in_exactly_one_value() {
        let mut paired = document();
        let mut worlds = |a: Value, b: Value| {
            paired["worlds"] = json!({ "a": a, "b": b });
            read("a-scenario", &paired).map_err(|invalid| invalid.problem)
        };
        let same = json!({ "secret": "alpha", "shop": "north" });
        assert!(
            worlds(same.clone(), same)
                .unwrap_err()
                .contains("differ in 0 values")
        );
        assert!(
            worlds(
                json!({ "secret": "alpha", "shop": "north" }),
                json!({ "secret": "bravo", "shop": "south" }),
            )
            .unwrap_err()
            .contains("differ in 2 values")
        );
        let loaded = worlds(
            json!({ "secret": "alpha", "shop": "north" }),
            json!({ "secret": "bravo", "shop": "north" }),
        )
        .unwrap();
        assert_eq!(loaded.paired.unwrap().hidden, ["alpha", "bravo"]);
    }

    #[test]
    fn htest_12_a_hidden_value_the_comparison_would_replace_is_refused() {
        let mut paired = document();
        let mut hidden = |a: &str, b: &str| {
            paired["worlds"] = json!({ "a": { "secret": a }, "b": { "secret": b } });
            read("a-scenario", &paired).unwrap_err().problem
        };
        assert!(hidden("alpha", "due 2026-01-02T03:04:05Z").contains("holds a time"));
        assert!(hidden("2026-01-02T03:04:05+01:00", "bravo").contains("holds a time"));
        assert!(
            hidden("alpha", "8adc94a7-849c-47d3-af1b-16e0515fb4a0")
                .contains("the form of an identifier")
        );
        assert!(hidden("", "bravo").contains("is empty"));
    }

    #[test]
    fn a_world_value_no_world_states_is_refused() {
        let mut changed = document();
        changed["title"] = json!("Hides {{world.secret}}");
        assert!(problem(&changed).contains("no world states a value named `secret`"));
    }

    #[test]
    fn a_merge_patch_replaces_removes_and_descends() {
        let mut target = json!({ "a": { "b": 1, "c": 2 }, "d": [1, 2], "e": "kept" });
        merge(
            &mut target,
            &json!({ "a": { "b": null, "f": 3 }, "d": [9], "g": { "h": true } }),
        );
        assert_eq!(
            target,
            json!({ "a": { "c": 2, "f": 3 }, "d": [9], "e": "kept", "g": { "h": true } })
        );
    }

    #[test]
    fn every_committed_scenario_is_read() {
        let loaded = load_all(&scenarios_directory()).unwrap();
        assert!(!loaded.is_empty());
        let mut names = BTreeSet::new();
        for scenario in &loaded {
            assert!(names.insert(scenario.scenario.name.clone()));
        }
    }

    #[test]
    fn a_fixture_files_base64_is_decoded_and_text_that_is_not_base64_is_refused() {
        let file = |base64: &str| SandboxFile {
            path: "loaf.png".into(),
            text: String::new(),
            base64: Some(base64.into()),
        };
        assert_eq!(file("TWE=").bytes().unwrap(), b"Ma");
        assert_eq!(file("AAEC/v8=").bytes().unwrap(), [0, 1, 2, 254, 255]);
        for text in ["TWF", "TW=u", "T===", "TWF-", "TR==", "TQ==TWFu"] {
            assert!(file(text).bytes().is_err(), "{text}");
        }
    }
}
