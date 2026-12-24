//! Reconstruct the observations, decisions and effects of each turn from
//! the log. A live export can end with a request or a call still in flight.

use commonfabric_core_kernel as kernel;
use harness_records::cards;
use harness_records::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::{Records, Result, require, terminal};

pub(super) fn within(value: &Label, bound: &Label) -> bool {
    kernel::within_ceiling(&value.0, &bound.0)
}

/// Whether a ceiling admits `value`, as the loop judges it: a clause all of
/// whose alternatives are a web page's caveats answers to the observation
/// policy that the caveats the ceiling lists stand for, and any other
/// clause, without its caveats, to the ceiling alone (CFC §13.13.19.4).
pub(super) fn admitted(value: &Label, ceiling: &Label) -> bool {
    let mut value = value.clone();
    for clause in &mut value.0.confidentiality {
        if !clause.iter().all(page_caveat) {
            clause.retain(|atom| !page_caveat(atom));
        }
    }
    within(&value, ceiling)
}

/// `label` without the alternatives the loop adds to the words of a direct
/// command that `subject` gave in `session`: AGENT-58's of the profile's
/// task class `task`, and AGENT-61's of an anonymous fetch. Each only widens
/// a clause, so the label a caller stated and the declared prompt label are
/// judged against what is left, and any other such atom stays to be judged.
fn without_task_alternatives(
    label: &Label,
    task: Option<&str>,
    subject: &str,
    session: &str,
) -> Label {
    let added = |atom: &kernel::Atom| {
        let kernel::Atom::Resource {
            class,
            subject: whose,
            scope,
        } = atom
        else {
            return false;
        };
        let names = |key: &str| scope.len() == 1 && scope.get(key).is_some_and(|s| s == session);
        whose == subject
            && (task == Some(class.as_str()) && names("browsingScope")
                || class == "web-fetch-task" && names("conversation"))
    };
    let mut label = label.clone();
    for clause in &mut label.0.confidentiality {
        clause.retain(|atom| !added(atom));
    }
    label
}

/// Whether `atom` is one of a web page's caveats.
fn page_caveat(atom: &kernel::Atom) -> bool {
    matches!(atom, kernel::Atom::Caveat { kind, .. }
        if kernel::WEB_PAGE_CAVEATS.contains(&kind.as_str()))
}

/// The role a built-in `browsing` provider's entry gives it, where the
/// entry is one.
fn browsing_role<S>(entry: &ProviderEntry<S>) -> Option<&str> {
    match &entry.source {
        ProviderSource::BuiltIn { provider, settings } if provider == "browsing" => {
            settings.get("role")?.as_str()
        }
        _ => None,
    }
}

/// `ceiling` with each atom of `listed` as a clause of its own: a session's
/// ceiling once mediators listed those atoms in it (AGENT-60).
pub(super) fn listing(ceiling: &Label, listed: &[Listed]) -> Label {
    let mut ceiling = ceiling.clone();
    ceiling
        .0
        .confidentiality
        .extend(listed.iter().map(|atom| vec![atom.0.clone()]));
    ceiling
}

