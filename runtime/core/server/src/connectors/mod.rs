//! Drives the durable outbox from host ticks and connector notifications.

pub(crate) mod answers;
pub(crate) mod embed;
mod harness;
pub use harness::{AgentPayload, agent_bytes};
pub mod http;
pub mod model;

use std::{
    collections::{BTreeMap, BTreeSet},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use commonfabric_core_exec::effects::embed::EmbeddingBinding;
use commonfabric_core_exec::outbox::{
    Failure, OutboxCheck, OutboxResponse, RequestId, SinkId, SinkSpec, State, can_resume, recover,
};
use commonfabric_core_exec::roles::Payer;
use commonfabric_core_ir::identity::SiteId;
use commonfabric_core_kernel::IntegrityAtom;
use commonfabric_core_store::{
    binding::Store,
    daily,
    events::{AdmissionConfig, EventAdmission},
    outbox::{Egress, Outbox, Request, largest_response},
};
use serde::Deserialize;
use tokio::sync::mpsc::{Receiver, error::TryRecvError};
use tokio_util::sync::CancellationToken;

use crate::{HostResult, auth::did, queue::journal};

/// How long a turn of a space runs the events of responses. The turn before it
/// sends requests for twice as long and records responses within the first half
/// of that time, at least one of each (EFFECT-83).
pub(crate) const RESPONSE_SHARE: Duration = Duration::from_millis(25);

/// How long pages wait at most for the first of several commits that a turn
/// makes for responses and the events of rules (EFFECT-83).
pub(crate) const PUBLICATION_LIMIT: Duration = Duration::from_millis(50);

/// Decides which turns of a space run the events of responses (EFFECT-83).
#[derive(Default)]
pub(crate) struct Turns {
    /// How many turns in a row ran no event of a response.
    sending: u8,
}

impl Turns {
    /// One of this many turns runs an event although requests wait.
    pub(crate) const RUNS: u8 = 10;

    /// Whether this turn leaves the events of responses to a later one. While
    /// requests wait to be sent, their deadlines come closer, and a response
    /// that has arrived has none.
    pub(crate) fn only_sends(&mut self, unsent: bool) -> bool {
        self.sending = if unsent { self.sending + 1 } else { 0 };
        self.sending %= Self::RUNS;
        self.sending > 0
    }
}

/// The complete connector input. Credentials belong to connector configuration.
pub struct Delivery<'a> {
    pub sink_id: SinkId,
    pub idempotency_key: RequestId,
    pub bytes: &'a [u8],
    pub now_ms: i64,
    pub expires_at_ms: i64,
    pub cancellation: CancellationToken,
}

/// Deferred connectors send chunks in order, then one terminal frame.
/// Closing the channel before the terminal frame is a transport failure.
pub enum Frame {
    Chunk(Vec<u8>),
    End(Result<Vec<u8>, Failure>),
}

/// Result of advancing a deferred request on a host tick.
#[derive(Debug, Eq, PartialEq)]
pub enum Progress {
    Pending,
    Chunk(Vec<u8>, commonfabric_core_kernel::Label),
    End,
}

/// Immediate result or a bounded channel driven by an asynchronous connector.
pub enum Reply {
    Immediate(Result<Vec<u8>, Failure>),
    Deferred(Receiver<Frame>),
}

/// A connector is bound to one immutable destination. Parsing and decoding
/// run at the boundary before sending and before accepting a typed result.
pub trait Connector {
    fn sink_id(&self) -> SinkId;
    fn accepts(&self, bytes: &[u8]) -> bool;
    fn send(&mut self, delivery: Delivery<'_>) -> Reply;
    fn decodes(&self, bytes: &[u8]) -> bool;

    /// True when chunks are display previews of a complete encoded end frame.
    /// Otherwise the chunks and the end frame form one concatenated response.
    fn complete_end_frame(&self) -> bool {
        false
    }
}

/// Identifies a service in the stored requests of a space. The address is not a
/// part, so a request that waits goes to the new one after the operator changes
/// it, and one that was answered is not sent again. A service that is not the
/// same any more needs another name. Without `response_headers` the service has
/// the ones of its kind.
pub fn service_id(name: &str, kind: &str, response_headers: Option<&BTreeSet<String>>) -> SinkId {
    let parts = (name, kind, response_headers);
    let bytes = serde_json::to_vec(&parts).expect("the parts of a service are text");
    commonfabric_core_ir::bundle::content_hash(&[b"service\0".as_slice(), &bytes].concat())
}

/// The name that the effect of an `agent` call states.
pub const AGENTS: &str = "harness";

/// What an answer states as its source: the name of the service, and nothing
/// about who wrote it.
pub fn answered_by(service: &str) -> IntegrityAtom {
    IntegrityAtom::PolicyCertified {
        policy_id: service.into(),
        enforcer: None,
    }
}

/// What a request needs to know about the service that receives it.
#[derive(Clone, Copy)]
pub struct Service<'a> {
    pub spec: &'a SinkSpec,

