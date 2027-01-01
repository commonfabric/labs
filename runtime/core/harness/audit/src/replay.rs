//! Reconstruct the observations, decisions and effects of each turn from
//! the log. A live export can end with a request or a call still in flight.

use commonfabric_core_kernel as kernel;
use harness_records::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::{Records, Result, require, terminal};

fn within(value: &Label, bound: &Label) -> bool {
    kernel::within_ceiling(&value.0, &bound.0)
}

/// Returns the single label for a role validated by `Records::decision`.
pub(super) fn compared(d: &Decision, role: LabelRole) -> Option<&Label> {
    d.raw
        .as_ref()?
        .labels
        .iter()
        .find(|l| l.role == role)
        .map(|l| &l.label)
}

pub(super) fn enforcing(mode: EnforcementMode) -> bool {
    matches!(
        mode,
        EnforcementMode::EnforceStrict | EnforcementMode::EnforceExplicit
    )
}

/// Duplicate clauses and their order have no bearing on clearance.
fn joined(before: &Label, added: &Label, after: &Label) -> bool {
    let join = Label(kernel::join_labels(&before.0, &added.0));
    within(&join, after) && within(after, &join) && join.0.integrity == after.0.integrity
}

fn rank(mode: EnforcementMode) -> u8 {
    match mode {
        EnforcementMode::Disabled => 0,
        EnforcementMode::Observe => 1,
        EnforcementMode::EnforceExplicit => 2,
        EnforcementMode::EnforceStrict => 3,
    }
}

impl Records {
    /// A message arriving while the model is answering cannot authorize
    /// the calls in that answer. A child receives the parent's authority
    /// at the response that delegated to it, even in a live export.
    pub(super) fn bindings(&self, call: &CallId) -> Result<Vec<PromptEvidence>> {
        if let Some(grant) = &self.grant {
            return Ok(grant.clone());
        }
        let mut parts = Vec::new();
        let mut released: Option<u64> = None;
        for event in &self.events {
            match &event.body {
                EventBody::TurnStarted(turn) => {
                    released = None;
                    parts.clear();
                    parts.push((None, &turn.parts));
                }
                EventBody::TurnMessage(message) if message.source == MessageSource::Caller => {
                    parts.push((Some(event.position), &message.parts))
                }
                EventBody::ModelMessage(m) => {
                    // Only the first response to see queued parts records their release.
                    released = released.max(m.raw.as_ref().and_then(|r| r.through));
                    if !m.calls.iter().any(|c| &c.call == call) {
                        continue;
                    }
                    return Ok(parts
                        .iter()
                        .filter(|(position, _)| position.is_none() || *position < released)
                        .flat_map(|(_, v)| v.iter())
                        .filter_map(|part| part.raw.as_ref()?.evidence.clone())
                        .collect());
                }
                _ => {}
            }
        }
        Err("AGENT-30: gate without a call")
    }

