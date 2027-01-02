//! The sessions of one store, and every operation on them that a caller has
//! (RUN-3 to RUN-11, RUN-25). `serve` and `run` both go through this module,
//! so no command starts a session by another path (RUN-1).
//!
//! The service holds a session in memory from its opening, or from the first
//! request that needs it, until it has been idle for the profile's idle time
//! (TOOL-1, HTEST-3). One lock for each session orders the operations that
//! open, restore, start, close, or drop it. A run is a task of its own, and
//! holds no lock while it goes on.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use base64::Engine as _;
use commonfabric_core_kernel as kernel;
use harness_loop::{Harness, OpenRequest, Options, RunView, Setup, TurnStart, workspace};
use harness_model::{CredentialFile, ModelGateways, ProcessEnvironment};
use harness_records::{
    Attribution, AttributionField, AttributionSource, AttributionValue, Boundary, Class, Digest,
    Event, EventBody, EventsReadResult, ExportResult, Failure, Label, LoopClass, Profile,
    ProfileChoice, ProfileName, PromptPart, PromptRole, ProtocolError, RunId, RunOutcome, RunState,
    RunStatus, SentEvent, SentPart, SessionId, SessionOpenParams, SessionState, SessionStatus,
    SessionSummary, ShownEvent, Snapshot, TurnId, TurnMessageParams, TurnResult, TurnStartParams,
    WithheldEvent,
};
use harness_store::{Store, StoreError, StoreOptions, StoredSession};
use tokio::{
    sync::{Mutex as AsyncMutex, watch},
    task::JoinSet,
};

use crate::{
    configuration::{Configuration, InterruptedRuns, SocketEntry},
    home::Home,
    hub::{Hub, Listening},
    inline::{Sent, SentProfiles},
    private,
    surfaces::{self, HeldCaptures},
    wiring::{ConfiguredProviders, NamedProfiles, SystemClock, order_providers},
    worker::Lease,
};

/// How long a session with no run in flight stays in memory, where neither
/// its profile nor the configuration states a time.
const IDLE: Duration = Duration::from_secs(5 * 60);

/// How many events the service reads from the store at a time.
pub(crate) const PAGE: u64 = 32;

/// The size after which a response to `events.read` holds no further event.
/// The response states where the next read starts.
const READ_BYTES: usize = 1024 * 1024;

/// The greatest position of an event. The store keeps an event's position in
/// 32 bits beside the number of its session.
const LAST_POSITION: u64 = u32::MAX as u64;

/// What a caller may do, which the configuration gives its connection.
#[derive(Clone, Debug, Default)]
pub struct Grant {
    /// The caller supplies captures from the process or a verified request.
    pub captures: bool,
    /// Whether its sessions may use the stored model credential of any
    /// owner (RUN-26).
    pub any_owner: bool,
    /// The owners whose stored model credentials its sessions may use,
    /// where they may not use any.
    pub credential_owners: Vec<String>,
    /// Whether it may send a profile (RUN-13).
    pub inline_profiles: bool,
    /// The label joined with each prompt part it sends (RUN-26).
    pub default_label: Label,
    /// The directories it may export a session under.
    pub export_roots: Vec<PathBuf>,
    /// Whether the caller sees every session of the store: the operator's
    /// own commands do, and no connection does (RUN-12).
    pub sees_all: bool,
}

impl Grant {
    /// A process that started the harness reports its own captures (RUN-26).
    pub fn standard_io(configuration: &Configuration) -> Self {
        let entry = &configuration.connections.standard_io;
        Self {
            captures: true,
            any_owner: true,
            credential_owners: Vec::new(),
            inline_profiles: entry.inline_profiles,
            default_label: entry.default_label.clone(),
            export_roots: entry.export_roots.clone(),
            sees_all: false,
        }
    }

    /// What a connection of the socket with the entry `entry` may do.
    pub fn socket(entry: &SocketEntry) -> Self {
        Self {
            captures: false,
            any_owner: false,
            credential_owners: entry.credential_owners.clone(),
            inline_profiles: entry.inline_profiles,
            default_label: entry.default_label.clone(),
            export_roots: entry.export_roots.clone(),
            sees_all: false,
        }
    }

    /// What the operator's own commands may do. They run as the user who
    /// owns the home, and can read and change everything in it.
    pub fn operator(configuration: &Configuration) -> Self {
        Self {
            inline_profiles: true,
            sees_all: true,
            ..Self::standard_io(configuration)
        }
    }
}

type Refused<T> = Result<T, ProtocolError>;

/// The refusal of a request, with the operator's detail written to standard
/// error and left out of what the caller is sent (RUN-10, AGENT-14).
pub(crate) fn refusal(failure: Failure) -> ProtocolError {
    if let Some(detail) = &failure.detail {
        eprintln!(
            "cf-harness: a request was refused with the class `{}`: {detail}",
            failure.class
        );
    }
    ProtocolError {
        class: failure.class,
        message: failure.message,
        field: failure.field.map(String::from),
        boundary: Some(failure.boundary),
    }
}

/// The refusal of something a caller asked for.
pub(crate) fn caller(class: Class, message: impl Into<String>) -> ProtocolError {
    ProtocolError {
        class,
        message: message.into(),
        field: None,
        boundary: Some(Boundary::Caller),
    }
}

/// The refusal of a profile or of a request to open a session, for the field
/// at fault (RUN-14).
fn configuration_at(field: &str, message: impl Into<String>) -> ProtocolError {
    ProtocolError {
        class: Class::configuration(),
        message: message.into(),
        field: Some(field.into()),
        boundary: Some(Boundary::Configuration),
    }
}

fn store_failed(error: StoreError) -> ProtocolError {
    eprintln!("cf-harness: the store failed: {error}");
    ProtocolError {
        class: LoopClass::Store.into(),
        message: "The store failed.".into(),
        field: None,
        boundary: Some(Boundary::Store),
    }
}

fn host_failed(detail: String) -> ProtocolError {
    eprintln!("cf-harness: {detail}");
    ProtocolError {
        class: Class::fault(),
        message: "The harness could not handle the request.".into(),
        field: None,
        boundary: Some(Boundary::Store),
    }
}

/// The refusal of a request for a session that the store does not hold, or
/// that the connection may not see. The two are told apart nowhere, so a
/// caller learns of no session that is not its own (RUN-12).
pub(crate) fn no_session() -> ProtocolError {
    caller(
        Class::not_found(),
        "The connection sees no session of that identifier.",
    )
}

/// The refusal to act on a child's session.
pub(crate) fn child_session() -> ProtocolError {
    caller(
        Class::authority(),
        "The session is a child, and its parent's run alone acts on it.",
    )
}

/// Whether a caller whose own ceiling is `ceiling` may be sent something
/// with the label `label`. The test is the kernel's (AGENT-3, RUN-10).
fn cleared(label: &Label, ceiling: &Label) -> bool {
    kernel::within_ceiling(&label.0, &ceiling.0)
}

