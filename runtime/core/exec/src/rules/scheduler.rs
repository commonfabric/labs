//! Admits durable rule events before new work and executes one target turn at a time.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    ops::RangeInclusive,
    time::{Duration, UNIX_EPOCH},
};

use commonfabric_core_ir::plan::{RuleBudget, RuleMode};
use commonfabric_core_kernel::FactoredLabel;
use commonfabric_core_oplib::Fuel;
use commonfabric_core_store::schema::outcome::ReasonClass;
use commonfabric_core_store::{
    binding::{Error, Result},
    events::{Admission, EventTarget, PrincipalId},
    labels::LabelStore,
    log::{EventOutcome, RefusalReason},
    park::ParkSchedule,
    schema::RelationKey,
    sequencer::{BatchOptions, BatchReport, EventOverlay, OverlayView, QueuedEvent, RowId},
    two_commit::{Handoff, Space, SpaceId, Ticket, Usage, encode_label},
};

use super::trigger::{Changes, check_flow};

/// A resolved subscription from the installed rule and its query dependencies.
#[derive(Clone)]
pub enum Trigger {
    /// Each handoff has the principal of the commit that triggered it (VIEW-90).
    Writer {
        space: SpaceId,
        relation: RelationKey,
        keys: RangeInclusive<RowId>,
    },
    Writes {
        space: SpaceId,
        relation: RelationKey,
        keys: RangeInclusive<RowId>,
    },
    Schedule {
        due_ms: u64,
    },
    Demand {
        key: RowId,
        response: RelationKey,
    },
    Freshness {
        every_ms: u64,
    },
}

/// Installed rules are addressed by destination and permanent rule identifier.
#[derive(Clone)]
pub struct Rule {
    pub id: u32,
    pub destination: SpaceId,
    pub trigger: Trigger,
    pub mode: RuleMode,
    pub principal: [u8; 32],
    pub installer: [u8; 32],
    pub target: EventTarget,
    pub plan: [u8; 32],
    pub budget: RuleBudget,
    /// Verified upper bounds reserved before entering the handler.
    pub cost: Usage,
}

/// External work has no ingress, depth, or internal retry key supplied by the caller.
pub struct Action {
    pub principal: [u8; 32],
    pub target: EventTarget,
    pub plan: [u8; 32],
    pub arguments: Vec<commonfabric_core_store::log::LoggedArgument>,
    pub seed: [u8; 32],
}

/// Lifecycle observation for fault injection. Only the synced stage publishes a report.
pub enum Stage<'a> {
    BeforeSync(SpaceId),
    Synced(SpaceId, &'a BatchReport),
    Enqueued(Ticket),
}

/// Trusted host integration. Ordinary actions and firings use the same handler
/// and commit gate. Only the engine supplies the firing context.
pub trait Host {
    /// Rechecks the acting or installing principal against current grants.
    fn access(&self, rule: &Rule, principal: [u8; 32], labels: &LabelStore, now_ms: i64) -> bool;

    /// Executes provisionally. Handler faults are refused overlays and are
    /// charged. A storage error aborts the entire transaction. A foreign
    /// trigger exposes only its source's durable read interface.
    fn run(
        &self,
        event: &QueuedEvent,
        trigger: Option<&Handoff>,
        source: Option<&Space<'_>>,
        view: &mut OverlayView<'_>,
        fuel: &mut Fuel,
    ) -> Result<EventOverlay>;

    /// Applies ordinary write admission and commit policy to every handler.
    fn check(
        &self,
        event: &QueuedEvent,
        view: &OverlayView<'_>,
        writes: &EventOverlay,
    ) -> std::result::Result<(), RefusalReason>;

    /// Observes sequencing boundaries without exposing provisional writes.
    fn observe(&self, _stage: Stage<'_>) {}
}

pub(super) struct Waiting {
    pub firing: Handoff,
    event: QueuedEvent,
}

/// Single owner of an ordered set of active space queues.
pub struct Engine<'a> {
    spaces: BTreeMap<SpaceId, Space<'a>>,
    rules: Vec<Rule>,
    queue: Vec<Waiting>,
    limit: u32,
    needs_reopen: bool,
}

