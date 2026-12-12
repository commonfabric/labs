//! One authenticated browser session's confirmed and optimistic state.

use std::{collections::BTreeMap, rc::Rc};

use crate::runtime::{Change as RowChange, Staged};
use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
use commonfabric_core_kernel::{Atom, Clearance, LabelDictionary, MemoPosition, TimedLabel};

use crate::{
    Datum, InstalledPlan, Refusal, Value, World,
    cfc::Session,
    eval::{EvalCounters, Evaluator},
    render::{self, Change, InstanceRef, RenderBatch},
    subs::{Subscription, SubscriptionManager, ViewWindow},
};

mod image;
mod prediction;
mod slots;
pub use slots::BrowserBatch;
pub mod views;
use commonfabric_core_ir::identity::Id;
pub use prediction::{AllocationCause, Target};
pub mod release;
pub use image::{
    ConfirmedRow, RowEdit, encode_field, materialize, session_key, storage_columns, update_rows,
    valid_input,
};

/// Authenticated evidence for a subscription, refreshed with its delivered rows.
#[derive(Default, Clone, Eq, PartialEq)]
pub struct BrowserPolicy {
    /// Instance inputs bound to singleton state columns.
    pub inputs: PlanTable<InputId, FieldUse>,
    /// Verified library hashes and their instance state columns.
    pub children: PlanTable<PlanHash, PlanTable<InputId, FieldUse>>,
    /// The installed provider for each member handle.
    pub members: PlanTable<Id, PlanHash>,
    pub position: MemoPosition,
    pub time: u64,
    pub partition: u32,
    pub access: crate::cfc::Access,
    pub bindings: PlanTable<PolicyId, u32>,
    pub floors: PlanTable<PolicyId, Vec<commonfabric_core_kernel::IntegrityPattern>>,
}

const BUDGET: u64 = 1_048_576;
const MAX_PLANS: usize = 32;
const MAX_PENDING: usize = 1024;
const MAX_SUBSCRIPTIONS: usize = 256;
const MAX_ROWS: usize = 65_536;

/// A canonical plan and its claimed digest from the server.
#[derive(Clone)]
pub struct PlanBytes {
    pub hash: PlanHash,
    pub bytes: Vec<u8>,
}

/// Authenticated session metadata supplied with a first delivery.
#[derive(Clone, Eq, PartialEq)]
pub struct BrowserSession {
    pub id: Vec<u8>,
    pub principal: String,
}

/// The authenticated subscription descriptor and its query inputs.
#[derive(Clone)]
pub struct BrowserSubscription {
    pub id: u32,
    pub space: Vec<u8>,
    pub instance: Vec<u8>,
    pub plan: PlanHash,
    pub view: ViewId,
    pub params: Vec<Literal>,
    pub window: ViewWindow,
}

/// Authoritative rows and positions from the server.
#[derive(Clone)]
pub struct First {
    pub policy: BrowserPolicy,
    pub request_id: u32,
    pub sequence: u64,
    pub session: BrowserSession,
    pub subscription: BrowserSubscription,
    pub space_position: u64,
    pub user_position: Option<u64>,
    pub rows: Vec<ConfirmedRow>,
    pub plans: Vec<PlanBytes>,
}

/// Confirmed edits to one subscription's visible and support rows.
pub struct ConfirmedDelta {
    /// Acknowledged slice, present only on a correlated window reply.
    pub window: Option<ViewWindow>,
    pub policy: Option<BrowserPolicy>,
    pub request_id: Option<u32>,
    pub subscription: u32,
    pub space_position: u64,
    pub user_position: Option<u64>,
    pub edits: Vec<RowEdit>,
}

/// A server outcome settles the matching pending event, except when retrying.
#[derive(Clone)]
pub struct Settlement {
    pub id: Vec<u8>,
    pub outcome: Outcome,
    pub allocations: Vec<Allocation>,
}

/// Binds a provisional identity to the confirmed row selected by the server.
#[derive(Clone)]
pub struct Allocation {
    pub site: SiteId,
    pub ordinal: u64,
    pub confirmed: [u8; 32],
}

/// A delivery's effect on pending events.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Outcome {
    Committed,
    Refused,
    Fault,
    Busy,
    PlanChanged,
}

/// One authoritative release containing deltas and their outcomes.
pub struct Frame {
    pub sequence: u64,
    pub plans: Vec<PlanBytes>,
    pub deltas: Vec<ConfirmedDelta>,
    pub settlements: Vec<Settlement>,
}

/// The gesture shape supplied by the browser renderer.
pub struct Gesture {
    pub instance: InstanceRef,
    pub binding: u32,
    pub event_type: Text,
    pub handles: PlanTable<Text, crate::Reference>,
    pub payload: PlanTable<Text, Literal>,
}

/// A durable event to be sent by the host under the authenticated session.
pub struct Event {
    pub subscription: u32,
    pub id: Vec<u8>,
    pub space: Vec<u8>,
    pub instance: Vec<u8>,
    pub verb: VerbId,
    pub target: Option<Target>,
    pub causes: PlanTable<Id, AllocationCause>,
    pub session_values: PlanTable<(crate::RowKey, FieldId), Datum>,
    pub created_at: f64,
    pub owning_row: Option<[u8; 32]>,
    pub arguments: PlanTable<u32, Datum>,
    pub dependencies: Vec<Vec<u8>>,
}

/// The immediate effect of entering one gesture.
#[derive(Default)]
pub struct Submission {
    pub render: RenderBatch,
    pub children: Vec<render::Command>,
    pub event: Option<Event>,
}

#[derive(Clone)]
struct SessionOverlay {
    space: Vec<u8>,
    instance: Vec<u8>,
    plan: PlanHash,
    edits: Vec<Staged>,
}

struct Snapshot {
    views: views::Image,
    policy: BrowserPolicy,
    request_id: u32,
    request: BrowserSubscription,
    confirmed: image::Confirmed,
    support: PlanSet<Id>,
    deadlines: Vec<(Id, i64)>,
    space_position: u64,
    user_position: Option<u64>,
}

#[derive(Clone)]
struct Pending {
    id: Vec<u8>,
    subscription: u32,
    space: Vec<u8>,
    instance: Vec<u8>,
    plan: PlanHash,
    ordinal: u64,
    time: i64,
    handler: Option<HandlerId>,
    args: Vec<Datum>,
    template: TemplateId,
    holes: PlanKeys<HoleId>,
    edits: Vec<Staged>,
    allocations: BTreeMap<Id, (SiteId, u64)>,
    causes: PlanTable<Id, AllocationCause>,
    dependencies: Vec<Vec<u8>>,
}