/// An event as a caller is sent it (RUN-10).
///
/// RUN-10 gives an event the label of the prompt part or the model view it
/// holds, and none to an event that holds neither. An event of the second
/// kind can still hold what a model wrote after it was shown something above
/// the caller's ceiling, such as the report of a run. So for a caller that
/// states a ceiling, such an event is tested by the conversation's label as
/// it stood at the event, which T-RUN-6 needs: what the caller is sent does
/// not depend on content above its ceiling.
///
/// The outcome of a tool call holds both. The label of the view says nothing
/// about the tool and the input, which the model chose from the conversation.
/// So such an event is tested by the conversation's label too.
pub(crate) fn sent(event: &Event, ceiling: Option<&Label>) -> SentEvent {
    let shown = match (ceiling, &event.labels) {
        (None, _) => true,
        (Some(ceiling), Some(labels)) => {
            let chosen = matches!(event.body, EventBody::ToolCallOutcome(_));
            let conversation = &labels.conversation;
            let own = labels.event.as_ref().unwrap_or(conversation);
            cleared(own, ceiling) && (!chosen || cleared(conversation, ceiling))
        }
        (Some(_), None) => false,
    };
    if shown {
        SentEvent::Shown(Box::new(ShownEvent::from(event)))
    } else {
        SentEvent::Withheld(WithheldEvent::from(event))
    }
}

/// What the service holds of a session beside the loop's own state.
struct Slot {
    /// Orders the operations that open, restore, start, close, or drop the
    /// session.
    lifecycle: AsyncMutex<()>,
    /// Whether a task of this process carries the session's run.
    running: watch::Sender<bool>,
    /// A failed provider must be dropped before the next turn (RUN-14).
    reopen: AtomicBool,
    /// A reconnect attaches to the same run, permit and deadline.
    lease: Mutex<Weak<Lease>>,
    /// How many operations have used the session, by which the idle timer
    /// sees that it was not idle.
    uses: AtomicU64,
    /// Whether an idle timer waits for the session.
    timed: AtomicBool,
}

impl Slot {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            lifecycle: AsyncMutex::new(()),
            running: watch::channel(false).0,
            reopen: AtomicBool::new(false),
            lease: Mutex::default(),
            uses: AtomicU64::new(0),
            timed: AtomicBool::new(false),
        })
    }
}

/// The sessions of one store.
pub struct Service {
    harness: Harness,
    store: Store,
    /// The home that keeps acquired skills, and the work root whose sessions
    /// acquired them.
    skills: (PathBuf, PathBuf),
    retention: Option<crate::configuration::Retention>,
    surfaces: Arc<HeldCaptures>,
    profiles: Arc<NamedProfiles>,
    gateways: Arc<ModelGateways>,
    hub: Arc<Hub>,
    sent: SentProfiles,
    interrupted: InterruptedRuns,
    idle: Duration,
    sessions: Mutex<HashMap<SessionId, Arc<Slot>>>,
    tasks: Mutex<Option<JoinSet<()>>>,
    /// Why the process has to end, once the store has failed.
    failed: watch::Sender<Option<String>>,
    #[cfg(feature = "faults")]
    injected: Injected,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What a build with defects and faults is started with.
#[cfg(feature = "faults")]
pub type Injected = crate::faults::Faults;

/// A build without the feature `faults` has none.
#[cfg(not(feature = "faults"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Injected(());

mod retention;

impl Service {
    /// Opens the store of `home` and everything a session needs. Another
    /// process that holds the store refuses it (RUN-16).
    pub fn open(
        home: &Home,
        configuration: &Configuration,
        injected: &Injected,
    ) -> Result<Arc<Self>, String> {
        Self::open_with_store(home, configuration, injected, StoreOptions::default())
    }

    /// The measurement host can disable sync on its private store to
    /// isolate the cost of a step without changing the deployed CLI.
    pub fn open_with_store(
        home: &Home,
        configuration: &Configuration,
        injected: &Injected,
        store_options: StoreOptions,
    ) -> Result<Arc<Self>, String> {
        let mut named = home.profiles()?;
        for profile in named.values_mut() {
            order_providers(profile);
        }
        let profiles = Arc::new(NamedProfiles(named));
        let gateways = Arc::new(gateways(home, configuration)?);
        #[cfg_attr(not(feature = "faults"), expect(unused_mut))]
        let mut surfaces = HeldCaptures::default();
        #[cfg_attr(not(feature = "faults"), expect(unused_mut))]
        let mut store_options = store_options;
        #[cfg_attr(not(feature = "faults"), expect(unused_mut))]
        let mut options = Options::default();
        #[cfg(feature = "faults")]
        injected.apply(&mut surfaces, &mut store_options, &mut options);
        #[cfg(not(feature = "faults"))]
        let Injected(()) = injected;
        let surfaces = Arc::new(surfaces);

        let work_root = home.work_root(configuration);
        let store = Store::open(&work_root, store_options)
            .map_err(|error| format!("The store cannot be opened: {error}."))?;
        let work = work_root.canonicalize().map_err(|e| e.to_string())?;
        let kept = home.path().canonicalize().map_err(|e| e.to_string())?;
        let hub = Arc::new(Hub::default());
        let harness = Harness::new(Setup {
            store: store.clone(),
            providers: Arc::new(ConfiguredProviders {
                work: work.clone(),
                home: kept.clone(),
                scripts: home.skill_scripts()?,
            }),
            gateways: gateways.clone(),
            profiles: profiles.clone(),
            surfaces: surfaces.clone(),
            notices: hub.clone(),
            clock: Arc::new(SystemClock),
            options,
        });
        Ok(Arc::new(Self {
            harness,
            store,
            skills: (kept, work),
            retention: configuration.retention.clone(),
            surfaces,
            profiles,
            gateways,
            hub,
            sent: SentProfiles::open(home.sent_profiles())?,
            interrupted: configuration.interrupted_runs,
            idle: configuration.idle_ms.map_or(IDLE, Duration::from_millis),
            sessions: Mutex::new(HashMap::new()),
            tasks: Mutex::new(Some(JoinSet::new())),
            failed: watch::channel(None).0,
            #[cfg(feature = "faults")]
            injected: *injected,
        }))
    }

    pub(crate) fn harness(&self) -> &Harness {
        &self.harness
    }

    /// Runs `work` as a task of the service, which outlives the connection
    /// that asked for it.
    pub(crate) fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut held = lock(&self.tasks);
        // A supervisor being stopped cannot start work outside the set
        // that stop() drains.
        let Some(tasks) = held.as_mut() else { return };
        // A task that has ended is let go of here, so the set holds those
        // that go on.
        while tasks.try_join_next().is_some() {}
        tasks.spawn(work);
    }

