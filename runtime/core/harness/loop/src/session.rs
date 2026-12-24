//! Sessions: opening one, restoring one from the store, starting a turn in
//! one, and closing one (AGENT-6, AGENT-7, AGENT-49, RUN-3 to RUN-5).

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};

use harness_records::{
    Attribution, CallInFlight, CallerRecord, CancelRequested, Check, Class, Decision,
    DecisionBasis, DescribedTool, Digest, EnforcementMode, Event, EventBody, EventLabels, Failure,
    IdempotencyKey, Label, LabelRole, Listed, LoopClass, LoopTool, MaskedWords, MessageSource,
    ModelSnapshot, NetworkPosture, ParentRef, PartContent, Profile, ProfileChoice, ProfileName,
    ProfileOwed, PromptEvidence, PromptPart, PromptRole, ProviderName, ProviderSnapshot,
    ProviderState, RecordedPart, RecordedPartRaw, ReducedAssurance, RunId, RunStatus, SecretDigest,
    SecretValue, SessionClosed, SessionId, SessionOpened, SessionStatus, Snapshot, SnapshotProfile,
    Stamp, Subject, TerminalReport, ToolDescriptor, ToolEffect, TrustKind, TurnId, TurnMessage,
    TurnStarted, Verdict, cards, run::ComparedLabel,
};
use harness_store::{Created, NewEvent, NewSession, StoreError, StoredSession, digest};

use crate::{
    config::Setup,
    failure::{self, caller, configuration, configuration_at},
    gateway::{
        Gateway, GatewayFailure, ModelRequest, ModelResponse, ModelSupport, OfferedTool, Parts,
    },
    labels,
    provider::{Command, Opening, Provider},
    run::{Grant, Run},
    schema_check,
    signal::{BoxFuture, Canceled},
};

/// Locks `mutex`. A thread that panicked while it held the lock left the
/// data as its last complete statement wrote it, so the lock is taken again.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether a mode refuses what its checks find (AGENT-33).
pub(crate) fn enforcing(mode: EnforcementMode) -> bool {
    matches!(
        mode,
        EnforcementMode::EnforceExplicit | EnforcementMode::EnforceStrict
    )
}

/// A request to open a session.
#[derive(Clone, Debug)]
pub struct OpenRequest {
    /// The host's declaration for a profile with no fixed prompt label.
    pub prompt_confidentiality: Option<harness_records::Confidentiality>,
    /// The identifier the session takes. The caller of the loop makes it,
    /// and one that would name a path is refused (AGENT-52).
    pub session: SessionId,
    /// The profile, or the name of one of the configuration's.
    pub profile: ProfileChoice,
    /// A key under which a second opening returns the first session
    /// (RUN-4).
    pub idempotency_key: Option<IdempotencyKey>,
    /// The owner of the credential the session's model requests use, where
    /// the configuration does not fix one (AGENT-22).
    pub credential_owner: Option<String>,
    /// The attribution the session's model requests carry (AGENT-24).
    pub attribution: Attribution,
    /// The caller's record, which the loop stores and never reads (RUN-11).
    pub caller: Option<CallerRecord>,
    /// The directory on the host that the profile's working directory
    /// resolves to.
    pub workspace: String,
    /// The salt the session's handles are derived from, where a harness
    /// that compares two runs of one scenario states it (AGENT-37).
    pub salt: Option<[u8; 32]>,
    /// The child profiles the session may start beside the configuration's,
    /// by name. A name both hold is this map's. The snapshot holds them
    /// (RUN-13).
    pub child_profiles: BTreeMap<ProfileName, Profile>,
}

/// What a session would be offered (RUN-2).
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// The profile, with the digest of each secret in the secret's place.
    pub profile: SnapshotProfile,
    /// The tools the session's model would be offered, the loop's included.
    pub tools: Vec<ToolDescriptor>,
}

/// What became of a request to open a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    /// The session.
    pub session: SessionId,
    /// Whether the session existed already, under the request's idempotency
    /// key, so that nothing was opened.
    pub existing: bool,
}

/// A turn to start.
#[derive(Clone, Debug, Default)]
pub struct TurnStart {
    /// The prompt parts.
    pub parts: Vec<PromptPart>,
    /// A key under which a second start returns the first turn (RUN-4).
    pub idempotency_key: Option<IdempotencyKey>,
    /// The label the configuration gives the connection the parts arrived
    /// on. It is joined with what the caller stated for each part, so a
    /// caller can raise a part's label and cannot lower it (RUN-26).
    pub default_label: Label,
}

/// A turn that was started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Started {
    /// The turn.
    pub turn: TurnId,
    /// The turn's run.
    pub run: RunId,
    /// Whether the turn existed already, under the idempotency key, so that
    /// nothing was started.
    pub existing: bool,
}

/// A run in flight, as `session.get` shows it (AGENT-9).
#[derive(Clone, Debug, PartialEq)]
pub struct RunView {
    /// The turn.
    pub turn: TurnId,
    /// The run.
    pub run: RunId,
    /// The run's status, which names what it waits on while it is
    /// `awaiting`.
    pub status: RunStatus,
    /// The calls in flight.
    pub calls: Vec<CallInFlight>,
}

/// Where a tool of a session comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// The provider at this place among the session's opened providers.
    Provider(usize),
    /// The loop itself (AGENT-16).
    Loop(LoopTool),
}

/// A tool of a session.
#[derive(Clone, Debug)]
pub(crate) struct Tool {
    pub(crate) descriptor: ToolDescriptor,
    pub(crate) source: Source,
    /// Whether the session's model is offered the tool. A tool whose
    /// description is above the ceiling is not (AGENT-28), nor is a changing
    /// tool with nothing to bound its change (AGENT-29), nor one whose
    /// schema the loop cannot check.
    pub(crate) offered: bool,
}

/// A provider of a session, opened.
pub(crate) struct OpenProvider {
    pub(crate) name: ProviderName,
    /// The place of the provider's entry in the profile.
    pub(crate) entry: usize,
    pub(crate) provider: Arc<dyn Provider>,
    /// The files this instance of the provider stored in the session, which
    /// its calls may read again.
    pub(crate) stored: Mutex<BTreeSet<Digest>>,
}

/// The declaration applies even when the caller supplies no parts.
struct AcceptedPrompt {
    parts: Vec<RecordedPart>,
    label: Option<Label>,
    decisions: Vec<Decision>,
    /// The digits of the card numbers of each direct command, by its
    /// capture, which the turn holds in memory alone (AGENT-59).
    cards: Vec<(String, Vec<String>)>,
}

/// The run of a session that has no terminal state.
pub(crate) struct Flight {
    pub(crate) turn: TurnId,
    pub(crate) run: RunId,
    pub(crate) canceled: Canceled,
    /// Monotonic active-clock deadline (`Clock::active_ms`) for this run's
    /// `elapsed_ms` limit, anchored at `start` or once at cross-process
    /// recovery so subsequent sleeps do not count against `elapsed_ms`.
    pub(crate) active_deadline: u64,
    /// The events of the parts that arrived for the run and that the task
    /// carrying it forward has not taken, in the order of their positions.
    /// Each is recorded before it is put here, and the lock is held from
    /// the one to the other (RUN-7).
    pub(crate) inbox: Mutex<Vec<Event>>,
    /// Notified each time parts arrive in the inbox.
    pub(crate) arrived: tokio::sync::Notify,
    pub(crate) view: Mutex<RunView>,
    /// The digits of each card number of the turn's direct commands, by
    /// the capture of the command whose words held it. The loop holds them
    /// from when it accepts the part until the turn ends, however it ends,
    /// and no record holds them (AGENT-59).
    pub(crate) cards: Mutex<BTreeMap<String, Vec<String>>>,
    /// Whether a task is carrying the run forward.
    driving: AtomicBool,
}

impl Flight {
    fn new(turn: TurnId, run: RunId, canceled: Canceled, active_deadline: u64) -> Arc<Self> {
        Arc::new(Self {
            view: Mutex::new(RunView {
                turn: turn.clone(),
                run: run.clone(),
                status: RunStatus::Created,
                calls: Vec::new(),
            }),
            turn,
            run,
            canceled,
            active_deadline,
            inbox: Mutex::new(Vec::new()),
            arrived: tokio::sync::Notify::new(),
            cards: Mutex::default(),
            driving: AtomicBool::new(false),
        })
    }
}

/// A session this process holds: what a session keeps from one turn to the
/// next, other than its context, which is read from the log when a turn
/// starts (AGENT-49).
pub(crate) struct Live {
    pub(crate) id: SessionId,
    pub(crate) snapshot: Snapshot,
    pub(crate) salt: [u8; 32],
    pub(crate) gateway: Arc<dyn Gateway>,
    pub(crate) support: ModelSupport,
    pub(crate) providers: Vec<OpenProvider>,
    pub(crate) tools: Mutex<Vec<Tool>>,
    pub(crate) conversation: Mutex<Label>,
    pub(crate) label_assumed: std::sync::atomic::AtomicBool,
    pub(crate) flight: Mutex<Option<Arc<Flight>>>,
    /// The child profiles the session was opened with, with their secrets.
    /// A restored session holds those that were given with the restore and
    /// whose digests are the snapshot's, and of the others those that hold
    /// no secret.
    pub(crate) child_profiles: BTreeMap<ProfileName, Profile>,
    /// The atoms mediators listed in the session's ceiling, which only grow
    /// (AGENT-60).
    pub(crate) listed: Mutex<BTreeSet<commonfabric_core_kernel::Atom>>,
}

impl Live {
    /// The session's ceiling: its profile's, with every atom listed in it
    /// as a clause of its own (AGENT-60).
    pub(crate) fn ceiling(&self) -> Label {
        labels::listed(&self.snapshot.profile.ceiling, lock(&self.listed).iter())
    }

    /// The label of the model service, with what the session's ceiling
    /// lists: what the session may read, its model may be shown (AGENT-60).
    pub(crate) fn service(&self) -> Label {
        labels::listed(&self.support.service, lock(&self.listed).iter())
    }

    /// Lists `atoms` in the session's ceiling (AGENT-60).
    pub(crate) fn list(&self, atoms: impl IntoIterator<Item = commonfabric_core_kernel::Atom>) {
        lock(&self.listed).extend(atoms);
    }

    /// The labels of an event the session records now, whose own label is
    /// `event`: they hold what its ceiling lists (AGENT-60).
    pub(crate) fn labels(&self, event: Option<Label>, conversation: Label) -> EventLabels {
        EventLabels {
            label_assumed: self.assumed(),
            event,
            conversation,
            listed: lock(&self.listed).iter().cloned().map(Listed).collect(),
        }
    }

