//! Runs the rules that send an event once, which `once` and `agent` compile
//! to. The server and this runner share the code that
//! decides which events a rule sends and what a sent event records.
use super::{
    execution::{Cause, Snapshot, owner, partition, refused},
    *,
};
use commonfabric_core_exec::{
    demand::Consumer,
    firing::{self, Allowance, CREATOR_LOST_ACCESS, HOP_LIMIT, Marker, Outcome, Passes, Used},
    issues::{self, Event, Failure, Sent},
    outbox::OutboxResponse,
    requests::Host,
};
use commonfabric_core_ir::identity::Id as RowId;
use commonfabric_core_kernel::{FactoredLabel, Label, can_write};
use commonfabric_core_server::{
    connectors::{AgentPayload, agent_bytes},
    exec_core::reads_call,
};
use commonfabric_core_store::{
    binding::Row as Stored,
    events::{EventTarget, PrincipalId},
    labels::LabelStore,
    log::EventOutcome,
    outbox::{Outbox, Request},
    schema::{RelationKey, Value as Field},
    sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
};
use std::{
    collections::{BTreeSet, HashMap},
    rc::Rc,
};

type Id = [u8; 32];

/// A rule that keeps causing itself would otherwise run for as long as the
/// clock moves.
const FIRINGS_PER_STEP: usize = 10_000;

#[derive(Default)]
pub(super) struct Rules {
    /// Events over their rule's allowance, by instance and marker.
    held: Map<(usize, Id), Held>,
    /// Events that are sent at a time, by instance and marker.
    timed: Map<(usize, Id), Timed>,
    /// The calls with a period, by instance and rule.
    periods: Map<(usize, RuleId), Period>,
    /// When a cause whose rules have a request over the rate runs them again,
    /// by whether a time began its chain.
    asking: Map<(Causing, bool), Asking>,
    /// Who or what began the chains that wait for an answer, by the identifier
    /// of the stored response or of the request.
    causes: Map<Id, Vec<Began>>,
    /// Set while a chain runs that a time began: the `agent` runs that were due
    /// before it, and the requests they wait for. They wait for a person's
    /// change (VIEW-90).
    pub(super) before: Option<BTreeSet<Id>>,
    fired: usize,
    /// What the rules could not do, for the report of a later failure.
    pub(super) notes: Vec<String>,
}

/// The actor and the instance of an act, and the view whose read it was.
type Causing = (usize, usize, Option<ViewId>);

/// The beginner of a chain: the act of `session`, or a time whose event ran in
/// that session.
#[derive(Clone, Copy)]
pub(super) struct Began {
    pub(super) session: usize,
    pub(super) by_time: bool,
}

#[derive(Default)]
struct Asking {
    due: i64,
    /// The stored responses that the requests over the rate are for.
    requests: BTreeSet<Id>,
}

struct Held {
    rule: RuleId,
    depth: u32,
    actor: usize,
    /// Whether a time began the chain.
    by_time: bool,
    /// The view whose read caused the event, where no commit did.
    view: Option<ViewId>,
    due: i64,
}

/// An event that is sent at a time.
struct Timed {
    rule: RuleId,
    /// The row that the call belongs to, where it is inside a `map`.
    owner: Option<Id>,
    /// The session whose act last set the time.
    actor: usize,
    /// The view whose read caused the event, where no commit did.
    view: Option<ViewId>,
    at: i64,
    /// Joins the labels of the event at each time it has had.
    label: TimedLabel,
    /// When it is tried next. An event that cannot be sent at its time is tried
    /// again after a later commit.
    next: i64,
}

struct Period {
    marker: Id,
    length: i64,
    at: i64,
    /// When it is tried next, as for a timed event.
    next: i64,
}