struct Charge {
    interval: u64,
    usage: Usage,
}

impl<'a> Engine<'a> {
    /// Reconciles B's existing outcomes before permitting A to coalesce new work.
    pub fn open(spaces: Vec<Space<'a>>, mut rules: Vec<Rule>, limit: u32) -> Result<Self> {
        let mut active = BTreeMap::new();
        for space in spaces {
            if active.insert(space.id(), space).is_some() {
                return Err(Error::Format("Duplicate space"));
            }
        }
        rules.sort_by_key(|r| (r.id, r.destination));
        if rules
            .windows(2)
            .any(|w| (w[0].id, w[0].destination) == (w[1].id, w[1].destination))
            || rules.iter().any(|r| {
                r.budget.interval_seconds == 0
                    || r.budget.interval_seconds > u64::MAX / 1000
                    || matches!(r.trigger, Trigger::Freshness { every_ms: 0 })
                    || r.cost.fuel == 0
                    || !active.contains_key(&r.destination)
            })
        {
            return Err(Error::Format("Invalid rule configuration"));
        }
        let mut engine = Self {
            spaces: active,
            rules,
            queue: vec![],
            limit,
            needs_reopen: false,
        };
        for id in engine.spaces.keys().copied().collect::<Vec<_>>() {
            for receipt in engine.space(id).receipts()? {
                let ticket = receipt.ticket;
                if let Some(source) = engine.spaces.get(&ticket.source)
                    && source.acknowledged(id, &receipt)?
                {
                    engine
                        .spaces
                        .get_mut(&id)
                        .ok_or(Error::Format("Missing handoff destination"))?
                        .release_receipt(ticket, receipt.principal, &receipt.target)?;
                }
            }
        }
        let pending = engine
            .spaces
            .values()
            .map(Space::pending)
            .collect::<Result<Vec<_>>>()?;
        for h in pending.into_iter().flatten() {
            engine.enqueue(h, 0)?;
        }
        Ok(engine)
    }

    fn ready(&self) -> Result<()> {
        if self.needs_reopen {
            return Err(Error::Format("Reopen after interrupted rule delivery"));
        }
        Ok(())
    }