    pub(crate) fn assumed(&self) -> bool {
        self.label_assumed
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub(crate) fn assume_label(&self) {
        self.label_assumed
            .store(true, std::sync::atomic::Ordering::Release);
    }

    pub(crate) fn profile(&self) -> &SnapshotProfile {
        &self.snapshot.profile
    }

    pub(crate) fn mode(&self) -> EnforcementMode {
        self.snapshot.profile.enforcement
    }

    pub(crate) fn tool(&self, name: &str) -> Option<Tool> {
        lock(&self.tools)
            .iter()
            .find(|tool| tool.offered && tool.descriptor.name.as_str() == name)
            .cloned()
    }

    /// The tools a model request offers, in the order of the snapshot.
    pub(crate) fn offered(&self) -> Vec<OfferedTool> {
        lock(&self.tools)
            .iter()
            .filter(|tool| tool.offered)
            .map(|tool| OfferedTool {
                name: tool.descriptor.name.clone(),
                description: tool.descriptor.description.clone(),
                input_schema: tool.descriptor.input_schema.clone(),
            })
            .collect()
    }

    async fn close_providers(&self) {
        for opened in &self.providers {
            opened.provider.close().await;
        }
    }
}

pub(crate) struct Shared {
    pub(crate) setup: Setup,
    sessions: Mutex<HashMap<SessionId, Arc<Live>>>,
    /// Monotonic active-clock deadlines (`Clock::active_ms`) for runs started
    /// or recovered in this process so in-process reloads and post-recovery
    /// drives remain immune to wall-clock sleep jumps.
    active_deadlines: Mutex<HashMap<RunId, u64>>,
}

/// The loop: the sessions of one process over one store.
#[derive(Clone)]
pub struct Harness {
    pub(crate) shared: Arc<Shared>,
}

/// A session that is assembled and not yet stored.
pub(crate) struct Draft {
    request: OpenRequest,
    profile_name: Option<harness_records::ProfileName>,
    digests: SnapshotProfile,
    assembled: Assembled,
    tools: Vec<Tool>,
    conversation: Label,
}

impl Draft {
    /// The descriptors of the tools the session's model would be offered.
    pub(crate) fn offered(&self) -> impl Iterator<Item = &ToolDescriptor> {
        self.tools
            .iter()
            .filter(|tool| tool.offered)
            .map(|tool| &tool.descriptor)
    }
}

/// Why a stored run ends without its session being restored.
enum Unrestored {
    /// The snapshot's named field differs.
    Differs(&'static str),
    Superseded,
    Canceled,
}

/// A session's parts before its tools are known.
struct Assembled {
    gateway: Arc<dyn Gateway>,
    support: ModelSupport,
    providers: Vec<OpenProvider>,
    /// For each entry of the profile: its provider's state, what it
    /// described, and the authority it states.
    states: Vec<(ProviderState, Vec<DescribedTool>, Option<String>)>,
}

impl Assembled {
    async fn close(&self) {
        for opened in &self.providers {
            opened.provider.close().await;
        }
    }
}

impl Harness {
    /// A loop over `setup`'s store. It holds no session until one is opened
    /// or restored.
    pub fn new(setup: Setup) -> Self {
        Self {
            shared: Arc::new(Shared {
                setup,
                sessions: Mutex::new(HashMap::new()),
                active_deadlines: Mutex::new(HashMap::new()),
            }),
        }
    }

    pub(crate) fn setup(&self) -> &Setup {
        &self.shared.setup
    }

    fn request_profile(
        &self,
        request: &OpenRequest,
    ) -> Result<(Option<harness_records::ProfileName>, Profile), Failure> {
        let setup = self.setup();
        let (profile_name, mut profile) = match &request.profile {
            ProfileChoice::Name(name) => {
                let profile = setup.profiles.profile(name).ok_or_else(|| {
                    configuration_at(
                        "profile",
                        "The configuration holds no profile of that name.",
                    )
                })?;
                (Some(name.clone()), profile)
            }
            ProfileChoice::Inline(profile) => (None, (**profile).clone()),
        };
        if let Some(label) = &request.prompt_confidentiality {
            if profile.prompt_confidentiality.is_some()
                && !labels::same_prompt(
                    &profile.prompt_confidentiality,
                    &request.prompt_confidentiality,
                )
            {
                return Err(prompt_mismatch());
            }
            profile.prompt_confidentiality = Some(label.clone());
        }
        Ok((profile_name, profile))
    }

    fn retry(
        &self,
        session: SessionId,
        prompt: &Option<harness_records::Confidentiality>,
    ) -> Result<Opened, Failure> {
        let stored = self
            .setup()
            .store
            .session(&session)
            .map_err(failure::store)?
            .ok_or_else(|| failure::corrupt("The keyed session is missing."))?;
        if !labels::same_prompt(&stored.snapshot.profile.prompt_confidentiality, prompt) {
            return Err(prompt_mismatch());
        }
        Ok(Opened {
            session,
            existing: true,
        })
    }

    /// Opens a session: selects its gateway, opens its providers, and
    /// stores its snapshot. The session is durable when this returns
    /// (AGENT-7). A configuration with no gateway or no model for the
    /// profile is refused here, before any model request (AGENT-6).
    pub async fn open(&self, request: OpenRequest) -> Result<Opened, Failure> {
        self.open_with(request, None).await
    }

    pub(crate) async fn open_with(
        &self,
        request: OpenRequest,
        parent: Option<ParentRef>,
    ) -> Result<Opened, Failure> {
        if let Some(key) = &request.idempotency_key
            && let Some(session) = self
                .setup()
                .store
                .session_by_key(key)
                .map_err(failure::store)?
        {
            let (_, profile) = self.request_profile(&request)?;
            return self.retry(session, &profile.prompt_confidentiality);
        }
        let draft = self.draft(request, parent.as_ref()).await?;
        self.commit(draft, parent).await
    }

    /// Assembles a session without storing it: resolves its profile,
    /// selects its gateway, opens its providers, and decides which tools
    /// its model is offered. A `delegate` call reads the class of the child
    /// from a draft before the gate decides whether the child starts
    /// (AGENT-55).
    pub(crate) async fn draft(
        &self,
        request: OpenRequest,
        parent: Option<&ParentRef>,
    ) -> Result<Draft, Failure> {
        let setup = self.setup();
        if !harness_store::is_session_id(request.session.as_str()) {
            return Err(configuration_at(
                "session",
                "The session's identifier is not one.",
            ));
        }
        let (profile_name, profile) = self.request_profile(&request)?;
        if let Some(refusal) = unlabeled_entry(&profile) {
            return Err(refusal);
        }
        // A profile that names a child profile wider than itself, or one
        // neither the request nor the configuration holds, is refused here,
        // before a provider opens, and not at the `delegate` call (AGENT-39,
        // RUN-13).
        let resolve = |name: &ProfileName| {
            request
                .child_profiles
                .get(name)
                .cloned()
                .or_else(|| setup.profiles.profile(name))
        };
        crate::child::check_profiles(&resolve, &profile, setup.providers.as_ref())?;
        let digests = digests(&profile);
        let assembled = self
            .assemble(
                &request.session,
                &profile,
                &digests,
                &request.workspace,
                parent,
                request.credential_owner.as_deref(),
            )
            .await?;
        let built = match self.checked(&digests, &assembled) {
            Ok(()) => tools(&digests, &assembled),
            Err(refused) => Err(refused),
        };
        match built {
            Ok((tools, conversation)) => Ok(Draft {
                request,
                profile_name,
                digests,
                assembled,
                tools,
                conversation,
            }),
            Err(refused) => {
                for opened in &assembled.providers {
                    opened.provider.close().await;
                }
                Err(refused)
            }
        }
    }

    /// What a session of this request would be offered, without opening it:
    /// its providers are opened and closed again, nothing is stored, and no
    /// model request is sent (RUN-2).
    pub async fn offer(&self, request: OpenRequest) -> Result<Offer, Failure> {
        let draft = self.draft(request, None).await?;
        let offer = Offer {
            profile: draft.digests.clone(),
            tools: draft.offered().cloned().collect(),
        };
        self.abandon(draft).await;
        Ok(offer)
    }

    /// Closes the providers of a session that is not stored.
    pub(crate) async fn abandon(&self, draft: Draft) {
        for opened in &draft.assembled.providers {
            opened.provider.close().await;
        }
    }

    /// Stores a drafted session with its snapshot and its first event, and
    /// holds it in this process. Both are durable when this returns
    /// (AGENT-7).
    pub(crate) async fn commit(
        &self,
        draft: Draft,
        parent: Option<ParentRef>,
    ) -> Result<Opened, Failure> {
        let setup = self.setup();
        let Draft {
            request,
            profile_name,
            digests,
            assembled,
            tools,
            conversation,
        } = draft;
        let now = setup.clock.now();
        let mut reduced_assurance = Vec::new();
        if !enforcing(digests.enforcement) {
            reduced_assurance.push(ReducedAssurance::Mode {
                mode: digests.enforcement,
            });
        }
        for entry in &digests.providers {
            if entry.trust == TrustKind::Unvouched {
                reduced_assurance.push(ReducedAssurance::UnvouchedProvider {
                    provider: entry.name.clone(),
                });
            }
        }
        if matches!(digests.network, NetworkPosture::General {}) {
            reduced_assurance.push(ReducedAssurance::GeneralNetwork);
        }
        let snapshot = Snapshot {
            prompt_from_request: request.prompt_confidentiality.is_some(),
            schema: Stamp::current(),
            session: request.session.clone(),
            opened: now,
            idempotency_key: request.idempotency_key,
            profile_name: profile_name.clone(),
            model: ModelSnapshot {
                gateway: digests.model.gateway.clone(),
                adapter: assembled.support.adapter.clone(),
                format: assembled.support.format,
                model: digests.model.model.clone(),
                context_tokens: assembled.support.context_tokens,
                native_tools: digests.model.native_tools.clone(),
                controls: digests.model.controls.clone(),
                compacts: assembled.support.compacts,
            },
            credential: assembled.support.credential.clone(),
            workspace: request.workspace,
            providers: digests
                .providers
                .iter()
                .zip(&assembled.states)
                .map(|(entry, (state, described, authority))| ProviderSnapshot {
                    name: entry.name.clone(),
                    state: state.clone(),
                    sinks: sinks(described),
                    tools: described
                        .iter()
                        .map(|described| described.descriptor.clone())
                        .collect(),
                    authority: authority.clone(),
                })
                .collect(),
            tools: tools
                .iter()
                .filter(|tool| tool.offered)
                .map(|tool| tool.descriptor.name.clone())
                .collect(),
            reduced_assurance,
            attribution: request.attribution,
            parent,
            caller: request.caller,
            profile: digests,
            child_profiles: request
                .child_profiles
                .iter()
                .map(|(name, profile)| (name.clone(), self::digests(profile)))
                .collect(),
        };
        let created = setup
            .store
            .create(NewSession {
                snapshot: snapshot.clone(),
                opened: NewEvent {
                    time: now,
                    turn: None,
                    run: None,
                    body: EventBody::SessionOpened(SessionOpened {
                        profile: profile_name,
                    }),
                    labels: Some(EventLabels {
                        label_assumed: false,
                        event: None,
                        conversation: conversation.clone(),
                        listed: Vec::new(),
                    }),
                },
                salt: request.salt,
            })
            .await;
        let live = Live {
            id: request.session.clone(),
            snapshot,
            salt: [0; 32],
            gateway: assembled.gateway,
            support: assembled.support,
            providers: assembled.providers,
            tools: Mutex::new(tools),
            conversation: Mutex::new(conversation),
            label_assumed: false.into(),
            flight: Mutex::new(None),
            child_profiles: request.child_profiles,
            listed: Mutex::default(),
        };
        let stored = match created {
            Ok(Created::New(_)) => setup.store.session(&live.id),
            Ok(Created::Existing(session)) => {
                live.close_providers().await;
                return self.retry(session, &live.snapshot.profile.prompt_confidentiality);
            }
            Err(error) => Err(error),
        };
        let salt = match stored {
            Ok(Some(stored)) => stored.salt,
            Ok(None) => {
                live.close_providers().await;
                return Err(failure::corrupt(
                    "the session that was created is not stored",
                ));
            }
            Err(error) => {
                live.close_providers().await;
                return Err(failure::store(error));
            }
        };
        lock(&self.shared.sessions).insert(live.id.clone(), Arc::new(Live { salt, ..live }));
        Ok(Opened {
            session: request.session,
            existing: false,
        })
    }