impl Rules {
    /// Starts the periods of the instances of a test at `time`.
    pub(super) fn new(
        instances: &[Instance<'_>],
        identity: &SpaceIdentity,
        time: i64,
    ) -> Result<Self> {
        let mut periods = Map::new();
        for (index, instance) in instances.iter().enumerate() {
            let id = commonfabric_core_ir::identity::Id::from_bytes(instance.id);
            for (&rule, definition) in &instance.plan.verified().rules {
                if let (RuleTrigger::Schedule { minutes }, RulePrincipal::Writer { site, .. }) =
                    (&definition.trigger, &definition.principal)
                {
                    let marker = issues::periodic(identity, id, *site).map_err(debug)?;
                    let length = i64::try_from(minutes * 60_000).map_err(debug)?;
                    let period = Period {
                        marker: *marker.as_bytes(),
                        length,
                        at: time + length,
                        next: time + length,
                    };
                    periods.insert((index, rule), period);
                }
            }
        }
        Ok(Self {
            periods,
            ..Default::default()
        })
    }

    pub(super) fn note(&mut self, note: String) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    /// Records that the running chain, whose beginner is `session`, waits for
    /// the answer to `request`. An act counts more than a time.
    pub(super) fn wait(&mut self, request: Id, session: usize) {
        let by_time = self.before.is_some();
        let causes = self.causes.entry(request).or_default();
        match causes.iter_mut().find(|began| began.session == session) {
            Some(began) => began.by_time &= by_time,
            None => causes.push(Began { session, by_time }),
        }
    }

    /// States whether an `agent` call still waits for a reply.
    pub(super) fn waits(&mut self, waits: bool) {
        const WAITS: &str =
            "an `agent` call waits for a reply, which `mock(\"harness\", …)` supplies";
        self.notes.retain(|note| note != WAITS);
        if waits {
            self.notes.push(WAITS.into());
        }
    }

    pub(super) fn begin_step(&mut self) {
        self.fired = 0;
    }

    /// The earliest time up to `end` at which a waiting event, or a request over
    /// the rate, may be sent.
    pub(super) fn next_due(&self, end: i64) -> Option<i64> {
        let held = self.held.values().map(|h| h.due);
        let timed = self.timed.values().map(|t| t.next);
        let periods = self.periods.values().map(|p| p.next);
        let asking = self.asking.values().map(|a| a.due);
        let waiting = held.chain(timed).chain(periods).chain(asking);
        waiting.filter(|&due| due <= end).min()
    }
}

/// The place of each stored row among those of its list.
pub(super) fn row_order(world: &World) -> HashMap<RowId, u64> {
    let order = world.row_order.range(..);
    order.map(|(row, (at, _))| (row.id, *at)).collect()
}

/// An event that a rule sends, as the principal of its call.
pub(super) struct Firing {
    pub(super) rule: RuleId,
    event: Event,
    /// The session whose act began the chain.
    pub(super) cause: usize,
    depth: u32,
    pub(super) used: Used,
}

impl Firing {
    pub(super) fn marker(&self) -> Id {
        *self.event.marker.as_bytes()
    }

    /// The key under which the event is admitted once. The event of a period is
    /// admitted once for each of its times.
    pub(super) fn retry_key(&self, plan: &ExecutablePlan, time: i64) -> Vec<u8> {
        let mut key = self.marker().to_vec();
        if let RuleTrigger::Schedule { .. } = plan.rules[&self.rule].trigger {
            key.extend(time.to_be_bytes());
        }
        key
    }

    pub(super) fn label(&self) -> &TimedLabel {
        &self.event.value.label
    }

    pub(super) fn relation(&self, plan: &ExecutablePlan) -> RelationKey {
        relation(plan, self.rule)
    }

    /// Whether the event runs as a person, and not as the instance's creator.
    pub(super) fn personal(&self, plan: &ExecutablePlan) -> bool {
        firing::personal(&plan.rules[&self.rule].principal)
    }

    /// The label of the error that the call reads where the event is refused.
    pub(super) fn refusal(
        &self,
        labels: &LabelDictionary,
        principal: PrincipalId,
    ) -> Result<FactoredLabel> {
        let trigger = labels.resolve(self.label()).map_err(debug)?;
        self.used
            .refusal(trigger, effects::did(&principal.0))
            .map_err(debug)
    }

    /// Whether `effect` is the request of this rule's own `agent` call.
    pub(super) fn asks(&self, plan: &ExecutablePlan, effect: EffectId) -> bool {
        effect.0 == self.rule.0 && agent(plan, self.rule).is_some()
    }