    /// How long a request may take, including the time that it waits in the
    /// server.
    pub lifetime: Duration,
}

/// The built-in harness and the services that the operator configured.
/// A pattern reaches each by the name in its effect. Requests and attempts
/// come from the space's own store.
pub struct Registry {
    pub(crate) answers: answers::Answers,
    pub(crate) embeddings: BTreeMap<SinkId, EmbeddingBinding>,
    migrated: BTreeSet<([u8; 32], SinkId)>,
    specs: BTreeMap<SinkId, SinkSpec>,
    connectors: BTreeMap<SinkId, Mutex<Box<dyn Connector + Send>>>,
    names: BTreeMap<String, (SinkId, Duration)>,
    unsent: UnsentRequests,
    rates: Rates,
    paid: BTreeSet<SinkId>,
    daily: DailyLimits,
}

impl Default for Registry {
    fn default() -> Self {
        let id = service_id(AGENTS, "agent", None);
        let spec = SinkSpec {
            sink_id: id,
            integrity: vec![answered_by(AGENTS)],
            repeatable: false,
            idempotent: true,
            max_retries: 0,
            max_requests: 64,
            max_response_bytes: 256 * 1024,
            recipient: commonfabric_core_kernel::Recipient::LabeledService,
        };
        Self {
            answers: Default::default(),
            embeddings: Default::default(),
            migrated: Default::default(),
            specs: [(id, spec)].into(),
            connectors: Default::default(),
            names: [(AGENTS.into(), (id, Duration::from_secs(86_400)))].into(),
            unsent: Default::default(),
            rates: Default::default(),
            paid: Default::default(),
            daily: Default::default(),
        }
    }
}

/// How many requests each person sent in the current interval, on the whole
/// server. Each entry has the time at which its interval ends. A restart forgets
/// them, except for those of a space in a day, which the space keeps.
#[derive(Clone, Default)]
pub(crate) struct Rates(Arc<Mutex<Counts>>);

type Counts = BTreeMap<(Counted, Payer), (u64, u32)>;

/// What has a limit of its own for a person or space.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Counted {
    Service(SinkId),
    /// A call in the pattern of an instance.
    Call([u8; 32], SiteId),
    /// The paid requests of a space in a day, which count for the space and not
    /// for a person (EFFECT-87).
    Day {
        /// Whether they belong to chains that nobody started.
        unattended: bool,
    },
}

/// For whom a request counts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Charge {
    pub person: Payer,
    pub space: [u8; 32],
    /// Whether the request belongs to a chain that nobody started.
    pub unattended: bool,
}

impl Charge {
    /// Whose count `what` is.
    pub(crate) fn of(&self, what: Counted) -> Payer {
        match what {
            Counted::Day { .. } => Payer::Visitors(self.space),
            Counted::Service(_) | Counted::Call(..) => self.person,
        }
    }
}

/// How many paid requests a space sends in a day. One server has one pair of
/// numbers for all its spaces.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct DailyLimits {
    /// For the requests that count for people, all of them together.
    pub people: u32,

    /// For the requests of chains that nobody started. The number is smaller, so
    /// that this work never uses up what people need.
    pub unattended: u32,
}

impl Default for DailyLimits {
    fn default() -> Self {
        Self {
            people: 5000,
            unattended: 1000,
        }
    }
}

impl DailyLimits {
    pub(crate) fn of(&self, unattended: bool) -> u32 {
        match unattended {
            true => self.unattended,
            false => self.people,
        }
    }
}

impl Rates {
    /// The interval of [`SinkSpec::max_requests`].
    pub(crate) const SERVICE_INTERVAL_MS: u64 = 1000;

    /// At this number of entries, those of earlier intervals go.
    const LIMIT: usize = 4096;

    /// When a service admits requests again to somebody who is at its limit.
    pub(crate) fn service_end(now: u64) -> u64 {
        (now / Self::SERVICE_INTERVAL_MS + 1) * Self::SERVICE_INTERVAL_MS
    }

    /// Takes over what a space counted before the server started.
    pub(crate) fn restore(&self, space: [u8; 32], store: &Store, now: u64) -> HostResult<()> {
        let calls = daily::daily_calls(store, now)?;
        let interval = (now, Self::day_end(now));
        for (unattended, count) in [(false, calls.attended), (true, calls.unattended)] {
            let (what, payer) = (Counted::Day { unattended }, Payer::Visitors(space));
            // A space that opens again has counted in memory too.
            let known = self.sent(what, payer, now);
            if count > known {
                self.add(what, payer, interval, count - known);
            }
        }
        Ok(())
    }