    /// Before resuming a run, attach its parent's cancellation signal
    /// (AGENT-43) or the worker's live lease (RUN-27).
    pub fn adopt(&self, session: &SessionId, canceled: Canceled) {
        if let Ok(live) = self.live(session) {
            let mut flight = lock(&live.flight);
            if let Some(held) = flight.as_ref() {
                let next = Flight::new(
                    held.turn.clone(),
                    held.run.clone(),
                    canceled,
                    held.active_deadline,
                );
                // The digits stay until the turn ends (AGENT-59). The inbox
                // need not: its events are in the log the run is read from.
                *lock(&next.cards) = std::mem::take(&mut *lock(&held.cards));
                *flight = Some(next);
            }
        }
    }

    /// Selects the gateway and opens the providers of a profile. A provider
    /// the profile requires that does not open refuses the session, and
    /// another is left out with the reason (RUN-14).
    async fn assemble(
        &self,
        session: &SessionId,
        profile: &Profile,
        digests: &SnapshotProfile,
        workspace: &str,
        parent: Option<&ParentRef>,
        credential_owner: Option<&str>,
    ) -> Result<Assembled, Failure> {
        let setup = self.setup();
        let gateway = setup
            .gateways
            .gateway(&profile.model, credential_owner)
            .map_err(Failure::from)?;
        let support = gateway.support();
        let mut providers: Vec<OpenProvider> = Vec::new();
        let mut states = Vec::new();
        let mut refused = None;
        for (index, (entry, digest_entry)) in
            profile.providers.iter().zip(&digests.providers).enumerate()
        {
            let opened = match setup.providers.provider(entry) {
                Ok(provider) => {
                    let opening = Opening {
                        session,
                        profile: digests,
                        entry: digest_entry,
                        workspace,
                        parent,
                    };
                    match provider.open(opening).await {
                        Ok(described) => Ok((provider, described)),
                        Err(fault) => {
                            provider.close().await;
                            Err(fault)
                        }
                    }
                }
                Err(fault) => Err(fault),
            };
            match opened {
                Ok((provider, described)) => {
                    let health = provider.health().await;
                    if !health.reachable && entry.required {
                        provider.close().await;
                        refused = Some(Failure {
                            detail: health.detail,
                            ..configuration_at(
                                format!("providers.{index}"),
                                "A provider the profile requires is not reachable.",
                            )
                        });
                        break;
                    }
                    if !health.reachable {
                        // A call of a provider that is not reachable fails
                        // its run, so the session is opened without one it
                        // does not require (RUN-14).
                        provider.close().await;
                        states.push((
                            ProviderState::LeftOut {
                                reason: health
                                    .detail
                                    .unwrap_or_else(|| "The provider is not reachable.".into()),
                            },
                            Vec::new(),
                            None,
                        ));
                        continue;
                    }
                    states.push((ProviderState::Opened, described, provider.authority()));
                    providers.push(OpenProvider {
                        name: entry.name.clone(),
                        entry: index,
                        provider,
                        stored: Mutex::new(BTreeSet::new()),
                    });
                }
                Err(fault) if entry.required => {
                    // The fault's class and message stay the provider's,
                    // and the field is the entry's (RUN-14).
                    refused = Some(Failure {
                        field: Some(format!("providers.{index}").into()),
                        ..fault.into()
                    });
                    break;
                }
                Err(fault) => states.push((
                    ProviderState::LeftOut {
                        reason: fault.message,
                    },
                    Vec::new(),
                    None,
                )),
            }
        }
        if let Some(refused) = refused {
            for opened in &providers {
                opened.provider.close().await;
            }
            return Err(refused);
        }
        Ok(Assembled {
            gateway,
            support,
            providers,
            states,
        })
    }

    /// Refuses a profile that its gateway cannot serve (AGENT-6, AGENT-26).
    fn checked(&self, profile: &SnapshotProfile, assembled: &Assembled) -> Result<(), Failure> {
        let support = &assembled.support;
        if enforcing(profile.enforcement) && !labels::within(&profile.ceiling, &support.service) {
            return Err(configuration_at(
                "ceiling",
                "The session's ceiling is not within the label of its model service.",
            ));
        }
        for (index, name) in profile.model.native_tools.iter().enumerate() {
            if !support.native_tools.iter().any(|tool| &tool.name == name) {
                return Err(configuration_at(
                    format!("model.native_tools.{index}"),
                    "The profile turns on a native tool its model does not support.",
                ));
            }
        }
        Ok(())
    }

    /// The session, restored from the store where this process does not
    /// hold it. A restore opens the session's providers again from its
    /// snapshot. It is refused where the configuration that bears authority
    /// differs from the snapshot, and where the session's log cannot be
    /// read, which also marks the session failed (RUN-5, RUN-25, AGENT-47).
    pub async fn restore(
        &self,
        session: &SessionId,
        inline: Option<Profile>,
    ) -> Result<SessionStatus, Failure> {
        self.restore_with(session, inline, &BTreeMap::new()).await
    }

    /// Restores a session as [`Harness::restore`] does, with the child
    /// profiles it was opened with. A child profile that holds a secret
    /// cannot be made from the snapshot, which holds the secret's digest, so
    /// the caller gives it again, and one whose digests differ from the
    /// snapshot's is not taken (RUN-13).
    pub async fn restore_with(
        &self,
        session: &SessionId,
        inline: Option<Profile>,
        child_profiles: &BTreeMap<ProfileName, Profile>,
    ) -> Result<SessionStatus, Failure> {
        if lock(&self.shared.sessions).contains_key(session) {
            return Ok(SessionStatus::Open);
        }
        let setup = self.setup();
        let stored = setup
            .store
            .session(session)
            .map_err(failure::store)?
            .ok_or_else(|| caller(Class::not_found(), "The store holds no such session."))?;
        if stored.status != SessionStatus::Open {
            return Ok(stored.status);
        }
        if let Err(error) = setup.store.verify(session) {
            setup
                .store
                .mark_failed(session)
                .await
                .map_err(failure::store)?;
            return Err(failure::store(error));
        }
        let snapshot = &stored.snapshot;
        let profile = match (&snapshot.profile_name, inline) {
            (Some(name), _) => setup.profiles.profile(name),
            (None, inline) => inline,
        };
        let Some(mut profile) = profile else {
            // The configuration no longer holds the profile, or the session
            // was opened from one of its own that the restore was not given.
            return Err(self.refuse_restore(session, "profile").await);
        };
        if snapshot.prompt_from_request && profile.prompt_confidentiality.is_none() {
            profile
                .prompt_confidentiality
                .clone_from(&snapshot.profile.prompt_confidentiality);
        }
        let current = digests(&profile);
        if let Some(field) = differing(&current, &snapshot.profile) {
            return Err(self.refuse_restore(session, field).await);
        }
        // A credential the configuration no longer gives the session's owner
        // is a difference. One that has to be renewed by a person is not.
        let owner = &snapshot.credential.owner;
        if let Err(fault) = setup.gateways.gateway(&profile.model, Some(owner))
            && fault.class == Class::configuration()
        {
            let refused = self.refuse_restore(session, "credential").await;
            return Err(Failure {
                detail: Some(fault.detail.unwrap_or(fault.message)),
                ..refused
            });
        }
        let assembled = self
            .assemble(
                session,
                &profile,
                &snapshot.profile,
                &snapshot.workspace,
                snapshot.parent.as_ref(),
                Some(owner),
            )
            .await?;
        let model = &snapshot.model;
        let support = &assembled.support;
        // A provider that did not open again describes nothing, which says
        // nothing of its tools. It may open later, so the run in flight is
        // not ended.
        if let Some(index) = not_reopened(snapshot, &assembled) {
            assembled.close().await;
            return Err(configuration_at(
                format!("providers.{index}"),
                "A provider the session was opened with did not open again.",
            ));
        }
        let expected = match self.held_tools(&stored) {
            Ok(expected) => expected,
            Err(error) => {
                assembled.close().await;
                return Err(failure::store(error));
            }
        };
        let differs = if support.credential != snapshot.credential {
            Some("credential")
        } else if support.adapter != model.adapter || support.format != model.format {
            Some("model")
        } else if !same_tools(snapshot, &assembled, &expected) {
            Some("tools")
        } else {
            None
        };
        if let Some(field) = differs {
            assembled.close().await;
            return Err(self.refuse_restore(session, field).await);
        }
        let providers: Vec<Arc<dyn Provider>> = assembled
            .providers
            .iter()
            .map(|opened| opened.provider.clone())
            .collect();
        let live = match self.restored(stored, assembled, child_profiles) {
            Ok(live) => live,
            Err(error) => {
                for provider in providers {
                    provider.close().await;
                }
                return Err(failure::store(error));
            }
        };
        lock(&self.shared.sessions).insert(session.clone(), Arc::new(live));
        Ok(SessionStatus::Open)
    }

