//! Runs the rules that send an event once, which `once` and `agent` compile
//! to. The server and this runner share the code that
//! decides which events a rule sends and what a sent event records.
use super::{
    execution::{Cause, Snapshot, owner, partition, refused},
    *,
};
use commonfabric_core_exec::{
    firing::{self, Allowance, CREATOR_LOST_ACCESS, HOP_LIMIT, Marker, Outcome, Passes, Used},
    issues::{self, Event, Failure, Sent},
    outbox::OutboxResponse,
};
use commonfabric_core_kernel::{FactoredLabel, Label, can_write};
use commonfabric_core_server::{
    connectors::{AgentPayload, agent_bytes},
    due::{self, Step},
};
use commonfabric_core_store::{
    binding::{DueEvent, Row as Stored},
    events::{EventTarget, PrincipalId},
    labels::LabelStore,
    log::EventOutcome,
    outbox::{Outbox, Request},
    schema::{RelationKey, Value as Field},
    sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
};
use std::collections::{BTreeSet, HashMap};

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
    fired: usize,
    /// What the rules could not do, for the report of a later failure.
    pub(super) notes: Vec<String>,
}

struct Held {
    rule: RuleId,
    depth: u32,
    actor: usize,
    /// The view whose read caused the event, where no commit did.
    view: Option<ViewId>,
    due: i64,
}

/// An event that is sent at a time, for the member who last changed it.
struct Timed {
    event: DueEvent,
    actor: usize,
    /// The view whose read caused the event, where no commit did.
    view: Option<ViewId>,
    /// Joins the labels of the event at each time it has had.
    label: TimedLabel,
    /// When it is tried next. An event that cannot be sent at its time is tried
    /// again after a later commit.
    next: i64,
}

impl Rules {
    pub(super) fn note(&mut self, note: String) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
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

    /// The earliest time up to `end` at which a waiting event may be sent.
    pub(super) fn next_due(&self, end: i64) -> Option<i64> {
        let held = self.held.values().map(|h| h.due);
        let timed = self.timed.values().map(|t| t.next);
        held.chain(timed).filter(|&d| d <= end).min()
    }
}

/// An event that a rule sends for the member whose act caused it.
pub(super) struct Firing {
    pub(super) rule: RuleId,
    event: Event,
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
        view.is_none_or(|view| {
            scope == Scope::PerUser && plan.queries[&plan.views[&view].query].issues(plan, id)
        })
    });
    rules.map(|(&id, _)| id).collect()
}

fn relation(plan: &ExecutablePlan, rule: RuleId) -> RelationKey {
    RelationKey {
        lineage: plan.header.lineage,
        relation: RelationId(rule.0),
    }
}