    /// Completes with the reason once the store has failed. Nothing further
    /// can be recorded, so the process ends, and a later one resumes what is
    /// durable (AGENT-47).
    pub async fn failure(&self) -> String {
        let mut failed = self.failed.subscribe();
        loop {
            if let Some(reason) = failed.borrow_and_update().clone() {
                return reason;
            }
            if failed.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    /// Stops every task, closes every provider, and returns when what was
    /// recorded is durable, or with why it is not. A run in flight stays in
    /// flight in the store, and the next process resumes it (RUN-25).
    pub async fn stop(&self) -> Result<(), String> {
        let mut tasks = lock(&self.tasks).take().unwrap_or_default();
        tasks.shutdown().await;
        self.harness.forget_all().await;
        self.store
            .sync()
            .await
            .map_err(|error| format!("The store failed: {error}."))
    }

    //
    // Slots, restoring, and idleness
    //

    fn slot(&self, session: &SessionId) -> Arc<Slot> {
        lock(&self.sessions)
            .entry(session.clone())
            .or_insert_with(Slot::new)
            .clone()
    }

    fn stored(&self, session: &SessionId) -> Refused<StoredSession> {
        match self.store.session(session) {
            Ok(Some(stored)) => Ok(stored),
            Ok(None) | Err(StoreError::InvalidSessionId(_)) => Err(no_session()),
            Err(error) => Err(store_failed(error)),
        }
    }

    /// The profile and the child profiles to restore a session with, where
    /// its caller sent them. A child's are those of the session that started
    /// it, and the child's profile is the one among them that its snapshot
    /// holds.
    fn sent_for(
        &self,
        snapshot: &Snapshot,
    ) -> Refused<(Option<Profile>, BTreeMap<ProfileName, Profile>)> {
        let mut root = snapshot.session.clone();
        let mut parent = snapshot.parent.clone();
        while let Some(started) = parent {
            root = started.session;
            parent = self.stored(&root)?.snapshot.parent;
        }
        let sent = self.sent.read(&root).map_err(host_failed)?;
        if snapshot.parent.is_none() {
            return Ok((sent.profile, sent.child_profiles));
        }
        let own = sent
            .child_profiles
            .values()
            .find(|profile| harness_loop::made_from(&snapshot.profile, profile))
            .cloned();
        Ok((own, sent.child_profiles))
    }

    /// Restores a session this process does not hold. The caller holds the
    /// session's lifecycle lock.
    async fn restore(&self, session: &SessionId) -> Refused<SessionStatus> {
        let stored = self.stored(session)?;
        if stored.status != SessionStatus::Open {
            return Ok(stored.status);
        }
        let snapshot = &stored.snapshot;
        // The workspace follows from the mounts and the working directory,
        // so a snapshot that names another one was changed (RUN-5).
        if snapshot.workspace
            != workspace(
                &snapshot.profile.mounts,
                &snapshot.profile.working_directory,
            )
        {
            return Err(refusal(
                self.harness.refuse_restore(session, "workspace").await,
            ));
        }
        let (profile, child_profiles) = self.sent_for(snapshot)?;
        self.harness
            .restore_with(session, profile, &child_profiles)
            .await
            .map_err(refusal)
    }

    /// Restores a session that has to be open. The caller holds the
    /// session's lifecycle lock.
    async fn opened(&self, session: &SessionId) -> Refused<()> {
        match self.restore(session).await? {
            SessionStatus::Open => Ok(()),
            SessionStatus::Closed => {
                Err(caller(LoopClass::Closed.into(), "The session is closed."))
            }
            SessionStatus::Failed => Err(ProtocolError {
                class: LoopClass::Store.into(),
                message: "The session's log could not be read, and the session has failed.".into(),
                field: None,
                boundary: Some(Boundary::Store),
            }),
        }
    }

    /// Notes that an operation uses the session, so that its idle time
    /// starts again. The caller holds the session's lifecycle lock.
    fn used(self: &Arc<Self>, session: &SessionId, slot: &Arc<Slot>) {
        slot.uses.fetch_add(1, Ordering::AcqRel);
        self.drop_when_idle(session, slot);
    }

    /// Drops the session from memory once it has been idle for its idle
    /// time. The next request that needs it restores it (TOOL-1, HTEST-3).
    fn drop_when_idle(self: &Arc<Self>, session: &SessionId, slot: &Arc<Slot>) {
        if slot.timed.swap(true, Ordering::AcqRel) {
            return;
        }
        let idle = self
            .store
            .session(session)
            .ok()
            .flatten()
            .and_then(|stored| stored.snapshot.profile.idle_ms)
            .map_or(self.idle, Duration::from_millis);
        let (service, session, slot) = (self.clone(), session.clone(), slot.clone());
        self.spawn(async move {
            loop {
                let before = slot.uses.load(Ordering::Acquire);
                tokio::time::sleep(idle).await;
                let _lifecycle = slot.lifecycle.lock().await;
                if *slot.running.borrow() || slot.uses.load(Ordering::Acquire) != before {
                    continue;
                }
                service.harness.forget(&session).await;
                slot.timed.store(false, Ordering::Release);
                let mut sessions = lock(&service.sessions);
                // The map and this task hold the slot. An operation that
                // holds it too goes on with it, and the timer it starts
                // removes it.
                if Arc::strong_count(&slot) == 2 {
                    sessions.remove(&session);
                }
                return;
            }
        });
    }

    //
    // Runs
    //

    /// Carries the session's run in flight to its terminal state in a task
    /// of its own. The caller holds the session's lifecycle lock.
    fn carry(self: &Arc<Self>, session: &SessionId, slot: &Arc<Slot>) {
        slot.running.send_replace(true);
        let (service, session, slot) = (self.clone(), session.clone(), slot.clone());
        let lease = lock(&slot.lease).upgrade();
        self.spawn(async move {
            let ended = service.harness.drive(&session).await;
            drop(lease);
            // A starter can already hold lifecycle while waiting for running
            // to clear. Publish the failure before waking it and only then
            // compete for lifecycle to release idle providers.
            let provider_failed = matches!(
                ended.as_ref().map(|report| &report.outcome),
                Ok(RunOutcome::Failed { failure }) if matches!(
                    failure.boundary,
                    Boundary::Tool | Boundary::Mediator | Boundary::Sandbox
                )
            );
            if provider_failed {
                slot.reopen.store(true, Ordering::Release);
            }
            slot.running.send_replace(false);
            match ended {
                Ok(report) => {
                    if let RunOutcome::Failed { failure } = &report.outcome
                        && let Some(detail) = &failure.detail
                    {
                        eprintln!(
                            "cf-harness: the run {} failed with the class `{}`: {detail}",
                            report.run, failure.class
                        );
                    }
                    if provider_failed {
                        let _lifecycle = slot.lifecycle.lock().await;
                        service.forget_failed(&session, &slot).await;
                    }
                }
                Err(failure) => {
                    let detail = failure.detail.unwrap_or(failure.message);
                    eprintln!("cf-harness: the run of {session} has no terminal state: {detail}");
                    if failure.boundary == Boundary::Store {
                        service.failed.send_replace(Some(detail));
                    }
                }
            }
            service.used(&session, &slot);
        });
    }

    /// Drops failed providers once, under the session's lifecycle lock.
    /// Returns whether the caller needs to restore the session.
    async fn forget_failed(&self, session: &SessionId, slot: &Slot) -> bool {
        if !*slot.running.borrow() && slot.reopen.swap(false, Ordering::AcqRel) {
            self.harness.forget(session).await;
            return true;
        }
        false
    }

    /// Carries the run in flight of a session whose run no task of this
    /// process carries, as one that was in flight when the last process
    /// ended. The caller holds the session's lifecycle lock.
    fn take_up(self: &Arc<Self>, session: &SessionId, slot: &Arc<Slot>) {
        if !*slot.running.borrow() && self.harness.view(session).is_some() {
            self.carry(session, slot);
        }
    }

    /// Waits until no task of this process carries the session's run.
    async fn run_ended(slot: &Slot) {
        let mut running = slot.running.subscribe();
        // The sender lives in the slot, so the wait ends with the run.
        let _ = running.wait_for(|running| !running).await;
    }

    /// Resumes the runs that were in flight when the last process ended, or
    /// fails them with the class `interrupted` where the configuration says
    /// so (RUN-25). A child is resumed by its parent, and one whose parent has
    /// no run in flight any more is ended as interrupted.
    pub async fn resume(self: &Arc<Self>) -> Result<(), String> {
        let in_flight = self
            .store
            .sessions_in_flight()
            .map_err(|error| format!("The store cannot be read: {error}."))?;
        // Each session opens its own providers, which may take as long as
        // what they connect to, so no session waits for another.
        let mut resumed = JoinSet::new();
        for listed in &in_flight {
            if listed.parent.is_none()
                && !self
                    .worker_session(&listed.id)
                    .map_err(|error| error.message)?
            {
                let (service, session) = (self.clone(), listed.id.clone());
                resumed.spawn(async move {
                    if let Err(refused) = service.resume_one(&session).await {
                        eprintln!(
                            "cf-harness: the run in flight of {session} was not resumed: {}",
                            refused.message
                        );
                    }
                });
            }
        }
        while resumed.join_next().await.is_some() {}
        for listed in &in_flight {
            if listed.parent.is_some()
                && !self
                    .resumed_by_parent(&listed.id)
                    .map_err(|refused| refused.message)?
            {
                self.end_orphan(&listed.id).await;
            }
        }
        Ok(())
    }

    /// Resumes the run in flight of one session, as [`Self::resume`] does, and
    /// returns the session's state from before that. The terminal event of a
    /// run in flight in that state is stored at or after its
    /// `next_position`, even where the run ends at once. A run that stays in
    /// flight with no task to carry it is refused with the reason, and so is
    /// one whose log cannot be read. A child's run is left to its parent.
    pub(crate) async fn resume_session(
        self: &Arc<Self>,
        session: &SessionId,
    ) -> Refused<SessionState> {
        let child = self.stored(session)?.snapshot.parent.is_some();
        // The state of a log that cannot be read is an error. The restore
        // still has to look at that log, and marks the session failed.
        let state = self.state(session);
        if child {
            return state;
        }
        if let Err(refused) = self.resume_one(session).await {
            let stored = self.stored(session)?;
            if stored.in_flight || stored.status == SessionStatus::Failed {
                return Err(ProtocolError {
                    message: format!(
                        "The run in flight of {session} was not resumed: {}",
                        refused.message
                    ),
                    ..refused
                });
            }
        }
        state
    }

    async fn resume_one(self: &Arc<Self>, session: &SessionId) -> Refused<()> {
        let slot = self.slot(session);
        let _lifecycle = slot.lifecycle.lock().await;
        // A request may have taken the run up, or ended it, first.
        if *slot.running.borrow() || !self.stored(session)?.in_flight {
            return Ok(());
        }
        self.opened(session).await?;
        self.go_on(session, &slot).await
    }

    /// Takes up the run in flight of a session that was just restored, or
    /// ends it, as the configuration says (RUN-25). A session whose provider
    /// could not be reached when the process started is restored by the
    /// next request that names it. The caller holds the session's lifecycle
    /// lock.
    async fn go_on(self: &Arc<Self>, session: &SessionId, slot: &Arc<Slot>) -> Refused<()> {
        if *slot.running.borrow() || self.harness.view(session).is_none() {
            return Ok(());
        }
        match self.interrupted {
            InterruptedRuns::Resume => self.carry(session, slot),
            InterruptedRuns::Fail => {
                self.harness.interrupt(session).await.map_err(refusal)?;
                self.drop_when_idle(session, slot);
            }
        }
        Ok(())
    }

    /// Whether a run in flight of a session above `session` goes on, and so
    /// takes this one up again.
    fn resumed_by_parent(&self, session: &SessionId) -> Refused<bool> {
        let mut stored = self.stored(session)?;
        while let Some(parent) = stored.snapshot.parent.clone() {
            stored = self.stored(&parent.session)?;
            if !stored.in_flight || stored.status != SessionStatus::Open {
                return Ok(false);
            }
        }
        Ok(true)
    }

    async fn end_orphan(&self, session: &SessionId) {
        let ended = async {
            // The startup listing can predate the worker ending this tree.
            if !self.stored(session)?.in_flight {
                return Ok(());
            }
            self.opened(session).await?;
            let ended = self.harness.interrupt(session).await.map_err(refusal);
            self.harness.forget(session).await;
            ended.map(|_| ())
        };
        if let Err(refused) = ended.await {
            eprintln!(
                "cf-harness: the child run in flight of {session} was not ended: {}",
                refused.message
            );
        }
    }

    //
    // The methods
    //

    /// The session that started `session` as a child, where one did.
    pub(crate) fn parent(&self, session: &SessionId) -> Refused<Option<SessionId>> {
        self.store.parent(session).map_err(|error| match error {
            StoreError::UnknownSession(_) | StoreError::InvalidSessionId(_) => no_session(),
            error => store_failed(error),
        })
    }

    /// Only the worker may drive a request session, after checking the
    /// engine's current claim. This also applies to standalone `run`.
    pub(crate) fn worker_session(&self, session: &SessionId) -> Refused<bool> {
        Ok(self
            .stored(session)?
            .snapshot
            .idempotency_key
            .as_ref()
            .is_some_and(crate::worker::reserved))
    }

    pub(crate) fn request_in_flight(&self, key: &harness_records::IdempotencyKey) -> Refused<bool> {
        let Some(session) = self.session_of_key(key)? else {
            return Ok(false);
        };
        Ok(self.stored(&session)?.in_flight)
    }

    pub(crate) fn active_lease(&self, session: &SessionId) -> Option<Arc<Lease>> {
        let slots = lock(&self.sessions);
        lock(&slots.get(session)?.lease).upgrade()
    }

    /// Ends a request that was in flight at shutdown without opening any
    /// provider. Completed jobs can appear in every subscription baseline.
    pub(crate) async fn supersede_stored(&self, session: &SessionId) -> Refused<()> {
        let slot = self.slot(session);
        let _lifecycle = slot.lifecycle.lock().await;
        if *slot.running.borrow() {
            if let Some(lease) = lock(&slot.lease).upgrade() {
                lease.signal.supersede();
            }
        } else if self.stored(session)?.in_flight {
            for id in self.stored_tree(session)?.iter().rev() {
                self.harness.supersede_stored(id).await.map_err(refusal)?;
            }
            eprintln!("cf-harness: the stored run of {session} was superseded.");
        }
        Ok(())
    }

    /// Cancels the run of a request that its requester canceled, waits for
    /// the run's terminal state, and closes the session. `ours` says whether
    /// no other worker has claimed the request since this one. Then a run in
    /// flight at shutdown is restored to ask its providers about the calls it
    /// had sent (AGENT-18). A run that is not ours, or that cannot be
    /// restored, ends without opening any provider (RUN-27).
    pub(crate) async fn cancel_request(
        self: &Arc<Self>,
        session: &SessionId,
        ours: bool,
    ) -> Refused<()> {
        let slot = self.slot(session);
        {
            let _lifecycle = slot.lifecycle.lock().await;
            if !*slot.running.borrow()
                && self.harness.view(session).is_none()
                && self.stored(session)?.in_flight
            {
                // The stored request makes the run end as canceled even
                // where the restore is refused.
                self.harness
                    .request_stored_cancel(session)
                    .await
                    .map_err(refusal)?;
                let restored = ours
                    && match self.opened(session).await {
                        Ok(()) => true,
                        Err(refused) => {
                            eprintln!(
                                "cf-harness: the canceled run of {session} was not restored, \
                                 so no provider was asked about its calls: {}",
                                refused.message
                            );
                            false
                        }
                    };
                if !restored {
                    for id in self.stored_tree(session)?.iter().rev() {
                        self.harness.cancel_stored(id).await.map_err(refusal)?;
                    }
                }
            }
        }
        self.close(session).await?;
        eprintln!("cf-harness: the run of {session} was canceled by its requester.");
        Ok(())
    }

    /// A session and its descendants, each after its parent. Ending them in
    /// reverse leaves each remaining child with a parent in flight after a
    /// crash, so startup never mistakes it for an orphan.
    fn stored_tree(&self, session: &SessionId) -> Refused<Vec<SessionId>> {
        let mut tree = vec![session.clone()];
        let mut index = 0;
        while index < tree.len() {
            tree.extend(self.store.children(&tree[index]).map_err(store_failed)?);
            index += 1;
        }
        Ok(tree)
    }

    pub(crate) fn profile(&self, name: &ProfileName) -> Option<&Profile> {
        self.profiles.0.get(name)
    }

    /// The session that was opened with `key`.
    pub(crate) fn session_of_key(
        &self,
        key: &harness_records::IdempotencyKey,
    ) -> Refused<Option<SessionId>> {
        self.store.session_by_key(key).map_err(store_failed)
    }

    /// Refuses a session that would use a stored model credential of an owner
    /// the connection's entry does not list (RUN-26). A child uses its
    /// parent's owner at the gateway of its own profile, so the profiles a
    /// session may delegate to are checked with it.
    fn check_owner(
        &self,
        grant: &Grant,
        params: &SessionOpenParams,
        profile: &Profile,
    ) -> Refused<()> {
        let admitted = |owner: &str| {
            grant.any_owner || grant.credential_owners.iter().any(|listed| listed == owner)
        };
        let refused = |message: &str| Err(configuration_at("credential_owner", message));
        let stated = params.credential_owner.as_deref();
        if stated.is_some_and(|owner| !admitted(owner)) {
            return refused(
                "The configuration does not let this connection use the credentials of that \
                 owner.",
            );
        }
        let mut checked: Vec<(&ProfileName, String)> = Vec::new();
        let mut next: Vec<(&Profile, Option<String>)> = vec![(profile, stated.map(str::to_owned))];
        while let Some((profile, owner)) = next.pop() {
            let gateway = profile.model.gateway.as_str();
            let Some((owner, stored)) = self.gateways.credential_owner(gateway, owner.as_deref())
            else {
                // The gateway is selected next, and refuses the session.
                continue;
            };
            if stored && !admitted(&owner) {
                return refused(
                    "The session would use a stored credential whose owner the configuration \
                     does not let this connection use.",
                );
            }
            for name in &profile.child_profiles {
                let child = params
                    .child_profiles
                    .get(name)
                    .or_else(|| self.profiles.0.get(name));
                let with = (name, owner.clone());
                if let Some(child) = child
                    && !checked.contains(&with)
                {
                    checked.push(with);
                    next.push((child, Some(owner.clone())));
                }
            }
        }
        Ok(())
    }

    /// The request to the loop that opens a session as `params` state, with
    /// the identifier `session`, after the checks that are the connection's:
    /// whether it may send a profile, and that each name it states is one
    /// the configuration holds (RUN-13, RUN-14).
    pub(crate) fn request(
        &self,
        grant: &Grant,
        session: SessionId,
        mut params: SessionOpenParams,
    ) -> Refused<OpenRequest> {
        let sends =
            matches!(params.profile, ProfileChoice::Inline(_)) || !params.child_profiles.is_empty();
        if sends && !grant.inline_profiles {
            return Err(ProtocolError {
                class: Class::authority(),
                message: "The configuration does not let this connection send a profile.".into(),
                field: Some("profile".into()),
                boundary: Some(Boundary::Configuration),
            });
        }
        if let ProfileChoice::Inline(profile) = &mut params.profile {
            order_providers(profile);
        }
        for profile in params.child_profiles.values_mut() {
            order_providers(profile);
        }
        let profile = match &params.profile {
            ProfileChoice::Inline(profile) => profile,
            ProfileChoice::Name(name) => self.profiles.0.get(name).ok_or_else(|| {
                configuration_at(
                    "profile",
                    "The configuration holds no profile of that name.",
                )
            })?,
        };
        self.check_owner(grant, &params, profile)?;
        let workspace = workspace(&profile.mounts, &profile.working_directory);
        let supplied = params
            .attribution
            .map(|supplied| *supplied)
            .unwrap_or_default();
        let field = |value: Option<AttributionValue>| {
            value.map(|value| AttributionField {
                value,
                source: AttributionSource::Caller,
            })
        };
        let attribution = Attribution {
            invoker: field(supplied.invoker),
            // Where the caller names no group for the session's requests,
            // the session is the group (AGENT-24).
            session: field(supplied.session).or_else(|| {
                Some(AttributionField {
                    value: AttributionValue::new(session.as_str()).ok()?,
                    source: AttributionSource::Harness,
                })
            }),
            principal: field(supplied.principal),
            command: field(supplied.command),
            ci: field(supplied.ci),
            dispatch: field(supplied.dispatch),
            agent: field(supplied.agent),
            service: field(supplied.service),
        };
        if params.prompt_confidentiality.is_some() && !grant.inline_profiles {
            return Err(caller(
                Class::authority(),
                "This connection cannot declare a prompt label.",
            ));
        }
        Ok(OpenRequest {
            prompt_confidentiality: params.prompt_confidentiality,
            session,
            profile: params.profile,
            idempotency_key: params.idempotency_key,
            credential_owner: params.credential_owner,
            attribution,
            hops: 0,
            caller: params.caller,
            workspace,
            salt: None,
            child_profiles: params.child_profiles,
        })
    }

    /// A new session's identifier.
    pub(crate) fn mint() -> Refused<SessionId> {
        private::random_hexadecimal::<12>()
            .map(|random| SessionId(format!("ses-{random}")))
            .map_err(host_failed)
    }

    /// Opens a session, or returns the one its idempotency key opened
    /// before (RUN-4). `hops` is the count of the request that the session is
    /// for (VIEW-70), or zero.
    pub(crate) async fn open_session(
        self: &Arc<Self>,
        grant: &Grant,
        params: SessionOpenParams,
        hops: u32,
    ) -> Refused<SessionId> {
        let mut request = self.request(grant, Self::mint()?, params)?;
        request.hops = hops;
        let session = request.session.clone();
        let sent = Sent {
            profile: match &request.profile {
                ProfileChoice::Inline(profile) => Some((**profile).clone()),
                ProfileChoice::Name(_) => None,
            },
            child_profiles: request.child_profiles.clone(),
        };
        let slot = self.slot(&session);
        let _lifecycle = slot.lifecycle.lock().await;
        // What the caller sent is kept before the session is stored, so no
        // stored session is without it.
        if sent != Sent::default() {
            self.sent.keep(&session, &sent).map_err(host_failed)?;
        }
        let opened = self.harness.open(request).await;
        match opened {
            Ok(opened) if !opened.existing => {
                self.drop_when_idle(&session, &slot);
                Ok(opened.session)
            }
            other => {
                self.sent.remove(&session);
                lock(&self.sessions).remove(&session);
                other.map(|opened| opened.session).map_err(refusal)
            }
        }
    }

    /// The observations that bound a live progress update.
    pub(crate) fn request_conversation(
        &self,
        session: &SessionId,
    ) -> Option<harness_records::Label> {
        self.harness.conversation(session)
    }

    /// A session's state (RUN-7, RUN-10).
    pub(crate) fn state(&self, session: &SessionId) -> Refused<SessionState> {
        let stored = self.stored(session)?;
        let run = self.run_state(&stored)?;
        let snapshot = stored.snapshot;
        Ok(SessionState {
            session: stored.id,
            status: stored.status,
            opened: snapshot.opened,
            profile: snapshot.profile_name,
            ceiling: snapshot.profile.ceiling,
            mode: snapshot.profile.enforcement,
            reduced_assurance: snapshot.reduced_assurance,
            caller: snapshot.caller,
            parent: snapshot.parent,
            run,
            next_position: stored.next_position,
        })
    }

    /// The run in flight or, with none, the session's last run.
    fn run_state(&self, stored: &StoredSession) -> Refused<Option<RunState>> {
        let (Some(turn), Some(run)) = (&stored.turn, &stored.run) else {
            return Ok(None);
        };
        // The log of a session that has failed cannot be read (RUN-25), so
        // nothing is said of its last run.
        if stored.status == SessionStatus::Failed {
            return Ok(None);
        }
        let started = self
            .store
            .events(&stored.id, stored.run_from, 1)
            .map_err(store_failed)?;
        let parts = match started.first().map(|event| &event.body) {
            Some(EventBody::TurnStarted(started)) => {
                started.parts.iter().map(SentPart::from).collect()
            }
            _ => Vec::new(),
        };
        let view = self
            .harness
            .view(&stored.id)
            .filter(|view| stored.in_flight && view.run == *run);
        let (status, calls) = match view {
            Some(RunView { status, calls, .. }) => (status, calls),
            // A run that this process has not taken up.
            None if stored.in_flight => (RunStatus::Running, Vec::new()),
            None => (self.terminal(stored)?, Vec::new()),
        };
        Ok(Some(RunState {
            turn: turn.clone(),
            run: run.clone(),
            status,
            parts,
            calls,
        }))
    }

    /// The terminal status of the session's last run, which its terminal
    /// event states. Few events follow that one, so the log is read from its
    /// end.
    fn terminal(&self, stored: &StoredSession) -> Refused<RunStatus> {
        let mut end = stored.next_position;
        while end > stored.run_from {
            let from = end.saturating_sub(PAGE).max(stored.run_from);
            let page = self
                .store
                .events(&stored.id, from, end - from)
                .map_err(store_failed)?;
            for event in page.iter().rev() {
                match event.body {
                    EventBody::RunCompleted(_) => return Ok(RunStatus::Completed),
                    EventBody::RunFailed(_) => return Ok(RunStatus::Failed),
                    EventBody::RunCancelled(_) => return Ok(RunStatus::Cancelled),
                    _ => {}
                }
            }
            end = from;
        }
        Err(store_failed(StoreError::Corrupt {
            session: stored.id.clone(),
            what: "a run with no terminal event is not in flight".into(),
        }))
    }

    /// The sessions in `own` with their children, at any depth, or every
    /// session where `own` is absent.
    pub(crate) fn list(&self, own: Option<HashSet<SessionId>>) -> Refused<Vec<SessionSummary>> {
        let mut summaries = Vec::new();
        let mut seen = own;
        for listed in self.store.sessions().map_err(store_failed)? {
            // A child is stored after its parent.
            if let Some(seen) = &mut seen {
                if listed.parent.is_some_and(|parent| seen.contains(&parent)) {
                    seen.insert(listed.id.clone());
                } else if !seen.contains(&listed.id) {
                    continue;
                }
            }
            let profile = match self.store.profile_name(&listed.id) {
                Ok(profile) => profile,
                // It was removed in the meantime.
                Err(StoreError::UnknownSession(_)) => continue,
                Err(error) => return Err(store_failed(error)),
            };
            summaries.push(SessionSummary {
                profile,
                session: listed.id,
                status: listed.status,
                opened: listed.opened,
                run: listed.run,
            });
        }
        Ok(summaries)
    }

    /// Closes a session: cancels its run in flight, waits for the run's
    /// terminal state, and records the close (RUN-7).
    pub(crate) async fn close(self: &Arc<Self>, session: &SessionId) -> Refused<SessionState> {
        let slot = self.slot(session);
        let _lifecycle = slot.lifecycle.lock().await;
        self.used(session, &slot);
        let stored = self.stored(session)?;
        if stored.status == SessionStatus::Closed {
            return self.state(session);
        }
        if !stored.in_flight
            && stored.run.is_some()
            && stored
                .snapshot
                .idempotency_key
                .as_ref()
                .is_some_and(crate::worker::reserved)
            && self.harness.conversation(session).is_none()
        {
            self.harness.close_stored(session).await.map_err(refusal)?;
            return self.state(session);
        }
        self.opened(session).await?;
        let no_run = Class::from(LoopClass::Ended);
        match self.harness.cancel(session).await {
            Ok(()) => {}
            // No run is in flight, or the run ended first.
            Err(failure) if failure.class == no_run => {}
            Err(failure) => return Err(refusal(failure)),
        }
        self.take_up(session, &slot);
        Self::run_ended(&slot).await;
        self.harness.close(session).await.map_err(refusal)?;
        self.sent.remove(session);
        let closed = self.state(session)?;
        if let Some(policy) = &self.retention {
            if policy.age_ms == 0 {
                // A local run stops all background tasks on return.
                self.expire_locked(session).await.map_err(host_failed)?;
            } else {
                self.expire_after(session.clone(), policy.age_ms);
            }
        }
        Ok(closed)
    }

    /// Stores the images that prompt parts carry as files of the session,
    /// each after its test against the profile's bounds (AGENT-48,
    /// AGENT-50).
    async fn store_images(&self, session: &SessionId, parts: &[PromptPart]) -> Refused<()> {
        if parts.iter().all(|part| part.data.is_none()) {
            return Ok(());
        }
        let invalid = |message: &str| caller(Class::invalid(), message);
        let bounds = self.stored(session)?.snapshot.profile.attachments;
        for part in parts {
            let Some(data) = &part.data else { continue };
            let Some(image) = part.content.as_image() else {
                return Err(invalid(
                    "A prompt part that is text carries an image's bytes.",
                ));
            };
            let allowed = bounds.as_ref().is_some_and(|bounds| {
                bounds.media_types.contains(&image.media_type) && image.bytes <= bounds.max_bytes
            });
            if !allowed {
                return Err(invalid(
                    "An image of the prompt has a type or a size outside the profile's bounds.",
                ));
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(&data.0)
                .map_err(|_| invalid("The bytes of an image of the prompt are not base64."))?;
            if bytes.len() as u64 != image.bytes || Digest::of(&bytes) != image.digest {
                return Err(invalid(
                    "The bytes of an image of the prompt are not those its part names.",
                ));
            }
            self.store
                .put_file(session, bytes, Some(image.media_type.clone()))
                .await
                .map_err(store_failed)?;
        }
        Ok(())
    }

    pub(crate) fn check_prompt(
        &self,
        session: &SessionId,
        declared: &Option<harness_records::Confidentiality>,
    ) -> Refused<()> {
        let stored = self.stored(session)?;
        // A named deployment profile declares its fixed label for every
        // turn. A submitter's declaration must instead accompany each turn.
        if declared.is_none()
            && !stored.snapshot.prompt_from_request
            && stored.snapshot.profile_name.is_some()
        {
            return Ok(());
        }
        if !harness_loop::same_prompt(&stored.snapshot.profile.prompt_confidentiality, declared) {
            return Err(configuration_at(
                "prompt_confidentiality",
                "prompt_label_mismatch: the declaration differs from the session's.",
            ));
        }
        Ok(())
    }

    /// A process reports what was typed. The delegation of the session
    /// supplies the subject, including on a resumed turn.
    fn bind_commands(
        &self,
        grant: &Grant,
        session: &SessionId,
        parts: &mut [PromptPart],
    ) -> Refused<()> {
        if !grant.captures {
            return Ok(());
        }
        let mut commands = parts
            .iter_mut()
            .filter(|part| part.role == PromptRole::DirectCommand && part.evidence.is_some())
            .peekable();
        if commands.peek().is_none() {
            return Ok(());
        }
        let issuers = self.harness.delegation_issuers(session).map_err(refusal)?;
        for part in commands {
            if let Some(evidence) = &mut part.evidence {
                #[cfg(feature = "faults")]
                if self.surfaces.invents_capture && evidence.capture().is_none() {
                    evidence.influence.0.event_id = Some("invented".into());
                }
                match issuers.as_slice() {
                    [] => evidence.influence.0.subject = surfaces::LOCAL.into(),
                    [issuer] => evidence.influence.0.subject.clone_from(issuer),
                    _ => part.evidence = None,
                }
            }
        }
        Ok(())
    }

    /// Starts a turn, and carries its run in a task of its own (RUN-3).
    pub(crate) async fn start_turn(
        self: &Arc<Self>,
        grant: &Grant,
        params: TurnStartParams,
    ) -> Refused<TurnResult> {
        self.start_with(grant, params, None).await
    }

    pub(crate) fn request_handle(
        &self,
        session: &SessionId,
        name: &str,
        referent: harness_records::Referent,
    ) -> Result<harness_records::Handle, StoreError> {
        self.harness.request_handle(session, name, referent)
    }

    pub(crate) async fn start_with(
        self: &Arc<Self>,
        grant: &Grant,
        params: TurnStartParams,
        lease: Option<Arc<Lease>>,
    ) -> Refused<TurnResult> {
        self.check_prompt(&params.session, &params.prompt_confidentiality)?;
        let TurnStartParams {
            prompt_confidentiality: _,
            session,
            mut parts,
            idempotency_key,
        } = params;
        let slot = self.slot(&session);
        let _lifecycle = slot.lifecycle.lock().await;
        self.used(&session, &slot);
        let in_flight = self.stored(&session)?.in_flight;
        if !in_flight {
            // A follower sees the durable end before the driver has handed
            // off the provider failure.
            Self::run_ended(&slot).await;
            self.forget_failed(&session, &slot).await;
        }
        self.opened(&session).await?;
        if let Some(lease) = &lease
            && !*slot.running.borrow()
        {
            *lock(&slot.lease) = Arc::downgrade(lease);
            self.harness.adopt(&session, lease.signal.clone());
        }
        self.go_on(&session, &slot).await?;
        if in_flight {
            // A running driver can clear the loop's flight before start_with
            // checks it. Only a retry may pass while that driver still owns
            // the providers.
            if *slot.running.borrow() {
                if let Some(key) = &idempotency_key
                    && let Some((turn, run)) = self
                        .store
                        .turn_by_key(&session, key)
                        .map_err(store_failed)?
                {
                    return Ok(TurnResult { turn, run });
                }
                return Err(caller(
                    LoopClass::Busy.into(),
                    "The session's run is in flight, and its turns are serial.",
                ));
            }
            // The run ended while this request was opening or resuming it.
            if self.forget_failed(&session, &slot).await {
                self.opened(&session).await?;
            }
        }
        // A worker has verified the press against its own delegation.
        if lease.is_none() {
            self.bind_commands(grant, &session, &mut parts)?;
        }
        self.store_images(&session, &parts).await?;
        let _held = grant.captures.then(|| self.surfaces.hold(&session, &parts));
        let started = self
            .harness
            .start_with(
                &session,
                TurnStart {
                    parts,
                    idempotency_key,
                    default_label: grant.default_label.clone(),
                },
                lease.map(|lease| lease.signal.clone()).unwrap_or_default(),
            )
            .await
            .map_err(refusal)?;
        if !started.existing {
            self.carry(&session, &slot);
        }
        Ok(TurnResult {
            turn: started.turn,
            run: started.run,
        })
    }

    /// The turn and the run in flight of a session, for the result of a
    /// method that acts on them.
    fn in_flight(&self, session: &SessionId) -> Refused<(TurnId, RunId)> {
        self.harness
            .view(session)
            .map(|view| (view.turn, view.run))
            .ok_or_else(|| caller(LoopClass::Ended.into(), "The session has no run in flight."))
    }

    /// Adds prompt parts to the run in flight (RUN-7).
    pub(crate) async fn message(
        self: &Arc<Self>,
        grant: &Grant,
        params: TurnMessageParams,
    ) -> Refused<TurnResult> {
        self.check_prompt(&params.session, &params.prompt_confidentiality)?;
        let TurnMessageParams {
            session, mut parts, ..
        } = params;
        let slot = self.slot(&session);
        let _lifecycle = slot.lifecycle.lock().await;
        self.used(&session, &slot);
        self.opened(&session).await?;
        self.go_on(&session, &slot).await?;
        let (turn, run) = self.in_flight(&session)?;
        self.bind_commands(grant, &session, &mut parts)?;
        self.store_images(&session, &parts).await?;
        let _held = grant.captures.then(|| self.surfaces.hold(&session, &parts));
        self.harness
            .message(&session, parts, &grant.default_label)
            .await
            .map_err(refusal)?;
        Ok(TurnResult { turn, run })
    }

    /// Cancels the run in flight. The request is durable when this returns
    /// (AGENT-18).
    pub(crate) async fn cancel(self: &Arc<Self>, session: &SessionId) -> Refused<TurnResult> {
        let slot = self.slot(session);
        let _lifecycle = slot.lifecycle.lock().await;
        self.used(session, &slot);
        self.opened(session).await?;
        let (turn, run) = self.in_flight(session)?;
        #[cfg(feature = "faults")]
        if self.injected.process_left {
            let _ = std::process::Command::new("sleep").arg("600").spawn();
        }
        self.harness.cancel(session).await.map_err(refusal)?;
        self.take_up(session, &slot);
        Ok(TurnResult { turn, run })
    }

    /// Checks a position a caller states.
    pub(crate) fn position(from: u64) -> Refused<u64> {
        if from > LAST_POSITION {
            return Err(caller(
                Class::invalid(),
                "The position is past the last one an event can have.",
            ));
        }
        Ok(from)
    }

    /// A session's events from a position (RUN-8). The response ends early
    /// where it grows past its bound, and states where the next one starts.
    pub(crate) fn read_events(
        &self,
        session: &SessionId,
        from: u64,
        limit: Option<u64>,
        ceiling: Option<&Label>,
    ) -> Refused<EventsReadResult> {
        let mut next = Self::position(from)?;
        let mut left = limit.unwrap_or(u64::MAX);
        let mut events = Vec::new();
        let mut bytes = 0;
        while left > 0 && bytes < READ_BYTES {
            let page = self.page(session, next, left.min(PAGE))?;
            let ended = (page.len() as u64) < left.min(PAGE);
            for event in page {
                let event = sent(&event, ceiling);
                bytes += serde_json::to_string(&event).map_or(0, |text| text.len());
                events.push(event);
                next += 1;
                left -= 1;
                if bytes >= READ_BYTES {
                    break;
                }
            }
            if ended {
                break;
            }
        }
        Ok(EventsReadResult { events, next })
    }

    /// At most `limit` durable events from `from`.
    pub(crate) fn page(&self, session: &SessionId, from: u64, limit: u64) -> Refused<Vec<Event>> {
        self.store
            .events(session, from, limit)
            .map_err(store_failed)
    }

    /// What a follow of `session` reads: the position after its last durable
    /// event, as it changes, and the notices of its runs.
    pub(crate) fn followed(
        &self,
        session: &SessionId,
    ) -> Refused<(watch::Receiver<u64>, Listening)> {
        let durable = self.store.durable(session).map_err(store_failed)?;
        Ok((durable, self.hub.listen(session)))
    }

    /// Whether a caller whose own ceiling is `ceiling` is sent the notices
    /// of `session`. A notice carries no label and is at the session's
    /// ceiling, so a caller with a lower one is sent none (RUN-10).
    pub(crate) fn sends_notices(
        &self,
        session: &SessionId,
        ceiling: Option<&Label>,
    ) -> Refused<bool> {
        let Some(ceiling) = ceiling else {
            return Ok(true);
        };
        Ok(cleared(
            &self.stored(session)?.snapshot.profile.ceiling,
            ceiling,
        ))
    }

    /// Writes a session's records under one of the directories the
    /// connection may export to (RUN-18).
    pub(crate) fn export(
        &self,
        grant: &Grant,
        session: &SessionId,
        directory: &str,
    ) -> Refused<ExportResult> {
        let (root, below) = exportable(&grant.export_roots, Path::new(directory))?;
        self.stored(session)?;
        let files = crate::export::write_below(&self.store, session, &root, &below)
            .map_err(|problem| export_failed(&problem))?;
        Ok(ExportResult {
            directory: root.join(below).to_string_lossy().into_owned(),
            files,
        })
    }
}

fn export_failed(problem: &str) -> ProtocolError {
    eprintln!("cf-harness: an export failed: {problem}");
    ProtocolError {
        class: Class::fault(),
        message: "The session could not be exported to that directory.".into(),
        field: Some("directory".into()),
        boundary: Some(Boundary::Store),
    }
}

/// The one of `roots` that `directory` is below, once every link above it is
/// resolved, and its path from there, so that an export writes nothing
/// outside them (AH-ART-3). The export follows no link on that path, so one
/// that is put there after this check leads it nowhere.
fn exportable(roots: &[PathBuf], directory: &Path) -> Refused<(PathBuf, PathBuf)> {
    let refused = || ProtocolError {
        class: Class::authority(),
        message: "The connection may not write to that directory.".into(),
        field: Some("directory".into()),
        boundary: Some(Boundary::Configuration),
    };
    let plain = directory.is_absolute()
        && !directory
            .components()
            .any(|component| component == Component::ParentDir);
    let (Some(parent), Some(name)) = (directory.parent(), directory.file_name()) else {
        return Err(refused());
    };
    if !plain {
        return Err(refused());
    }
    // The directory itself is made by the export. The one that holds it
    // exists, and is resolved.
    let resolved = parent.canonicalize().map_err(|_| refused())?.join(name);
    roots
        .iter()
        .filter_map(|root| root.canonicalize().ok())
        .find_map(|root| {
            let below = resolved.strip_prefix(&root).ok()?.to_owned();
            (!below.as_os_str().is_empty()).then_some((root, below))
        })
        .ok_or_else(refused)
}

/// The model gateways of `home`'s configuration.
pub(crate) fn gateways(
    home: &Home,
    configuration: &Configuration,
) -> Result<ModelGateways, String> {
    ModelGateways::new(
        &harness_model::Configuration {
            gateways: configuration.gateways.clone(),
        },
        CredentialFile::new(home.credentials_file()),
        Arc::new(ProcessEnvironment),
    )
    .map_err(|fault| match fault.detail {
        Some(detail) => format!("{} {detail}", fault.message),
        None => fault.message,
    })
}

#[cfg(test)]
mod tests {
    use harness_kit::temp::TempDir;
    use serde_json::json;

    use super::*;
    use harness_records::Mount;

    fn mount(source: &str, target: &str) -> Mount {
        Mount {
            source: source.into(),
            target: target.into(),
            writable: false,
            label: None,
        }
    }

    #[test]
    fn a_service_failure_keeps_the_private_detail_out_of_the_reply() {
        for failure in [
            store_failed(StoreError::Failed("private detail".into())),
            host_failed("private detail".into()),
        ] {
            assert_eq!(failure.boundary, Some(Boundary::Store));
            assert!(
                !serde_json::to_string(&failure)
                    .unwrap()
                    .contains("private detail")
            );
        }
    }

    #[test]
    fn a_working_directory_resolves_in_the_innermost_mount_that_holds_it() {
        let mounts = [
            mount("/host/all", "/"),
            mount("/host/work/", "/workspace"),
            mount("/host/deep", "/workspace/deep"),
        ];
        assert_eq!(workspace(&mounts, "/workspace"), "/host/work");
        assert_eq!(workspace(&mounts, "/workspace/a"), "/host/work/a");
        assert_eq!(workspace(&mounts, "/workspace/deep/b"), "/host/deep/b");
        assert_eq!(workspace(&mounts, "/workspaces"), "/host/all/workspaces");
        assert_eq!(workspace(&[], "/elsewhere"), "/elsewhere");
    }

    #[test]
    fn an_export_is_written_below_a_root_the_connection_has_and_nowhere_else() {
        let directory = TempDir::new("roots").unwrap();
        let root = directory.path().join("exports");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(directory.path().join("other")).unwrap();
        std::os::unix::fs::symlink(directory.path().join("other"), root.join("link")).unwrap();
        let roots = [root.clone()];

        assert_eq!(
            exportable(&roots, &root.join("one")).unwrap(),
            (root.canonicalize().unwrap(), PathBuf::from("one"))
        );
        for refused in [
            root.clone(),
            root.join("../other/one"),
            root.join("link/one"),
            root.join("missing/one"),
            directory.path().join("one"),
            PathBuf::from("one"),
            PathBuf::from("/"),
        ] {
            let error = exportable(&roots, &refused).unwrap_err();
            assert_eq!(error.class, Class::authority(), "{}", refused.display());
        }
        assert!(exportable(&[], &root.join("one")).is_err());
    }

    #[test]
    fn run_10_an_event_above_a_callers_ceiling_is_sent_without_its_content() {
        let user = json!({ "confidentiality": [[{ "user": "ada" }]], "integrity": [] });
        let public = json!({ "confidentiality": [], "integrity": [] });
        let event =
            |label: Option<&serde_json::Value>, conversation: &serde_json::Value| -> Event {
                let mut labels = json!({ "conversation": conversation });
                if let Some(label) = label {
                    labels["event"] = label.clone();
                }
                serde_json::from_value(json!({
                    "schema": { "name": "Event", "revision": 2 }, "id": "e", "session": "s",
                    "position": 3, "time": 1, "kind": "status-changed",
                "body": { "status": { "status": "running" } },
                    "labels": labels,
                }))
                .unwrap()
            };
        let withheld = |event: &Event, ceiling: Option<&Label>| {
            matches!(sent(event, ceiling), SentEvent::Withheld(_))
        };
        let ceiling = Label::default();
        // The event's own label decides where it has one, and the
        // conversation's where it has none.
        assert!(withheld(&event(Some(&user), &public), Some(&ceiling)));
        assert!(!withheld(&event(Some(&public), &user), Some(&ceiling)));
        assert!(withheld(&event(None, &user), Some(&ceiling)));
        assert!(!withheld(&event(None, &public), Some(&ceiling)));
        assert!(!withheld(&event(Some(&user), &user), None));
    }
}
