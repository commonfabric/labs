//! In-memory experiment for the one-tab model control. Compiled only in
//! tests. The tests supply synthetic disclosures and gesture evidence.
//! No plan, event, connector or browser ABI operation can name a slot.

use super::*;
use commonfabric_core_kernel::{FactoredLabel, Label, join_labels, within_ceiling};
use commonfabric_core_store::schema::Role;
use std::rc::Weak;

mod tests;

const MAX_TEXT_BYTES: usize = 8 * 1024;
const MAX_CONTROLS: usize = 32;

/// The renderer keeps explicit list item mounts across moves.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Site {
    mount: u32,
    call: u32,
}

#[derive(Clone, Eq, PartialEq)]
struct Binding {
    session: BrowserSession,
    subscription: u32,
    space: Vec<u8>,
    instance: Vec<u8>,
    plan: PlanHash,
    view: ViewId,
    template: TemplateId,
    row: Id,
    row_label: Label,
    role: Role,
    partition: u32,
    position: MemoPosition,
    access: crate::cfc::Access,
    destination: Destination,
}

/// A preconfigured test model. No endpoint or token is accepted.
#[derive(Clone, PartialEq, Eq)]
struct Destination {
    model: &'static str,
    retention: &'static str,
    ceiling: Label,
}

/// The test holds each job open until it explicitly delivers a terminal event.
/// A receipt keeps no text alive. Dropping the job cancels the computation.
struct Provider {
    destination: Destination,
    remaining: usize,
    calls: Vec<Weak<Job>>,
}

struct Job {
    prompt: String,
}

impl Provider {
    fn start(&mut self, prompt: String) -> Outcome {
        let Some(remaining) = self.remaining.checked_sub(1) else {
            return Outcome::Failed;
        };
        self.remaining = remaining;
        let job = Rc::new(Job { prompt });
        self.calls.push(Rc::downgrade(&job));
        Outcome::Pending(job)
    }
}

#[derive(Default)]
pub(super) struct Controls {
    provider: Option<Provider>,
    slots: BTreeMap<Site, Slot>,
}

impl Controls {
    fn take_preview(&mut self, site: Site) -> Option<Rc<Preview>> {
        let slot = self.slots.get_mut(&site)?;
        let preview = slot.preview.take();
        if slot.response.is_none() {
            self.slots.remove(&site);
        }
        preview
    }
}

struct Slot {
    binding: Binding,
    preview: Option<Rc<Preview>>,
    response: Option<(Label, Outcome)>,
}

enum Display<'a> {
    Pending,
    PlainText(&'a str),
    Failed,
}

enum Outcome {
    Pending(Rc<Job>),
    PlainText(String),
    Failed,
}

/// Synthetic evidence for observations the trusted renderer must supply
/// in addition to the final text. A missing bundle makes preview unavailable.
#[derive(Clone, Default, PartialEq, Eq)]
struct Observations {
    condition: Label,
    selection: Label,
    membership: Label,
    order: Label,
    destination: Label,
    retention: Label,
    button: Label,
}

struct Inputs {
    menu: Datum,
    draft: Datum,
    observations: Option<Observations>,
}

#[derive(PartialEq, Eq)]
struct Preview {
    prompt: String,
    model: &'static str,
    retention: &'static str,
    label: Label,
}

impl Binding {
    /// Check both clearances and an explicit acting-user display ceiling.
    /// This experiment supports only public and direct user clauses.
    fn visible(&self, core: &BrowserCore, label: &Label) -> bool {
        if !label
            .confidentiality
            .iter()
            .flatten()
            .all(|atom| matches!(atom, Atom::User(_)))
        {
            return false;
        }
        let ceiling = Label {
            confidentiality: vec![vec![Atom::User(self.session.principal.clone())]],
            ..Label::default()
        };
        if !within_ceiling(label, &ceiling) {
            return false;
        }
        let Ok(label) = FactoredLabel::new(label.clone(), vec![]) else {
            return false;
        };
        let policy = &core.snapshots[&self.subscription].policy;
        let now = core.painted.map_or(0, |(_, time)| time);
        policy
            .session(&self.session, now, &core.labels)
            .is_ok_and(|(session, display)| {
                session.clearance().allows(&label) && display.allows(&label)
            })
    }
}

impl BrowserCore {
    fn model_binding(&self, site: Site) -> Option<Binding> {
        let destination = &self.local_models.provider.as_ref()?.destination;
        let session = self.session.as_ref()?;
        let (subscription, mount) = self
            .subscriptions
            .mounted(&InstanceRef::Explicit(site.mount))?;
        let snapshot = self.snapshots.get(&subscription)?;
        let request = &snapshot.request;
        let policy = &snapshot.policy;
        let role = policy.viewer_role?;
        let row = mount.row.as_ref()?;
        // Only direct row occurrences have a confirmed identity in this
        // experiment. A removal can arrive before the next paint.
        let plan = self.plans.get(&request.plan)?.verified();
        let view = plan.templates.get(&mount.template)?.view;
        let query = &plan.queries[&plan.views[&view].query];
        let Operator::Scan { relation } = query.nodes[query.output.node.0 as usize].operator else {
            return None;
        };
        if !snapshot.confirmed.contains_row(relation, &row.id) {
            return None;
        }
        if self.session_id_pending
            || snapshot.awaiting_resume
            || role < Role::Reader
            || self.watermarks.get(&request.space)? != &policy.position
            || mount.plan != request.plan
        {
            return None;
        }
        Some(Binding {
            session: session.clone(),
            subscription,
            space: request.space.clone(),
            instance: request.instance.clone(),
            plan: mount.plan,
            view: request.view,
            template: mount.template,
            row: row.id,
            row_label: views::joined(&row.record, &self.labels).ok()?,
            role,
            partition: policy.partition,
            position: policy.position,
            access: policy.access.clone(),
            destination: destination.clone(),
        })
    }