fn scope(plan: &ExecutablePlan, rule: RuleId) -> Option<Scope> {
    match plan.rules.get(&rule)?.principal {
        RulePrincipal::Writer { scope, .. } => Some(scope),
        _ => None,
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
        let mut rules = caused(&plan, view);
        if view.is_none() && !self.role(actor).is_some_and(space::Role::can_write) {
            rules.retain(|rule| !firing::personal(&plan.rules[rule].principal));
        }
        if rules.is_empty() {
            return Ok(());
        }
        self.run_rules((actor, index, view), &rules, None)
    }

    /// As `fire`, for the member that a response's request belongs to.
    pub(super) fn fire_for(&mut self, principal: PrincipalId, index: usize) -> Result<()> {
        let actor = self
            .session_principals
            .iter()
            .rposition(|&p| self.actors[p].session.principal == principal)
            .ok_or("missing requester")?;
        self.fire(actor, index, None)
    }

    /// Sends the events whose allowance renewed, or whose time came, by the
    /// current time.
    pub(super) fn send_held(&mut self) -> Result<()> {
        let mut due: Map<_, BTreeSet<Id>> = Map::new();
        for (&(index, marker), timed) in &mut self.rules.timed {
            if timed.next <= self.time {
                timed.next = i64::MAX;
                let cause = (timed.actor, index, timed.view);
                due.entry(cause).or_default().insert(marker);
            }
        }
        for (&(index, marker), held) in &self.rules.held {
            if held.due <= self.time {
                let cause = (held.actor, index, held.view);
                due.entry(cause).or_default().insert(marker);
            }
        }
        for (cause, mut markers) in due {
            let (_, index, view) = cause;
            // Another session of the member can have sent some by now. An event
            // whose rule cannot run now stays held for its member, and so do
            // the events of the other members.
            markers.retain(|&marker| {
                let key = (index, marker);
                let held = self.rules.held.get_mut(&key);
                let held = held.map(|held| held.due = i64::MAX).is_some();
                held || self.rules.timed.contains_key(&key)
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
        cause: (usize, usize, Option<ViewId>),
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

    fn run_rule(
        &mut self,
        (cause, index, view): (usize, usize, Option<ViewId>),
        rule: RuleId,
        passes: &mut Passes,
        held: Option<&BTreeSet<Id>>,
    ) -> Result<()> {
        let principal = &self.instances[index].plan.verified().rules[&rule].principal;
        let personal = firing::personal(principal);
        let runner = self.runner(cause, index, principal);
        let actor = runner.unwrap_or(cause);
        let mut snap = self.snapshot(actor, index)?;
        let plan = self.instances[index].plan.verified();
        let definition = &plan.rules[&rule];
        let handler = definition.handler;
        let name = call(&plan, rule);
        let Sent { mut events, failed } = match issues::trigger(
            &plan,
            &mut snap.world,
            &snap.session,
            &snap.identity,
            rule,
            &mut self.labels,
        ) {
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
        let order = snap.world.row_order.range(..);
        let order: HashMap<_, _> = order.map(|(row, (at, _))| (row.id, *at)).collect();
        events.sort_by_key(|event| event.owner.map(|row| order.get(&row).copied()));
        let allowance = Allowance::at(&definition.budget, self.time);
        let usage = allowance.usage(rule, &snap.world, &self.labels);
        let mut usage = usage.map_err(debug)?;
        // A member's evidence cannot come from a rule.
        let allowed = !plan.interface.trusted_actions.contains_key(&handler)
            && !plan.interface.reviewed_writers.contains(&handler);
        let relation = relation(&plan, rule);
        self.withdraw_timed((actor, index), rule, (&events, &failed), &snap)?;
        for mut event in events {
            let marker = *event.marker.as_bytes();
            let excluded = held.is_some_and(|due| passes.excludes(marker, due.contains(&marker)));
            if !self.time_came((actor, index, view), rule, excluded, &mut event)? {
                continue;
            }
            let waiting = self.rules.held.get(&(index, marker));
            let depth = waiting.map_or(passes.depth().max(1), |held| held.depth);
            let firing = Firing {
                rule,
                event,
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
            self.rules.timed.remove(&(index, marker));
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
        Ok(())
    }

    /// Forgets the timed events of `rule` that `actor` could have seen and that
    /// the trigger query no longer returns. A row that failed says nothing about
    /// its events.
    fn withdraw_timed(
        &mut self,
        (actor, index): (usize, usize),
        rule: RuleId,
        (events, failed): (&[Event], &[(commonfabric_core_ir::identity::Id, Failure)]),
        snap: &Snapshot,
    ) -> Result<()> {
        let person = self.session_principals[actor];
        let shared = scope(&self.instances[index].plan.verified(), rule) == Some(Scope::PerSpace);
        let failed: BTreeSet<Id> = failed.iter().map(|(row, _)| *row.as_bytes()).collect();
        let mut recorded = vec![];
        let mut hidden = BTreeSet::new();
        for (&(at, marker), timed) in &self.rules.timed {
            if at != index || timed.event.rule != rule.0 {
                continue;
            }
            let visible = self.session_principals[timed.actor] == person
                || shared
                    && self
                        .labels
                        .can_access_id(snap.session.clearance(), &timed.label)
                        .map_err(debug)?;
            let unknown = timed.event.owner.is_some_and(|row| failed.contains(&row));
            if !visible || unknown {
                hidden.insert(marker);
            }
            recorded.push(timed.event.clone());
        }
        let marker = |due: &DueEvent| due.target.owning_row.unwrap_or_default();
        let returned: BTreeSet<Id> = events.iter().map(|e| *e.marker.as_bytes()).collect();
        let gone = due::withdrawn(
            &recorded,
            |due| returned.contains(&marker(due)),
            |due| !hidden.contains(&marker(due)),
        );
        for due in gone {
            self.rules.timed.remove(&(index, marker(due)));
            self.rules.held.remove(&(index, marker(due)));
        }
        Ok(())
    }

    /// Whether `event` may be sent now for `actor`. An event with a later time
    /// is recorded for the member who last changed the event or its time. So is
    /// one that this evaluation excludes, which the next wait sends.
    fn time_came(
        &mut self,
        (actor, index, view): (usize, usize, Option<ViewId>),
        rule: RuleId,
        excluded: bool,
        event: &mut Event,
    ) -> Result<bool> {
        let Some(at) = event.at else { return Ok(true) };
        let key = (index, *event.marker.as_bytes());
        let instance = &self.instances[index];
        let plan = instance.plan.verified();
        let handler = plan.rules[&rule].handler;
        let target = EventTarget {
            instance: instance.id,
            handler: handler.0,
            owning_row: Some(key.1),
        };
        let sent = self
            .store
            .reader()
            .map_err(debug)?
            .read(|s| s.get(relation(&plan, rule), &key.1))
            .map_err(debug)?;
        if sent.is_some() {
            return Ok(false);
        }
        let digest = due::digest(&plan, handler, at, &event.value).map_err(|e| e.to_string())?;
        let recorded = self.rules.timed.get_mut(&key);
        let step = due::step(
            self.time,
            Some(at),
            digest,
            recorded.as_ref().map(|t| &t.event),
        );
        let mut label = event.value.label.clone();
        let mut own = true;
        if let Some(timed) = recorded {
            label = self.labels.join_ids(&timed.label, &label).map_err(debug)?;
            timed.label = label.clone();
            own = self.session_principals[timed.actor] == self.session_principals[actor];
            if step == Step::SendAsRecorded && !own {
                // The next wait sends it for the member that it is recorded for.
                timed.next = timed.next.min(self.time);
            }
        }
        let send = match step {
            Step::Keep => return Ok(false),
            Step::SendAsRecorded => own,
            // The record stays until the event is sent, so an event over its
            // allowance keeps the member who last changed it.
            Step::Send | Step::Record => {
                self.rules.held.remove(&key);
                let event = DueEvent {
                    target,
                    owner: event.owner.map(|row| *row.as_bytes()),
                    rule: rule.0,
                    at,
                    digest,
                    class: 0,
                    writer: vec![],
                    armed: true,
                };
                let send = step == Step::Send && !excluded;
                let timed = Timed {
                    event,
                    actor,
                    view,
                    label: label.clone(),
                    next: if send { i64::MAX } else { at },
                };
                self.rules.timed.insert(key, timed);
                send
            }
        };
        event.value.label = label;
        Ok(send)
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
    plan.handlers[&plan.rules[&rule].handler]
        .exported_verb
        .and_then(|verb| plan.interface.verbs.get(&verb))
        .map_or_else(
            || "a `once` call".into(),
            |verb| format!("`once({})`", text(&verb.name.current)),
        )
}
