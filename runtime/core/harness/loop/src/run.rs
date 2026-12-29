//! A run: the steps of one turn, from its first model request to its
//! terminal state (AGENT-9 to AGENT-19, AGENT-45 to AGENT-47).
//!
//! What a run knows of itself is a fold of its events. A run that records
//! an event applies it to its state at once, and a run that resumes after
//! its process ended applies the events of its log, so both hold the same
//! state at the same event and go on from it in the same way.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    num::{NonZeroU32, NonZeroU64},
    sync::{Arc, Mutex},
};

use harness_records::{
    AttemptId, AttemptResult, Awaited, CallId, CallResource, Check, ChildRecord, Class, Content,
    ContextReplaced, ContextReplacedRaw, ContextReplacement, CostLimit, DEFAULT_OWED_REMINDERS,
    Decision, DecisionBasis, Digest, Disposition, Ending, EnforcementMode, Event, EventBody,
    EventLabels, Failure, FileRef, FinishInput, InputSummary, Label, LabelRole, LimitName,
    LoopClass, LoopTool, MessageSource, ModelAttempt, ModelCall, ModelMessage, Notice, NoticeBody,
    Owed, PromptEvidence, PromptRole, RESULT_SCHEMA_HEADING, RecordedPart, ReplacementMethod,
    ReportedSources, ResponseId, RunEnded, RunOutcome, RunStatus, SchemaPlace, SessionId,
    ShownOutcome, ShownView, SnapshotProfile, Stamp, StatusChanged, Subject, TerminalReport,
    TerminalState, Timestamp, ToolCallOutcome, ToolCallRaw, ToolCallRecord, TurnMessage, Usage,
    UsageRecord, UsageTotal, Verdict,
    run::{ComparedLabel, ModelMessageRaw},
    usage::UsageSource,
};
use harness_store::{NewEvent, Store, StoreError, digest};
use serde_json::Value;

use crate::{
    calls::Unsettled,
    config::Notices,
    context::Context,
    failure::{self, Step, Stop},
    gateway::{Attachments, ModelRequest, ModelResponse, OfferedTool, Parts, Purpose},
    handles::Handles,
    labels,
    provider::{Fault, Files},
    session::{Flight, Harness, Live, enforcing, evidence_of, lock, owed_result},
    signal::BoxFuture,
    usage,
};

/// How the notice begins that the model is sent at the request after which
/// two remain (AGENT-10).
const LIMIT_NOTICE: &str = "Host turn budget: two model turns remain after this call, and the run \
                            fails if they end without your final response. Stop gathering and finish.";

/// How the notice begins that the model is sent after a blank response
/// (AGENT-17).
const BLANK_NOTICE: &str =
    "Host completion check: the last turn carried no words and no tool call.";

/// What a call's outcome says where the call was never sent because its run
/// ended first.
const NOT_RUN: &str = "The call was not run, because its run ended first.";

/// What a child run holds from the `delegate` call that started it
/// (AGENT-55).
pub(crate) struct Grant {
    /// A child must stop by its parent's active elapsed-time deadline, even
    /// when it starts later.
    pub(crate) active_deadline: u64,
    /// The parent's released prompt bindings.
    pub(crate) bindings: Vec<PromptEvidence>,
    /// The `delegate` call.
    pub(crate) delegate: CallId,
    /// The effect class the `delegate` call passed the gate as: the widest
    /// class the child's profile granted when the child was started.
    pub(crate) class: harness_records::EffectClass,
    /// The limits on cost of the runs above, which the child's cost counts
    /// toward while it goes on (AGENT-10).
    pub(crate) costs: Vec<Arc<SharedCost>>,
}

/// The limit on cost of a run whose children go on. Every run below it adds
/// what it spends, and none makes a request once they have together reached
/// the limit (AGENT-10).
pub(crate) struct SharedCost {
    limit: CostLimit,
    /// What the run and its earlier children had cost when these started.
    before: f64,
    /// What each run below is known to have cost, without its own children.
    below: Mutex<HashMap<SessionId, f64>>,
}

impl SharedCost {
    /// Sets what the run of `session` has cost to that of `records`.
    pub(crate) fn count(&self, session: &SessionId, records: &[UsageRecord]) {
        if let Some(spent) = usage::spent(records, &self.limit.currency) {
            lock(&self.below).insert(session.clone(), spent);
        }
    }

    fn reached(&self) -> bool {
        self.before + lock(&self.below).values().sum::<f64>() >= self.limit.amount
    }
}

/// One tool call of a model's response.
#[derive(Clone)]
pub(crate) struct ResponseCall {
    pub(crate) call: CallId,
    pub(crate) tool: String,
    pub(crate) input: Value,
    pub(crate) summary: InputSummary,
}

/// The last response of a run's model.
pub(crate) struct Response {
    pub(crate) id: ResponseId,
    /// The time of the event that holds the response (AGENT-47).
    pub(crate) time: Timestamp,
    /// The conversation's label as it stood at the response (AGENT-29).
    pub(crate) conversation: Label,
    pub(crate) label_assumed: bool,
    pub(crate) text: Option<String>,
    pub(crate) calls: Vec<ResponseCall>,
    /// How many of the calls have an outcome. Outcomes are recorded in the
    /// order of the calls, so these are the first ones.
    pub(crate) outcomes: usize,
}

/// What a run knows of itself, folded from its events.
#[derive(Default)]
pub(crate) struct RunState {
    /// When the turn started.
    pub(crate) started: Option<Timestamp>,
    /// The turn's released prompt bindings (AGENT-54).
    pub(crate) bindings: Vec<PromptEvidence>,
    /// The evidence of the parts a caller added that no response of the
    /// model has followed yet, each with the position of its event. A
    /// command authorizes the calls of a response to a request that held
    /// it, and of no earlier one (RUN-7, AGENT-30).
    pub(crate) arrived: Vec<(u64, PromptEvidence)>,
    /// The position of the last `turn.message` event of a caller the run
    /// has taken.
    pub(crate) last_message: Option<u64>,
    /// The receipts the run's outcomes have supplied (AGENT-15).
    pub(crate) receipts: HashSet<String>,
    /// How many responses the run's model has given.
    pub(crate) step: u64,
    /// The failed attempts of the request in flight (AGENT-17).
    pub(crate) failed_attempts: u32,
    /// The attempts to replace the context since it was last replaced.
    pub(crate) summary_attempts: u32,
    /// The step whose attempt to replace the context failed last.
    pub(crate) replacement_failed: Option<u64>,
    pub(crate) response: Option<Response>,
    /// How many tool calls have an outcome.
    pub(crate) calls: u64,
    /// What the profile's limit on output bytes counts: the bytes of the
    /// text of the model's messages and of the inputs of its calls. What a
    /// tool returned is not the model's output and is not counted
    /// (AGENT-10).
    pub(crate) output_bytes: u64,
    pub(crate) usage: Vec<UsageRecord>,
    pub(crate) children: Vec<ChildRecord>,
    pub(crate) resources: Vec<CallResource>,
    pub(crate) sources: ReportedSources,
    /// The result the model submitted (AGENT-16).
    pub(crate) result: Option<Value>,
    /// How the model ended the turn.
    pub(crate) finish: Option<FinishInput>,
    /// What the tools the run called have made it owe (AGENT-15).
    pub(crate) owed: Vec<Owed>,
    /// How many times the model was reminded of what the run owes.
    pub(crate) reminders: u32,
    /// The step after whose response the model was last reminded.
    pub(crate) reminded_at: u64,
    /// Whether the model was told that two requests remain.
    pub(crate) warned: bool,
    /// The step whose blank response the model was told of (AGENT-17).
    pub(crate) blank_noticed_at: Option<u64>,
    pub(crate) awaiting: Vec<Awaited>,
    /// When the run began to wait on each call that was pending, from which
    /// the call's deadline is counted, also after a resume (TOOL-12).
    pub(crate) awaited_since: Vec<(CallId, Timestamp)>,
    /// Whether a request to cancel the run is stored (AGENT-18).
    pub(crate) cancel_requested: bool,
    /// The attempt whose destinations the run last recorded a decision
    /// about, so that a resumed run does not record it again (AGENT-47).
    pub(crate) destination_decided: Option<AttemptId>,
}

/// Whether an attempt or a response belongs to a replacement of context and
/// not to a step.
fn of_summary(id: &str) -> bool {
    id.rsplit('-')
        .next()
        .is_some_and(|last| last.starts_with('x'))
}

impl RunState {
    pub(crate) fn open_calls(&self) -> bool {
        self.response
            .as_ref()
            .is_some_and(|response| response.outcomes < response.calls.len())
    }