    pub(super) fn record(
        &self,
        plan: &ExecutablePlan,
        instance: Id,
        actor: Id,
        time: i64,
        class: u32,
        (request, outcome): (Option<Id>, Outcome),
    ) -> Marker {
        let scope = plan.relations[&RelationId(self.rule.0)].scope;
        Marker {
            id: self.marker(),
            instance,
            owner: self
                .event
                .owner
                .map_or_else(|| owner(instance, actor, scope), |row| *row.as_bytes()),
            partition: partition(scope, execution::partition_id(actor)),
            class,
            depth: self.depth,
            actor,
            time,
            request,
            outcome,
        }
    }
}

/// The rules to run after a commit, or after a read of `view`, which causes
/// only the calls in the user scope that the view reads.
fn caused(plan: &ExecutablePlan, view: Option<ViewId>) -> Vec<RuleId> {
    let rules = plan.rules.iter().filter(|&(&id, rule)| {
        let RulePrincipal::Writer { scope, .. } = rule.principal else {
            return false;
        };
        view.is_none_or(|view| scope == Scope::PerUser && reads_call(plan, view, id))
    });
    rules.map(|(&id, _)| id).collect()
}

fn relation(plan: &ExecutablePlan, rule: RuleId) -> RelationKey {
    RelationKey {
        lineage: plan.header.lineage,
        relation: RelationId(rule.0),
    }
}

/// The type of an `agent` call's value, where `rule` is the rule of one.
fn agent(plan: &ExecutablePlan, rule: RuleId) -> Option<TypeId> {
    match plan.rules.get(&rule)?.principal {
        RulePrincipal::Writer {
            agent: true,
            output,
            ..
        } => Some(output),
        _ => None,
    }
}

/// Whether the rule `id` of a consumer is that of an `agent` call.
pub(super) fn agent_rule(plan: &ExecutablePlan, id: u64) -> bool {
    u32::try_from(id).is_ok_and(|id| agent(plan, RuleId(id)).is_some())
}

/// Whether the rows of `relation` record the events that a rule sent.
pub(super) fn records_firing(plan: &ExecutablePlan, relation: RelationId) -> bool {
    plan.rules
        .get(&RuleId(relation.0))
        .is_some_and(|r| matches!(r.principal, RulePrincipal::Writer { .. }))
}

pub(super) fn belongs(row: &Stored, instance: Id, user: Id, scope: Scope) -> bool {
    row.fields.get(&0) == Some(&Field::Bytes(instance.to_vec()))
        && (scope == Scope::PerSpace || row.fields.get(&7) == Some(&Field::Bytes(user.to_vec())))
}

/// The bytes and label of an agent run's request. A read bound stated by the
/// call labels the request, and the payload has to fit under it.
pub(super) fn agent_request(
    plan: &ExecutablePlan,
    effect: EffectId,
    payload: &Datum,
    world: &World,
    labels: &LabelDictionary,
    space: Id,
) -> std::result::Result<(Vec<u8>, TimedLabel), ReasonClass> {
    let RulePrincipal::Writer { ceiling, .. } = plan.rules[&RuleId(effect.0)].principal else {
        return Err(ReasonClass::Policy);
    };
    let bytes =
        agent_bytes(payload, labels, space, ceiling.is_none()).ok_or(ReasonClass::Invalid)?;
    let Some(policy) = ceiling else {
        return Ok((bytes, payload.label.clone()));
    };
    let bound = world.policies.get(&policy).ok_or(ReasonClass::Policy)?;
    let portable = |label: &TimedLabel| {
        let label = labels.resolve(label).ok()?;
        label.exchange_units().is_empty().then(|| Label {
            confidentiality: label.confidentiality().to_vec(),
            integrity: label.integrity().to_vec(),
        })
    };
    portable(&payload.label)
        .zip(portable(bound))
        .is_some_and(|(payload, bound)| can_write(&payload, &bound))
        .then(|| (bytes, bound.clone()))
        .ok_or(ReasonClass::Policy)
}

/// Records the harness's answer in the marker that the request belongs to.
/// An answer to a request whose row is gone changes nothing.
pub(super) fn receive(
    plan: &ExecutablePlan,
    rule: RuleId,
    request: &Request,
    out: &mut Outbox,
    mut event: QueuedEvent,
) -> Result<()> {
    let output = agent(plan, rule).ok_or("missing agent rule")?;
    let task = AgentPayload::decode(&request.payload_bytes).ok_or("invalid agent request")?;
    let relation = relation(plan, rule);
    let marker = request.binding.owning_row.ok_or("missing agent marker")?;
    let response = out
        .response(request.request_id)
        .map_err(debug)?
        .ok_or("missing response")?;
    event.arguments = vec![response.argument().map_err(debug)?];
    let row = out
        .store()
        .reader()
        .map_err(debug)?
        .read(|s| s.get(relation, &marker))
        .map_err(debug)?
        .filter(|row| {
            row.fields.get(&5) == Some(&Field::Bytes(request.request_id.to_vec()))
                && row.fields.get(&8) == Some(&Field::Int(0))
        });
    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
    if let Some(mut row) = row {
        let bytes = match &response.response {
            OutboxResponse::Ok(bytes) => Some(bytes.as_slice()),
            _ => None,
        };
        firing::answer(plan, output, &task.schema, bytes, &mut row).map_err(debug)?;
        let mut class = response.label;
        if task.unbounded {
            let mut classes = LabelStore::open(out.store()).map_err(debug)?;
            let shape = |id| classes.class_shape(id).ok_or("unknown answer label");
            let joined = shape(class)?.join(shape(row.field_labels[&11])?);
            class = classes
                .write(out.store_mut(), |tx| tx.intern_class_shape(&joined))
                .map_err(debug)?;
        }
        row.field_labels.insert(11, class);
        overlay.upserts.push((relation, row));
    }
    commit(out.store_mut(), event, overlay)
}

fn commit(store: &mut Store, event: QueuedEvent, overlay: EventOverlay) -> Result<()> {
    let time = event.admitted_at_ms;
    let mut overlay = Some(overlay);
    Sequencer::open(store, Default::default())
        .map_err(debug)?
        .submit(
            vec![event],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.take().unwrap()),
            BatchOptions {
                coarse_time_ms: time,
                ..Default::default()
            },
        )
        .map_err(debug)?;
    Ok(())
}

