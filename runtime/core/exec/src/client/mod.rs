//! One authenticated browser session's confirmed and optimistic state.

use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
use commonfabric_core_kernel::{
    Atom, Clearance, LabelDictionary, MemoPosition, TimedLabel, make_principal,
};
use commonfabric_core_reference::plan_exec::{Change as RowChange, Staged};

use crate::{
    Datum, InstalledPlan, Refusal, Value, World,
    cfc::Session,
    eval::{EvalCounters, Evaluator},
    render::{self, Change, InstanceRef, RenderBatch},
    subs::{Subscription, SubscriptionManager, ViewWindow},
};

mod image;
pub use image::{ConfirmedRow, RowEdit};

const BUDGET: u64 = 1_048_576;
const MAX_PLANS: usize = 32;
const MAX_PENDING: usize = 1024;
const MAX_SUBSCRIPTIONS: usize = 256;
const MAX_ROWS: usize = 65_536;

/// A canonical plan and its claimed digest from the server.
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
pub struct First {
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
    pub provisional: [u8; 32],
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
    pub handles: BTreeMap<Text, Literal>,
    pub payload: BTreeMap<Text, Literal>,
}

/// A durable event to be sent by the host under the authenticated session.
pub struct Event {
    pub subscription: u32,
    pub id: Vec<u8>,
    pub space: Vec<u8>,
    pub instance: Vec<u8>,
    pub verb: VerbId,
    pub created_at: f64,
    pub owning_row: Option<[u8; 32]>,
    pub arguments: BTreeMap<u32, Datum>,
    pub dependencies: Vec<Vec<u8>>,
}

/// The immediate effect of entering one gesture.
#[derive(Default)]
pub struct Submission {
    pub render: RenderBatch,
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
    request: BrowserSubscription,
    confirmed: image::Confirmed,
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
    time: f64,
    handler: HandlerId,
    args: Vec<Datum>,
    predictions: bool,
    dependencies: Vec<Vec<u8>>,
}

/// The same browser execution path is available to native hosts and WebAssembly.
#[derive(Default)]
pub struct BrowserCore {
    labels: LabelDictionary,
    classes: BTreeMap<u32, TimedLabel>,
    plans: BTreeMap<PlanHash, Rc<InstalledPlan>>,
    snapshots: BTreeMap<u32, Snapshot>,
    subscriptions: SubscriptionManager,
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
        if id == 0 || self.classes.len() >= MAX_ROWS {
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
        if first.sequence <= self.last_sequence {
            return Ok(());
        }
        self.with_labels(classes, |core| core.first(first))
    }

    /// Applies a frame and its label dictionary entries as one delivery.
    pub fn frame_with_labels(
        &mut self,
        frame: Frame,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
    ) -> Result<(), Refusal> {
        if frame.sequence <= self.last_sequence {
            return Ok(());
        }
        self.with_labels(classes, |core| core.frame(frame))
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
        if first.sequence <= self.last_sequence {
            return Ok(());
        }
        if self
            .session
            .as_ref()
            .is_some_and(|current| current != &first.session)
        {
            return Err(Refusal::Refused);
        }
        let mut plans = self.plans.clone();
        install_plans(&mut plans, first.plans)?;
        let request = first.subscription;
        if self.snapshots.len() >= MAX_SUBSCRIPTIONS && !self.snapshots.contains_key(&request.id) {
            return Err(Refusal::Limit);
        }
        let plan = plans.get(&request.plan).ok_or(Refusal::Missing)?.verified();
        if !plan.executable().views.contains_key(&request.view) || first.rows.len() > MAX_ROWS {
            return Err(Refusal::InvalidInput);
        }
        image::materialize(
            plan.executable(),
            first.rows.iter().cloned(),
            &self.labels,
            &self.classes,
        )?;
        let confirmed = image::Confirmed::new(plan.executable(), first.rows)?;
        let id = request.id;
        let snapshot = Snapshot {
            request,
            confirmed,
            space_position: first.space_position,
            user_position: first.user_position,
        };
        let replaced = self.snapshots.insert(id, snapshot);
        if replaced.is_some() {
            let batch = self.subscriptions.unsubscribe(id);
            self.staged.append(batch);
        }
        self.session = Some(first.session);
        self.plans = plans;
        self.last_sequence = first.sequence;
        Ok(())
    }