/// The same browser execution path is available to native hosts and WebAssembly.
#[derive(Default)]
pub struct BrowserCore {
    labels: LabelDictionary,
    classes: BTreeMap<u32, TimedLabel>,
    plans: PlanMap<PlanHash, Rc<InstalledPlan>>,
    snapshots: PlanMap<u32, Snapshot>,
    watermarks: PlanMap<Vec<u8>, MemoPosition>,
    subscriptions: SubscriptionManager,
    trees: slots::Trees,
    pending: Vec<Pending>,
    session_local: Vec<SessionOverlay>,
    staged: RenderBatch,
    session: Option<BrowserSession>,
    last_sequence: u64,
    last_event: u64,
    counters: EvalCounters,
}

impl BrowserCore {
    /// Interns one authenticated session-local label class supplied by the host.
    pub fn install_label(
        &mut self,
        id: u32,
        label: commonfabric_core_kernel::Label,
    ) -> Result<(), Refusal> {
        if id == 0 || (self.classes.len() >= MAX_ROWS && !self.classes.contains_key(&id)) {
            return Err(Refusal::Limit);
        }
        let label = self.labels.intern(label).map_err(|_| Refusal::Refused)?;
        if self
            .classes
            .get(&id)
            .is_some_and(|previous| previous != &label)
        {
            return Err(Refusal::InvalidInput);
        }
        self.classes.insert(id, label);
        Ok(())
    }

