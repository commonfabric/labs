//! A worker follows the requests of the person it acts for (EFFECT-85).
//! A subscription supplies both the initial state after restart and changes
//! to live leases. Only the engine's guarded verbs decide ownership.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use commonfabric_core_client::{
    self as client, Address, Id, Read, Result, TypedEdit, TypedField, TypedValue as Value,
};
use commonfabric_core_ir::{agent::AgentFailure, plan::Text};
use commonfabric_core_kernel::{
    Clause, ExternalIngest, IntegrityAtom, can_write, links::is_direct_event,
};
use commonfabric_core_protocol::argument::{Argument, encode_parameters};
use futures_util::{StreamExt, stream::FuturesUnordered};
use harness_fabric::{Delegated, Settings, floor, stated};
use harness_loop::{Canceled, Clock};
use harness_records::{
    CapturedCommand, Digest, EventBody, IdempotencyKey, Label, NoticeBody, ProfileChoice,
    ProfileName, PromptEvidence, PromptPart, PromptRole, ProtocolError, ProviderSource,
    RESULT_SCHEMA_HEADING, ResultSchema, RunOutcome, RunStatus, SessionId, SessionOpenParams,
    SessionStatus, Timestamp, TurnStartParams,
};
use serde::{Deserialize, de::IgnoredAny};
use serde_json::json;
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore, watch};

use crate::{
    configuration::Configuration,
    service::{Grant, PAGE, Service},
    wiring::SystemClock,
};

/// A server or a single queue and the chain to the worker's key.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Queue {
    fabric: Settings,
    /// The profiles that a request may name. One that names none gets the
    /// first.
    #[serde(alias = "profile", deserialize_with = "profiles")]
    profiles: Vec<ProfileName>,
    #[serde(default)]
    home: bool,
    #[serde(default = "default_lease")]
    lease_ms: u64,
    #[serde(default = "default_progress")]
    progress_ms: u64,
    /// How long a request whose profile is not listed waits for another
    /// harness of the same person.
    #[serde(default = "default_unlisted")]
    unlisted_ms: u64,
}

impl Queue {
    /// The person whose requests the queue holds, if a run for them can use
    /// the profile `name`.
    pub(crate) fn person(&self, name: &ProfileName) -> Option<Result<String>> {
        let listed = self.profiles.contains(name);
        listed.then(|| Ok(self.fabric.person()?.to_string()))
    }

    /// The profile that serves `row`: the one it names, or else the first.
    /// `None` where the queue does not list the name.
    fn profile(&self, row: &Request) -> Option<&ProfileName> {
        match row.task.as_ref().map(|task| task.profile.as_str()) {
            None | Some("") => self.profiles.first(),
            Some(named) => self.profiles.iter().find(|name| name.as_str() == named),
        }
    }
}

/// One name, or a list with at least one.
fn profiles<'de, D: serde::Deserializer<'de>>(
    decoder: D,
) -> std::result::Result<Vec<ProfileName>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Names {
        One(ProfileName),
        Several(Vec<ProfileName>),
    }
    match Names::deserialize(decoder)? {
        Names::One(name) => Ok(vec![name]),
        Names::Several(names) if names.is_empty() => {
            Err(serde::de::Error::custom("a request queue lists no profile"))
        }
        Names::Several(names) => Ok(names),
    }
}

fn default_lease() -> u64 {
    30_000
}
fn default_progress() -> u64 {
    1_000
}
fn default_unlisted() -> u64 {
    60_000
}

const PREFIX: &str = "cf-request:";

/// The export of a queue that states the count of a request (VIEW-70).
const HOPS: &str = "hops";
/// Said to the requester where the run may not see what the space governs.
const PRIVATE_QUEUE: &str = "Your agent did not run. Not everyone can read this space, and your \
    agent's settings admit only what everyone can read. To let it work here, name yourself in \
    the profile's `ceiling`. The command `cf-harness config \
    person` names you.";

// A request that states a limit of its own holds nothing above that limit
// (`stock`). So only the profile can be the reason for these two.
const TEXT_ABOVE_CEILING: &str = "Your agent did not run. The text for it, in the field \
    `promptParts`, holds something that its settings do not let it see. The profile's `ceiling` \
    says what it may see.";
const REQUEST_ABOVE_CEILING: &str = "Your agent did not run. Its request holds something that its \
    settings do not let it see. The profile's `ceiling` says what it may see.";

pub(crate) fn reserved(key: &IdempotencyKey) -> bool {
    key.as_str().starts_with(PREFIX)
}

/// The service keeps the permit and signal while the run outlives a subscription.
pub(crate) struct Lease {
    pub(crate) signal: Canceled,
    claims: usize,
    _permit: OwnedSemaphorePermit,
}

struct Worker {
    permits: Arc<Semaphore>,
    engine: Delegated,
    plan: Id,
    /// Whether the queue states the counts of its requests (VIEW-70).
    counted: bool,
    /// Whether the server vouches for who wrote the prompt parts. It does
    /// for its outbox and a queue it signs, but not for an arbitrary pattern.
    connector: bool,
    /// The bound of what the worker reads: every ceiling of the queue's
    /// profiles while it watches, and that of one run while it follows a
    /// request.
    ceiling: Label,
    /// The label of what the queue's space governs, which is public where
    /// everyone can read the space (D38).
    governed: Label,
    /// The profile of the request, once it is known. `None` for a request
    /// whose profile the queue does not list, which only ends it.
    profile: Option<ProfileName>,
    queue: Queue,
    service: Arc<Service>,
    grant: Grant,
}

#[derive(Clone)]
struct Request {
    /// Number of rule firings up to this outbox request (VIEW-70).
    hops: u32,
    id: String,
    prompt: String,
    label: Label,
    response: Label,
    claims: usize,
    status: String,
    ours: bool,
    until: u64,
    progress: bool,
    task: Option<Task>,
}

#[derive(Clone)]
struct Task {
    parts: Vec<(String, Label)>,
    /// Whether everything that the row holds is quoted material, because
    /// nothing says who wrote it.
    quoted: bool,
    tools: Vec<String>,
    profile: String,
    schema: ResultSchema,
    ceiling: Option<Label>,
    inputs: serde_json::Value,
}

/// Retry one locator independently.
///
/// Dropping the sender of `listed` stops retries for a source that left
/// the list. An explicit removal has no source to follow. Its local cleanup
/// retries until it succeeds or the worker stops.
async fn notice_loop<F: Future<Output = Result<()>>>(
    mut listed: Option<watch::Receiver<()>>,
    mut follow: impl FnMut() -> F,
) {
    let mut delay = Duration::from_secs(1);
    loop {
        let started = tokio::time::Instant::now();
        let Err(error) = follow().await else {
            return;
        };
        if started.elapsed() >= Duration::from_secs(60) {
            delay = Duration::from_secs(1);
        }
        eprintln!("cf-harness: notice unavailable: {error}");
        if let Some(listed) = &mut listed {
            tokio::select! {
                _ = listed.changed() => return,
                () = tokio::time::sleep(delay) => {}
            }
        } else {
            tokio::time::sleep(delay).await;
        }
        delay = (delay * 2).min(Duration::from_secs(60));
    }
}

fn input_handle(
    target: &Address,
    value: &serde_json::Value,
    response: &Label,
) -> Result<harness_records::Referent> {
    let mut path = vec![];
    let (id, kind, shape) = if let Some(row) = value.get("row") {
        let relation = u32::try_from(value["relation"].as_u64().ok_or("Missing row relation")?)?;
        if value["space"].as_str() != target.space() {
            return Err("Invalid row space".into());
        }
        (row, "row", format!("relation/{relation}"))
    } else if let Some(relation) = value.get("collection") {
        let relation = u32::try_from(relation.as_u64().ok_or("Invalid collection relation")?)?;
        path.push(
            value["path"]
                .as_str()
                .filter(|p| !p.is_empty())
                .ok_or("Missing collection path")?
                .to_owned(),
        );
        (
            &value["instance"],
            "collection",
            format!("relation/{relation}"),
        )
    } else {
        (&value["instance"], "instance", "instance".into())
    };
    let id = client::fixed(id.as_str().ok_or("Missing input reference")?)?;
    let address = client::at(target, client::Entity::Row(id), path)?;
    Ok(harness_records::Referent {
        identity: address.to_string(),
        kind: kind.into(),
        space: address.space().map(str::to_owned),
        label: Some(response.clone()),
        shape,
    })
}

impl Request {
    /// The schema and the names of the inputs have no author of their own.
    /// They keep the source constraints of the request and its space.
    fn task_role(&self, label: &Label) -> PromptRole {
        if label.0.has_caveat() || self.task.as_ref().is_some_and(|task| task.quoted) {
            PromptRole::Quote
        } else {
            PromptRole::Context
        }
    }

    /// Whether a result was recorded or the requester canceled.
    fn ended(&self) -> bool {
        matches!(self.status.as_str(), "completed" | "canceled")
    }

    fn canceled(&self) -> bool {
        self.status == "canceled"
    }
}

/// Waits up to `wait` milliseconds for another harness of the person to claim
/// a request that this one cannot serve. Returns whether none did.
async fn unclaimed(updates: &mut Updates, wait: u64) -> bool {
    let over = client::now().saturating_add(wait);
    loop {
        let until = match updates.borrow_and_update().as_ref() {
            Some(row) if row.status == "pending" => over,
            // This harness claimed it to end it and was restarted, or another
            // one that has the same key serves it. That one renews its lease.
            Some(row) if row.status == "claimed" && row.ours => row.until,
            _ => return false,
        };
        tokio::select! {
            () = SystemClock.at(Timestamp(until)) => return true,
            changed = updates.changed() => if changed.is_err() { return false; },
        }
    }
}

/// Whether the request states no ceiling, so that each output carries the
/// label of its conversation. A request with no such field has the profile's
/// ceiling, except where the space's readers govern it.
fn unbounded(row: &Request, governed: &Label) -> bool {
    match &row.task {
        Some(task) => task.ceiling.is_none(),
        None => !governed.is_public(),
    }
}

#[derive(Debug, PartialEq)]
struct Answer {
    result: String,
    class: Option<AgentFailure>,
}

impl Answer {
    fn success(result: String) -> Self {
        Self {
            result,
            class: None,
        }
    }

    fn reason(class: AgentFailure, message: &str) -> Self {
        Self {
            result: message.to_owned(),
            class: Some(class),
        }
    }

    fn arguments(self, row: &Request, space: bool) -> serde_json::Value {
        let mut args = json!({"requestId":row.id, "result":self.result});
        // A pattern's own recordResult handler declares only requestId
        // and result. The space instance settles typed agent calls.
        if space
            && row.task.is_some()
            && let Some(class) = self.class
        {
            args["stopClass"] = json!(class.name());
        }
        args
    }
}

/// A worker can restart after journaling a plain reason but before
/// receiving its receipt. Replay those exact bytes for the same failure.
fn same_arguments(verb: &str, stored: &serde_json::Value, args: &serde_json::Value) -> bool {
    if stored == args {
        return true;
    }
    if verb != "settle-request" {
        return false;
    }
    args["stopClass"].is_string()
        && *stored == json!({"requestId": args["requestId"], "result": args["result"]})
}

/// Only the caller's message and its class travel under the conversation
/// label. The operator's detail stays in the log.
fn terminal(
    outcome: RunOutcome,
    labels: Option<harness_records::EventLabels>,
    structured: bool,
) -> (Answer, Option<Label>) {
    use harness_records::{Class, LoopClass};
    let text = match outcome {
        RunOutcome::Failed { failure } => {
            let class = match failure.class {
                c if c == LoopClass::Limit || c.as_str() == harness_model::OUTPUT_LIMIT => {
                    AgentFailure::Limit
                }
                c if c == Class::gateway() || c == Class::timeout() => AgentFailure::Gateway,
                c if c == Class::configuration()
                    || matches!(
                        c.as_str(),
                        harness_model::CREDENTIAL_REFUSED | harness_model::CREDENTIAL_REPEATED
                    ) =>
                {
                    AgentFailure::Configuration
                }
                c if c == Class::evidence()
                    || c == Class::authority()
                    || c == LoopClass::Ceiling
                    || c == LoopClass::Destination =>
                {
                    AgentFailure::Refused
                }
                _ => AgentFailure::Other,
            };
            Answer::reason(class, &format!("The agent failed. {}", failure.message))
        }
        RunOutcome::Cancelled => {
            Answer::reason(AgentFailure::Canceled, "The agent run was canceled.")
        }
        RunOutcome::Completed {
            result, message, ..
        } => match result {
            Some(serde_json::Value::String(text)) if !structured => Answer::success(text),
            Some(value) => Answer::success(value.to_string()),
            None if structured => Answer::reason(
                AgentFailure::Other,
                "The agent ended without the requested result.",
            ),
            None => Answer::success(
                message.unwrap_or_else(|| "The agent ended without an answer.".into()),
            ),
        },
    };
    (text, labels.map(|l| l.conversation))
}

fn output_bound(response: &Label, conversation: &Label) -> Label {
    let mut label = commonfabric_core_kernel::join_labels(&response.0, &conversation.0);
    label.integrity.clear();
    Label(label)
}

/// Adds `confined`'s confidentiality to `label`, and keeps the integrity.
fn confine(label: &Label, confined: &Label) -> Label {
    if confined.is_public() {
        return label.clone();
    }
    let mut label = label.clone();
    label.0.confidentiality = commonfabric_core_kernel::join_confidentiality(
        &label.0.confidentiality,
        &confined.0.confidentiality,
    );
    label
}

/// The common read bound is the disjunction of the two CNFs. Distribute
/// the disjunction and discard clauses implied by an existing one.
fn narrow(profile: &Label, declared: Option<&Label>) -> Label {
    use commonfabric_core_kernel::is_more_restrictive_cnf;
    let Some(declared) = declared else {
        return profile.clone();
    };
    let mut result = Label::default();
    let clauses = &mut result.0.confidentiality;
    for left in &profile.0.confidentiality {
        for right in &declared.0.confidentiality {
            // A caveat is a conjunct of its own (§3.1.8). Only a caveat
            // admitted by both declarations belongs to their common bound.
            if left != right
                && left
                    .iter()
                    .chain(right)
                    .any(|atom| matches!(atom, commonfabric_core_kernel::Atom::Caveat { .. }))
            {
                continue;
            }
            let mut union = left.clone();
            union.extend_from_slice(right);
            union.sort();
            union.dedup();
            let single = std::slice::from_ref(&union);
            if !is_more_restrictive_cnf(single, clauses) {
                clauses.retain(|c| !is_more_restrictive_cnf(std::slice::from_ref(c), single));
                clauses.push(union);
            }
        }
    }
    clauses.sort();
    result
}

/// Merge a partial update before reading the immutable prompt with a
/// changed lease. Only a space instance speaks this interface.
#[derive(Default)]
struct Columns(std::collections::BTreeMap<u32, TypedField>);