/// What an event records its session's ceiling listed. An event of a
/// revision before listings were recorded lists nothing.
pub(super) fn listed(event: &Event) -> &[Listed] {
    match &event.labels {
        Some(labels) if event.schema.revision >= 8 => &labels.listed,
        _ => &[],
    }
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
        children: &BTreeMap<SessionId, Records>,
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
                    || admitted(
                        &profile.ceiling,
                        &listing(
                            &parent.snapshot.profile.ceiling,
                            parent.events.last().map_or(&[], listed),
                        ),
                    ),
                "AUD-23: child ceiling",
            )?;
            // What the child lists is within its parent's ceiling as the
            // event of its start lists it, apart from a page's caveats, which
            // answer to its observation policy (AGENT-60). Beside it, the
            // asker of a child that can only return to a release may list
            // `User(p)` for it, and a run's main agent's own
            // mediators the person's account data and released values at a
            // site (CFC §13.13.19.4). The asker's listing is recorded from
            // revision 8 and the reason from revision 9, so an earlier start
            // is judged as one whose asker stated none. Without a reason,
            // what the asker listed and what the child's own mediators list
            // have one bound.
            let start = parent.events.iter().find(|e| {
                matches!(&e.body, EventBody::ChildStarted(started)
                    if started.child.session == snapshot.session)
            });
            let bound = listing(&parent.snapshot.profile.ceiling, start.map_or(&[], listed));
            let (asked, exceeding) = match start {
                Some(Event {
                    schema,
                    body: EventBody::ChildStarted(started),
                    ..
                }) => (
                    started.listed.as_slice(),
                    started.exceeding.as_ref().filter(|_| schema.revision >= 9),
                ),
                _ => (&[][..], None),
            };
            // A reason names a person who gave one of the direct commands
            // the asker was given (CFC BD22). A run's is a browsing run's
            // main agent that a job's browsing provider starts, or a
            // reading run's that a run's starts (BD33, BD36).
            let link = snapshot.parent.as_ref().ok_or("AGENT-39: missing parent")?;
            let tool = parent.events.iter().find_map(|e| match &e.body {
                EventBody::ModelMessage(m) if e.run.as_ref() == Some(&link.run) => {
                    m.calls.iter().find(|c| c.call == link.call)
                }
                _ => None,
            });
            let asker = parent
                .snapshot
                .profile
                .providers
                .iter()
                .filter(|p| tool.is_some_and(|c| p.tools.iter().any(|t| t.as_str() == c.tool)))
                .find_map(browsing_role);
            let run = matches!(
                (asker, profile.providers.iter().find_map(browsing_role)),
                (Some("job"), Some("run")) | (Some("run"), Some("reading"))
            );
            require(
                exceeding.is_none_or(|e| {
                    self.grant
                        .iter()
                        .flatten()
                        .any(|evidence| evidence.influence.0.subject == e.person())
                        && (run || matches!(e, Exceeding::Release { .. }))
                }),
                "AUD-23: child reason",
            )?;
            let beside = |atom: &Listed| {
                page_caveat(&atom.0)
                    || within(
                        &listing(&Label::default(), std::slice::from_ref(atom)),
                        &bound,
                    )
            };
            let exceeds = |atom: &Listed, release: bool| {
                exceeding.is_some_and(|e| {
                    matches!(e, Exceeding::Release { .. }) == release && e.admits(&atom.0)
                })
            };
            require(
                !enforcing(parent.snapshot.profile.enforcement)
                    || asked
                        .iter()
                        .all(|atom| beside(atom) || profile.returns_only() && exceeds(atom, true))
                        && self
                            .events
                            .last()
                            .map_or(&[][..], listed)
                            .iter()
                            .filter(|atom| !asked.contains(atom))
                            .all(|atom| beside(atom) || exceeds(atom, false)),
                "AUD-23: child listing",
            )?;
        }
        let mut seen = BTreeSet::new();
        let mut captures = BTreeMap::new();
        let mut disclosed = BTreeSet::new();
        let mut pending = VecDeque::new();
        // The event after which the calls that can share a batch begin.
        let mut batch = 0;
        let mut decisions = Vec::new();
        let mut active = None;
        let mut attempts = BTreeMap::new();
        let mut refused = BTreeSet::new();
        let mut answered = BTreeSet::new();
        let mut calls = BTreeSet::new();
        let mut completed = BTreeMap::new();
        let mut prior = None;
        let mut ceiling_listed: &[Listed] = &[];
        let mut assumed = false;
        let mut ledger = usage.runs.iter();
        let mut resources = Vec::new();
        let mut records = Vec::new();
        for (i, event) in self.events.iter().enumerate() {
            require(
                matches!(event.schema.revision, 3..=9)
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
            // A session's ceiling grows by what its mediators list, and
            // never shrinks.
            require(
                ceiling_listed
                    .iter()
                    .all(|atom| listed(event).contains(atom)),
                "AGENT-60: listing fell",
            )?;
            ceiling_listed = listed(event);
            let ceiling = listing(&profile.ceiling, ceiling_listed);
            require(
                !enforcing(mode) || admitted(current, &ceiling),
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
                completed.clear();
                records.clear();
                resources.clear();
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
                        let given = match (&raw.evidence, part.role) {
                            (Some(evidence), PromptRole::DirectCommand) => {
                                without_task_alternatives(
                                    &raw.label,
                                    profile.task.as_deref(),
                                    &evidence.influence.0.subject,
                                    event.session.as_str(),
                                )
                            }
                            _ => raw.label.clone(),
                        };
                        require(
                            prompt.as_ref().is_none_or(|p| within(p, &given))
                                && raw.stated_label.as_ref().is_none_or(|l| within(l, &given))
                                && (!enforcing(mode) || admitted(&raw.label, &ceiling)),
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
                            part.role != PromptRole::DirectCommand || raw.evidence.is_some(),
                            "AUD-22: command without evidence",
                        )?;
                        // Words a delegate wrote for the person are no
                        // command of theirs (CFC §4.9.6).
                        // SPEC-PENDING https://github.com/commonfabric/specs/pull/167
                        let delegated = raw.stated_label.as_ref().is_some_and(|label| {
                            label.0.integrity.iter().any(|atom| {
                                matches!(atom, kernel::IntegrityAtom::AuthoredFor { .. })
                            })
                        });
                        require(
                            !delegated || raw.evidence.is_none(),
                            "AGENT-50: a delegate's words taken as a command",
                        )?;
                        // No model is shown a card number the person wrote,
                        // and no record holds one (AGENT-59): from the
                        // revision of the event that the loop began to mask.
                        require(
                            event.schema.revision < 7
                                || part
                                    .content
                                    .as_text()
                                    .is_none_or(|text| cards::numbers_in(text).is_empty()),
                            "AGENT-59: card number in a prompt",
                        )?;
                        // The loop minted the evidence again over the masked
                        // words, and the binding names the capture of the
                        // evidence it accepted (CFC §8.10.5).
                        if let Some(masked) = &raw.masked {
                            let replaced = part
                                .content
                                .as_text()
                                .map_or(0, |text| text.matches(cards::DESCRIBED_PREFIX).count());
                            require(
                                raw.evidence.as_ref().is_some_and(|binding| {
                                    binding.capture() == Some(masked.capture.as_str())
                                }) && masked.value_digest == part.content.digest()
                                    && masked.numbers >= 1
                                    && replaced >= masked.numbers as usize,
                                "AUD-22: masked binding",
                            )?;
                        }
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
                                    && [
                                        &binding.source,
                                        &influence.kernel_name,
                                        &influence.surface,
                                        &influence.subject,
                                    ]
                                    .iter()
                                    .all(|s| !s.trim().is_empty() && !s.contains(char::is_control))
                                    && admitted(&binding.label, &ceiling)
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
                    self.decision(d, ceiling_listed)?;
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
                        decisions.push(d);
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
                    // A delegate call's one child; a mediator's calls can ask for
                    // several, and its outcome is its own.
                    let delegated = (record.tool == "delegate")
                        .then(|| {
                            children.values().find(|c| {
                                c.snapshot
                                    .parent
                                    .as_ref()
                                    .is_some_and(|p| p.call == record.call)
                            })
                        })
                        .flatten();
                    // The loop makes an outcome itself only from a child's return.
                    require(
                        record.provider.is_some()
                            || out.raw.as_ref().is_none_or(|raw| raw.outcome.is_none())
                            || delegated.is_some(),
                        "AUD-3: outcome without a provider",
                    )?;
                    let closed = self.events[i..]
                        .iter()
                        .find_map(terminal)
                        .is_some_and(|report| {
                            !matches!(report.outcome, RunOutcome::Completed { .. })
                        });
                    if let Some(child) = delegated {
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
                    if !self.described_call(out, event, input, batch, closed)? {
                        batch = event.position;
                    }
                    self.outcome(out, event, &decisions, conversation, input, &disclosed)?;
                    if let Some(returned) = out.raw.as_ref().and_then(|r| r.outcome.as_ref()) {
                        resources.extend(returned.resources.iter().map(|r| (&record.call, r)));
                    }
                    disclosed.insert(&record.call);
                    decisions.clear();
                    // A delegate's outcome is its child's return; a
                    // mediator's is its own, whatever children it asked for.
                    if let Some(child) = delegated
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
                EventBody::ChildStarted(ChildStarted { child, .. })
                | EventBody::ChildCompleted(ChildCompleted { child }) => {
                    let held = children
                        .get(&child.session)
                        .ok_or("RUN-18: missing child")?;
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
                    if matches!(event.body, EventBody::ChildCompleted(_)) {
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
                                && completed.insert(&child.session, (child, report)).is_none(),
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
                    report.schema == Stamp::current()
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
                        && report.children.iter().all(|c| {
                            completed
                                .get(&c.session)
                                .is_some_and(|(held, _)| c == *held)
                        }),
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
                require(pending.is_empty(), "AUD-6: missing outcome")?;
                let children = report.children.iter().filter_map(|child| {
                    completed
                        .get(&child.session)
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

    /// Recompute the clearance of the entire response from the catalog
    /// and the context at dispatch. A reason string alone proves nothing.
    fn sink_gate(&self, call: &CallId, d: &Decision) -> Result<bool> {
        use write_reason as reason;
        let profile = &self.snapshot.profile;
        let observed = profile.enforcement == EnforcementMode::Observe;
        let Some(sent) = compared(d, LabelRole::Conversation) else {
            require(
                d.warning.is_none() && matches!(d.reason.as_deref(), None | Some(reason::DIRECT)),
                "AUD-3: unsupported write reason",
            )?;
            require(
                d.reason.is_none() || profile.enforcement == EnforcementMode::EnforceExplicit,
                "AUD-2: reason of another mode",
            )?;
            return Ok(false);
        };
        require(
            profile.enforcement == EnforcementMode::EnforceExplicit || observed,
            "AUD-3: wrong sink mode",
        )?;
        let (message, labels, name) = self
            .events
            .iter()
            .find_map(|e| {
                let EventBody::ModelMessage(m) = &e.body else {
                    return None;
                };
                let c = m.calls.iter().find(|c| &c.call == call)?;
                Some((m, e.labels.as_ref()?, &c.tool))
            })
            .ok_or("AUD-3: missing response")?;
        require(
            self.snapshot
                .command(name)
                .is_some_and(|(t, s)| t.effect == ToolEffect::Change && s.is_some())
                && within(&labels.conversation, sent)
                && profile.prompt_confidentiality.as_ref().is_none_or(|c| {
                    kernel::within_ceiling(
                        &kernel::Label {
                            confidentiality: c.0.clone(),
                            integrity: vec![],
                        },
                        &sent.0,
                    )
                }),
            "AUD-3: incorrect write label",
        )?;
        let mut fits = true;
        let mut declared = true;
        for c in &message.calls {
            if self.snapshot.loop_read(&c.tool) {
                continue;
            }
            match self.snapshot.command(&c.tool) {
                Some((t, _)) if t.effect == ToolEffect::Read => (),
                Some((t, Some(s))) if t.effect == ToolEffect::Change && s.integrity.is_empty() => {
                    fits &= kernel::within_ceiling(
                        &sent.0,
                        &kernel::Label {
                            confidentiality: s.confidentiality.0.clone(),
                            integrity: vec![],
                        },
                    );
                }
                _ => declared = false,
            }
        }
        let mut known = !labels.label_assumed && profile.prompt_confidentiality.is_some();
        if known {
            // A reference position can carry an input that was never
            // displayed to the model. Check that source independently.
            let (ordinal, raw) = self
                .events
                .iter()
                .find_map(|event| {
                    if let EventBody::ToolCallOutcome(out) = &event.body
                        && &out.record.call == call
                    {
                        Some((out.record.ordinal as usize, out.raw.as_ref()?))
                    } else {
                        None
                    }
                })
                .ok_or("AUD-3: missing command inputs")?;
            let input = message
                .raw
                .as_ref()
                .and_then(|r| r.inputs.get(ordinal))
                .ok_or("AUD-3: missing model input")?;
            let mut passed = Vec::new();
            crate::references::resolved(
                &self.handles.entries,
                &self.value(input)?,
                &self.value(&raw.input)?,
                &mut passed,
            )?;
            known = passed.iter().all(|entry| {
                entry
                    .held
                    .as_ref()
                    .map_or(entry.referent.label.is_some(), |h| !h.label_assumed)
            });
        }
        if self.snapshot.parent.is_none() || self.grant.is_some() {
            let mut integrity = Vec::new();
            if known {
                integrity = self
                    .bindings(call)?
                    .into_iter()
                    .map(|e| kernel::IntegrityAtom::PromptSlotInfluence(Box::new(e.influence.0)))
                    .collect();
            }
            require(
                sent.0.integrity == integrity,
                "AUD-3: incorrect write influence",
            )?;
        }
        let expected = if !declared {
            reason::DIRECT
        } else if !known {
            reason::UNKNOWN
        } else if !fits {
            reason::EXCEEDS
        } else if observed {
            reason::OBSERVED
        } else {
            reason::FITS
        };
        require(
            d.reason.as_deref() == Some(expected)
                && d.warning.as_deref() == observed.then_some(reason::WARNING),
            "AUD-3: incorrect write verdict",
        )?;
        Ok(known && declared && fits)
    }

    fn decision(&self, d: &Decision, listed: &[Listed]) -> Result<()> {
        let mode = self.snapshot.profile.enforcement;
        let basis = d.raw.as_ref().ok_or("AH-CFC-16: missing decision basis")?;
        require(
            mode != EnforcementMode::Disabled,
            "AUD-2: decision under disabled",
        )?;
        require(
            d.check == Check::Gate || d.reason.is_none() && d.warning.is_none(),
            "AUD-2: reason of another check",
        )?;
        let roles: &[LabelRole] = match d.check {
            Check::Gate => &[LabelRole::Conversation],
            Check::Destination => &[LabelRole::Conversation, LabelRole::Destination],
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
            Check::Gate => {
                let Subject::Call(call) = &d.subject else {
                    return Err("AUD-3: gate without a call");
                };
                require(
                    self.snapshot.parent.is_some() && self.grant.is_none()
                        || basis
                            .evidence
                            .iter()
                            .eq(self.bindings(call)?.iter().filter(|e| {
                                e.influence.0.role == kernel::PromptSlotRole::DirectCommand
                            })),
                    "AGENT-30: unbound authority",
                )?;
                if !basis.evidence.is_empty() {
                    require(
                        basis.labels.is_empty() && d.reason.is_none() && d.warning.is_none(),
                        "AUD-3: mixed gate authority",
                    )?;
                    true
                } else {
                    self.sink_gate(call, d)?
                }
            }
            Check::Destination => {
                let sent = compared(d, LabelRole::Conversation)
                    .ok_or("AGENT-56: missing outgoing label")?;
                compared(d, LabelRole::Destination).is_some_and(|dest| within(sent, dest))
            }
            Check::Ceiling => {
                let ceiling = compared(d, LabelRole::Ceiling).ok_or("AUD-21: missing ceiling")?;
                if matches!(
                    d.subject,
                    Subject::Call(_) | Subject::Prompt | Subject::PromptPart(_)
                ) {
                    // The ceiling is the profile's, with atoms the session
                    // had listed when the decision was made.
                    let profile = &self.snapshot.profile.ceiling.0;
                    let (stated, added) = ceiling
                        .0
                        .confidentiality
                        .split_at_checked(profile.confidentiality.len())
                        .ok_or("AGENT-26: substituted ceiling")?;
                    require(
                        ceiling.0.integrity == profile.integrity
                            && stated == profile.confidentiality.as_slice()
                            && added.iter().all(|clause| {
                                matches!(clause.as_slice(), [atom]
                                    if listed.iter().any(|l| &l.0 == atom))
                            }),
                        "AGENT-26: substituted ceiling",
                    )?;
                }
                compared(d, LabelRole::Value).is_some_and(|value| admitted(value, ceiling))
            }
        };
        let expected = if allowed {
            Verdict::Allowed
        } else if !enforcing(mode) {
            Verdict::Gap
        } else if d.check == Check::Ceiling && matches!(d.subject, Subject::Call(_)) {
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

    #[test]
    fn a_listed_caveat_admits_a_clause_of_caveats_alone_and_no_other() {
        let caveat = kernel::Atom::Caveat {
            kind: kernel::PROMPT_INFLUENCE.into(),
            source: kernel::CaveatSource::WebPage("https://bakery.test".into()),
        };
        let another = kernel::Atom::User("did:key:bea".into());
        let label = |clause: Vec<kernel::Atom>| {
            Label(kernel::Label {
                confidentiality: vec![clause],
                integrity: Vec::new(),
            })
        };
        let ceiling = listing(&Label::default(), &[Listed(caveat.clone())]);
        assert!(admitted(&label(vec![caveat.clone()]), &ceiling));
        let mixed = label(vec![caveat, another.clone()]);
        assert!(!admitted(&mixed, &ceiling));
        // The other atom admits it as it would without the caveat.
        let theirs = listing(&ceiling, &[Listed(another)]);
        assert!(admitted(&mixed, &theirs));
    }
}
