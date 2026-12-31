//! Reconcile decisions, raw outcomes and opaque handles with model views.

use crate::{
    Records, Result,
    replay::{compared, enforcing},
    require,
};
use commonfabric_core_kernel as kernel;
use harness_records::*;
use std::collections::{BTreeMap, BTreeSet};

/// A handle can acquire more readers' restrictions later in the run.
/// Calls prepared together use the labels from before their batch. The
/// final table is checked separately against all the recorded returns.
#[derive(Default)]
pub(super) struct Disclosed {
    pub(super) calls: BTreeSet<CallId>,
    known: BTreeMap<String, Label>,
    pending: BTreeMap<String, Label>,
}

fn initial_label(entry: &HandleEntry) -> Option<&Label> {
    match &entry.initial {
        Some(input) => input.label.as_ref(),
        None => entry.referent.label.as_ref(),
    }
}

impl Disclosed {
    pub(super) fn at_open(table: &HandleTable) -> Self {
        let mut disclosed = Self::default();
        for entry in &table.entries {
            if !matches!(entry.source, HandleSource::Outcome(_))
                && let Some(label) = initial_label(entry)
            {
                disclosed
                    .known
                    .insert(entry.referent.identity.clone(), label.clone());
            }
        }
        disclosed
    }

    pub(super) fn advance(&mut self) {
        for (id, label) in std::mem::take(&mut self.pending) {
            self.known
                .entry(id)
                .and_modify(|prior| *prior = prior.join(&label))
                .or_insert(label);
        }
    }

    /// A delegate starts after preceding reads have returned. A visible
    /// part may have raised the label even when the outer view was public.
    pub(super) fn check_child(&mut self, table: &HandleTable) -> Result<()> {
        self.advance();
        for entry in &table.entries {
            if matches!(entry.source, HandleSource::Parent(_)) && entry.held.is_none() {
                let given = initial_label(entry);
                require(
                    match (self.known.get(&entry.referent.identity), given) {
                        (Some(minimum), Some(label)) => bounded(minimum, label),
                        (None, None) => true,
                        _ => false,
                    },
                    "AUD-24: inherited handle label",
                )?;
            }
        }
        Ok(())
    }

    fn remember(&mut self, identity: &str, label: Label) {
        self.pending
            .entry(identity.to_owned())
            .and_modify(|prior| *prior = prior.join(&label))
            .or_insert(label);
    }

    fn input<'a>(&'a self, entry: &'a HandleEntry) -> Option<&'a Label> {
        if let Some(held) = &entry.held {
            return Some(&held.label);
        }
        self.known.get(&entry.referent.identity)
    }
}

/// The provider starts no process for a malformed command or a path
/// outside the recorded table. A valid shell can read every mount.
pub(super) fn sandbox_mounts<'a>(
    profile: &'a SnapshotProfile,
    input: &serde_json::Value,
    change: bool,
) -> &'a [Mount] {
    if input.get("command").is_some() {
        return if Mount::valid_shell(input) {
            &profile.mounts
        } else {
            &[]
        };
    }
    input["path"]
        .as_str()
        .and_then(|path| Mount::file(&profile.mounts, &profile.working_directory, path, change))
        .map_or(&[], |(mount, _)| std::slice::from_ref(mount))
}

/// An outcome whose view the model was shown, with the label it was shown
/// under. The loop mints a handle for each referent of such an outcome.
fn visible(event: &Event) -> Option<(&ToolOutcome, Option<&Label>)> {
    let EventBody::ToolCallOutcome(out) = &event.body else {
        return None;
    };
    let raw = out.raw.as_ref()?;
    let outcome = raw.outcome.as_ref()?;
    let withheld = out.record.decisions.iter().any(|d| {
        matches!(d.subject, Subject::Call(_))
            && d.check == Check::Ceiling
            && d.verdict == Verdict::Withheld
    });
    // Outcomes with parts are checked below, against the restored, masked
    // view. A reference entirely inside a withheld part mints no handle.
    (outcome.parts.is_empty() && outcome.view.is_some() && !withheld)
        .then_some((outcome, raw.label.as_ref()))
}