    /// The refusal of a restore, for `field` of the session's snapshot, which
    /// differs from what the session would be restored with (RUN-5). A run
    /// the session had in flight fails with the class `interrupted`
    /// (RUN-25). Neither says what either side holds there.
    pub async fn refuse_restore(&self, session: &SessionId, field: &'static str) -> Failure {
        let differs = Unrestored::Differs(field);
        if let Err(failure) = self.end_unrestored(session, differs).await {
            return failure;
        }
        configuration_at(
            field,
            format!("The session cannot be restored: its snapshot's `{field}` differs."),
        )
    }

    /// Ends a stored request after another worker took over. No gateway
    /// or provider is opened, even for an outstanding call (RUN-27).
    pub async fn supersede_stored(&self, session: &SessionId) -> Result<(), Failure> {
        self.end_unrestored(session, Unrestored::Superseded).await
    }

    /// Records a request to cancel the run in flight of a session that this
    /// process does not hold, so the run is canceled when it is restored and
    /// is not continued (AGENT-18). A second request stores nothing.
    pub async fn request_stored_cancel(&self, session: &SessionId) -> Result<(), Failure> {
        let store = &self.setup().store;
        let Some(stored) = store.session(session).map_err(failure::store)? else {
            return Ok(());
        };
        let (true, Some(turn), Some(run)) =
            (stored.in_flight, stored.turn.clone(), stored.run.clone())
        else {
            return Ok(());
        };
        let requested = store
            .events(session, stored.run_from, u64::MAX >> 1)
            .map_err(failure::store)?
            .iter()
            .any(|event| matches!(event.body, EventBody::CancelRequested(_)));
        if requested {
            return Ok(());
        }
        let labels = self.stored_labels(&stored).map_err(failure::store)?;
        store
            .record_in_flight(
                session,
                &turn,
                vec![NewEvent {
                    time: self.setup().clock.now(),
                    turn: Some(turn.clone()),
                    run: Some(run),
                    body: EventBody::CancelRequested(CancelRequested {}),
                    labels: Some(labels),
                }],
            )
            .map_err(failure::store)?;
        store.sync().await.map_err(failure::store)
    }

    /// Ends a stored request that its requester canceled as `cancelled`.
    /// No gateway or provider is opened (RUN-27).
    pub async fn cancel_stored(&self, session: &SessionId) -> Result<(), Failure> {
        self.end_unrestored(session, Unrestored::Canceled).await
    }

    /// Ends the run in flight of a session that is not restored. The run
    /// reads its log alone: no provider is opened, and no request is sent.
    async fn end_unrestored(&self, session: &SessionId, reason: Unrestored) -> Result<(), Failure> {
        let store = &self.setup().store;
        let Some(stored) = store.session(session).map_err(failure::store)? else {
            return Ok(());
        };
        if !stored.in_flight || stored.status != SessionStatus::Open {
            return Ok(());
        }
        let model = &stored.snapshot.model;
        let support = ModelSupport {
            adapter: model.adapter.clone(),
            format: model.format,
            context_tokens: None,
            native_tools: Vec::new(),
            controls: Vec::new(),
            compacts: false,
            service: Label::default(),
            credential: stored.snapshot.credential.clone(),
        };
        let assembled = Assembled {
            gateway: Arc::new(NoGateway(support.clone())),
            support,
            providers: Vec::new(),
            states: Vec::new(),
        };
        let live = self
            .restored(stored, assembled, &BTreeMap::new())
            .map_err(failure::store)?;
        let flight = lock(&live.flight).clone();
        if let Some(flight) = flight {
            let differs = match reason {
                Unrestored::Differs(field) => Some(field),
                Unrestored::Superseded => {
                    flight.canceled.supersede();
                    None
                }
                Unrestored::Canceled => {
                    flight.canceled.cancel();
                    None
                }
            };
            let run = flight.run.clone();
            Run::load(self.clone(), Arc::new(live), flight, None)?
                .interrupt(differs, false)
                .await?;
            lock(&self.shared.active_deadlines).remove(&run);
        }
        Ok(())
    }

    /// The tools a stored session holds from its providers, each as it was
    /// last described: by the snapshot, or by a later event (TOOL-18).
    fn held_tools(
        &self,
        stored: &StoredSession,
    ) -> Result<Vec<(ProviderName, ToolDescriptor)>, StoreError> {
        let mut held: Vec<(ProviderName, ToolDescriptor)> = stored
            .snapshot
            .providers
            .iter()
            .flat_map(|provider| {
                provider
                    .tools
                    .iter()
                    .map(|tool| (provider.name.clone(), tool.clone()))
            })
            .collect();
        for event in self.setup().store.described_events(&stored.id)? {
            if let EventBody::ToolDescribed(described) = event.body
                && let Some((_, tool)) = held.iter_mut().find(|(provider, tool)| {
                    provider == &described.provider && tool.name == described.descriptor.name
                })
            {
                *tool = described.descriptor;
            }
        }
        Ok(held)
    }

    /// A stored session as this process holds it: its tools as the snapshot
    /// and the later descriptions state them, the conversation's label as
    /// its last event recorded it, and its run in flight.
    fn restored(
        &self,
        stored: StoredSession,
        assembled: Assembled,
        given: &BTreeMap<ProfileName, Profile>,
    ) -> Result<Live, harness_store::StoreError> {
        let store = &self.setup().store;
        let last = self.stored_labels(&stored)?;
        let snapshot = stored.snapshot;
        let mut tools = Vec::new();
        for (place, opened) in assembled.providers.iter().enumerate() {
            let described = snapshot
                .providers
                .iter()
                .find(|provider| provider.name == opened.name)
                .map_or(&[][..], |provider| &provider.tools);
            for descriptor in described {
                tools.push(Tool {
                    offered: snapshot.tools.contains(&descriptor.name),
                    descriptor: descriptor.clone(),
                    source: Source::Provider(place),
                });
            }
        }
        // A later description is decided again by the function that
        // decided it during the run, so a tool it withdrew stays withdrawn.
        for event in store.described_events(&stored.id)? {
            let stated = event.labels.and_then(|labels| labels.event);
            if let EventBody::ToolDescribed(described) = event.body
                && let Some(tool) = tools.iter_mut().find(|tool| {
                    tool.descriptor.name == described.descriptor.name
                        && matches!(tool.source, Source::Provider(place)
                            if assembled.providers[place].name == described.provider)
                })
            {
                let Source::Provider(place) = tool.source else {
                    continue;
                };
                tool.offered &= !described.sink_changed;
                let described = DescribedTool {
                    sink: None,
                    descriptor: described.descriptor,
                    label: stated,
                };
                let entry = assembled.providers[place].entry;
                let (offered, _) = offering(&snapshot.profile, entry, &described);
                tool.offered = tool.offered && offered;
                tool.descriptor = described.descriptor;
            }
        }
        tools.extend(loop_tools(&snapshot.profile));
        let flight = match (stored.in_flight, stored.turn, stored.run) {
            (true, Some(turn), Some(run)) => {
                // A run whose cancel was stored is canceled from the start
                // here, so a caller that asks again before the run is
                // resumed stores no second request (AGENT-18).
                let canceled = Canceled::new();
                let run_events = store.events(&stored.id, stored.run_from, u64::MAX >> 1)?;
                let requested = run_events
                    .iter()
                    .any(|event| matches!(event.body, EventBody::CancelRequested(_)));
                if requested {
                    canceled.cancel();
                }
                let existing_deadline = lock(&self.shared.active_deadlines).get(&run).copied();
                let active_deadline = match existing_deadline {
                    Some(deadline) => deadline,
                    None => {
                        // Cross-process recovery: debit wall-clock elapsed time
                        // once at recovery and anchor the remaining budget to
                        // this process's monotonic active clock so subsequent
                        // sleep before or during `drive` does not expire it.
                        let started = run_events.iter().find_map(|event| match &event.body {
                            EventBody::TurnStarted(_) => Some(event.time),
                            _ => None,
                        });
                        let wall_now = self.setup().clock.now();
                        let active_now = self.setup().clock.active_ms();
                        let elapsed_ms = snapshot.profile.limits.elapsed_ms;
                        let spent_ms =
                            started.map_or(0, |started| wall_now.0.saturating_sub(started.0));
                        let remaining_ms = elapsed_ms.saturating_sub(spent_ms);
                        let deadline = active_now.saturating_add(remaining_ms);
                        lock(&self.shared.active_deadlines).insert(run.clone(), deadline);
                        deadline
                    }
                };
                Some(Flight::new(turn, run, canceled, active_deadline))
            }
            _ => None,
        };
        let child_profiles = snapshot
            .child_profiles
            .iter()
            .filter_map(|(name, held)| {
                let given = given.get(name).filter(|given| digests(given) == *held);
                Some((
                    name.clone(),
                    given.cloned().or_else(|| without_secrets(held))?,
                ))
            })
            .collect();
        Ok(Live {
            child_profiles,
            listed: Mutex::new(last.listed.into_iter().map(|atom| atom.0).collect()),
            id: stored.id,
            snapshot,
            salt: stored.salt,
            gateway: assembled.gateway,
            support: assembled.support,
            providers: assembled.providers,
            tools: Mutex::new(tools),
            conversation: Mutex::new(last.conversation),
            label_assumed: last.label_assumed.into(),
            flight: Mutex::new(flight),
        })
    }

    /// The child profile `name` a session may start, and whether it is one
    /// the session was opened with: those come first, and the
    /// configuration's second (RUN-13). Where the snapshot holds a profile
    /// of the name that this process does not, as one with a secret after a
    /// restart, the configuration's is taken only if it is that profile.
    pub(crate) fn child_profile(&self, live: &Live, name: &ProfileName) -> Option<(Profile, bool)> {
        if let Some(profile) = live.child_profiles.get(name) {
            return Some((profile.clone(), true));
        }
        let configured = self.setup().profiles.profile(name)?;
        match live.snapshot.child_profiles.get(name) {
            Some(held) => (digests(&configured) == *held).then_some((configured, true)),
            None => Some((configured, false)),
        }
    }

    /// The session this process holds under `session`.
    pub(crate) fn live(&self, session: &SessionId) -> Result<Arc<Live>, Failure> {
        lock(&self.shared.sessions)
            .get(session)
            .cloned()
            .ok_or_else(|| {
                caller(
                    LoopClass::Closed.into(),
                    "The session is not open in this process.",
                )
            })
    }

    /// The run in flight of a session this process holds, or `None`.
    pub fn view(&self, session: &SessionId) -> Option<RunView> {
        let live = self.live(session).ok()?;
        let flight = lock(&live.flight).clone()?;
        let view = lock(&flight.view).clone();
        Some(view)
    }

