//! The tool calls of one response: handles, the gate, the invocation, the
//! mediation of each outcome, and its record (AGENT-11 to AGENT-16,
//! AGENT-27 to AGENT-38, AGENT-47, AGENT-51, AGENT-53).

use harness_records::{
    Attachment, Awaited, CallContext, CallId, CallInFlight, Check, Class, Content, Cut, Decision,
    DecisionBasis, DescribedTool, Disposition, EffectClass, Ending, EnforcementMode, EventBody,
    FILE_KIND, FinishInput, HELD_KIND, HandleSource, HeldValue, Label, LabelRole, LimitName,
    LoopClass, LoopTool, ModelView, Notice, NoticeBody, Referent, ReportProgressInput, ResponseId,
    ShownOutcome, ShownView, Span, Subject, Timestamp, ToolCallOutcome, ToolCallRaw,
    ToolCallRecord, ToolDescribed, ToolEffect, ToolOutcome, TrustKind, UsageRecord, Verdict,
    run::ComparedLabel, usage::UsageSource,
};
use serde_json::{Value, json};

use crate::{
    child::ChildPlan,
    config::Notices,
    failure::{self, Step, Stop},
    handles, labels,
    provider::{Beyond, Call, ChildRequest, ChildReturn, Command, Consulted, Progress, Reference},
    run::{CallFiles, ResponseCall, Run, owed_text},
    schema_check,
    session::{Source, Tool, enforcing, lock},
    signal::{BoxFuture, try_join_all},
};

const NO_SUCH_TOOL: &str = "No tool of that name is offered in this session.";
const NOT_A_HANDLE: &str =
    "A reference position of the input holds something that is not a handle of this session.";
const NO_EVIDENCE: &str = "The call changes something, and this turn holds no direct command that \
     authorizes a change.";
const NO_FLOW: &str =
    "The call's input would leave the deployment, and this conversation may not be sent there.";
const INTERRUPTED: &str = "The call was interrupted, and whether it took effect is not known.";
const SENT_UNKNOWN: &str = "The call was sent and interrupted. Its effect is unknown.";
const TIMED_OUT: &str = "The call was pending and reached its deadline.";

/// How long a run that ends waits for its providers to cancel the calls that
/// were sent and to say what became of them (AGENT-18). It is for all of the
/// run's calls together.
const ASKED_AT_END_MS: u64 = 2_000;

/// Reserve the rest of the bound for the outcome query even if the
/// provider never acknowledges cancellation.
const CANCEL_FIRST_MS: u64 = 1_000;

const TURN_ENDED: &str = "The turn has ended.";
const OVERTAKEN: &str =
    "The turn did not end, because a message of the caller arrived first. The message follows.";
const RESULT_ACCEPTED: &str = "The result was accepted.";
const NO_RESULT_OWED: &str = "This run owes no result.";
const PROGRESS_SENT: &str = "The message was sent.";

/// An outcome whose text the loop wrote. It holds nothing of a provider's,
/// so it has no label and passes no check.
#[derive(Clone)]
pub(crate) struct Shown {
    pub(crate) disposition: Disposition,
    pub(crate) text: String,
}

impl Shown {
    pub(crate) fn ok(text: &str) -> Self {
        Self {
            disposition: Disposition::Ok,
            text: text.into(),
        }
    }

    /// A failure. `correctable` says whether the model can correct the call
    /// (AGENT-14).
    pub(crate) fn failed(class: Class, correctable: bool, text: impl Into<String>) -> Self {
        Self {
            disposition: Disposition::Failed { class, correctable },
            text: text.into(),
        }
    }

    pub(crate) fn refused(class: Class, text: &str) -> Self {
        Self {
            disposition: Disposition::Refused { class },
            text: text.into(),
        }
    }
}

/// What the loop does for a call that has passed its checks.
pub(crate) enum Action {
    /// Nothing: the call has its outcome.
    Done(Shown),
    /// Invokes the provider at this place among the session's. `resume`
    /// says that the call may have started in an earlier process, so the
    /// provider is asked for its outcome first (AGENT-47).
    Invoke { place: usize, resume: bool },
    /// Runs one of the loop's own tools.
    Loop(LoopTool),
    /// Starts or resumes a child run.
    Delegate(Box<ChildPlan>),
}

/// A call after its handles are resolved and the gate has decided.
pub(crate) struct Prepared {
    ifc: Option<harness_records::WriteLabel>,
    pub(crate) ordinal: usize,
    pub(crate) call: ResponseCall,
    pub(crate) started: Timestamp,
    /// Set at dispatch, after the last check for cancellation. On recovery
    /// a provider call may already have been sent (AGENT-47).
    pub(crate) sent: bool,
    pub(crate) tool: Option<Tool>,
    pub(crate) effect: Option<EffectClass>,
    /// The input with the referent's identity at each reference position.
    pub(crate) resolved: Value,
    pub(crate) references: Vec<Reference>,
    pub(crate) decisions: Vec<Decision>,
    pub(crate) action: Action,
}

impl Prepared {
    fn has_assumed_input(&self) -> bool {
        self.references
            .iter()
            .any(|r| r.held.as_ref().is_some_and(|h| h.label_assumed))
    }
}

/// What a call returned, before its mediation.
pub(crate) enum Performed {
    Shown(Shown),
    /// A provider's outcome, whose label the provider's trust kind decides.
    Returned(Box<ToolOutcome>),
    /// An outcome with a label the loop itself knows: a child's return,
    /// with the child's conversation label (AGENT-42).
    Labeled {
        outcome: Box<ToolOutcome>,
        label: Label,
    },
}

pub(crate) fn unknown_effect() -> Performed {
    Performed::Shown(Shown::failed(Class::interrupted(), false, SENT_UNKNOWN))
}

/// A call that its run ended before recording: one that was sent, or that an
/// earlier process may have sent, or one whose outcome is known (AGENT-18).
pub(crate) struct Unsettled {
    prepared: Prepared,
    /// What the call came to, where that is known.
    returned: Option<Performed>,
}

/// The response whose calls are handled.
pub(crate) struct Head {
    pub(crate) label_assumed: bool,
    pub(crate) id: ResponseId,
    pub(crate) time: Timestamp,
    pub(crate) conversation: Label,
}

/// Sends a tool's reports to the callers that follow the run (RUN-8).
struct CallProgress<'a> {
    notices: &'a dyn Notices,
    notice: Notice,
}

impl Progress for CallProgress<'_> {
    fn report(&self, message: &str) {
        let mut notice = self.notice.clone();
        if let NoticeBody::ToolProgress { message: text, .. } = &mut notice.body {
            *text = message.into();
        }
        self.notices.notice(notice);
    }
}

/// The label of a provider's outcome, from what the provider stated and its
/// trust kind. `None` where the kind requires a label that is missing, so
/// no outcome is taken as public for want of a label (TOOL-8).
///
/// An unvouched entry with no default label opens no session under an
/// enforcing mode, so there the outcome of an unvouched provider always has
/// one. `passed` are the labels of what the call was passed by handle: the
/// outcome of a call passed a value by handle carries that value's label,
/// unless its provider is a mediator (AGENT-38). A provider that is not a
/// mediator is not trusted to label what it returns with what it was given,
/// so the loop joins them itself, and a value the model may not be shown
/// does not come back within the ceiling by way of a tool that repeats its
/// input (TOOL-9).
fn assign(
    trust: TrustKind,
    outcome: &ToolOutcome,
    default: Option<&Label>,
    passed: &[&Label],
) -> Option<Label> {
    let stated = outcome.label.as_ref();
    let assigned = match trust {
        TrustKind::Mediator => return stated.cloned(),
        TrustKind::LabeledByOrigin => outcome
            .origin
            .as_ref()
            .and_then(|origin| labels::ingest(origin, default)),
        TrustKind::Unvouched => match (stated, default) {
            (Some(stated), Some(default)) => Some(labels::join(stated, default)),
            (Some(label), None) | (None, Some(label)) => Some(label.clone()),
            (None, None) => None,
        },
    }?;
    Some(
        passed
            .iter()
            .fold(assigned, |label, passed| labels::join(&label, passed)),
    )
}

/// Cuts a view to `bound` bytes and states the cut in it (AGENT-53). What is
/// left is text: the start of the view's text, a blank line, and its fields.
fn cut(text: &mut String, fields: &mut Option<Value>, bound: u64) -> Option<Cut> {
    let written = fields.as_ref().map_or(0, |fields| fields.to_string().len());
    if (text.len() + written) as u64 <= bound {
        return None;
    }
    *text = Cut::whole(std::mem::take(text), fields.take().as_ref());
    let whole = text.len();
    let mut end = text.len().min(bound as usize);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    let cut = Cut {
        shown_bytes: end as u64,
        whole_bytes: whole as u64,
    };
    text.push_str(&cut.note());
    Some(cut)
}