    /// When a space that has used its requests of a day can send again.
    pub(crate) fn day_end(now: u64) -> u64 {
        (now / daily::DAY_MS + 1) * daily::DAY_MS
    }

    /// Counts requests of the interval from `now` to `end`, and stores what counts
    /// for the day. The requests are committed already, so a failure to store is
    /// only logged.
    pub(crate) fn add_stored(
        &self,
        store: &mut Store,
        (what, payer): (Counted, Payer),
        (now, end): (u64, u64),
        requests: u32,
    ) {
        if requests == 0 {
            return;
        }
        self.add(what, payer, (now, end), requests);
        if let Counted::Day { unattended } = what
            && let Err(error) = daily::count_daily_calls(store, now, unattended, requests)
        {
            crate::auth::log_error("The daily count of a space was not stored", error);
        }
    }

    pub(crate) fn sent(&self, what: Counted, payer: Payer, now: u64) -> u32 {
        let entries = self.entries();
        let entry = entries.get(&(what, payer));
        entry.map_or(0, |&(end, count)| if end > now { count } else { 0 })
    }

    pub(crate) fn add(&self, what: Counted, payer: Payer, (now, end): (u64, u64), requests: u32) {
        let mut entries = self.entries();
        if entries.len() >= Self::LIMIT {
            entries.retain(|_, (end, _)| *end > now);
        }
        let entry = entries.entry((what, payer)).or_default();
        if entry.0 <= now {
            *entry = (end, 0);
        }
        entry.1 = entry.1.saturating_add(requests);
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, Counts> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }
}

/// The requests of pages that their rule could not make, by the instance and the
/// row of the response. A page that asks for one reads an error. Nothing is
/// stored, and each new evaluation of the page tries again.
#[derive(Clone, Default)]
pub(crate) struct UnsentRequests(Arc<Mutex<BTreeMap<[u8; 32], Unsent>>>);

/// The number of a label without a committed class belongs to one evaluation.
/// A later evaluation can give the same response ID to a different label.
pub(crate) type UnsentKey = ([u8; 32], commonfabric_core_kernel::Label);

/// The unsent requests of one instance, with the time of the first try.
type Unsent = BTreeMap<UnsentKey, Instant>;

impl UnsentRequests {
    /// Past this number for one instance, a request that is not sent reads as
    /// pending unless an entry is older than `KEPT`.
    const LIMIT: usize = 256;
    const KEPT: Duration = Duration::from_secs(60 * 60);

    pub(crate) fn contains(&self, instance: &[u8; 32], response: &UnsentKey) -> bool {
        let instances = self.instances();
        let at = instances.get(instance).and_then(|u| u.get(response));
        at.is_some_and(|at| at.elapsed() < Self::KEPT)
    }

    pub(crate) fn remove(&self, instance: &[u8; 32], response: &UnsentKey) {
        if let Some(unsent) = self.instances().get_mut(instance) {
            unsent.remove(response);
        }
    }

    /// Returns whether the request was not known as unsent.
    pub(crate) fn insert(&self, instance: [u8; 32], response: UnsentKey) -> bool {
        fn forget(unsent: &mut Unsent) {
            unsent.retain(|_, at| at.elapsed() < UnsentRequests::KEPT);
        }
        let mut instances = self.instances();
        if !instances.contains_key(&instance) {
            instances.retain(|_, unsent| {
                forget(unsent);
                !unsent.is_empty()
            });
        }
        let unsent = instances.entry(instance).or_default();
        if let Some(at) = unsent.get_mut(&response) {
            let forgotten = at.elapsed() >= Self::KEPT;
            if forgotten {
                *at = Instant::now();
            }
            return forgotten;
        }
        if unsent.len() >= Self::LIMIT {
            forget(unsent);
        }
        unsent.len() < Self::LIMIT && unsent.insert(response, Instant::now()).is_none()
    }

    fn instances(&self) -> std::sync::MutexGuard<'_, BTreeMap<[u8; 32], Unsent>> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }
}

#[test]
fn unsent_requests_are_bounded_separately_for_each_instance() {
    let unsent = UnsentRequests::default();
    let instance = [1; 32];
    for n in 0..UnsentRequests::LIMIT {
        let mut response = [0; 32];
        response[..8].copy_from_slice(&(n as u64).to_le_bytes());
        assert!(unsent.insert(instance, (response, Default::default())));
    }
    let next = ([1; 32], Default::default());
    assert!(!unsent.insert(instance, next.clone()));
    assert!(!unsent.contains(&instance, &next));
    assert!(unsent.insert([2; 32], next.clone()));
    unsent.remove(&instance, &([0; 32], Default::default()));
    assert!(unsent.insert(instance, next.clone()));
    assert!(unsent.contains(&instance, &next));
}