    /// Tests the images among the parts of a prompt: an image is an
    /// attachment, so its type and its size are within the profile's bounds,
    /// and the session holds a file of its digest and its size. A part that
    /// fails refuses the turn or the message that carried it, so no model
    /// is shown an image outside the bounds (AGENT-48, AGENT-50).
    fn images(&self, live: &Live, parts: &[PromptPart]) -> Result<(), Failure> {
        let bounds = live.profile().attachments.as_ref();
        for image in parts.iter().filter_map(|part| part.content.as_image()) {
            let allowed = bounds.is_some_and(|bounds| {
                bounds.media_types.contains(&image.media_type) && image.bytes <= bounds.max_bytes
            });
            if !allowed {
                return Err(caller(
                    Class::invalid(),
                    "An image of the prompt has a type or a size outside the profile's bounds.",
                ));
            }
            let held = self
                .setup()
                .store
                .file_bytes(&live.id, &image.digest)
                .map_err(failure::store)?;
            if held != Some(image.bytes) {
                return Err(caller(
                    Class::invalid(),
                    "The session holds no file of an image of the prompt. Put it with `file.put` first.",
                ));
            }
        }
        Ok(())
    }

    /// Checks the host's declaration and each part against the ceiling,
    /// then verifies the parts' surface bindings (AGENT-50).
    /// A part that presents a capture in `used` is context because the
    /// capture already started another turn. The error holds the decisions
    /// that refuse the prompt.
    fn evaluate(
        &self,
        live: &Live,
        parts: Vec<PromptPart>,
        default: &Label,
        used: &[String],
    ) -> Result<AcceptedPrompt, Vec<Decision>> {
        let mode = live.mode();
        let ceiling = &live.ceiling();
        let mut accepted = Vec::with_capacity(parts.len());
        let mut decisions = Vec::new();
        let mut refused = false;
        let mut check = |subject, label: &Label| {
            if mode != EnforcementMode::Disabled && !labels::within(label, ceiling) {
                refused |= enforcing(mode);
                decisions.push(Decision {
                    reason: None,
                    warning: None,
                    check: Check::Ceiling,
                    subject,
                    verdict: if enforcing(mode) {
                        Verdict::Refused
                    } else {
                        Verdict::Gap
                    },
                    class: Some(LoopClass::Ceiling.into()),
                    raw: Some(DecisionBasis {
                        labels: vec![
                            ComparedLabel {
                                role: LabelRole::Value,
                                label: label.clone(),
                            },
                            ComparedLabel {
                                role: LabelRole::Ceiling,
                                label: ceiling.clone(),
                            },
                        ],
                        evidence: Vec::new(),
                        assessed: Vec::new(),
                    }),
                });
            }
        };
        let prompt = live
            .profile()
            .prompt_confidentiality
            .as_ref()
            .map(|c| c.label());
        if let Some(label) = &prompt {
            check(Subject::Prompt, label);
        }
        let mut combined: Option<Label> = None;
        let mut cards = Vec::new();
        // Whether the run has an anonymous fetch among its tools, which
        // R-fetch-prompt is for.
        let fetches = lock(&live.tools).iter().any(|tool| match tool.source {
            Source::Provider(place) => live.providers[place]
                .provider
                .anonymous_fetch(&tool.descriptor.name, &serde_json::Value::Null)
                .is_some(),
            Source::Loop(_) => false,
        });
        for (index, part) in parts.into_iter().enumerate() {
            let mut label = match &part.label {
                Some(stated) => labels::join(stated, default),
                None => default.clone(),
            };
            check(Subject::PromptPart(index as u32), &label);
            if let Some(prompt) = &prompt {
                labels::include_inputs(&mut label, prompt);
            }
            // A slot binding must come from a configured surface, cover the
            // bytes of this part, and name a capture unused by other turns.
            // Words a delegate wrote for the person are not the person's
            // (CFC §4.9.6), so they are no command of theirs, whatever a
            // surface says of them: neither R-prompt nor R-fetch-prompt
            // releases them, and they are no consent.
            // SPEC-PENDING https://github.com/commonfabric/specs/pull/167
            let evidence = part
                .evidence
                .filter(|_| !labels::delegated(part.label.as_ref()))
                .filter(|evidence| {
                    evidence
                        .capture()
                        .is_some_and(|capture| !used.iter().any(|used| used == capture))
                })
                .filter(|evidence| {
                    self.setup()
                        .surfaces
                        .capture(&live.id, evidence)
                        .is_some_and(|capture| {
                            labels::accepts(
                                evidence,
                                part.role,
                                &capture,
                                part.content.digest().to_bytes(),
                                ceiling,
                            )
                        })
                });
            // Only a direct command's evidence lets its words go further.
            let commands = part.role == PromptRole::DirectCommand;
            // The words of a direct command may go to the sites of a
            // browsing task the session starts (AGENT-58).
            if commands && let (Some(evidence), Some(class)) = (&evidence, &live.profile().task) {
                label = labels::with_task(
                    &label,
                    class,
                    &evidence.influence.0.subject,
                    live.id.as_str(),
                );
            }
            let (content, evidence, masked) = mask(part.content, evidence, &mut cards);
            // And in the requests of the run's anonymous fetches, once their
            // card numbers are masked, where the run has a fetch: guarded by
            // the evidence minted for the masked words (R-fetch-prompt, CFC
            // §18.3.4).
            if fetches
                && commands
                && let Some(evidence) = &evidence
                && let Some(capture) = evidence.capture()
            {
                label = labels::with_fetch_task(
                    &label,
                    &evidence.influence.0.subject,
                    live.id.as_str(),
                    content.digest().as_str(),
                    capture,
                );
            }
            combined = Some(match combined {
                Some(prior) => labels::join(&prior, &label),
                None => label.clone(),
            });
            accepted.push(RecordedPart {
                role: labels::role(part.role, evidence.is_some()),
                content,
                raw: Some(RecordedPartRaw {
                    stated_role: part.role,
                    stated_label: part.label,
                    label,
                    evidence,
                    masked,
                }),
            });
        }
        if refused {
            Err(decisions)
        } else {
            Ok(AcceptedPrompt {
                parts: accepted,
                label: combined.or(prompt),
                decisions,
                cards,
            })
        }
    }

    /// Records decisions that belong to no run, and returns when they are
    /// durable.
    async fn record_decisions(&self, live: &Live, decisions: Vec<Decision>) -> Result<(), Failure> {
        if decisions.is_empty() {
            return Ok(());
        }
        let store = &self.setup().store;
        let now = self.setup().clock.now();
        let conversation = lock(&live.conversation).clone();
        let events = decisions
            .into_iter()
            .map(|decision| NewEvent {
                time: now,
                turn: None,
                run: None,
                body: EventBody::Decision(decision),
                labels: Some(live.labels(None, conversation.clone())),
            })
            .collect();
        store.record(&live.id, events).map_err(failure::store)?;
        store.sync().await.map_err(failure::store)
    }

    /// Starts a turn: tests its parts, and records the turn and its run.
    /// Both are durable when this returns, before the run's first model
    /// request (AGENT-7). A turn started while a run is in flight is refused
    /// (RUN-3), and so is one with a part above the ceiling (AGENT-50). The
    /// caller then carries the run forward with [`Harness::drive`].
    pub async fn start(&self, session: &SessionId, turn: TurnStart) -> Result<Started, Failure> {
        self.start_with(session, turn, Canceled::new()).await
    }

    /// Starts a turn whose cancellation signal is also held by its parent
    /// or the worker that maintains its lease.
    pub async fn start_with(
        &self,
        session: &SessionId,
        turn: TurnStart,
        canceled: Canceled,
    ) -> Result<Started, Failure> {
        let live = self.live(session)?;
        let store = &self.setup().store;
        if let Some(key) = &turn.idempotency_key
            && let Some((turn, run)) = store.turn_by_key(session, key).map_err(failure::store)?
        {
            return Ok(Started {
                turn,
                run,
                existing: true,
            });
        }
        self.images(&live, &turn.parts)?;
        // A capture authorizes one turn. The store tests the captures the
        // parts present when it records the turn's start, and a part that
        // presents one another turn was started with is evaluated again as
        // context (AGENT-50).
        let mut used: Vec<String> = Vec::new();
        let started = loop {
            let mut flight = lock(&live.flight);
            if flight.is_some() {
                return Err(caller(
                    LoopClass::Busy.into(),
                    "The session's run is in flight, and its turns are serial.",
                ));
            }
            let AcceptedPrompt {
                parts,
                label,
                decisions,
                cards,
            } = match self.evaluate(&live, turn.parts.clone(), &turn.default_label, &used) {
                Err(decisions) => break Err(decisions),
                Ok(evaluated) => evaluated,
            };
            let stored = store
                .session(session)
                .map_err(failure::store)?
                .ok_or_else(|| failure::corrupt("the session is not stored"))?;
            if stored.status != SessionStatus::Open {
                return Err(caller(LoopClass::Closed.into(), "The session is closed."));
            }
            let number = stored.turns + 1;
            let ids = (
                TurnId(format!("{session}-t{number}")),
                RunId(format!("{session}-r{number}")),
            );
            let mut conversation = lock(&live.conversation);
            let raised = match &label {
                Some(label) => labels::join(&conversation, label),
                None => conversation.clone(),
            };
            let captures = captures_of(&parts);
            let recorded = store.record_turn(
                session,
                NewEvent {
                    time: self.setup().clock.now(),
                    turn: Some(ids.0.clone()),
                    run: Some(ids.1.clone()),
                    body: EventBody::TurnStarted(TurnStarted {
                        turn: ids.0.clone(),
                        run: ids.1.clone(),
                        parts,
                    }),
                    labels: Some(live.labels(label, raised.clone())),
                },
                turn.idempotency_key.as_ref(),
                &captures,
            );
            match recorded {
                Ok(_) => {}
                Err(StoreError::CaptureUsed(captures)) => {
                    used.extend(captures);
                    continue;
                }
                Err(error) => return Err(failure::store(error)),
            }
            *conversation = raised;
            let active_deadline = self
                .setup()
                .clock
                .active_ms()
                .saturating_add(live.profile().limits.elapsed_ms);
            lock(&self.shared.active_deadlines).insert(ids.1.clone(), active_deadline);
            let started = Flight::new(ids.0.clone(), ids.1.clone(), canceled, active_deadline);
            lock(&started.cards).extend(cards);
            *flight = Some(started);
            break Ok((ids, decisions));
        };
        match started {
            Ok(((turn, run), decisions)) => {
                // A gap that an observing mode found is recorded after the
                // turn it belongs to.
                self.record_decisions(&live, decisions).await?;
                store.sync().await.map_err(failure::store)?;
                Ok(Started {
                    turn,
                    run,
                    existing: false,
                })
            }
            Err(decisions) => {
                self.record_decisions(&live, decisions).await?;
                Err(caller(
                    LoopClass::Ceiling.into(),
                    "The prompt has a label above the session's ceiling.",
                ))
            }
        }
    }