    /// Returns the digests of the plans admitted to this core.
    pub fn held_plan_hashes(&self) -> impl Iterator<Item = PlanHash> + '_ {
        self.plans.keys().copied()
    }

    /// Installs a baseline and its label dictionary entries as one delivery.
    pub fn first_with_labels(
        &mut self,
        first: First,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
    ) -> Result<(), Refusal> {
        self.first_with_support(first, vec![], classes)
    }

    /// Installs handler support separately from the rows used to evaluate views.
    pub fn first_with_support(
        &mut self,
        first: First,
        support: Vec<ConfirmedRow>,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
    ) -> Result<(), Refusal> {
        self.first_with_views(first, support, classes, Default::default())
    }

    pub fn first_with_views(
        &mut self,
        first: First,
        support: Vec<ConfirmedRow>,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
        changes: views::Changes,
    ) -> Result<(), Refusal> {
        self.require_sequence(first.sequence)?;
        self.with_labels(classes, |core| core.baseline(first, support, changes))
    }

    /// Applies a frame and its label dictionary entries as one delivery.
    pub fn frame_with_labels(
        &mut self,
        frame: Frame,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
    ) -> Result<(), Refusal> {
        self.frame_with_views(frame, classes, Default::default())
    }

    pub fn frame_with_views(
        &mut self,
        frame: Frame,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
        views: views::Frames,
    ) -> Result<(), Refusal> {
        self.require_sequence(frame.sequence)?;
        self.with_labels(classes, |core| core.advance_frame(frame, views))
    }

    fn with_labels(
        &mut self,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
        apply: impl FnOnce(&mut Self) -> Result<(), Refusal>,
    ) -> Result<(), Refusal> {
        let previous = self.classes.clone();
        let result = classes
            .into_iter()
            .try_for_each(|(id, label)| self.install_label(id, label))
            .and_then(|()| apply(self));
        if result.is_err() {
            self.classes = previous;
        }
        result
    }

    /// Installs a verified baseline and stages the corresponding view changes.
    pub fn first(&mut self, first: First) -> Result<(), Refusal> {
        self.baseline(first, vec![], Default::default())
    }

    fn baseline(
        &mut self,
        mut first: First,
        support: Vec<ConfirmedRow>,
        changes: views::Changes,
    ) -> Result<(), Refusal> {
        self.require_sequence(first.sequence)?;
        if self.session.as_ref().is_some_and(|current| {
            current.principal != first.session.principal
                || (current.id != first.session.id
                    && !self.snapshots.is_empty()
                    && !self.snapshots.contains_key(&first.subscription.id))
        }) {
            return Err(Refusal::Refused);
        }
        if self
            .snapshots
            .get(&first.subscription.id)
            .is_some_and(|old| !first.policy.succeeds(&old.policy))
        {
            return Err(Refusal::Refused);
        }
        if self
            .snapshots
            .get(&first.subscription.id)
            .is_some_and(|old| {
                old.request.space != first.subscription.space
                    || old.request.instance != first.subscription.instance
                    || first.space_position < old.space_position
                    || first.user_position < old.user_position
            })
        {
            return Err(Refusal::InvalidInput);
        }
        let mut plans = self.plans.clone();
        install_plans(&mut plans, first.plans)?;
        let request = first.subscription;
        if self.snapshots.len() >= MAX_SUBSCRIPTIONS && !self.snapshots.contains_key(&request.id) {
            return Err(Refusal::Limit);
        }
        let plan = plans.get(&request.plan).ok_or(Refusal::Missing)?.verified();
        let support_ids = support.iter().map(|r| image::parse_id(&r.row.id)).collect();
        first.rows.extend(support);
        if !plan.executable().views.contains_key(&request.view) || first.rows.len() > MAX_ROWS {
            return Err(Refusal::InvalidInput);
        }
        image::materialize(
            &first.policy,
            plan.executable(),
            first.rows.iter().cloned(),
            &mut self.labels,
            &self.classes,
        )?;
        let deadlines = first
            .rows
            .iter()
            .filter_map(|r| r.row.expiry.map(|end| (image::parse_id(&r.row.id), end)))
            .collect();
        let confirmed = image::Confirmed::new(plan.executable(), first.rows)?;
        let id = request.id;
        if first.request_id == 0
            || self
                .snapshots
                .get(&id)
                .is_some_and(|old| old.request_id >= first.request_id)
        {
            return Err(Refusal::InvalidInput);
        }
        let mut views = views::Image::new();
        views::apply(&mut views, &changes)?;
        views::restore(plan.executable(), &views, &mut self.labels)?;
        let snapshot = Snapshot {
            views,
            policy: first.policy,
            request_id: first.request_id,
            request,
            confirmed,
            support: support_ids,
            deadlines,
            space_position: first.space_position,
            user_position: first.user_position,
        };
        if self.watermarks.len() >= MAX_ROWS
            && !self.watermarks.contains_key(&snapshot.request.space)
        {
            return Err(Refusal::Limit);
        }
        advance(&mut self.watermarks, &snapshot);
        let replaced = self.snapshots.insert(id, snapshot);
        if replaced.is_some() {
            self.trees.remove(id);
            let batch = self.subscriptions.unsubscribe(id);
            self.staged.append(batch);
        }
        self.session = Some(first.session);
        self.plans = plans;
        self.last_sequence = first.sequence;
        self.rebase();
        Ok(())
    }

    /// Applies a frame atomically and replays remaining pending events.
    pub fn frame(&mut self, frame: Frame) -> Result<(), Refusal> {
        self.advance_frame(frame, Default::default())
    }

    fn advance_frame(&mut self, frame: Frame, mut changes: views::Frames) -> Result<(), Refusal> {
        self.require_sequence(frame.sequence)?;
        let mut projected = PlanMap::new();
        let mut plans = self.plans.clone();
        install_plans(&mut plans, frame.plans)?;
        let mut replacement = PlanMap::new();
        for delta in frame.deltas {
            let Some(snapshot) = self.snapshots.get(&delta.subscription) else {
                return Err(Refusal::Missing);
            };
            if delta.request_id.is_some_and(|id| id <= snapshot.request_id)
                || delta.space_position < snapshot.space_position
                || delta.user_position < snapshot.user_position
                || replacement.contains_key(&delta.subscription)
            {
                return Err(Refusal::InvalidInput);
            }
            let plan = plans[&snapshot.request.plan].verified();
            if let Some(edits) = changes.remove(&delta.subscription) {
                let mut next = snapshot.views.clone();
                views::apply(&mut next, &edits)?;
                views::restore(plan.executable(), &next, &mut self.labels)?;
                projected.insert(delta.subscription, next);
            }
            let rows = snapshot.confirmed.rows(delta.edits.clone());
            if rows.len() > MAX_ROWS {
                return Err(Refusal::Limit);
            }
            let policy = delta.policy.as_ref().unwrap_or(&snapshot.policy);
            if !policy.succeeds(&snapshot.policy) {
                return Err(Refusal::Refused);
            }
            let deadlines = rows
                .iter()
                .filter_map(|r| r.row.expiry.map(|end| (image::parse_id(&r.row.id), end)))
                .collect::<Vec<_>>();
            let mut support = snapshot.support.clone();
            for edit in &delta.edits {
                match edit {
                    RowEdit::PutSupport(row) => {
                        support.insert(image::parse_id(&row.row.id));
                    }
                    RowEdit::Remove { id, .. } => {
                        support.remove(&image::parse_id(id));
                    }
                    RowEdit::Put(row) => {
                        support.remove(&image::parse_id(&row.row.id));
                    }
                }
            }
            image::materialize(
                policy,
                plan.executable(),
                rows,
                &mut self.labels,
                &self.classes,
            )?;
            replacement.insert(delta.subscription, (delta, support, deadlines));
        }
        if !changes.is_empty() {
            return Err(Refusal::InvalidInput);
        }
        let mut rejected = PlanSet::new();
        let mut completed = PlanSet::new();
        let mut rekeys = PlanMap::new();
        let mut finalized = Vec::new();
        let mut seen = PlanSet::new();
        for settlement in frame.settlements {
            if !seen.insert(settlement.id.clone()) {
                return Err(Refusal::InvalidInput);
            }
            let Some(event) = self
                .pending
                .iter()
                .find(|pending| pending.id == settlement.id)
            else {
                continue;
            };
            match settlement.outcome {
                Outcome::Committed => {
                    let mut mapped = PlanMap::new();
                    let mut confirmed = PlanSet::new();
                    for allocation in settlement.allocations {
                        let key = (allocation.site, allocation.ordinal);
                        if mapped
                            .insert(key, image::parse_id(&allocation.confirmed))
                            .is_some()
                            || !confirmed.insert(allocation.confirmed)
                        {
                            return Err(Refusal::InvalidInput);
                        }
                    }
                    for (&id, site) in &event.allocations {
                        if let Some(&new) = mapped.get(site) {
                            rekeys.insert(id, new);
                        }
                    }
                    // A gesture can still name an earlier replay's provisional row.
                    for dependent in &self.pending {
                        for (&id, origin) in &dependent.causes {
                            if origin.event == settlement.id
                                && let Some(&new) = mapped.get(&(origin.site, origin.ordinal))
                            {
                                rekeys.insert(id, new);
                            }
                        }
                    }
                    completed.insert(settlement.id);
                }
                Outcome::Refused | Outcome::Fault | Outcome::PlanChanged => {
                    rejected.insert(settlement.id);
                }
                Outcome::Busy => {}
            }
        }
        let mut pending = Vec::new();
        for mut entry in self.pending.iter().cloned() {
            if rejected.contains(&entry.id)
                || entry.dependencies.iter().any(|id| rejected.contains(id))
                || entry
                    .causes
                    .iter()
                    .any(|(id, cause)| completed.contains(&cause.event) && !rekeys.contains_key(id))
            {
                rejected.insert(entry.id);
            } else if completed.contains(&entry.id) {
                for (&old, &new) in &rekeys {
                    for edit in &mut entry.edits {
                        match &mut edit.change {
                            RowChange::Set(key, _, value) => {
                                if key.id == old {
                                    key.id = new;
                                }
                                rewrite_reference(value, old, new);
                            }
                            RowChange::Create(_, row) => {
                                for value in row.fields.values_mut() {
                                    rewrite_reference(value, old, new);
                                }
                            }
                            RowChange::MoveAfter(key, anchor) => {
                                if key.id == old {
                                    key.id = new;
                                }
                                if anchor.id == old {
                                    anchor.id = new;
                                }
                            }
                            RowChange::Remove(key) if key.id == old => key.id = new,
                            _ => {}
                        }
                    }
                }
                let verified = plans[&entry.plan].verified();
                let snapshot = &self.snapshots[&entry.subscription];
                let edits = entry
                    .edits
                    .into_iter()
                    .filter(|edit| {
                        prediction::local(&verified, edit)
                            || (entry.plan != snapshot.request.plan
                                && slots::bound_user_edit(&verified, &snapshot.policy, edit))
                    })
                    .collect::<Vec<_>>();
                if !edits.is_empty() {
                    finalized.push(SessionOverlay {
                        space: entry.space,
                        instance: entry.instance,
                        plan: entry.plan,
                        edits,
                    });
                }
            } else {
                entry.dependencies.retain(|id| !completed.contains(id));
                for (&old, &new) in &rekeys {
                    if entry.causes.remove(&old).is_some() {
                        for arg in &mut entry.args {
                            rewrite_reference(arg, old, new);
                        }
                    }
                }
                pending.push(entry);
            }
        }
        let mut staged = Vec::new();
        for (delta, support, deadlines) in replacement.into_values() {
            let snapshot = self
                .snapshots
                .get_mut(&delta.subscription)
                .expect("validated subscription");
            if let Err(error) = snapshot.confirmed.stage(delta.edits) {
                for (id, _, _, _, _, _, _, _) in staged {
                    self.snapshots
                        .get_mut(&id)
                        .expect("staged subscription")
                        .confirmed
                        .finish(false);
                }
                return Err(error);
            }
            staged.push((
                delta.subscription,
                delta.policy,
                delta.request_id,
                delta.window,
                delta.space_position,
                delta.user_position,
                support,
                deadlines,
            ));
        }
        for (id, policy, request_id, window, space_position, user_position, support, deadlines) in
            staged
        {
            let snapshot = self.snapshots.get_mut(&id).expect("staged subscription");
            snapshot.confirmed.finish(true);
            if let Some(next) = projected.remove(&id) {
                snapshot.views = next;
            }
            snapshot.support = support;
            snapshot.deadlines = deadlines;
            if let Some(mut policy) = policy {
                // A viewer policy refresh can omit static compiler bindings.
                if policy.children.is_empty() {
                    policy.children = std::mem::take(&mut snapshot.policy.children);
                }
                snapshot.policy = policy;
            }
            if let Some(id) = request_id {
                snapshot.request_id = id;
                if let Some(window) = window {
                    snapshot.request.window = window;
                }
            }
            snapshot.space_position = space_position;
            snapshot.user_position = user_position;
            advance(&mut self.watermarks, snapshot);
        }
        self.pending = pending;
        self.plans = plans;
        for overlay in finalized {
            self.finalize(overlay);
        }
        for (old, new) in rekeys {
            for &subscription in self.snapshots.keys() {
                // Composition owns its own keyed diff. Apply provisional rekeys
                // only to subscriptions using the standalone renderer.
                if self.trees.contains(subscription) {
                    continue;
                }
                self.staged
                    .append(self.subscriptions.rekey(subscription, old, new));
            }
        }
        self.staged.changes.extend(
            rejected
                .into_iter()
                .map(|event| Change::Refused { event: Some(event) }),
        );
        self.last_sequence = frame.sequence;
        self.rebase();
        Ok(())
    }

    /// Stages the subscription's uniform refusal or acknowledges a retry notice.
    pub fn refusal(
        &mut self,
        sequence: u64,
        sub: u32,
        request: u32,
        busy: bool,
        window: bool,
    ) -> Result<(), Refusal> {
        self.require_sequence(sequence)?;
        if !busy {
            if window {
                let snapshot = self.snapshots.get_mut(&sub).ok_or(Refusal::Missing)?;
                if request <= snapshot.request_id {
                    return Err(Refusal::InvalidInput);
                }
                snapshot.request_id = request;
            } else {
                let batch = self.remove_subscription(sub);
                self.staged.append(batch);
            }
            self.staged.changes.push(Change::Refused { event: None });
        }
        self.last_sequence = sequence;
        Ok(())
    }

    /// Stages display-only text against an existing mounted text hole.
    pub fn stream(
        &mut self,
        sequence: u64,
        sub: u32,
        instance: InstanceRef,
        hole: HoleId,
        text: Text,
    ) -> Result<(), Refusal> {
        self.require_sequence(sequence)?;
        if let Some((id, mounted)) = self.subscriptions.mounted(&instance)
            && id == sub
        {
            let plan = self.plans[&mounted.plan].verified();
            if let Some(target) = plan.executable().templates[&mounted.template]
                .holes
                .get(&hole)
                && target.sink == SinkClass::Text
            {
                self.staged.changes.push(Change::SetHole {
                    instance,
                    hole,
                    value: Datum::new(Value::Text(text), self.labels.public()),
                });
                self.last_sequence = sequence;
                return Ok(());
            }
        }
        Err(Refusal::Missing)
    }

    /// Executes the template binding for a gesture against the visible state.
    pub fn submit(&mut self, gesture: Gesture, now_ms: f64) -> Result<Submission, Refusal> {
        self.submit_with(gesture, now_ms, Ok)
    }

    /// Publishes the gesture's reply before committing its rendered and pending state.
    pub fn submit_with<R>(
        &mut self,
        gesture: Gesture,
        now_ms: f64,
        publish: impl FnOnce(Submission) -> Result<R, Refusal>,
    ) -> Result<R, Refusal> {
        let time = seconds(now_ms)?;
        let mut gesture = gesture;
        let (id, plan, template, row, child) =
            if let Some((id, mount)) = self.subscriptions.mounted(&gesture.instance) {
                (id, mount.plan, mount.template, mount.row.clone(), None)
            } else {
                let child = self.trees.event(&mut gesture, &self.plans)?;
                (
                    child.id,
                    child.plan,
                    TemplateId(0),
                    child.row.clone(),
                    Some(child),
                )
            };
        let browser = self.session.clone().ok_or(Refusal::Missing)?;
        let mut request = self.snapshots[&id].request.clone();
        let installed = self.plans[&plan].clone();
        let verified = installed.verified();
        let binding = if let Some(child) = &child {
            request.instance = child.instance.clone();
            request.plan = plan;
            &child.binding
        } else {
            let definition = &verified.executable().templates[&template];
            let (event_type, binding) =
                render::event_binding(&definition.root, &mut (gesture.binding as usize))
                    .ok_or(Refusal::Missing)?;
            if event_type != &gesture.event_type {
                return Err(Refusal::Refused);
            }
            binding
        };
        let session_local = binding.prediction == Prediction::SessionLocal
            || matches!(binding.target, EventBindingTarget::Handler { handler }
                if verified.handlers[&handler].exported_verb.is_none())
            || child
                .as_ref()
                .is_some_and(|source| source.session_only(&verified));
        if !session_local && self.pending.len() >= MAX_PENDING {
            return Err(Refusal::Limit);
        }
        let identity = prediction_identity(&browser);
        let mut policy = self.delivery_policy(id)?;
        policy.time = policy.time.max(time as u64);
        let (session, _) = policy.session(&browser, time, &self.labels)?;
        let mut candidates = self.pending.clone();
        let mut world = if let Some(source) = &child {
            policy.inputs = policy.children.get(&plan).cloned().unwrap_or_default();
            source.world.clone()
        } else {
            self.world(&request, &policy)?
        };
        let authority = PlanTable::new();
        let bindings = PlanTable::new();
        let mut failed = PlanSet::new();
        for event in candidates
            .iter_mut()
            .filter(|event| same_target(&request, event))
        {
            let run = event.replay(
                &verified,
                &identity,
                &session,
                &mut world,
                &mut self.labels,
                &mut failed,
            );
            event.record(run);
        }

        let evaluator = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        let mut observed = crate::runtime::Observations::default();
        let mut fields = PlanTable::new();
        let owner = row
            .as_ref()
            .and_then(|row| world.rows.keys().find(|key| key.id == row.id));
        // A deadline may pass between the last paint and this gesture.
        if row.as_ref().is_some_and(|row| {
            self.snapshots[&id]
                .deadlines
                .iter()
                .any(|(key, end)| *key == row.id && (*end <= 0 || *end as u64 <= policy.time))
        }) {
            return Err(Refusal::Refused);
        }
        for (&field, argument) in &binding.arguments {
            let value = match argument {
                EventArgument::Column { field } => prediction::captured(
                    &Binding::Column { field: *field },
                    row.as_ref(),
                    &evaluator,
                    &mut self.labels,
                    &mut observed,
                )?,
                EventArgument::Constant { value } => evaluator.constant(*value, &self.labels)?,
                EventArgument::Handle { name } => {
                    let reference = gesture.handles.get(name).ok_or(Refusal::Refused)?;
                    let mounted = row.as_ref().ok_or(Refusal::Refused)?;
                    let value = Value::Reference(reference.clone());
                    if matches!(reference,crate::Reference::Row(key) if Some(key)==owner) {
                        Datum::new(value, mounted.record.label.clone())
                    } else {
                        mounted
                            .fields()?
                            .values()
                            .find(|field| *field.value == value)
                            .ok_or(Refusal::Refused)?
                            .clone()
                    }
                }
                EventArgument::Payload { name } => {
                    let value = gesture.payload.get(name).ok_or(Refusal::Refused)?;
                    let datum = crate::eval::constant_datum(value, &self.labels.public());
                    // A single-field record carries the scalar from a component event.
                    let plan = verified.executable();
                    if let TypeDef::Row { fields } =
                        &plan.types[binding.argument_row_type.0 as usize]
                        && let Some(input) = fields.get(&field)
                        && let TypeDef::Record { fields } = &plan.types[input.ty.0 as usize]
                        && fields.len() == 1
                    {
                        Datum::new(
                            Value::Record(PlanTable::from([(
                                *fields.keys().next().unwrap(),
                                datum,
                            )])),
                            self.labels.public(),
                        )
                    } else {
                        datum
                    }
                }
                EventArgument::Compute { function } => {
                    let args = if verified.executable().functions[function.0 as usize]
                        .body
                        .parameters
                        .is_empty()
                    {
                        Vec::new()
                    } else {
                        vec![row.as_ref().ok_or(Refusal::Missing)?.record.clone()]
                    };
                    let run = evaluator.function(*function, args, &mut self.labels, BUDGET)?;
                    crate::cfc::event_admitted(&run, session.clearance(), &mut self.labels)?;
                    observed.rows.extend(run.observations.rows);
                    observed.fields.extend(run.observations.fields);
                    observed.scans.extend(run.observations.scans);
                    run.result.map_err(|_| Refusal::Refused)?
                }
            };
            fields.insert(field.0, value);
        }
        let target = prediction::resolve(
            &binding.target,
            row.as_ref(),
            &evaluator,
            &mut self.labels,
            &mut observed,
        )?;
        let mut args = vec![Datum::new(
            Value::Record(fields.clone()),
            self.labels.public(),
        )];
        crate::eval::types::check(verified.executable(), binding.argument_row_type, &args[0])
            .map_err(|_| Refusal::Refused)?;
        let ordinal = self.last_event.checked_add(1).ok_or(Refusal::Limit)?;
        let mut event_id = browser.id.clone();
        event_id.extend_from_slice(&ordinal.to_le_bytes());
        // The owning-row identifier must also fit the event, site and ordinal.
        if event_id.len() + 4 + 32 + 8 > 4096 {
            return Err(Refusal::Limit);
        }
        let mut session_fields = binding.session_reads.clone();
        let mut edits = vec![];
        let mut handler = None;
        let mut verb = None;
        if let Target::Handler(id, captures) = &target {
            let def = &verified.executable().handlers[id];
            session_fields.extend(session_reads(verified.executable(), def, &policy));
            verb = def.exported_verb;
            args.extend_from_slice(captures);
            evaluator
                .check_arguments(def.function, &args)
                .map_err(|_| Refusal::Refused)?;
            let effects = &def.effects;
            let writes_session = effects
                .creates
                .iter()
                .chain(&effects.removes)
                .chain(effects.writes.iter().map(|f| &f.relation))
                .any(|id| verified.executable().relations[id].scope == Scope::PerSession);
            if binding.prediction != Prediction::ConfirmedOnly
                || !session_fields.is_empty()
                || session_local
                || writes_session
            {
                let run = if session_local {
                    evaluator.run_handler(*id, args.clone(), ordinal, &mut self.labels, BUDGET)?
                } else {
                    evaluator.predict_handler(
                        *id,
                        args.clone(),
                        ordinal,
                        &mut self.labels,
                        BUDGET,
                    )?
                };
                handler = Some(*id);
                observed.rows.extend(run.observations.rows);
                observed.fields.extend(run.observations.fields);
                observed.scans.extend(run.observations.scans);
                observed.allocations = run.observations.allocations;
                edits = run.changes;
            }
        }
        let mut session_values = PlanTable::new();
        for ((row, field), value) in &observed.fields {
            if session_fields.contains(&FieldUse {
                relation: row.relation,
                field: *field,
            }) {
                session_values.insert((row.clone(), *field), value.clone());
            }
        }
        let (dependencies, causes) = prediction::dependencies(
            &candidates,
            &request,
            &observed,
            row.as_ref().map(|row| row.id),
            &args,
            &target,
        );
        let event = if session_local {
            if !edits
                .iter()
                .all(|entry| prediction::local(&verified, entry))
            {
                return Err(Refusal::Refused);
            }
            let inputs = views::session_fields(
                verified.executable(),
                &policy,
                self.snapshots
                    .values()
                    .filter(|s| {
                        s.request.plan == plan
                            && s.request.space == request.space
                            && s.request.instance == request.instance
                    })
                    .filter(|s| !s.views.is_empty())
                    .flat_map(|s| {
                        views::controllers(
                            verified.executable(),
                            s.request.view,
                            s.views.keys().map(|key| key.0),
                        )
                    }),
            );
            let mut values = PlanTable::new();
            for entry in &edits {
                let RowChange::Set(key, field, value) = &entry.change else {
                    continue;
                };
                let input = FieldUse {
                    relation: key.relation,
                    field: *field,
                };
                if inputs.contains(&input)
                    && !views::guarded_editor(&evaluator, &policy, &input, &mut self.labels)
                {
                    values.insert((key.clone(), *field), value.clone());
                }
            }
            let refresh = (!values.is_empty()).then(|| Event {
                subscription: id,
                id: event_id,
                space: request.space.clone(),
                instance: request.instance.clone(),
                verb: views::REFRESH,
                target: None,
                created_at: now_ms,
                owning_row: None,
                arguments: Default::default(),
                dependencies: vec![],
                causes: Default::default(),
                session_values: values,
            });
            self.session_local.push(SessionOverlay {
                space: request.space,
                instance: request.instance,
                plan,
                edits,
            });
            refresh
        } else {
            let routed = if matches!(binding.target, EventBindingTarget::Handler { .. }) {
                if verb.is_none() {
                    return Err(Refusal::Refused);
                }
                None
            } else {
                Some(target)
            };
            self.pending.push(Pending {
                id: event_id.clone(),
                subscription: id,
                space: request.space.clone(),
                instance: request.instance.clone(),
                plan,
                ordinal,
                time: session.event_time(),
                handler,
                args,
                template,
                holes: match &binding.prediction {
                    Prediction::Predict { holes } => holes.clone(),
                    _ => Default::default(),
                },
                allocations: observed.allocations,
                edits,
                dependencies: dependencies.clone(),
                causes: causes.clone(),
            });
            Some(Event {
                subscription: id,
                id: event_id,
                space: request.space,
                // The server addresses installed libraries by hash. Pending
                // state keeps the mount identity for replay and settlement.
                instance: if child.is_some() {
                    plan.0.to_vec()
                } else {
                    request.instance
                },
                verb: verb.unwrap_or(VerbId(u32::MAX)),
                target: routed,
                created_at: now_ms,
                owning_row: row.map(|r| *r.id.as_bytes()),
                arguments: fields,
                dependencies,
                causes,
                session_values,
            })
        };
        let mut subscriptions = self.subscriptions.clone();
        let mut trees = self.trees.clone();
        let mut render = BrowserBatch {
            roots: self.staged.clone(),
            ..Default::default()
        };
        let result = self
            .refresh(&mut subscriptions, &mut trees, &mut render, now_ms)
            .and_then(|()| {
                publish(Submission {
                    render: render.roots,
                    children: render.children,
                    event,
                })
            });
        if result.is_ok() {
            self.subscriptions = subscriptions;
            self.trees = trees;
            self.last_event = ordinal;
            if session_local {
                let overlay = self.session_local.pop().expect("published overlay");
                self.finalize(overlay);
            }
            self.staged = RenderBatch::default();
        } else if session_local {
            self.session_local.pop();
        } else {
            self.pending.pop();
        }
        result
    }

    /// Earliest future deadline in the current subscription images, in seconds.
    pub fn next_deadline(&self, now_ms: f64) -> Option<i64> {
        let now = seconds(now_ms).ok()?;
        self.snapshots
            .values()
            .filter_map(|snapshot| {
                let time = now.max(i64::try_from(snapshot.policy.time).ok()?);
                snapshot
                    .deadlines
                    .iter()
                    .map(|(_, end)| *end)
                    .filter(|end| *end > time)
                    .min()
            })
            .min()
    }

    /// Cancellations to stop retransmitting before the next paint.
    pub fn cancellations(&self) -> impl Iterator<Item = &[u8]> {
        self.staged.changes.iter().filter_map(|c| match c {
            Change::Refused { event: Some(id) } => Some(id.as_slice()),
            _ => None,
        })
    }

    /// Standalone renderers cannot apply slot commands. Refuse without
    /// advancing so a composed client can publish the complete frame.
    pub fn tick(&mut self, now_ms: f64) -> Result<RenderBatch, Refusal> {
        self.tick_with(now_ms, |batch| {
            if !batch.children.is_empty() {
                return Err(Refusal::Missing);
            }
            Ok(batch.roots)
        })
    }

    /// Releases root and child commands under the same display clearance.
    pub fn tick_composed(&mut self, now_ms: f64) -> Result<BrowserBatch, Refusal> {
        self.tick_with(now_ms, Ok)
    }

    /// Publishes the frame's commands before advancing the rendered state.
    pub fn tick_with<R>(
        &mut self,
        now_ms: f64,
        publish: impl FnOnce(BrowserBatch) -> Result<R, Refusal>,
    ) -> Result<R, Refusal> {
        seconds(now_ms)?;
        let mut subscriptions = self.subscriptions.clone();
        let mut trees = self.trees.clone();
        let mut batch = BrowserBatch {
            roots: self.staged.clone(),
            ..Default::default()
        };
        self.refresh(&mut subscriptions, &mut trees, &mut batch, now_ms)?;
        let result = publish(batch)?;
        self.trees = trees;
        self.subscriptions = subscriptions;
        self.staged = RenderBatch::default();
        Ok(result)
    }

    /// Drops one subscription and releases its mounts.
    pub fn unsubscribe(&mut self, id: u32) -> RenderBatch {
        self.remove_subscription(id)
    }

    fn remove_subscription(&mut self, id: u32) -> RenderBatch {
        self.trees.remove(id);
        self.snapshots.remove(&id);
        let mut retired = PlanSet::new();
        self.pending.retain(|event| {
            if event.subscription == id || event.dependencies.iter().any(|id| retired.contains(id))
            {
                retired.insert(event.id.clone());
                false
            } else {
                true
            }
        });
        let mut batch = std::mem::take(&mut self.staged);
        batch.append(self.subscriptions.unsubscribe(id));
        batch
    }

    /// Ends the authenticated session and unmounts every subscription.
    pub fn unsubscribe_session(&mut self, id: &[u8]) -> Result<RenderBatch, Refusal> {
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.id != id)
        {
            return Err(Refusal::Refused);
        }
        let mut batch = RenderBatch::default();
        for sub in std::mem::take(&mut self.snapshots).into_keys() {
            batch.append(self.subscriptions.unsubscribe(sub));
        }
        *self = Self::default();
        Ok(batch)
    }

    fn require_sequence(&self, sequence: u64) -> Result<(), Refusal> {
        if self.last_sequence.checked_add(1) == Some(sequence) {
            Ok(())
        } else {
            Err(Refusal::InvalidInput)
        }
    }

    // Policy and grant positions are scoped to each space. The contiguous
    // delivery number invalidates dictionary decisions across all spaces.
    fn delivery_policy(&mut self, id: u32) -> Result<BrowserPolicy, Refusal> {
        let snapshot = self.snapshots.get(&id).ok_or(Refusal::Missing)?;
        let mut policy = snapshot.policy.clone();
        let high = self.watermarks[&snapshot.request.space];
        if high.grants > policy.position.grants || high.policy > policy.position.policy {
            return Err(Refusal::Refused);
        }
        policy.position = MemoPosition {
            policy: self.last_sequence,
            grants: self.last_sequence,
        };
        self.labels
            .advance_positions(policy.position)
            .map_err(|_| Refusal::Refused)?;
        Ok(policy)
    }

    fn world(
        &mut self,
        request: &BrowserSubscription,
        policy: &BrowserPolicy,
    ) -> Result<World, Refusal> {
        let plan = self.plans[&request.plan].verified();
        let snapshot = self.snapshots.get(&request.id).ok_or(Refusal::Missing)?;
        let mut world = image::materialize(
            policy,
            plan.executable(),
            snapshot.confirmed.rows(Vec::new()),
            &mut self.labels,
            &self.classes,
        )?;
        for local in &self.session_local {
            if local.space == request.space
                && local.instance == request.instance
                && local.plan == request.plan
            {
                apply(
                    &mut world,
                    &local.edits,
                    &snapshot.policy.partition.to_le_bytes(),
                );
            }
        }
        Ok(world)
    }

    // A finalized session owns current row state, independent of pending capacity.
    fn finalize(&mut self, mut overlay: SessionOverlay) {
        if overlay.edits.is_empty() {
            return;
        }
        let current = self.session_local.iter_mut().find(|state| {
            state.space == overlay.space
                && state.instance == overlay.instance
                && state.plan == overlay.plan
        });
        let Some(current) = current else {
            self.session_local.push(overlay);
            return;
        };
        for edit in overlay.edits.drain(..) {
            match &edit.change {
                RowChange::Set(key, field, _) => {
                    current.edits.retain(
                        |old| !matches!(&old.change, RowChange::Set(k,f,_) if k==key && f==field),
                    );
                }
                RowChange::Create(key, _) | RowChange::Remove(key) => {
                    current.edits.retain(|old| match &old.change {
                        RowChange::Set(k, ..) | RowChange::Create(k, _) | RowChange::Remove(k) => {
                            k != key
                        }
                        _ => unreachable!("session row edits"),
                    });
                }
                _ => unreachable!("session row edits"),
            }
            current.edits.push(edit);
        }
    }

    // A second frame can settle a gesture before the host requests a paint.
    fn rebase(&mut self) {
        let Some(browser) = self.session.clone() else {
            return;
        };
        let identity = prediction_identity(&browser);
        let mut pending = std::mem::take(&mut self.pending);
        let mut owners = PlanSet::new();
        for event in &pending {
            owners.insert(event.subscription);
        }
        for id in owners {
            let request = self.snapshots[&id].request.clone();
            let installed = self.plans[&request.plan].clone();
            let state = self.delivery_policy(id).and_then(|policy| {
                let (session, _) = policy.session(&browser, 0, &self.labels)?;
                let world = self.world(&request, &policy)?;
                Ok((session, world))
            });
            if let Ok((session, mut world)) = state {
                let mut failed = PlanSet::new();
                for event in pending
                    .iter_mut()
                    .filter(|event| same_target(&request, event))
                {
                    let run = event.replay(
                        &installed.verified(),
                        &identity,
                        &session,
                        &mut world,
                        &mut self.labels,
                        &mut failed,
                    );
                    if event.subscription == id {
                        event.record(run);
                    }
                }
            } else {
                for event in pending.iter_mut().filter(|event| event.subscription == id) {
                    event.record(None);
                }
            }
        }
        self.pending = pending;
    }

    fn refresh(
        &mut self,
        subscriptions: &mut SubscriptionManager,
        trees: &mut slots::Trees,
        batch: &mut BrowserBatch,
        now_ms: f64,
    ) -> Result<(), Refusal> {
        let Some(browser) = self.session.clone() else {
            return Ok(());
        };
        let identity = prediction_identity(&browser);
        let now = seconds(now_ms)?;

        let requests: Vec<_> = self
            .snapshots
            .values()
            .map(|snapshot| snapshot.request.clone())
            .collect();
        let bindings = PlanTable::new();
        let authority = PlanTable::new();
        for request in requests {
            let policy = self.delivery_policy(request.id);
            let stale = matches!(policy, Err(Refusal::Refused));
            let mut policy = if stale {
                self.snapshots[&request.id].policy.clone()
            } else {
                policy?
            };
            policy.time = policy.time.max(now as u64);
            let (session, display) = policy.session(&browser, now, &self.labels)?;
            let installed = self.plans[&request.plan].clone();
            let verified = installed.verified();

            let public = self.labels.public();
            let sub = Subscription {
                space: request.space.clone(),
                instance: request.instance.clone(),
                plan: request.plan,
                view: request.view,
                session: session.clone(),
                display,
                parameters: request
                    .params
                    .iter()
                    .map(|value| crate::eval::constant_datum(value, &public))
                    .collect(),
                window: request.window.clone(),
            };
            if stale {
                trees.remove(request.id);
                batch
                    .roots
                    .append(subscriptions.browser_scene(request.id, sub, None)?);
                continue;
            }
            let mut world = self.world(&request, &policy)?;
            let views = &self.snapshots[&request.id].views;
            let mut delivered = views::restore(verified.executable(), views, &mut self.labels)?;
            views::overlay(
                &Evaluator::new(
                    &verified, &world, &session, &identity, &bindings, &authority,
                ),
                &policy,
                &mut delivered,
                &mut self.labels,
            )?;
            let mut sub = sub;
            if views.contains_key(&(request.view, 0)) {
                sub.window = ViewWindow::default();
            }
            let support = &self.snapshots[&request.id].support;
            let compose = |world: &World,
                           labels: &mut LabelDictionary,
                           counters: &mut EvalCounters| {
                let mut visible;
                let world = if support.is_empty() {
                    world
                } else {
                    visible = world.clone();
                    visible.rows.retain(|key, _| !support.contains(&key.id));
                    &visible
                };
                let mut evaluator =
                    Evaluator::new(&verified, world, &session, &identity, &bindings, &authority);
                evaluator.delivered = Some(&delivered);
                crate::subs::compose(&evaluator, &sub, labels, counters, BUDGET).ok()
            };
            let mut scene = compose(&world, &mut self.labels, &mut self.counters);
            if scene.is_some()
                && (!verified.executable().sub_plans.is_empty()
                    || !verified.executable().interface.requires.is_empty()
                    || !verified.executable().interface.provides.is_empty())
            {
                world.rows.retain(|key, _| !support.contains(&key.id));
                let mut evaluator = Evaluator::new(
                    &verified, &world, &session, &identity, &bindings, &authority,
                );
                evaluator.delivered = Some(&delivered);
                let mut roots = subscriptions.browser_scene(request.id, sub.clone(), scene)?;
                let mut labels = std::mem::take(&mut self.labels);
                let mut counters = std::mem::take(&mut self.counters);
                let result =
                    slots::Library::new(self, &mut labels, &policy, &sub, &evaluator, views)
                        .and_then(|library| {
                            trees.refresh(
                                slots::Paint {
                                    id: request.id,
                                    sub: &sub,
                                    evaluator: &evaluator,
                                    library,
                                    labels: &mut labels,
                                    counters: &mut counters,
                                },
                                &mut roots,
                                &mut batch.children,
                            )
                        });
                self.labels = labels;
                self.counters = counters;
                result?;
                batch.roots.append(roots);
                continue;
            }
            trees.remove(request.id);
            let mut failed = PlanSet::new();
            for event in self.pending.iter().filter(|p| same_target(&request, p)) {
                if event
                    .replay(
                        &verified,
                        &identity,
                        &session,
                        &mut world,
                        &mut self.labels,
                        &mut failed,
                    )
                    .is_none()
                {
                    continue;
                }
                if !event.holes.is_empty()
                    && let (Some(current), Some(next)) = (
                        &mut scene,
                        compose(&world, &mut self.labels, &mut self.counters),
                    )
                {
                    current.predict(&next, event.template, &event.holes);
                }
            }
            batch
                .roots
                .append(subscriptions.browser_scene(request.id, sub, scene)?);
        }
        Ok(())
    }
}