#[test]
fn an_unsent_request_is_known_only_under_its_own_label() {
    let unsent = UnsentRequests::default();
    let instance = [1; 32];
    let response = [2; 32];
    let public = (response, commonfabric_core_kernel::Label::default());
    let mut private = public.clone();
    private.1.confidentiality = vec![vec![commonfabric_core_kernel::Atom::User("alice".into())]];
    assert!(unsent.insert(instance, private.clone()));
    assert!(!unsent.contains(&instance, &public));
    assert!(unsent.insert(instance, public.clone()));
    unsent.remove(&instance, &public);
    assert!(unsent.contains(&instance, &private));
    assert!(!unsent.contains(&instance, &public));
}

/// Names in the log why a service gets no request.
pub(crate) fn note_refusal(service: &str, reason: &str) {
    let service: String = service.chars().take(100).collect();
    note(format!(
        "Refused a request to the service {service:?}: {reason}"
    ));
}

/// Writes a line to the log, and the same line again only after an hour. Anybody
/// who may write in a space can cause many refusals and failures, so at most
/// `LINES` different lines are written in an hour. A line holds no text of a
/// space.
pub(crate) fn note(line: String) {
    const LINES: usize = 1000;
    const AGAIN: Duration = Duration::from_secs(60 * 60);
    static WRITTEN: Mutex<BTreeMap<String, Instant>> = Mutex::new(BTreeMap::new());
    let mut written = WRITTEN.lock().unwrap_or_else(|poison| poison.into_inner());
    if written.get(&line).is_some_and(|at| at.elapsed() < AGAIN) {
        return;
    }
    if written.len() >= LINES {
        written.retain(|_, at| at.elapsed() < AGAIN);
        if written.len() >= LINES {
            return;
        }
    }
    eprintln!("{line}");
    written.insert(line, Instant::now());
    if written.len() == LINES {
        eprintln!("The log names no other refused requests and failures of services for a while");
    }
}

impl Registry {
    /// Rule fixtures with no worker. A request admitted here must expire
    /// before the fixture can join the directory's tasks.
    #[cfg(test)]
    pub(crate) fn with_agent_recipient(
        recipient: Option<commonfabric_core_kernel::Recipient>,
    ) -> Self {
        let mut services = Self::default();
        let id = service_id(AGENTS, "agent", None);
        if let Some(recipient) = recipient {
            services.specs.get_mut(&id).unwrap().recipient = recipient;
            services.names.get_mut(AGENTS).unwrap().1 = Duration::from_secs(1);
        } else {
            services.specs.remove(&id);
            services.names.remove(AGENTS);
        }
        services
    }

    /// Records which stored answers a page can use and which sinks have
    /// a named service for every binding.
    pub(crate) fn set_answers(&mut self, answers: answers::Answers) {
        self.migrated = answers.migrated(|id| self.specs.get(&id).is_some_and(|s| s.repeatable));
        self.answers = answers;
    }

    /// Adds a service under the `name` that effects state.
    pub fn register(
        &mut self,
        name: &str,
        lifetime: Duration,
        spec: SinkSpec,
        connector: impl Connector + Send + 'static,
    ) -> HostResult<()> {
        let id = spec.sink_id;
        if id != connector.sink_id() {
            return Err("Mismatched connector".into());
        }
        self.name(name, lifetime, spec)?;
        self.connectors.insert(id, Mutex::new(Box::new(connector)));
        Ok(())
    }

    fn name(&mut self, name: &str, lifetime: Duration, spec: SinkSpec) -> HostResult<()> {
        let id = spec.sink_id;
        if name.is_empty() || self.names.contains_key(name) || self.specs.contains_key(&id) {
            return Err(format!("The service {name:?} is configured twice or has no name").into());
        }
        if !(1..=i64::MAX as u128).contains(&lifetime.as_millis()) {
            return Err(format!("The service {name:?} has no valid time limit").into());
        }
        let largest = largest_response();
        if !(1..=largest).contains(&spec.max_response_bytes) {
            return Err(format!(
                "The service {name:?} limits an answer to {} bytes. The limit can be from 1 to \
                 {largest} bytes, because no larger answer can be delivered",
                spec.max_response_bytes
            )
            .into());
        }
        self.specs.insert(id, spec);
        self.names.insert(name.into(), (id, lifetime));
        Ok(())
    }