    /// Carries the session's run in flight forward to its terminal state
    /// and returns the report, which is durable (AGENT-46). After a process
    /// that ended with the run in flight, this resumes the run from the log
    /// (AGENT-47). An error means the run has no terminal state: the store
    /// failed, or the session has no run in flight.
    pub async fn drive(&self, session: &SessionId) -> Result<TerminalReport, Failure> {
        self.drive_with(session, None).await
    }

    pub(crate) async fn drive_with(
        &self,
        session: &SessionId,
        grant: Option<Grant>,
    ) -> Result<TerminalReport, Failure> {
        let live = self.live(session)?;
        let flight = lock(&live.flight)
            .clone()
            .ok_or_else(|| caller(Class::not_found(), "The session has no run in flight."))?;
        if flight.driving.swap(true, Ordering::AcqRel) {
            return Err(caller(
                LoopClass::Busy.into(),
                "The session's run is already carried forward.",
            ));
        }
        let result = match Run::load(self.clone(), live.clone(), flight.clone(), grant) {
            Ok(run) => run.execute().await,
            Err(failure) => Err(failure),
        };
        #[cfg(feature = "faults")]
        if self.setup().options.defect == Some(crate::config::Defect::RunLetGoLate) {
            let clock = &self.setup().clock;
            let later = clock.now().0.saturating_add(200);
            clock.at(harness_records::Timestamp(later)).await;
        }
        flight.driving.store(false, Ordering::Release);
        if result.is_ok() {
            lock(&self.shared.active_deadlines).remove(&flight.run);
            *lock(&live.flight) = None;
        }
        result
    }

    /// Adds prompt parts to the session's run in flight. The parts are an
    /// event of the session, durable when this returns, and the run reads
    /// them from the log and sends them to its model with its next request
    /// (RUN-7). Parts above the ceiling refuse the message (AGENT-50).
    pub async fn message(
        &self,
        session: &SessionId,
        parts: Vec<PromptPart>,
        default_label: &Label,
    ) -> Result<(), Failure> {
        let live = self.live(session)?;
        let flight = lock(&live.flight).clone().ok_or_else(no_run)?;
        let store = &self.setup().store;
        self.images(&live, &parts)?;
        let mut used: Vec<String> = Vec::new();
        let decisions = loop {
            let AcceptedPrompt {
                parts,
                label,
                decisions,
                cards,
            } = match self.evaluate(&live, parts.clone(), default_label, &used) {
                Ok(evaluated) => evaluated,
                Err(decisions) => {
                    self.record_decisions(&live, decisions).await?;
                    return Err(caller(
                        LoopClass::Ceiling.into(),
                        "The message has a label above the session's ceiling.",
                    ));
                }
            };
            let captures = captures_of(&parts);
            lock(&flight.cards).extend(cards);
            // The run takes the event from the inbox, whose lock is held
            // from before the event has its position, so the inbox holds
            // the events in the order of the log.
            let mut inbox = lock(&flight.inbox);
            let mut conversation = lock(&live.conversation);
            let raised = match &label {
                Some(label) => labels::join(&conversation, label),
                None => conversation.clone(),
            };
            let recorded = store.record_message(
                session,
                &flight.turn,
                vec![NewEvent {
                    time: self.setup().clock.now(),
                    turn: Some(flight.turn.clone()),
                    run: Some(flight.run.clone()),
                    body: EventBody::TurnMessage(TurnMessage {
                        source: MessageSource::Caller,
                        parts,
                    }),
                    labels: Some(live.labels(label, raised.clone())),
                }],
                &captures,
            );
            match recorded {
                Ok(events) => {
                    *conversation = raised;
                    inbox.extend(events);
                    break decisions;
                }
                Err(StoreError::CaptureUsed(captures)) => used.extend(captures),
                // The run's terminal event took its position first.
                Err(StoreError::RunEnded) => return Err(no_run()),
                Err(error) => return Err(failure::store(error)),
            }
        };
        flight.arrived.notify_waiters();
        self.record_decisions(&live, decisions).await?;
        store.sync().await.map_err(failure::store)
    }

    /// Cancels the session's run in flight. The request is an event of the
    /// session, durable when this returns, so a run whose process ends
    /// after this returned is canceled when it is resumed, and is not
    /// continued. The task that carries the run forward stops its model
    /// request, cancels its providers' calls and its children, and records
    /// `cancelled` (AGENT-18).
    ///
    /// A request that arrives where the session has no run in flight, or
    /// after the run's terminal event took its position, is refused with
    /// the class `ended`, and stores nothing.
    pub async fn cancel(&self, session: &SessionId) -> Result<(), Failure> {
        let live = self.live(session)?;
        let flight = lock(&live.flight).clone().ok_or_else(no_run)?;
        let store = &self.setup().store;
        {
            // The run records its terminal event while it holds this lock,
            // so the request is before that event in the log, and the run
            // sees the signal, or the store refuses the request.
            let _inbox = lock(&flight.inbox);
            if !flight.canceled.is_canceled() {
                let requested = store.record_in_flight(
                    session,
                    &flight.turn,
                    vec![NewEvent {
                        time: self.setup().clock.now(),
                        turn: Some(flight.turn.clone()),
                        run: Some(flight.run.clone()),
                        body: EventBody::CancelRequested(CancelRequested {}),
                        labels: Some(live.labels(None, lock(&live.conversation).clone())),
                    }],
                );
                match requested {
                    Ok(_) => flight.canceled.cancel(),
                    Err(StoreError::RunEnded) => return Err(no_run()),
                    Err(error) => return Err(failure::store(error)),
                }
            }
        }
        store.sync().await.map_err(failure::store)
    }

    /// Fails the session's run in flight with the class `interrupted`, for
    /// a configuration that says a run is not to be resumed (RUN-25).
    pub async fn interrupt(&self, session: &SessionId) -> Result<TerminalReport, Failure> {
        let live = self.live(session)?;
        let flight = lock(&live.flight)
            .clone()
            .ok_or_else(|| caller(Class::not_found(), "The session has no run in flight."))?;
        let run_id = flight.run.clone();
        let run = Run::load(self.clone(), live.clone(), flight, None)?;
        let report = run.interrupt(None, true).await?;
        lock(&self.shared.active_deadlines).remove(&run_id);
        *lock(&live.flight) = None;
        Ok(report)
    }

    /// Closes a session. A run in flight is canceled first, and the caller
    /// waits for the task that carries it forward before it calls this. The
    /// session's providers are closed and its records stay (RUN-7).
    pub async fn close(&self, session: &SessionId) -> Result<(), Failure> {
        let live = self.live(session)?;
        if lock(&live.flight).is_some() {
            return Err(caller(
                LoopClass::Busy.into(),
                "The session's run is in flight. Cancel it and wait for its terminal state.",
            ));
        }
        let labels = live.labels(None, lock(&live.conversation).clone());
        self.record_close(session, labels).await
    }

    /// The labels the session's last event recorded, which a session that
    /// recorded none holds as assumed.
    fn stored_labels(&self, stored: &StoredSession) -> Result<EventLabels, StoreError> {
        let last =
            self.setup()
                .store
                .events(&stored.id, stored.next_position.saturating_sub(1), 1)?;
        Ok(last
            .into_iter()
            .next()
            .and_then(|event| event.labels)
            .map_or_else(
                || EventLabels {
                    label_assumed: true,
                    event: None,
                    conversation: Label::default(),
                    listed: Vec::new(),
                },
                |labels| EventLabels {
                    event: None,
                    ..labels
                },
            ))
    }

    /// Closes a terminal request from its verified log without restoring
    /// the session. A provider that holds something for it beyond the
    /// process is opened again only to end that (TOOL-1); no other is.
    pub async fn close_stored(&self, session: &SessionId) -> Result<(), Failure> {
        let store = &self.setup().store;
        let stored = store
            .session(session)
            .map_err(failure::store)?
            .ok_or_else(|| caller(Class::not_found(), "The store holds no such session."))?;
        if stored.status != SessionStatus::Open || stored.in_flight || stored.run.is_none() {
            return Err(caller(
                LoopClass::Busy.into(),
                "Expected an open session with a terminal run.",
            ));
        }
        store.verify(session).map_err(failure::store)?;
        let labels = self.stored_labels(&stored).map_err(failure::store)?;
        self.end_stored(&stored).await;
        self.record_close(session, labels).await
    }

    /// Opens each provider of the stored session `stored` from its snapshot
    /// and ends it. An entry that holds a secret, of which the snapshot holds
    /// only the digest, is the configuration's, where the profile the session
    /// was opened from still has the same entries. A provider that does not
    /// open is passed over, and the session closes anyway.
    async fn end_stored(&self, stored: &StoredSession) {
        let setup = self.setup();
        let snapshot = &stored.snapshot;
        let configured = snapshot
            .profile_name
            .as_ref()
            .and_then(|name| setup.profiles.profile(name))
            .filter(|profile| digests(profile).providers == snapshot.profile.providers);
        for (index, held) in snapshot.profile.providers.iter().enumerate() {
            let entry = match &configured {
                Some(profile) => Ok(profile.providers[index].clone()),
                None => held.clone().try_map_secret(|_| Err(())),
            };
            let Some(provider) = entry
                .ok()
                .and_then(|entry| setup.providers.provider(&entry).ok())
                .filter(|provider| provider.holds_beyond_process())
            else {
                continue;
            };
            let opening = Opening {
                session: &stored.id,
                profile: &snapshot.profile,
                entry: held,
                workspace: &snapshot.workspace,
                parent: snapshot.parent.as_ref(),
            };
            if provider.open(opening).await.is_ok() {
                provider.end().await;
            }
            provider.close().await;
        }
    }

    /// Records the close of `session`, once its providers in this process
    /// have ended what they hold for it, and drops it from this process.
    async fn record_close(&self, session: &SessionId, labels: EventLabels) -> Result<(), Failure> {
        let live = lock(&self.shared.sessions).get(session).cloned();
        if let Some(live) = live {
            for opened in &live.providers {
                opened.provider.end().await;
            }
        }
        let store = &self.setup().store;
        store
            .record(
                session,
                vec![NewEvent {
                    time: self.setup().clock.now(),
                    turn: None,
                    run: None,
                    body: EventBody::SessionClosed(SessionClosed {}),
                    labels: Some(labels),
                }],
            )
            .map_err(failure::store)?;
        store.sync().await.map_err(failure::store)?;
        self.forget(session).await;
        Ok(())
    }