impl Columns {
    fn update(&mut self, row: client::TypedRow) {
        for id in row.removed {
            self.0.remove(&id);
        }
        for field in row.fields {
            self.0.insert(field.field_id, field);
        }
    }

    fn value(&self, id: u32) -> Option<&Value> {
        self.0.get(&id)?.value.as_ref()
    }

    fn text(&self, id: u32) -> Option<&str> {
        match self.value(id)? {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    fn id(&self) -> Option<Id> {
        let Value::Bytes(id) = self.value(1)? else {
            return None;
        };
        id.as_slice().try_into().ok()
    }

    fn request(&self, signer: &str) -> Option<Request> {
        let status = match self.text(2)? {
            "waiting" => "pending",
            "settled" => "completed",
            "expired" => "canceled",
            status => status,
        };
        let parts: Vec<(String, Label)> = serde_json::from_str(self.text(6)?).ok()?;
        let (prompt, label) = parts.first()?.clone();
        let ceiling: Option<Label> = self.text(11).map(serde_json::from_str).transpose().ok()?;
        let mut response = match &ceiling {
            Some(label) => label.clone(),
            None => Label(self.0.get(&1)?.labels.first()?.clone()),
        };
        response.0.integrity.clear();
        if parts
            .iter()
            .any(|(_, part)| !can_write(&part.0, &response.0))
        {
            return None;
        }
        // A collection reference can also name a private instance.
        // The label on the handles must cover that observation.
        let plain = self.text(10).is_none() && self.text(9).is_none();
        let inputs = match self.0.get(&7) {
            Some(field) if field.value.is_some() => {
                if !field
                    .labels
                    .iter()
                    .all(|label| can_write(label, &response.0))
                {
                    return None;
                }
                serde_json::from_str(self.text(7)?).ok()?
            }
            _ if plain => json!({}),
            _ => return None,
        };
        let tools: Vec<String> = match self.value(8) {
            Some(_) => serde_json::from_str(self.text(8)?).ok()?,
            None if plain => vec![],
            None => return None,
        };
        let task = match self.text(10) {
            Some(schema) => Some(Task {
                parts,
                quoted: false,
                inputs,
                tools,
                schema: serde_json::from_str(schema).ok()?,
                profile: self.text(9).unwrap_or_default().into(),
                ceiling,
            }),
            None if tools.is_empty()
                && inputs.as_object()?.is_empty()
                && self.text(9).is_none() =>
            {
                None
            }
            None => return None,
        };
        let ours = match self.value(14) {
            Some(Value::Bytes(id)) => {
                commonfabric_core_identity::parse_mldsa65_did(signer)
                    .ok()?
                    .as_slice()
                    == id
            }
            _ => false,
        };
        let Value::Int(claims) = self.value(13)? else {
            return None;
        };
        Some(Request {
            hops: match self.value(22) {
                Some(Value::Int(count)) => (*count).try_into().ok()?,
                None => 0,
                _ => return None,
            },
            id: hex::encode(self.id()?),
            prompt,
            label,
            response,
            claims: usize::try_from(*claims).ok()?,
            status: status.into(),
            ours,
            until: match self.value(16) {
                Some(Value::Int(until)) => (*until).try_into().ok()?,
                _ => 0,
            },
            progress: matches!(self.value(12), Some(Value::Bool(true))),
            task,
        })
    }
}

/// Decode the stock projection separately from the direct queue protocol.
/// The history and optional milestone each contribute nested labels.
///
/// Any pattern can certify its fields. So the row states the authors of its
/// texts only if the queue belongs to the `connector`. In another queue each
/// text has the label that the server gives the whole field.
fn stock(
    field: &TypedField,
    row: &std::collections::BTreeMap<u32, Value>,
    issuer: &str,
    signer: &str,
    connector: bool,
) -> Option<Request> {
    let text = |id| {
        if let Value::Text(s) = row.get(&id)? {
            Some(s.clone())
        } else {
            None
        }
    };
    let principal = |id, did: &str| matches!(row.get(&id),Some(Value::Opaque(v)) if v==Text::from(did).index_key());
    let Value::Array(history) = row.get(&1)? else {
        return None;
    };
    let Value::Number(until) = row.get(&4)? else {
        return None;
    };
    let id = text(11)?;
    client::fixed::<32>(&id).ok()?;
    let milestone = match row.get(&5) {
        Some(Value::Record(fields)) if fields.len() == 3 => 3,
        None => 0,
        _ => return None,
    };
    if !principal(12, issuer)
        || row.keys().any(|k| *k > 16)
        || field.labels.len() != 1 + row.len() + 3 * history.len() + milestone
    {
        return None;
    }
    let label = |id| {
        field
            .labels
            .get(
                1 + row.range(..id).count()
                    + if id > 1 { 3 * history.len() } else { 0 }
                    + if id > 5 { milestone } else { 0 },
            )
            .cloned()
            .map(Label)
    };
    let mut response = label(13)?;
    let task = if [3, 6, 7, 9, 10, 14, 16].iter().any(|i| row.contains_key(i)) {
        // The immutable request fields have one certificate, which shows that
        // they were written together. Any pattern can declare one, so it says
        // nothing about the labels inside `promptParts`.
        let stamp = label(11)?;
        if !stamp.0.integrity.iter().any(|atom|matches!(atom,IntegrityAtom::PolicyCertified{policy_id,..} if !policy_id.is_empty()))
            || [3,6,7,9,10,12,14,16].into_iter().any(|i|!row.contains_key(&i)||label(i).as_ref()!=Some(&stamp)) {
            return None;
        }
        response = stamp;
        response.0.integrity.clear();
        let encoded = text(10)?;
        let ceiling: Option<Label> = if encoded.is_empty() {
            None
        } else {
            Some(serde_json::from_str(&encoded).ok()?)
        };
        let mut parts: Vec<(String, Label)> = serde_json::from_str(&text(9)?).ok()?;
        if !connector {
            for (_, label) in &mut parts {
                label.clone_from(&response);
            }
        }
        if ceiling.as_ref().is_some_and(|l| l != &response)
            || parts
                .iter()
                .any(|(_, part)| !can_write(&part.0, &response.0))
        {
            return None;
        }
        Some(Task {
            parts,
            quoted: !connector,
            inputs: serde_json::from_str(&text(3)?).unwrap_or_default(),
            tools: serde_json::from_str(&text(16)?).ok()?,
            schema: serde_json::from_str(&text(14)?).ok()?,
            profile: text(6)?,
            ceiling,
        })
    } else {
        None
    };
    Some(Request {
        hops: 0,
        id,
        prompt: text(8)?,
        label: label(8)?,
        response,
        claims: history.len(),
        status: text(15)?,
        ours: principal(0, signer),
        until: (until * 1000.) as u64,
        progress: matches!(row.get(&7), Some(Value::Bool(true))),
        task,
    })
}

/// The system pattern projects one record per row. Its field IDs are in
/// name order. Labels are in preorder, so the five trailing scalar labels
/// stay together regardless of the length of the claimant history.
fn request(field: &TypedField, issuer: &str, signer: &str, connector: bool) -> Option<Request> {
    let Value::Record(row) = field.value.as_ref()? else {
        return None;
    };
    let principal = |id, did: &str| matches!(row.get(&id), Some(Value::Opaque(v)) if v == Text::from(did).index_key());
    if row.contains_key(&15) {
        return stock(field, row, issuer, signer, connector);
    }
    if !principal(6, issuer) {
        return None;
    }
    let (
        Value::Array(history),
        Value::Number(until),
        Value::Text(prompt),
        Value::Text(id),
        Value::Text(_),
        Value::Text(status),
    ) = (
        row.get(&1)?,
        row.get(&3)?,
        row.get(&4)?,
        row.get(&5)?,
        row.get(&7)?,
        row.get(&8)?,
    )
    else {
        return None;
    };
    client::fixed::<32>(id).ok()?;
    // Reject unknown record layouts before interpreting any label as
    // evidence. Each history item has a record label and two scalar labels.
    if row.keys().any(|id| *id > 9)
        || !matches!(row.get(&2), Some(Value::Number(_)))
        || !matches!(row.get(&9), None | Some(Value::Bool(_)))
        || field.labels.len() != 1 + row.len() + 3 * history.len()
    {
        return None;
    }
    let progress = matches!(row.get(&9), Some(Value::Bool(true)));
    let tail = 5 + usize::from(row.contains_key(&9));
    let labels = &field.labels[field.labels.len() - tail..];
    Some(Request {
        hops: 0,
        id: id.clone(),
        prompt: prompt.clone(),
        label: Label(labels[0].clone()),
        response: Label(labels[3].clone()),
        claims: history.len(),
        status: status.clone(),
        ours: principal(0, signer),
        until: (until * 1000.0) as u64,
        progress,
        task: None,
    })
}

/// The command that `subject` gave with the text `prompt` by pressing a
/// control, as the server's label of the text records it (RUN-15).
fn command(label: &Label, subject: &str, prompt: &str) -> Option<PromptEvidence> {
    if label.0.has_caveat() {
        return None;
    }
    let digest = Digest::of(prompt.as_bytes()).to_bytes();
    let capture = label.0.integrity.iter().find_map(|atom| match atom {
        IntegrityAtom::PromptSlotBound(capture) if capture.commands(subject, digest) => {
            Some(capture)
        }
        _ => None,
    })?;
    let press = (&capture.subject, &capture.surface, &capture.event_id);
    let press = serde_json::to_vec(&press).ok()?;
    Some(PromptEvidence::direct_command(
        CapturedCommand {
            source: "request".into(),
            kernel_name: "cf-harness".into(),
            surface: capture.surface.clone(),
            subject: subject.into(),
            capture: Digest::of(&press).to_string(),
            slot_digest: Digest::of(b"requests.prompt").to_bytes(),
            label: label.clone(),
        },
        prompt,
    ))
}

/// Says before a command where the requester gave it. Another pattern than the
/// one with the control can ask for the run and put its own words beside the
/// command, so the model has to know what the requester saw. `surface` is a
/// control as the server names it. The text does not say that the turn may act:
/// an earlier turn can have used the press.
fn origin(surface: &str) -> String {
    type Control = (String, String, IgnoredAny, IgnoredAny, IgnoredAny);
    // The author of the pattern chose both names. They must not read as words
    // of the harness, so they are short, quoted and on one line, with escapes
    // for characters that leave no mark.
    let quoted = |name: String| {
        let short: String = name.chars().take(80).collect();
        let more = if short.len() < name.len() { "..." } else { "" };
        format!("{short:?}{more}")
    };
    let place = match serde_json::from_str::<Control>(surface) {
        Ok((surface, action, ..)) => {
            format!("the control {} of {}", quoted(action), quoted(surface))
        }
        Err(_) => "a control of another pattern".into(),
    };
    format!(
        "The requester gave the next text by using {place}. The requester did not give the texts \
         of this request that have no such note before them, and the next text may not be an \
         answer to them."
    )
}

/// Whether `plan` is the request pattern that the deployment signed as its own.
fn is_request_pattern(engine: &Delegated, plan: Id) -> bool {
    engine.client.system_lineage("harness_requests_plan") == Some(plan)
}

/// The role of a prompt part labeled `label` in a run for `subject` that is
/// no command of theirs. The worker takes no stored text as a direct command
/// because of its author: a label names who wrote a value and not what it was
/// written for. Text of another person or of an outside source is quoted
/// material.
fn role(label: &Label, subject: &str) -> PromptRole {
    let another = label.0.integrity.iter().any(|atom| match atom {
        IntegrityAtom::AuthoredBy { sender, .. } => sender != subject,
        IntegrityAtom::AuthoredFor { principal, .. } => principal != subject,
        // The marker of a control's value names the person who entered it.
        IntegrityAtom::ExternalIngest(ExternalIngest::Channel { audience, .. })
            if is_direct_event(atom) =>
        {
            audience != subject
        }
        IntegrityAtom::ExternalIngest(_) => true,
        IntegrityAtom::PromptSlotBound(capture) => capture.subject != subject,
        _ => false,
    });
    if another || label.0.has_caveat() {
        PromptRole::Quote
    } else {
        PromptRole::Context
    }
}

// Only an explicit removal sends None. A disconnected subscription drops
// its senders without making any assertion about ownership.
type Updates = watch::Receiver<Option<Request>>;

/// Each window keeps its own order. A row too large for the remaining
/// bytes can change only the continuation bit of an otherwise full window.
#[derive(Default)]
struct Window {
    order: Vec<Id>,
    placed: HashSet<Id>,
}

impl Window {
    fn after(&mut self, delivery: &client::TypedDelivery, more: bool) -> Option<Id> {
        if !delivery.delta {
            self.order.clear();
            self.placed.clear();
        }
        for edit in delivery.changes.values().flatten() {
            match *edit {
                TypedEdit::Place { id, at } => {
                    if !self.placed.insert(id) {
                        self.order.retain(|key| *key != id);
                    }
                    self.order.insert((at as usize).min(self.order.len()), id);
                }
                TypedEdit::Remove(id) => {
                    self.placed.remove(&id);
                    self.order.retain(|key| *key != id);
                }
                _ => {}
            }
        }
        self.order.last().copied().filter(|_| more)
    }
}

/// What a watch for one request on the server list still has to learn.
struct Listing {
    /// Home no longer lists the request.
    dropped: bool,
    /// Pages of the queue opened and not yet read. Any can hold the request.
    unread: usize,
}

impl Listing {
    /// Whether no page can still report the end of the dropped request.
    fn settled(&self) -> bool {
        self.dropped && self.unread == 0
    }
}

#[derive(Default)]
struct Rows(HashMap<Id, watch::Sender<Option<Request>>>);

impl Rows {
    fn remove(&mut self, id: &Id) {
        if let Some(tx) = self.0.remove(id) {
            // The requester can remove a canceled request before its follower
            // reads the cancellation, which must still end the run.
            tx.send_if_modified(|row| {
                let keep = row.as_ref().is_some_and(Request::canceled);
                if !keep {
                    *row = None;
                }
                !keep
            });
        }
    }

    fn finished(&mut self, id: &Id) {
        if self.0.get(id).is_some_and(watch::Sender::is_closed) {
            self.0.remove(id);
        }
    }

    fn update(&mut self, id: Id, row: Request, in_flight: bool) -> Option<Updates> {
        self.finished(&id);
        if let Some(tx) = self.0.get(&id) {
            tx.send_replace(Some(row));
            return None;
        }
        if row.ended() && !in_flight {
            return None;
        }
        let (tx, rx) = watch::channel(Some(row));
        self.0.insert(id, tx);
        Some(rx)
    }
}

impl Worker {
    fn address(&self, name: &str) -> Result<Address> {
        let base = &self.engine.target;
        client::at(
            base,
            base.entity().ok_or("Missing queue instance")?.clone(),
            vec![name.into()],
        )
    }

    /// The label of what this request's row holds: its own, and the space's.
    fn held(&self, label: &Label) -> Label {
        confine(label, &self.governed)
    }

    /// Opens a session on this queue that writes content labeled `written`.
    async fn session(&self, written: &Label, journal: &str) -> Result<Delegated> {
        let fabric = &self.queue.fabric;
        let target = &self.engine.target;
        let mut engine = if self.governed.is_public() {
            fabric.connect(written, journal).await?
        } else {
            fabric.connect_private(written, journal, target).await?.0
        };
        if engine.issuer != self.engine.issuer || engine.signer != self.engine.signer {
            return Err("Request identity changed".into());
        }
        engine.target = target.clone();
        Ok(engine)
    }

    /// A request key is local to the authenticated queue and requester.
    fn key(&self, row: &Request) -> IdempotencyKey {
        self.request_key(&self.engine.target, &row.id)
    }

    fn request_key(&self, target: &Address, id: &str) -> IdempotencyKey {
        let namespace = format!("{target}:{}", self.engine.issuer);
        format!("{PREFIX}{}:{id}", Digest::of(namespace.as_bytes())).into()
    }

    /// The parts of the request's prompt, each with its own label. A part is a
    /// direct command where the requester gave its text by pressing a control.
    /// `governed` is the label of what the request's space governs.
    fn parts(row: &Request, subject: &str, governed: &Label) -> Vec<PromptPart> {
        let mut parts = vec![];
        let mut context_label = confine(&row.response, governed);
        context_label.0.integrity.clear();
        let context = |content: String| PromptPart {
            role: role(&context_label, subject),
            content: content.into(),
            label: (!context_label.is_public()).then(|| context_label.clone()),
            evidence: None,
            data: None,
        };
        if row.claims > 1 {
            parts.push(context(
                "An earlier run may have acted on this request.".into(),
            ));
        }
        if let Some(task) = &row.task {
            let text = format!("{RESULT_SCHEMA_HEADING}\n{}", task.schema.text());
            parts.push(PromptPart {
                role: row.task_role(&context_label),
                ..context(text)
            });
        }
        let direct = [(row.prompt.clone(), row.label.clone())];
        for (prompt, label) in row
            .task
            .as_ref()
            .map_or(direct.as_slice(), |task| task.parts.as_slice())
        {
            let mut label = confine(label, governed);
            if unbounded(row, governed) && !can_write(&row.response.0, &label.0) {
                label = confine(&label, &row.response);
            }
            // Only the connector's parts attest which press began this run.
            // A plain queue carries the stored label of the whole field.
            let evidence = row
                .task
                .as_ref()
                .filter(|task| !task.quoted)
                .and_then(|_| command(&label, subject, prompt));
            if let Some(evidence) = &evidence {
                parts.push(context(origin(&evidence.influence.0.surface)));
            }
            parts.push(PromptPart {
                role: match (&evidence, &row.task) {
                    (Some(_), _) => PromptRole::DirectCommand,
                    (None, Some(task)) if task.quoted => PromptRole::Quote,
                    (None, _) => role(&label, subject),
                },
                content: prompt.clone().into(),
                label: (!label.is_public()).then_some(label),
                evidence,
                data: None,
            });
        }
        parts
    }

    /// A durable event is replayed with its original signed bytes. A new
    /// claim after expiry has a different history length and event ID.
    ///
    /// `limits` are the clauses of the label of the conversation that the
    /// arguments come from, if a model wrote them.
    async fn verb(
        &self,
        name: &str,
        args: serde_json::Value,
        id: Id,
        limits: &[Clause],
    ) -> Result<bool> {
        let name = if self.engine.target.entity() == Some(&client::Entity::SpaceInstance) {
            match name {
                "claim" => "claim-request",
                "renew" => "renew-request",
                "recordProgress" | "reportProgress" => "report-request",
                "recordResult" => "settle-request",
                _ => name,
            }
        } else {
            name
        };
        let mut client = self.engine.client.clone();
        let reply = if let Some((_, verb, stored)) = client.journaled(id)? {
            if verb != name || !same_arguments(name, &stored, &args) {
                return Err("Inconsistent request event".into());
            }
            client.replay(id).await?
        } else {
            client
                .call_pinned(&self.address(name)?, args, id, self.plan, limits)
                .await?
                .json
        };
        match reply["status"].as_str() {
            Some("committed") => Ok(true),
            Some("refused") => Ok(false),
            _ => Err("The request event has no definitive receipt".into()),
        }
    }

    fn lease_args(&self, row: &Request) -> serde_json::Value {
        json!({"requestId": row.id, "leaseMs": self.queue.lease_ms})
    }

    /// Only a refusal advances the attempt. After a disconnect the journal
    /// takes us back to the first attempt without a definitive refusal.
    async fn claim(&self, row: &Request, attempt: &mut usize) -> Result<bool> {
        let base = format!(
            "claim:{}:{}:{}",
            self.key(row),
            self.engine.signer,
            row.claims
        );
        loop {
            let event = if *attempt == 0 {
                base.clone()
            } else {
                format!("{base}:{attempt}")
            };
            let id = Digest::of(event.as_bytes()).to_bytes();
            if row.status == "claimed" && self.engine.client.journaled_refusal(id)? {
                *attempt += 1;
                continue;
            }
            return self.verb("claim", self.lease_args(row), id, &[]).await;
        }
    }

    /// Waits for capacity before claiming, and rechecks the projection
    /// whenever an update wins the race with admission.
    async fn bounded(&self, mut updates: Updates) -> Result<()> {
        let Some(row) = updates.borrow().clone() else {
            return Ok(());
        };
        let profile = self.queue.profile(&row).cloned();
        let own = match &profile {
            Some(name) => match self.service.profile(name) {
                Some(profile) => profile.ceiling.clone(),
                None => return Ok(()),
            },
            None => {
                if !unclaimed(&mut updates, self.queue.unlisted_ms).await {
                    return Ok(());
                }
                eprintln!(
                    "cf-harness: request {} names the profile {:?}, which its queue does not list.",
                    row.id,
                    row.task.as_ref().map_or("", |task| &task.profile)
                );
                self.ceiling.clone()
            }
        };
        // The ceiling of the run's own profile decides what its model may see.
        if profile.is_some() && !can_write(&self.governed.0, &own.0) {
            eprintln!("cf-harness: request {}: {PRIVATE_QUEUE}", row.id);
        }
        if row.task.is_none() && !unbounded(&row, &self.governed) && own == self.ceiling {
            return self.follow(updates).await;
        }
        // RULING-PENDING(IDENT-26) Without a declared ceiling, claims
        // carry the request bound and each output binds its conversation.
        // A declared one admits what the queue's space governs too.
        let declared = row.task.as_ref().and_then(|task| task.ceiling.as_ref());
        let declared = declared.map(|declared| self.held(declared));
        let ceiling = narrow(&own, declared.as_ref());
        let queue_bound = if unbounded(&row, &self.governed) {
            row.response.clone()
        } else {
            ceiling.clone()
        };
        let journal = format!(
            "requests:{}:{}:{:?}",
            self.engine.target, self.engine.issuer, queue_bound
        );
        let engine = self.session(&queue_bound, &journal).await?;
        let mut grant = self.grant.clone();
        grant.inline_profiles = row.task.is_some();
        Self {
            permits: self.permits.clone(),
            engine,
            plan: self.plan,
            counted: self.counted,
            connector: self.connector,
            ceiling,
            governed: self.governed.clone(),
            profile,
            queue: self.queue.clone(),
            service: self.service.clone(),
            grant,
        }
        .follow(updates)
        .await
    }

    async fn follow(&self, mut updates: Updates) -> Result<()> {
        let mut permit = None;
        let mut history = 0;
        let mut attempt = 0;
        let mut hops = None;
        loop {
            let Some(row) = updates.borrow_and_update().clone() else {
                return Ok(());
            };
            let key = self.key(&row);
            let session = self.service.session_of_key(&key).map_err(problem)?;
            let stored = session.is_some();
            let active = session.as_ref().and_then(|s| self.service.active_lease(s));
            let ours = row.status == "claimed"
                && row.ours
                && row.until > client::now()
                && active
                    .as_ref()
                    .is_none_or(|lease| lease.claims == row.claims);
            if row.canceled() {
                if let Some(session) = session {
                    self.service
                        .cancel_request(&session, row.ours)
                        .await
                        .map_err(problem)?;
                }
                return Ok(());
            }
            if !ours && let Some(session) = session {
                self.service
                    .supersede_stored(&session)
                    .await
                    .map_err(problem)?;
                return Ok(());
            }
            let takeover = row.until.div_ceil(1000).saturating_mul(1000);
            if !ours && row.status == "claimed" && takeover > client::now() {
                permit = None;
                tokio::select! {
                    () = SystemClock.at(Timestamp(takeover)) => (),
                    changed = updates.changed() => if changed.is_err() { return Ok(()); },
                }
                continue;
            }
            if !matches!(row.status.as_str(), "pending" | "claimed") {
                return Ok(());
            }
            if active.is_none() && permit.is_none() {
                tokio::select! {
                    acquired = self.permits.clone().acquire_owned() => permit = Some(acquired?),
                    changed = updates.changed() => if changed.is_err() { return Ok(()); },
                }
                continue;
            }
            // Read before the claim, so a request whose count cannot be read stays
            // open for another worker.
            if hops.is_none() && !stored {
                hops = Some(self.hops(&row).await?);
            }
            if ours {
                let written = floor(&self.ceiling, &self.engine.target)?;
                if !unbounded(&row, &self.governed) && !can_write(&written.0, &row.response.0) {
                    return Err("Request read bound exceeds the response label".into());
                }
                let lease = if let Some(active) = active {
                    if !active.signal.renew(Timestamp(row.until)) {
                        return Ok(());
                    }
                    active
                } else {
                    Arc::new(Lease {
                        claims: row.claims,
                        signal: Canceled::leased(Arc::new(SystemClock), Timestamp(row.until)),
                        _permit: permit.take().expect("run admitted"),
                    })
                };
                let ended = tokio::select! {
                    biased;
                    result = Self::maintain(&row, &mut updates, &lease.signal, self.queue.lease_ms,
                        || async { self.verb("renew", self.lease_args(&row), client::random()?, &[]).await }) => result,
                    result = self.run(&row, lease.clone(), hops) => result,
                };
                // The next pass records the cancellation, which leaves the
                // claim's signal unset until then.
                if updates.borrow().as_ref().is_some_and(Request::canceled) {
                    continue;
                }
                return ended;
            }
            if history != row.claims {
                history = row.claims;
                attempt = 0;
            }
            if !self.claim(&row, &mut attempt).await? {
                permit = None;
                if row.status == "claimed" {
                    // The handler's clock advances in whole seconds. A
                    // refusal before expiry produces no projection delta.
                    let delay = Duration::from_secs(1 << attempt.min(5));
                    tokio::select! {
                        biased;
                        changed = updates.changed() => if changed.is_err() { return Ok(()); },
                        () = tokio::time::sleep(delay) => attempt += 1,
                    }
                    continue;
                }
                eprintln!("cf-harness: the engine refused a claim.");
            }
            // Only the committed claimant and deadline authorize the run.
            if updates.changed().await.is_err() {
                return Ok(());
            }
        }
    }

    /// Neither a stuck renewal nor a stuck model request extends a lease.
    /// Only the projected, committed deadline can advance the signal.
    async fn maintain<F: Future<Output = Result<bool>>>(
        row: &Request,
        updates: &mut Updates,
        signal: &Canceled,
        lease: u64,
        renew_lease: impl Fn() -> F,
    ) -> Result<()> {
        let mut until = row.until;
        loop {
            // A renewal in the original second cannot advance leaseUntil.
            let renew_at = until.saturating_sub((lease / 2).min(lease - 1000));
            let renew = async {
                SystemClock.at(Timestamp(renew_at)).await;
                renew_lease().await
            };
            tokio::pin!(renew);
            let mut committed = false;
            let next = loop {
                // A projection and its receipt can arrive in either order.
                // Losing the row stops the run even while a verb is blocked.
                let current = updates.borrow_and_update().clone();
                if current.as_ref().is_some_and(Request::canceled) {
                    return Ok(());
                }
                let Some(current) =
                    current.filter(|r| r.ours && r.status == "claimed" && r.claims == row.claims)
                else {
                    signal.supersede();
                    return Ok(());
                };
                if committed && current.until > until {
                    break current.until;
                }
                tokio::select! {
                    biased;
                    () = SystemClock.at(Timestamp(until)) => {
                        signal.supersede();
                        return Ok(());
                    }
                    changed = updates.changed() => if changed.is_err() { return Ok(()); },
                    accepted = &mut renew, if !committed => {
                        if !accepted? {
                            signal.supersede();
                            return Ok(());
                        }
                        committed = true;
                    }
                }
            };
            if !signal.renew(Timestamp(next)) {
                return Ok(());
            }
            until = next;
        }
    }

    fn choice(
        &self,
        row: &Request,
    ) -> std::result::Result<ProfileChoice, (AgentFailure, &'static str)> {
        use AgentFailure::{Configuration, Refused};
        use harness_records::{LoopTool, ProfileOwed, SchemaPlace};
        let name = self.profile.as_ref().ok_or((
            Configuration,
            "Your agent did not run. It does not offer the profile that this asks for.",
        ))?;
        // The profile's own ceiling, because the settings do not change what
        // the request declares.
        let own = &self
            .service
            .profile(name)
            .ok_or((Configuration, "Missing profile"))?
            .ceiling;
        if !can_write(&self.governed.0, &own.0) {
            return Err((Refused, PRIVATE_QUEUE));
        }
        let Some(task) = &row.task else {
            return Ok(ProfileChoice::Name(name.clone()));
        };
        if task.parts.is_empty() {
            return Err((Configuration, "Missing prompt parts"));
        }
        let above = |label: &Label| !label.0.within_observation(&self.ceiling.0);
        if task.parts.iter().any(|(_, label)| above(&self.held(label))) {
            return Err((Refused, TEXT_ABOVE_CEILING));
        }
        if unbounded(row, &self.governed) && above(&row.response) {
            return Err((Refused, REQUEST_ABOVE_CEILING));
        }
        let mut profile = self
            .service
            .profile(name)
            .ok_or((Configuration, "Missing profile"))?
            .clone();
        profile.ceiling = self.ceiling.clone();
        if !task.tools.is_empty() {
            let offered = |name: &str| {
                profile
                    .providers
                    .iter()
                    .any(|p| p.tools.iter().any(|t| t.as_str() == name))
                    || profile.loop_tools.iter().any(|t| t.name() == name)
                    || profile.model.native_tools.iter().any(|t| t == name)
            };
            if !task.tools.iter().all(|t| offered(t)) {
                return Err((
                    Configuration,
                    "Your agent did not run. Its profile lacks a tool that this asks for.",
                ));
            }
            for provider in &mut profile.providers {
                provider
                    .tools
                    .retain(|t| task.tools.iter().any(|n| n == t.as_str()))
            }
            profile.providers.retain(|p| !p.tools.is_empty());
            profile
                .model
                .native_tools
                .retain(|t| task.tools.contains(t));
            profile.loop_tools.retain(|t| {
                matches!(t, LoopTool::Finish) || task.tools.iter().any(|n| n == t.name())
            });
        }
        profile
            .loop_tools
            .retain(|t| !matches!(t, LoopTool::ReportProgress | LoopTool::SubmitResult));
        profile.loop_tools.push(LoopTool::SubmitResult);
        if row.progress {
            profile.loop_tools.push(LoopTool::ReportProgress)
        }
        profile
            .owes
            .retain(|o| !matches!(o, ProfileOwed::Result { .. }));
        // The pattern wrote the words of the schema, so they reach the model
        // in a part of the prompt and not with the profile's instructions.
        profile.owes.push(ProfileOwed::Result {
            schema: task.schema.clone(),
            shown: Some(SchemaPlace::Prompt),
        });
        if !task.inputs.is_object() {
            return Err((Configuration, "Invalid request inputs"));
        }
        Ok(ProfileChoice::Inline(Box::new(profile)))
    }

    fn inputs(
        &self,
        row: &Request,
    ) -> Result<std::collections::BTreeMap<String, harness_records::Referent>> {
        let mut inputs = std::collections::BTreeMap::new();
        let Some(task) = &row.task else {
            return Ok(inputs);
        };
        for (name, value) in task.inputs.as_object().ok_or("Invalid request inputs")? {
            inputs.insert(
                name.clone(),
                input_handle(&self.engine.target, value, &self.held(&row.response))?,
            );
        }
        Ok(inputs)
    }

    /// How many firings of rules lead from an act of a person to the request
    /// (VIEW-70). It is zero where the queue does not say.
    async fn hops(&self, row: &Request) -> Result<u32> {
        if !self.counted {
            return Ok(row.hops);
        }
        let request = Argument::Text(row.id.as_str().into());
        let read = Read {
            parameters: encode_parameters(&[request]).ok_or("Invalid request ID")?,
            ..Read::default()
        };
        let address = self.address(HOPS)?;
        let count = self.engine.client.read_typed(&address, read).await?;
        let edits = count.changes.into_values().flatten();
        let fields = edits.flat_map(|edit| match edit {
            TypedEdit::Update(row) => row.fields,
            _ => vec![],
        });
        let hops = fields.into_iter().find_map(|field| match field.value {
            Some(Value::Number(hops)) => Some(hops as u32),
            _ => None,
        });
        Ok(hops.ok_or("The queue does not state the count of a request")?)
    }

    /// Runs the claimed request. `hops` is its count, or `None` if a stored
    /// session already states it.
    async fn run(&self, row: &Request, lease: Arc<Lease>, hops: Option<u32>) -> Result<()> {
        let profile = match self.choice(row) {
            Ok(profile) => profile,
            Err((class, message)) => {
                return self.record(row, Answer::reason(class, message), None).await;
            }
        };
        let prompt = match &profile {
            ProfileChoice::Name(name) => self
                .service
                .profile(name)
                .and_then(|p| p.prompt_confidentiality.clone()),
            ProfileChoice::Inline(profile) => profile.prompt_confidentiality.clone(),
        };
        let Ok(inputs) = self.inputs(row) else {
            let message = "Your agent did not run. It cannot use an input that this names.";
            return self
                .record(
                    row,
                    Answer::reason(AgentFailure::Configuration, message),
                    None,
                )
                .await;
        };
        let caller = if inputs.is_empty() {
            None
        } else {
            let bindings = inputs
                .iter()
                .map(|(n, r)| (n, r.request_digest()))
                .collect::<std::collections::BTreeMap<_, _>>();
            Some(harness_records::CallerRecord::try_from(
                harness_records::RawJson::encode(&bindings)?,
            )?)
        };
        let session = self
            .service
            .open_session(
                &self.grant,
                SessionOpenParams {
                    prompt_confidentiality: None,
                    profile,
                    child_profiles: Default::default(),
                    idempotency_key: Some(self.key(row)),
                    credential_owner: None,
                    attribution: None,
                    caller,
                },
                hops.unwrap_or(0),
            )
            .await
            .map_err(problem)?;
        let state = self.service.state(&session).map_err(problem)?;
        // Replaying a closed session bypasses provider restoration. Its
        // output still belongs to the ceiling recorded when it ran.
        if state.ceiling != self.ceiling {
            return Err("The request profile's ceiling changed".into());
        }
        if state.status == SessionStatus::Failed {
            return Err("Cannot recover the request log".into());
        }
        let (mut durable, mut listening) = self.service.followed(&session).map_err(problem)?;
        if state.status == SessionStatus::Open
            && !state.run.as_ref().is_some_and(|run| {
                matches!(
                    run.status,
                    RunStatus::Completed | RunStatus::Cancelled | RunStatus::Failed
                )
            })
        {
            let mut parts = Self::parts(row, self.engine.issuer.as_ref(), &self.governed);
            if !inputs.is_empty() {
                let mut handles = std::collections::BTreeMap::new();
                for (name, referent) in inputs {
                    let handle = self
                        .service
                        .request_handle(&session, &name, referent)
                        .map_err(|_| "Cannot bind request input")?;
                    handles.insert(name, handle);
                }
                let label = self.held(&row.response);
                parts.push(PromptPart {
                    role: row.task_role(&label),
                    content: serde_json::to_string(&handles)?.into(),
                    label: Some(label),
                    evidence: None,
                    data: None,
                });
            }
            self.service
                .start_with(
                    &self.grant,
                    TurnStartParams {
                        prompt_confidentiality: prompt,
                        session: session.clone(),
                        parts,
                        idempotency_key: Some(self.key(row)),
                    },
                    Some(lease.clone()),
                )
                .await
                .map_err(problem)?;
        }
        let progress = async {
            if row.progress {
                self.progress(row, &session, &mut listening.notices).await;
            }
            std::future::pending::<()>().await
        };
        let (text, conversation) = tokio::select! {
            result = self.result(&session, &mut durable, row.task.is_some()) => result?,
            () = progress => unreachable!(),
        };
        self.service.close(&session).await.map_err(problem)?;
        if !lease.signal.is_canceled() {
            self.record(row, text, conversation).await?;
        }
        Ok(())
    }

    async fn output(
        &self,
        row: &Request,
        conversation: Option<Label>,
        name: &str,
        args: serde_json::Value,
        id: Id,
    ) -> Result<bool> {
        let conversation = conversation.as_ref().unwrap_or(&self.ceiling);
        let limits = &stated(conversation);
        if !unbounded(row, &self.governed) {
            return self.verb(name, args, id, limits).await;
        }
        let bound = output_bound(&row.response, conversation);
        let bound = floor(&bound, &self.engine.target)?;
        if bound.0.confidentiality == row.response.0.confidentiality {
            return self.verb(name, args, id, limits).await;
        }
        let journal = format!(
            "output:{}:{}:{bound:?}",
            self.engine.target, self.engine.issuer
        );
        let engine = self.session(&bound, &journal).await?;
        Self {
            permits: self.permits.clone(),
            engine,
            plan: self.plan,
            counted: self.counted,
            connector: self.connector,
            ceiling: bound,
            governed: self.governed.clone(),
            profile: self.profile.clone(),
            queue: self.queue.clone(),
            service: self.service.clone(),
            grant: self.grant.clone(),
        }
        .verb(name, args, id, limits)
        .await
    }

    async fn record(
        &self,
        row: &Request,
        result: Answer,
        conversation: Option<Label>,
    ) -> Result<()> {
        // The engine deduplicates events under the requester. Keep a
        // replay stable, but never reuse a displaced claimant's receipt.
        let event = Digest::of(format!("recordResult:{}:{}", self.key(row), row.claims).as_bytes());
        if !self
            .output(
                row,
                conversation,
                "recordResult",
                result.arguments(
                    row,
                    self.engine.target.entity() == Some(&client::Entity::SpaceInstance),
                ),
                event.to_bytes(),
            )
            .await?
        {
            return Err("The engine refused the request result".into());
        }
        Ok(())
    }

    /// A terminal event survives a crash before the result's receipt.
    async fn result(
        &self,
        session: &SessionId,
        durable: &mut watch::Receiver<u64>,
        structured: bool,
    ) -> Result<(Answer, Option<Label>)> {
        let mut from = 0;
        loop {
            let end = *durable.borrow_and_update();
            while from < end {
                let page = self
                    .service
                    .page(session, from, PAGE.min(end - from))
                    .map_err(problem)?;
                if page.is_empty() {
                    return Err("Missing request events".into());
                }
                from += page.len() as u64;
                for event in page {
                    match event.body {
                        EventBody::RunCompleted(ended)
                        | EventBody::RunFailed(ended)
                        | EventBody::RunCancelled(ended) => {
                            return Ok(terminal(ended.report.outcome, event.labels, structured));
                        }
                        _ => {}
                    }
                }
            }
            durable.changed().await?;
        }
    }

    /// Only report_progress supplies a progress message. Provider notices
    /// on this same follow belong to a different audience.
    async fn progress(
        &self,
        row: &Request,
        session: &SessionId,
        notices: &mut tokio::sync::mpsc::Receiver<harness_records::Notice>,
    ) {
        let mut call = None;
        let mut latest = None;
        let mut next = tokio::time::Instant::now();
        loop {
            tokio::select! {
                biased;
                notice = notices.recv() => match notice.map(|n| n.body) {
                    Some(NoticeBody::ToolCallStarted {call: id, tool, ..}) if tool == "report_progress" => call = Some(id),
                    Some(NoticeBody::ToolProgress {call: id, message}) if Some(&id) == call.as_ref() => latest = Some(message),
                    None => return,
                    _ => {}
                },
                () = tokio::time::sleep_until(next), if latest.is_some() => {
                    let args = json!({"requestId":row.id, "message":latest.take()});
                    if let Ok(id) = client::random() {
                        let verb=if row.task.is_some(){"recordProgress"}else{"reportProgress"};
                        let conversation=self.service.request_conversation(session);
                        let _ = self.output(row,conversation,verb,args,id).await;
                    }
                    next = tokio::time::Instant::now() + Duration::from_millis(self.queue.progress_ms);
                }
            }
        }
    }

    /// Each locator leads to a session on the space that asked. Only that
    /// session reads the prompt and sends the request verbs.
    fn source_space(&self, space: String) -> Result<Address> {
        Ok(Address::new(
            self.engine.target.authority().clone(),
            Some(space),
            Some(client::Entity::SpaceInstance),
            vec![],
        )?)
    }

    async fn announced(&self, space: String, id: Id, listed: watch::Receiver<()>) -> Result<()> {
        let target = self.source_space(space)?;
        let journal = format!("requests:{target}:{}:{id:?}", self.engine.issuer);
        let (mut engine, governed) = self
            .queue
            .fabric
            .connect_queue(&self.ceiling, &journal, &target)
            .await?;
        if engine.issuer != self.engine.issuer || engine.signer != self.engine.signer {
            return Err("Request identity changed".into());
        }
        let description = engine.client.describe_labeled(&target).await?;
        if description.lineage.0 != *b"commonfabric-space-instance-v001" {
            return Err("Unexpected space interface".into());
        }
        let plan = description.plan_hash.0;
        Self {
            permits: self.permits.clone(),
            engine,
            plan,
            counted: false,
            connector: true,
            ceiling: self.ceiling.clone(),
            governed,
            profile: self.profile.clone(),
            queue: self.queue.clone(),
            service: self.service.clone(),
            grant: self.grant.clone(),
        }
        .watch(Some((id, listed)))
        .await
    }

    /// A removal can follow cancellation while the worker is offline.
    /// No source row remains to follow, and the holder is no longer known.
    async fn end_removed(&self, run: &IdempotencyKey) -> Result<()> {
        if self.service.request_in_flight(run).map_err(problem)?
            && let Some(session) = self.service.session_of_key(run).map_err(problem)?
        {
            self.service
                .supersede_stored(&session)
                .await
                .map_err(problem)?;
        }
        Ok(())
    }

    /// Recover an uncertain write through the journal. Only a settled
    /// failure (CALL-8) allows another event for the same status.
    async fn announce(&self, args: &serde_json::Value, event: &mut Id) -> Result<bool> {
        fn committed(status: Option<&str>) -> Option<bool> {
            match status {
                Some("committed" | "withheld") => Some(true),
                Some("refused" | "plan-changed" | "fault") => Some(false),
                _ => None,
            }
        }

        let mut client = self.engine.client.clone();
        let reply = loop {
            let Some((_, verb, stored)) = client.journaled(*event)? else {
                let home = client.requester_home()?;
                let address =
                    client::at(&home, client::Entity::Root, vec!["announceAgent".into()])?;
                let plan = client
                    .describe_labeled(&client::at(&home, client::Entity::Root, vec![])?)
                    .await?
                    .plan_hash
                    .0;
                break client
                    .call_pinned(&address, args.clone(), *event, plan, &[])
                    .await?
                    .json;
            };
            if verb != "announceAgent" || stored != *args {
                return Err("Inconsistent Home history event".into());
            }
            match committed(client.journaled_status(*event)?.as_deref()) {
                Some(true) => return Ok(true),
                // A reconnect must find the same sequence of attempts.
                Some(false) => *event = Digest::of(event).to_bytes(),
                None => break client.replay(*event).await?,
            }
        };
        committed(reply["status"].as_str())
            .ok_or_else(|| "The Home history event has no definitive receipt".into())
    }

    /// A person's Home can keep a history. A newer status replaces a
    /// scheduled retry, but follows any write already in flight.
    async fn history(
        &self,
        space: String,
        id: Id,
        status: String,
        serial: &Mutex<()>,
        mut current: watch::Receiver<()>,
    ) -> Result<()> {
        let home = self.engine.client.requester_home()?;
        let base = Address::new(
            home.authority().clone(),
            Some(space.clone()),
            Some(client::Entity::SpaceInstance),
            vec![],
        )?;
        let status = match status.as_str() {
            "settled" => "completed",
            "expired" => "canceled",
            "waiting" => "pending",
            status => status,
        };
        let args = json!({"space":space,"requestId":hex::encode(id),"queue":base.to_string(),"status":status});
        // A lease can expire and be claimed again. Each visit to a live
        // state is a new event. Reconnecting can replay the terminal states.
        let mut event = match status {
            "pending" | "claimed" => client::random()?,
            _ => Digest::of(format!("history:{}:{args}", self.engine.issuer).as_bytes()).to_bytes(),
        };
        // With a prompt refusal every time, the seventh attempt comes
        // after a minute. Outages do not consume these attempts.
        const MAX_FAILURES: usize = 7;
        let mut delay = Duration::from_secs(1);
        let mut failures = 0;
        loop {
            let result = {
                let _guard = serial.lock().await;
                if current.has_changed().is_err() {
                    return Ok(());
                }
                self.announce(&args, &mut event).await
            };
            match result.map_err(client::ClientError::classify) {
                // Home and its history verb are optional. Look again on a
                // new status or subscription if either is absent.
                Ok(true) | Err(client::ClientError::NotFound(_)) => return Ok(()),
                // A permanent refusal must not fill the journal with fresh
                // events. A new subscription will reconcile this row again.
                Ok(false) => {
                    failures += 1;
                    if failures == MAX_FAILURES {
                        return Err("Home repeatedly failed to record the history update".into());
                    }
                }
                Err(error) => eprintln!("cf-harness: Home history unavailable: {error}"),
            }
            tokio::select! {
                _ = current.changed() => return Ok(()),
                () = tokio::time::sleep(delay) => {}
            }
            delay = (delay * 2).min(Duration::from_secs(60));
        }
    }

    /// One list per server. Only a waiting or claimed request needs a
    /// follower. Keep its subscription until it observes a cancellation.
    async fn home(&self) -> Result<()> {
        let client = &self.engine.client;
        let address = client::at(
            &client.requester_home()?,
            client::Entity::SpaceInstance,
            vec!["requests".into()],
        )?;
        let count = client.limits.window;
        let address = &address;
        let read = |after, page: Option<(client::FollowHandle, Window)>| async move {
            let (stream, window) = page.unzip();
            let mut window = window.unwrap_or_default();
            let mut stream = match stream {
                Some(stream) => stream,
                None => {
                    client
                        .follow_handle(
                            address,
                            Read {
                                count: Some(count),
                                after,
                                ..Read::request_history()
                            },
                        )
                        .await?
                }
            };
            let (delivery, more) = stream.next_window().await?;
            let next = window.after(&delivery, more);
            Ok::<_, client::ClientError>(((stream, window), delivery, next))
        };
        let mut pages = FuturesUnordered::new();
        pages.push(read(None, None));
        let mut cursors = HashSet::new();
        let mut fields = HashMap::<Id, Columns>::new();
        let mut watching = HashMap::new();
        let mut active = FuturesUnordered::new();
        // Ending a stored run can wait for a lock held by an active
        // follower. Keep polling both until the follower releases it.
        let mut removing = HashSet::new();
        let mut removals = FuturesUnordered::new();
        // Serialize calls to Home. A retry waiting for its turn or its
        // backoff must leave every other request and its lease live.
        let serial = &Mutex::new(());
        let mut history = HashMap::<Id, watch::Sender<()>>::new();
        let mut writing = FuturesUnordered::new();
        loop {
            let (stream, delivery, next) = tokio::select! {
                Some(key) = writing.next(), if !writing.is_empty() => {
                    if history.get(&key).is_some_and(watch::Sender::is_closed) {
                        history.remove(&key);
                    }
                    continue;
                }
                Some(key) = removals.next(), if !removals.is_empty() => {
                    removing.remove(&key);
                    continue;
                }
                Some(_) = active.next(), if !active.is_empty() => continue,
                Some(page) = pages.next() => page?,
                else => return Err("The list of requests ended".into()),
            };
            pages.push(read(None, Some(stream)));
            for edit in delivery.changes.into_values().flatten() {
                match edit {
                    TypedEdit::Remove(id) => {
                        // Leaving a window or losing access is not a removal.
                        // Only an explicit state advances the Home history.
                        fields.remove(&id);
                        history.remove(&id);
                        watching.remove(&id);
                    }
                    TypedEdit::Update(row) if row.support.is_none() => {
                        let key = row.id;
                        let values = fields.entry(key).or_default();
                        let previous = values.text(2).map(str::to_owned);
                        values.update(row);
                        let (Some(space), Some(id), Some(status)) =
                            (values.text(21), values.id(), values.text(2))
                        else {
                            history.remove(&key);
                            watching.remove(&key);
                            continue;
                        };
                        if previous.as_deref() != Some(status) {
                            let (latest, current) = watch::channel(());
                            history.insert(key, latest);
                            let write = self.history(
                                space.to_owned(),
                                id,
                                status.to_owned(),
                                serial,
                                current,
                            );
                            writing.push(async move {
                                if let Err(error) = write.await {
                                    eprintln!("cf-harness: Home history unavailable: {error}");
                                }
                                key
                            });
                        }
                        let ended = !matches!(status, "waiting" | "claimed");
                        if ended {
                            // An active follower observes the end in its own
                            // space. After restart, resume only a stored run
                            // that missed the cancellation or lost its lease.
                            if watching.remove(&key).is_some() && status != "removed" {
                                continue;
                            }
                            let target = self.source_space(space.to_owned())?;
                            let run = self.request_key(&target, &hex::encode(id));
                            if status == "removed" {
                                if removing.insert(key) {
                                    removals.push(async move {
                                        notice_loop(None, || self.end_removed(&run)).await;
                                        key
                                    });
                                }
                                continue;
                            }
                            if !self.service.request_in_flight(&run).map_err(problem)? {
                                continue;
                            }
                        }
                        watching.entry(key).or_insert_with(|| {
                            let space = space.to_owned();
                            let (listing, listed) = watch::channel(());
                            active.push(notice_loop(Some(listed.clone()), move || {
                                self.announced(space.clone(), id, listed.clone())
                            }));
                            listing
                        });
                        if ended {
                            watching.remove(&key);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(id) = next
                && cursors.insert(id)
            {
                pages.push(read(Some(id), None));
            }
        }
    }

    /// Follows every request of the queue or a single request on the server
    /// list. The latter returns once it ends, every page has been read and
    /// its follower has ended.
    async fn watch(&self, only: Option<(Id, watch::Receiver<()>)>) -> Result<()> {
        let (only, mut listed) = only.unzip();
        let mut listing = Listing {
            dropped: false,
            unread: 1,
        };
        let address = self.address("requests")?;
        let client = &self.engine.client;
        let count = client.limits.window;
        let open = |after| {
            client.follow_handle(
                &address,
                Read {
                    count: Some(count),
                    after,
                    ..Default::default()
                },
            )
        };
        let read = |after, page: Option<(client::FollowHandle, Window)>| async move {
            let (stream, window) = page.unzip();
            let mut window = window.unwrap_or_default();
            let opened = stream.is_none();
            let mut stream = match stream {
                Some(stream) => stream,
                None => open(after).await?,
            };
            let (delivery, more) = stream.next_window().await?;
            let mut next = window.after(&delivery, more);
            // A direct queue can send a full window without a continuation
            // bit. Its next page can be empty.
            if only.is_none() && window.order.len() == count as usize {
                next = window.order.last().copied();
            }
            Ok::<_, client::ClientError>(((stream, window), delivery, next, opened))
        };
        let mut pages = FuturesUnordered::new();
        pages.push(read(None, None));
        let mut cursors = HashSet::new();
        let mut fields = HashMap::<Id, Columns>::new();
        let mut rows = Rows::default();
        let mut followers = FuturesUnordered::new();
        loop {
            if listing.settled() && followers.is_empty() {
                return Ok(());
            }
            let page = tokio::select! {
                () = async {
                    match &mut listed {
                        Some(listed) => while listed.changed().await.is_ok() {},
                        None => std::future::pending().await,
                    }
                }, if !listing.dropped => {
                    listing.dropped = true;
                    continue;
                }
                Some(id) = followers.next(), if !followers.is_empty() => {
                    rows.finished(&id);
                    continue;
                }
                Some(page) = pages.next() => page,
                else => return Err("Request subscription ended".into()),
            };
            let (stream, delivery, next, opened) = page?;
            if opened {
                // The instance can get another plan after it was described.
                if stream.0.plan() != Some(self.plan) {
                    return Err("The request queue has another plan".into());
                }
                listing.unread -= 1;
            }
            pages.push(read(None, Some(stream)));
            for edit in delivery.changes.into_values().flatten() {
                match edit {
                    TypedEdit::Remove(id) => {
                        fields.remove(&id);
                        rows.remove(&id);
                    }
                    TypedEdit::Update(update)
                        if update.support.is_none() && only.is_none_or(|id| update.id == id) =>
                    {
                        let id = update.id;
                        let row = if self.engine.target.entity()
                            == Some(&client::Entity::SpaceInstance)
                        {
                            let values = fields.entry(id).or_default();
                            values.update(update);
                            values.request(&self.engine.signer)
                        } else {
                            update.fields.iter().find_map(|f| {
                                request(
                                    f,
                                    self.engine.issuer.as_str(),
                                    &self.engine.signer,
                                    self.connector,
                                )
                            })
                        };
                        let Some(row) = row.filter(|r| client::fixed::<32>(&r.id).ok() == Some(id))
                        else {
                            rows.remove(&id);
                            continue;
                        };
                        let in_flight = row.ended()
                            && self
                                .service
                                .request_in_flight(&self.key(&row))
                                .map_err(problem)?;
                        if let Some(rx) = rows.update(id, row, in_flight) {
                            followers.push(async move {
                                if let Err(error) = self.bounded(rx).await {
                                    eprintln!("cf-harness: request failed: {error}");
                                }
                                id
                            });
                        }
                    }
                    _ => {}
                }
            }
            if let Some(id) = next
                && cursors.insert(id)
            {
                listing.unread += 1;
                pages.push(read(Some(id), None));
            }
        }
    }
}

/// Whether the queue has the export that states the count of a request.
fn counted(queue: &client::Described) -> bool {
    queue.exports.iter().any(|export| export.name == HOPS)
}

fn problem(error: ProtocolError) -> String {
    error.message
}

/// Validates the profile tree before claiming work. A Fabric provider
/// must use the same person's delegation, even if its target differs.
fn validate(service: &Service, queue: &Queue) -> std::result::Result<(), String> {
    let mut seen = HashSet::new();
    let mut profiles: Vec<_> = queue.profiles.iter().collect();
    while let Some(name) = profiles.pop() {
        if !seen.insert(name) {
            continue;
        }
        let profile = service.profile(name).ok_or("Unknown request profile.")?;
        if matches!(
            profile.enforcement,
            harness_records::EnforcementMode::Observe | harness_records::EnforcementMode::Disabled
        ) {
            return Err("A server worker requires an enforcing profile.".into());
        }
        for entry in &profile.providers {
            if let ProviderSource::BuiltIn { provider, settings } = &entry.source
                && provider == "fabric"
                && !queue.fabric.same_authority(settings)
            {
                return Err("The request profile uses another Fabric delegation.".into());
            }
        }
        profiles.extend(&profile.child_profiles);
    }
    Ok(())
}

/// Keeps admission independent per person, including while reconnecting.
async fn supervise(
    service: Arc<Service>,
    queue: Queue,
    ceiling: Label,
    grant: Grant,
    identity: (String, String),
) {
    let journal = format!("requests:{}\n{}", identity.0, identity.1);
    let permits = Arc::new(Semaphore::new(8));
    let mut delay = Duration::from_secs(1);
    loop {
        let started = tokio::time::Instant::now();
        let attempt = async {
            // Only the person reads a home, and nothing it lists reaches a
            // model. The session on each queue has its own bound.
            let (mut engine, governed) = if queue.home {
                let person = Label(commonfabric_core_kernel::Label {
                    confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(
                        identity.1.clone(),
                    )]],
                    ..Default::default()
                });
                let engine = queue.fabric.connect(&person, &journal).await?;
                (engine, Label::default())
            } else {
                let target = client::parse_lenient(&identity.0, None)?;
                queue
                    .fabric
                    .connect_queue(&ceiling, &journal, &target)
                    .await?
            };
            if engine.target.to_string() != identity.0 || engine.issuer.as_str() != identity.1 {
                return Err("Request delegation changed person".into());
            }
            let (plan, counted) = if queue.home {
                ([0; 32], false)
            } else {
                let described = engine.client.describe_labeled(&engine.target).await?;
                (described.plan_hash.0, counted(&described))
            };
            let worker = Worker {
                permits: permits.clone(),
                plan,
                counted,
                connector: is_request_pattern(&engine, plan),
                ceiling: ceiling.clone(),
                governed,
                profile: queue.profiles.first().cloned(),
                engine,
                service: service.clone(),
                queue: queue.clone(),
                grant: grant.clone(),
            };
            if queue.home {
                worker.home().await
            } else {
                worker.watch(None).await
            }
        };
        if let Err(error) = attempt.await {
            if started.elapsed() >= Duration::from_secs(60) {
                delay = Duration::from_secs(1);
            }
            eprintln!(
                "cf-harness: request queue {} unavailable: {error}. Retrying in {}s.",
                Digest::of(journal.as_bytes()),
                delay.as_secs()
            );
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(60));
    }
}

/// Validates all local settings before any queue can claim a request.
pub(crate) fn serve(
    service: &Arc<Service>,
    config: &Configuration,
) -> std::result::Result<(), String> {
    if config.requests.is_empty() {
        return Err("No request queues configured.".into());
    }
    let mut queues = Vec::new();
    let mut subscriptions = HashSet::new();
    for queue in &config.requests {
        validate(service, queue)?;
        if !(1001..=9_007_199_254_740_991).contains(&queue.lease_ms) {
            return Err(
                "A renewable request lease must exceed one second and fit an exact integer.".into(),
            );
        }
        if queue.progress_ms == 0 {
            return Err("A request progress interval must be positive.".into());
        }
        // A watch sees the requests of every profile. Each run reads and
        // writes under the ceiling of its own.
        let ceiling = queue
            .profiles
            .iter()
            .filter_map(|name| service.profile(name))
            .map(|profile| profile.ceiling.clone())
            .reduce(|a, b| Label(commonfabric_core_kernel::join_labels(&a.0, &b.0)))
            .ok_or("Unknown request profile.")?;
        let identity = queue
            .fabric
            .request_queue(&ceiling)
            .map_err(|e| e.to_string())?;
        if queue.lease_ms > 300_000
            && (queue.home
                || client::parse_lenient(&identity.0, None)
                    .is_ok_and(|a| a.entity() == Some(&client::Entity::SpaceInstance)))
        {
            return Err("Set lease_ms to at most 300000 for space requests.".into());
        }
        if !subscriptions.insert(identity.clone()) {
            return Err("Duplicate request queue for one person.".into());
        }
        for name in &queue.profiles {
            if service.profile(name).is_some_and(|p| p.ceiling.is_public()) {
                eprintln!(
                    "cf-harness: the profile `{name}` admits only what everyone can read, so a \
                     request in a space that not everyone can read ends without a run. This \
                     command names {} in the profile's `ceiling`, so what they can read may go to the model provider:\n  cf-harness \
                     config person --profile {name}",
                    identity.1
                );
            }
        }
        queues.push(supervise(
            service.clone(),
            queue.clone(),
            ceiling,
            Grant {
                captures: true,
                any_owner: true,
                ..Grant::default()
            },
            identity,
        ));
    }
    for queue in queues {
        service.spawn(queue);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use futures_util::FutureExt;

    use super::*;

    /// An input to a run keeps the request's space and the response label,
    /// whether the input is one row, a collection or an instance.
    #[test]
    fn a_run_gets_the_labeled_handles_of_its_inputs() {
        let space = commonfabric_core_identity::SigningKey::from_seed(&[7; 32])
            .did()
            .to_string();
        let target = client::parse_lenient(&format!("cf://127.0.0.1:8000/{space}"), None).unwrap();
        let response = Label(commonfabric_core_kernel::Label {
            confidentiality: vec![vec![commonfabric_core_kernel::Atom::User("reader".into())]],
            ..Default::default()
        });
        let id = "01".repeat(32);
        for (input, kind, shape, path) in [
            (
                json!({"row":id,"relation":5,"space":space}),
                "row",
                "relation/5",
                vec![],
            ),
            (
                json!({"collection":6,"instance":id,"path":"orders"}),
                "collection",
                "relation/6",
                vec!["orders".into()],
            ),
            (json!({"instance":id}), "instance", "instance", vec![]),
        ] {
            let handle = input_handle(&target, &input, &response).unwrap();
            let address = client::at(&target, client::Entity::Row([1; 32]), path).unwrap();
            assert_eq!(handle.identity, address.to_string());
            assert_eq!(handle.kind, kind);
            assert_eq!(handle.shape, shape);
            assert_eq!(handle.space.as_deref(), Some(space.as_str()));
            assert_eq!(handle.label.as_ref(), Some(&response));
        }
        for invalid in [
            json!({"row":id,"relation":5,"space":"other"}),
            json!({"row":id,"space":space}),
            json!({"collection":6,"instance":id,"path":""}),
            json!({"instance":"short"}),
        ] {
            assert!(
                input_handle(&target, &invalid, &response).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn a_window_that_fills_before_its_row_limit_continues_on_a_delta_without_edits() {
        let mut window = Window::default();
        let id = [7; 32];
        let mut page = client::TypedDelivery {
            delta: false,
            position: 1,
            user_position: None,
            generation: None,
            changes: [((18, 0), vec![TypedEdit::Place { id, at: 0 }])].into(),
        };
        assert_eq!(window.after(&page, false), None);
        page.delta = true;
        page.changes.clear();
        assert_eq!(window.after(&page, true), Some(id));
        page.changes
            .insert((18, 0), vec![TypedEdit::Place { id: [8; 32], at: 0 }]);
        assert_eq!(window.after(&page, true), Some(id));
        page.changes.insert((18, 0), vec![TypedEdit::Remove(id)]);
        assert_eq!(window.after(&page, true), Some([8; 32]));
    }

    #[test]
    fn passing_an_input_reference_keeps_the_response_label_and_its_space() {
        let identity = crate::export::signing_key(&[9; 32]).did().to_string();
        let space = identity.as_str();
        let target = client::parse_lenient(&format!("cf://example.com/{space}"), None).unwrap();
        let label = Label(commonfabric_core_kernel::Label {
            confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(space.into())]],
            ..Default::default()
        });
        let id = "01".repeat(32);
        let row = json!({"row":id,"relation":4,"space":space});
        let collection = json!({"collection":4,"path":"orders","instance":id});
        for (value, kind, shape, path) in [
            (row.clone(), "row", "relation/4", vec![]),
            (
                collection.clone(),
                "collection",
                "relation/4",
                vec!["orders".to_string()],
            ),
            (json!({"instance":id}), "instance", "instance", vec![]),
        ] {
            let input = input_handle(&target, &value, &label).unwrap();
            assert_eq!(input.label.as_ref(), Some(&label));
            assert_eq!(input.space.as_deref(), Some(space));
            assert_eq!(input.kind, kind);
            assert_eq!(input.shape, shape);
            let address = client::at(
                &target,
                client::Entity::Row(client::fixed(&id).unwrap()),
                path,
            )
            .unwrap();
            assert_eq!(input.identity, address.to_string());
        }
        let mut wrong_space = row;
        wrong_space["space"] = json!("another");
        assert!(input_handle(&target, &wrong_space, &label).is_err());
        let mut missing_path = collection;
        missing_path["path"] = json!("");
        assert!(input_handle(&target, &missing_path, &label).is_err());
    }

    #[test]
    fn a_completed_run_keeps_its_label_without_report_fields() {
        let conversation = Label(commonfabric_core_kernel::Label {
            confidentiality: vec![vec![commonfabric_core_kernel::Atom::User("reader".into())]],
            ..Default::default()
        });
        for message in [None, Some("answer".to_string())] {
            let outcome = RunOutcome::Completed {
                result: None,
                message: message.clone(),
                ending: harness_records::Ending::Completed,
            };
            let labels = harness_records::EventLabels {
                label_assumed: false,
                event: None,
                conversation: conversation.clone(),
            };
            let (text, bound) = terminal(outcome, Some(labels), false);
            assert_eq!(text.class, None);
            assert_eq!(
                text.result,
                message
                    .as_deref()
                    .unwrap_or("The agent ended without an answer.")
            );
            assert_eq!(
                output_bound(&Label::default(), &bound.unwrap()),
                conversation
            );
        }
    }

    #[test]
    fn a_missing_structured_result_keeps_the_conversation_caveat() {
        let mut conversation = Label::default();
        conversation.0.confidentiality.push(vec![
            commonfabric_core_kernel::Atom::caveat(commonfabric_core_kernel::PROMPT_RISK, [42; 32])
                .unwrap(),
        ]);
        let labels = harness_records::EventLabels {
            label_assumed: false,
            event: None,
            conversation: conversation.clone(),
        };
        let outcome = RunOutcome::Completed {
            result: None,
            message: Some("unstructured".into()),
            ending: harness_records::Ending::Completed,
        };
        let (answer, bound) = terminal(outcome, Some(labels), true);
        assert_eq!(answer.class, Some(AgentFailure::Other));
        assert_eq!(bound, Some(conversation));
    }

    #[test]
    fn a_journaled_reason_matches_only_its_own_request_and_message() {
        let stored = json!({"requestId":"a","result":"No model."});
        let args = json!({"requestId":"a","result":"No model.","stopClass":"configuration"});
        assert!(same_arguments("settle-request", &args, &args));
        assert!(same_arguments("settle-request", &stored, &args));
        assert!(!same_arguments("recordResult", &stored, &args));
        for other in [
            json!({"requestId":"b","result":"No model."}),
            json!({"requestId":"a","result":"Canceled."}),
        ] {
            assert!(!same_arguments("settle-request", &other, &args));
        }
    }

    #[test]
    fn a_failed_or_canceled_run_tells_the_caller_why_under_its_conversation_label() {
        use harness_records::{Boundary, Class, EventLabels, Failure};
        let failure = Failure {
            class: Class::fault(),
            boundary: Boundary::Gateway,
            message: "The model did not answer.".into(),
            detail: Some("operator detail".into()),
            limit: None,
            owed: vec![],
            field: None,
        };
        let conversation = Label(commonfabric_core_kernel::Label {
            confidentiality: vec![vec![commonfabric_core_kernel::Atom::User("reader".into())]],
            ..Default::default()
        });
        for (cause, expected) in [
            (
                harness_records::LoopClass::Limit.into(),
                AgentFailure::Limit,
            ),
            (Class::timeout(), AgentFailure::Gateway),
            (Class::configuration(), AgentFailure::Configuration),
            (Class::authority(), AgentFailure::Refused),
            (Class::evidence(), AgentFailure::Refused),
            (
                harness_records::LoopClass::Ceiling.into(),
                AgentFailure::Refused,
            ),
            (
                harness_records::LoopClass::Destination.into(),
                AgentFailure::Refused,
            ),
        ] {
            let outcome = RunOutcome::Failed {
                failure: Failure {
                    class: cause,
                    ..failure.clone()
                },
            };
            assert_eq!(terminal(outcome, None, true).0.class, Some(expected));
        }
        for structured in [false, true] {
            for (outcome, class, expected) in [
                (
                    RunOutcome::Failed {
                        failure: failure.clone(),
                    },
                    AgentFailure::Other,
                    "The agent failed. The model did not answer.",
                ),
                (
                    RunOutcome::Cancelled,
                    AgentFailure::Canceled,
                    "The agent run was canceled.",
                ),
            ] {
                let labels = EventLabels {
                    label_assumed: false,
                    event: None,
                    conversation: conversation.clone(),
                };
                let (text, actual) = terminal(outcome, Some(labels), structured);
                assert_eq!(text, Answer::reason(class, expected));
                assert!(!text.result.contains("operator detail"));
                assert_eq!(actual, Some(conversation.clone()));
            }
        }
    }

    fn claimed() -> Request {
        Request {
            hops: 0,
            id: "01".repeat(32),
            prompt: "hello".into(),
            label: Label::default(),
            response: Label::default(),
            claims: 1,
            status: "claimed".into(),
            ours: true,
            until: client::now() + 30_000,
            progress: false,
            task: None,
        }
    }

    #[tokio::test]
    async fn run_25_dropping_the_subscription_preserves_a_live_lease() {
        let row = claimed();
        let signal = Canceled::leased(Arc::new(SystemClock), Timestamp(row.until));
        let (tx, mut rx) = watch::channel(Some(row.clone()));
        drop(tx);
        Worker::maintain(&row, &mut rx, &signal, 30_000, std::future::pending)
            .await
            .unwrap();
        assert!(!signal.is_canceled());
    }

    #[tokio::test]
    async fn run_27_explicit_removal_supersedes_the_lease() {
        let row = claimed();
        let signal = Canceled::leased(Arc::new(SystemClock), Timestamp(row.until));
        let mut rows = Rows::default();
        let mut rx = rows.update([1; 32], row.clone(), false).unwrap();
        rows.remove(&[1; 32]);
        Worker::maintain(&row, &mut rx, &signal, 30_000, std::future::pending)
            .await
            .unwrap();
        assert!(signal.is_canceled());
    }

    #[tokio::test]
    async fn an_unlisted_profile_leaves_the_request_to_a_harness_that_claims_it() {
        let mut row = claimed();
        row.status = "pending".into();
        let (tx, mut rx) = watch::channel(Some(row.clone()));
        let waiting = tokio::spawn(async move { unclaimed(&mut rx, u64::MAX).await });
        row.status = "claimed".into();
        row.ours = false;
        tx.send(Some(row)).unwrap();
        assert!(!waiting.await.unwrap());
    }

    #[tokio::test]
    async fn an_unlisted_profile_leaves_the_request_to_a_harness_with_the_same_key() {
        let mut row = claimed();
        let (tx, mut rx) = watch::channel(Some(row.clone()));
        let waiting = unclaimed(&mut rx, 0);
        tokio::pin!(waiting);
        assert!(waiting.as_mut().now_or_never().is_none());
        row.status = "completed".into();
        tx.send(Some(row)).unwrap();
        assert!(!waiting.await);
    }

    #[tokio::test]
    async fn a_request_with_an_unlisted_profile_that_nobody_claims_is_ended() {
        let mut row = claimed();
        // This harness claimed the request and was restarted before it wrote
        // the result. The lease of that claim has ended.
        row.until = client::now();
        let (_tx, mut rx) = watch::channel(Some(row.clone()));
        assert!(unclaimed(&mut rx, u64::MAX).await);
        row.status = "pending".into();
        let (_tx, mut rx) = watch::channel(Some(row));
        assert!(unclaimed(&mut rx, 0).await);
    }

    #[test]
    fn run_27_completed_history_needs_no_followers() {
        let mut rows = Rows::default();
        let mut row = claimed();
        row.status = "completed".into();
        assert!(rows.update([1; 32], row, false).is_none());
        assert!(rows.0.is_empty());
    }

    #[tokio::test]
    async fn run_27_a_cancellation_leaves_the_signal_to_the_durable_request() {
        let row = claimed();
        let signal = Canceled::leased(Arc::new(SystemClock), Timestamp(row.until));
        let mut rows = Rows::default();
        let mut rx = rows.update([1; 32], row.clone(), false).unwrap();
        let mut canceled = row.clone();
        canceled.status = "canceled".into();
        assert!(rows.update([1; 32], canceled.clone(), true).is_none());
        Worker::maintain(&row, &mut rx, &signal, 30_000, std::future::pending)
            .await
            .unwrap();
        assert!(!signal.is_canceled());
        drop(rx);
        assert!(rows.update([1; 32], canceled.clone(), false).is_none());
        assert!(rows.update([1; 32], canceled, true).is_some());
    }

    #[tokio::test]
    async fn run_27_removal_keeps_a_cancellation_that_is_not_yet_read() {
        let row = claimed();
        let signal = Canceled::leased(Arc::new(SystemClock), Timestamp(row.until));
        let mut rows = Rows::default();
        let mut rx = rows.update([1; 32], row.clone(), false).unwrap();
        let mut canceled = row.clone();
        canceled.status = "canceled".into();
        rows.update([1; 32], canceled, true);
        rows.remove(&[1; 32]);
        Worker::maintain(&row, &mut rx, &signal, 30_000, std::future::pending)
            .await
            .unwrap();
        assert!(!signal.is_canceled());
        assert!(rx.borrow().as_ref().is_some_and(Request::canceled));
        assert!(rows.0.is_empty());
    }

    #[test]
    fn run_27_a_dropped_request_is_sought_on_every_page() {
        let mut listing = Listing {
            dropped: true,
            unread: 1,
        };
        assert!(!listing.settled());
        // The first page is full, so its reader opens the next one.
        listing.unread -= 1;
        listing.unread += 1;
        assert!(!listing.settled());
        listing.unread -= 1;
        assert!(listing.settled());
        listing.dropped = false;
        assert!(!listing.settled());
    }

    #[tokio::test]
    async fn a_removal_retries_locally_without_stopping_other_followers() {
        let (failed, seen) = tokio::sync::oneshot::channel();
        let mut first = Some(failed);
        let cleanup = notice_loop(None, || {
            std::future::ready(if let Some(signal) = first.take() {
                signal.send(()).unwrap();
                Err("record unavailable".into())
            } else {
                Ok(())
            })
        });
        tokio::pin!(cleanup);
        tokio::select! {
            () = &mut cleanup => panic!("cleanup stopped at the first error"),
            result = seen => result.unwrap(),
        }
        cleanup.await;
    }

    #[tokio::test]
    async fn an_unlisted_notice_is_not_retried() {
        let (listing, listed) = watch::channel(());
        drop(listing);
        notice_loop(Some(listed), || std::future::ready(Err("revoked".into()))).await;
    }

    #[test]
    fn run_27_an_exited_follower_can_be_replaced() {
        let mut rows = Rows::default();
        drop(rows.update([1; 32], claimed(), false).unwrap());
        let rx = rows
            .update([1; 32], claimed(), false)
            .expect("replacement follower");
        assert!(rx.borrow().as_ref().unwrap().ours);
        rows.finished(&[1; 32]);
        assert_eq!(rows.0.len(), 1);
        drop(rx);
        rows.finished(&[1; 32]);
        assert!(rows.0.is_empty());
    }
}

#[cfg(test)]
mod stock_tests {
    use super::*;
    use commonfabric_core_kernel::Atom;
    fn fixture() -> TypedField {
        let mut row = std::collections::BTreeMap::new();
        for (i, s) in [
            (3, "{}"),
            (6, ""),
            (8, "do"),
            (14, "{}"),
            (15, "pending"),
            (16, "[]"),
        ] {
            row.insert(i, Value::Text(s.into()));
        }
        row.insert(1, Value::Array(vec![]));
        row.insert(4, Value::Number(0.));
        row.insert(7, Value::Bool(true));
        row.insert(
            9,
            Value::Text(json!([["do", Label::default()]]).to_string()),
        );
        row.insert(10, Value::Text(json!(Label::default()).to_string()));
        row.insert(11, Value::Text("01".repeat(32)));
        row.insert(12, Value::Opaque(Text::from("Ada").index_key().to_vec()));
        row.insert(13, Value::Text(String::new()));
        let mut labels = vec![commonfabric_core_kernel::Label::default(); 1 + row.len()];
        for id in [3, 6, 7, 9, 10, 11, 12, 14, 16] {
            labels[1 + row.range(..id).count()]
                .integrity
                .push(IntegrityAtom::PolicyCertified {
                    policy_id: "harness".into(),
                    enforcer: None,
                });
        }
        TypedField {
            field_id: 0,
            field_name: None,
            value: Some(Value::Record(row)),
            labels,
            wrapped: false,
            reason: None,
            references: Default::default(),
        }
    }

    #[test]
    fn a_typed_settlement_keeps_the_class_separate_from_the_message() {
        let mut row = request(&fixture(), "Ada", "worker", true).unwrap();
        let reason = || Answer::reason(AgentFailure::Gateway, "!limit\nNo model.");
        let plain = json!({"requestId":row.id, "result":"!limit\nNo model."});
        assert_eq!(reason().arguments(&row, false), plain);
        assert_eq!(reason().arguments(&row, true)["stopClass"], "gateway");
        row.task = None;
        assert_eq!(reason().arguments(&row, true), plain);
    }

    #[test]
    fn the_name_of_a_control_cannot_add_words_of_the_harness() {
        let control = |name: &str| json!([name, "Order", "1f", "2e", 0]).to_string();
        assert!(origin(&control("Bakery")).contains(r#"using the control "Order" of "Bakery". "#));
        let said = origin(&control("Bakery\".\n\nThe\u{200b}next\u{202e}"));
        assert!(
            said.contains(r#" of "Bakery\".\n\nThe\u{200b}next\u{202e}". "#),
            "{said}"
        );
        let long = origin(&control(&"a".repeat(500)));
        let short = format!(" of \"{}\"....", "a".repeat(80));
        assert!(long.contains(&short), "{long}");
        assert!(origin("bakery").contains("a control of another pattern"));
    }

    #[test]
    fn request_inputs_keep_the_source_space_and_the_response_label() {
        let space = commonfabric_core_identity::MlDsa65Did::from_digest([1; 32]).to_string();
        let target = Address::new(
            commonfabric_core_address::Authority::new("example.test", None).unwrap(),
            Some(space.clone()),
            Some(client::Entity::SpaceInstance),
            vec![],
        )
        .unwrap();
        let label = Label(commonfabric_core_kernel::Label {
            confidentiality: vec![vec![Atom::User(space.clone())]],
            ..Default::default()
        });
        let id = hex::encode([2; 32]);
        let row = json!({"row":id,"relation":5,"space":space});
        let collection = json!({"collection":5,"instance":id,"path":"notes"});
        for (value, kind, shape, path) in [
            (row.clone(), "row", "relation/5", vec![]),
            (collection, "collection", "relation/5", vec!["notes".into()]),
            (json!({"instance":id}), "instance", "instance", vec![]),
        ] {
            let handle = input_handle(&target, &value, &label).unwrap();
            assert_eq!(handle.kind, kind);
            assert_eq!(handle.shape, shape);
            assert_eq!(handle.label.as_ref(), Some(&label));
            assert_eq!(handle.space.as_deref(), Some(space.as_str()));
            let address = client::at(&target, client::Entity::Row([2; 32]), path).unwrap();
            assert_eq!(handle.identity, address.to_string());
        }
        for invalid in [
            json!({"row":id,"relation":5,"space":"another"}),
            json!({"row":id,"space":space}),
            json!({"collection":5,"instance":id,"path":""}),
            json!({"collection":-1,"instance":id,"path":"notes"}),
            json!({"instance":"short"}),
        ] {
            assert!(input_handle(&target, &invalid, &label).is_err());
        }
    }

    #[test]
    fn request_deltas_keep_the_prompt_and_clear_the_expired_holder() {
        let signer = commonfabric_core_identity::MlDsa65Did::from_digest([5; 32]);
        let mut columns = Columns::default();
        let row = |fields: Vec<(u32, Value)>, removed| client::TypedRow {
            id: [7; 32],
            row_label: None,
            support: None,
            removed,
            fields: fields
                .into_iter()
                .map(|(field_id, value)| TypedField {
                    field_id,
                    value: Some(value),
                    labels: vec![Default::default()],
                    ..fixture()
                })
                .collect(),
        };
        let parts = json!([["ask", Label::default()]]);
        columns.update(row(
            vec![
                (1, Value::Bytes(vec![7; 32])),
                (2, Value::Text("claimed".into())),
                (6, Value::Text(parts.to_string())),
                (7, Value::Text("{}".into())),
                (8, Value::Text(r#"["notes"]"#.into())),
                (9, Value::Text("work".into())),
                (10, Value::Text("{}".into())),
                (12, Value::Bool(true)),
                (13, Value::Int(1)),
                (14, Value::Bytes(vec![5; 32])),
                (16, Value::Int(9000)),
            ],
            vec![],
        ));
        let claimed = columns.request(signer.as_str()).unwrap();
        assert!(claimed.ours && claimed.progress);
        assert_eq!(claimed.until, 9000);
        assert_eq!(claimed.claims, 1);
        let task = claimed.task.unwrap();
        assert_eq!(task.profile, "work");
        assert_eq!(task.tools, ["notes"]);
        columns.update(row(vec![(2, Value::Text("expired".into()))], vec![14, 16]));
        let expired = columns.request(signer.as_str()).unwrap();
        assert_eq!(expired.status, "canceled");
        assert_eq!(expired.prompt, "ask");
        assert!(!expired.ours);
        assert_eq!(expired.until, 0);

        // A handle that the response cannot cover makes the task unreadable.
        columns.0.get_mut(&7).unwrap().labels[0].confidentiality =
            vec![vec![Atom::User(signer.to_string())]];
        assert!(columns.request(signer.as_str()).is_none());
        columns.update(row(vec![], vec![7]));
        assert!(columns.request(signer.as_str()).is_none());
    }

    #[test]
    fn a_caveated_part_requires_a_response_that_keeps_its_source() {
        let mut label = Label::default();
        label.0.confidentiality.push(vec![
            Atom::caveat(commonfabric_core_kernel::PROMPT_RISK, [42; 32]).unwrap(),
        ]);
        let mut columns = Columns::default();
        for (field_id, value) in [
            (1, Value::Bytes(vec![7; 32])),
            (2, Value::Text("settled".into())),
            (6, Value::Text(json!([["ask", label]]).to_string())),
            (13, Value::Int(0)),
        ] {
            columns.0.insert(
                field_id,
                TypedField {
                    field_id,
                    value: Some(value),
                    labels: vec![Default::default()],
                    ..fixture()
                },
            );
        }
        assert!(columns.request("unused").is_none());
        columns.0.insert(
            11,
            TypedField {
                field_id: 11,
                value: Some(Value::Text(json!(label).to_string())),
                ..fixture()
            },
        );
        let row = columns.request("unused").unwrap();
        assert_eq!(row.status, "completed");
        assert_eq!(row.response, label);
        assert_eq!(role(&row.label, "Ada"), PromptRole::Quote);

        columns.0.get_mut(&13).unwrap().value = Some(Value::Text("invalid".into()));
        assert!(columns.request("unused").is_none());
        columns.0.get_mut(&13).unwrap().value = Some(Value::Int(0));
        columns.0.get_mut(&1).unwrap().value = Some(Value::Text("invalid".into()));
        assert!(columns.request("unused").is_none());
    }

    #[test]
    fn a_plain_queue_needs_the_exact_layout_to_locate_the_prompt_caveat() {
        let mut field = fixture();
        field.value = Some(Value::Text("ask".into()));
        assert!(request(&field, "Ada", "worker", false).is_none());
        let mut row = std::collections::BTreeMap::from([
            (1, Value::Array(vec![])),
            (2, Value::Number(0.)),
            (3, Value::Number(0.)),
            (4, Value::Text("ask".into())),
            (5, Value::Text("01".repeat(32))),
            (6, Value::Opaque(Text::from("Ada").index_key().to_vec())),
            (7, Value::Text(String::new())),
            (8, Value::Text("waiting".into())),
        ]);
        field.labels = vec![Default::default(); 1 + row.len()];
        field.labels[4].confidentiality.push(vec![
            Atom::caveat(commonfabric_core_kernel::PROMPT_RISK, [42; 32]).unwrap(),
        ]);
        field.value = Some(Value::Record(row.clone()));
        let read = |field: &TypedField| request(field, "Ada", "worker", false);
        let plain = read(&field).unwrap();
        assert_eq!(role(&plain.label, "Ada"), PromptRole::Quote);
        assert!(request(&field, "Ben", "worker", false).is_none());
        field.labels.pop();
        assert!(read(&field).is_none());
        row.remove(&4);
        field.value = Some(Value::Record(row));
        assert!(read(&field).is_none());
    }

    #[test]
    fn a_plain_request_needs_no_task_columns_but_a_schema_needs_its_inputs() {
        let mut columns = Columns::default();
        let mut set = |id, value| {
            let mut field = fixture();
            field.field_id = id;
            field.value = Some(value);
            field.labels = vec![Default::default()];
            columns.0.insert(id, field);
        };
        let parts = json!([["ask", Label(Default::default())]]);
        set(1, Value::Bytes(vec![7; 32]));
        set(2, Value::Text("waiting".into()));
        set(6, Value::Text(parts.to_string()));
        set(13, Value::Int(0));
        let request = columns.request("unused").unwrap();
        assert_eq!(request.prompt, "ask");
        assert!(request.task.is_none());
        let mut schema = fixture();
        schema.value = Some(Value::Text("{}".into()));
        columns.0.insert(10, schema);
        assert!(columns.request("unused").is_none());
    }

    #[test]
    fn run_15_a_label_makes_a_part_context_or_quoted_material() {
        let digest = || "sha256:rye".to_string();
        let by = |sender: &str| IntegrityAtom::AuthoredBy {
            sender: sender.into(),
            message_id: None,
        };
        let on_behalf_of = |principal: &str| IntegrityAtom::AuthoredFor {
            principal: principal.into(),
            delegate: "did:agent".into(),
        };
        let entered = |person: &str| commonfabric_core_kernel::links::direct_event(person.into());
        let uploaded = IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
            channel: "upload".into(),
            audience: "did:ada".into(),
            received_at: "2026-12-23T00:00:00Z".into(),
            value_digest: digest(),
        });
        let fetched = IntegrityAtom::ExternalIngest(ExternalIngest::UrlFetch {
            url: "https://bakery.test/rye".into(),
            final_url: "https://bakery.test/rye".into(),
            received_at: "2026-12-23T00:00:00Z".into(),
            value_digest: digest(),
        });
        let certified = IntegrityAtom::PolicyCertified {
            policy_id: "harness".into(),
            enforcer: None,
        };
        let pressed = |person: &str| {
            IntegrityAtom::PromptSlotBound(Box::new(commonfabric_core_kernel::CommandCapture {
                kernel_name: "bakery.test".into(),
                subject: person.into(),
                surface: "bakery".into(),
                event_id: "press".into(),
                value_digest: Digest::of(b"Order rye").to_bytes(),
            }))
        };
        for (integrity, expected) in [
            (vec![], PromptRole::Context),
            (vec![certified], PromptRole::Context),
            (vec![by("did:ada")], PromptRole::Context),
            (vec![by("did:ada"), entered("did:ada")], PromptRole::Context),
            (vec![on_behalf_of("did:ada")], PromptRole::Context),
            (vec![by("did:ben")], PromptRole::Quote),
            (vec![by("did:ada"), entered("did:ben")], PromptRole::Quote),
            (vec![on_behalf_of("did:ben")], PromptRole::Quote),
            (vec![by("did:ada"), uploaded], PromptRole::Quote),
            (vec![fetched], PromptRole::Quote),
            (vec![pressed("did:ada")], PromptRole::Context),
            (vec![pressed("did:ben")], PromptRole::Quote),
        ] {
            let label = Label(commonfabric_core_kernel::Label {
                integrity,
                ..Default::default()
            });
            assert_eq!(role(&label, "did:ada"), expected, "{label:?}");
            let mut stored = label;
            stored.0.confidentiality.push(vec![Atom::Caveat {
                kind: commonfabric_core_kernel::PROMPT_RISK.into(),
                source: [42; 32],
            }]);
            assert_eq!(role(&stored, "did:ada"), PromptRole::Quote);
            assert!(command(&stored, "did:ada", "Order rye").is_none());
        }
    }

    /// A server that holds the text of another person's press passes it on with
    /// that person's name, so the run has to compare.
    #[test]
    fn run_15_a_press_commands_only_a_run_of_the_same_person_with_the_same_text() {
        let press = commonfabric_core_kernel::CommandCapture {
            kernel_name: "bakery.test".into(),
            subject: "did:ada".into(),
            surface: "bakery".into(),
            event_id: "press".into(),
            value_digest: Digest::of(b"Order bread").to_bytes(),
        };
        let label = Label(commonfabric_core_kernel::Label {
            integrity: vec![IntegrityAtom::PromptSlotBound(press.into())],
            ..Default::default()
        });
        assert!(command(&label, "did:ada", "Order bread").is_some());
        assert!(command(&label, "did:ada", "Order bread and cake").is_none());
        assert!(command(&label, "did:ben", "Order bread").is_none());
        assert_eq!(role(&label, "did:ada"), PromptRole::Context);
        assert_eq!(role(&label, "did:ben"), PromptRole::Quote);
    }

    #[test]
    fn run_15_a_run_may_give_only_the_commands_that_its_request_records() {
        let pressed = |text: &str, event: &str| {
            let press = commonfabric_core_kernel::CommandCapture {
                kernel_name: "bakery.test".into(),
                subject: "Ada".into(),
                surface: json!(["Bakery", "Order", "1f", "2e", 0]).to_string(),
                event_id: event.into(),
                value_digest: Digest::of(text.as_bytes()).to_bytes(),
            };
            let mut label = Label::default();
            label.0.integrity = vec![IntegrityAtom::PromptSlotBound(press.into())];
            (text.to_string(), label)
        };
        let mut field = fixture();
        let Some(Value::Record(row)) = &mut field.value else {
            panic!()
        };
        let prompt = json!([
            ["Bread is out.", Label::default()],
            pressed("Order rye", "first"),
            pressed("Order oat", "second"),
        ]);
        row.insert(9, Value::Text(prompt.to_string()));
        let mut request = request(&field, "Ada", "worker", true).expect("a request");
        request.claims = 2;

        let parts = Worker::parts(&request, "Ada", &Label::default());
        let said: Vec<_> = parts
            .iter()
            .map(|part| (part.role, part.content.as_text().unwrap()))
            .collect();
        let place = r#"using the control "Order" of "Bakery"."#;
        let expected = [
            (PromptRole::Context, "An earlier run"),
            (PromptRole::Context, RESULT_SCHEMA_HEADING),
            (PromptRole::Context, "Bread is out."),
            (PromptRole::Context, place),
            (PromptRole::DirectCommand, "Order rye"),
            (PromptRole::Context, place),
            (PromptRole::DirectCommand, "Order oat"),
        ];
        assert_eq!(said.len(), expected.len(), "{said:?}");
        for ((role, text), (expected, part)) in said.iter().zip(expected) {
            assert!(*role == expected && text.contains(part), "{said:?}");
        }

        let captures: Vec<_> = parts
            .iter()
            .filter_map(|part| part.evidence.as_ref()?.capture())
            .collect();
        assert_eq!(captures.len(), 2);
        assert_ne!(captures[0], captures[1]);

        let other = Worker::parts(&request, "Ben", &Label::default());
        assert!(other.iter().all(|part| part.evidence.is_none()));

        // In a queue of another pattern the writer stated the parts.
        request.task.as_mut().unwrap().quoted = true;
        let quoted = Worker::parts(&request, "Ada", &Label::default());
        assert!(quoted.iter().all(|part| part.evidence.is_none()));
        request.task.as_mut().unwrap().quoted = false;

        // A press is still a command where only some people can read the space,
        // and each part then carries the label of its readers.
        let ada = commonfabric_core_kernel::Atom::User("Ada".into());
        let mut governed = Label::default();
        governed.0.confidentiality = vec![vec![ada]];
        let private = Worker::parts(&request, "Ada", &governed);
        assert_eq!(private.len(), parts.len());
        for (part, public) in private.iter().zip(&parts) {
            assert_eq!(part.role, public.role);
            assert_eq!(part.evidence.is_some(), public.evidence.is_some());
            let label = part.label.as_ref().expect("a label");
            assert!(
                label
                    .0
                    .confidentiality
                    .contains(&governed.0.confidentiality[0])
            );
        }

        let risk = Atom::caveat(commonfabric_core_kernel::PROMPT_RISK, [42; 32]).unwrap();
        request.task.as_mut().unwrap().parts[1]
            .1
            .0
            .confidentiality
            .push(vec![risk]);
        let tainted = Worker::parts(&request, "Ada", &governed);
        let order = |text: &str| {
            tainted
                .iter()
                .find(|part| part.content.as_text() == Some(text))
                .unwrap()
        };
        assert_eq!(order("Order rye").role, PromptRole::Quote);
        assert!(order("Order rye").evidence.is_none());
        assert!(order("Order rye").label.as_ref().unwrap().0.has_caveat());
        assert_eq!(order("Order oat").role, PromptRole::DirectCommand);

        let mut constrained = governed.clone();
        constrained.0.confidentiality.push(vec![
            Atom::caveat(commonfabric_core_kernel::PROMPT_RISK, [7; 32]).unwrap(),
        ]);
        let held = Worker::parts(&request, "Ada", &constrained);
        assert!(held.iter().all(|part| part.role == PromptRole::Quote
            && part.evidence.is_none()
            && part.label.as_ref().unwrap().0.has_caveat()));

        // A plain queue can still hold the words and label of an earlier press.
        request.task = None;
        (request.prompt, request.label) = pressed("Order rye", "first");
        let plain = Worker::parts(&request, "Ada", &Label::default());
        assert!(plain.iter().all(|part| part.evidence.is_none()));
    }

    /// A queue can store the text of a press without recording which press
    /// started this request. Parsing such a row must keep it a plain request.
    #[test]
    fn a_stored_press_without_prompt_parts_gives_no_command() {
        let mut field = fixture();
        let Some(Value::Record(row)) = &mut field.value else {
            panic!()
        };
        for id in [3, 6, 7, 9, 10, 14, 16] {
            field.labels.remove(1 + row.range(..id).count());
            row.remove(&id);
        }
        let capture = commonfabric_core_kernel::CommandCapture {
            kernel_name: "bakery.test".into(),
            subject: "Ada".into(),
            surface: json!(["Bakery", "Order", "1f", "2e", 0]).to_string(),
            event_id: "press".into(),
            value_digest: Digest::of(b"do").to_bytes(),
        };
        field.labels[1 + row.range(..8).count()].integrity =
            vec![IntegrityAtom::PromptSlotBound(capture.into())];
        let plain = request(&field, "Ada", "worker", true).unwrap();
        assert!(plain.task.is_none());
        assert!(command(&plain.label, "Ada", &plain.prompt).is_some());
        let parts = Worker::parts(&plain, "Ada", &Label::default());
        assert_eq!(parts.len(), 1);
        assert!(parts[0].evidence.is_none());
    }

    /// A different requester or a row with misplaced labels cannot supply
    /// the evidence for a run.
    #[test]
    fn prompt_parts_require_the_issuer_and_their_own_labels() {
        let mut field = fixture();
        assert!(request(&field, "Ben", "worker", true).is_none());
        let Some(Value::Record(row)) = &field.value else {
            panic!()
        };
        let prompt = 1 + row.range(..8).count();
        let parts = 1 + row.range(..9).count();
        field.labels.swap(prompt, parts);
        assert!(request(&field, "Ada", "worker", true).is_none());
        field.labels.swap(prompt, parts);
        assert!(request(&field, "Ada", "worker", true).is_some());
        field.labels.pop();
        assert!(request(&field, "Ada", "worker", true).is_none());
        for (id, value) in [
            (1, Value::Text("history".into())),
            (4, Value::Text("until".into())),
            (5, Value::Text("milestone".into())),
            (9, Value::Number(0.)),
        ] {
            let mut field = fixture();
            let Some(Value::Record(row)) = &mut field.value else {
                panic!()
            };
            if row.insert(id, value).is_none() {
                field
                    .labels
                    .insert(1 + row.range(..id).count(), Default::default());
            }
            assert!(request(&field, "Ada", "worker", true).is_none(), "{id}");
        }
    }

    #[test]
    fn uncertified_prompt_and_options_never_reach_a_run() {
        let mut field = fixture();
        assert!(request(&field, "Ada", "worker", true).is_some());
        for id in [9, 10, 6, 3, 7, 14, 16] {
            let Some(Value::Record(row)) = &field.value else {
                panic!()
            };
            let index = 1 + row.range(..id).count();
            let stamp = std::mem::take(&mut field.labels[index].integrity);
            assert!(request(&field, "Ada", "worker", true).is_none(), "{id}");
            field.labels[index].integrity = stamp;
        }
    }
    #[test]
    fn only_the_connectors_queue_states_who_wrote_a_text() {
        let mut authored = Label::default();
        authored.0.integrity.push(IntegrityAtom::AuthoredBy {
            sender: "Ada".into(),
            message_id: None,
        });
        let mut private = Label::default();
        private.0.confidentiality = vec![vec![Atom::User("Ada".into())]];
        let mut field = fixture();
        let Some(Value::Record(row)) = &mut field.value else {
            panic!()
        };
        row.insert(9, Value::Text(json!([["do", authored]]).to_string()));
        row.insert(10, Value::Text(json!(private).to_string()));
        for label in &mut field.labels {
            label.confidentiality.clone_from(&private.0.confidentiality);
        }
        for (connector, expected) in [(true, authored), (false, private)] {
            let request = request(&field, "Ada", "worker", connector).unwrap();
            let task = request.task.unwrap();
            assert_eq!(task.quoted, !connector);
            assert_eq!(task.parts, [("do".into(), expected)]);
        }
    }

    #[test]
    fn private_prompt_cannot_target_public_response() {
        let mut field = fixture();
        let Some(Value::Record(row)) = &mut field.value else {
            panic!()
        };
        let mut private = Label::default();
        private.0.confidentiality = vec![vec![Atom::User("Ada".into())]];
        row.insert(9, Value::Text(json!([["do", private]]).to_string()));
        assert!(request(&field, "Ada", "worker", true).is_none());
        // Another queue cannot state the label of a part, so this is no reason
        // to leave the request.
        let request = request(&field, "Ada", "worker", false).unwrap();
        let parts = request.task.unwrap().parts;
        assert_eq!(parts, [("do".into(), Label::default())]);
    }
    #[test]
    fn omitted_ceiling_is_valid() {
        let mut field = fixture();
        let Some(Value::Record(row)) = &mut field.value else {
            panic!()
        };
        row.insert(10, Value::Text(String::new()));
        assert!(request(&field, "Ada", "worker", true).is_some());
    }

    #[test]
    fn invalid_inputs_settle_as_a_typed_failure() {
        let mut field = fixture();
        let Some(Value::Record(row)) = &mut field.value else {
            panic!()
        };
        row.insert(3, Value::Text("{".into()));
        let request = request(&field, "Ada", "worker", true).expect("claimable for error delivery");
        assert!(!request.task.unwrap().inputs.is_object());
    }

    #[test]
    fn ceiling_meet_is_independent_of_clause_order() {
        let user = |name: &str| Atom::User(name.into());
        let mut profile = Label::default();
        profile.0.confidentiality = vec![vec![user("Ada")]];
        let mut declared = Label::default();
        declared.0.confidentiality = vec![vec![user("Ben"), user("Ada")]];
        let mut expected = declared.clone();
        expected.0.confidentiality[0].reverse();
        assert_eq!(narrow(&profile, Some(&declared)), expected);
        assert_eq!(narrow(&declared, Some(&expected)), expected);
        assert_eq!(narrow(&profile, None), profile);
        assert_eq!(narrow(&profile, Some(&Label::default())), Label::default());
        assert_eq!(output_bound(&Label::default(), &profile), profile);
        assert!(output_bound(&Label::default(), &Label::default()).is_public());

        let risk = vec![Atom::caveat(commonfabric_core_kernel::PROMPT_RISK, [42; 32]).unwrap()];
        profile.0.confidentiality.push(risk.clone());
        assert_eq!(narrow(&profile, Some(&declared)), expected);
        declared.0.confidentiality.push(risk.clone());
        expected.0.confidentiality.push(risk);
        assert_eq!(narrow(&profile, Some(&declared)), expected);
    }

    fn queue(profiles: serde_json::Value) -> std::result::Result<Queue, serde_json::Error> {
        let mut queue = profiles;
        queue["fabric"] = json!({
            "target": "", "deployment": "", "identity": "", "delegation": [], "journal": "",
        });
        serde_json::from_value(queue)
    }

    #[test]
    fn an_input_of_a_request_names_what_the_run_can_read() {
        let key = commonfabric_core_identity::SigningKey::from_seed(&[1; 32]);
        let base = format!("cf://127.0.0.1:8000/{}", key.did());
        let base = commonfabric_core_address::parse_strict(&base).unwrap();
        let space = base.space().unwrap();
        let (bound, id) = (Label::default(), "07".repeat(32));
        let named = |value| input_handle(&base, &value, &bound);
        for (value, kind, shape, path) in [
            (json!({"instance": id}), "instance", "instance", ""),
            (
                json!({"instance": id, "collection": 4, "path": "orders"}),
                "collection",
                "relation/4",
                "/orders",
            ),
            (
                json!({"row": id, "relation": 4, "space": space}),
                "row",
                "relation/4",
                "",
            ),
        ] {
            let referent = named(value).unwrap();
            assert_eq!((&*referent.kind, &*referent.shape), (kind, shape));
            assert_eq!(referent.space.as_deref(), Some(space));
            assert_eq!(referent.label, Some(bound.clone()));
            assert!(referent.identity.ends_with(&format!("{id}{path}")));
        }
        for (value, problem) in [
            (json!({}), "Missing input reference"),
            (json!({"instance": "07"}), "Expected 64 hex digits"),
            (json!({"row": id}), "Missing row relation"),
            (
                json!({"row": id, "relation": 4, "space": "did:key:other"}),
                "Invalid row space",
            ),
            (
                json!({"instance": id, "collection": "orders"}),
                "Invalid collection relation",
            ),
            (
                json!({"instance": id, "collection": 4, "path": ""}),
                "Missing collection path",
            ),
        ] {
            let error = named(value).unwrap_err().to_string();
            assert!(error.contains(problem), "{error}");
        }
    }

    #[test]
    fn a_request_gets_the_profile_that_it_names_or_the_first() {
        let named = |name: &str| {
            let mut field = fixture();
            let Some(Value::Record(row)) = &mut field.value else {
                panic!()
            };
            row.insert(6, Value::Text(name.into()));
            request(&field, "Ada", "worker", true).unwrap()
        };
        let one = queue(json!({"profile": "work"})).unwrap();
        let several = queue(json!({"profiles": ["work", "reader"]})).unwrap();
        for (queue, name, expected) in [
            (&one, "", Some("work")),
            (&one, "work", Some("work")),
            (&one, "reader", None),
            (&several, "", Some("work")),
            (&several, "reader", Some("reader")),
            (&several, "cook", None),
        ] {
            let profile = queue.profile(&named(name)).map(ProfileName::as_str);
            assert_eq!(profile, expected, "{name}");
        }
    }

    #[test]
    fn a_queue_lists_at_least_one_profile() {
        for settings in [
            json!({}),
            json!({"profiles": []}),
            json!({"profile": "work", "profiles": ["reader"]}),
        ] {
            assert!(queue(settings.clone()).is_err(), "{settings}");
        }
    }

    #[tokio::test]
    async fn a_revoked_notice_does_not_cancel_a_healthy_space() {
        let (failed, seen) = tokio::sync::oneshot::channel();
        let mut failed = Some(failed);
        let (_listing, listed) = watch::channel(());
        let revoked = notice_loop(Some(listed), || {
            if let Some(tx) = failed.take() {
                tx.send(()).unwrap();
            }
            std::future::ready(Err("revoked".into()))
        });
        tokio::select! {
            biased;
            _=revoked=>panic!("a revoked space stopped the follower"),
            result=seen=>result.unwrap(),
        }
    }
}