    /// Gives a projection the model and recipient of its embedding sites.
    /// Stored responses carry the service's evidence in their own label.
    pub(crate) fn bind_embeddings(
        &self,
        plan: &commonfabric_core_ir::plan::ExecutablePlan,
        world: &mut commonfabric_core_exec::World,
        labels: &commonfabric_core_kernel::LabelDictionary,
    ) {
        for &rule in plan.rules.keys() {
            let Some(name) = plan.embedding_sink(rule) else {
                continue;
            };
            let Some((id, _)) = self.names.get(name) else {
                continue;
            };
            let Some(binding) = self.embeddings.get(id) else {
                continue;
            };
            world.embeddings.insert(
                name.to_owned(),
                commonfabric_core_exec::runtime::EmbeddingBinding {
                    model: binding.model_id,
                    dimension: binding.dimension,
                    recipient: self.specs[id].recipient,
                    response: labels.public(),
                },
            );
        }
    }

    /// Finds the service that an effect names.
    pub fn service(&self, name: &commonfabric_core_ir::plan::Text) -> Option<Service<'_>> {
        let (id, lifetime) = self
            .names
            .get(std::str::from_utf8(name.index_key()).ok()?)?;
        Some(Service {
            spec: &self.specs[id],
            lifetime: *lifetime,
        })
    }

    pub(crate) fn unsent(&self) -> &UnsentRequests {
        &self.unsent
    }

    pub(crate) fn rates(&self) -> &Rates {
        &self.rates
    }

    /// Sets how many paid requests each space sends in a day.
    pub fn limit_daily(&mut self, limits: DailyLimits) {
        self.daily = limits;
    }

    /// Counts the requests to a service against the daily numbers.
    pub fn set_paid(&mut self, service: SinkId) {
        self.paid.insert(service);
    }

    /// The daily number for the requests to a service that costs money. A run of
    /// an agent always does.
    pub(crate) fn daily(&self, service: &SinkId, unattended: bool) -> Option<u32> {
        let paid = self.paid.contains(service) || self.is_harness(service);
        paid.then(|| self.daily.of(unattended))
    }

    /// Exposes the core's policy inputs without exposing credentials.
    pub fn specs(&self) -> &BTreeMap<SinkId, SinkSpec> {
        &self.specs
    }
}

/// A service for tests, whose identifier repeats one byte.
#[cfg(test)]
pub(crate) fn test_service(id: u8, repeatable: bool) -> SinkSpec {
    SinkSpec {
        sink_id: [id; 32],
        integrity: vec![],
        repeatable,
        idempotent: true,
        max_retries: 0,
        max_requests: 64,
        max_response_bytes: 4096,
        recipient: commonfabric_core_exec::outbox::Recipient::Service,
    }
}

#[test]
fn paid_requests_share_a_daily_limit_only_within_one_space_and_class() {
    let mut registry = Registry::default();
    let service = [7; 32];
    registry.set_paid(service);
    assert_eq!(registry.daily(&service, false), Some(5_000));
    assert_eq!(registry.daily(&service, true), Some(1_000));
    assert_eq!(registry.daily(&[8; 32], false), None);
    let member = |id| Payer::Person(commonfabric_core_store::events::PrincipalId([id; 32]));
    let payer = Charge {
        person: member(1),
        space: [2; 32],
        unattended: false,
    };
    let other = Charge {
        person: member(3),
        ..payer
    };
    let elsewhere = Charge {
        space: [4; 32],
        ..payer
    };
    let people = Counted::Day { unattended: false };
    let automatic = Counted::Day { unattended: true };
    let rates = registry.rates();
    let now = 42;
    rates.add(people, payer.of(people), (now, Rates::day_end(now)), 5_000);
    let count = |charge: Charge, what| rates.sent(what, charge.of(what), now);
    assert_eq!(count(other, people), 5_000);
    assert_eq!(count(elsewhere, people), 0);
    assert_eq!(count(other, automatic), 0);
    assert_ne!(
        payer.of(Counted::Service(service)),
        other.of(Counted::Service(service))
    );
}

/// Protocol boundaries for host instrumentation and crash testing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Verified,
    Reserved,
    Sent,
    Recorded,
    Delivered,
}

struct InFlight {
    request: Request,
    cancellation: CancellationToken,
    frames: Receiver<Frame>,
    /// The size of the chunks so far.
    received: usize,
    /// The chunks, unless the end frame holds the complete response.
    bytes: Vec<u8>,
    limit: usize,
    complete_end_frame: bool,
}