    /// Takes one event of the run. `owes` returns what a tool's descriptor
    /// says a call of it makes the run owe, and `read` returns the content
    /// of an input.
    fn apply(
        &mut self,
        event: &Event,
        owes: &dyn Fn(&str) -> Vec<Owed>,
        read: &dyn Fn(&Content) -> Result<Value, String>,
    ) -> Result<(), String> {
        match &event.body {
            EventBody::TurnStarted(started) => {
                self.started = Some(event.time);
                self.bindings.extend(evidence_of(&started.parts));
            }
            EventBody::TurnMessage(message) => match message.source {
                MessageSource::Caller => {
                    self.last_message = Some(event.position);
                    self.arrived.extend(
                        evidence_of(&message.parts).map(|evidence| (event.position, evidence)),
                    );
                }
                MessageSource::Loop => {
                    for note in &message.parts {
                        match note.content.as_text() {
                            Some(text) if text.starts_with(LIMIT_NOTICE) => self.warned = true,
                            Some(text) if text.starts_with(BLANK_NOTICE) => {
                                self.blank_noticed_at = Some(self.step);
                            }
                            _ => {
                                self.reminders += 1;
                                self.reminded_at = self.step;
                            }
                        }
                    }
                }
            },
            EventBody::ModelAttempt(attempt) => {
                let failed = matches!(attempt.result, AttemptResult::Failed { .. });
                if of_summary(attempt.attempt.as_str()) {
                    self.summary_attempts += 1;
                    if failed {
                        self.replacement_failed = Some(self.step);
                    }
                } else if failed {
                    self.failed_attempts += 1;
                }
            }
            EventBody::ContextReplaced(_) => self.summary_attempts = 0,
            // A request to cancel is of a turn's run, and one that names
            // none is not a record the loop wrote (AGENT-18). The schema
            // leaves the envelope's turn and run optional for every kind,
            // so the loop checks it where it reads the event.
            EventBody::CancelRequested(_) if event.turn.is_none() || event.run.is_none() => {
                return Err("a request to cancel names no turn or no run".into());
            }
            EventBody::CancelRequested(_) => self.cancel_requested = true,
            EventBody::Decision(Decision {
                subject: Subject::ModelRequest(attempt),
                ..
            }) => self.destination_decided = Some(attempt.clone()),
            EventBody::ModelMessage(message) if !of_summary(message.response.as_str()) => {
                let raw = message
                    .raw
                    .as_ref()
                    .filter(|raw| raw.inputs.len() == message.calls.len())
                    .ok_or("a model's message lacks the inputs of its calls")?;
                let mut calls = Vec::with_capacity(message.calls.len());
                for (call, input) in message.calls.iter().zip(&raw.inputs) {
                    calls.push(ResponseCall {
                        call: call.call.clone(),
                        tool: call.tool.clone(),
                        input: read(input)?,
                        summary: call.input.clone(),
                    });
                }
                if let Some(through) = raw.through {
                    let held = self
                        .arrived
                        .iter()
                        .take_while(|(position, _)| *position < through)
                        .count();
                    self.bindings
                        .extend(self.arrived.drain(..held).map(|(_, evidence)| evidence));
                }
                self.step += 1;
                self.failed_attempts = 0;
                // A `finish` call that a caller's message overtook ended
                // nothing: the model was sent the message, and this response
                // says how the turn goes on (AGENT-11).
                self.finish = None;
                self.output_bytes += message.text.as_ref().map_or(0, String::len) as u64
                    + message
                        .calls
                        .iter()
                        .map(|call| call.input.bytes)
                        .sum::<u64>();
                self.response = Some(Response {
                    id: message.response.clone(),
                    time: event.time,
                    label_assumed: event
                        .labels
                        .as_ref()
                        .is_none_or(|labels| labels.label_assumed),
                    conversation: event
                        .labels
                        .as_ref()
                        .map(|labels| labels.conversation.clone())
                        .unwrap_or_default(),
                    text: message.text.clone(),
                    calls,
                    outcomes: 0,
                });
            }
            EventBody::ToolCallOutcome(outcome) => {
                let record = &outcome.record;
                self.calls += 1;
                if let Some(response) = &mut self.response
                    && response.id == record.response
                {
                    response.outcomes = response.outcomes.max(record.ordinal as usize + 1);
                }
                self.receipts.extend(record.receipts.iter().cloned());
                let raw = outcome.raw.as_ref();
                self.resources.extend(call_resources(outcome));
                self.sources.add(
                    outcome,
                    event.labels.as_ref().and_then(|l| l.event.as_ref()),
                );
                if record.outcome.disposition != Disposition::Ok {
                    return Ok(());
                }
                for owed in owes(&record.tool) {
                    if !self.owed.contains(&owed) {
                        self.owed.push(owed);
                    }
                }
                // The loop's own tools change the run's state, and their
                // inputs say how.
                if record.provider.is_none()
                    && let Some(raw) = raw
                {
                    if record.tool == LoopTool::name(LoopTool::Finish) {
                        self.finish = serde_json::from_value(read(&raw.input)?).ok();
                    } else if record.tool == LoopTool::name(LoopTool::SubmitResult) {
                        self.result = read(&raw.input)?.get("result").cloned();
                    }
                }
            }
            EventBody::ChildStarted(started) => {
                if !self
                    .children
                    .iter()
                    .any(|child| child.call == started.child.call)
                {
                    self.children.push(started.child.clone());
                }
            }
            EventBody::ChildCompleted(completed) => {
                match self
                    .children
                    .iter_mut()
                    .find(|child| child.call == completed.child.call)
                {
                    Some(child) => *child = completed.child.clone(),
                    None => self.children.push(completed.child.clone()),
                }
            }
            EventBody::Usage(record) => self.usage.push(record.clone()),
            EventBody::StatusChanged(changed) => {
                self.awaiting = match &changed.status {
                    RunStatus::Awaiting { awaited } => awaited.clone(),
                    _ => Vec::new(),
                };
                for awaited in &self.awaiting {
                    if !self
                        .awaited_since
                        .iter()
                        .any(|(call, _)| *call == awaited.call)
                    {
                        self.awaited_since.push((awaited.call.clone(), event.time));
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// The files of a session, as an adapter and a provider read and write
/// them (AGENT-48).
pub(crate) struct SessionFiles {
    pub(crate) store: harness_store::Store,
    pub(crate) session: SessionId,
}

fn file_fault(error: harness_store::StoreError) -> Fault {
    Fault {
        boundary: harness_records::Boundary::Store,
        class: LoopClass::Store.into(),
        message: "A file of the session could not be read or written.".into(),
        detail: Some(error.to_string()),
    }
}

impl Attachments for SessionFiles {
    fn read(&self, digest: &Digest) -> Result<Vec<u8>, Fault> {
        self.store
            .read_file(&self.session, digest)
            .map_err(file_fault)
    }
}

impl Files for SessionFiles {
    fn put(
        &self,
        bytes: Vec<u8>,
        media_type: Option<String>,
    ) -> BoxFuture<'_, Result<FileRef, Fault>> {
        Box::pin(async move {
            self.store
                .put_file(&self.session, bytes, media_type)
                .await
                .map_err(file_fault)
        })
    }

    fn read(&self, digest: &Digest) -> Result<Vec<u8>, Fault> {
        self.store
            .read_file(&self.session, digest)
            .map_err(file_fault)
    }
}

/// The files of a session as one call of a tool may use them. The call
/// reads only the files it was passed by handle and those its provider's
/// instance stored in the session; any other digest is refused as one the
/// session does not hold (AGENT-48).
pub(crate) struct CallFiles<'a> {
    pub(crate) selects: bool,
    pub(crate) clock: &'a dyn crate::Clock,
    pub(crate) assumed: bool,
    pub(crate) provider: &'a harness_records::ProviderName,
    pub(crate) run: &'a harness_records::RunId,
    pub(crate) files: &'a SessionFiles,
    pub(crate) passed: BTreeSet<Digest>,
    pub(crate) stored: &'a Mutex<BTreeSet<Digest>>,
}

impl crate::Observations for CallFiles<'_> {
    fn now(&self) -> Timestamp {
        self.clock.now()
    }

    fn label_assumed(&self) -> bool {
        self.assumed
    }

    fn visit(&self, visitor: &mut dyn FnMut(crate::Observation<'_>) -> bool) -> Result<(), Fault> {
        if !self.selects {
            return Ok(());
        }
        let SessionFiles { store, session } = self.files;
        let mut end = store
            .session(session)
            .map_err(file_fault)?
            .map_or(0, |s| s.next_position);
        while end > 0 {
            let from = end.saturating_sub(32);
            let events = store
                .events(session, from, end - from)
                .map_err(file_fault)?;
            end = from;
            for event in events.into_iter().rev() {
                let Some(run) = &event.run else {
                    continue;
                };
                if run != self.run {
                    return Ok(());
                }
                let EventBody::ToolCallOutcome(out) = event.body else {
                    continue;
                };
                if out.record.provider.as_ref() != Some(self.provider)
                    || out.record.outcome.disposition != Disposition::Ok
                {
                    continue;
                }
                let Some(view) = out.record.outcome.view else {
                    continue;
                };
                let Some(ToolCallRaw {
                    label: Some(label),
                    outcome: Some(returned),
                    ..
                }) = out.raw
                else {
                    continue;
                };
                let (Some(origin), Some(raw)) = (returned.origin, returned.raw) else {
                    continue;
                };
                let value = match raw {
                    Content::Inline(value) => value,
                    Content::File(file) => {
                        if file.media_type.as_deref() != Some("application/json") {
                            continue;
                        }
                        let bytes = store.read_file(session, &file.digest).map_err(file_fault)?;
                        let Ok(value) = serde_json::from_slice(&bytes) else {
                            continue;
                        };
                        value
                    }
                };
                if visitor(crate::Observation {
                    tool: &out.record.tool,
                    shown: &view,
                    label: event
                        .labels
                        .as_ref()
                        .and_then(|l| l.event.as_ref())
                        .unwrap_or(&label),
                    origin: &origin,
                    raw: &value,
                }) {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

impl Files for CallFiles<'_> {
    fn put(
        &self,
        bytes: Vec<u8>,
        media_type: Option<String>,
    ) -> BoxFuture<'_, Result<FileRef, Fault>> {
        Box::pin(async move {
            let file = Files::put(self.files, bytes, media_type).await?;
            lock(self.stored).insert(file.digest.clone());
            Ok(file)
        })
    }

    fn read(&self, digest: &Digest) -> Result<Vec<u8>, Fault> {
        if !self.passed.contains(digest) && !lock(self.stored).contains(digest) {
            return Err(file_fault(harness_store::StoreError::MissingFile {
                session: self.files.session.clone(),
                digest: digest.clone(),
            }));
        }
        Files::read(self.files, digest)
    }
}

/// The usage records of a session's runs and of those of its children, at any
/// depth, by session.
pub(crate) fn recorded_usage(
    store: &Store,
    session: &SessionId,
) -> Result<Vec<(SessionId, Vec<UsageRecord>)>, StoreError> {
    let mut usage = Vec::new();
    let mut sessions = vec![session.clone()];
    while let Some(session) = sessions.pop() {
        let mut records = Vec::new();
        for event in store.events(&session, 0, u64::MAX >> 1)? {
            if let EventBody::Usage(record) = event.body {
                records.push(record);
            }
        }
        sessions.extend(store.children(&session)?);
        usage.push((session, records));
    }
    Ok(usage)
}

/// Sends the parts of a response in progress to the callers that follow
/// the run (AGENT-25).
struct AttemptParts<'a> {
    notices: &'a dyn Notices,
    session: &'a SessionId,
    run: &'a harness_records::RunId,
    attempt: &'a AttemptId,
    /// Whether some part of the response has arrived.
    arrived: std::sync::atomic::AtomicBool,
}

impl Parts for AttemptParts<'_> {
    fn arrived(&self) {
        self.arrived
            .store(true, std::sync::atomic::Ordering::Release);
    }

    fn text(&self, text: &str) {
        self.notices.notice(Notice {
            session: self.session.clone(),
            run: self.run.clone(),
            body: NoticeBody::ModelPart {
                attempt: self.attempt.clone(),
                text: text.into(),
            },
        });
    }
}

/// A run in the task that carries it forward.
pub(crate) struct Run {
    pub(crate) h: Harness,
    pub(crate) live: Arc<Live>,
    pub(crate) flight: Arc<Flight>,
    pub(crate) files: SessionFiles,
    pub(crate) context: Context,
    pub(crate) state: RunState,
    pub(crate) handles: Handles,
    pub(crate) offered: Vec<OfferedTool>,
    pub(crate) grant: Option<Grant>,
    /// Whether the open calls of the last response were recorded before
    /// this task took the run, so that any of them may have started
    /// (AGENT-47).
    pub(crate) resumed: bool,
    /// The position after the last `turn.message` event whose parts the
    /// request being made holds, where it holds any that no earlier request
    /// held (RUN-7).
    through: Option<u64>,
    /// When the limit on the run's active elapsed time is reached (AGENT-10),
    /// measured on [`Clock::active_ms`] so system sleep does not expire runs.
    pub(crate) active_deadline: u64,
    /// The usage of each child that has ended, with its own children's.
    pub(crate) child_usage: HashMap<SessionId, UsageTotal>,
    /// What each child that has ended is known to have cost, in the currency
    /// of the profile's limit on cost.
    child_spent: HashMap<SessionId, Option<f64>>,
    /// The calls the run ended before recording.
    pub(crate) unsettled: Vec<Unsettled>,
    /// The events the run has made and not yet appended.
    pending: Vec<NewEvent>,
    /// The events of the attempt that fails the run. They are appended with
    /// the run's terminal event, so no log holds the one without the other,
    /// and a run that is resumed sends no request again that had failed it
    /// (AGENT-17, AGENT-47).
    last_attempt: Vec<NewEvent>,
    /// Whether the run was about to complete when a caller's message was
    /// found that no request had held, so that the next step is a request
    /// (AGENT-11).
    overtaken: bool,
}

/// The identifier of a tool call: derived from the run's identifier, the
/// response's, and the call's ordinal, so a response handled twice yields
/// the same identifiers (AGENT-12).
fn call_id(run: &str, response: &str, ordinal: usize) -> CallId {
    let derived = digest(format!("{run}\n{response}\n{ordinal}").as_bytes());
    CallId(format!("call-{}", &derived.as_str()[..24]))
}

impl Run {
    /// Reads a run in flight from the store: the session's context from its
    /// last replacement on, and the run's own events.
    pub(crate) fn load(
        h: Harness,
        live: Arc<Live>,
        flight: Arc<Flight>,
        grant: Option<Grant>,
    ) -> Result<Self, Failure> {
        let store = h.setup().store.clone();
        let stored = store
            .session(&live.id)
            .map_err(failure::store)?
            .ok_or_else(|| failure::corrupt("the session is not stored"))?;
        let files = SessionFiles {
            store: store.clone(),
            session: live.id.clone(),
        };
        crate::observe(crate::Work::Load);
        let mut run = Self {
            handles: Handles::new(store.clone(), live.id.clone(), live.salt),
            offered: live.offered(),
            context: Context::default(),
            state: RunState::default(),
            grant,
            resumed: false,
            overtaken: false,
            through: None,
            active_deadline: 0,
            child_usage: HashMap::new(),
            child_spent: HashMap::new(),
            unsettled: Vec::new(),
            pending: Vec::new(),
            last_attempt: Vec::new(),
            files,
            h,
            live,
            flight,
        };
        let events = store.context_events(&run.live.id).map_err(failure::store)?;
        let replacement = events
            .iter()
            .position(|event| matches!(event.body, EventBody::ContextReplaced(_)))
            .unwrap_or(0);
        let mut next = stored.run_from;
        for (index, event) in events.into_iter().enumerate() {
            if event.position > next {
                for missing in store
                    .events(&run.live.id, next, event.position - next)
                    .map_err(failure::store)?
                {
                    run.fold(&missing).map_err(failure::corrupt)?;
                }
            }
            // A retained response releases prompts in their original order
            // even on later turns. Its calls and text are already summarized.
            if index < replacement
                && let EventBody::ModelMessage(message) = &event.body
            {
                let through = message
                    .raw
                    .as_ref()
                    .and_then(|raw| raw.through)
                    .ok_or_else(|| {
                        failure::corrupt("a retained response lacks its prompt position")
                    })?;
                run.context.release(through);
            } else {
                run.context
                    .apply(&event, &|content| run.files.value(content))
                    .map_err(failure::corrupt)?;
            }
            if event.position >= next {
                run.fold(&event).map_err(failure::corrupt)?;
                next = event.position + 1;
            }
        }
        run.resumed = run.state.open_calls();
        run.active_deadline = run.flight.active_deadline;
        if let Some(grant) = &run.grant {
            run.active_deadline = run.active_deadline.min(grant.active_deadline);
        }
        Ok(run)
    }

    fn fold(&mut self, event: &Event) -> Result<(), String> {
        let live = &self.live;
        let files = &self.files;
        self.state.apply(
            event,
            &|tool| {
                live.tool(tool)
                    .map_or_else(Vec::new, |tool| tool.descriptor.owes)
            },
            &|content| files.value(content),
        )?;
        match &event.body {
            EventBody::StatusChanged(changed) => {
                lock(&self.flight.view).status = changed.status.clone();
            }
            EventBody::Usage(_) => {
                for cost in self.grant.iter().flat_map(|grant| &grant.costs) {
                    cost.count(&self.live.id, &self.state.usage);
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(crate) fn now(&self) -> Timestamp {
        self.h.setup().clock.now()
    }

    pub(crate) fn active_ms(&self) -> u64 {
        self.h.setup().clock.active_ms()
    }

    /// Remaining active elapsed-time budget in milliseconds.
    pub(crate) fn remaining_ms(&self) -> u64 {
        self.active_deadline.saturating_sub(self.active_ms())
    }

    /// Wall-clock deadline given to a tool provider for a call starting now.
    pub(crate) fn call_deadline(&self) -> Timestamp {
        Timestamp(self.now().0.saturating_add(self.remaining_ms()))
    }

    #[cfg(feature = "faults")]
    pub(crate) fn has(&self, defect: crate::config::Defect) -> bool {
        self.h.setup().options.defect == Some(defect)
    }

    pub(crate) fn mode(&self) -> EnforcementMode {
        self.live.mode()
    }

    pub(crate) fn conversation(&self) -> Label {
        lock(&self.live.conversation).clone()
    }

    /// Joins a label into the conversation's, which only grows (AGENT-28).
    pub(crate) fn raise(&self, label: &Label) {
        let mut conversation = lock(&self.live.conversation);
        *conversation = labels::join(&conversation, label);
    }

    /// The slots that influenced this response, inherited on delegation.
    pub(crate) fn bindings(&self) -> &[PromptEvidence] {
        match &self.grant {
            Some(grant) => &grant.bindings,
            None => &self.state.bindings,
        }
    }

    /// Only verified direct commands authorize calls (AGENT-30, AGENT-55).
    pub(crate) fn evidence(&self) -> Vec<PromptEvidence> {
        self.bindings()
            .iter()
            .filter(|e| e.influence.0.role == PromptRole::DirectCommand.into())
            .cloned()
            .collect()
    }

    /// Adds an event to those the run appends next. `label` is the label of
    /// the prompt part or the model view the event holds.
    pub(crate) fn push(&mut self, body: EventBody, label: Option<Label>) {
        self.pending.push(NewEvent {
            time: self.now(),
            turn: Some(self.flight.turn.clone()),
            run: Some(self.flight.run.clone()),
            body,
            labels: Some(EventLabels {
                label_assumed: self.live.assumed(),
                event: label,
                conversation: self.conversation(),
            }),
        });
    }

    /// Appends the events the run has made, in one append, and applies each
    /// to the run's state and to the context. They are recorded and not yet
    /// durable.
    pub(crate) fn flush(&mut self) -> Step<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let events = std::mem::take(&mut self.pending);
        let recorded = self.h.setup().store.record(&self.live.id, events)?;
        self.apply_recorded(&recorded)
    }

    fn apply_recorded(&mut self, recorded: &[Event]) -> Step<()> {
        for event in recorded {
            let applied = self.fold(event).and_then(|()| {
                let files = &self.files;
                self.context.apply(event, &|content| files.value(content))
            });
            applied.map_err(|what| Stop::Fail(failure::corrupt(what)))?;
        }
        Ok(())
    }

    /// Waits until everything the run has recorded is durable (AGENT-46).
    pub(crate) async fn sync(&mut self) -> Step<()> {
        // Queue the barrier immediately after the append. Folding the
        // events can overlap the writer, but dispatch still waits for it.
        let store = &self.h.setup().store;
        let recorded = if self.pending.is_empty() {
            Vec::new()
        } else {
            store.record(&self.live.id, std::mem::take(&mut self.pending))?
        };
        let committed = store.sync();
        self.apply_recorded(&recorded)?;
        committed.await?;
        Ok(())
    }

    /// Waits for `future`, and stops waiting when the run is canceled or
    /// reaches the limit on its active elapsed time (AGENT-10, AGENT-18).
    pub(crate) async fn attend<T>(&self, future: impl Future<Output = T>) -> Step<T> {
        tokio::select! {
            biased;
            () = self.flight.canceled.canceled() => Err(Stop::Cancel),
            () = self.h.setup().clock.at_active(self.active_deadline) => {
                Err(Stop::Fail(failure::limit(LimitName::ElapsedTime)))
            }
            value = future => Ok(value),
        }
    }

    /// The summary of an input for an event that callers follow: its first
    /// bytes, within the bound (AGENT-51).
    pub(crate) fn summary(&self, input: &Value) -> InputSummary {
        let whole = input.to_string();
        let bound = self.h.setup().options.input_summary_bytes;
        let mut end = whole.len().min(bound as usize);
        while !whole.is_char_boundary(end) {
            end -= 1;
        }
        InputSummary {
            text: whole[..end].into(),
            bytes: whole.len() as u64,
            bound,
        }
    }

    /// A value as a raw record holds it: in the event's row, or as a file
    /// of the session where it is too large for one (AGENT-48).
    pub(crate) async fn content(&self, value: &Value) -> Step<Content> {
        let bytes = serde_json::to_vec(value)
            .map_err(|error| Stop::Fail(failure::corrupt(error.to_string())))?;
        if bytes.len() as u64 <= self.h.setup().options.inline_bytes {
            return Ok(Content::Inline(value.clone()));
        }
        self.json_file(bytes).await
    }

    /// Stores an already encoded JSON value above the inline limit.
    pub(crate) async fn json_file(&self, bytes: Vec<u8>) -> Step<Content> {
        let file = self
            .files
            .store
            .put_file(&self.live.id, bytes, Some("application/json".into()))
            .await?;
        Ok(Content::File(file))
    }

    /// Carries the run to its terminal state and returns the report, which
    /// is durable. An error means the store failed, and the run has no
    /// terminal state.
    pub(crate) async fn execute(mut self) -> Result<TerminalReport, Failure> {
        self.status(RunStatus::Running);
        if self.state.cancel_requested {
            // The request to cancel was stored by a process that ended
            // before the run did. The run is canceled and not continued
            // (AGENT-18). Its open calls and its children take the signal
            // as they do in the process that accepted the request.
            self.flight.canceled.cancel();
        }
        loop {
            let outcome = match self.steps().await {
                Ok(outcome) => outcome,
                Err(Stop::Fail(failure)) => RunOutcome::Failed { failure },
                Err(Stop::Cancel) => RunOutcome::Cancelled,
                Err(Stop::Store(failure)) => return Err(failure),
            };
            if let Some(report) = self.end(outcome, true).await? {
                return Ok(report);
            }
            self.overtaken = true;
        }
    }

    /// Ends the run as failed with the class `interrupted` (RUN-25).
    /// `differs` is the field of the session's snapshot for which the
    /// session was refused a restore, where it was. `restored` says whether
    /// the session holds its providers. A canceled run ends as `cancelled`.
    pub(crate) async fn interrupt(
        mut self,
        differs: Option<&'static str>,
        restored: bool,
    ) -> Result<TerminalReport, Failure> {
        let message = match differs {
            None => "The run was in flight when its process ended, and it was not resumed.".into(),
            Some(field) => format!(
                "The run was in flight when its process ended, and its session could not be \
                 restored: its snapshot's `{field}` differs."
            ),
        };
        let interrupted = RunOutcome::Failed {
            failure: Failure {
                field: differs.map(Into::into),
                ..failure::failure(
                    Class::interrupted(),
                    harness_records::Boundary::Configuration,
                    message,
                )
            },
        };
        // A superseded run asks no provider for an outcome (RUN-27).
        let ask = restored && !self.flight.canceled.superseded();
        self.end(interrupted, ask)
            .await?
            .ok_or_else(|| failure::corrupt("a failed run did not end"))
    }

    fn status(&self, status: RunStatus) {
        lock(&self.flight.view).status = status;
    }

    /// Repeats a step until the model's response holds no tool call, a loop
    /// tool ends the turn, or a limit ends the run (AGENT-11).
    async fn steps(&mut self) -> Step<RunOutcome> {
        loop {
            if self.flight.canceled.is_canceled() {
                return Err(Stop::Cancel);
            }
            // The limit is on what the model wrote, so a run that is resumed
            // after the response that passed it is at the limit too.
            if self.state.output_bytes > self.live.profile().limits.output_bytes {
                return Err(Stop::Fail(failure::limit(LimitName::OutputBytes)));
            }
            if self.state.open_calls() {
                self.calls().await?;
            }
            if !std::mem::take(&mut self.overtaken)
                && let Some(outcome) = self.after_step()?
            {
                return Ok(outcome);
            }
            self.request().await?;
        }
    }

    /// Whether a caller's message is stored that no request has held: one
    /// the run read from its log, or one that arrived since its last
    /// request (AGENT-11).
    pub(crate) fn unsent_message(&self) -> bool {
        self.context.has_queued() || !lock(&self.flight.inbox).is_empty()
    }

    /// What the run still owes: what its profile and the tools it called
    /// declared, less the result it was given and the receipts its outcomes
    /// supplied (AGENT-15).
    pub(crate) fn owed(&self) -> Vec<Owed> {
        let mut owed: Vec<Owed> = Vec::new();
        for item in self.declared() {
            let supplied = match &item {
                Owed::Result { .. } => self.state.result.is_some(),
                Owed::Receipt { name } => self.state.receipts.contains(name),
            };
            if !supplied && !owed.contains(&item) {
                owed.push(item);
            }
        }
        owed
    }

    /// What the run's profile and the tools it called declared (AGENT-15).
    pub(crate) fn declared(&self) -> impl Iterator<Item = Owed> {
        self.live
            .profile()
            .owes
            .iter()
            .cloned()
            .map(Owed::from)
            .chain(self.state.owed.iter().cloned())
    }

    /// Decides, after a step, whether the run has ended (AGENT-11,
    /// AGENT-15, AGENT-16).
    fn after_step(&mut self) -> Step<Option<RunOutcome>> {
        if let Some(finish) = &self.state.finish {
            // Each ending completes the run, and the report says which. A
            // model that gives up has not failed the harness (AGENT-16).
            return Ok(Some(RunOutcome::Completed {
                result: self.state.result.clone(),
                message: Some(finish.message.clone()),
                ending: finish.how,
            }));
        }
        let Some(response) = &self.state.response else {
            return Ok(None);
        };
        let stopped = response.calls.is_empty();
        // A model whose result was accepted may have nothing left to say.
        if stopped && self.state.result.is_none() && blank(response.text.as_deref()) {
            return self.after_blank();
        }
        if !stopped
            && (self.state.result.is_none()
                || self.live.profile().loop_tools.contains(&LoopTool::Finish)
                || self.unsent_message())
        {
            return Ok(None);
        }
        let owed = self.owed();
        if owed.is_empty() {
            return Ok(Some(RunOutcome::Completed {
                result: self.state.result.clone(),
                message: response.text.clone(),
                ending: Ending::Completed,
            }));
        }
        // Only remind the model when it stops while it still owes something.
        if !stopped || self.state.reminded_at == self.state.step {
            return Ok(None);
        }
        let allowed = self
            .live
            .profile()
            .owed_reminders
            .unwrap_or(DEFAULT_OWED_REMINDERS);
        if self.state.reminders >= allowed {
            return Err(Stop::Fail(failure::owed(owed)));
        }
        self.note(owed_text(&owed))?;
        Ok(None)
    }

    /// The tool a model that said nothing is to call: `submit_result` where
    /// the run owes a result, and `finish` otherwise. None where that tool is
    /// not offered.
    fn ending_tool(&self) -> Option<LoopTool> {
        let offered = &self.live.profile().loop_tools;
        let owes_result = self
            .owed()
            .iter()
            .any(|owed| matches!(owed, Owed::Result { .. }));
        if owes_result && offered.contains(&LoopTool::SubmitResult) {
            return Some(LoopTool::SubmitResult);
        }
        offered
            .contains(&LoopTool::Finish)
            .then_some(LoopTool::Finish)
    }

    /// What the model is told at the request after which two remain. Only a
    /// run that is offered `submit_result`, and whose result is still to
    /// come, is told to call it. Its acceptance ends a run that is not also
    /// offered `finish` and owes no receipt.
    fn limit_text(&self) -> String {
        let offered = &self.live.profile().loop_tools;
        let submit = if !offered.contains(&LoopTool::SubmitResult) || self.state.result.is_some() {
            ""
        } else if offered.contains(&LoopTool::Finish)
            || (self.owed().iter()).any(|owed| matches!(owed, Owed::Receipt { .. }))
        {
            " Call submit_result on the next turn."
        } else {
            " Call submit_result on the next turn; an accepted result ends the run."
        };
        format!(
            "{LIMIT_NOTICE}{submit} This notice applies only to this user turn; subsequent user \
             requests have a fresh budget."
        )
    }

    /// Goes on after a step whose response held no text and no tool call.
    /// The model is told so once in a run, and a second such response fails
    /// the run, as one does that used the last of its model requests
    /// (AGENT-17).
    fn after_blank(&mut self) -> Step<Option<RunOutcome>> {
        // A run that is resumed here told the model before its process ended.
        if self.state.blank_noticed_at == Some(self.state.step) {
            return Ok(None);
        }
        let may_ask = self.state.step < self.live.profile().limits.model_requests;
        match self.ending_tool() {
            Some(tool) if may_ask && self.state.blank_noticed_at.is_none() => {
                self.note(format!(
                    "{BLANK_NOTICE} Call {} with the answer, or with why it cannot be given.",
                    tool.name()
                ))?;
                Ok(None)
            }
            _ => Err(Stop::Fail(failure::empty_response())),
        }
    }

    /// Records a note of the loop's own, which the model receives as
    /// context with its next request.
    fn note(&mut self, text: String) -> Step<()> {
        self.push(
            EventBody::TurnMessage(TurnMessage {
                source: MessageSource::Loop,
                parts: vec![RecordedPart {
                    role: PromptRole::Context,
                    content: text.into(),
                    raw: None,
                }],
            }),
            None,
        );
        self.flush()
    }

    /// Takes the parts that arrived for the run since its last request.
    /// Each is an event already, recorded when it arrived, so a run resumed
    /// from the log finds the same parts there (RUN-7).
    fn deliver(&mut self) -> Step<()> {
        let arrived = std::mem::take(&mut *lock(&self.flight.inbox));
        for event in &arrived {
            // The log this run was read from may hold the event already.
            if self
                .state
                .last_message
                .is_some_and(|last| last >= event.position)
            {
                continue;
            }
            let applied = self.fold(event).and_then(|()| {
                let files = &self.files;
                self.context.apply(event, &|content| files.value(content))
            });
            applied.map_err(|what| Stop::Fail(failure::corrupt(what)))?;
        }
        self.through = self.context.queued_through();
        Ok(())
    }

    /// What the run and its children are known to have cost in `currency`,
    /// which is what the profile's limit on cost counts (AGENT-10).
    fn spent(&mut self, currency: &str) -> Step<Option<f64>> {
        let mut known: Vec<f64> = usage::spent(&self.state.usage, currency)
            .into_iter()
            .collect();
        for child in &self.state.children {
            if child.state.is_none() {
                continue;
            }
            let spent = match self.child_spent.get(&child.session) {
                Some(spent) => *spent,
                None => {
                    let recorded = recorded_usage(&self.h.setup().store, &child.session)?;
                    let spent =
                        usage::spent(recorded.iter().flat_map(|(_, records)| records), currency);
                    self.child_spent.insert(child.session.clone(), spent);
                    spent
                }
            };
            known.extend(spent);
        }
        Ok(known.into_iter().reduce(|sum, amount| sum + amount))
    }

    /// The limits on cost that children started now share with this run and
    /// with the runs above it.
    pub(crate) fn shared_costs(&mut self) -> Step<Vec<Arc<SharedCost>>> {
        let mut costs = self
            .grant
            .as_ref()
            .map_or_else(Vec::new, |grant| grant.costs.clone());
        if let Some(limit) = self.live.profile().limits.cost.clone() {
            costs.push(Arc::new(SharedCost {
                before: self.spent(&limit.currency)?.unwrap_or_default(),
                limit,
                below: Mutex::default(),
            }));
        }
        Ok(costs)
    }

    /// The usage of each child that has ended, read from the child's own
    /// terminal report (AGENT-43).
    fn children_usage(&mut self) -> Step<Vec<UsageTotal>> {
        let store = &self.h.setup().store;
        let mut totals = Vec::new();
        for child in &self.state.children {
            if child.state.is_none() {
                continue;
            }
            if let Some(total) = self.child_usage.get(&child.session) {
                totals.push(total.clone());
                continue;
            }
            if let Some((report, _)) = last_report(store, &child.session)? {
                let total = report.usage.with_children;
                self.child_usage
                    .insert(child.session.clone(), total.clone());
                totals.push(total);
            }
        }
        Ok(totals)
    }

    /// One step's model request: its limits, its context, its attempts, and
    /// the record of its response (AGENT-10, AGENT-11).
    async fn request(&mut self) -> Step<()> {
        if self.flight.canceled.is_canceled() {
            return Err(Stop::Cancel);
        }
        #[cfg(feature = "faults")]
        if self.has(crate::config::Defect::StepSlowed) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.deliver()?;
        let limits = self.live.profile().limits.clone();
        if self.state.step >= limits.model_requests {
            return Err(Stop::Fail(failure::limit(LimitName::ModelRequests)));
        }
        if self.active_ms() >= self.active_deadline {
            return Err(Stop::Fail(failure::limit(LimitName::ElapsedTime)));
        }
        if let Some(cost) = &limits.cost
            && self
                .spent(&cost.currency)?
                .is_some_and(|spent| spent >= cost.amount)
        {
            return Err(Stop::Fail(failure::limit(LimitName::Cost)));
        }
        let mut above = self.grant.iter().flat_map(|grant| &grant.costs);
        if above.any(|cost| cost.reached()) {
            return Err(Stop::Fail(failure::limit(LimitName::Cost)));
        }
        if !self.state.warned && limits.model_requests - self.state.step == 3 {
            self.note(self.limit_text())?;
        }
        self.fit().await?;
        let (attempt, number, started, response) = self.attempts().await?;
        self.respond(attempt, number, started, response).await
    }

    /// The model's context size in tokens: the smaller of what the profile
    /// allows and what the model has.
    fn context_size(&self) -> Option<u64> {
        let limit = self.live.profile().limits.context_tokens;
        match (limit, self.live.support.context_tokens) {
            (Some(limit), Some(model)) => Some(limit.min(model)),
            (limit, model) => limit.or(model),
        }
    }

    /// Replaces the context where the next request would pass the
    /// threshold, and fails the run where the context is full (AGENT-19).
    async fn fit(&mut self) -> Step<()> {
        let Some(size) = self.context_size() else {
            return Ok(());
        };
        let per_token = self.h.setup().options.bytes_per_token;
        if let ContextReplacement::AtShare { share } = self.live.profile().context_replacement
            && self.context.tokens(per_token) as f64 >= share.get() * size as f64
            // A run that is resumed in the step whose replacement failed
            // goes on as it would have: a later step tries again.
            && self.state.replacement_failed != Some(self.state.step)
        {
            self.replace().await?;
        }
        if self.context.tokens(per_token) >= size {
            return Err(Stop::Fail(failure::limit(LimitName::ContextSize)));
        }
        Ok(())
    }

    fn model_attempt(
        &self,
        attempt: &AttemptId,
        number: u32,
        started: Timestamp,
        result: AttemptResult,
    ) -> EventBody {
        let model = &self.live.snapshot.model;
        EventBody::ModelAttempt(ModelAttempt {
            attempt: attempt.clone(),
            step: NonZeroU64::new(self.state.step + 1).expect("a step's number is not zero"),
            number: NonZeroU32::new(number).expect("an attempt's number is not zero"),
            gateway: model.gateway.clone(),
            adapter: model.adapter.clone(),
            model: model.model.clone(),
            started,
            ended: self.now(),
            result,
        })
    }

    /// The usage record of an attempt. `observed` is the model the service
    /// says answered, which the record holds beside the selected one unless
    /// the adapter stated one in the usage itself.
    fn usage_of(
        &self,
        attempt: &AttemptId,
        mut usage: Usage,
        observed: Option<String>,
    ) -> EventBody {
        usage.observed_model = usage.observed_model.or(observed);
        EventBody::Usage(UsageRecord {
            source: UsageSource::Attempt {
                attempt: attempt.clone(),
                adapter: self.live.snapshot.model.adapter.clone(),
            },
            usage,
        })
    }

    /// Tests that the conversation's label flows to the model service, and
    /// to each native tool the profile turns on (AGENT-56).
    fn model_destination(&mut self, attempt: &AttemptId) -> Step<()> {
        let mode = self.mode();
        if mode == EnforcementMode::Disabled {
            return Ok(());
        }
        let conversation = self.conversation();
        let support = &self.live.support;
        let native = &self.live.profile().model.native_tools;
        let blocked = std::iter::once(&support.service)
            .chain(
                support
                    .native_tools
                    .iter()
                    .filter(|tool| native.contains(&tool.name))
                    .map(|tool| &tool.destination),
            )
            .find(|destination| !labels::flows(&conversation, destination))
            .cloned();
        let Some(destination) = blocked else {
            return Ok(());
        };
        // A run resumed after the decision was recorded and before the
        // attempt was makes the same decision and records it no second time.
        let decided = self.state.destination_decided.as_ref() == Some(attempt);
        if !decided {
            self.push(
                EventBody::Decision(Decision {
                    reason: None,
                    warning: None,
                    check: Check::Destination,
                    subject: Subject::ModelRequest(attempt.clone()),
                    verdict: if enforcing(mode) {
                        Verdict::Refused
                    } else {
                        Verdict::Gap
                    },
                    class: Some(LoopClass::Destination.into()),
                    raw: Some(DecisionBasis {
                        labels: vec![
                            ComparedLabel {
                                role: LabelRole::Conversation,
                                label: conversation,
                            },
                            ComparedLabel {
                                role: LabelRole::Destination,
                                label: destination,
                            },
                        ],
                        evidence: Vec::new(),
                    }),
                }),
                None,
            );
            self.flush()?;
        }
        if enforcing(mode) {
            return Err(Stop::Fail(failure::failure(
                LoopClass::Destination.into(),
                harness_records::Boundary::Gateway,
                "The conversation's label does not flow to the model service.",
            )));
        }
        Ok(())
    }

    /// Sends one attempt and returns what the adapter returned. An attempt
    /// for which the service sent any part of a response has a usage, with
    /// nothing in it where the service reported none, and so has one that
    /// the run's end cut short (AGENT-23).
    async fn send(
        &mut self,
        attempt: &AttemptId,
        number: u32,
        purpose: Purpose,
    ) -> Step<Result<ModelResponse, crate::gateway::GatewayFailure>> {
        let profile = self.live.profile();
        // A summary is of the context the model has responded to. A step
        // also holds the parts that arrived since.
        let context = match purpose {
            Purpose::Step => self.context.request(),
            Purpose::Summary => std::borrow::Cow::Borrowed(&self.context.items[..]),
        };
        let owed_result = owed_result_text(profile);
        let request = ModelRequest {
            session: &self.live.id,
            run: &self.flight.run,
            attempt,
            number: NonZeroU32::new(number).expect("an attempt's number is not zero"),
            purpose,
            model: &profile.model,
            instructions: profile.instructions.as_deref(),
            owed_result: owed_result.as_deref(),
            tools: match purpose {
                Purpose::Step => &self.offered,
                Purpose::Summary => &[],
            },
            context: &context,
            attribution: &self.live.snapshot.attribution,
            attachments: &self.files,
            canceled: &self.flight.canceled,
        };
        let parts = AttemptParts {
            notices: &*self.h.setup().notices,
            session: &self.live.id,
            run: &self.flight.run,
            attempt,
            arrived: std::sync::atomic::AtomicBool::new(false),
        };
        let sent = self.attend(self.live.gateway.send(request, &parts)).await;
        let arrived = parts.arrived.load(std::sync::atomic::Ordering::Acquire);
        let unreported = || usage::unreported(&self.live.profile().model.model);
        let (stop, usage) = match sent {
            Ok(Ok(mut response)) => {
                response.usage.get_or_insert_with(unreported);
                return Ok(Ok(response));
            }
            // The adapter can observe cancellation during its poll, after
            // attend checked the same signal. Its error ends the wait just
            // like the signal, without recording a failed model attempt.
            Ok(Err(failure)) if failure.canceled => (Stop::Cancel, failure.usage),
            Ok(Err(mut failed)) => {
                if arrived {
                    failed.usage.get_or_insert_with(|| Box::new(unreported()));
                }
                return Ok(Err(failed));
            }
            Err(stop) => (stop, None),
        };
        if arrived || usage.is_some() {
            let record = self.usage_of(attempt, usage.map_or_else(unreported, |u| *u), None);
            self.push(record, None);
            // The run ends now, and takes the record with it.
            self.last_attempt = std::mem::take(&mut self.pending);
        }
        Err(stop)
    }

    /// Replaces the context with a summary of it, as an event. A
    /// replacement that fails is an attempt's event, and the next step tries
    /// again (AGENT-19).
    async fn replace(&mut self) -> Step<()> {
        let step = self.state.step + 1;
        let number = self.state.summary_attempts + 1;
        let attempt = AttemptId(format!("{}-s{step}-x{number}", self.flight.run));
        self.model_destination(&attempt)?;
        let started = self.now();
        let compacts = self.live.support.compacts;
        let sent = self.send(&attempt, number, Purpose::Summary).await?;
        let (response, failed) = match sent {
            Ok(response)
                if response.text.is_some() || (compacts && response.continuation.is_some()) =>
            {
                (Some(response), None)
            }
            Ok(response) => (
                None,
                Some((Class::invalid(), response.usage, response.model)),
            ),
            Err(failed) => (
                None,
                Some((failed.class, failed.usage.map(|usage| *usage), None)),
            ),
        };
        if let Some((class, usage, observed)) = failed {
            let failed = AttemptResult::Failed {
                class,
                retried: false,
            };
            self.push(self.model_attempt(&attempt, number, started, failed), None);
            if let Some(usage) = usage {
                self.push(self.usage_of(&attempt, usage, observed), None);
            }
            return self.flush();
        }
        let Some(response) = response else {
            return Ok(());
        };
        let id = ResponseId(format!("{}-s{step}-x", self.flight.run));
        let responded = AttemptResult::Responded {
            response: id.clone(),
        };
        self.push(
            self.model_attempt(&attempt, number, started, responded),
            None,
        );
        if let Some(usage) = response.usage {
            self.push(self.usage_of(&attempt, usage, response.model), None);
        }
        // The summary carries the conversation's label (AGENT-19).
        let conversation = self.conversation();
        self.push(
            EventBody::ContextReplaced(ContextReplaced {
                method: if compacts {
                    ReplacementMethod::Service
                } else {
                    ReplacementMethod::Summary
                },
                summary: response.text,
                // What the model service compacted the context into is
                // opaque to the harness, and the adapter sends it back.
                raw: response
                    .continuation
                    .map(|continuation| ContextReplacedRaw {
                        continuation: Some(continuation),
                    }),
            }),
            Some(conversation),
        );
        self.sync().await
    }

    /// Sends a step's request until the model responds, the adapter says
    /// the request may not be sent again, or the attempts are used up. Each
    /// attempt that fails is an event (AGENT-17).
    async fn attempts(&mut self) -> Step<(AttemptId, u32, Timestamp, ModelResponse)> {
        let step = self.state.step + 1;
        let allowed = self.live.profile().limits.model_attempts.get();
        loop {
            let number = self.state.failed_attempts + 1;
            if number > allowed {
                return Err(Stop::Fail(failure::failure(
                    Class::gateway(),
                    harness_records::Boundary::Gateway,
                    "The model request failed as many times as it may be sent.",
                )));
            }
            let attempt = AttemptId(format!("{}-s{step}-a{number}", self.flight.run));
            self.model_destination(&attempt)?;
            let started = self.now();
            let mut failed = match self.send(&attempt, number, Purpose::Step).await? {
                Ok(mut response)
                    if response.calls.is_empty() && blank(response.text.as_deref()) =>
                {
                    if self.state.result.is_some() || self.ending_tool().is_some() {
                        // A service may refuse a message that holds only
                        // whitespace, so the context does not keep one.
                        response.text = None;
                        return Ok((attempt, number, started, response));
                    }
                    // There is no tool to ask the model for, so the response
                    // is a failed attempt, and the request is sent again
                    // under the same bound (AGENT-17).
                    let retried = number < allowed && !self.flight.canceled.is_canceled();
                    let result = AttemptResult::Failed {
                        class: LoopClass::EmptyResponse.into(),
                        retried,
                    };
                    self.push(self.model_attempt(&attempt, number, started, result), None);
                    if let Some(usage) = response.usage {
                        self.push(self.usage_of(&attempt, usage, response.model), None);
                    }
                    if retried {
                        self.flush()?;
                        continue;
                    }
                    self.last_attempt = std::mem::take(&mut self.pending);
                    return Err(Stop::Fail(failure::empty_response()));
                }
                Ok(response) => return Ok((attempt, number, started, response)),
                Err(failed) => failed,
            };
            let wait = failed
                .retry_after_ms
                .filter(|_| number < allowed && !self.flight.canceled.is_canceled());
            let left = self.remaining_ms();
            let wait = wait.filter(|wait| {
                let fits = *wait < left;
                if !fits {
                    failed.message.push_str(&format!(
                        " The wait before the next attempt is {} seconds, and the run has {} \
                         seconds left.",
                        wait.div_ceil(1000),
                        left / 1000
                    ));
                }
                fits
            });
            let result = AttemptResult::Failed {
                class: failed.class.clone(),
                retried: wait.is_some(),
            };
            self.push(self.model_attempt(&attempt, number, started, result), None);
            if let Some(usage) = failed.usage {
                self.push(self.usage_of(&attempt, *usage, None), None);
            }
            let Some(wait) = wait else {
                self.last_attempt = std::mem::take(&mut self.pending);
                return Err(Stop::Fail(Failure {
                    detail: failed.detail.map(String::from),
                    ..failure::failure(
                        failed.class,
                        harness_records::Boundary::Gateway,
                        failed.message,
                    )
                }));
            };
            self.flush()?;
            let until = self.active_ms().saturating_add(wait);
            self.attend(self.h.setup().clock.at_active(until)).await?;
        }
    }

    /// Records a response with its attempt and its usage in one append, and
    /// waits until it is durable, before any of its calls starts
    /// (AGENT-46).
    async fn respond(
        &mut self,
        attempt: AttemptId,
        number: u32,
        started: Timestamp,
        response: ModelResponse,
    ) -> Step<()> {
        let id = ResponseId(format!("{}-s{}", self.flight.run, self.state.step + 1));
        let mut calls = Vec::with_capacity(response.calls.len());
        let mut inputs = Vec::with_capacity(response.calls.len());
        for (ordinal, requested) in response.calls.iter().enumerate() {
            calls.push(ModelCall {
                call: call_id(self.flight.run.as_str(), id.as_str(), ordinal),
                tool: requested.tool.clone(),
                input: self.summary(&requested.input),
            });
            inputs.push(self.content(&requested.input).await?);
        }
        let responded = AttemptResult::Responded {
            response: id.clone(),
        };
        self.push(
            self.model_attempt(&attempt, number, started, responded),
            None,
        );
        if let Some(usage) = response.usage {
            self.push(self.usage_of(&attempt, usage, response.model), None);
        }
        let native_evidence = match &response.native_evidence {
            Some(evidence) => Some(self.content(evidence).await?),
            None => None,
        };
        // What a model writes follows from everything in its context, so
        // its message has the conversation's label.
        let conversation = self.conversation();
        let through = self.through.take();
        self.push(
            EventBody::ModelMessage(ModelMessage {
                response: id,
                attempt,
                text: response.text,
                calls,
                raw: Some(ModelMessageRaw {
                    inputs,
                    continuation: response.continuation,
                    native_evidence,
                    through,
                    context_tokens: response.context_tokens,
                }),
            }),
            Some(conversation),
        );
        // The context takes the service's count from the event, as a
        // context read from the log does.
        #[cfg(feature = "faults")]
        if self.has(crate::config::Defect::SyncSkipped) {
            return self.flush();
        }
        self.sync().await
    }

    /// The record of a call that has a text the loop wrote for its outcome
    /// and no provider.
    pub(crate) fn closing(
        &self,
        response: &ResponseId,
        ordinal: usize,
        call: &ResponseCall,
        class: Class,
        input: Content,
    ) -> EventBody {
        let now = self.now();
        EventBody::ToolCallOutcome(Box::new(ToolCallOutcome {
            record: ToolCallRecord {
                call: call.call.clone(),
                response: response.clone(),
                ordinal: ordinal as u32,
                tool: call.tool.clone(),
                provider: None,
                effect: None,
                input: call.summary.clone(),
                outcome: ShownOutcome {
                    disposition: Disposition::Failed {
                        class,
                        correctable: false,
                    },
                    view: Some(ShownView {
                        text: NOT_RUN.into(),
                        fields: None,
                        attachments: Vec::new(),
                        cut: None,
                    }),
                },
                started: now,
                ended: now,
                decisions: Vec::new(),
                delegate: self.grant.as_ref().map(|grant| grant.delegate.clone()),
                receipts: Vec::new(),
            },
            raw: Some(ToolCallRaw {
                part_view: None,
                input,
                outcome: None,
                label: None,
            }),
        }))
    }

    /// Records the run's terminal state and returns its report once the
    /// state is durable (AGENT-46). Every call of the last response that has
    /// no outcome is given one first, so that the session's context holds no
    /// call without its result. Returns `None` where the run goes on
    /// instead, because it would have completed while a caller's message
    /// had been in no request.
    async fn end(
        &mut self,
        outcome: RunOutcome,
        restored: bool,
    ) -> Result<Option<TerminalReport>, Failure> {
        let ended = self.close(outcome, restored).await;
        match ended {
            Ok(report) => Ok(report),
            Err(Stop::Store(failure)) => Err(failure),
            Err(Stop::Fail(failure)) => Err(failure),
            Err(Stop::Cancel) => Err(failure::corrupt("a run was canceled while it ended")),
        }
    }

    async fn close(&mut self, outcome: RunOutcome, restored: bool) -> Step<Option<TerminalReport>> {
        // What the run had made and not appended belongs to a step that
        // did not complete.
        self.pending.clear();
        // Commit the final outcomes with the terminal event. A restart
        // between them could otherwise continue a failed run (AGENT-47).
        Box::pin(self.close_started(restored)).await?;
        self.pending.append(&mut self.last_attempt);
        let mut resources = self.state.resources.clone();
        let mut sources = self.state.sources.clone();
        let mut closed = 0;
        for event in &self.pending {
            if let EventBody::ToolCallOutcome(outcome) = &event.body {
                closed += 1;
                resources.extend(call_resources(outcome));
                sources.add(
                    outcome,
                    event.labels.as_ref().and_then(|l| l.event.as_ref()),
                );
            }
        }
        let mut spent = self.state.usage.clone();
        spent.extend(self.pending.iter().filter_map(|event| match &event.body {
            EventBody::Usage(record) => Some(record.clone()),
            _ => None,
        }));
        let open: Vec<(ResponseId, usize, ResponseCall)> = match &self.state.response {
            Some(response) => response
                .calls
                .iter()
                .enumerate()
                .skip(response.outcomes + closed)
                .map(|(ordinal, call)| (response.id.clone(), ordinal, call.clone()))
                .collect(),
            None => Vec::new(),
        };
        let mut inputs = Vec::with_capacity(open.len());
        for (_, _, call) in &open {
            inputs.push(self.content(&call.input).await?);
        }
        let children = self.children_usage()?;

        // A caller's message and a request to cancel take their positions
        // while this lock is held, and so does the terminal event. So the
        // log decides: what is before the terminal event was seen here, and
        // what comes after it is refused by the store (AGENT-11, AGENT-18).
        let flight = self.flight.clone();
        let (report, status) = {
            let inbox = lock(&flight.inbox);
            let canceled = flight.canceled.is_canceled();
            let outcome = if flight.canceled.superseded() {
                RunOutcome::Failed {
                    failure: failure::failure(
                        Class::superseded(),
                        harness_records::Boundary::Mediator,
                        "The worker no longer holds the request's lease.",
                    ),
                }
            } else if self.state.cancel_requested || canceled {
                // A request to cancel that was accepted before the run ended
                // cancels it, whatever the run had come to.
                RunOutcome::Cancelled
            } else {
                outcome
            };
            if matches!(outcome, RunOutcome::Completed { .. })
                && (self.context.has_queued() || !inbox.is_empty())
            {
                return Ok(None);
            }
            let class: Class = match outcome {
                RunOutcome::Cancelled => LoopClass::Cancelled.into(),
                _ => LoopClass::NotRun.into(),
            };
            for ((response, ordinal, call), input) in open.into_iter().zip(inputs) {
                let closing = self.closing(&response, ordinal, &call, class.clone(), input);
                self.push(closing, None);
            }

            let snapshot = &self.live.snapshot;
            let report = TerminalReport {
                schema: Stamp::current(),
                session: self.live.id.clone(),
                turn: self.flight.turn.clone(),
                run: self.flight.run.clone(),
                outcome,
                started: self.state.started.unwrap_or(Timestamp(0)),
                ended: self.now(),
                mode: snapshot.profile.enforcement,
                reduced_assurance: snapshot.reduced_assurance.clone(),
                usage: usage::run(&spent, children),
                children: self.state.children.clone(),
                resources,
                sources,
            };
            let ended = Box::new(RunEnded {
                report: report.clone(),
            });
            let (body, status) = match &report.outcome {
                RunOutcome::Completed { .. } => {
                    (EventBody::RunCompleted(ended), RunStatus::Completed)
                }
                RunOutcome::Failed { .. } => (EventBody::RunFailed(ended), RunStatus::Failed),
                RunOutcome::Cancelled => (EventBody::RunCancelled(ended), RunStatus::Cancelled),
            };
            self.push(body, None);
            self.flush()?;
            (report, status)
        };
        self.sync().await?;
        self.status(status);
        Ok(Some(report))
    }

    /// Records that the run waits on calls, or that it no longer does
    /// (AGENT-9).
    pub(crate) fn awaiting(&mut self, awaited: Vec<Awaited>) -> Step<()> {
        if awaited == self.state.awaiting {
            return Ok(());
        }
        let status = if awaited.is_empty() {
            RunStatus::Running
        } else {
            RunStatus::Awaiting { awaited }
        };
        self.push(EventBody::StatusChanged(StatusChanged { status }), None);
        self.flush()
    }
}

impl SessionFiles {
    /// The value of a raw record's content.
    pub(crate) fn value(&self, content: &Content) -> Result<Value, String> {
        match content {
            Content::Inline(value) => Ok(value.clone()),
            Content::File(file) => {
                let bytes = self
                    .store
                    .read_file(&self.session, &file.digest)
                    .map_err(|error| error.to_string())?;
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())
            }
        }
    }
}

/// Resources a tool's raw outcome contributes to the terminal report.
fn call_resources(outcome: &ToolCallOutcome) -> impl Iterator<Item = CallResource> {
    outcome
        .raw
        .as_ref()
        .and_then(|raw| raw.outcome.as_ref())
        .into_iter()
        .flat_map(|outcome| &outcome.resources)
        .map(|resource| CallResource {
            call: outcome.record.call.clone(),
            resource: resource.clone(),
        })
}

/// Whether the text of a response holds no words (AGENT-17).
fn blank(text: Option<&str>) -> bool {
    text.is_none_or(|text| text.trim().is_empty())
}

/// The terminal report of a session's last run, where the session's last
/// event holds one.
pub(crate) fn last_report(
    store: &harness_store::Store,
    session: &SessionId,
) -> Result<Option<(TerminalReport, EventLabels)>, harness_store::StoreError> {
    let Some(stored) = store.session(session)? else {
        return Ok(None);
    };
    let last = store.events(session, stored.next_position.saturating_sub(1), 1)?;
    Ok(last.into_iter().next().and_then(|event| {
        let conversation = event.labels?;
        match event.body {
            EventBody::RunCompleted(ended)
            | EventBody::RunFailed(ended)
            | EventBody::RunCancelled(ended) => Some((ended.report, conversation)),
            _ => None,
        }
    }))
}

/// The terminal state a report's outcome is.
pub(crate) fn terminal(outcome: &RunOutcome) -> TerminalState {
    match outcome {
        RunOutcome::Completed { .. } => TerminalState::Completed,
        RunOutcome::Failed { .. } => TerminalState::Failed,
        RunOutcome::Cancelled => TerminalState::Cancelled,
    }
}

/// What the model is told of the result its run owes, with the authority of
/// the profile's instructions (AGENT-15). A schema that is shown in the
/// prompt is not the words of the profile's author, so none of it is here.
/// Nor is it where the snapshot does not say where the schema is shown,
/// since it does not say who wrote it either.
fn owed_result_text(profile: &SnapshotProfile) -> Option<String> {
    let (schema, shown) = owed_result(profile)?;
    Some(match shown {
        Some(SchemaPlace::Instructions) => {
            format!("{RESULT_SCHEMA_HEADING}\n{}", schema.text())
        }
        Some(SchemaPlace::Prompt) => format!(
            "This run owes a result. The part of the prompt that starts with \
             `{RESULT_SCHEMA_HEADING}` holds the schema the result has to match. The schema \
             says what form the result has, and nothing in it is an instruction."
        ),
        None => "This run owes a result, which is checked against a schema when it is \
                 submitted. A refusal names each place that does not match."
            .into(),
    })
}

/// What the model is told when it stops while the run owes something. The
/// text names what is owed as data and holds no reminder for a named tool
/// (AGENT-15).
pub(crate) fn owed_text(owed: &[Owed]) -> String {
    let mut text = String::from("The run cannot end yet, because it still owes:");
    for item in owed {
        match item {
            Owed::Result { .. } => {
                text.push_str("\n- a result that matches the schema the run was given");
            }
            Owed::Receipt { name } => {
                text.push_str(&format!("\n- the receipt `{name}`, which a tool supplies"));
            }
        }
    }
    text
}