/// A handle's label is the join of every label its referent was returned
/// with. It can be above the labels in `events`, since the handle is stored
/// before the outcome's event. It is never below one of them, and has no
/// integrity that one of them lacks (AGENT-37).
fn keeps_labels(entry: &HandleEntry, label_at_call: Option<&Label>, events: &[Event]) -> bool {
    events.iter().filter_map(visible).all(|(outcome, label)| {
        outcome
            .referents
            .iter()
            .filter(|r| r.identity == entry.referent.identity)
            .filter_map(|r| r.label.as_ref().or(label))
            .all(|returned| label_at_call.is_some_and(|held| bounded(returned, held)))
    })
}

/// Whether `label` has all the confidentiality of `minimum` and none of the
/// integrity that `minimum` lacks.
fn bounded(minimum: &Label, label: &Label) -> bool {
    kernel::within_ceiling(&minimum.0, &label.0)
        && label
            .0
            .integrity
            .iter()
            .all(|atom| minimum.0.integrity.contains(atom))
}

fn ingest(stated: &StatedOrigin, default: Option<&Label>) -> Option<Label> {
    kernel::external_ingest_label(
        &stated.origin.clone().into(),
        &kernel::IngestStamp {
            authenticated_origin: stated.authenticated.clone().map(Into::into),
            received_at: stated.received_at.clone(),
            value_digest: stated.value_digest.to_bytes(),
            confidentiality: default
                .map(|v| v.0.confidentiality.clone())
                .unwrap_or_default(),
        },
    )
    .map(Label)
}

fn concurrent_read(descriptor: &ToolDescriptor) -> bool {
    descriptor.concurrent && descriptor.effect == ToolEffect::Read
}