impl InFlight {
    fn keep(&mut self, chunk: &[u8]) {
        self.received += chunk.len();
        if !self.complete_end_frame {
            self.bytes.extend_from_slice(chunk);
        }
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

/// One dispatcher per space writer. A tick releases eligible requests and
/// checks deadlines. The host drains deferred channels with `next_frame`.
pub struct OutboxDispatcher {
    outbox: Outbox,
    sinks: BTreeMap<SinkId, SinkSpec>,
    active: BTreeMap<RequestId, InFlight>,
    pub(crate) requests_changed: bool,
}

impl OutboxDispatcher {
    /// Reconciles the journal before making pending work available. An
    /// interrupted non-idempotent attempt is fenced even if access was revoked.
    pub fn open(store: Store, sinks: BTreeMap<SinkId, SinkSpec>) -> HostResult<Self> {
        Self::start(store, sinks, true)
    }

    /// Opens the outbox again in the process that opened the space, which has
    /// checked the whole journal.
    pub(crate) fn reopen(store: Store, sinks: BTreeMap<SinkId, SinkSpec>) -> HostResult<Self> {
        Self::start(store, sinks, false)
    }

    fn start(store: Store, sinks: BTreeMap<SinkId, SinkSpec>, opening: bool) -> HostResult<Self> {
        let initial = crate::directory::restore::first_dispatch(&store)?;
        let (bound, append) = journal(&store)?;
        let admission = EventAdmission::open(store, AdmissionConfig::default(), bound, append)?;
        let mut outbox = Outbox::open(admission)?;
        crate::directory::restore::reconcile(&mut outbox, initial, opening)?;
        for id in outbox.ready()? {
            recover(&mut outbox, id, &sinks)?;
        }
        Ok(Self {
            outbox,
            sinks,
            active: BTreeMap::new(),
            requests_changed: false,
        })
    }

    /// Removes the requests from the restore journal that had ended and expired
    /// by `before` (SERVER-48). Returns whether more are left.
    pub fn sweep_journal(&self, before: i64) -> HostResult<bool> {
        crate::directory::restore::sweep(&self.outbox, before)
    }

    pub fn outbox(&self) -> &Outbox {
        &self.outbox
    }

    /// Provides the exclusive writer for sequencing and policy changes between turns.
    pub fn store_mut(&mut self) -> &mut Store {
        self.outbox.store_mut()
    }

    pub fn into_store(self) -> Store {
        self.outbox.into_store()
    }

    pub fn sinks_mut(&mut self) -> &mut BTreeMap<SinkId, SinkSpec> {
        &mut self.sinks
    }

    pub fn cancel(&mut self, id: RequestId) -> HostResult<bool> {
        if !self.outbox.cancel(id)? {
            return Ok(false);
        }
        if let Some(active) = self.active.get(&id) {
            active.cancellation.cancel();
        }
        Ok(true)
    }

    pub fn dispatch(&mut self, connector: &mut dyn Connector, now: i64) -> HostResult<()> {
        self.dispatch_with(connector, now, |_, _| {})
    }

    /// Advances each ready request for this connector at most once per tick.
    pub fn dispatch_with(
        &mut self,
        connector: &mut dyn Connector,
        now: i64,
        observe: impl FnMut(RequestId, Step),
    ) -> HostResult<()> {
        self.send_ready(connector, now, observe, None).map(|_| ())
    }

    /// Sends the ready requests for this connector, at least one, until the time
    /// `until`. Returns whether any is left. It stays ready. Without that time it
    /// also records what the requests in flight have reached by their deadline.
    fn send_ready(
        &mut self,
        connector: &mut dyn Connector,
        now: i64,
        mut observe: impl FnMut(RequestId, Step),
        until: Option<Instant>,
    ) -> HostResult<bool> {
        let mut advanced = false;
        for (id, sink) in self.outbox.ready_sinks()? {
            if sink != connector.sink_id() {
                continue;
            }
            if let Some(active) = self.active.get(&id) {
                if until.is_none() && now >= active.request.expires_at_ms {
                    self.poll_frame(id, connector, now, None)?;
                }
                continue;
            }
            if advanced && until.is_some_and(|until| Instant::now() >= until) {
                return Ok(true);
            }
            advanced = true;
            let Some(mut request) = recover(&mut self.outbox, id, &self.sinks)? else {
                continue;
            };
            let check = OutboxCheck { sinks: &self.sinks };
            let verified = check
                .verify(self.outbox.store(), &request, now)
                .and_then(|_| {
                    catch_unwind(AssertUnwindSafe(|| {
                        connector.accepts(&request.payload_bytes)
                    }))
                    .unwrap_or(false)
                    .then_some(())
                    .ok_or(Failure::Destination)
                });
            if let Err(reason) = verified {
                self.outbox
                    .settle(&request, OutboxResponse::Error(reason))?;
                continue;
            }
            observe(id, Step::Verified);
            if request.state == State::Pending {
                self.outbox.reserve(&request, now)?;
                request.attempt += 1;
                request.state = State::Reserved;
            }
            crate::directory::restore::mirror(&self.outbox, id, request.attempt)?;
            observe(id, Step::Reserved);
            let cancellation = CancellationToken::new();
            let reply = catch_unwind(AssertUnwindSafe(|| {
                connector.send(Delivery {
                    sink_id: request.sink_id,
                    idempotency_key: id,
                    bytes: &request.payload_bytes,
                    now_ms: now,
                    expires_at_ms: request.expires_at_ms,
                    cancellation: cancellation.clone(),
                })
            }))
            .unwrap_or(Reply::Immediate(Err(Failure::Connector)));
            observe(id, Step::Sent);
            match reply {
                Reply::Immediate(result) => {
                    self.finish(&request, result, connector, now, &mut observe)?
                }
                Reply::Deferred(frames) => {
                    self.active.insert(
                        id,
                        InFlight {
                            cancellation,
                            frames,
                            received: 0,
                            bytes: Vec::new(),
                            limit: self.sinks[&request.sink_id].max_response_bytes,
                            complete_end_frame: connector.complete_end_frame(),
                            request,
                        },
                    );
                }
            }
        }
        Ok(false)
    }

    /// Consumes at most one available frame without holding up the space
    /// writer. The response label applies to each chunk before publication.
    pub fn next_frame(
        &mut self,
        id: RequestId,
        connector: &dyn Connector,
        now: i64,
    ) -> HostResult<Progress> {
        self.poll_frame(id, connector, now, None)
    }

    fn poll_frame(
        &mut self,
        id: RequestId,
        connector: &dyn Connector,
        now: i64,
        waker: Option<&Waker>,
    ) -> HostResult<Progress> {
        let active = self.active.get_mut(&id).ok_or("No pending connector")?;
        if active.request.sink_id != connector.sink_id() {
            return Err("Wrong connector".into());
        }
        let expired = now >= active.request.expires_at_ms;
        // A response counts until its timeout is recorded, because the space can
        // be busy at the deadline. Its chunks are no longer published.
        let frame = loop {
            let frame = if let Some(waker) = waker {
                match active.frames.poll_recv(&mut Context::from_waker(waker)) {
                    Poll::Ready(Some(frame)) => Ok(frame),
                    Poll::Ready(None) => Err(TryRecvError::Disconnected),
                    Poll::Pending => Err(TryRecvError::Empty),
                }
            } else {
                active.frames.try_recv()
            };
            match frame {
                Ok(Frame::Chunk(chunk))
                    if expired && chunk.len() <= active.limit.saturating_sub(active.received) =>
                {
                    active.keep(&chunk);
                }
                frame => break frame,
            }
        };
        let result = if expired && !matches!(frame, Ok(Frame::End(_))) {
            active.cancellation.cancel();
            Err(Failure::Timeout)
        } else {
            // The chunks before a complete end frame are not part of the response.
            let received = match frame {
                Ok(Frame::End(_)) if active.complete_end_frame => 0,
                _ => active.received,
            };
            match frame {
                Ok(Frame::Chunk(bytes) | Frame::End(Ok(bytes)))
                    if bytes.len() > active.limit.saturating_sub(received) =>
                {
                    active.cancellation.cancel();
                    Err(Failure::Decode)
                }
                Ok(Frame::Chunk(chunk)) => {
                    active.keep(&chunk);
                    return Ok(Progress::Chunk(
                        chunk,
                        active.request.binding.response_label.clone(),
                    ));
                }
                Ok(Frame::End(result)) if active.complete_end_frame => result,
                Ok(Frame::End(result)) => result.map(|tail| {
                    active.bytes.extend(tail);
                    std::mem::take(&mut active.bytes)
                }),
                Err(TryRecvError::Disconnected) => Err(Failure::Closed),
                Err(TryRecvError::Empty) => return Ok(Progress::Pending),
            }
        };
        let active = self.active.remove(&id).unwrap();
        self.finish(&active.request, result, connector, now, &mut |_, _| {})?;
        Ok(Progress::End)
    }

    /// Starts recovered and newly committed attempts on the current Tokio
    /// runtime, at least one for each connector, until the time `until`.
    /// Returns whether any is left.
    fn start_ready(&mut self, registry: &Registry, now: i64, until: Instant) -> HostResult<bool> {
        tokio::runtime::Handle::try_current()?;
        let mut unsent = false;
        for connector in registry.connectors.values() {
            let mut connector = connector.lock().map_err(|_| "Connector fault")?;
            unsent |= self.send_ready(connector.as_mut(), now, |_, _| {}, Some(until))?;
        }
        Ok(unsent)
    }

    /// Advances connector work on the writer. Channels wake the lane when
    /// data arrives. Returns the earliest outstanding deadline, which the caller
    /// also arms, and whether requests that can be sent are left. Each request
    /// that is sent or refused and each response that ends is several durable
    /// writes. The responses stop once `limit` is over and the requests after
    /// twice that time, each after at least one, and wake the lane for the rest
    /// (EFFECT-83).
    pub fn drive(
        &mut self,
        space: [u8; 32],
        registry: &Registry,
        now: i64,
        wake: &Waker,
        limit: Duration,
    ) -> HostResult<(Option<i64>, bool)> {
        let start = Instant::now();
        let sends_until = start + 2 * limit;
        let mut unsent = self.start_ready(registry, now, sends_until)?;
        let until = start + limit;
        let requests = self.active.values().map(|active| &active.request);
        let mut waiting: Vec<_> = requests
            .map(|request| (request.expires_at_ms, request.request_id, request.sink_id))
            .collect();
        waiting.sort_unstable();
        for (_, id, sink) in waiting {
            let Some(connector) = registry.connectors.get(&sink) else {
                continue;
            };
            let connector = connector.lock().map_err(|_| "Connector fault")?;
            // Every open channel is polled, because that is what lets it wake
            // the lane.
            match self.poll_frame(id, connector.as_ref(), now, Some(wake))? {
                Progress::Pending => {}
                Progress::Chunk(..) => wake.wake_by_ref(),
                Progress::End if Instant::now() >= until => {
                    wake.wake_by_ref();
                    break;
                }
                Progress::End => {}
            }
        }
        let mut advanced = false;
        for (id, sink) in self.outbox.ready_sinks()? {
            if self.active.contains_key(&id) {
                continue;
            }
            if registry.connectors.contains_key(&sink) {
                wake.wake_by_ref();
                continue;
            }
            if advanced && Instant::now() >= sends_until {
                wake.wake_by_ref();
                unsent = true;
                break;
            }
            advanced |= match recover(&mut self.outbox, id, &self.sinks)? {
                Some(request) if sink == service_id(AGENTS, "agent", None) => {
                    self.agent(request, now)?
                }
                Some(request) => {
                    let migrated = request.repeatable
                        && request.binding.owning_row.is_some()
                        && registry.migrated.contains(&(space, sink));
                    self.without_service(&request, now, migrated)?
                }
                None => true,
            };
        }
        let deadlines = self.active.values().map(|v| v.request.expires_at_ms);
        Ok((deadlines.min(), unsent))
    }

    /// Leaves a request whose service is gone until it expires, because the
    /// operator can bring the service back. Returns whether the request ended.
    fn without_service(&mut self, request: &Request, now: i64, migrated: bool) -> HostResult<bool> {
        if now < request.expires_at_ms && !request.canceled {
            if !migrated {
                note("Stored requests wait for a service that this server no longer has".into());
            }
            return Ok(false);
        }
        // The page of a request that was never sent asks again. Nothing here
        // tells such a request from one of a handler.
        let reason = if request.canceled || request.attempt == 0 {
            Failure::Canceled
        } else {
            Failure::Expired
        };
        self.outbox.settle(request, OutboxResponse::Error(reason))?;
        Ok(true)
    }

    fn finish(
        &mut self,
        request: &Request,
        result: Result<Vec<u8>, Failure>,
        connector: &dyn Connector,
        now: i64,
        observe: &mut impl FnMut(RequestId, Step),
    ) -> HostResult<()> {
        let id = request.request_id;
        let response = match result {
            Ok(bytes)
                if self
                    .sinks
                    .get(&request.sink_id)
                    .is_some_and(|sink| bytes.len() <= sink.max_response_bytes)
                    && catch_unwind(AssertUnwindSafe(|| connector.decodes(&bytes)))
                        .unwrap_or(false) =>
            {
                OutboxResponse::Ok(bytes)
            }
            Ok(_) => OutboxResponse::Error(Failure::Decode),
            Err(reason) => OutboxResponse::Error(reason),
        };
        let retry = matches!(
            response,
            OutboxResponse::Error(Failure::Timeout | Failure::Closed | Failure::Connector)
        ) && can_resume(request, &self.sinks)
            && now < request.expires_at_ms
            && request.attempt <= self.sinks[&request.sink_id].max_retries;
        self.outbox.record(
            request,
            Egress {
                response,
                recorded_at_ms: now,
                retry,
            },
        )?;
        crate::directory::restore::mirror(&self.outbox, id, request.attempt)?;
        observe(id, Step::Recorded);
        if !retry {
            recover(&mut self.outbox, id, &self.sinks)?;
            observe(id, Step::Delivered);
        }
        Ok(())
    }
}