fn advance(marks: &mut PlanMap<Vec<u8>, MemoPosition>, snapshot: &Snapshot) {
    let mark = marks.entry(snapshot.request.space.clone()).or_default();
    let position = snapshot.policy.position;
    mark.policy = mark.policy.max(position.policy);
    mark.grants = mark.grants.max(position.grants);
}

fn install_plans(
    plans: &mut PlanMap<PlanHash, Rc<InstalledPlan>>,
    incoming: Vec<PlanBytes>,
) -> Result<(), Refusal> {
    let mut missing = PlanMap::new();
    for entry in incoming {
        if !plans.contains_key(&entry.hash) && missing.insert(entry.hash, entry.bytes).is_some() {
            return Err(Refusal::InvalidInput);
        }
    }
    let mut incoming = missing;
    if plans.len() + incoming.len() > MAX_PLANS {
        return Err(Refusal::Limit);
    }
    while !incoming.is_empty() {
        let mut admitted = Vec::new();
        let imports: Vec<_> = plans.values().map(Rc::as_ref).collect();
        for (&hash, bytes) in &incoming {
            if let Ok(plan) = InstalledPlan::install_with_imports(bytes, hash, &imports) {
                admitted.push((hash, Rc::new(plan)));
            }
        }
        if admitted.is_empty() {
            return Err(Refusal::InvalidInput);
        }
        for (hash, plan) in admitted {
            incoming.remove(&hash);
            plans.insert(hash, plan);
        }
    }
    Ok(())
}