    /// Applies a frame atomically and replays remaining pending events.
    pub fn frame(&mut self, frame: Frame) -> Result<(), Refusal> {
        if frame.sequence <= self.last_sequence {
            return Ok(());
        }
        self.require_sequence(frame.sequence)?;
        let mut plans = self.plans.clone();
        install_plans(&mut plans, frame.plans)?;
        let mut replacement = BTreeMap::new();
        for delta in frame.deltas {
            let Some(snapshot) = self.snapshots.get(&delta.subscription) else {
                continue;
            };
            if delta.space_position < snapshot.space_position
                || delta.user_position < snapshot.user_position
                || replacement.contains_key(&delta.subscription)
            {
                return Err(Refusal::InvalidInput);
            }
            let plan = plans[&snapshot.request.plan].verified();
            let rows = snapshot.confirmed.rows(delta.edits.clone());
            if rows.len() > MAX_ROWS {
                return Err(Refusal::Limit);
            }
            image::materialize(plan.executable(), rows, &self.labels, &self.classes)?;
            replacement.insert(delta.subscription, delta);
        }
        let mut rejected = BTreeSet::new();
        let mut completed = BTreeSet::new();
        let mut rekeys = Vec::new();
        let mut seen = BTreeSet::new();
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
                    for allocation in settlement.allocations {
                        let old = image::parse_id(&allocation.provisional);
                        let new = image::parse_id(&allocation.confirmed);
                        if old != new {
                            rekeys.push((event.subscription, old, new));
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
            {
                rejected.insert(entry.id);
            } else if !completed.contains(&entry.id) {
                entry.dependencies.retain(|id| !completed.contains(id));
                for &(subscription, old, new) in &rekeys {
                    if entry.subscription == subscription {
                        for arg in &mut entry.args {
                            rewrite_reference(arg, old, new);
                        }
                    }
                }
                pending.push(entry);
            }
        }
        let mut staged = Vec::new();
        for delta in replacement.into_values() {
            let snapshot = self
                .snapshots
                .get_mut(&delta.subscription)
                .expect("validated subscription");
            if let Err(error) = snapshot.confirmed.stage(delta.edits) {
                for (id, _, _) in staged {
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
                delta.space_position,
                delta.user_position,
            ));
        }
        for (id, space_position, user_position) in staged {
            let snapshot = self.snapshots.get_mut(&id).expect("staged subscription");
            snapshot.confirmed.finish(true);
            snapshot.space_position = space_position;
            snapshot.user_position = user_position;
        }
        self.pending = pending;
        self.plans = plans;
        for (subscription, old, new) in rekeys {
            self.staged
                .append(self.subscriptions.rekey(subscription, old, new));
        }
        self.staged.changes.extend(
            rejected
                .into_iter()
                .map(|event| Change::Refused { event: Some(event) }),
        );
        self.last_sequence = frame.sequence;
        Ok(())
    }

    /// Stages the subscription's uniform refusal or acknowledges a retry notice.
    pub fn refusal(&mut self, sequence: u64, sub: u32, busy: bool) -> Result<(), Refusal> {
        if sequence <= self.last_sequence {
            return Ok(());
        }
        if !busy {
            let batch = self.remove_subscription(sub);
            self.staged.append(batch);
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
        if sequence <= self.last_sequence {
            return Ok(());
        }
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
            }
        }
        self.last_sequence = sequence;
        Ok(())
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
        let (id, mount) = self
            .subscriptions
            .mounted(&gesture.instance)
            .ok_or(Refusal::Missing)?;
        let (plan, template, row) = (mount.plan, mount.template, mount.row.clone());
        let browser = self.session.clone().ok_or(Refusal::Missing)?;
        let request = self.snapshots[&id].request.clone();
        let installed = self.plans[&plan].clone();
        let verified = installed.verified();
        let definition = &verified.executable().templates[&template];
        let (event_type, binding) =
            render::event_binding(&definition.root, &mut (gesture.binding as usize))
                .ok_or(Refusal::Missing)?;
        if event_type != &gesture.event_type {
            return Err(Refusal::InvalidInput);
        }
        let EventBindingTarget::Handler { handler } = binding.target else {
            return Err(Refusal::Refused);
        };
        let handler_def = &verified.executable().handlers[&handler];
        let session_local = binding.prediction == Prediction::SessionLocal;
        if self.pending.len() >= MAX_PENDING || self.session_local.len() >= MAX_PENDING {
            return Err(Refusal::Limit);
        }
        let identity = prediction_identity(&browser);
        let session = session(&browser, time, &self.labels);
        let candidates = self.pending.clone();
        let mut world = self.world(&request)?;
        let authority = BTreeMap::new();
        let bindings = BTreeMap::new();
        self.replay(&request, &verified, &identity, &candidates, &mut world);

        let evaluator = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        let mut fields = BTreeMap::new();
        for (&field, argument) in &binding.arguments {
            let value = match argument {
                EventArgument::Column { field } => {
                    row.as_ref().ok_or(Refusal::Missing)?.field(*field)?.clone()
                }
                EventArgument::Constant { value } => evaluator.constant(*value, &self.labels)?,
                EventArgument::Handle { name } | EventArgument::Payload { name } => {
                    let values = if matches!(argument, EventArgument::Handle { .. }) {
                        &gesture.handles
                    } else {
                        &gesture.payload
                    };
                    let value = values.get(name).ok_or(Refusal::InvalidInput)?;
                    crate::eval::constant_datum(value, &self.labels.public())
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
                    run.result.map_err(|_| Refusal::Refused)?
                }
            };
            fields.insert(field.0, value);
        }
        if !handler_def.state.is_empty() || !binding.session_reads.is_empty() {
            return Err(Refusal::Refused);
        }
        let args = vec![Datum::new(
            Value::Record(fields.clone()),
            self.labels.public(),
        )];
        evaluator.check_arguments(handler_def.function, &args)?;
        let ordinal = self.last_event.checked_add(1).ok_or(Refusal::Limit)?;
        let mut event_id = browser.id.clone();
        event_id.extend_from_slice(&ordinal.to_le_bytes());
        if event_id.len() > 4096 {
            return Err(Refusal::Limit);
        }
        let dependencies = self
            .pending
            .iter()
            .filter(|pending| same_target(&request, pending))
            .map(|pending| pending.id.clone())
            .collect::<Vec<_>>();
        let predicted = binding.prediction != Prediction::ConfirmedOnly;
        let pending = Pending {
            id: event_id.clone(),
            subscription: id,
            space: request.space.clone(),
            instance: request.instance.clone(),
            plan,
            ordinal,
            time: now_ms,
            handler,
            args,
            predictions: predicted,
            dependencies: dependencies.clone(),
        };
        let event = if session_local {
            let changes = evaluator.handler(
                handler,
                pending.args.clone(),
                ordinal,
                &mut self.labels,
                BUDGET,
            )?;
            if !session_only(verified.executable(), &changes) {
                return Err(Refusal::Refused);
            }
            self.session_local.push(SessionOverlay {
                space: request.space.clone(),
                instance: request.instance.clone(),
                plan,
                edits: changes,
            });
            None
        } else {
            let verb = handler_def.exported_verb.ok_or(Refusal::Refused)?;
            self.pending.push(pending);
            Some(Event {
                subscription: id,
                id: event_id,
                space: request.space,
                instance: request.instance,
                verb,
                created_at: now_ms,
                owning_row: row.map(|r| *r.id.as_bytes()),
                arguments: fields,
                dependencies,
            })
        };
        let mut subscriptions = self.subscriptions.clone();
        let mut immediate = RenderBatch::default();
        let result = self
            .refresh(&mut subscriptions, &mut immediate, now_ms)
            .and_then(|()| {
                let mut render = self.staged.clone();
                render.append(immediate);
                publish(Submission { render, event })
            });
        if result.is_ok() {
            self.subscriptions = subscriptions;
            self.last_event = ordinal;
            self.staged = RenderBatch::default();
        } else if session_local {
            self.session_local.pop();
        } else {
            self.pending.pop();
        }
        result
    }