impl Runner<'_> {
    /// Runs the rules after a commit of `actor`, or the user-scope rules that
    /// `view` reads when `actor` reads it.
    pub(super) fn fire(&mut self, actor: usize, index: usize, view: Option<ViewId>) -> Result<()> {
        let plan = self.instances[index].plan.verified();
        self.run_rules((actor, index, view), &caused(&plan, view), None)
    }

    /// Runs the creator's rules of the instances that a test starts with. No
    /// commit started them, so a call that runs as a person waits for one.
    pub(super) fn start(&mut self) -> Result<()> {
        for index in 0..self.instances.len() {
            let plan = self.instances[index].plan.verified();
            let mut rules = caused(&plan, None);
            rules.retain(|rule| !firing::personal(&plan.rules[rule].principal));
            self.run_rules((0, index, None), &rules, None)?;
        }
        Ok(())
    }

    /// The chain that goes on with the answer to `request`: that of the first
    /// person who may write, else one that a time began, else the first. A
    /// request that only views read belongs to nobody's act and counts for its
    /// own principal.
    pub(super) fn began(&mut self, request: &Request) -> Result<Began> {
        let keys = [Some(request.request_id), request.binding.owning_row];
        let mut causes = vec![];
        for key in keys.into_iter().flatten() {
            causes.extend(self.rules.causes.remove(&key).unwrap_or_default());
        }
        let writes = |b: &Began| self.role(b.session).is_some_and(space::Role::can_write);
        let person = causes.iter().find(|b| !b.by_time && writes(b));
        let began = person.or_else(|| causes.iter().find(|b| b.by_time));
        if let Some(&began) = began.or(causes.first()) {
            return Ok(began);
        }
        let principal = request.principal;
        let session = self
            .session_principals
            .iter()
            .rposition(|&p| self.actors[p].session.principal == principal)
            .ok_or("missing requester")?;
        Ok(Began {
            session,
            by_time: false,
        })
    }

    /// The `agent` runs that are due for `session` now, and the answers that
    /// they wait for. A run that was sent can be among them.
    pub(super) fn due_runs(&mut self, session: usize, index: usize) -> Result<BTreeSet<Id>> {
        let plan = self.instances[index].plan.verified();
        let mut calls = caused(&plan, None);
        calls.retain(|&rule| agent(&plan, rule).is_some());
        let mut due = BTreeSet::new();
        for rule in calls {
            let mut snap = self.snapshot(session, index)?;
            let host = self.requests(index, Default::default())?;
            snap.world.requests = host.clone().map(|host| host as Rc<dyn Host>);
            let plan = self.instances[index].plan.verified();
            let sent = issues::trigger(
                &plan,
                &mut snap.world,
                &snap.session,
                &snap.identity,
                rule,
                &mut self.labels,
            );
            if let Some(host) = host {
                due.extend(self.awaited(&snap, &host)?);
            }
            // The evaluation that sends the events reports a failure.
            let events = sent.map_or_else(|_| vec![], |sent| sent.events);
            due.extend(events.iter().map(|event| *event.marker.as_bytes()));
        }
        Ok(due)
    }

    /// Runs the rules after an answer or a wait. Where a time began the chain,
    /// `before` has the `agent` runs that wait for a person's change.
    pub(super) fn run_chain(
        &mut self,
        cause: Causing,
        before: Option<BTreeSet<Id>>,
        held: Option<(&BTreeSet<Id>, Passes)>,
    ) -> Result<()> {
        let rules = caused(&self.instances[cause.1].plan.verified(), cause.2);
        self.rules.before = before;
        let result = self.run_rules(cause, &rules, held);
        self.rules.before = None;
        result
    }

    /// Sends the events and requests whose allowance renewed, or whose time
    /// came, by the current time.
    pub(super) fn send_held(&mut self) -> Result<()> {
        let now = self.time;
        let asking = self
            .rules
            .asking
            .extract_if(.., |_, asked| asked.due <= now);
        for ((cause, by_time), asked) in Vec::from_iter(asking) {
            let before = match by_time {
                true => Some(&self.due_runs(cause.0, cause.1)? - &asked.requests),
                false => None,
            };
            self.run_chain(cause, before, None)?;
        }
        let mut came = vec![];
        for (&(index, marker), timed) in &mut self.rules.timed {
            if timed.next <= now {
                timed.next = i64::MAX;
                let cause = (timed.actor, index, timed.view);
                came.push((cause, marker, timed.rule));
            }
        }
        for (&(index, rule), period) in &mut self.rules.periods {
            if period.next <= now {
                period.next = i64::MAX;
                came.push(((0, index, None), period.marker, rule));
            }
        }
        let mut timed: Map<_, BTreeSet<Id>> = Map::new();
        for (cause, marker, rule) in came {
            // Nobody acts at that time, so where the creator or the member of
            // the event may not write, a later commit finds and refuses it.
            let plan = self.instances[cause.1].plan.verified();
            // What the event causes runs as its principal too, because no
            // person's act started it.
            if let Some(runner) = self.runner(cause.0, cause.1, &plan.rules[&rule].principal)
                && self.role(runner).is_some_and(space::Role::can_write)
            {
                let cause = (runner, cause.1, cause.2);
                timed.entry(cause).or_default().insert(marker);
            }
        }
        let mut held: Map<_, BTreeSet<Id>> = Map::new();
        for (&(index, marker), event) in &self.rules.held {
            if event.due <= now {
                let cause = (event.actor, index, event.view);
                let events = held.entry((cause, event.by_time)).or_default();
                events.insert(marker);
            }
        }
        for (cause, mut markers) in timed {
            self.keep_waiting(cause.1, &mut markers);
            if markers.is_empty() {
                continue;
            }
            let before = Some(self.due_runs(cause.0, cause.1)?);
            let passes = Passes::at_time(&self.instances[cause.1].plan.verified());
            self.run_chain(cause, before.clone(), Some((&markers, passes)))?;
            // The chain goes on as after a commit.
            self.run_chain((cause.0, cause.1, None), before, None)?;
        }
        for ((cause, by_time), mut markers) in held {
            self.keep_waiting(cause.1, &mut markers);
            if markers.is_empty() {
                continue;
            }
            let before = match by_time {
                true => Some(&self.due_runs(cause.0, cause.1)? - &markers),
                false => None,
            };
            let plan = self.instances[cause.1].plan.verified();
            // A read looks at every event of its view again, also when it is
            // repeated for the ones it left held.
            let passes = match cause.2 {
                Some(_) => Passes::new(&plan),
                None => Passes::retry(&plan),
            };
            self.run_chain(cause, before, Some((&markers, passes)))?;
        }
        Ok(())
    }

    /// Leaves out the events that another evaluation has sent by now. An event
    /// whose rule cannot run now stays held.
    fn keep_waiting(&mut self, index: usize, markers: &mut BTreeSet<Id>) {
        let Rules {
            held,
            timed,
            periods,
            ..
        } = &mut self.rules;
        markers.retain(|&marker| {
            let key = (index, marker);
            let held = held.get_mut(&key);
            let held = held.map(|held| held.due = i64::MAX).is_some();
            let mut periods = periods.iter();
            held || timed.contains_key(&key)
                || periods.any(|(&(at, _), p)| at == index && p.marker == marker)
        });
    }

    /// Repeats until no rule sends an event. `held` names the events that were
    /// waiting, whose commit sends only them and what they cause.
    fn run_rules(
        &mut self,
        cause: Causing,
        rules: &[RuleId],
        held: Option<(&BTreeSet<Id>, Passes)>,
    ) -> Result<()> {
        let plan = self.instances[cause.1].plan.verified();
        let (held, mut passes) = match held {
            Some((held, passes)) => (Some(held), passes),
            None => (None, Passes::new(&plan)),
        };
        loop {
            for &rule in rules {
                self.run_rule(cause, rule, &mut passes, held)?;
            }
            if !passes.advance() {
                return Ok(());
            }
        }
    }

    /// The session in which the events of a rule that `cause` started run
    /// (VIEW-90). None where they would run as the instance's creator, who may
    /// no longer write.
    fn runner(&self, cause: usize, index: usize, rule: &RulePrincipal) -> Option<usize> {
        if firing::personal(rule) {
            return Some(cause);
        }
        let creator = &self.instances[index].creator;
        let is_creator = |&session: &usize| {
            let principal = self.actors[self.session_principals[session]].key.did();
            Text::from(principal.as_str()) == *creator
        };
        let mut sessions = 0..self.session_principals.len();
        let writes = |&session: &usize| self.role(session).is_some_and(space::Role::can_write);
        sessions.find(is_creator).filter(writes)
    }

    /// Evaluates the query of `rule` and sends the requests that it reads, as
    /// the `runner` of its events.
    fn rule_events(
        &mut self,
        cause: Causing,
        runner: Option<usize>,
        rule: RuleId,
        snap: &mut Snapshot,
    ) -> Result<std::result::Result<Sent, Failure>> {
        let index = cause.1;
        let mut denied = effects::Refused::new();
        loop {
            let host = self.requests(index, denied.clone())?;
            snap.world.requests = host.clone().map(|host| host as Rc<dyn Host>);
            let plan = self.instances[index].plan.verified();
            let due = Allowance::at(&plan.rules[&rule].budget, self.time).renews_at();
            let sent = issues::trigger(
                &plan,
                &mut snap.world,
                &snap.session,
                &snap.identity,
                rule,
                &mut self.labels,
            );
            // The chain waits for these also where the query as a whole waits. A
            // time's chain leaves the earlier ones of an `agent` call.
            let before = match agent(&plan, rule) {
                Some(_) => self.rules.before.clone().unwrap_or_default(),
                None => Default::default(),
            };
            let pending = host.iter().flat_map(|host| host.pending.take());
            for request in pending.filter(|request| !before.contains(request)) {
                self.rules.wait(request, cause.0);
            }
            // A query that failed sends no request, and neither does one that
            // no longer has its principal.
            let (Some(host), Ok(_), Some(actor)) = (host, &sent, runner) else {
                return Ok(sent);
            };
            let consumer = (Consumer::Rule(rule.0.into()), Some(cause.0));
            let asked = self.send_requests(actor, index, consumer, snap, &host)?;
            let (over, never): (effects::Refused, _) =
                asked.into_iter().partition(|(_, error)| *error == "Budget");
            if !over.is_empty() {
                let by_time = self.rules.before.is_some();
                let asking = self.rules.asking.entry((cause, by_time)).or_default();
                asking.due = due as i64;
                let requests = over.keys().map(|key| key.row_id(&snap.identity));
                asking.requests.extend(requests);
            }
            // The rule reads the error of a request that is never sent, and
            // waits for one over the rate.
            if never.keys().all(|key| denied.contains_key(key)) {
                return Ok(sent);
            }
            denied.extend(never);
        }
    }

    /// Runs `rule`, unless it has a period whose time has not come.
    fn run_rule(
        &mut self,
        cause: Causing,
        rule: RuleId,
        passes: &mut Passes,
        held: Option<&BTreeSet<Id>>,
    ) -> Result<()> {
        let key = (cause.1, rule);
        let period = self.rules.periods.get(&key).map(|period| period.at);
        if period.is_some_and(|at| at > self.time) {
            return Ok(());
        }
        let done = self.send_events(cause, rule, passes, held)?;
        if let Some(period) = self.rules.periods.get_mut(&key).filter(|_| done) {
            period.at += ((self.time - period.at) / period.length + 1) * period.length;
            period.next = period.at;
        }
        Ok(())
    }

    /// Returns false where a later evaluation still has to send an event.
    fn send_events(
        &mut self,
        by @ (cause, index, view): Causing,
        rule: RuleId,
        passes: &mut Passes,
        held: Option<&BTreeSet<Id>>,
    ) -> Result<bool> {
        let principal = &self.instances[index].plan.verified().rules[&rule].principal;
        let personal = firing::personal(principal);
        // A person who may not write can cause this. It starts no event of theirs
        // and refuses none of the creator.
        let writes = self.role(cause).is_some_and(space::Role::can_write);
        let runner = self.runner(cause, index, principal);
        let Some(actor) = runner
            .filter(|_| writes || !personal)
            .or_else(|| writes.then_some(cause))
        else {
            return Ok(false);
        };
        let mut snap = self.snapshot(actor, index)?;
        let sent = self.rule_events(by, runner, rule, &mut snap)?;
        let plan = self.instances[index].plan.verified();
        let definition = &plan.rules[&rule];
        let handler = definition.handler;
        let name = call(&plan, rule);
        let Sent { mut events, failed } = match sent {
            Ok(sent) => sent,
            Err(Failure::Waiting) => return Ok(true),
            // Another member's commit can still send this event.
            Err(failure @ Failure::Clearance) => {
                self.rules
                    .note(format!("{name} sent no event because {failure}"));
                return Ok(true);
            }
            Err(failure) => return Err(format!("{name} could not run because {failure}")),
        };
        let failures = failed.iter().map(|(_, failure)| failure);
        for failure in failures.filter(|failure| **failure != Failure::Waiting) {
            match failure {
                Failure::Clearance => self.rules.note(format!(
                    "{name} sent no event for a row of its list because {failure}"
                )),
                _ => {
                    return Err(format!(
                        "{name} could not run for a row of its list because {failure}"
                    ));
                }
            }
        }
        if let Some(due) = held {
            let found: BTreeSet<Id> = events.iter().map(|e| *e.marker.as_bytes()).collect();
            self.rules.held.retain(|(at, marker), held| {
                *at != index || held.rule != rule || !due.contains(marker) || found.contains(marker)
            });
        }
        // Replies to `agent` runs are given in the order of their requests, so
        // the runs of a list follow its rows.
        let order = row_order(&snap.world);
        events.sort_by_key(|event| event.owner.map(|row| order.get(&row).copied()));
        let allowance = Allowance::at(&definition.budget, self.time);
        let usage = allowance.usage(rule, &snap.world, &self.labels);
        let mut usage = usage.map_err(debug)?;
        // A member's evidence cannot come from a rule.
        let allowed = !plan.interface.trusted_actions.contains_key(&handler)
            && !plan.interface.reviewed_writers.contains(&handler);
        let relation = relation(&plan, rule);
        let runs_agent = agent(&plan, rule).is_some();
        let repeats = matches!(definition.trigger, RuleTrigger::Schedule { .. });
        // Another member's evaluation may miss events of the creator.
        if runner.is_some() {
            let person = personal.then_some(self.session_principals[actor]);
            self.withdraw_timed((person, index), rule, (&events, &failed));
        }
        let mut done = true;
        for mut event in events {
            let marker = *event.marker.as_bytes();
            let excluded = held.is_some_and(|due| passes.excludes(marker, due.contains(&marker)));
            let sent = self
                .store
                .reader()
                .map_err(debug)?
                .read(|s| s.get(relation, &marker))
                .map_err(debug)?;
            if sent.is_some() && !repeats
                || !self.time_came((cause, index, view), rule, excluded, &mut event)?
            {
                continue;
            }
            if self
                .rules
                .before
                .as_ref()
                .is_some_and(|b| b.contains(&marker))
                && runs_agent
            {
                done = false;
                continue;
            }
            let waiting = self.rules.held.get(&(index, marker));
            let depth = waiting.map_or(passes.depth().max(1), |held| held.depth);
            let firing = Firing {
                rule,
                event,
                cause,
                depth,
                used: Default::default(),
            };
            if waiting.is_some_and(|held| {
                personal && self.session_principals[held.actor] != self.session_principals[cause]
            }) || excluded
                || passes.leaves(depth)
            {
                done = false;
                continue;
            }
            let class = self.labels.resolve(firing.label()).map_err(debug)?.clone();
            let used = usage.entry(class).or_default();
            if !allowance.permits(*used) {
                let due = allowance.renews_at() as i64;
                // The first act that caused the event keeps it.
                let held = self.rules.held.entry((index, marker));
                let held = held.or_insert(Held {
                    rule,
                    depth,
                    actor: cause,
                    by_time: self.rules.before.is_some(),
                    view,
                    due,
                });
                held.due = due;
                done = false;
                continue;
            }
            *used += 1;
            self.rules.held.remove(&(index, marker));
            self.rules.timed.remove(&(index, marker));
            // The time between the events of a period bounds their number.
            self.rules.fired += usize::from(!repeats);
            if self.rules.fired > FIRINGS_PER_STEP {
                return Err(format!(
                    "{name} sent more than {FIRINGS_PER_STEP} events in one step, so it may cause itself"
                ));
            }
            if runner.is_none() {
                passes.fired();
                self.rules.note(format!(
                    "the event of {name} was refused {CREATOR_LOST_ACCESS}"
                ));
                self.record_refusal(actor, index, &firing, Outcome::Stopped)?;
                continue;
            }
            let result = if depth > HOP_LIMIT {
                refused(ReasonClass::Budget)
            } else if !allowed {
                refused(ReasonClass::Policy)
            } else {
                self.execute(
                    actor,
                    index,
                    handler,
                    firing.event.value.clone(),
                    Cause::Rule(&firing),
                )
                .map_err(|e| format!("the event of {name}: {e}"))?
            };
            // A refusal counts, because the event of another call can depend
            // on the error.
            passes.fired();
            let reason = match &result {
                Disposition::Refused { reason } => reason.class(),
                Disposition::Fault => ReasonClass::Policy,
                _ => continue,
            };
            self.rules
                .note(format!("the event of {name} was refused {}", reason.name()));
            let outcome = |label| Outcome::Failed(reason, label);
            self.record_refusal(actor, index, &firing, outcome)?;
        }
        Ok(done)
    }

    /// Forgets the timed events of `rule` that the trigger query no longer
    /// returns. Those in the user scope belong to the member `person`. A row
    /// that failed says nothing about its events.
    fn withdraw_timed(
        &mut self,
        (person, index): (Option<usize>, usize),
        rule: RuleId,
        (events, failed): (&[Event], &[(commonfabric_core_ir::identity::Id, Failure)]),
    ) {
        let returned: BTreeSet<Id> = events.iter().map(|e| *e.marker.as_bytes()).collect();
        let failed: BTreeSet<Id> = failed.iter().map(|(row, _)| *row.as_bytes()).collect();
        let Rules { timed, held, .. } = &mut self.rules;
        timed.retain(|key, timed| {
            let gone = key.0 == index
                && timed.rule == rule
                && person.is_none_or(|p| self.session_principals[timed.actor] == p)
                && !returned.contains(&key.1)
                && timed.owner.is_none_or(|row| !failed.contains(&row));
            if gone {
                held.remove(key);
            }
            !gone
        });
    }

    /// Whether `event` may be sent now. Records one with a later time. So does
    /// it with one that this evaluation excludes after its time was moved into
    /// the past, which the next wait sends.
    fn time_came(
        &mut self,
        (actor, index, view): (usize, usize, Option<ViewId>),
        rule: RuleId,
        excluded: bool,
        event: &mut Event,
    ) -> Result<bool> {
        let Some(at) = event.at else { return Ok(true) };
        let key = (index, *event.marker.as_bytes());
        let recorded = self.rules.timed.get(&key);
        // That the event was not sent earlier depends on each time it had.
        if let Some(timed) = recorded {
            let label = self.labels.join_ids(&timed.label, &event.value.label);
            event.value.label = label.map_err(debug)?;
        }
        let waits = at > self.time || excluded && recorded.is_some();
        let same = |timed: &Timed| timed.at == at && timed.label == event.value.label;
        if waits && !recorded.is_some_and(same) {
            let timed = Timed {
                rule,
                owner: event.owner.map(|row| *row.as_bytes()),
                actor,
                view,
                at,
                label: event.value.label.clone(),
                next: at,
            };
            self.rules.held.remove(&key);
            self.rules.timed.insert(key, timed);
        }
        Ok(!waits)
    }

    /// A refused event keeps its key, so it is not sent again.
    fn record_refusal(
        &mut self,
        actor: usize,
        index: usize,
        firing: &Firing,
        outcome: impl FnOnce(u32) -> Outcome,
    ) -> Result<()> {
        let instance = &self.instances[index];
        let plan = instance.plan.verified();
        let principal = self.actors[self.session_principals[actor]]
            .session
            .principal;
        let trigger = self.labels.resolve(firing.label()).map_err(debug)?;
        let error = firing.refusal(&self.labels, principal)?;
        let (class, error) = LabelStore::open(&self.store)
            .map_err(debug)?
            .write(&mut self.store, |tx| {
                Ok((
                    tx.intern_class_shape(trigger)?,
                    tx.intern_class_shape(&error)?,
                ))
            })
            .map_err(debug)?;
        let relation = firing.relation(&plan);
        let marker = firing.record(
            &plan,
            instance.id,
            principal.0,
            self.time,
            class,
            (None, outcome(error)),
        );
        let row = marker.row(self.store.indexes(relation).map_err(debug)?);
        let target = EventTarget {
            instance: instance.id,
            handler: plan.rules[&firing.rule].handler.0,
            owning_row: Some(firing.marker()),
        };
        let event = effects::event(&mut self.store, self.time, principal, plan.hash().0, target)?;
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        overlay.upserts.push((relation, row));
        commit(&mut self.store, event, overlay)
    }
}

/// Names a call by its verb, as the pattern's author wrote it.
pub(super) fn call(plan: &ExecutablePlan, rule: RuleId) -> String {
    if agent(plan, rule).is_some() {
        return "an `agent` call".into();
    }
    let name = match plan.rules[&rule].trigger {
        RuleTrigger::Schedule { .. } => "every",
        _ => "once",
    };
    plan.handlers[&plan.rules[&rule].handler]
        .exported_verb
        .and_then(|verb| plan.interface.verbs.get(&verb))
        .map_or_else(
            || format!("a call of `{name}`"),
            |verb| format!("`{name}({})`", text(&verb.name.current)),
        )
}