    /// Drops a session from this process and closes its providers. Its
    /// records stay, and a later restore opens it again. The caller does
    /// this to a session that is idle, and not while a task carries the
    /// session's run forward.
    pub async fn forget(&self, session: &SessionId) {
        let live = lock(&self.shared.sessions).remove(session);
        if let Some(live) = live {
            live.close_providers().await;
        }
    }

    /// Drains every provider after run tasks stop, including sessions
    /// started by delegation that have no slot on the caller's connection.
    pub async fn forget_all(&self) {
        let sessions = std::mem::take(&mut *lock(&self.shared.sessions));
        for live in sessions.into_values() {
            live.close_providers().await;
        }
    }

    /// The ceiling of `stored`: its profile's, with every atom its mediators
    /// have listed in it (AGENT-60), as a session this process holds lists
    /// them now, or else as its last event recorded them.
    pub fn ceiling(&self, stored: &StoredSession) -> Result<Label, StoreError> {
        if let Ok(live) = self.live(&stored.id) {
            return Ok(live.ceiling());
        }
        let last = self.stored_labels(stored)?;
        Ok(labels::listed(
            &stored.snapshot.profile.ceiling,
            last.listed.iter().map(|atom| &atom.0),
        ))
    }

    /// The conversation's label of a session this process holds (AGENT-28).
    pub fn conversation(&self, session: &SessionId) -> Option<Label> {
        Some(lock(&self.live(session).ok()?.conversation).clone())
    }
}

/// The refusal of a message or of a request to cancel that arrives for a
/// session with no run in flight (AGENT-11, AGENT-18).
fn no_run() -> Failure {
    caller(LoopClass::Ended.into(), "The session has no run in flight.")
}

/// The profile a snapshot holds, where it holds no secret. A profile with
/// a secret cannot be made from its digest.
fn without_secrets(held: &SnapshotProfile) -> Option<Profile> {
    let mut secret = false;
    let profile = held.clone().map_secrets(|_| {
        secret = true;
        SecretValue {
            value: String::new(),
        }
    });
    (!secret).then_some(profile)
}

/// A profile with the digest of each secret in the secret's place, as a
/// snapshot holds it (AGENT-7).
pub(crate) fn digests(profile: &Profile) -> SnapshotProfile {
    profile.clone().map_secrets(|secret| SecretDigest {
        digest: digest(secret.value.as_bytes()),
    })
}

/// The place of the first provider that opened when the session was accepted
/// and did not open for its restore.
fn not_reopened(snapshot: &Snapshot, assembled: &Assembled) -> Option<usize> {
    snapshot
        .providers
        .iter()
        .zip(&assembled.states)
        .position(|(then, (now, _, _))| {
            then.state == ProviderState::Opened && *now != ProviderState::Opened
        })
}

/// The fixed catalog of writing commands. Descriptions sent to the model
/// carry only the descriptor's public fields.
fn sinks(tools: &[DescribedTool]) -> BTreeMap<String, harness_records::Sink> {
    tools
        .iter()
        .filter(|tool| tool.descriptor.effect == harness_records::ToolEffect::Change)
        .filter_map(|tool| Some((tool.descriptor.name.as_str().to_owned(), tool.sink.clone()?)))
        .collect()
}

/// Whether the providers of a session that is restored describe the tools the
/// session holds: each provider that opened when the session was accepted
/// opens again, and describes each tool its entry allows as `held` states it.
/// One that describes other tools refuses the turn, since a session's tools
/// are fixed (TOOL-1, TOOL-4).
fn same_tools(
    snapshot: &Snapshot,
    assembled: &Assembled,
    held: &[(ProviderName, ToolDescriptor)],
) -> bool {
    snapshot
        .providers
        .iter()
        .zip(&snapshot.profile.providers)
        .zip(&assembled.states)
        .filter(|((provider, _), _)| provider.state == ProviderState::Opened)
        .all(|((provider, entry), (_, described, _))| {
            let allowed = |name: &harness_records::ToolName| entry.tools.contains(name);
            let mut now: Vec<&ToolDescriptor> = described
                .iter()
                .map(|described| &described.descriptor)
                .filter(|tool| allowed(&tool.name))
                .collect();
            let mut then: Vec<&ToolDescriptor> = held
                .iter()
                .filter(|(name, tool)| name == &provider.name && allowed(&tool.name))
                .map(|(_, tool)| tool)
                .collect();
            now.sort_by(|a, b| a.name.cmp(&b.name));
            then.sort_by(|a, b| a.name.cmp(&b.name));
            now == then && provider.sinks == sinks(described)
        })
}

fn prompt_mismatch() -> Failure {
    configuration_at(
        "prompt_confidentiality",
        "The declared prompt label differs from the session's.",
    )
}

/// The first field in which the parts of two profiles that bear authority
/// differ: the mounts, the policy, the model, and each provider's entry
/// (RUN-5).
fn differing(current: &SnapshotProfile, snapshot: &SnapshotProfile) -> Option<&'static str> {
    [
        ("model", current.model == snapshot.model),
        ("ceiling", current.ceiling == snapshot.ceiling),
        ("enforcement", current.enforcement == snapshot.enforcement),
        (
            "prompt_confidentiality",
            // SPEC-PENDING https://github.com/commonfabric/specs/pull/132
            labels::same_prompt(
                &current.prompt_confidentiality,
                &snapshot.prompt_confidentiality,
            ),
        ),
        ("mounts", current.mounts == snapshot.mounts),
        (
            "working_directory",
            current.working_directory == snapshot.working_directory,
        ),
        ("network", current.network == snapshot.network),
        ("providers", current.providers == snapshot.providers),
        (
            "child_profiles",
            current.child_profiles == snapshot.child_profiles,
        ),
        ("loop_tools", current.loop_tools == snapshot.loop_tools),
    ]
    .into_iter()
    .find_map(|(field, same)| (!same).then_some(field))
}

/// The gateway of a session whose run is ended and not resumed. It sends
/// nothing.
struct NoGateway(ModelSupport);

impl Gateway for NoGateway {
    fn support(&self) -> ModelSupport {
        self.0.clone()
    }

    fn send<'a>(
        &'a self,
        _request: ModelRequest<'a>,
        _parts: &'a dyn Parts,
    ) -> BoxFuture<'a, Result<ModelResponse, GatewayFailure>> {
        Box::pin(async {
            Err(GatewayFailure {
                canceled: false,
                class: Class::interrupted(),
                message: "The session was not restored.".into(),
                detail: None,
                retry_after_ms: None,
                usage: None,
            })
        })
    }
}

fn result_schema(profile: &SnapshotProfile) -> Option<&serde_json::Value> {
    profile.owes.iter().find_map(|owed| match owed {
        ProfileOwed::Result { schema } => Some(schema),
        ProfileOwed::Receipt { .. } => None,
    })
}

/// The loop's tools that a profile offers (AGENT-16). The input of
/// `submit_result` takes the schema of the result the profile owes, so the
/// model is shown the schema and the check of the call's input is the check
/// of the result.
fn loop_tools(profile: &SnapshotProfile) -> impl Iterator<Item = Tool> {
    LoopTool::ALL
        .into_iter()
        .filter(|tool| profile.loop_tools.contains(tool))
        .map(move |tool| {
            let mut descriptor = tool.descriptor();
            if tool == LoopTool::SubmitResult
                && let Some(schema) = result_schema(profile)
            {
                schema_check::embed_result(&mut descriptor.input_schema, schema);
            }
            Tool {
                descriptor,
                source: Source::Loop(tool),
                offered: true,
            }
        })
}

/// Why a session of `profile` is refused for one of its providers' entries,
/// where it is. Under an enforcing mode an unvouched entry and an entry that
/// is labeled by origin state a default label, since the one is joined with
/// every label the provider states and the other is the label of the
/// provider's descriptions: without it an outcome or a description would
/// have no label, and none is taken as public for want of one.
/// `enforce-strict` refuses every unvouched entry, so every label a model's
/// context depends on came from a mediator or from the kernel (TOOL-8,
/// AGENT-33).
fn unlabeled_entry<S>(profile: &Profile<S>) -> Option<Failure> {
    let mode = profile.enforcement;
    if !enforcing(mode) {
        return None;
    }
    profile
        .providers
        .iter()
        .enumerate()
        .find_map(|(index, entry)| {
            let (field, message) = match entry.trust {
                TrustKind::Unvouched if mode == EnforcementMode::EnforceStrict => (
                    "trust",
                    "The profile has an unvouched provider, which `enforce-strict` refuses.",
                ),
                TrustKind::Unvouched if entry.default_label.is_none() => (
                    "default_label",
                    "An unvouched provider of the profile has no default label, which an \
                     enforcing mode requires.",
                ),
                TrustKind::LabeledByOrigin if entry.default_label.is_none() => (
                    "default_label",
                    "A provider of the profile that is labeled by origin has no default label \
                     for its descriptions, which an enforcing mode requires.",
                ),
                _ => return None,
            };
            Some(configuration_at(
                format!("providers.{index}.{field}"),
                message,
            ))
        })
}

/// The label of a description, from what its provider stated and the
/// provider's trust kind. `None` where the kind requires a label and the
/// provider stated none (TOOL-8, TOOL-16).
fn description_label(
    trust: TrustKind,
    stated: Option<&Label>,
    default: Option<&Label>,
) -> Option<Label> {
    match trust {
        TrustKind::Mediator => stated.cloned(),
        // A description has no origin of its own to ingest, so the label
        // the configuration gives the provider stands for it.
        TrustKind::LabeledByOrigin => default.cloned(),
        // An entry with no default label opens no session under an
        // enforcing mode, so there a description always has a label. No
        // description is taken as public for want of one.
        TrustKind::Unvouched => match (stated, default) {
            (Some(stated), Some(default)) => Some(labels::join(stated, default)),
            (Some(label), None) | (None, Some(label)) => Some(label.clone()),
            (None, None) => None,
        },
    }
}

/// Whether a session's model is offered a tool as the provider at `entry`
/// of the profile describes it, and the label of the description. A tool is
/// not offered where its description is above the ceiling or has no label,
/// where it changes something and nothing bounds the change, and where its
/// schema holds a keyword the loop cannot check (AGENT-28, AGENT-29).
pub(crate) fn offering(
    profile: &SnapshotProfile,
    entry: usize,
    described: &DescribedTool,
) -> (bool, Option<Label>) {
    let mode = profile.enforcement;
    let entry = &profile.providers[entry];
    let descriptor = &described.descriptor;
    let label = description_label(
        entry.trust,
        described.label.as_ref(),
        entry.default_label.as_ref(),
    );
    let changes = descriptor.effect != ToolEffect::Read;
    let bounded = entry.trust == TrustKind::Mediator || entry.mediator.is_some();
    let shown = match &label {
        _ if mode == EnforcementMode::Disabled => true,
        Some(label) => !enforcing(mode) || labels::within(label, &profile.ceiling),
        None => !enforcing(mode),
    };
    let offered = shown
        && (!enforcing(mode) || !changes || bounded)
        && schema_check::unsupported(&descriptor.input_schema).is_none();
    (offered, label)
}