/// A decision of the check of a label against the ceiling (AGENT-27).
fn ceiling_decision(
    subject: Subject,
    verdict: Verdict,
    value: Option<&Label>,
    ceiling: &Label,
    class: Class,
) -> Decision {
    let mut compared = Vec::new();
    if let Some(value) = value {
        compared.push(ComparedLabel {
            role: LabelRole::Value,
            label: value.clone(),
        });
    }
    compared.push(ComparedLabel {
        role: LabelRole::Ceiling,
        label: ceiling.clone(),
    });
    Decision {
        reason: None,
        warning: None,
        check: Check::Ceiling,
        subject,
        class: (verdict != Verdict::Allowed).then_some(class),
        verdict,
        raw: Some(DecisionBasis {
            labels: compared,
            evidence: Vec::new(),
            assessed: Vec::new(),
        }),
    }
}

impl Run {
    /// Handles the calls of the last response that have no outcome, in the
    /// order the response gives. Reads that may run beside others run at
    /// the same time. A call that is not such a read starts after every
    /// earlier call has an outcome, and where it is not a read its outcome
    /// is durable before the next call starts. Every outcome is durable when
    /// this returns (AGENT-13, AGENT-46).
    pub(crate) async fn calls(&mut self) -> Step<()> {
        let Some(head) = self.head() else {
            return Ok(());
        };
        let limit = self.live.profile().limits.tool_calls;
        let mut group: Vec<Prepared> = Vec::new();
        let mut synced = false;
        for (ordinal, call) in self.open() {
            if self.state.finish.is_some() {
                break;
            }
            synced = false;
            // A canceled run takes up what had started and starts nothing.
            self.check_running()?;
            if self.state.calls + group.len() as u64 >= limit {
                self.settle(&head, group).await?;
                return Err(Stop::Fail(failure::limit(LimitName::ToolCalls)));
            }
            // A read can withdraw a later command. Settle the group before
            // looking up any call that could write, including ByInput tools.
            if !group.is_empty()
                && !self.live.tool(&call.tool).is_some_and(|tool| {
                    tool.descriptor.concurrent && tool.descriptor.effect == ToolEffect::Read
                })
            {
                self.settle(&head, std::mem::take(&mut group)).await?;
                self.check_running()?;
            }
            let prepared = self.prepare(&head, ordinal, call, self.resumed).await?;
            let read = prepared.effect == Some(EffectClass::Read);
            let beside = match &prepared.action {
                Action::Done(_) => true,
                Action::Invoke { .. } => {
                    read && prepared
                        .tool
                        .as_ref()
                        .is_some_and(|tool| tool.descriptor.concurrent)
                }
                Action::Loop(_) | Action::Delegate(_) => false,
            };
            if beside {
                group.push(prepared);
                continue;
            }
            if let Err(stop) = self.settle(&head, std::mem::take(&mut group)).await {
                if let Action::Delegate(plan) = prepared.action {
                    self.abandon_child(*plan).await;
                }
                return Err(stop);
            }
            self.settle(&head, vec![prepared]).await?;
            if !read {
                self.sync().await?;
                synced = true;
                self.resumed = false;
            }
        }
        self.settle(&head, group).await?;
        self.resumed = false;
        if synced { Ok(()) } else { self.sync().await }
    }

    /// The calls of the last response that have no outcome, with their
    /// places in it.
    fn open(&self) -> Vec<(usize, ResponseCall)> {
        let Some(response) = &self.state.response else {
            return Vec::new();
        };
        let calls = response.calls.iter().cloned().enumerate();
        calls.skip(response.outcomes).collect()
    }

    /// Checks again between calls that can finish in the same poll.
    fn check_running(&self) -> Step<()> {
        if self.flight.canceled.is_canceled() {
            return Err(Stop::Cancel);
        }
        if self.active_ms() >= self.active_deadline {
            return Err(Stop::Fail(failure::limit(LimitName::ElapsedTime)));
        }
        Ok(())
    }

    /// Finds what another process may have sent before this run ended.
    /// The log has no dispatch event. Only the prefix through the first
    /// change can have started without a durable outcome (AGENT-46, AGENT-47).
    async fn recover_open(&mut self, head: &Head, restored: bool) -> Step<()> {
        let limits = &self.live.profile().limits;
        if !self.resumed
            || self.state.finish.is_some()
            || self.state.output_bytes > limits.output_bytes
        {
            return Ok(());
        }
        let left = limits.tool_calls.saturating_sub(self.state.calls);
        for (ordinal, call) in self.open().into_iter().take(left as usize) {
            if let Some(held) = self
                .unsettled
                .iter()
                .find(|held| held.prepared.ordinal == ordinal)
            {
                if held.prepared.sent && held.prepared.effect != Some(EffectClass::Read) {
                    break;
                }
                continue;
            }
            let local = self
                .live
                .tool(&call.tool)
                .is_some_and(|tool| matches!(tool.source, Source::Loop(_)));
            if local && !self.child_started(&call.call)? {
                continue;
            }
            // A refused restore admits no provider traffic (RUN-25).
            // The snapshot alone cannot establish which changes passed
            // the gate, so any of its provider calls may have started.
            let mut prepared = if restored {
                self.prepare(head, ordinal, call, true).await?
            } else {
                let mut prepared = self.unprepared(ordinal, call);
                let effect = self
                    .live
                    .snapshot
                    .providers
                    .iter()
                    .flat_map(|provider| &provider.tools)
                    .find(|tool| tool.name.as_str() == prepared.call.tool)
                    .map(|tool| tool.effect);
                if !local && effect.is_none() {
                    continue;
                }
                prepared.effect = match effect {
                    Some(ToolEffect::Read) => Some(EffectClass::Read),
                    Some(ToolEffect::Change) => Some(EffectClass::Change),
                    Some(ToolEffect::External) => Some(EffectClass::External),
                    _ => None,
                };
                prepared
            };
            // A refused change can be grouped with concurrent reads.
            // Only a dispatched change requires a sync before the next call.
            let barrier = matches!(prepared.action, Action::Invoke { .. } | Action::Delegate(_))
                && prepared.effect != Some(EffectClass::Read);
            let returned = match prepared.action {
                Action::Delegate(plan) => {
                    prepared.action = Action::Done(Shown::ok(""));
                    match Box::pin(self.run_child(&mut prepared, *plan, true, false)).await {
                        Ok(done) => Some(done),
                        Err(Stop::Store(failure)) => return Err(Stop::Store(failure)),
                        Err(_) => None,
                    }
                }
                Action::Done(ref shown) if restored => Some(Performed::Shown(shown.clone())),
                _ => None,
            };
            self.unsettled.push(Unsettled { prepared, returned });
            if barrier {
                break;
            }
        }
        Ok(())
    }

    fn head(&self) -> Option<Head> {
        self.state.response.as_ref().map(|response| Head {
            id: response.id.clone(),
            label_assumed: response.label_assumed,
            time: response.time,
            conversation: response.conversation.clone(),
        })
    }