fn seconds(now_ms: f64) -> Result<i64, Refusal> {
    if !now_ms.is_finite() || now_ms.is_sign_negative() || now_ms / 1000.0 >= i64::MAX as f64 {
        return Err(Refusal::InvalidInput);
    }
    Ok((now_ms / 1000.0) as i64)
}

/// Resolves session fields read directly or through a bound state parameter.
pub fn session_reads(
    plan: &ExecutablePlan,
    handler: &HandlerDef,
    policy: &BrowserPolicy,
) -> PlanKeys<FieldUse> {
    let reads = &handler.effects.reads;
    let mut fields = reads.fields.clone();
    for (param, input) in &handler.state {
        if let Some(field) = policy.inputs.get(input)
            && reads
                .through_parameters
                .get(param)
                .is_some_and(|columns| columns.contains(&field.field))
        {
            fields.insert(field.clone());
        }
    }
    fields.retain(|field| plan.relations[&field.relation].scope == Scope::PerSession);
    fields
}

impl BrowserPolicy {
    fn succeeds(&self, old: &Self) -> bool {
        self.partition == old.partition
            && self.position.policy >= old.position.policy
            && self.position.grants >= old.position.grants
            && self.time >= old.time
    }

    pub fn session(
        &self,
        browser: &BrowserSession,
        time: i64,
        labels: &LabelDictionary,
    ) -> Result<(Session, Clearance), Refusal> {
        let now = self
            .time
            .max(time.try_into().map_err(|_| Refusal::InvalidInput)?);
        let mut evidence = self.access.clone();
        let user = Atom::User(browser.principal.clone());
        let display = Atom::DisplayableToUser(browser.principal.clone());
        evidence.facts.extend([user.clone(), display.clone()]);
        evidence.display.extend([user, display]);
        let (clearance, display) = evidence.clearances(now, self.position);
        Ok((
            Session::authenticated(
                Text::from(browser.principal.as_str()),
                labels.public(),
                clearance,
                self.partition.to_le_bytes().to_vec(),
                browser.id.clone(),
                now.try_into().map_err(|_| Refusal::InvalidInput)?,
            ),
            display,
        ))
    }
}

