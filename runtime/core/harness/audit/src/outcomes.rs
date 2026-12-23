//! Reconcile decisions, raw outcomes and opaque handles with model views.

use crate::{
    Records, Result,
    replay::{admitted, compared, enforcing, listed, listing},
    require,
};
use commonfabric_core_kernel as kernel;
use harness_records::*;
use std::collections::BTreeSet;

/// An outcome whose view the model was shown, with the label it was shown
/// under. The loop mints a handle for each referent of such an outcome.
fn visible(event: &Event) -> Option<(&ToolOutcome, Option<&Label>)> {
    let EventBody::ToolCallOutcome(out) = &event.body else {
        return None;
    };
    let raw = out.raw.as_ref()?;
    let outcome = raw.outcome.as_ref()?;
    let withheld = out
        .record
        .decisions
        .iter()
        .any(|d| d.check == Check::Ceiling && d.verdict == Verdict::Withheld);
    (outcome.view.is_some() && !withheld).then_some((outcome, raw.label.as_ref()))
}

/// A handle's label is the join of every label its referent was returned
/// with. It can be above the labels in `events`, since the handle is stored
/// before the outcome's event. It is never below one of them, and has no
/// integrity that one of them lacks (AGENT-37).
fn keeps_labels(entry: &HandleEntry, events: &[Event]) -> bool {
    events.iter().filter_map(visible).all(|(outcome, label)| {
        outcome
            .referents
            .iter()
            .filter(|r| r.identity == entry.referent.identity)
            .filter_map(|r| r.label.as_ref().or(label))
            .all(|returned| {
                entry
                    .referent
                    .label
                    .as_ref()
                    .is_some_and(|held| bounded(returned, held))
            })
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
                    if record.provider.as_ref().is_none_or(|p| p == &tool.provider)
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
    pub(super) fn described_call(
        &self,
        out: &ToolCallOutcome,
        event: &Event,
        input: &Content,
        batch: u64,
        closed: bool,
    ) -> Result<bool> {
        let record = &out.record;
        let described: Vec<_> = self.described(record, event).collect();
        let replaced = described
            .iter()
            .take_while(|(position, _)| *position > batch)
            .count();
        let initial = self
            .snapshot
            .providers
            .iter()
            .filter(|p| record.provider.as_ref().is_none_or(|name| name == &p.name))
            .flat_map(|p| &p.tools)
            .find(|t| t.name.as_str() == record.tool);
        // The newest, and those this call's batch can have begun with.
        let descriptors: Vec<_> = described
            .iter()
            .map(|(_, tool)| &tool.descriptor)
            .chain(initial)
            .take(replaced + 1)
            .collect();
        let beside = record.effect.is_none_or(|e| e == EffectClass::Read)
            && (closed || descriptors.iter().any(|d| concurrent_read(d)));
        if record.provider.is_none() {
            return Ok(beside);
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
                return Ok(beside);
            }
            if age == usable {
                checked = found;
            }
        }
        checked.map(|()| beside)
    }

    pub(super) fn outcome(
        &self,
        out: &ToolCallOutcome,
        event: &Event,
        decisions: &[&Decision],
        conversation: &Label,
        input: &Content,
        disclosed: &BTreeSet<&CallId>,
    ) -> Result<()> {
        let record = &out.record;
        let event_label = event
            .labels
            .as_ref()
            .and_then(|labels| labels.event.as_ref());
        let raw = out.raw.as_ref().ok_or("AUD-9: missing raw outcome")?;
        let written = self.value(input)?;
        let sent = self.value(&raw.input)?;
        let mut passed = Vec::new();
        crate::references::resolved(&self.handles.entries, &written, &sent, &mut passed)?;
        for entry in &passed {
            if let HandleSource::Outcome(call) = &entry.source {
                require(
                    disclosed.contains(call),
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
        if checked && record.effect.is_some_and(|e| e != EffectClass::Read) {
            let gate = find(Check::Gate).ok_or("AUD-3: missing gate")?;
            if matches!(
                gate.reason.as_deref(),
                Some(write_reason::FITS | write_reason::OBSERVED)
            ) {
                let sent =
                    compared(gate, LabelRole::Conversation).ok_or("AUD-3: missing input label")?;
                require(
                    record.effect == Some(EffectClass::Change)
                        && passed.iter().all(|e| {
                            e.held
                                .as_ref()
                                .map(|h| &h.label)
                                .or(e.referent.label.as_ref())
                                .is_some_and(|l| kernel::within_ceiling(&l.0, &sent.0))
                        }),
                    "AUD-3: unaccounted write input",
                )?;
            }
        }
        if let Some(d) = find(Check::Destination) {
            require(
                compared(d, LabelRole::Conversation).is_some_and(|sent| {
                    kernel::within_ceiling(&conversation.0, &sent.0)
                        && passed
                            .iter()
                            .filter_map(|e| e.held.as_ref())
                            .all(|v| kernel::within_ceiling(&v.label.0, &sent.0))
                }),
                "AGENT-56: outgoing label",
            )?;
        }
        let shown = &record.outcome;
        if let Some(denied) = decisions
            .iter()
            .find(|d| d.verdict == Verdict::Refused && !matches!(d.subject, Subject::Handle(_)))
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
            return require(
                raw.label.is_none() && event_label.is_none(),
                "AGENT-28: synthetic result label",
            );
        };
        let mut assumed = false;
        if let Some(provider) = &record.provider {
            let entry = self
                .snapshot
                .profile
                .providers
                .iter()
                .find(|p| p.name == *provider)
                .ok_or("AGENT-29: unknown provider")?;
            let selection = matches!(&entry.source,ProviderSource::BuiltIn {provider,..} if provider=="browsing")
                && record.tool == "browser_passage";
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
                !checked
                    || selection
                    || entry.destination.is_none()
                    || find(Check::Destination).is_some(),
                "AGENT-56: missing destination check",
            )?;
            require(
                !enforcing(self.snapshot.profile.enforcement)
                    || record.effect == Some(EffectClass::Read)
                    || entry.trust == TrustKind::Mediator
                    || entry.mediator.is_some(),
                "AUD-21: unmediated change",
            )?;
            if entry.trust == TrustKind::LabeledByOrigin && !selection {
                let ingested = returned.origin.as_ref().and_then(|stated| {
                    kernel::external_ingest_label(
                        &stated.origin.clone().into(),
                        &kernel::IngestStamp {
                            authenticated_origin: stated.authenticated.clone().map(Into::into),
                            received_at: stated.received_at.clone(),
                            value_digest: stated.value_digest.to_bytes(),
                            confidentiality: entry
                                .default_label
                                .as_ref()
                                .map(|label| label.0.confidentiality.clone())
                                .unwrap_or_default(),
                        },
                    )
                });
                require(
                    match (ingested, &raw.label) {
                        (Some(minimum), Some(label)) => bounded(&Label(minimum), label),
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
        if checked && returned.view.is_some() {
            let d = find(Check::Ceiling).ok_or("AUD-3: missing observation check")?;
            require(
                compared(d, LabelRole::Value) == raw.label.as_ref(),
                "AUD-21: wrong observation label",
            )?;
            if d.verdict == Verdict::Withheld {
                let held = self
                    .handles
                    .entries
                    .iter()
                    .find(|entry| entry.referent.identity == HeldValue::identity(&record.call));
                require(
                    held.map(|e| &e.referent.label) == raw.label.as_ref().map(|_| &raw.label)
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
        require(
            !assumed || event.labels.as_ref().is_some_and(|l| l.label_assumed),
            "AUD-8: missing assumed label",
        )?;
        require(
            shown.disposition == returned.disposition
                && shown.view.is_some() == returned.view.is_some()
                && event_label == returned.view.as_ref().and(raw.label.as_ref()),
            "AGENT-31: outcome projection",
        )?;
        if let Some(view) = &shown.view {
            crate::references::redacted(view, returned, &passed)?;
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
            for referent in &returned.referents {
                require(
                    self.handles
                        .entries
                        .iter()
                        .any(|entry| entry.referent.identity == referent.identity),
                    "AUD-5: missing handle",
                )?;
            }
            crate::references::complete(view, returned, &self.handles.entries, &passed)?;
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
        // A handle a child is given fits the child's ceiling (AGENT-40).
        let ceiling = listing(
            &self.snapshot.profile.ceiling,
            self.events.last().map_or(&[], listed),
        );
        let enforcing = matches!(
            self.snapshot.profile.enforcement,
            EnforcementMode::EnforceStrict | EnforcementMode::EnforceExplicit
        );
        for entry in &self.handles.entries {
            if matches!(
                entry.source,
                HandleSource::Parent(_) | HandleSource::Mediator(_)
            ) {
                let label = entry
                    .held
                    .as_ref()
                    .map(|h| &h.label)
                    .or(entry.referent.label.as_ref());
                require(
                    !enforcing || label.is_none_or(|label| admitted(label, &ceiling)),
                    "AGENT-40: handle above the child's ceiling",
                )?;
            }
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
            require(keeps_labels(entry, &self.events), "AUD-24: handle label")?;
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
                                d.check == Check::Ceiling && d.verdict == Verdict::Withheld
                            });
                        if entry.held.is_some() {
                            return withheld
                                && entry.referent.identity == HeldValue::identity(call);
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
                HandleSource::Mediator(call) => {
                    // A mediator states what it gives the child it asks
                    // for, and is trusted to (AGENT-57).
                    require(
                        self.handles.schema.revision >= 4
                            && self.snapshot.parent.as_ref().is_some_and(|p| {
                                p.call == *call
                                    && parent.is_none_or(|parent| parent.mediates(call, &p.run))
                            }),
                        "AGENT-57: stated handle",
                    )?;
                }
            }
        }
        Ok(())
    }

    /// The narrowest class a `delegate` call of this child can have: the
    /// widest among the tools of its providers it was opened with.
    pub(super) fn granted(&self) -> EffectClass {
        self.snapshot
            .providers
            .iter()
            .flat_map(|provider| &provider.tools)
            .filter(|tool| self.snapshot.tools.contains(&tool.name))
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
        let named = input["handles"].as_array().is_some_and(|tokens| {
            parent
                .handles
                .entries
                .iter()
                .filter(|held| held.referent.identity == entry.referent.identity)
                .any(|held| tokens.iter().any(|t| t == held.handle.as_str()))
        });
        require(named, "AUD-5: handle the parent did not name")?;
        let started = parent.events.iter().position(
            |event| matches!(&event.body, EventBody::ChildStarted(s) if s.child.call == *call),
        );
        require(
            keeps_labels(entry, &parent.events[..started.unwrap_or(position)]),
            "AUD-24: inherited handle label",
        )
    }

    /// Whether `run`'s model called `call` on a tool of a provider this
    /// session trusts as a mediator, whether or not its outcome is in yet.
    pub(crate) fn mediates(&self, call: &CallId, run: &RunId) -> bool {
        self.events.iter().any(|event| {
            let EventBody::ModelMessage(message) = &event.body else {
                return false;
            };
            event.run.as_ref() == Some(run)
                && message.calls.iter().any(|c| {
                    c.call == *call
                        && self.snapshot.profile.providers.iter().any(|entry| {
                            entry.trust == TrustKind::Mediator
                                && entry.tools.iter().any(|t| t.as_str() == c.tool)
                        })
                })
        })
    }
}
