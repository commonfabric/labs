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
    /// Whether the last step made a durable change or sent a request.
    pub(super) caused: bool,
    /// A refusal marker would itself exceed the personal storage limit.
    pub(super) storage_full: bool,
    /// Events over their rule's allowance, by instance and marker.
    held: Map<(usize, Id), Held>,
    /// When a cause whose rules have a request over the rate runs them again.
    asking: Map<Causing, i64>,
    /// The sessions whose acts led to a request that has no answer, by the
    /// identifier of the stored response or of the request.
    causes: Map<Id, Vec<usize>>,
    fired: usize,
    /// What the rules could not do, for the report of a later failure.
    pub(super) notes: Vec<String>,
}

/// The actor and the instance of an act, and the view whose read it was.
type Causing = (usize, usize, Option<ViewId>);

struct Held {
    rule: RuleId,
    depth: u32,
    actor: usize,
    /// The view whose read caused the event, where no commit did.
    view: Option<ViewId>,
    due: i64,
}

impl Rules {
    pub(super) fn note(&mut self, note: String) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    /// Records that a chain that `cause` began waits for the answer to `request`.
    pub(super) fn wait(&mut self, request: Id, cause: usize) {
        let causes = self.causes.entry(request).or_default();
        if !causes.contains(&cause) {
            causes.push(cause);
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

    /// The earliest time up to `end` at which a held event or a request over
    /// the rate may be sent.
    pub(super) fn next_due(&self, end: i64) -> Option<i64> {
        let held = self.held.values().map(|held| held.due);
        held.chain(self.asking.values().copied())
            .filter(|&due| due <= end)
            .min()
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
    // A test does not record which press began a chain, so no text is a command.
    let presses = &[];
    let bytes = agent_bytes(payload, labels, space, presses, ceiling.is_none())
        .ok_or(ReasonClass::Invalid)?;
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
        if view.is_some() && !self.role(actor).is_some_and(space::Role::can_write) {
            return Ok(());
        }
        self.run_rules((actor, index, view), &caused(&plan, view), None)
    }

    /// As `fire`, for the first member who may write of those whose acts led to
    /// the request that was answered. One that only views read belongs to nobody's
    /// act and counts for its own principal.
    pub(super) fn fire_for(&mut self, request: &Request, index: usize) -> Result<()> {
        let keys = [Some(request.request_id), request.binding.owning_row];
        let mut causes = vec![];
        for key in keys.into_iter().flatten() {
            causes.extend(self.rules.causes.remove(&key).unwrap_or_default());
        }
        let writes = |&&session: &&usize| self.role(session).is_some_and(space::Role::can_write);
        if let Some(&actor) = causes.iter().find(writes).or(causes.first()) {
            return self.fire(actor, index, None);
        }
        let principal = request.principal;
        let actor = self
            .session_principals
            .iter()
            .rposition(|&p| self.actors[p].session.principal == principal)
            .ok_or("missing requester")?;
        self.fire(actor, index, None)
    }

    /// Sends the events and requests whose allowance renewed by the current
    /// time.
    pub(super) fn send_held(&mut self) -> Result<()> {
        let now = self.time;
        let asking = self.rules.asking.extract_if(.., |_, due| *due <= now);
        for (cause, _) in Vec::from_iter(asking) {
            let rules = caused(&self.instances[cause.1].plan.verified(), cause.2);
            self.run_rules(cause, &rules, None)?;
        }
        let mut due: Map<_, BTreeSet<Id>> = Map::new();
        for (&(index, marker), held) in &self.rules.held {
            if held.due <= self.time {
                let cause = (held.actor, index, held.view);
                due.entry(cause).or_default().insert(marker);
            }
        }
        for (cause, mut markers) in due {
            let (_, index, view) = cause;
            // Another evaluation can have sent some by now. An event whose rule
            // cannot run now stays held.
            markers.retain(|&marker| {
                let held = self.rules.held.get_mut(&(index, marker));
                held.map(|held| held.due = i64::MAX).is_some()
            });
            if markers.is_empty() {
                continue;
            }
            let rules = caused(&self.instances[index].plan.verified(), view);
            self.run_rules(cause, &rules, Some(&markers))?;
        }
        Ok(())
    }

    /// Repeats until no rule sends an event. `held` names the events that were
    /// waiting, whose commit sends only them and what they cause.
    fn run_rules(
        &mut self,
        cause: Causing,
        rules: &[RuleId],
        held: Option<&BTreeSet<Id>>,
    ) -> Result<()> {
        let plan = self.instances[cause.1].plan.verified();
        // A read looks at every event of its view again, also when it is
        // repeated for the ones it left held.
        let mut passes = if held.is_some() && cause.2.is_none() {
            Passes::retry(&plan)
        } else {
            Passes::new(&plan)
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
    /// (VIEW-90). None where they would run as the instance's creator, who
    /// has lost access.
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
        sessions
            .find(is_creator)
            .filter(|&session| self.role(session).is_some())
    }

    /// Evaluates the query of `rule` for all rows and sends the requests that it
    /// reads, as the `runner` of its events.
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
            let mut evaluate = |turn| {
                issues::trigger(
                    &plan,
                    &mut snap.world,
                    &snap.session,
                    &snap.identity,
                    rule,
                    turn,
                    &mut self.labels,
                )
            };
            // A server lets other events run between the turns of a long list.
            let mut sent = evaluate(Default::default());
            while let Ok(rows) = &mut sent
                && !rows.left.is_over()
            {
                match evaluate(std::mem::take(&mut rows.left)) {
                    Ok(next) => rows.append(next),
                    Err(failure) => sent = Err(failure),
                }
            }
            // The chain waits for these also where the query as a whole waits.
            for request in host.iter().flat_map(|host| host.pending.take()) {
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
                self.rules.asking.insert(cause, due as i64);
            }
            // The rule reads the error of a request that is never sent, and
            // waits for one over the rate.
            if never.keys().all(|key| denied.contains_key(key)) {
                return Ok(sent);
            }
            denied.extend(never);
        }
    }

    fn run_rule(
        &mut self,
        by @ (cause, index, view): Causing,
        rule: RuleId,
        passes: &mut Passes,
        held: Option<&BTreeSet<Id>>,
    ) -> Result<()> {
        let principal = &self.instances[index].plan.verified().rules[&rule].principal;
        let personal = firing::personal(principal);
        let reads = self.role(cause).is_some_and(space::Role::can_read);
        let runner = self.runner(cause, index, principal);
        let Some(actor) = runner
            .filter(|_| reads || !personal)
            .or_else(|| reads.then_some(cause))
        else {
            return Ok(());
        };
        let mut snap = self.snapshot(actor, index)?;
        let sent = self.rule_events(by, runner, rule, &mut snap)?;
        let plan = self.instances[index].plan.verified();
        let definition = &plan.rules[&rule];
        let handler = definition.handler;
        let name = call(&plan, rule);
        let Sent {
            mut events, failed, ..
        } = match sent {
            Ok(sent) => sent,
            Err(Failure::Waiting) => return Ok(()),
            // Another member's commit can still send this event.
            Err(failure @ Failure::Clearance) => {
                self.rules
                    .note(format!("{name} sent no event because {failure}"));
                return Ok(());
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
        for event in events {
            let marker = *event.marker.as_bytes();
            let excluded = held.is_some_and(|due| passes.excludes(marker, due.contains(&marker)));
            let waiting = self.rules.held.get(&(index, marker));
            let depth = waiting.map_or(passes.depth(), |held| held.depth);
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
                || self
                    .store
                    .reader()
                    .map_err(debug)?
                    .read(|s| s.get(relation, &marker))
                    .map_err(debug)?
                    .is_some()
            {
                continue;
            }
            if passes.leaves(depth) {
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
                    view,
                    due,
                });
                held.due = due;
                continue;
            }
            *used += 1;
            self.rules.held.remove(&(index, marker));
            self.rules.fired += 1;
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
            self.rules.storage_full = false;
            let result = if depth > HOP_LIMIT {
                refused(ReasonClass::Budget)
            } else if !allowed {
                refused(ReasonClass::Evidence)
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
            let reason = match &result {
                Disposition::Refused { reason } => {
                    if self.rules.storage_full {
                        *used -= 1;
                        continue;
                    }
                    if !personal
                        && let ReasonClass::Role(required) = reason.class()
                        && self.role(actor).is_some_and(|role| role < required)
                    {
                        *used -= 1;
                        continue;
                    }
                    reason.class()
                }
                Disposition::Fault => ReasonClass::Policy,
                _ => {
                    passes.fired();
                    continue;
                }
            };
            self.rules
                .note(format!("the event of {name} was refused {}", reason.name()));
            let outcome = |label| Outcome::Failed(reason, label);
            // A later call can depend on the error only if the refusal fits.
            if self.record_refusal(actor, index, &firing, outcome)? {
                passes.fired();
            } else {
                *used -= 1;
            }
        }
        Ok(())
    }

    /// A refused event keeps its key, so it is not sent again.
    fn record_refusal(
        &mut self,
        actor: usize,
        index: usize,
        firing: &Firing,
        outcome: impl FnOnce(u32) -> Outcome,
    ) -> Result<bool> {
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
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        overlay.upserts.push((relation, row));
        if firing.personal(&plan)
            && !self.role(actor).is_some_and(space::Role::can_write)
            && !self
                .store
                .reader()
                .map_err(debug)?
                .read(|s| {
                    commonfabric_core_server::directory::fits_personal(
                        s,
                        &plan,
                        (instance.id, false, principal),
                        &overlay.upserts,
                        &[],
                        &[],
                    )
                })
                .map_err(debug)?
        {
            return Ok(false);
        }
        let event = effects::event(&mut self.store, self.time, principal, plan.hash().0, target)?;
        commit(&mut self.store, event, overlay)?;
        Ok(true)
    }
}

/// Names a call by its verb, as the pattern's author wrote it.
pub(super) fn call(plan: &ExecutablePlan, rule: RuleId) -> String {
    if agent(plan, rule).is_some() {
        return "an `agent` call".into();
    }
    plan.handlers[&plan.rules[&rule].handler]
        .exported_verb
        .and_then(|verb| plan.interface.verbs.get(&verb))
        .map_or_else(
            || "a `once` call".into(),
            |verb| format!("`once({})`", text(&verb.name.current)),
        )
}