    /// Returns an active source for a durable read.
    pub fn space(&self, id: SpaceId) -> &Space<'a> {
        &self.spaces[&id]
    }

    /// Applies an authority turn between admission and firing without
    /// replacing the queue or the space's ingress reservations.
    pub fn write_labels<T>(
        &mut self,
        id: SpaceId,
        write: impl FnOnce(
            &mut commonfabric_core_store::labels::LabelWriteTx<'_, '_>,
        ) -> commonfabric_core_store::labels::Result<T>,
    ) -> commonfabric_core_store::labels::Result<T> {
        self.ready()?;
        self.spaces
            .get_mut(&id)
            .ok_or(Error::Format("Missing space"))?
            .write_labels(write)
    }

    /// Lists pending work and hold deadlines for the trusted host.
    pub fn pending(&self) -> impl Iterator<Item = (&Handoff, u64, Option<u64>)> {
        self.queue
            .iter()
            .map(|w| (&w.firing, w.event.ingress, w.firing.held_until))
    }

    /// Closes every writer. Unfinished work remains in its source file.
    pub fn park(self) -> Result<()> {
        for space in self.spaces.into_values() {
            space.park()?
        }
        Ok(())
    }

    /// Reserves target ingress in the same turn as the source sync.
    fn enqueue(&mut self, h: Handoff, now: i64) -> Result<()> {
        if let Some(w) = self.queue.iter_mut().find(|w| w.firing.ticket == h.ticket) {
            w.event.evidence = Some(encode_label(&h.label)?);
            w.firing = h;
            w.firing.held_until = None;
            return Ok(());
        }
        let target = self
            .spaces
            .get_mut(&h.destination)
            .ok_or(Error::Format("Missing target space"))?;
        match target.admit(
            PrincipalId(h.principal),
            h.target,
            Some(h.ticket.retry_key()),
            now,
        )? {
            Admission::New(admitted) => {
                let event =
                    admitted.queue(h.plan, vec![], Some(encode_label(&h.label)?), now, h.key);
                self.queue.push(Waiting { firing: h, event });
            }
            Admission::Redelivery { outcome, .. } => {
                self.ack(&h, &EventOutcome::decode(&outcome)?)?;
            }
            _ => return Err(Error::Format("Cannot admit pending firing")),
        }
        Ok(())
    }

    fn ack(&mut self, h: &Handoff, outcome: &EventOutcome) -> Result<()> {
        let ticket = h.ticket;
        self.spaces
            .get_mut(&ticket.source)
            .ok_or(Error::Format("Missing handoff source"))?
            .acknowledge(ticket, outcome)?;
        self.spaces
            .get_mut(&h.destination)
            .ok_or(Error::Format("Missing handoff destination"))?
            .release_receipt(ticket, h.principal, &h.target.encode())
    }

    /// Allocates every external ingress from the same durable reservation as retries.
    pub fn submit(
        &mut self,
        id: SpaceId,
        actions: Vec<Action>,
        now: i64,
        host: &impl Host,
    ) -> Result<BatchReport> {
        self.ready()?;
        // Each firing owns a separate durable batch and acknowledgement.
        // Drain this destination before reserving any later local ingress.
        while self.step_for(Some(id), now, host)?.is_some() {}
        let space = self
            .spaces
            .get_mut(&id)
            .ok_or(Error::Format("Missing source space"))?;
        let mut events = vec![];
        for a in actions {
            let Admission::New(admitted) =
                space.admit(PrincipalId(a.principal), a.target, None, now)?
            else {
                return Err(Error::Format("Action refused at admission"));
            };
            events.push(admitted.queue(a.plan, a.arguments, None, now, a.seed));
        }
        self.commit(id, events, None, now, host)
    }

    /// Runs the oldest eligible firing. Held classes cannot block other classes.
    pub fn step(&mut self, now: i64, host: &impl Host) -> Result<Option<BatchReport>> {
        self.ready()?;
        self.step_for(None, now, host)
    }

    fn step_for(
        &mut self,
        destination: Option<SpaceId>,
        now: i64,
        host: &impl Host,
    ) -> Result<Option<BatchReport>> {
        let time = u64::try_from(now).map_err(|_| Error::Format("Invalid rule time"))?;
        for index in 0..self.queue.len() {
            let w = &self.queue[index];
            if destination.is_some_and(|id| w.firing.destination != id)
                || w.firing.held_until.is_some_and(|until| until > time)
            {
                continue;
            }
            let h = w.firing.clone();
            let rule = self
                .rules
                .iter()
                .find(|r| {
                    r.destination == h.destination
                        && r.id == h.rule
                        && r.plan == h.plan
                        && r.target == h.target
                        && (matches!(r.trigger, Trigger::Writer { .. })
                            || r.principal == h.principal)
                })
                .ok_or(Error::Format("Unresolved pending rule"))?
                .clone();
            let period = rule.budget.interval_seconds * 1000;
            let interval = time / period;
            let used = self
                .space(h.destination)
                .usage(rule.id, &h.label, interval)?;
            let charge = if h.depth > self.limit {
                None
            } else if rule.cost.fuel > rule.budget.fuel.saturating_sub(used.fuel)
                || rule.cost.effects > rule.budget.effects.saturating_sub(used.effects)
            {
                let until = (interval + 1).saturating_mul(period);
                self.spaces
                    .get_mut(&h.ticket.source)
                    .unwrap()
                    .hold(h.ticket, until)?;
                self.queue[index].firing.held_until = Some(until);
                continue;
            } else {
                Some(Charge {
                    interval,
                    usage: Usage {
                        fuel: used.fuel + rule.cost.fuel,
                        effects: used.effects + rule.cost.effects,
                    },
                })
            };
            let mut event = w.event.clone();
            event.admitted_at_ms = now;
            let report = self.commit(
                h.destination,
                vec![event],
                Some((&h, &rule, charge)),
                now,
                host,
            )?;
            self.queue.remove(index);
            self.needs_reopen = true;
            self.ack(&h, &report.outcomes[0].1)?;
            self.needs_reopen = false;
            return Ok(Some(report));
        }
        Ok(None)
    }

    fn commit(
        &mut self,
        id: SpaceId,
        events: Vec<QueuedEvent>,
        firing: Option<(&Handoff, &Rule, Option<Charge>)>,
        now: i64,
        host: &impl Host,
    ) -> Result<BatchReport> {
        let mut space = self
            .spaces
            .remove(&id)
            .ok_or(Error::Format("Missing space"))?;
        let result = self.turn(&mut space, events, firing, now, host);
        self.spaces.insert(id, space);
        let (report, staged) = result?;
        // Once a batch has synced, a failed enqueue must go through durable
        // redelivery before this engine can accept any more submissions.
        self.needs_reopen = true;
        host.observe(Stage::Synced(id, &report));
        for h in staged {
            let ticket = h.ticket;
            self.enqueue(h, now)?;
            host.observe(Stage::Enqueued(ticket));
        }
        self.needs_reopen = false;
        Ok(report)
    }

    fn turn(
        &self,
        space: &mut Space<'a>,
        events: Vec<QueuedEvent>,
        firing: Option<(&Handoff, &Rule, Option<Charge>)>,
        now: i64,
        host: &impl Host,
    ) -> Result<(BatchReport, Vec<Handoff>)> {
        let id = space.id();
        let labels =
            LabelStore::open(space.store()).map_err(|_| Error::Format("Invalid rule authority"))?;

        let parent = firing.as_ref().map(|(h, _, _)| *h);
        let changes = RefCell::new(Changes {
            source: id,
            generation: space.durable().generation,
            batch: space.durable().batch + 1,
            parent,
            waiting: &self.queue,
            staged: vec![],
        });
        let mut run = |event: &QueuedEvent, view: &mut OverlayView<'_>| {
            let refuse = |class| {
                Ok(EventOverlay::new(EventOutcome::Refused(
                    RefusalReason::class(class),
                )))
            };
            let mut fuel = Fuel::new(firing.as_ref().map_or(1_048_576, |(_, r, _)| r.cost.fuel));
            if let Some((_, r, charge)) = &firing {
                if charge.is_none() {
                    return refuse(ReasonClass::Budget);
                }
                if !host.access(r, event.principal, &labels, now)
                    || !host.access(r, r.installer, &labels, now)
                {
                    return refuse(ReasonClass::Policy);
                }
            }
            let source = parent.and_then(|h| self.spaces.get(&h.ticket.source));
            let result = host.run(event, parent, source, view, &mut fuel)?;
            if !result.rule_firings.is_empty() || !result.plane_records.is_empty() {
                return refuse(ReasonClass::Invalid);
            }
            if let Some((_, r, _)) = &firing
                && result.outbox.len() > r.cost.effects as usize
            {
                return refuse(ReasonClass::Budget);
            }
            Ok(result)
        };
        let trigger_error = RefCell::new(None);
        let mut check = |event: &QueuedEvent, view: &OverlayView<'_>, overlay: &EventOverlay| {
            host.check(event, view, overlay)?;
            if let Some(h) = parent {
                check_flow(&labels, &h.label, view, overlay)?
            }
            changes
                .borrow_mut()
                .observe(&self.rules, &labels, view, overlay, event.principal)
                .map_err(|err| {
                    *trigger_error.borrow_mut() = Some(err);
                    RefusalReason::class(ReasonClass::Policy)
                })
        };
        let options = BatchOptions {
            coarse_time_ms: now,
            check: Some(&mut check),
            write_plane: Some(Box::new(|writer, _| {
                if let Some(error) = trigger_error.take() {
                    return Err(error);
                }
                for h in &changes.borrow().staged {
                    h.stage(writer)?
                }
                if let Some((h, r, Some(charge))) = &firing {
                    charge
                        .usage
                        .stage(writer, r.id, &h.label, charge.interval)?;
                }
                host.observe(Stage::BeforeSync(id));
                Ok(())
            })),
            ..Default::default()
        };
        let report = space.submit(events, &mut run, options)?;
        Ok((report, changes.into_inner().staged))
    }

    /// Admits only declared, due time transitions. A repeated wake in a
    /// freshness interval resolves to the same durable edge.
    pub fn wake_due(&mut self, now: i64) -> Result<()> {
        self.ready()?;
        let time = u64::try_from(now).map_err(|_| Error::Format("Invalid wake time"))?;
        for r in self.rules.clone() {
            let due = match r.trigger {
                Trigger::Schedule { due_ms } if due_ms <= time => due_ms,
                Trigger::Freshness { every_ms } if time >= every_ms => time / every_ms * every_ms,
                _ => continue,
            };
            self.signal(&r, [0; 32], format!("clock/{due}"), now)?;
        }
        Ok(())
    }

    /// A subscription's first consumer can request missing data. The host
    /// supplies its durable subscription identifier for redelivery.
    pub fn first_consumer(
        &mut self,
        space: SpaceId,
        rule: u32,
        subscription: u64,
        now: i64,
    ) -> Result<()> {
        self.ready()?;
        let r = self
            .rules
            .iter()
            .find(|r| r.id == rule && r.destination == space)
            .ok_or(Error::Format("Missing demand rule"))?
            .clone();
        let Trigger::Demand { key, response } = r.trigger else {
            return Err(Error::Format("Unexpected demand trigger"));
        };
        if self
            .space(space)
            .store()
            .reader()?
            .read(|s| s.get(response, &key))?
            .is_none()
        {
            self.signal(&r, key, format!("subscription/{subscription}"), now)?;
        }
        Ok(())
    }

    fn signal(&mut self, r: &Rule, key: RowId, edge: String, now: i64) -> Result<()> {
        let space = self
            .spaces
            .get_mut(&r.destination)
            .ok_or(Error::Format("Missing destination"))?;
        let mut h = Handoff {
            ticket: Ticket {
                source: r.destination,
                generation: space.durable().generation,
                batch: space.durable().batch,
                ordinal: 0,
            },
            destination: r.destination,
            rule: r.id,
            key,
            depth: 1,
            label: FactoredLabel::default(),
            principal: r.principal,
            target: r.target,
            plan: r.plan,
            held_until: None,
        };
        if space.activate(&mut h, &edge)? {
            self.needs_reopen = true;
            self.enqueue(h, now)?;
            self.needs_reopen = false;
        }
        Ok(())
    }

    /// Exports the next deadline and watched spaces to the park directory.
    pub fn schedule(&self, id: SpaceId, now_ms: u64) -> ParkSchedule {
        let mut schedule = ParkSchedule::default();
        for entry in self
            .queue
            .iter()
            .filter(|entry| entry.firing.destination == id)
        {
            let due = UNIX_EPOCH + Duration::from_millis(entry.firing.held_until.unwrap_or(now_ms));
            schedule.next_due = Some(schedule.next_due.map_or(due, |old| old.min(due)));
        }
        for r in self.rules.iter().filter(|r| r.destination == id) {
            match r.trigger {
                Trigger::Writes { space, .. } | Trigger::Writer { space, .. } if space != id => {
                    schedule.watched_spaces.push(space)
                }
                Trigger::Schedule { .. } | Trigger::Freshness { .. } => {
                    let due_ms = match r.trigger {
                        Trigger::Schedule { due_ms } if due_ms > now_ms => due_ms,
                        Trigger::Freshness { every_ms } => {
                            now_ms.saturating_add(every_ms - now_ms % every_ms)
                        }
                        _ => continue,
                    };
                    let due = UNIX_EPOCH + Duration::from_millis(due_ms);
                    schedule.next_due = Some(schedule.next_due.map_or(due, |old| old.min(due)));
                }
                _ => {}
            }
        }
        schedule.watched_spaces.sort();
        schedule.watched_spaces.dedup();
        schedule
    }
}