    pub(super) fn replay(
        &self,
        parent: Option<&Records>,
        children: &BTreeMap<CallId, Records>,
        usage: &UsageLedger,
    ) -> Result<()> {
        let snapshot = &self.snapshot;
        let profile = &snapshot.profile;
        let mode = profile.enforcement;
        require(
            snapshot.model.gateway == profile.model.gateway
                && snapshot.model.model == profile.model.model
                && snapshot
                    .providers
                    .iter()
                    .map(|p| &p.name)
                    .eq(profile.providers.iter().map(|p| &p.name)),
            "AUD-1: inconsistent snapshot",
        )?;
        require(
            snapshot
                .reduced_assurance
                .iter()
                .filter_map(|r| {
                    if let ReducedAssurance::Mode { mode } = r {
                        Some(*mode)
                    } else {
                        None
                    }
                })
                .eq((!enforcing(mode)).then_some(mode)),
            "AUD-7: enforcement disclosure",
        )?;
        require(
            snapshot
                .reduced_assurance
                .contains(&ReducedAssurance::GeneralNetwork)
                == matches!(profile.network, NetworkPosture::General {}),
            "AUD-14: network disclosure",
        )?;
        for provider in &profile.providers {
            require(
                provider.trust != TrustKind::LabeledByOrigin
                    || !enforcing(mode)
                    || provider.default_label.is_some(),
                "AUD-13: origin without a default label",
            )?;
            if provider.trust == TrustKind::Unvouched {
                require(
                    mode != EnforcementMode::EnforceStrict
                        && (!enforcing(mode) || provider.default_label.is_some())
                        && snapshot.reduced_assurance.contains(
                            &ReducedAssurance::UnvouchedProvider {
                                provider: provider.name.clone(),
                            },
                        ),
                    "AUD-13: unvouched provider",
                )?;
            }
        }
        if let Some(parent) = parent {
            require(
                rank(mode) >= rank(parent.snapshot.profile.enforcement),
                "AUD-15: weaker child enforcement",
            )?;
            require(
                !enforcing(parent.snapshot.profile.enforcement)
                    || within(&profile.ceiling, &parent.snapshot.profile.ceiling),
                "AUD-23: child ceiling",
            )?;
        }
        let mut seen = BTreeSet::new();
        let mut captures = BTreeMap::new();
        let mut disclosed = crate::outcomes::Disclosed::at_open(&self.handles);
        let mut pending = VecDeque::new();
        // The event after which the calls that can share a batch begin.
        let mut batch = 0;
        let mut decisions = Vec::new();
        let mut active = None;
        let mut attempts = BTreeMap::new();
        let mut refused = BTreeSet::new();
        let mut answered = BTreeSet::new();
        let mut calls = BTreeSet::new();
        let mut started = BTreeMap::new();
        let mut completed = BTreeMap::new();
        let mut prior = None;
        let mut assumed = false;
        let mut ledger = usage.runs.iter();
        let mut resources = Vec::new();
        let mut sources = ReportedSources::default();
        let mut records = Vec::new();
        for (i, event) in self.events.iter().enumerate() {
            require(
                matches!(event.schema.revision, 3..=10)
                    && event.session == snapshot.session
                    && event.position == i as u64
                    && (i == 0 || self.events[i - 1].time <= event.time)
                    && event.id.as_str() == format!("{}-e{i}", event.session),
                "AGENT-45: event sequence",
            )?;
            require(
                (i == 0) == matches!(event.body, EventBody::SessionOpened(_)),
                "AGENT-45: session opening",
            )?;
            let labels = event.labels.as_ref().ok_or("AUD-9: missing event labels")?;
            require(
                !assumed || labels.label_assumed,
                "AUD-8: lost assumed label",
            )?;
            assumed = labels.label_assumed;
            let current = &labels.conversation;
            require(
                !enforcing(mode) || current.0.within_observation(&profile.ceiling.0),
                "AGENT-26: conversation above ceiling",
            )?;
            if let Some(before) = prior {
                require(within(before, current), "AUD-8: conversation label fell")?;
                if !matches!(event.body, EventBody::ToolDescribed(_)) {
                    require(
                        labels
                            .event
                            .as_ref()
                            .map_or(before == current, |l| joined(before, l, current)),
                        "AGENT-28: wrong conversation join",
                    )?;
                }
            }
            prior = Some(current);
            if let EventBody::TurnStarted(turn) = &event.body {
                require(
                    active.is_none() && seen.insert(&turn.run),
                    "AGENT-11: overlapping or repeated run",
                )?;
                active = Some((&turn.turn, &turn.run));
                pending.clear();
                started.clear();
                completed.clear();
                records.clear();
                resources.clear();
                sources = ReportedSources::default();
            }
            if event.run.is_some() || event.turn.is_some() {
                require(
                    active.is_some() && event.turn.as_ref().zip(event.run.as_ref()) == active,
                    "AGENT-11: wrong turn",
                )?;
            } else {
                require(
                    matches!(
                        event.body,
                        EventBody::SessionOpened(_)
                            | EventBody::SessionClosed(_)
                            | EventBody::Decision(_)
                    ),
                    "AGENT-11: missing run",
                )?;
            }
            match &event.body {
                EventBody::SessionOpened(open) => require(
                    open.profile == snapshot.profile_name && event.time == snapshot.opened,
                    "AH-ART-1: snapshot opening",
                )?,
                EventBody::SessionClosed(_) => require(
                    active.is_none() && i + 1 == self.events.len(),
                    "RUN-3: events after close",
                )?,
                EventBody::TurnMessage(TurnMessage {
                    parts,
                    source: MessageSource::Loop,
                }) => {
                    for part in parts {
                        require(
                            part.role == PromptRole::Context
                                && part.raw.as_ref().is_none_or(|raw| {
                                    raw.stated_role == PromptRole::Context && raw.evidence.is_none()
                                }),
                            "AUD-22: loop note carries command authority",
                        )?;
                        if let Some(image) = part.content.as_image() {
                            self.file(&image.digest, image.bytes)?;
                        }
                    }
                }
                EventBody::TurnStarted(TurnStarted { parts, .. })
                | EventBody::TurnMessage(TurnMessage {
                    parts,
                    source: MessageSource::Caller,
                }) => {
                    let prompt = profile
                        .prompt_confidentiality
                        .as_ref()
                        .map(Confidentiality::label);
                    let mut combined: Option<Label> = None;
                    for part in parts {
                        let raw = part.raw.as_ref().ok_or("AUD-9: missing prompt record")?;
                        require(
                            prompt.as_ref().is_none_or(|p| within(p, &raw.label))
                                && raw
                                    .stated_label
                                    .as_ref()
                                    .is_none_or(|l| within(l, &raw.label))
                                && (!enforcing(mode)
                                    || raw.label.0.within_observation(&profile.ceiling.0)),
                            "AGENT-26: prompt label",
                        )?;
                        if let Some(image) = part.content.as_image() {
                            self.file(&image.digest, image.bytes)?;
                        }
                        combined = Some(combined.map_or_else(
                            || raw.label.clone(),
                            |l| Label(kernel::join_labels(&l.0, &raw.label.0)),
                        ));
                        require(
                            part.role == PromptRole::Quote || !raw.label.0.has_caveat(),
                            "AUD-22: caveated prompt outside a quote",
                        )?;
                        require(
                            part.role != PromptRole::DirectCommand || raw.evidence.is_some(),
                            "AUD-22: command without evidence",
                        )?;
                        if let Some(binding) = &raw.evidence {
                            let influence = &binding.influence.0;
                            let id = binding
                                .capture()
                                .filter(|id| !id.is_empty())
                                .ok_or("AUD-22: prompt binding")?;
                            let owner = (active, binding);
                            require(
                                raw.stated_role == part.role
                                    && influence.role == part.role.into()
                                    && binding
                                        .label
                                        .0
                                        .fits_prompt_slot(influence.role, &profile.ceiling.0)
                                    && (!binding.label.0.has_caveat()
                                        || within(&binding.label, &raw.label))
                                    && [
                                        &binding.source,
                                        &influence.kernel_name,
                                        &influence.surface,
                                        &influence.subject,
                                    ]
                                    .iter()
                                    .all(|s| !s.trim().is_empty() && !s.contains(char::is_control))
                                    && influence.value_digest == part.content.digest().to_bytes()
                                    && *captures.entry(id).or_insert(owner) == owner,
                                "AUD-22: prompt binding",
                            )?;
                        }
                    }
                    require(
                        match (&combined.or(prompt), &labels.event) {
                            (Some(a), Some(b)) => {
                                within(a, b) && within(b, a) && a.0.integrity == b.0.integrity
                            }
                            (None, None) => true,
                            _ => false,
                        },
                        "AGENT-28: prompt label",
                    )?;
                }
                EventBody::ModelAttempt(a) => {
                    require(
                        !refused.contains(&a.attempt)
                            && a.gateway == snapshot.model.gateway
                            && a.model == snapshot.model.model
                            && a.adapter == snapshot.model.adapter
                            && a.ended >= a.started
                            && attempts.insert(&a.attempt, &a.result).is_none(),
                        "AGENT-20: invalid attempt",
                    )?;
                }
                EventBody::ModelMessage(m) => {
                    require(
                        matches!(attempts.get(&m.attempt),Some(AttemptResult::Responded{response}) if *response==m.response)
                            && answered.insert(&m.attempt)
                            && labels.event.as_ref() == Some(current)
                            && pending.is_empty(),
                        "AUD-6: unmatched model message",
                    )?;
                    batch = event.position;
                    disclosed.advance();
                    let raw = m.raw.as_ref().ok_or("AUD-9: missing message inputs")?;
                    if let Some(v) = &raw.native_evidence {
                        self.value(v)?;
                    }
                    for (ordinal, call) in m.calls.iter().enumerate() {
                        require(calls.insert(&call.call), "AGENT-45: duplicate call")?;
                        pending.push_back((m, ordinal, call, current));
                    }
                }
                EventBody::Decision(d) => {
                    // A tool's release belongs to the descriptor under which
                    // the call ran. Reconcile it at the paired outcome.
                    if !matches!(d.subject, Subject::Call(_)) || d.check == Check::Ceiling {
                        self.decision(d, event.schema.revision, None)?;
                    }
                    if let Subject::ModelRequest(id) = &d.subject {
                        require(
                            d.check == Check::Destination
                                && compared(d, LabelRole::Conversation) == Some(current),
                            "AUD-14: model destination",
                        )?;
                        if d.verdict == Verdict::Refused {
                            require(
                                !attempts.contains_key(id) && refused.insert(id),
                                "AUD-4: refused model request",
                            )?;
                        }
                    }
                    if !matches!(
                        d.subject,
                        Subject::Prompt | Subject::PromptPart(_) | Subject::ModelRequest(_)
                    ) {
                        decisions.push((d, event.schema.revision));
                    }
                }
                EventBody::ToolCallOutcome(out) => {
                    let (message, ordinal, call, conversation) =
                        pending.pop_front().ok_or("AUD-6: unpaired outcome")?;
                    let record = &out.record;
                    require(
                        record.call == call.call
                            && record.response == message.response
                            && record.ordinal as usize == ordinal
                            && record.tool == call.tool
                            && record.input == call.input
                            && record.delegate.as_ref()
                                == snapshot.parent.as_ref().map(|p| &p.call)
                            && record.started <= record.ended,
                        "AUD-6: call order",
                    )?;
                    let input = message
                        .raw
                        .as_ref()
                        .and_then(|r| r.inputs.get(ordinal))
                        .ok_or("AGENT-53: missing input")?;
                    // The loop makes an outcome itself only from a child's return.
                    require(
                        record.provider.is_some()
                            || out.raw.as_ref().is_none_or(|raw| raw.outcome.is_none())
                            || record.tool == "delegate" && children.contains_key(&record.call),
                        "AUD-3: outcome without a provider",
                    )?;
                    let closed = self.events[i..]
                        .iter()
                        .find_map(terminal)
                        .is_some_and(|report| {
                            !matches!(report.outcome, RunOutcome::Completed { .. })
                        });
                    if let Some(child) = children.get(&record.call) {
                        // A run that ends after its restore was refused does
                        // not prepare its open calls, and a call that is
                        // refused when it is taken up again has no return of
                        // its child. Neither states a class.
                        let returned = out.raw.as_ref().is_some_and(|raw| raw.outcome.is_some());
                        require(
                            record
                                .effect
                                .map_or(closed || !returned, |effect| effect >= child.granted()),
                            "AUD-3: incorrect effect",
                        )?;
                    }
                    let (beside, tool) = self.described_call(out, event, input, batch, closed)?;
                    if !beside {
                        batch = event.position;
                        disclosed.advance();
                    }
                    self.outcome(
                        out,
                        event,
                        &decisions,
                        conversation,
                        (input, tool),
                        &mut disclosed,
                    )?;
                    if let Some(returned) = out.raw.as_ref().and_then(|r| r.outcome.as_ref()) {
                        resources.extend(returned.resources.iter().map(|r| (&record.call, r)));
                    }
                    sources.add(out, event.labels.as_ref().and_then(|l| l.event.as_ref()));
                    disclosed.calls.insert(record.call.clone());
                    if !beside {
                        disclosed.advance();
                    }
                    decisions.clear();
                    if let Some(child) = children.get(&record.call)
                        && let Some(label) = child
                            .events
                            .iter()
                            .rev()
                            .find(|e| terminal(e).is_some())
                            .and_then(|e| e.labels.as_ref())
                    {
                        let prompt = &child.snapshot.profile.prompt_confidentiality;
                        require(
                            event.schema.revision == 3
                                || prompt.as_ref().map_or(label.label_assumed, |c| {
                                    kernel::within_ceiling(
                                        &kernel::Label {
                                            confidentiality: c.0.clone(),
                                            integrity: vec![],
                                        },
                                        &label.conversation.0,
                                    )
                                }),
                            "AUD-8: missing child prompt label",
                        )?;
                        require(
                            out.raw.as_ref().and_then(|r| r.label.as_ref())
                                == Some(&label.conversation)
                                && (!label.label_assumed || assumed),
                            "AGENT-42: child return label",
                        )?;
                    }
                }
                EventBody::ChildStarted(ChildStarted { child })
                | EventBody::ChildCompleted(ChildCompleted { child }) => {
                    let held = children.get(&child.call).ok_or("RUN-18: missing child")?;
                    require(
                        held.snapshot.session == child.session
                            && child.records == child.session.as_str()
                            && profile.child_profiles.contains(&child.profile)
                            && snapshot
                                .child_profiles
                                .get(&child.profile)
                                .is_none_or(|p| p == &held.snapshot.profile),
                        "AGENT-43: child records",
                    )?;
                    if matches!(event.body, EventBody::ChildStarted(_)) {
                        require(
                            child.state.is_none()
                                && pending.iter().any(|(_, _, c, _)| c.call == child.call)
                                && started.insert(&child.call, child).is_none(),
                            "AGENT-43: child start",
                        )?;
                        disclosed.check_child(&held.handles)?;
                    } else {
                        require(
                            started.get(&child.call).is_some_and(|start| {
                                start.run == child.run && start.profile == child.profile
                            }),
                            "AGENT-43: child completion without a matching start",
                        )?;
                        let report = held
                            .events
                            .iter()
                            .find_map(terminal)
                            .ok_or("AGENT-43: missing child report")?;
                        let state = match report.outcome {
                            RunOutcome::Completed { .. } => TerminalState::Completed,
                            RunOutcome::Failed { .. } => TerminalState::Failed,
                            RunOutcome::Cancelled => TerminalState::Cancelled,
                        };
                        require(
                            child.state == Some(state)
                                && report.run == child.run
                                && completed.insert(&child.call, (child, report)).is_none(),
                            "AGENT-43: child terminal state",
                        )?;
                    }
                }
                EventBody::Usage(record) => records.push(record),
                _ => {}
            }
            if let Some(report) = terminal(event) {
                require(
                    report.mode == mode && report.reduced_assurance == snapshot.reduced_assurance,
                    "AUD-1: report posture",
                )?;
                require(
                    matches!(report.schema.revision, 2..=4)
                        && active == Some((&report.turn, &report.run))
                        && report.session == event.session
                        && report.started <= report.ended
                        && matches!(
                            (&event.body, &report.outcome),
                            (EventBody::RunCompleted(_), RunOutcome::Completed { .. })
                                | (EventBody::RunFailed(_), RunOutcome::Failed { .. })
                                | (EventBody::RunCancelled(_), RunOutcome::Cancelled)
                        ),
                    "AGENT-14: terminal report",
                )?;
                require(
                    report.children.len() == completed.len()
                        && report
                            .children
                            .iter()
                            .all(|c| completed.get(&c.call).is_some_and(|(held, _)| c == *held)),
                    "AGENT-43: child list",
                )?;
                require(
                    report
                        .resources
                        .iter()
                        .map(|r| (&r.call, &r.resource))
                        .eq(resources.iter().copied()),
                    "AH-ART-1: tool resource list",
                )?;
                require(report.sources == sources, "TOOL-6: list of sources")?;
                require(pending.is_empty(), "AUD-6: missing outcome")?;
                let children = report.children.iter().filter_map(|child| {
                    completed
                        .get(&child.call)
                        .map(|(_, r)| &r.usage.with_children)
                });
                crate::usage::ledger(
                    ledger.next(),
                    &report.run,
                    &records,
                    children,
                    Some(&report.usage),
                )?;
                active = None;
            }
        }
        if let Some((_, run)) = active
            && !records.is_empty()
        {
            crate::usage::ledger(ledger.next(), run, &records, std::iter::empty(), None)?;
        }
        require(ledger.next().is_none(), "RUN-18: extra usage")?;
        require(decisions.is_empty(), "AUD-3: orphan decision")?;
        self.handles(
            parent,
            &pending.iter().map(|(_, _, c, _)| &c.call).collect(),
        )
    }