/// The tools of a session, with which of them its model is offered, and the
/// conversation's label after their descriptions (AGENT-28, AGENT-29).
fn tools(profile: &SnapshotProfile, assembled: &Assembled) -> Result<(Vec<Tool>, Label), Failure> {
    let mut tools: Vec<Tool> = Vec::new();
    let mut conversation = Label::default();
    for (place, opened) in assembled.providers.iter().enumerate() {
        let entry = &profile.providers[opened.entry];
        let (_, described, _) = &assembled.states[opened.entry];
        // Every tool the entry allows is matched to a descriptor before the
        // session is accepted (RUN-14, TOOL-10).
        let undescribed = entry.tools.iter().position(|allowed| {
            !described
                .iter()
                .any(|described| &described.descriptor.name == allowed)
        });
        if let Some(position) = undescribed {
            return Err(configuration_at(
                format!("providers.{}.tools.{position}", opened.entry),
                "The profile allows a tool its provider does not describe.",
            ));
        }
        for described in described {
            let descriptor = &described.descriptor;
            // The entry lists the tools it allows, and one that lists none
            // allows none (TOOL-4).
            if !entry.tools.contains(&descriptor.name) {
                continue;
            }
            if tools
                .iter()
                .any(|tool| tool.descriptor.name == descriptor.name)
            {
                return Err(configuration(
                    "Two providers of the profile describe a tool of one name.",
                ));
            }
            let (offered, label) = offering(profile, opened.entry, described);
            if offered && let Some(label) = &label {
                conversation = labels::join(&conversation, label);
            }
            tools.push(Tool {
                descriptor: descriptor.clone(),
                source: Source::Provider(place),
                offered,
            });
        }
    }
    for tool in loop_tools(profile) {
        if tools
            .iter()
            .any(|held| held.descriptor.name == tool.descriptor.name)
        {
            return Err(configuration(
                "A provider of the profile describes a tool with the name of one of the loop's.",
            ));
        }
        // A dangling reference in the result could name a field of the
        // wrapper. Check it in its own document as well as the offered tool.
        let unsupported_result = matches!(tool.source, Source::Loop(LoopTool::SubmitResult))
            && result_schema(profile)
                .and_then(schema_check::unsupported)
                .is_some();
        if unsupported_result || schema_check::unsupported(&tool.descriptor.input_schema).is_some()
        {
            return Err(configuration_at(
                "owes",
                "The loop cannot check the schema of the result the profile owes.",
            ));
        }
        tools.push(tool);
    }
    Ok((tools, conversation))
}

/// A prompt part with each payment card number in its words replaced by
/// words that show only its last four digits (AGENT-59, contract E), once
/// its evidence has been accepted over the words as given. A direct
/// command's numbers are kept in `cards` under its capture, and its evidence
/// is minted again over the masked words, with the binding that names the
/// evidence it came from (CFC §8.10.5). A part with no evidence keeps no
/// number.
// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
fn mask(
    content: PartContent,
    evidence: Option<PromptEvidence>,
    cards: &mut Vec<(String, Vec<String>)>,
) -> (PartContent, Option<PromptEvidence>, Option<MaskedWords>) {
    let numbers = content.as_text().map(cards::numbers_in).unwrap_or_default();
    let Some(text) = content.as_text().filter(|_| !numbers.is_empty()) else {
        return (content, evidence, None);
    };
    let masked = PartContent::Text(cards::replaced(text, cards::described));
    let Some(mut evidence) = evidence else {
        return (masked, None, None);
    };
    let Some(capture) = evidence.capture().map(str::to_owned) else {
        return (masked, None, None);
    };
    let digest = masked.digest();
    evidence.influence.0.value_digest = digest.to_bytes();
    cards.push((
        capture.clone(),
        numbers.into_iter().map(|n| n.digits).collect(),
    ));
    let binding = MaskedWords {
        numbers: cards.last().map_or(0, |(_, d)| d.len() as u32),
        capture,
        value_digest: digest,
    };
    (masked, Some(evidence), Some(binding))
}

/// The captures of the accepted prompt bindings (AGENT-50).
fn captures_of(parts: &[RecordedPart]) -> Vec<String> {
    parts
        .iter()
        .filter_map(|part| part.raw.as_ref()?.evidence.as_ref()?.capture())
        .map(str::to_owned)
        .collect()
}

/// The parts the loop accepted as direct commands, each with its label, its
/// evidence's subject and its capture (AGENT-57).
pub(crate) fn commands_of(parts: &[RecordedPart]) -> impl Iterator<Item = Command> + '_ {
    parts.iter().filter_map(|part| {
        if part.role != PromptRole::DirectCommand {
            return None;
        }
        let raw = part.raw.as_ref()?;
        let evidence = raw.evidence.as_ref()?;
        Some(Command {
            words: part.content.as_text()?.to_owned(),
            label: raw.label.clone(),
            subject: evidence.influence.0.subject.clone(),
            capture: evidence.capture()?.to_owned(),
            cards: Vec::new(),
        })
    })
}

/// All accepted prompt bindings, including non-authorizing influences.
pub(crate) fn evidence_of(parts: &[RecordedPart]) -> impl Iterator<Item = PromptEvidence> + '_ {
    parts
        .iter()
        .filter_map(|part| part.raw.as_ref()?.evidence.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Fault,
        config::{Capture, Destinations, Notices, Options, Profiles, Surfaces},
        gateway::Gateways,
        provider::Providers,
        signal::Clock,
    };
    use harness_records::{
        ContextReplacement, CredentialBinding, Destination, Limits, ModelChoice, Notice,
        PromptRole, ProviderEntry, RunOutcome, Timestamp, WireFormat,
    };
    use harness_store::{Store, StoreOptions};

    struct FixedClock;

    impl Clock for FixedClock {
        fn now(&self) -> Timestamp {
            Timestamp(1_000)
        }

        fn at(&self, _time: Timestamp) -> BoxFuture<'static, ()> {
            Box::pin(std::future::pending())
        }
    }

    struct EmptyEnv;

    impl Providers for EmptyEnv {
        fn provider(&self, _entry: &ProviderEntry) -> Result<Arc<dyn Provider>, Fault> {
            Err(Fault {
                boundary: harness_records::Boundary::Caller,
                class: Class::configuration(),
                message: "no providers configured".into(),
                detail: None,
            })
        }
    }

    impl Gateways for EmptyEnv {
        fn gateway(
            &self,
            _choice: &ModelChoice,
            _credential_owner: Option<&str>,
        ) -> Result<Arc<dyn Gateway>, Fault> {
            Ok(Arc::new(NoGateway(ModelSupport {
                adapter: "test".into(),
                format: WireFormat::Responses,
                context_tokens: None,
                native_tools: Vec::new(),
                controls: Vec::new(),
                compacts: false,
                service: Label::default(),
                credential: CredentialBinding {
                    owner: "owner".into(),
                    source: "api-key".into(),
                    account: None,
                },
            })))
        }
    }

    impl Profiles for EmptyEnv {
        fn profile(&self, _name: &ProfileName) -> Option<Profile> {
            None
        }
    }

    impl Surfaces for EmptyEnv {
        fn capture(&self, _session: &SessionId, _evidence: &PromptEvidence) -> Option<Capture> {
            None
        }
    }

    impl Destinations for EmptyEnv {
        fn label(&self, _destination: &Destination) -> Option<Label> {
            None
        }
    }

    impl Notices for EmptyEnv {
        fn notice(&self, _notice: Notice) {}
    }

    #[tokio::test]
    async fn interrupt_removes_tracked_active_deadline_entry() {
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let dir = builder.tempdir().unwrap();
        let store = Store::open(dir.path(), StoreOptions::default()).unwrap();
        let env = Arc::new(EmptyEnv);
        let harness = Harness::new(Setup {
            store,
            providers: env.clone(),
            gateways: env.clone(),
            profiles: env.clone(),
            surfaces: env.clone(),
            destinations: env.clone(),
            notices: env,
            clock: Arc::new(FixedClock),
            options: Options::default(),
        });
        let profile = Profile {
            prompt_confidentiality: None,
            instructions: None,
            model: ModelChoice {
                gateway: "gw".into(),
                model: "m".into(),
                controls: serde_json::Map::new(),
                native_tools: Vec::new(),
            },
            limits: Limits {
                model_requests: 5,
                tool_calls: 5,
                elapsed_ms: 5_000,
                output_bytes: 1024,
                model_attempts: std::num::NonZeroU32::new(1).unwrap(),
                context_tokens: None,
                cost: None,
            },
            ceiling: Label::default(),
            enforcement: EnforcementMode::EnforceExplicit,
            context_replacement: ContextReplacement::Never {},
            providers: Vec::new(),
            loop_tools: vec![LoopTool::Finish],
            child_profiles: Vec::new(),
            mounts: Vec::new(),
            working_directory: "/".into(),
            network: NetworkPosture::None {},
            skills: Vec::new(),
            owes: Vec::new(),
            owed_reminders: None,
            attachments: None,
            idle_ms: None,
            pending_ms: None,
            task: None,
        };
        let opened = harness
            .open(OpenRequest {
                session: SessionId::from("interrupt-cleanup"),
                profile: ProfileChoice::Inline(Box::new(profile)),
                prompt_confidentiality: None,
                idempotency_key: None,
                credential_owner: None,
                attribution: Attribution::default(),
                caller: None,
                workspace: "/workspace".into(),
                salt: Some([1; 32]),
                child_profiles: BTreeMap::new(),
            })
            .await
            .unwrap();
        harness
            .start(
                &opened.session,
                TurnStart {
                    parts: vec![PromptPart {
                        role: PromptRole::Context,
                        content: "go".into(),
                        label: None,
                        evidence: None,
                    }],
                    ..TurnStart::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(lock(&harness.shared.active_deadlines).len(), 1);
        let report = harness.interrupt(&opened.session).await.unwrap();
        assert!(matches!(
            report.outcome,
            RunOutcome::Failed { failure } if failure.class == Class::interrupted()
        ));
        assert!(lock(&harness.shared.active_deadlines).is_empty());
    }
}