fn prediction_identity(browser: &BrowserSession) -> SpaceIdentity {
    let mut key = [0; 32];
    for (index, byte) in browser.id.iter().enumerate() {
        key[index % 32] ^= byte;
    }
    SpaceIdentity::new(&key)
}

fn same_target(request: &BrowserSubscription, event: &Pending) -> bool {
    request.space == event.space && request.instance == event.instance && request.plan == event.plan
}

use crate::runtime::apply_rows as apply;

fn rewrite_reference(
    value: &mut Datum,
    old: commonfabric_core_ir::identity::Id,
    new: commonfabric_core_ir::identity::Id,
) {
    let mut payload = (*value.value).clone();
    match &mut payload {
        Value::Reference(crate::Reference::Handle(id)) if *id == old => *id = new,
        Value::Reference(crate::Reference::Row(row) | crate::Reference::Field { row, .. })
            if row.id == old =>
        {
            row.id = new
        }
        Value::Record(fields) => fields
            .values_mut()
            .for_each(|field| rewrite_reference(field, old, new)),
        Value::Object(fields) => fields
            .iter_mut()
            .for_each(|(_, field)| rewrite_reference(field, old, new)),
        Value::Array(values) | Value::Set(values) => values
            .iter_mut()
            .for_each(|v| rewrite_reference(v, old, new)),
        Value::Some(value) | Value::Union { payload: value, .. } => {
            rewrite_reference(value, old, new)
        }
        Value::Reference(crate::Reference::Pattern { bindings, .. }) => bindings
            .values_mut()
            .for_each(|v| rewrite_reference(v, old, new)),
        Value::Map(entries) => entries.iter_mut().for_each(|(key, value)| {
            rewrite_reference(key, old, new);
            rewrite_reference(value, old, new);
        }),
        _ => return,
    }
    *value = Datum::new(payload, value.label.clone());
}