    pub(super) fn decision(
        &self,
        d: &Decision,
        revision: u32,
        release: Option<usize>,
    ) -> Result<()> {
        let mode = self.snapshot.profile.enforcement;
        let basis = d.raw.as_ref().ok_or("AH-CFC-16: missing decision basis")?;
        require(
            mode != EnforcementMode::Disabled,
            "AUD-2: decision under disabled",
        )?;
        require(
            d.reason.is_none() && d.warning.is_none(),
            "AUD-2: reason of another check",
        )?;
        require(
            ((matches!(d.check, Check::Gate | Check::Destination) && revision >= 8)
                == basis.recipient.is_some())
                && (self.snapshot.schema.revision <= 8 || revision >= 8),
            "AGENT-56: inconsistent recipient",
        )?;
        let roles: &[LabelRole] = match d.check {
            Check::Gate | Check::Destination
                if revision >= 8
                    && matches!(d.subject, Subject::Call(_))
                    && compared(d, LabelRole::Conversation).is_none() =>
            {
                &[LabelRole::Value]
            }
            Check::Gate => &[LabelRole::Conversation],
            Check::Destination if revision <= 7 => {
                &[LabelRole::Conversation, LabelRole::Destination]
            }
            Check::Destination => &[LabelRole::Conversation],
            Check::Ceiling => &[LabelRole::Value, LabelRole::Ceiling],
        };
        for (i, label) in basis.labels.iter().enumerate() {
            require(roles.contains(&label.role), "AUD-14: unexpected label role")?;
            require(
                !basis.labels[..i]
                    .iter()
                    .any(|other| other.role == label.role),
                "AUD-14: duplicate label role",
            )?;
        }
        let allowed = match d.check {
            Check::Gate | Check::Destination => {
                let changes = d.check == Check::Gate;
                let sent = compared(d, LabelRole::Conversation);
                let model = matches!(d.subject, Subject::ModelRequest(_));
                require(
                    matches!(d.subject, Subject::Call(_))
                        || (model && !changes && basis.evidence.is_empty()),
                    "AUD-3: gate without a call",
                )?;
                match basis.recipient {
                    Some(to) => {
                        let result =
                            Leaving { to, changes }.may_leave(sent, &basis.evidence, release);
                        if !model && let Err(check) = &result {
                            let class = if *check == kernel::Check::Integrity {
                                Class::evidence()
                            } else {
                                Class::label()
                            };
                            require(
                                d.class.as_ref() == Some(&class),
                                "AUD-21: verdict disagrees with basis",
                            )?;
                        }
                        result.is_ok()
                    }
                    None if changes => return Err("AGENT-56: missing recipient"),
                    None => sent.is_some_and(|input| {
                        compared(d, LabelRole::Destination).is_some_and(|dest| within(input, dest))
                    }),
                }
            }
            Check::Ceiling => {
                let ceiling = compared(d, LabelRole::Ceiling).ok_or("AUD-21: missing ceiling")?;
                if matches!(
                    d.subject,
                    Subject::Call(_)
                        | Subject::OutcomePart { .. }
                        | Subject::Prompt
                        | Subject::PromptPart(_)
                ) {
                    require(
                        ceiling == &self.snapshot.profile.ceiling,
                        "AGENT-26: substituted ceiling",
                    )?;
                }
                compared(d, LabelRole::Value).is_some_and(|value| match d.subject {
                    Subject::Call(_)
                    | Subject::OutcomePart { .. }
                    | Subject::Prompt
                    | Subject::PromptPart(_) => value.0.within_observation(&ceiling.0),
                    _ => within(value, ceiling),
                })
            }
        };
        let expected = if allowed {
            Verdict::Allowed
        } else if !enforcing(mode) {
            Verdict::Gap
        } else if d.check == Check::Ceiling
            && matches!(d.subject, Subject::Call(_) | Subject::OutcomePart { .. })
        {
            Verdict::Withheld
        } else {
            Verdict::Refused
        };
        require(
            d.verdict == expected && d.class.is_none() == allowed,
            "AUD-21: verdict disagrees with basis",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An exported read with a visible reference and a private field. The
    /// original view travels separately, as it does after a large read.
    fn read() -> (Records, Vec<Decision>) {
        let mut snapshot: Snapshot =
            serde_json::from_str(include_str!("../../records/examples/Snapshot.session.json"))
                .unwrap();
        snapshot.profile.ceiling = Label::default();
        snapshot.profile.enforcement = EnforcementMode::EnforceExplicit;
        let mut event: Event =
            serde_json::from_str(include_str!("../../records/examples/Event.parts.json")).unwrap();
        event.position = 0;
        event.labels.as_mut().unwrap().event = Some(Label::default());
        let EventBody::ToolCallOutcome(call) = &mut event.body else {
            unreachable!()
        };
        let id = call.record.call.clone();
        let mut result: ToolOutcome = serde_json::from_str(include_str!(
            "../../records/examples/ToolOutcome.parts.json"
        ))
        .unwrap();
        let private = result.labels[1].clone();
        let public = Label::default();
        let visible = Referent {
            identity: "of:order".into(),
            kind: "cell".into(),
            shape: "an order".into(),
            space: None,
            label: Some(public.clone()),
        };
        result.referents = vec![visible.clone()];
        result.view.as_mut().unwrap().text = vec![Span::Referent(0)];
        let at = &result.parts[1].at;
        let part = HeldValue {
            label: private.clone(),
            label_assumed: false,
            content: Content::Inline(at.content(&result)),
        };
        let view = result.view.take().unwrap();
        let shown = Handle::from("h_order");
        let held = Handle::from("h_note");
        let handles = HandleTable {
            schema: Stamp::current(),
            session: event.session.clone(),
            entries: vec![
                HandleEntry {
                    handle: shown.clone(),
                    referent: visible,
                    source: HandleSource::Outcome(id.clone()),
                    initial: None,
                    held: None,
                },
                HandleEntry {
                    handle: held.clone(),
                    referent: Referent {
                        identity: HeldValue::part_identity(&id, 1),
                        kind: HELD_KIND.into(),
                        space: None,
                        label: Some(private.clone()),
                        shape: "a withheld part".into(),
                    },
                    source: HandleSource::Outcome(id.clone()),
                    initial: None,
                    held: Some(part),
                },
            ],
        };
        let check = |subject, label: Label, verdict| Decision {
            check: Check::Ceiling,
            subject,
            verdict,
            class: (verdict == Verdict::Withheld).then(|| Class::new("ceiling").unwrap()),
            reason: None,
            warning: None,
            raw: Some(DecisionBasis {
                labels: vec![
                    ComparedLabel {
                        role: LabelRole::Value,
                        label,
                    },
                    ComparedLabel {
                        role: LabelRole::Ceiling,
                        label: public.clone(),
                    },
                ],
                ..Default::default()
            }),
        };
        let decisions = vec![
            Decision {
                check: Check::Destination,
                subject: Subject::Call(id.clone()),
                verdict: Verdict::Allowed,
                class: None,
                reason: None,
                warning: None,
                raw: Some(DecisionBasis {
                    recipient: Some(Recipient::Everyone),
                    labels: vec![ComparedLabel {
                        role: LabelRole::Conversation,
                        label: public.clone(),
                    }],
                    ..Default::default()
                }),
            },
            check(Subject::Call(id.clone()), public.clone(), Verdict::Allowed),
            check(
                Subject::OutcomePart {
                    call: id.clone(),
                    index: 1,
                },
                private,
                Verdict::Withheld,
            ),
            check(
                Subject::OutcomePart { call: id, index: 0 },
                public.clone(),
                Verdict::Allowed,
            ),
        ];
        call.record.decisions = decisions
            .iter()
            .cloned()
            .map(|mut d| {
                d.raw = None;
                d
            })
            .collect();
        call.record.provider = None;
        call.record.outcome.view = Some(ShownView {
            text: shown.as_str().into(),
            fields: Some(json!({"note":{"withheld":held}})),
            cut: None,
            attachments: vec![],
        });
        call.raw = Some(ToolCallRaw {
            input: Content::Inline(json!({})),
            outcome: Some(result),
            label: Some(public),
            part_view: Some(Content::Inline(json!(view))),
        });
        (
            Records {
                snapshot,
                events: vec![event],
                handles,
                grant: None,
                outputs: Default::default(),
                passages: Default::default(),
            },
            decisions,
        )
    }

    fn replay_read(records: &Records, decisions: &[Decision]) -> Result<()> {
        replay_read_at(records, decisions, records.events[0].schema.revision)
    }

    fn replay_read_at(records: &Records, decisions: &[Decision], revision: u32) -> Result<()> {
        let event = &records.events[0];
        let EventBody::ToolCallOutcome(call) = &event.body else {
            unreachable!()
        };
        for d in decisions {
            if d.check == Check::Ceiling {
                records.decision(d, event.schema.revision, None)?;
            }
        }
        let input = Content::Inline(json!({}));
        let (beside, tool) = records.described_call(call, event, &input, 0, true)?;
        assert!(beside);
        records.outcome(
            call,
            event,
            &decisions.iter().map(|d| (d, revision)).collect::<Vec<_>>(),
            &Label::default(),
            (&input, tool),
            &mut crate::outcomes::Disclosed::default(),
        )?;
        records.handles(None, &BTreeSet::new())
    }

    #[test]
    fn replay_requires_a_quote_and_the_source_constraint_of_its_capture() {
        let (mut records, _) = read();
        records.handles.entries.clear();
        records.events = include_str!("../../records/examples/Event.session.jsonl")
            .lines()
            .take(2)
            .map(|line| {
                let mut event: Event = serde_json::from_str(line).unwrap();
                event.id = format!("{}-e{}", event.session, event.position).into();
                event
            })
            .collect();
        let EventBody::SessionOpened(open) = &mut records.events[0].body else {
            unreachable!()
        };
        open.profile = records.snapshot.profile_name.clone();
        let usage = UsageLedger {
            schema: Stamp::current(),
            session: records.snapshot.session.clone(),
            runs: vec![],
        };
        let check = |records: &mut Records, role: PromptRole, keep: bool| {
            let event = &mut records.events[1];
            let EventBody::TurnStarted(turn) = &mut event.body else {
                unreachable!()
            };
            let part = &mut turn.parts[0];
            part.role = role;
            let raw = part.raw.as_mut().unwrap();
            raw.stated_role = role;
            let original = raw.stated_label.clone().unwrap();
            records.snapshot.profile.ceiling = original.clone();
            let binding = raw.evidence.as_mut().unwrap();
            binding.influence.0.role = role.into();
            binding.influence.0.value_digest = part.content.digest().to_bytes();
            binding.label = original.clone();
            binding.label.0.confidentiality.push(vec![
                kernel::Atom::caveat(kernel::PROMPT_RISK, [42; 32]).unwrap(),
            ]);
            raw.label = if keep {
                binding.label.clone()
            } else {
                original
            };
            let labels = event.labels.as_mut().unwrap();
            labels.event = Some(raw.label.clone());
            labels.conversation = Label::default().join(&raw.label);
            records.replay(None, &BTreeMap::new(), &usage)
        };
        check(&mut records, PromptRole::Quote, true).unwrap();
        assert_eq!(
            check(&mut records, PromptRole::Quote, false),
            Err("AUD-22: prompt binding")
        );
        for role in [PromptRole::DirectCommand, PromptRole::Context] {
            assert_eq!(
                check(&mut records, role, true),
                Err("AUD-22: caveated prompt outside a quote")
            );
        }
    }

    #[test]
    fn a_providerless_call_uses_the_allowed_description() {
        let (mut records, checks) = read();
        let mut other = records.snapshot.command("list_flavors").unwrap().0.clone();
        other.effect = harness_records::ToolEffect::External;
        records.snapshot.providers[0].tools.push(other);
        replay_read(&records, &checks).unwrap();
    }

    #[test]
    fn a_destination_decision_keeps_its_revision_across_a_resume() {
        let (mut records, mut checks) = read();
        records.snapshot.schema.revision = 8;
        records.events[0].schema.revision = 9;
        let sent = checks[0].raw.as_mut().unwrap();
        sent.recipient = None;
        sent.labels.push(ComparedLabel {
            role: LabelRole::Destination,
            label: Label::default(),
        });
        replay_read_at(&records, &checks, 7).unwrap();
        assert_eq!(
            replay_read_at(&records, &checks, 9),
            Err("AGENT-56: inconsistent recipient")
        );
    }

    #[test]
    fn the_part_check_and_the_value_behind_its_handle_must_agree() {
        let (mut records, checks) = read();
        replay_read(&records, &checks).unwrap();
        let mut changed = checks.clone();
        changed[2].verdict = Verdict::Allowed;
        assert_eq!(
            replay_read(&records, &changed),
            Err("AUD-21: verdict disagrees with basis")
        );
        let mut changed = checks.clone();
        changed[2].raw.as_mut().unwrap().labels[1].label =
            changed[2].raw.as_ref().unwrap().labels[0].label.clone();
        assert_eq!(
            replay_read(&records, &changed),
            Err("AGENT-26: substituted ceiling")
        );
        records.handles.entries[1].held.as_mut().unwrap().content =
            Content::Inline(json!("another note"));
        assert_eq!(
            replay_read(&records, &checks),
            Err("AGENT-27: substituted held part")
        );
        records.handles.entries.pop();
        assert_eq!(
            replay_read(&records, &checks),
            Err("AGENT-27: missing part handle")
        );
    }

    #[test]
    fn a_file_transfers_only_its_mount_and_an_invalid_command_transfers_none() {
        use crate::outcomes::sandbox_mounts;
        let (mut records, _) = read();
        let profile = &mut records.snapshot.profile;
        profile.working_directory = "/work".into();
        profile.mounts = ["/work", "/work/private"]
            .map(|path| Mount {
                source: path.into(),
                target: path.into(),
                writable: false,
                label: Some(Label(kernel::Label {
                    confidentiality: vec![vec![kernel::Atom::User(path.into())]],
                    ..Default::default()
                })),
            })
            .into();
        let selected = |input| sandbox_mounts(profile, &input, false);
        assert_eq!(
            selected(json!({"path":"private/note"})),
            &profile.mounts[1..]
        );
        assert_eq!(selected(json!({"path":"note"})), &profile.mounts[..1]);
        assert_eq!(selected(json!({"command":"pwd"})), &profile.mounts[..]);
        assert!(selected(json!({"command":"bad\0command"})).is_empty());
        assert!(selected(json!({"command":"pwd","terminal":"../bad"})).is_empty());
        assert!(selected(json!({"path":"../note"})).is_empty());
    }

    #[test]
    fn a_prepared_call_without_a_result_still_needs_its_destination_check() {
        let (mut records, checks) = read();
        let EventBody::ToolCallOutcome(out) = &mut records.events[0].body else {
            unreachable!()
        };
        out.record.decisions.remove(0);
        out.raw.as_mut().unwrap().outcome = None;
        assert_eq!(
            replay_read(&records, &checks[1..]),
            Err("AGENT-56: missing destination check")
        );
    }

    #[test]
    fn a_synthetic_refusal_cannot_have_a_part_view_or_part_decisions() {
        let (mut records, checks) = read();
        let EventBody::ToolCallOutcome(out) = &mut records.events[0].body else {
            unreachable!()
        };
        let raw = out.raw.as_mut().unwrap();
        raw.outcome = None;
        raw.label = None;
        raw.part_view = None;
        records.events[0].labels.as_mut().unwrap().event = None;
        assert_eq!(
            replay_read(&records, &checks),
            Err("AGENT-27: part without a result")
        );
    }

    #[test]
    fn a_later_child_inherits_the_visible_parts_label_on_a_public_reference() {
        let (mut records, mut checks) = read();
        let event = &mut records.events[0];
        let EventBody::ToolCallOutcome(out) = &mut event.body else {
            unreachable!()
        };
        let result = out.raw.as_mut().unwrap().outcome.as_mut().unwrap();
        let private = result.labels[1].clone();
        result.labels[0] = private.clone();
        checks[3].raw.as_mut().unwrap().labels[0].label = private.clone();
        event.labels.as_mut().unwrap().event = Some(private.clone());
        let author = kernel::IntegrityAtom::AuthoredBy {
            sender: "ada".into(),
            message_id: None,
        };
        result.referents[0]
            .label
            .as_mut()
            .unwrap()
            .0
            .integrity
            .push(author.clone());
        let mut restricted = private;
        restricted.0.integrity.push(author);
        records.handles.entries[0].referent.label = Some(restricted);

        let event = &records.events[0];
        let EventBody::ToolCallOutcome(out) = &event.body else {
            unreachable!()
        };
        let input = Content::Inline(json!({}));
        let (_, tool) = records.described_call(out, event, &input, 0, true).unwrap();
        let mut disclosed = crate::outcomes::Disclosed::at_open(&records.handles);
        records
            .outcome(
                out,
                event,
                &checks
                    .iter()
                    .map(|d| (d, event.schema.revision))
                    .collect::<Vec<_>>(),
                &Label::default(),
                (&input, tool),
                &mut disclosed,
            )
            .unwrap();
        let mut child = records.handles.clone();
        child.entries.truncate(1);
        child.entries[0].source = HandleSource::Parent("delegate".into());
        disclosed.check_child(&child).unwrap();
        child.entries[0].initial = Some(HandleInput {
            label: Some(Label::default()),
        });
        assert_eq!(
            disclosed.check_child(&child),
            Err("AUD-24: inherited handle label")
        );
    }

    #[test]
    fn replay_matches_a_visible_reference_to_its_handle_and_projection() {
        let (mut records, checks) = read();
        let EventBody::ToolCallOutcome(out) = &mut records.events[0].body else {
            unreachable!()
        };
        out.record.outcome.view.as_mut().unwrap().text = "of:order".into();
        assert_eq!(
            replay_read(&records, &checks),
            Err("AGENT-32: private identifier in a model view")
        );
        records
            .handles
            .entries
            .push(records.handles.entries[0].clone());
        assert_eq!(
            records.handles(None, &BTreeSet::new()),
            Err("AUD-5: duplicate handle")
        );
    }

    #[test]
    fn replay_distinguishes_recipient_decisions_from_earlier_label_comparisons() {
        let mut records = Records {
            passages: Default::default(),
            grant: None,
            snapshot: serde_json::from_str(include_str!(
                "../../records/examples/Snapshot.session.json"
            ))
            .unwrap(),
            events: vec![],
            handles: serde_json::from_str(include_str!(
                "../../records/examples/HandleTable.session.json"
            ))
            .unwrap(),
            outputs: Default::default(),
        };
        let private = Label(kernel::Label {
            confidentiality: vec![vec![kernel::Atom::User("reader".into())]],
            ..Default::default()
        });
        let mut decision = Decision {
            check: Check::Destination,
            subject: Subject::Call("order".into()),
            reason: None,
            warning: None,
            verdict: Verdict::Allowed,
            class: None,
            raw: Some(DecisionBasis {
                recipient: Some(Recipient::Deployment),
                labels: vec![ComparedLabel {
                    role: LabelRole::Conversation,
                    label: private.clone(),
                }],
                ..Default::default()
            }),
        };
        records.decision(&decision, 8, None).unwrap();
        decision.raw.as_mut().unwrap().recipient = Some(Recipient::Everyone);
        assert_eq!(
            records.decision(&decision, 8, None),
            Err("AUD-21: verdict disagrees with basis")
        );
        decision.verdict = Verdict::Refused;
        decision.class = Some(Class::evidence());
        assert_eq!(
            records.decision(&decision, 8, None),
            Err("AUD-21: verdict disagrees with basis")
        );
        decision.class = Some(Class::label());
        records.decision(&decision, 8, None).unwrap();

        decision.raw.as_mut().unwrap().recipient = None;
        decision.raw.as_mut().unwrap().labels.push(ComparedLabel {
            role: LabelRole::Destination,
            label: Label::default(),
        });
        for revision in [7, 8, 9] {
            assert_eq!(
                records.decision(&decision, revision, None),
                Err("AGENT-56: inconsistent recipient")
            );
        }
        records.snapshot.schema.revision = 8;
        records.decision(&decision, 7, None).unwrap();
        decision.raw.as_mut().unwrap().labels[1].label = private;
        assert_eq!(
            records.decision(&decision, 7, None),
            Err("AUD-21: verdict disagrees with basis")
        );
    }
}