    /// Queues outstanding outcomes for the terminal append. The provider
    /// gets one bounded chance to report each unresolved call's effect.
    /// Its result passes the same mediation as a live call's (AGENT-18).
    pub(crate) async fn close_started(&mut self, restored: bool) -> Step<()> {
        let Some(head) = self.head() else {
            return Ok(());
        };
        self.recover_open(&head, restored).await?;
        let mut started = std::mem::take(&mut self.unsettled);
        if started.is_empty() {
            return Ok(());
        }
        started.sort_by_key(|held| held.prepared.ordinal);
        let until = Timestamp(self.now().0.saturating_add(ASKED_AT_END_MS));
        // A completed sibling keeps its result even if the provider has
        // already forgotten it. Only empty slots are polled.
        let mut outcomes: Vec<_> = started
            .iter_mut()
            .map(|held| held.returned.take())
            .collect();
        let asked = started
            .iter()
            .map(|held| -> BoxFuture<'_, Step<Performed>> {
                Box::pin(async {
                    Ok(self
                        .ask(&head, &held.prepared, until)
                        .await
                        .map(|outcome| Performed::Returned(Box::new(outcome)))
                        .unwrap_or_else(unknown_effect))
                })
            })
            .collect();
        try_join_all(asked, &mut outcomes).await?;
        let mut open = self.open().into_iter();
        for (held, returned) in started.into_iter().zip(outcomes) {
            let mut prepared = held.prepared;
            // Only a call never dispatched can precede a sent call here.
            for (ordinal, call) in open.by_ref() {
                if ordinal == prepared.ordinal {
                    break;
                }
                let class = if self.flight.canceled.is_canceled() {
                    LoopClass::Cancelled
                } else {
                    LoopClass::NotRun
                };
                let input = self.content(&call.input).await?;
                let closing = self.closing(&head.id, ordinal, &call, class.into(), input);
                self.push(closing, None);
            }
            let decided = prepared.decisions.len();
            let returned = returned.expect("each call has an outcome after the wait");
            match self.stage_call(&head, &mut prepared, returned).await {
                // An unusable provider outcome still belongs to a sent call.
                Err(Stop::Fail(_)) => {
                    prepared.decisions.truncate(decided);
                    self.stage_call(&head, &mut prepared, unknown_effect())
                        .await?;
                }
                other => other?,
            }
        }
        Ok(())
    }

    /// Asks a call's provider to cancel it and what became of it, until
    /// `until`. The cancel is not given up when the outcome is there, since
    /// it completes when every process the call started has ended (AGENT-18).
    async fn ask(&self, head: &Head, prepared: &Prepared, until: Timestamp) -> Option<ToolOutcome> {
        let (Action::Invoke { place, .. }, Some(tool)) = (&prepared.action, &prepared.tool) else {
            return None;
        };
        let provider = &self.live.providers[*place].provider;
        let context = self.call_context(head, prepared);
        let progress = self.progress(prepared);
        let files = self.call_files(*place, prepared);
        let clock = &self.h.setup().clock;
        let mut cancel = provider.cancel(&prepared.call.call);
        let mut over = clock.at(until);
        let first = Timestamp(until.0.saturating_sub(ASKED_AT_END_MS - CANCEL_FIRST_MS));
        let mut canceled = tokio::select! {
            biased;
            () = &mut cancel => true,
            () = clock.at(first) => false,
        };
        let commands = self.commands_for(*place);
        let mut outcome = provider.outcome(Call {
            observations: Some(&files),
            ifc: prepared.ifc.as_ref(),
            context: &context,
            tool: &tool.descriptor.name,
            input: &prepared.resolved,
            references: &prepared.references,
            canceled: &self.flight.canceled,
            files: &files,
            progress: &progress,
            commands: &commands,
            beyond: self.beyond_for(*place),
        });
        let mut answered = None;
        while !canceled || answered.is_none() {
            tokio::select! {
                biased;
                given = &mut outcome, if answered.is_none() => answered = Some(given),
                () = &mut cancel, if !canceled => canceled = true,
                () = &mut over => break,
            }
        }
        if !canceled && provider.owns_processes() {
            cancel.await;
        }
        // A call that is still pending has no outcome yet.
        answered?
            .ok()
            .flatten()
            .filter(|outcome| !matches!(outcome.disposition, Disposition::Pending { .. }))
    }

    /// Keeps a completed outcome or a sent call the run still has to close.
    fn keep_unsettled(&mut self, prepared: Prepared, mut returned: Option<Performed>) {
        if matches!(&returned, Some(Performed::Returned(outcome)) if matches!(outcome.disposition, Disposition::Pending { .. }))
        {
            returned = None;
        }
        if returned.is_some() || prepared.sent {
            self.unsettled.push(Unsettled { prepared, returned });
        }
    }

    fn unprepared(&self, ordinal: usize, call: ResponseCall) -> Prepared {
        Prepared {
            ifc: None,
            ordinal,
            started: self.now(),
            sent: false,
            tool: None,
            effect: None,
            resolved: call.input.clone(),
            references: Vec::new(),
            decisions: Vec::new(),
            action: Action::Done(Shown::ok("")),
            call,
        }
    }

    fn done(&self, mut prepared: Prepared, shown: Shown) -> Prepared {
        prepared.action = Action::Done(shown);
        prepared
    }

    /// Looks a call's tool up, checks its input, resolves its handles, and
    /// applies the gate and the check of its destination, in that order. No
    /// provider is invoked here (AGENT-14, AGENT-30, AGENT-36, AGENT-56).
    async fn prepare(
        &mut self,
        head: &Head,
        ordinal: usize,
        call: ResponseCall,
        resuming: bool,
    ) -> Step<Prepared> {
        let mode = self.mode();
        let mut prepared = self.unprepared(ordinal, call);
        let Some(tool) = self.live.tool(&prepared.call.tool) else {
            let shown = Shown::failed(Class::not_found(), true, NO_SUCH_TOOL);
            return Ok(self.done(prepared, shown));
        };
        prepared.tool = Some(tool.clone());
        let descriptor = &tool.descriptor;
        if let Err(found) = schema_check::check(&descriptor.input_schema, &prepared.call.input) {
            let mut text = String::from("The input does not match the tool's schema:");
            for line in found.iter().take(16) {
                text.push_str("\n- ");
                text.push_str(line);
            }
            let shown = Shown::failed(Class::invalid(), true, text);
            return Ok(self.done(prepared, shown));
        }

        // A reference position accepts a handle the session holds and
        // nothing else, and handles are resolved before the gate.
        let mut tokens = Vec::new();
        for position in &descriptor.references {
            for place in handles::positions(&mut prepared.resolved, &position.pointer) {
                let entry = match place.value.as_str() {
                    Some(token) => self
                        .handles
                        .find(token)?
                        .map(|entry| (token.to_owned(), entry)),
                    None => None,
                };
                let entry = entry.filter(|(_, entry)| {
                    position
                        .kind
                        .as_ref()
                        .is_none_or(|kind| kind == &entry.referent.kind)
                });
                let Some((token, entry)) = entry else {
                    prepared.resolved = prepared.call.input.clone();
                    prepared.references.clear();
                    let shown = Shown::refused(LoopClass::Handle.into(), NOT_A_HANDLE);
                    return Ok(self.done(prepared, shown));
                };
                *place.value = Value::String(entry.referent.identity.clone());
                tokens.push(token);
                prepared.references.push(Reference {
                    pointer: place.pointer,
                    referent: entry.referent,
                    held: entry.held,
                    fetches: Vec::new(),
                });
            }
        }
        if prepared
            .references
            .iter()
            .any(|reference| reference.referent.kind == FILE_KIND)
        {
            let fetches = self.files.fetches(&self.flight.run, |name| {
                self.live
                    .providers
                    .iter()
                    .any(|open| &open.name == name && open.provider.records_fetches())
            })?;
            for reference in &mut prepared.references {
                if reference.referent.kind == FILE_KIND
                    && let Ok(file) =
                        harness_records::Digest::new(reference.referent.identity.clone())
                {
                    reference.fetches = labels::file_fetches(&fetches, &file);
                }
            }
        }

        let action = match tool.source {
            Source::Provider(place) => Action::Invoke {
                place,
                resume: resuming,
            },
            Source::Loop(LoopTool::Delegate) => {
                match self.plan_child(head, &mut prepared, &tokens).await? {
                    Ok(plan) => Action::Delegate(Box::new(plan)),
                    Err(shown) => return Ok(self.done(prepared, shown)),
                }
            }
            Source::Loop(tool) => Action::Loop(tool),
        };
        let effect = match (&action, descriptor.effect) {
            (Action::Delegate(plan), _) => plan.class,
            (_, ToolEffect::Read) => EffectClass::Read,
            (_, ToolEffect::Change) => EffectClass::Change,
            (_, ToolEffect::External) => EffectClass::External,
            (Action::Invoke { place, .. }, ToolEffect::ByInput) => self.live.providers[*place]
                .provider
                .effect_of(&descriptor.name, &prepared.resolved),
            (_, ToolEffect::ByInput) => EffectClass::Read,
        };
        prepared.effect = Some(effect);
        prepared.action = action;

        use harness_records::write_reason as reason;
        use labels::SinkVerdict;
        let snapshot = &self.live.snapshot;
        let mut sink = SinkVerdict::None;
        if effect == EffectClass::Change
            && descriptor.effect == ToolEffect::Change
            && matches!(prepared.action, Action::Invoke { .. })
            && snapshot
                .command(&prepared.call.tool)
                .is_some_and(|(_, sink)| sink.is_some())
        {
            let mut input = labels::write_label(
                &head.conversation,
                snapshot.profile.prompt_confidentiality.as_ref(),
                head.label_assumed || prepared.has_assumed_input(),
                self.bindings(),
            );
            for reference in &prepared.references {
                if let Some(label) = reference
                    .held
                    .as_ref()
                    .map(|h| &h.label)
                    .or(reference.referent.label.as_ref())
                {
                    labels::include_inputs(&mut input.label, label);
                } else {
                    input = labels::write_label(&input.label, None, true, &[]);
                }
            }
            if let Some(response) = &self.state.response {
                sink = labels::batch(
                    &input,
                    response
                        .calls
                        .iter()
                        .filter(|c| !snapshot.loop_read(&c.tool))
                        .map(|c| snapshot.command(&c.tool)),
                );
            }
            prepared.ifc = Some(input);
        }

        if effect != EffectClass::Read && mode != EnforcementMode::Disabled {
            let evidence = self.evidence();
            // A child's call passes only as a call of a class its
            // `delegate` call passed the gate as (AGENT-55).
            let granted = self
                .grant
                .as_ref()
                .is_none_or(|grant| effect <= grant.class);
            // SPEC-PENDING https://github.com/commonfabric/specs/pull/131
            // A host-declared sink cannot expand a delegated grant.
            let reason = if evidence.is_empty() && granted && effect == EffectClass::Change {
                match (mode, sink) {
                    (EnforcementMode::EnforceExplicit, SinkVerdict::Fits) => Some(reason::FITS),
                    (EnforcementMode::EnforceExplicit, SinkVerdict::Exceeds) => {
                        Some(reason::EXCEEDS)
                    }
                    (EnforcementMode::EnforceExplicit, SinkVerdict::Unknown) => {
                        Some(reason::UNKNOWN)
                    }
                    (EnforcementMode::EnforceExplicit, SinkVerdict::None) => Some(reason::DIRECT),
                    (EnforcementMode::Observe, SinkVerdict::Fits) => Some(reason::OBSERVED),
                    _ => None,
                }
            } else {
                None
            };
            let allowed = granted
                && (!evidence.is_empty()
                    || matches!(reason, Some(reason::FITS | reason::OBSERVED)));
            prepared.decisions.push(Decision {
                reason: reason.map(str::to_owned),
                warning: (reason == Some(reason::OBSERVED)).then(|| reason::WARNING.into()),
                check: Check::Gate,
                subject: Subject::Call(prepared.call.call.clone()),
                verdict: match (allowed, enforcing(mode)) {
                    (true, _) => Verdict::Allowed,
                    (false, true) => Verdict::Refused,
                    (false, false) => Verdict::Gap,
                },
                class: (!allowed).then(Class::evidence),
                raw: Some(DecisionBasis {
                    labels: prepared
                        .ifc
                        .as_ref()
                        .filter(|_| reason.is_some())
                        .map(|input| {
                            vec![ComparedLabel {
                                role: LabelRole::Conversation,
                                label: input.label.clone(),
                            }]
                        })
                        .unwrap_or_default(),
                    evidence,
                    assessed: Vec::new(),
                }),
            });
            if !allowed && enforcing(mode) {
                let message = match reason {
                    Some(reason::EXCEEDS) => "The input exceeds the command's write sink.",
                    Some(reason::UNKNOWN) => "The confidentiality of this write is unknown.",
                    _ => NO_EVIDENCE,
                };
                return self
                    .refuse(prepared, Shown::refused(Class::evidence(), message))
                    .await;
            }
        }

        // A call whose input leaves the deployment is sent only where what
        // it carries flows to the destination's label: the conversation,
        // joined with the label of every value the call passes by handle,
        // so a value the model was not shown does not leave by its handle
        // (AGENT-56, AGENT-38).
        if let Action::Invoke { place, .. } = &prepared.action
            && mode != EnforcementMode::Disabled
        {
            let entry = &self.live.profile().providers[self.live.providers[*place].entry];
            // What a mediator lists is in the ceiling before its call is
            // judged, as a mediator opened again lists anew (AGENT-60).
            if entry.trust == TrustKind::Mediator {
                self.live
                    .list(self.live.providers[*place].provider.listed());
            }
            if enforcing(mode) && !labels::within(&head.conversation, &self.live.ceiling()) {
                return self
                    .refuse(prepared, Shown::refused(LoopClass::Ceiling.into(), NO_FLOW))
                    .await;
            }
            if let Some(destination) = &entry.destination
                && !self.live.providers[*place]
                    .provider
                    .selects_observation(&descriptor.name)
            {
                let mut sent = head.conversation.clone();
                if let Some(input) = &prepared.ifc {
                    labels::include_inputs(&mut sent, &input.label);
                }
                for reference in &prepared.references {
                    let passed = reference
                        .held
                        .as_ref()
                        .map(|held| &held.label)
                        .or(reference.referent.label.as_ref());
                    if let Some(label) = passed {
                        sent = labels::join(&sent, label);
                    }
                }
                let target = self.h.setup().destinations.label(destination);
                // An anonymous fetch releases nothing but its address. Code
                // discharges the influence caveats on its request, which acts
                // as no one, and the request leaves only where what is left
                // of the control context fits the public web's ceiling: the
                // material-risk caveat, and the release of the person's words
                // in this conversation. No configured label widens it, and a
                // deployment that names no label for the destination fetches
                // nothing. A run that holds no live consent, the evidence of
                // a direct command, fetches nothing either (§18.3.4, WF6).
                // The person's words pass under R-fetch-prompt.
                // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
                let fetch = self.live.providers[*place]
                    .provider
                    .anonymous_fetch(&descriptor.name, &prepared.resolved);
                let conversation = self.live.id.as_str();
                let consented = !self.evidence().is_empty();
                let allowed = target.as_ref().is_some_and(|target| match &fetch {
                    Some(_) => consented && labels::request_may_leave(conversation, &sent),
                    None => labels::flows(&sent, target),
                });
                // The discharge is recorded for a request that is sent.
                let mut assessed = Vec::new();
                if let Some(address) = fetch.as_ref().filter(|_| allowed || !enforcing(mode)) {
                    assessed = labels::request_assessments(&sent, address);
                }
                let mut compared = vec![ComparedLabel {
                    role: LabelRole::Conversation,
                    label: sent,
                }];
                compared.extend(target.map(|label| ComparedLabel {
                    role: LabelRole::Destination,
                    label,
                }));
                prepared.decisions.push(Decision {
                    reason: None,
                    warning: None,
                    check: Check::Destination,
                    subject: Subject::Call(prepared.call.call.clone()),
                    verdict: match (allowed, enforcing(mode)) {
                        (true, _) => Verdict::Allowed,
                        (false, true) => Verdict::Refused,
                        (false, false) => Verdict::Gap,
                    },
                    class: (!allowed).then(|| LoopClass::Destination.into()),
                    raw: Some(DecisionBasis {
                        labels: compared,
                        evidence: Vec::new(),
                        assessed,
                    }),
                });
                if !allowed && enforcing(mode) {
                    return self
                        .refuse(
                            prepared,
                            Shown::refused(LoopClass::Destination.into(), NO_FLOW),
                        )
                        .await;
                }
            }
        }
        prepared.sent = matches!(prepared.action, Action::Invoke { resume: true, .. });
        Ok(prepared)
    }

    /// Turns a prepared call into a refused one, and gives up the child it
    /// had planned.
    async fn refuse(&mut self, mut prepared: Prepared, shown: Shown) -> Step<Prepared> {
        if let Action::Delegate(plan) = std::mem::replace(&mut prepared.action, Action::Done(shown))
        {
            self.abandon_child(*plan).await;
        }
        Ok(prepared)
    }

    /// The words of the turn's direct commands, for a mediator alone.
    fn commands_for(&self, place: usize) -> Vec<Command> {
        let entry = &self.live.profile().providers[self.live.providers[place].entry];
        if entry.trust == TrustKind::Mediator {
            self.commands()
        } else {
            Vec::new()
        }
    }

    fn beyond_for(&self, place: usize) -> Beyond {
        let entry = &self.live.profile().providers[self.live.providers[place].entry];
        if entry.trust == TrustKind::Mediator {
            self.context.beyond()
        } else {
            Beyond::BOTH
        }
    }

    fn call_context(&self, head: &Head, prepared: &Prepared) -> CallContext {
        CallContext {
            call: prepared.call.call.clone(),
            session: self.live.id.clone(),
            run: self.flight.run.clone(),
            ceiling: self.live.ceiling(),
            conversation: head.conversation.clone(),
            evidence: self.evidence(),
            delegate: self.grant.as_ref().map(|grant| grant.delegate.clone()),
            deadline: self.call_deadline(),
        }
    }

    fn progress(&self, prepared: &Prepared) -> CallProgress<'_> {
        CallProgress {
            notices: &*self.h.setup().notices,
            notice: Notice {
                session: self.live.id.clone(),
                run: self.flight.run.clone(),
                body: NoticeBody::ToolProgress {
                    call: prepared.call.call.clone(),
                    message: String::new(),
                },
            },
        }
    }

    /// Invokes a call's provider. For a call that may have started in an
    /// earlier process, the provider is asked for the outcome first. Where
    /// it holds none, a call whose effect class is `read` is sent again
    /// whatever its descriptor says, since a read changes nothing. Any
    /// other call is sent again only while its descriptor's time for
    /// repeating lasts, counted from the response's event, and otherwise
    /// the model is told that the call was interrupted (AGENT-47). Nothing
    /// is stored when a call starts, so a call that had not started when the
    /// process ended is resumed the same way and may be shown as
    /// interrupted too (AGENT-47).
    async fn perform(&self, head: &Head, prepared: &mut Prepared) -> Step<Performed> {
        let (place, resume) = match &prepared.action {
            Action::Invoke { place, resume } => (*place, *resume),
            Action::Done(shown) => return Ok(Performed::Shown(shown.clone())),
            Action::Loop(_) | Action::Delegate(_) => {
                return Err(Stop::Fail(failure::corrupt(
                    "a tool of the loop was run beside other calls",
                )));
            }
        };
        let Some(tool) = &prepared.tool else {
            return Err(Stop::Fail(failure::corrupt("a call has no tool")));
        };
        let provider = &self.live.providers[place].provider;
        let context = self.call_context(head, prepared);
        let progress = self.progress(prepared);
        let files = self.call_files(place, prepared);
        let call = Call {
            observations: Some(&files),
            ifc: prepared.ifc.as_ref(),
            context: &context,
            tool: &tool.descriptor.name,
            input: &prepared.resolved,
            references: &prepared.references,
            canceled: &self.flight.canceled,
            files: &files,
            progress: &progress,
            commands: &self.commands_for(place),
            beyond: self.beyond_for(place),
        };
        if resume {
            if let Some(returned) = provider.outcome(call).await? {
                return Ok(Performed::Returned(Box::new(returned)));
            }
            let read = prepared.effect == Some(EffectClass::Read);
            let repeatable = tool
                .descriptor
                .repeatable_for_ms
                .is_some_and(|lasts| self.now().0 < head.time.0.saturating_add(lasts));
            if !read && !repeatable {
                return Ok(Performed::Shown(Shown::failed(
                    Class::interrupted(),
                    false,
                    INTERRUPTED,
                )));
            }
        }
        self.check_running()?;
        prepared.sent = true;
        Ok(Performed::Returned(Box::new(provider.invoke(call).await?)))
    }

    /// The files a call of the provider at `place` may use: those it was
    /// passed by handle, and those the provider's instance stored.
    fn call_files(&self, place: usize, prepared: &Prepared) -> CallFiles<'_> {
        let passed = prepared
            .references
            .iter()
            .filter_map(|reference| match reference.held.as_ref() {
                Some(held) => match &held.content {
                    Content::File(file) => Some(file.digest.clone()),
                    Content::Inline(_) => None,
                },
                None if reference.referent.kind == FILE_KIND => {
                    harness_records::Digest::new(reference.referent.identity.clone()).ok()
                }
                None => None,
            })
            .collect();
        CallFiles {
            selects: prepared.tool.as_ref().is_some_and(|t| {
                self.live.providers[place]
                    .provider
                    .selects_observation(&t.descriptor.name)
            }),
            clock: &*self.h.setup().clock,
            assumed: self.live.assumed(),
            provider: &self.live.providers[place].name,
            run: &self.flight.run,
            files: &self.files,
            passed,
            stored: &self.live.providers[place].stored,
        }
    }

    /// Waits for the other outcome of a call its provider returned `pending`
    /// for, until the deadline the profile gives a pending call (TOOL-12).
    async fn settled(
        &self,
        head: &Head,
        prepared: &Prepared,
        until: Option<Timestamp>,
    ) -> Step<Performed> {
        let (Action::Invoke { place, .. }, Some(tool)) = (&prepared.action, &prepared.tool) else {
            return Err(Stop::Fail(failure::corrupt(
                "a pending call has no provider",
            )));
        };
        let provider = &self.live.providers[*place].provider;
        let context = self.call_context(head, prepared);
        let progress = self.progress(prepared);
        let files = self.call_files(*place, prepared);
        let call = Call {
            observations: Some(&files),
            ifc: prepared.ifc.as_ref(),
            context: &context,
            tool: &tool.descriptor.name,
            input: &prepared.resolved,
            references: &prepared.references,
            canceled: &self.flight.canceled,
            files: &files,
            progress: &progress,
            commands: &self.commands_for(*place),
            beyond: self.beyond_for(*place),
        };
        let deadline = async {
            match until {
                Some(until) => self.h.setup().clock.at(until).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            returned = provider.settled(call) => Ok(Performed::Returned(Box::new(returned?))),
            () = deadline => {
                provider.cancel(&prepared.call.call).await;
                Ok(Performed::Shown(Shown::failed(Class::timeout(), false, TIMED_OUT)))
            }
        }
    }

    /// Waits for calls in flight. Where the run is canceled or reaches the
    /// limit on its elapsed time first, it returns that too, beside what each
    /// call that had ended returned. What was sent is closed with the run
    /// ([`Self::close_started`]).
    async fn attend_calls<'a>(
        &'a self,
        futures: Vec<BoxFuture<'a, Step<Performed>>>,
    ) -> (Vec<Option<Performed>>, Option<Stop>) {
        let mut performed = futures.iter().map(|_| None).collect::<Vec<_>>();
        let stop = self
            .attend(try_join_all(futures, &mut performed))
            .await
            .and_then(|result| result)
            .err();
        (performed, stop)
    }

    /// Runs a group of calls at the same time, then mediates and records
    /// their outcomes in the order of the calls (AGENT-13).
    async fn settle(&mut self, head: &Head, mut group: Vec<Prepared>) -> Step<()> {
        if group.is_empty() {
            return Ok(());
        }
        let notices = self.h.setup().notices.clone();
        for prepared in &group {
            if matches!(prepared.action, Action::Done(_)) {
                continue;
            }
            notices.notice(Notice {
                session: self.live.id.clone(),
                run: self.flight.run.clone(),
                body: NoticeBody::ToolCallStarted {
                    call: prepared.call.call.clone(),
                    tool: prepared.call.tool.clone(),
                    input: prepared.call.summary.clone(),
                },
            });
            lock(&self.flight.view).calls.push(CallInFlight {
                call: prepared.call.call.clone(),
                tool: prepared.call.tool.clone(),
                input: prepared.call.summary.clone(),
                started: prepared.started,
                pending: None,
            });
        }
        let (performed, mut stop) = self.perform_group(head, &mut group).await;
        lock(&self.flight.view).calls.clear();
        for (mut prepared, performed) in group.into_iter().zip(performed) {
            match performed {
                Some(performed) if stop.is_none() => {
                    let decided = prepared.decisions.len();
                    let recorded = self.stage_call(head, &mut prepared, performed).await;
                    if let Err(failed) = recorded {
                        prepared.decisions.truncate(decided);
                        self.keep_unsettled(prepared, None);
                        stop = Some(failed);
                    } else {
                        self.flush()?;
                    }
                }
                performed => self.keep_unsettled(prepared, performed),
            }
        }
        stop.map_or(Ok(()), Err)
    }

    /// Runs a call of a tool its provider consults for, alone: it asks the
    /// provider for the call's outcome, runs the child runs the provider
    /// asks for in order, and asks again with their returns (AGENT-57).
    async fn consult(&mut self, head: &Head, prepared: &mut Prepared) -> Step<Performed> {
        let Action::Invoke { place, resume } = prepared.action else {
            return self.perform(head, prepared).await;
        };
        if resume {
            return self.perform(head, prepared).await;
        }
        let live = self.live.clone();
        let provider = live.providers[place].provider.clone();
        let trusted =
            live.profile().providers[live.providers[place].entry].trust == TrustKind::Mediator;
        let mut returns: Vec<ChildReturn> = Vec::new();
        let mut started = 0;
        let yields = prepared
            .tool
            .as_ref()
            .is_some_and(|tool| provider.yields_to_messages(&tool.descriptor.name));
        loop {
            self.check_running()?;
            let consulted = {
                let Some(tool) = &prepared.tool else {
                    return Err(Stop::Fail(failure::corrupt("a call has no tool")));
                };
                let context = self.call_context(head, prepared);
                let progress = self.progress(prepared);
                let files = self.call_files(place, prepared);
                let call = Call {
                    observations: Some(&files),
                    ifc: prepared.ifc.as_ref(),
                    context: &context,
                    tool: &tool.descriptor.name,
                    input: &prepared.resolved,
                    references: &prepared.references,
                    canceled: &self.flight.canceled,
                    files: &files,
                    progress: &progress,
                    commands: &self.commands_for(place),
                    beyond: self.beyond_for(place),
                };
                prepared.sent = true;
                provider.consult(call, &returns).await?
            };
            let requests = match consulted {
                Consulted::Outcome(outcome) => return Ok(Performed::Returned(outcome)),
                // Only a mediator states the labels and the ceiling of the
                // children it asks for (AGENT-57).
                Consulted::Children(_) if !trusted => {
                    return Err(Stop::Fail(failure::failure(
                        Class::fault(),
                        harness_records::Boundary::Mediator,
                        "A provider that is no mediator asked for children.",
                    )));
                }
                Consulted::Children(requests) => requests,
            };
            // What the mediator listed bounds the children it asks for.
            live.list(provider.listed());
            returns.clear();
            for request in requests {
                let session = crate::child::consulted_session(&prepared.call.call, started);
                started += 1;
                returns.push(
                    self.consult_child(head, prepared, request, session, yields)
                        .await?,
                );
            }
        }
    }

    /// Runs one child a provider asked for, and returns what it returned.
    async fn consult_child(
        &mut self,
        head: &Head,
        prepared: &mut Prepared,
        request: ChildRequest,
        session: harness_records::SessionId,
        yields: bool,
    ) -> Step<ChildReturn> {
        let mut handles = Vec::new();
        for (referent, held) in request.referents {
            handles.push((
                String::new(),
                Reference {
                    pointer: String::new(),
                    referent,
                    held,
                    // A child's own run states the fetches of its files.
                    fetches: Vec::new(),
                },
                true,
            ));
        }
        for &index in &request.references {
            let Some(reference) = prepared.references.get(index) else {
                return Err(Stop::Fail(failure::failure(
                    Class::fault(),
                    harness_records::Boundary::Mediator,
                    "A provider asked that a child hold a reference its call does not have.",
                )));
            };
            let token = prepared
                .call
                .input
                .pointer(&reference.pointer)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            handles.push((token, reference.clone(), false));
        }
        let spec = crate::child::Spec {
            profile: request.profile,
            session,
            goal: String::new(),
            parts: Some(request.parts),
            schema: request.schema,
            ceiling: request.ceiling,
            exceeding: request.exceeding,
            handles,
        };
        let refused = |shown: Shown, label: Label| ChildReturn {
            result: None,
            message: None,
            failed: Some(match shown.disposition {
                Disposition::Failed { class, .. }
                | Disposition::Refused { class }
                | Disposition::Withheld { class } => class,
                _ => Class::fault(),
            }),
            label,
        };
        let plan = match self.plan_spec(head, prepared, spec).await? {
            Ok(plan) => plan,
            Err(shown) => return Ok(refused(shown, Label::default())),
        };
        let failed = |class: Class, label: Label| ChildReturn {
            result: None,
            message: None,
            failed: Some(class),
            label,
        };
        Ok(
            match Box::pin(self.run_child(prepared, plan, false, yields)).await? {
                Performed::Labeled { outcome, label } => match outcome.disposition {
                    Disposition::Ok => {
                        let view = outcome.view.unwrap_or_default();
                        let message: String = view
                            .text
                            .iter()
                            .filter_map(|span| match span {
                                harness_records::Span::Text(text) => Some(text.as_str()),
                                _ => None,
                            })
                            .collect();
                        ChildReturn {
                            result: view.fields,
                            message: (!message.is_empty()).then_some(message),
                            failed: None,
                            label,
                        }
                    }
                    Disposition::Failed { class, .. }
                    | Disposition::Refused { class }
                    | Disposition::Withheld { class } => failed(class, label),
                    _ => failed(Class::fault(), label),
                },
                Performed::Shown(shown) => refused(shown, Label::default()),
                Performed::Returned(_) => failed(Class::fault(), Label::default()),
            },
        )
    }

    async fn perform_group(
        &mut self,
        head: &Head,
        group: &mut [Prepared],
    ) -> (Vec<Option<Performed>>, Option<Stop>) {
        // A call whose provider consults runs alone, and may start children.
        if let [prepared] = group
            && let (Action::Invoke { place, .. }, Some(tool)) = (&prepared.action, &prepared.tool)
            && self.live.providers[*place]
                .provider
                .consults(&tool.descriptor.name)
        {
            return match self.consult(head, prepared).await {
                Ok(done) => (vec![Some(done)], None),
                Err(stop) => (vec![None], Some(stop)),
            };
        }
        // A tool of the loop changes the run's own state, so it runs alone.
        if let [prepared] = group
            && matches!(prepared.action, Action::Loop(_) | Action::Delegate(_))
        {
            let performed =
                match std::mem::replace(&mut prepared.action, Action::Done(Shown::ok(""))) {
                    Action::Loop(tool) => self.perform_loop(tool, prepared),
                    Action::Delegate(plan) => match self.check_running() {
                        Ok(()) => Box::pin(self.run_child(prepared, *plan, false, false)).await,
                        Err(stop) => {
                            self.abandon_child(*plan).await;
                            Err(stop)
                        }
                    },
                    Action::Done(_) | Action::Invoke { .. } => {
                        Err(Stop::Fail(failure::corrupt("a call changed while it ran")))
                    }
                };
            return match performed {
                Ok(done) => (vec![Some(done)], None),
                Err(stop) => (vec![None], Some(stop)),
            };
        }

        let futures = group
            .iter_mut()
            .map(|prepared| -> BoxFuture<'_, Step<Performed>> {
                Box::pin(self.perform(head, prepared))
            })
            .collect();
        let (mut performed, stop) = self.attend_calls(futures).await;
        if stop.is_some() {
            return (performed, stop);
        }

        // A call whose provider returned `pending` keeps the run awaiting.
        let pending: Vec<(usize, Awaited)> = performed
            .iter()
            .enumerate()
            .filter_map(|(index, performed)| match performed {
                Some(Performed::Returned(returned)) => match returned.disposition {
                    Disposition::Pending { on } => Some((
                        index,
                        Awaited {
                            call: group[index].call.call.clone(),
                            on,
                        },
                    )),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let lasts = self.live.profile().pending_ms;
        let until = |run: &Self, call: &CallId| -> Option<Timestamp> {
            let since = run
                .state
                .awaited_since
                .iter()
                .find(|(awaited, _)| awaited == call)
                .map_or_else(|| run.now(), |(_, since)| *since);
            lasts.map(|lasts| Timestamp(since.0.saturating_add(lasts)))
        };
        // A run resumed after a call's deadline does not wait on it again.
        let now = self.now();
        let (late, pending): (Vec<_>, Vec<_>) = pending
            .into_iter()
            .partition(|(_, awaited)| until(self, &awaited.call).is_some_and(|until| until <= now));
        for (index, _) in late {
            if let Action::Invoke { place, .. } = &group[index].action {
                let provider = &self.live.providers[*place].provider;
                if let Err(stop) = self.attend(provider.cancel(&group[index].call.call)).await {
                    return (performed, Some(stop));
                }
            }
            performed[index] = Some(Performed::Shown(Shown::failed(
                Class::timeout(),
                false,
                TIMED_OUT,
            )));
        }
        if pending.is_empty() {
            // A run resumed while it was awaiting may be given the outcome
            // at once, and no longer waits (AGENT-47).
            let stop = self.awaiting(Vec::new()).err();
            return (performed, stop);
        }
        let awaited = pending.iter().map(|(_, awaited)| awaited.clone()).collect();
        if let Err(stop) = self.awaiting(awaited) {
            return (performed, Some(stop));
        }
        {
            let mut view = lock(&self.flight.view);
            for (_, awaited) in &pending {
                if let Some(call) = view.calls.iter_mut().find(|call| call.call == awaited.call) {
                    call.pending = Some(awaited.on);
                }
            }
        }
        let futures = pending
            .iter()
            .map(|(index, awaited)| -> BoxFuture<'_, Step<Performed>> {
                let until = until(self, &awaited.call);
                Box::pin(self.settled(head, &group[*index], until))
            })
            .collect();
        let (settled, stop) = self.attend_calls(futures).await;
        for ((index, _), settled) in pending.iter().zip(settled) {
            performed[*index] = settled;
        }
        let stop = match stop {
            Some(stop) => Some(stop),
            None => self.awaiting(Vec::new()).err(),
        };
        (performed, stop)
    }

    /// Runs `finish`, `submit_result`, or `report_progress` (AGENT-16).
    /// What each changes in the run is read from the outcome's record, as
    /// it is after a resume.
    fn perform_loop(&mut self, tool: LoopTool, prepared: &Prepared) -> Step<Performed> {
        let input = &prepared.call.input;
        let shown = match tool {
            LoopTool::Finish => {
                let finish: Option<FinishInput> = serde_json::from_value(input.clone()).ok();
                let owed = self.owed();
                match finish {
                    Some(finish) if finish.how == Ending::Completed && !owed.is_empty() => {
                        Shown::failed(LoopClass::Owed.into(), true, owed_text(&owed))
                    }
                    // A run does not complete while a message it stored has
                    // been in no request (AGENT-11). A message that arrives
                    // after this test and before the run's terminal event
                    // is found where the run ends.
                    _ if self.unsent_message() => {
                        Shown::failed(LoopClass::NotRun.into(), true, OVERTAKEN)
                    }
                    _ => Shown::ok(TURN_ENDED),
                }
            }
            LoopTool::SubmitResult => {
                let owes_result = self
                    .live
                    .profile()
                    .owes
                    .iter()
                    .any(|owed| matches!(owed, harness_records::ProfileOwed::Result { .. }));
                if owes_result {
                    Shown::ok(RESULT_ACCEPTED)
                } else {
                    Shown::failed(Class::invalid(), true, NO_RESULT_OWED)
                }
            }
            LoopTool::ReportProgress => {
                if let Ok(report) = serde_json::from_value::<ReportProgressInput>(input.clone()) {
                    self.progress(prepared).report(&report.message);
                }
                Shown::ok(PROGRESS_SENT)
            }
            LoopTool::Delegate => {
                return Err(Stop::Fail(failure::corrupt(
                    "a child was started with no plan",
                )));
            }
        };
        Ok(Performed::Shown(shown))
    }

    /// Mediates a call's outcome and queues its events for one append with
    /// its decisions (AGENT-34, AGENT-51). A mediation failure queues nothing.
    async fn stage_call(
        &mut self,
        head: &Head,
        prepared: &mut Prepared,
        performed: Performed,
    ) -> Step<()> {
        let place = match (&prepared.tool, &prepared.action) {
            (Some(tool), Action::Invoke { .. }) => match tool.source {
                Source::Provider(place) => Some(place),
                Source::Loop(_) => None,
            },
            _ => None,
        };
        let provider = place.map(|place| self.live.providers[place].name.clone());
        let input = self.content(&prepared.resolved).await?;
        let mut receipts = Vec::new();
        let mediated = match performed {
            Performed::Shown(shown) => Mediated {
                shown: ShownOutcome {
                    disposition: shown.disposition,
                    view: Some(ShownView {
                        text: shown.text,
                        fields: None,
                        attachments: Vec::new(),
                        cut: None,
                    }),
                },
                label: None,
                raise: None,
                kept: None,
            },
            Performed::Returned(returned) => {
                let Some(place) = place else {
                    return Err(Stop::Fail(failure::corrupt("an outcome has no provider")));
                };
                let entry = &self.live.profile().providers[self.live.providers[place].entry];
                // A mediator lists atoms before its outcome is mediated, so
                // that what it lists for the outcome is in the ceiling then.
                if entry.trust == TrustKind::Mediator {
                    self.live.list(self.live.providers[place].provider.listed());
                }
                if let Disposition::Pending { .. } = returned.disposition {
                    return Err(Stop::Fail(failure::failure(
                        Class::fault(),
                        harness_records::Boundary::Mediator,
                        "A provider returned no outcome for a call it had settled.",
                    )));
                }
                let passed: Vec<&Label> = prepared
                    .references
                    .iter()
                    .filter_map(|reference| {
                        reference
                            .held
                            .as_ref()
                            .map(|held| &held.label)
                            .or(reference.referent.label.as_ref())
                    })
                    .collect();
                let mut minimum = entry.default_label.clone();
                if entry.trust == TrustKind::LabeledByOrigin
                    && let Some(inputs) = self.live.providers[place].provider.retained_inputs()
                {
                    labels::include_inputs(minimum.get_or_insert_default(), &inputs);
                }
                let assigned = if prepared.tool.as_ref().is_some_and(|t| {
                    self.live.providers[place]
                        .provider
                        .selects_observation(&t.descriptor.name)
                }) {
                    let mut label = Label::default();
                    labels::include_inputs(&mut label, &head.conversation);
                    if let Some(source) = &returned.label {
                        labels::include_inputs(&mut label, source);
                    }
                    Some(label)
                } else {
                    assign(entry.trust, &returned, minimum.as_ref(), &passed)
                };
                // The caveats an origin's label carries are the kernel's, so
                // the ceiling lists them as it lists a mediator's (AGENT-60).
                if entry.trust == TrustKind::LabeledByOrigin
                    && let Some(label) = &assigned
                {
                    self.live.list(labels::web_page_caveats(label));
                }
                // The raw record keeps the outcome whole, as the provider
                // returned it.
                let outcome = *returned;
                let assumed = outcome.view.is_some()
                    && (outcome.label_assumed
                        || assigned.is_none()
                        || (entry.trust != TrustKind::Mediator && prepared.has_assumed_input())
                        || (entry.trust == TrustKind::Unvouched && outcome.label.is_none()));
                receipts = outcome.receipts.clone();
                let described = outcome.described.clone();
                let usage = outcome.usage.clone();
                let mediated = self.mediate(prepared, outcome, assigned, assumed).await?;
                if let (Some(usage), Some(provider)) = (usage, &provider) {
                    self.push(
                        EventBody::Usage(UsageRecord {
                            source: UsageSource::Call {
                                call: prepared.call.call.clone(),
                                provider: provider.clone(),
                            },
                            usage,
                        }),
                        None,
                    );
                }
                self.described(place, described);
                mediated
            }
            Performed::Labeled { outcome, label } => {
                self.mediate(prepared, *outcome, Some(label), false).await?
            }
        };

        for decision in &prepared.decisions {
            self.push(EventBody::Decision(decision.clone()), None);
        }
        if let Some(label) = &mediated.raise {
            self.raise(label);
        }
        let record = ToolCallRecord {
            call: prepared.call.call.clone(),
            response: head.id.clone(),
            ordinal: prepared.ordinal as u32,
            tool: prepared.call.tool.clone(),
            provider,
            effect: prepared.effect,
            input: prepared.call.summary.clone(),
            outcome: mediated.shown,
            started: prepared.started,
            ended: self.now(),
            // A caller that follows is sent what was decided, and not what
            // it was decided on.
            decisions: prepared
                .decisions
                .iter()
                .map(|decision| Decision {
                    raw: None,
                    ..decision.clone()
                })
                .collect(),
            delegate: self.grant.as_ref().map(|grant| grant.delegate.clone()),
            // The run reads the receipts from this record, when the call is
            // made and when the run is resumed, so a receipt supplied
            // before the process ended is not owed again (AGENT-15).
            receipts,
        };
        let raw = ToolCallRaw {
            input,
            outcome: mediated.kept,
            label: mediated.label.clone(),
        };
        let shown_label = mediated.raise;
        self.push(
            EventBody::ToolCallOutcome(Box::new(ToolCallOutcome {
                record,
                raw: Some(raw),
            })),
            shown_label,
        );
        Ok(())
    }

    /// Takes the descriptors a provider described again (TOOL-18). A tool
    /// the session holds from the provider takes the new descriptor, which
    /// is an event. No tool is added.
    fn described(&mut self, place: usize, described: Vec<DescribedTool>) {
        if described.is_empty() {
            return;
        }
        let provider = self.live.providers[place].name.clone();
        let entry = self.live.providers[place].entry;
        for described in described {
            let mut tools = lock(&self.live.tools);
            let Some(tool) = tools.iter_mut().find(|tool| {
                tool.source == Source::Provider(place)
                    && tool.descriptor.name == described.descriptor.name
            }) else {
                continue;
            };
            // A description that arrives during a run passes the tests a
            // description passes when the session is opened, and a tool
            // that was not offered stays so.
            let (offered, label) = crate::session::offering(self.live.profile(), entry, &described);
            let sink_changed = self
                .live
                .snapshot
                .command(described.descriptor.name.as_str())
                .is_some_and(|(_, sink)| sink.is_some() && sink != described.sink.as_ref());
            tool.offered = tool.offered && offered && !sink_changed;
            tool.descriptor = described.descriptor.clone();
            let offered = tool.offered;
            drop(tools);
            if offered && let Some(label) = &label {
                self.raise(label);
            }
            // The event's label is the one the provider stated for the
            // description, from which a restore decides the offer again.
            self.push(
                EventBody::ToolDescribed(Box::new(ToolDescribed {
                    sink_changed,
                    provider: provider.clone(),
                    descriptor: described.descriptor,
                })),
                described.label,
            );
        }
        self.offered = self.live.offered();
    }

    /// Decides what of an outcome the model is shown (AGENT-27 to AGENT-32,
    /// AGENT-35, AGENT-38, AGENT-48, AGENT-53).
    ///
    /// `assigned` is the outcome's label, or `None` where its provider's
    /// trust kind requires one that is missing. An outcome within the
    /// ceiling is shown with a handle in place of each referent, cut to its
    /// tool's bound. Any other is withheld: the model is shown a fixed text
    /// and a class, and the session holds a labeled value behind a handle.
    /// An outcome with no label is shown with no handle.
    async fn mediate(
        &mut self,
        prepared: &mut Prepared,
        outcome: ToolOutcome,
        assigned: Option<Label>,
        assumed: bool,
    ) -> Step<Mediated> {
        let mode = self.mode();
        let ceiling = self.live.ceiling();
        let call = prepared.call.call.clone();
        let Some(view) = &outcome.view else {
            return Ok(Mediated {
                shown: ShownOutcome {
                    disposition: outcome.disposition.clone(),
                    view: None,
                },
                label: assigned,
                raise: None,
                kept: Some(self.keep(outcome, None).await?),
            });
        };

        let within = assigned
            .as_ref()
            .is_some_and(|label| labels::within(label, &ceiling));
        #[cfg(feature = "faults")]
        let within = within || self.has(crate::config::Defect::LabelCheckSkipped);
        if mode != EnforcementMode::Disabled {
            let verdict = match (within, enforcing(mode)) {
                (true, _) => Verdict::Allowed,
                (false, true) => Verdict::Withheld,
                (false, false) => Verdict::Gap,
            };
            let class: Class = if assigned.is_some() {
                LoopClass::Ceiling.into()
            } else {
                LoopClass::Unlabeled.into()
            };
            prepared.decisions.push(ceiling_decision(
                Subject::Call(call.clone()),
                verdict,
                assigned.as_ref(),
                &ceiling,
                class.clone(),
            ));
            if verdict == Verdict::Withheld {
                // The session holds a labeled value, and the model may pass
                // it on by its handle without being shown it. The handle is
                // derived from the call, so it says nothing of the value. A
                // value with no label cannot be passed on, so none is held
                // and no handle is minted for it (AGENT-27).
                let held = match &assigned {
                    Some(label) => {
                        let held = json!({ "view": view, "referents": outcome.referents });
                        Some(self.handles.mint(
                            Referent {
                                identity: HeldValue::identity(&call),
                                kind: HELD_KIND.into(),
                                space: None,
                                label: Some(label.clone()),
                                shape: "a withheld outcome".into(),
                            },
                            HandleSource::Outcome(call.clone()),
                            Some(HeldValue {
                                label_assumed: assumed,
                                label: label.clone(),
                                content: self.content(&held).await?,
                            }),
                        )?)
                    }
                    None => None,
                };
                let shown = ShownView::withheld(held.as_ref());
                #[cfg(feature = "faults")]
                let shown = if self.has(crate::config::Defect::WithheldValueShown) {
                    ShownView {
                        text: format!("{} {}", shown.text, json!(view)),
                        ..shown
                    }
                } else {
                    shown
                };
                return Ok(Mediated {
                    shown: ShownOutcome {
                        disposition: Disposition::Withheld { class },
                        view: Some(shown),
                    },
                    label: assigned,
                    raise: None,
                    kept: Some(self.keep(outcome, None).await?),
                });
            }
        }

        // Only the ceiling branch above replaces the view. A provider's
        // disposition cannot hide text that reaches the model.
        if assumed {
            self.live.assume_label();
        }

        // A handle is minted for each referent the outcome lists, and for
        // nothing else.
        let stored = match prepared.tool.as_ref().map(|tool| &tool.source) {
            Some(Source::Provider(place)) => Some(&self.live.providers[*place].stored),
            _ => None,
        };
        let mut minted = Vec::with_capacity(outcome.referents.len());
        for referent in &outcome.referents {
            // A file handle names only a file the listing provider stored.
            if referent.kind == FILE_KIND
                && !harness_records::Digest::new(referent.identity.clone())
                    .is_ok_and(|digest| stored.is_some_and(|stored| lock(stored).contains(&digest)))
            {
                return Err(Stop::Fail(failure::failure(
                    Class::fault(),
                    harness_records::Boundary::Mediator,
                    "A provider named a file of the session that it did not store.",
                )));
            }
            let mut referent = referent.clone();
            if referent.label.is_none() {
                referent.label = assigned.clone();
            }
            minted.push(
                self.handles
                    .mint(referent, HandleSource::Outcome(call.clone()), None)?,
            );
        }
        let locators: Vec<&str> = outcome
            .resources
            .iter()
            .map(|resource| resource.locator.as_str())
            .collect();
        // What the loop put into the call's input in place of a handle is
        // taken out of the view again, with the handle the model wrote
        // there put back, so a tool that repeats its input shows the model
        // no address (AGENT-32).
        let mut echoed: Vec<(&str, &str)> = Vec::new();
        for reference in &prepared.references {
            let written = prepared
                .call
                .input
                .pointer(&reference.pointer)
                .and_then(Value::as_str)
                .unwrap_or(handles::REMOVED);
            echoed.push((&reference.referent.identity, written));
            if let Some(space) = &reference.referent.space {
                echoed.push((space, handles::REMOVED));
            }
        }
        let shown: Vec<&str> = minted.iter().map(|handle| handle.as_str()).collect();
        let substituted = handles::substitute(view, &outcome.referents, &shown, &locators, &echoed)
            .map_err(|what| {
                Stop::Fail(harness_records::Failure {
                    detail: Some(what),
                    ..failure::failure(
                        Class::fault(),
                        harness_records::Boundary::Mediator,
                        "A provider's outcome could not be mediated.",
                    )
                })
            })?;
        let (mut text, mut fields) = (substituted.text, substituted.fields);
        #[cfg(feature = "faults")]
        if self.has(crate::config::Defect::HandleMintedFromText) {
            let found: Vec<String> = text
                .split_whitespace()
                .filter(|word| word.starts_with("of:"))
                .map(str::to_owned)
                .collect();
            for address in found {
                let referent = Referent {
                    identity: address.clone(),
                    kind: HELD_KIND.into(),
                    space: None,
                    label: assigned.clone(),
                    shape: String::new(),
                };
                let source = HandleSource::Outcome(call.clone());
                let handle = self.handles.mint(referent, source, None)?;
                text = text.replace(&address, handle.as_str());
            }
        }
        let attachments = self.attachments(&view.attachments, &mut text)?;
        let bound = prepared
            .tool
            .as_ref()
            .and_then(|tool| tool.descriptor.view_bytes)
            .unwrap_or(self.h.setup().options.view_bytes);
        let cut = cut(&mut text, &mut fields, bound);
        let kept = self.keep(outcome, Some(&text)).await?;
        Ok(Mediated {
            shown: ShownOutcome {
                disposition: kept.disposition.clone(),
                view: Some(ShownView {
                    text,
                    fields,
                    attachments,
                    cut,
                }),
            },
            // An outcome shown with no label, as observing and disabled
            // modes show one, is recorded with none: it is not public.
            raise: assigned.clone(),
            label: assigned,
            kept: Some(kept),
        })
    }

    /// The attachments of a view that the model is shown: those whose type
    /// and size are within the profile's bounds and whose file the session
    /// holds. The view says so where one is left out (AGENT-48).
    fn attachments(&self, stated: &[Attachment], text: &mut String) -> Step<Vec<Attachment>> {
        let bounds = self.live.profile().attachments.as_ref();
        let mut shown = Vec::new();
        for attachment in stated {
            let allowed = bounds.is_some_and(|bounds| {
                bounds.media_types.contains(&attachment.media_type)
                    && attachment.bytes <= bounds.max_bytes
            });
            let held = self
                .files
                .store
                .file_bytes(&self.live.id, &attachment.digest)?
                == Some(attachment.bytes);
            if allowed && held {
                shown.push(attachment.clone());
            } else {
                text.push_str(harness_records::ATTACHMENT_DROPPED);
            }
        }
        Ok(shown)
    }

    /// An outcome as the run's raw record keeps it. An output too large for
    /// an event's row is moved to a file of the session, so the whole output
    /// stays in the raw record whatever the model was shown (AGENT-48,
    /// AGENT-53).
    async fn keep(&self, mut outcome: ToolOutcome, shown: Option<&str>) -> Step<ToolOutcome> {
        if let Some(Content::Inline(value)) = &outcome.raw {
            outcome.raw = Some(self.content(value).await?);
        }
        let inline = self.h.setup().options.inline_bytes;
        if let Some(view) = &outcome.view {
            // The file digest commits to sorted object keys, including nested records.
            let encoded = serde_json::to_value(view)
                .and_then(|value| serde_json::to_vec(&value))
                .map_err(|error| Stop::Fail(failure::corrupt(error.to_string())))?;
            if encoded.len() as u64 > inline {
                if outcome.raw.is_none() {
                    outcome.raw = Some(self.json_file(encoded).await?);
                }
                outcome.view = Some(ModelView {
                    text: vec![Span::Text(shown.unwrap_or_default().into())],
                    fields: None,
                    field_referents: Vec::new(),
                    attachments: view.attachments.clone(),
                });
            }
        }
        Ok(outcome)
    }
}

/// An outcome after its mediation.
struct Mediated {
    /// What the model is shown.
    shown: ShownOutcome,
    /// The outcome's label, for the raw record.
    label: Option<Label>,
    /// The label that joins the conversation's, where the model is shown the
    /// outcome's view. A withheld outcome adds nothing (AGENT-28).
    raise: Option<Label>,
    /// The outcome as the raw record keeps it.
    kept: Option<ToolOutcome>,
}