impl Records {
    /// The later descriptions of a call's tool, newest first, each with the
    /// position of its event. A description returned with this very outcome
    /// applies to subsequent calls and is left out.
    fn described<'a>(
        &'a self,
        record: &'a ToolCallRecord,
        event: &Event,
    ) -> impl Iterator<Item = (u64, &'a ToolDescribed)> {
        let source = self
            .snapshot
            .provider_for(&record.tool)
            .map(|(provider, _)| &provider.name);
        self.events[..event.position as usize]
            .iter()
            .rev()
            .skip_while(|e| {
                !matches!(
                    e.body,
                    EventBody::ToolCallOutcome(_) | EventBody::ModelMessage(_)
                )
            })
            .filter_map(move |e| match &e.body {
                EventBody::ToolDescribed(tool)
                    if source == Some(&tool.provider)
                        && record.provider.as_ref().is_none_or(|p| p == &tool.provider)
                        && tool.descriptor.name.as_str() == record.tool =>
                {
                    Some((e.position, &**tool))
                }
                _ => None,
            })
    }

    /// Checks a provider's call against the description its tool had, and
    /// returns whether the call can share a batch with the calls after it.
    /// `batch` is the event after which the calls that can share this call's
    /// batch begin.
    ///
    /// Reads in one batch are prepared together. One can describe another's
    /// tool before the other's outcome is recorded, so a read may have run
    /// under a description replaced since its batch began. The loop records
    /// every earlier outcome before it prepares any other call, which runs
    /// under the newest description. A call refused for its input has no
    /// effect class and no provider, and its tool can still be such a read.
    ///
    /// A run that is closed after a restart (`closed`) prepares its open
    /// calls together, up to the first that is no read, before it records
    /// any of their outcomes. An export does not show the restart, so this
    /// holds for every run that did not complete.
    pub(super) fn described_call<'a>(
        &'a self,
        out: &'a ToolCallOutcome,
        event: &Event,
        input: &Content,
        batch: u64,
        closed: bool,
    ) -> Result<(bool, Option<&'a ToolDescriptor>)> {
        let record = &out.record;
        let described: Vec<_> = self.described(record, event).collect();
        let replaced = described
            .iter()
            .take_while(|(position, _)| *position > batch)
            .count();
        let initial = self
            .snapshot
            .provider_for(&record.tool)
            .filter(|(p, _)| record.provider.as_ref().is_none_or(|name| name == &p.name))
            .and_then(|(p, _)| p.tools.iter().find(|t| t.name.as_str() == record.tool));
        // The newest, and those this call's batch can have begun with.
        let descriptors: Vec<_> = described
            .iter()
            .map(|(_, tool)| &tool.descriptor)
            .chain(initial)
            .take(replaced + 1)
            .collect();
        let beside = record.effect.is_none_or(|e| e == EffectClass::Read)
            && (closed || descriptors.iter().any(|d| concurrent_read(d)));
        if record.provider.is_none()
            && !record
                .decisions
                .iter()
                .any(|d| matches!(d.check, Check::Gate | Check::Destination))
        {
            return Ok((beside, descriptors.first().copied()));
        }
        let usable = described
            .iter()
            .rposition(|(_, tool)| tool.sink_changed)
            .map_or(0, |withdrawn| withdrawn + 1);
        require(usable <= replaced, "AUD-3: invoked a withdrawn command")?;
        let raw = out.raw.as_ref().ok_or("AUD-9: missing raw outcome")?;
        let written = self.value(input)?;
        let sent = self.value(&raw.input)?;
        let mut checked = Err(if usable > 0 {
            "AUD-3: invoked a withdrawn command"
        } else {
            "AGENT-29: unknown tool"
        });
        for (age, descriptor) in descriptors.into_iter().enumerate().skip(usable) {
            if age > 0 && !closed && !concurrent_read(descriptor) {
                continue;
            }
            let found = require(
                record.effect.is_some_and(|effect| {
                    descriptor.effect == ToolEffect::ByInput || descriptor.effect.widest() == effect
                }),
                "AUD-3: incorrect effect",
            )
            .and_then(|()| {
                crate::references::positions(descriptor, &self.handles.entries, &written, &sent)
            });
            if found.is_ok() {
                return Ok((beside, Some(descriptor)));
            }
            if age == usable {
                checked = found;
            }
        }
        checked.map(|()| (beside, None))
    }

    pub(super) fn outcome(
        &self,
        out: &ToolCallOutcome,
        event: &Event,
        recorded: &[(&Decision, u32)],
        conversation: &Label,
        (input, descriptor): (&Content, Option<&ToolDescriptor>),
        disclosed: &mut Disclosed,
    ) -> Result<()> {
        let record = &out.record;
        let event_label = event
            .labels
            .as_ref()
            .and_then(|labels| labels.event.as_ref());
        let raw = out.raw.as_ref().ok_or("AUD-9: missing raw outcome")?;
        let mut written = self.value(input)?;
        let sent = self.value(&raw.input)?;
        let release = descriptor.and_then(|tool| tool.release(&written));
        let mut transfer_revision = None;
        for &(d, revision) in recorded {
            if matches!(d.check, Check::Gate | Check::Destination) {
                self.decision(d, revision, release)?;
                transfer_revision = Some(revision);
            }
        }
        let decisions: Vec<_> = recorded.iter().map(|&(d, _)| d).collect();
        if sent.get("cf_release").is_none() && release.is_some() {
            written.as_object_mut().unwrap().remove("cf_release");
        }
        let mut passed = Vec::new();
        crate::references::resolved(&self.handles.entries, &written, &sent, &mut passed)?;
        for entry in &passed {
            if let HandleSource::Outcome(call) = &entry.source {
                require(
                    disclosed.calls.contains(call),
                    "AUD-5: handle used before disclosure",
                )?;
            }
        }
        require(
            decisions.len() == record.decisions.len()
                && decisions.iter().zip(&record.decisions).all(|(d, shown)| {
                    shown.raw.is_none()
                        && d.check == shown.check
                        && d.subject == shown.subject
                        && d.verdict == shown.verdict
                        && d.class == shown.class
                        && d.reason == shown.reason
                        && d.warning == shown.warning
                        && !matches!(&d.subject,Subject::Call(id) if id!=&record.call)
                }),
            "AGENT-34: decision projection",
        )?;
        let checked = self.snapshot.profile.enforcement != EnforcementMode::Disabled;
        let find = |check| {
            decisions
                .iter()
                .copied()
                .find(|d| d.check == check && matches!(d.subject, Subject::Call(_)))
        };
        let outgoing = find(Check::Gate).or_else(|| find(Check::Destination));
        let profile = &self.snapshot.profile;
        let entry = self
            .snapshot
            .provider_for(&record.tool)
            .map(|(_, entry)| entry);
        let leaving =
            entry.and_then(|e| e.leaving(record.effect?, descriptor?.runs_in, &profile.network));
        let selection = entry.is_some_and(
            |e| matches!(&e.source,ProviderSource::BuiltIn {provider,..} if provider=="browsing"),
        ) && record.tool == "browser_passage";
        require(
            !checked
                || selection
                || leaving.is_none()
                || (event.schema.revision <= 7
                    && self.snapshot.schema.revision <= 8
                    && entry.is_some_and(|e| e.destination.is_none()))
                || outgoing.is_some(),
            "AGENT-56: missing destination check",
        )?;
        if let Some(d) = outgoing {
            require(
                decisions
                    .iter()
                    .filter(|other| matches!(other.check, Check::Gate | Check::Destination))
                    .count()
                    == 1,
                "AGENT-56: duplicate destination check",
            )?;
            let basis = d.raw.as_ref().ok_or("AH-CFC-16: missing decision basis")?;
            if (d.check == Check::Gate || !basis.evidence.is_empty())
                && (self.snapshot.parent.is_none() || self.grant.is_some())
            {
                let granted = self.snapshot.parent.is_none()
                    || d.check != Check::Gate
                    || leaving
                        .is_some_and(|target| self.snapshot.grants_change(&record.tool, target));
                require(
                    basis
                        .evidence
                        .iter()
                        .eq(self.bindings(&record.call)?.iter().filter(|e| {
                            granted && e.influence.0.role == kernel::PromptSlotRole::DirectCommand
                        })),
                    "AGENT-30: unbound authority",
                )?;
            }
            require(
                (transfer_revision.is_some_and(|r| r <= 7) && self.snapshot.schema.revision <= 8)
                    || leaving.is_some_and(|target| {
                        target.changes == (d.check == Check::Gate)
                            && d.raw.as_ref().and_then(|b| b.recipient) == Some(target.to)
                    }),
                "AGENT-56: substituted recipient",
            )?;
            let inputs = passed.iter().map(|e| disclosed.input(e));
            let complete = compared(d, LabelRole::Conversation);
            let sent = complete
                .or_else(|| compared(d, LabelRole::Value))
                .ok_or("AGENT-56: outgoing label")?;
            let covered = |label: &Label| kernel::within_ceiling(&label.0, &sent.0);
            let mounts = if descriptor.is_some_and(|tool| tool.runs_in == RunsIn::Sandbox) {
                sandbox_mounts(
                    profile,
                    &written,
                    record.effect == Some(EffectClass::Change),
                )
            } else {
                &[]
            };
            require(
                covered(conversation)
                    && profile
                        .prompt_confidentiality
                        .as_ref()
                        .is_none_or(|prompt| covered(&prompt.label()))
                    && mounts.iter().filter_map(|m| m.label.as_ref()).all(covered)
                    && inputs.clone().all(|label| label.is_some()) == complete.is_some()
                    && inputs.flatten().all(covered),
                "AGENT-56: outgoing label",
            )?;
        }
        let shown = &record.outcome;
        if let Some(denied) = decisions
            .iter()
            .find(|d| d.verdict == Verdict::Refused && matches!(d.subject, Subject::Call(_)))
        {
            require(
                matches!(&shown.disposition, Disposition::Refused {class} if Some(class) == denied.class.as_ref())
                    && raw.outcome.is_none()
                    && shown
                        .view
                        .as_ref()
                        .is_none_or(|v| v.fields.is_none() && v.attachments.is_empty()),
                "AUD-4: denied call",
            )?;
        }
        let Some(returned) = &raw.outcome else {
            require(
                raw.part_view.is_none()
                    && !decisions
                        .iter()
                        .any(|d| matches!(d.subject, Subject::OutcomePart { .. })),
                "AGENT-27: part without a result",
            )?;
            return require(
                raw.label.is_none() && event_label.is_none(),
                "AGENT-28: synthetic result label",
            );
        };
        let loaded;
        let returned = if let Some(content) = &raw.part_view {
            require(
                !returned.parts.is_empty(),
                "AGENT-27: unexpected external view",
            )?;
            let view = serde_json::from_value(self.value(content)?)
                .map_err(|_| "AGENT-27: invalid external view")?;
            loaded = ToolOutcome {
                view: Some(view),
                ..returned.clone()
            };
            &loaded
        } else {
            returned
        };
        let mut trust = TrustKind::Mediator;
        let mut assumed = false;
        if let Some(provider) = &record.provider {
            let entry = self
                .snapshot
                .profile
                .providers
                .iter()
                .find(|p| p.name == *provider)
                .ok_or("AGENT-29: unknown provider")?;
            trust = entry.trust;
            if selection {
                require(
                    returned.origin.is_none()
                        && raw.label.as_ref().is_some_and(|label| {
                            label.0.integrity.is_empty()
                                && kernel::within_ceiling(&conversation.0, &label.0)
                        }),
                    "BD34: inconsistent reference label",
                )?;
            }
            require(
                !enforcing(self.snapshot.profile.enforcement)
                    || record.effect == Some(EffectClass::Read)
                    || entry.trust == TrustKind::Mediator
                    || entry.mediator.is_some(),
                "AUD-21: unmediated change",
            )?;
            if entry.trust == TrustKind::LabeledByOrigin && !selection {
                let ingested = returned
                    .origin
                    .as_ref()
                    .and_then(|stated| ingest(stated, entry.default_label.as_ref()));
                require(
                    match (ingested, &raw.label) {
                        (Some(minimum), Some(label)) => bounded(&minimum, label),
                        (None, None) => true,
                        _ => false,
                    },
                    "TOOL-8: origin label",
                )?;
            }
            let mut input_assumed = false;
            if entry.trust != TrustKind::Mediator
                && let Some(label) = &raw.label
            {
                for held in passed.iter().filter_map(|e| e.held.as_ref()) {
                    input_assumed |= held.label_assumed;
                    require(
                        kernel::within_ceiling(&held.label.0, &label.0),
                        "AGENT-38: missing held label",
                    )?;
                }
            }
            // Revision 3 predates the marker. A resumed session can mix
            // old events with new ones, so check each writer's revision.
            assumed = returned.view.is_some()
                && (returned.label_assumed
                    || input_assumed
                    || (event.schema.revision >= 4
                        && (raw.label.is_none()
                            || (entry.trust == TrustKind::Unvouched && returned.label.is_none()))));
            if entry.trust == TrustKind::Unvouched {
                for minimum in entry.default_label.iter().chain(&returned.label) {
                    require(
                        raw.label
                            .as_ref()
                            .is_some_and(|l| kernel::within_ceiling(&minimum.0, &l.0)),
                        "TOOL-9: unvouched label",
                    )?;
                }
            }
            if entry.trust == TrustKind::Mediator {
                require(returned.label == raw.label, "TOOL-8: mediator label")?;
            }
        }
        if let Some(Content::File(file)) = &returned.raw {
            self.file(&file.digest, file.bytes)?;
        }
        let public = Label::default();
        let outer = raw.label.as_ref().unwrap_or(&public);
        let parts = returned.resolve_parts(outer, |stated, origin| match trust {
            TrustKind::Mediator => Some(stated.clone()),
            TrustKind::Unvouched => Some(outer.join(stated)),
            TrustKind::LabeledByOrigin => ingest(origin?, Some(stated)),
        })?;
        let mut checks = decisions
            .iter()
            .filter(|d| matches!(d.subject, Subject::OutcomePart { .. }));
        if checked && returned.view.is_some() {
            let d = find(Check::Ceiling).ok_or("AUD-3: missing observation check")?;
            require(
                compared(d, LabelRole::Value) == raw.label.as_ref(),
                "AUD-21: wrong observation label",
            )?;
            if d.verdict == Verdict::Withheld {
                require(
                    checks.next().is_none(),
                    "AGENT-27: disclosed children of a withheld view",
                )?;
                let whole = raw.label.as_ref().map(|outer| {
                    parts
                        .iter()
                        .filter(|p| p.parent.is_none())
                        .fold(outer.clone(), |label, p| label.join(&p.held))
                });
                let held = self
                    .handles
                    .entries
                    .iter()
                    .find(|entry| entry.referent.identity == HeldValue::identity(&record.call));
                require(
                    held.map(|e| &e.referent.label) == whole.as_ref().map(|_| &whole)
                        && held.is_none_or(|e| e.held.is_some()),
                    "AH-CFC-19: withheld handle",
                )?;
                if let Some(value) = held.and_then(|e| e.held.as_ref()) {
                    require(
                        value.label_assumed == assumed,
                        "AUD-8: held label assumption",
                    )?;
                    let kept = self.value(&value.content)?;
                    // A large view is replaced in the event by an empty
                    // text span. Its uncut value remains behind the handle.
                    let external = returned.view.as_ref().is_some_and(|v| {
                        matches!(v.text.as_slice(), [Span::Text(s)] if s.is_empty())
                            && v.fields.is_none()
                    }) && returned.raw.is_some();
                    require(
                        kept["referents"] == serde_json::json!(returned.referents)
                            && (external || kept["view"] == serde_json::json!(returned.view)),
                        "AH-CFC-19: held content",
                    )?;
                }
                return require(
                    event_label.is_none()
                        && matches!(&shown.disposition,Disposition::Withheld{class} if Some(class)==d.class.as_ref())
                        && shown.view == Some(ShownView::withheld(held.map(|e| &e.handle))),
                    "AGENT-27: withheld view",
                );
            }
        }
        let mut observed = raw.label.clone();
        let mut masked = std::borrow::Cow::Borrowed(returned);
        let mut hidden = vec![false; parts.len()];
        for (i, part) in parts.iter().enumerate() {
            if part.parent.is_some_and(|p| hidden[p]) {
                hidden[i] = true;
                continue;
            }
            if checked {
                let d = checks.next().ok_or("AGENT-27: missing part check")?;
                require(
                    d.check == Check::Ceiling
                        && matches!(&d.subject, Subject::OutcomePart { call, index } if call == &record.call && *index == part.index)
                        && compared(d, LabelRole::Value) == Some(&part.label),
                    "AGENT-27: substituted part",
                )?;
                hidden[i] = d.verdict == Verdict::Withheld;
            }
            if hidden[i] {
                let identity = HeldValue::part_identity(&record.call, part.index);
                let handle = self
                    .handles
                    .entries
                    .iter()
                    .find(|h| h.referent.identity == identity)
                    .ok_or("AGENT-27: missing part handle")?;
                let value = handle.held.as_ref().ok_or("AGENT-27: missing held part")?;
                require(
                    value.label == part.held
                        && value.label_assumed == assumed
                        && self.value(&value.content)? == part.at.content(returned),
                    "AGENT-27: substituted held part",
                )?;
                let view = masked
                    .to_mut()
                    .view
                    .as_mut()
                    .ok_or("AGENT-27: missing view")?;
                part.at.withhold(view, handle.handle.as_str());
            } else {
                observed =
                    Some(observed.map_or_else(|| part.label.clone(), |l| l.join(&part.label)));
            }
        }
        require(checks.next().is_none(), "AGENT-27: extra part decision")?;
        let original = returned.view.as_ref();
        let returned = masked.as_ref();
        require(
            !assumed || event.labels.as_ref().is_some_and(|l| l.label_assumed),
            "AUD-8: missing assumed label",
        )?;
        require(
            shown.disposition == returned.disposition
                && shown.view.is_some() == returned.view.is_some()
                && event_label == returned.view.as_ref().and(observed.as_ref()),
            "AGENT-31: outcome projection",
        )?;
        if let Some(view) = &shown.view {
            let visible = returned.view.as_ref().ok_or("AUD-5: missing view")?;
            let withheld = original
                .ok_or("AUD-5: missing view")?
                .withheld_referents(visible);
            crate::references::redacted(view, returned, &passed, &withheld)?;
            for image in &view.attachments {
                self.file(&image.digest, image.bytes)?;
                require(
                    returned
                        .view
                        .as_ref()
                        .is_some_and(|v| v.attachments.contains(image)),
                    "AGENT-48: attachment",
                )?;
            }
            if let Some(cut) = &view.cut {
                require(
                    cut.shown_bytes < cut.whole_bytes
                        && view.fields.is_none()
                        && view.text.len() as u64 >= cut.shown_bytes,
                    "AUD-20: omission",
                )?;
            }
            for (i, referent) in returned.referents.iter().enumerate() {
                if withheld.contains(&i) {
                    continue;
                }
                let entry = self
                    .handles
                    .entries
                    .iter()
                    .find(|entry| entry.referent.identity == referent.identity)
                    .ok_or("AUD-5: missing handle")?;
                if let Some(label) = referent.label.as_ref().or(raw.label.as_ref()) {
                    let mut returned = label.clone();
                    for part in &parts {
                        if part.at.names(visible, i) {
                            // The enclosing part restricts readers. It does
                            // not change who authored the reference.
                            returned.0.confidentiality =
                                returned.join(&part.label).0.confidentiality;
                        }
                    }
                    disclosed.remember(&referent.identity, returned);
                }
                if !parts.is_empty() {
                    let held = entry.referent.label.as_ref();
                    if let Some(minimum) = referent.label.as_ref().or(raw.label.as_ref()) {
                        require(
                            held.is_some_and(|l| bounded(minimum, l)),
                            "AUD-24: handle label",
                        )?;
                    }
                    for part in &parts {
                        if part.at.names(visible, i) {
                            require(
                                held.is_some_and(|l| kernel::within_ceiling(&part.label.0, &l.0)),
                                "AUD-24: missing enclosing label",
                            )?;
                        }
                    }
                }
            }
            if !parts.is_empty() {
                for entry in &self.handles.entries {
                    if entry.held.is_none()
                        && matches!(&entry.source, HandleSource::Outcome(call) if call == &record.call)
                    {
                        require(
                            returned.referents.iter().enumerate().any(|(i, r)| {
                                r.identity == entry.referent.identity && !withheld.contains(&i)
                            }),
                            "AUD-5: hidden referent",
                        )?;
                    }
                }
            }
            crate::references::complete(view, returned, &self.handles.entries, &passed, &withheld)?;
        }
        Ok(())
    }

    pub(super) fn handles(
        &self,
        parent: Option<&Records>,
        pending: &BTreeSet<&CallId>,
    ) -> Result<()> {
        let mut tokens = BTreeSet::new();
        let mut identities = BTreeSet::new();
        for entry in &self.handles.entries {
            require(
                tokens.insert(&entry.handle) && identities.insert(&entry.referent.identity),
                "AUD-5: duplicate handle",
            )?;
            if let Some(value) = &entry.held {
                require(
                    entry.referent.label.as_ref() == Some(&value.label)
                        && entry.referent.kind == HELD_KIND,
                    "AH-CFC-19: held label",
                )?;
                self.value(&value.content)?;
            }
            let final_label = entry.referent.label.as_ref();
            if let Some(initial) = &entry.initial {
                require(
                    !matches!(entry.source, HandleSource::Outcome(_))
                        && entry.held.is_none()
                        && final_label.is_some_and(|held| {
                            initial
                                .label
                                .as_ref()
                                .is_none_or(|first| bounded(first, held))
                        }),
                    "AUD-24: initial handle label",
                )?;
            }
            require(
                keeps_labels(entry, final_label, &self.events),
                "AUD-24: handle label",
            )?;
            match &entry.source {
                HandleSource::Outcome(call) => {
                    let returned = self.events.iter().any(|event| {
                        let EventBody::ToolCallOutcome(out) = &event.body else {
                            return false;
                        };
                        if out.record.call != *call {
                            return false;
                        }
                        let withheld =
                            out.record.decisions.iter().any(|d| {
                                matches!(d.subject, Subject::Call(_)) && d.check == Check::Ceiling && d.verdict == Verdict::Withheld
                            });
                        if entry.held.is_some() {
                            return (withheld && entry.referent.identity == HeldValue::identity(call))
                                || out.record.decisions.iter().any(|d| {
                                    matches!(&d.subject, Subject::OutcomePart { call: id, index }
                                        if id == call && d.verdict == Verdict::Withheld
                                        && entry.referent.identity == HeldValue::part_identity(call, *index))
                                });
                        }
                        let Some(value) = out.raw.as_ref().and_then(|r| r.outcome.as_ref()) else {
                            return false;
                        };
                        !withheld
                            && value.referents.iter().any(|r| {
                                r.identity == entry.referent.identity
                                    && r.kind == entry.referent.kind
                                    && r.space == entry.referent.space
                            })
                    });
                    require(
                        pending.contains(call) || returned,
                        "AUD-5: invented referent",
                    )?;
                }
                HandleSource::Request(name) => {
                    let inputs = self.snapshot.caller.as_ref().and_then(|r| {
                        serde_json::from_str::<std::collections::BTreeMap<String, Digest>>(r.text())
                            .ok()
                    });
                    require(
                        self.snapshot
                            .idempotency_key
                            .as_ref()
                            .is_some_and(|k| k.as_str().starts_with("cf-request:"))
                            && entry.held.is_none()
                            && inputs.as_ref().and_then(|v| v.get(name))
                                == Some(&entry.referent.request_digest()),
                        "AUD-5: unbound request handle",
                    )?;
                }
                HandleSource::Parent(call) => {
                    require(
                        self.snapshot
                            .parent
                            .as_ref()
                            .is_some_and(|p| p.call == *call)
                            && parent.is_none_or(|p| {
                                p.handles.entries.iter().any(|held| {
                                    held.referent.identity == entry.referent.identity
                                        && held.held == entry.held
                                })
                            }),
                        "AGENT-40: inherited handle",
                    )?;
                    if let Some(parent) = parent {
                        self.delegated(parent, call, entry)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// The narrowest class a `delegate` call of this child can have: the
    /// widest among the tools of its providers it was opened with.
    pub(super) fn granted(&self) -> EffectClass {
        self.snapshot
            .offered_by_providers()
            .map(|tool| tool.effect.widest())
            .max()
            .unwrap_or(EffectClass::Read)
    }

    /// A child holds the handles its `delegate` call named and no other,
    /// each with at least the label the parent had for it when the child
    /// started. Earlier calls of the same response have their outcomes then.
    fn delegated(&self, parent: &Records, call: &CallId, entry: &HandleEntry) -> Result<()> {
        let (position, input) = parent
            .events
            .iter()
            .enumerate()
            .find_map(|(i, event)| {
                let EventBody::ModelMessage(message) = &event.body else {
                    return None;
                };
                let ordinal = message.calls.iter().position(|c| &c.call == call)?;
                Some((i, message.raw.as_ref()?.inputs.get(ordinal)?))
            })
            .ok_or("AGENT-53: missing input")?;
        let input = parent.value(input)?;
        let named = input["handles"]
            .as_array()
            .and_then(|tokens| {
                parent.handles.entries.iter().find(|held| {
                    held.referent.identity == entry.referent.identity
                        && tokens.iter().any(|t| t == held.handle.as_str())
                })
            })
            .ok_or("AUD-5: handle the parent did not name")?;
        if !matches!(named.source, HandleSource::Outcome(_))
            && let Some(label) = initial_label(named)
        {
            require(
                initial_label(entry).is_some_and(|held| bounded(label, held)),
                "AUD-24: inherited input label",
            )?;
        }
        let started = parent.events.iter().position(
            |event| matches!(&event.body, EventBody::ChildStarted(s) if s.child.call == *call),
        );
        require(
            keeps_labels(
                entry,
                initial_label(entry),
                &parent.events[..started.unwrap_or(position)],
            ),
            "AUD-24: inherited handle label",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_private_return_does_not_change_a_transfer_already_prepared() {
        let mut table: HandleTable = serde_json::from_str(include_str!(
            "../../records/examples/HandleTable.session.json"
        ))
        .unwrap();
        let entry = &mut table.entries[0];
        entry.held = None;
        let private = Label(kernel::Label {
            confidentiality: vec![vec![kernel::Atom::User("ada".into())]],
            ..Default::default()
        });
        entry.referent.label = Some(private.clone());
        for source in [
            HandleSource::Outcome("read".into()),
            HandleSource::Request("input".into()),
            HandleSource::Parent("delegate".into()),
        ] {
            let returned = matches!(source, HandleSource::Outcome(_));
            table.entries[0].source = source;
            table.entries[0].initial = (!returned).then(|| HandleInput {
                label: Some(Label::default()),
            });
            let mut disclosed = Disclosed::at_open(&table);
            let entry = &table.entries[0];
            if returned {
                assert!(disclosed.input(entry).is_none());
                disclosed.remember(&entry.referent.identity, Label::default());
                disclosed.advance();
            }
            disclosed.remember(&entry.referent.identity, private.clone());
            assert!(disclosed.input(entry).unwrap().is_public());
            disclosed.advance();
            assert_eq!(disclosed.input(entry), entry.referent.label.as_ref());
        }
        table.entries[0].initial = Some(HandleInput { label: None });
        assert!(
            Disclosed::at_open(&table)
                .input(&table.entries[0])
                .is_none()
        );
    }
}