    /// Releases accumulated changes and checks current display clearance again.
    pub fn tick(&mut self, now_ms: f64) -> Result<RenderBatch, Refusal> {
        self.tick_with(now_ms, Ok)
    }

    /// Publishes the frame's commands before advancing the rendered state.
    pub fn tick_with<R>(
        &mut self,
        now_ms: f64,
        publish: impl FnOnce(RenderBatch) -> Result<R, Refusal>,
    ) -> Result<R, Refusal> {
        seconds(now_ms)?;
        let mut subscriptions = self.subscriptions.clone();
        let mut batch = self.staged.clone();
        self.refresh(&mut subscriptions, &mut batch, now_ms)?;
        let result = publish(batch)?;
        self.subscriptions = subscriptions;
        self.staged = RenderBatch::default();
        Ok(result)
    }

    /// Drops one subscription and releases its mounts.
    pub fn unsubscribe(&mut self, id: u32) -> RenderBatch {
        self.remove_subscription(id)
    }

    fn remove_subscription(&mut self, id: u32) -> RenderBatch {
        self.snapshots.remove(&id);
        self.subscriptions.unsubscribe(id)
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

    fn world(&self, request: &BrowserSubscription) -> Result<World, Refusal> {
        let plan = self.plans[&request.plan].verified();
        let snapshot = self.snapshots.get(&request.id).ok_or(Refusal::Missing)?;
        let mut world = image::materialize(
            plan.executable(),
            snapshot.confirmed.rows(Vec::new()),
            &self.labels,
            &self.classes,
        )?;
        for local in &self.session_local {
            if local.space == request.space
                && local.instance == request.instance
                && local.plan == request.plan
            {
                apply(&mut world, local.edits.clone());
            }
        }
        Ok(world)
    }

    fn replay(
        &mut self,
        request: &BrowserSubscription,
        plan: &crate::VerifiedPlan<'_>,
        identity: &SpaceIdentity,
        pending: &[Pending],
        world: &mut World,
    ) {
        let Some(browser) = &self.session else {
            return;
        };
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        for event in pending
            .iter()
            .filter(|entry| entry.predictions && same_target(request, entry))
        {
            let session = session(browser, seconds(event.time).unwrap_or(0), &self.labels);
            let evaluator = Evaluator::new(plan, world, &session, identity, &bindings, &authority);
            if let Ok(changes) = evaluator.handler(
                event.handler,
                event.args.clone(),
                event.ordinal,
                &mut self.labels,
                BUDGET,
            ) {
                apply(world, changes);
            }
        }
    }

    fn refresh(
        &mut self,
        subscriptions: &mut SubscriptionManager,
        batch: &mut RenderBatch,
        now_ms: f64,
    ) -> Result<(), Refusal> {
        let Some(browser) = self.session.clone() else {
            return Ok(());
        };
        let identity = prediction_identity(&browser);
        let session = session(&browser, seconds(now_ms)?, &self.labels);
        let candidates = self.pending.clone();
        let requests: Vec<_> = self
            .snapshots
            .values()
            .map(|snapshot| snapshot.request.clone())
            .collect();
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        for request in requests {
            let mut world = self.world(&request)?;
            let installed = self.plans[&request.plan].clone();
            let verified = installed.verified();
            self.replay(&request, &verified, &identity, &candidates, &mut world);
            let evaluator = Evaluator::new(
                &verified, &world, &session, &identity, &bindings, &authority,
            );
            let id = request.id;
            let delivery = if !subscriptions.contains(id) {
                let public = self.labels.public();
                let params = request
                    .params
                    .iter()
                    .map(|value| crate::eval::constant_datum(value, &public))
                    .collect();
                subscriptions.subscribe(
                    id,
                    Subscription {
                        space: request.space,
                        instance: request.instance,
                        plan: request.plan,
                        view: request.view,
                        display: session.clearance().clone(),
                        session: session.clone(),
                        parameters: params,
                        window: request.window,
                    },
                    &evaluator,
                    &mut self.labels,
                    &mut self.counters,
                    BUDGET,
                )?
            } else {
                subscriptions.update_clearance(id, session.clone(), session.clearance().clone())?;
                subscriptions.refresh_one(
                    id,
                    &evaluator,
                    &mut self.labels,
                    &mut self.counters,
                    BUDGET,
                )?
            };
            batch.append(delivery.render);
        }
        Ok(())
    }
}

fn install_plans(
    plans: &mut BTreeMap<PlanHash, Rc<InstalledPlan>>,
    incoming: Vec<PlanBytes>,
) -> Result<(), Refusal> {
    let mut incoming: BTreeMap<_, _> = incoming
        .into_iter()
        .map(|entry| (entry.hash, entry.bytes))
        .collect();
    incoming.retain(|hash, _| !plans.contains_key(hash));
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

fn session(browser: &BrowserSession, time: i64, labels: &LabelDictionary) -> Session {
    let facts = [
        Atom::User(browser.principal.clone()),
        Atom::DisplayableToUser(browser.principal.clone()),
    ];
    let clearance = Clearance::new(
        &make_principal(time as u64, &facts),
        &[],
        MemoPosition::default(),
    );
    Session::authenticated(
        Text::from(browser.principal.as_str()),
        labels.public(),
        clearance,
        browser.id.clone(),
        Vec::new(),
        time,
    )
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

fn session_only(plan: &ExecutablePlan, changes: &[Staged]) -> bool {
    changes.iter().all(|entry| {
        let key = match &entry.change {
            RowChange::Set(key, ..) | RowChange::Create(key, ..) | RowChange::Remove(key) => key,
            _ => return false,
        };
        plan.relations[&key.relation].scope == Scope::PerSession
    })
}

fn apply(world: &mut World, changes: Vec<Staged>) {
    use commonfabric_core_reference::plan_exec::{FaultObservation, Run, RunFault};
    let Some(label) = changes.first().map(|entry| entry.label.clone()) else {
        return;
    };
    Run {
        changes,
        result: Err(FaultObservation {
            fault: RunFault::InvalidPlan,
            label: label.clone(),
        }),
        fuel_label: label,
        fuel_used: 0,
    }
    .apply_rows(world);
}

fn rewrite_reference(
    value: &mut Datum,
    old: commonfabric_core_ir::identity::Id,
    new: commonfabric_core_ir::identity::Id,
) {
    let mut payload = (*value.value).clone();
    match &mut payload {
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