    /// Authority changes invalidate sibling subscriptions even before paint.
    pub(super) fn reconcile_local_models(&mut self) {
        let mut slots = std::mem::take(&mut self.local_models.slots);
        slots.retain(|&site, slot| self.model_binding(site).as_ref() == Some(&slot.binding));
        self.local_models.slots = slots;
    }

    /// Restrict the prototype to the two text inputs of the menu example.
    fn disclosure(&self, binding: &Binding, inputs: &Inputs) -> Option<Preview> {
        if self.painted?.0 != self.last_sequence {
            return None;
        }
        let obs = inputs.observations.as_ref()?;
        let mut label = join_labels(
            &views::joined(&inputs.menu, &self.labels).ok()?,
            &views::joined(&inputs.draft, &self.labels).ok()?,
        );
        label = join_labels(&label, &binding.row_label);
        for fact in [
            &obs.condition,
            &obs.selection,
            &obs.membership,
            &obs.order,
            &obs.destination,
            &obs.retention,
            &obs.button,
        ] {
            label = join_labels(&label, fact);
        }
        let (Value::Text(menu), Value::Text(draft)) = (&*inputs.menu.value, &*inputs.draft.value)
        else {
            return None;
        };
        let menu = std::str::from_utf8(menu.index_key()).ok()?;
        let draft = std::str::from_utf8(draft.index_key()).ok()?;
        if menu.len().checked_add(draft.len())? >= MAX_TEXT_BYTES || !binding.visible(self, &label)
        {
            return None;
        }
        Some(Preview {
            prompt: format!("{menu}\n{draft}"),
            model: binding.destination.model,
            retention: binding.destination.retention,
            label,
        })
    }

    fn preview_model(&mut self, site: Site, inputs: &Inputs) -> Option<Weak<Preview>> {
        self.reconcile_local_models();
        let binding = self.model_binding(site)?;
        let Some(preview) = self.disclosure(&binding, inputs) else {
            self.local_models.take_preview(site);
            return None;
        };
        let slots = &mut self.local_models.slots;
        if slots.len() >= MAX_CONTROLS && !slots.contains_key(&site) {
            return None;
        }
        let preview = Rc::new(preview);
        let slot = slots.entry(site).or_insert(Slot {
            binding,
            preview: None,
            response: None,
        });
        slot.preview = Some(preview.clone());
        Some(Rc::downgrade(&preview))
    }

    /// Consume a matching one-use test gesture and recheck the current
    /// disclosure. The separate model ceiling covers the submission itself.
    fn confirm_model(
        &mut self,
        site: Site,
        inputs: &Inputs,
        challenge: &Weak<Preview>,
        gesture: &Label,
    ) {
        self.reconcile_local_models();
        let Some(slot) = self.local_models.slots.get(&site) else {
            return;
        };
        if !slot
            .preview
            .as_ref()
            .is_some_and(|p| Weak::ptr_eq(&Rc::downgrade(p), challenge))
        {
            return;
        }
        let binding = slot.binding.clone();
        let preview = self.local_models.take_preview(site).unwrap();
        if self.disclosure(&binding, inputs).as_ref() != Some(&preview) {
            return;
        }
        let label = join_labels(&preview.label, gesture);
        let output = join_labels(&label, &Label::default());
        if !binding.visible(self, &label)
            || !binding.visible(self, &output)
            || !binding.visible(self, &binding.destination.ceiling)
            || !within_ceiling(&label, &binding.destination.ceiling)
        {
            return;
        }
        self.stop_model(site);
        let controls = &mut self.local_models;
        let provider = controls.provider.as_mut().unwrap();
        let outcome = provider.start(preview.prompt.clone());
        controls.slots.insert(
            site,
            Slot {
                binding,
                preview: None,
                response: Some((output, outcome)),
            },
        );
    }

    fn stop_model(&mut self, site: Site) {
        self.local_models.slots.remove(&site);
    }

    fn complete_model(&mut self, site: Site, receipt: &Weak<Job>, result: Result<String, ()>) {
        self.reconcile_local_models();
        let Some(slot) = self.local_models.slots.get(&site) else {
            return;
        };
        let Some((label, Outcome::Pending(job))) = &slot.response else {
            return;
        };
        if !Weak::ptr_eq(&Rc::downgrade(job), receipt) {
            return;
        }
        if !slot.binding.visible(self, label) {
            self.stop_model(site);
            return;
        }
        let outcome = match result {
            Ok(text) if text.len() <= MAX_TEXT_BYTES => Outcome::PlainText(text),
            _ => Outcome::Failed,
        };
        let label = label.clone();
        self.local_models.slots.get_mut(&site).unwrap().response = Some((label, outcome));
    }

    fn model_display(&mut self, site: Site) -> Option<Display<'_>> {
        self.reconcile_local_models();
        if self.painted?.0 != self.last_sequence {
            return None;
        }
        let slot = self.local_models.slots.get(&site)?;
        let (label, outcome) = slot.response.as_ref()?;
        slot.binding.visible(self, label).then(|| match outcome {
            Outcome::Pending(_) => Display::Pending,
            Outcome::PlainText(text) => Display::PlainText(text),
            Outcome::Failed => Display::Failed,
        })
    }
}
