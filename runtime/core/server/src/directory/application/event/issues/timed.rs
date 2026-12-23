//! Records the events that wait for a time, and sends them once it has come
//! (VIEW-71). Only a wake sends them, as the person who last changed them.
use super::*;
use crate::{
    due::{self, Step},
    session::chain::{
        self,
        standing::{Decision, Standing},
    },
};
use commonfabric_core_store::binding::DueEvent;

/// How long the events of a person wait whose revocations cannot be read.
const RETRY_MS: i64 = 60_000;

/// An event without a marker.
pub(super) struct Unsent {
    pub target: EventTarget,
    pub marker: [u8; 32],
    /// The row that the call belongs to, where it is inside a `map`.
    pub owner: Option<Id>,
    /// The time before which the event is not sent.
    pub at: Option<i64>,
    /// Whether the evaluation leaves the event to another one.
    pub excluded: bool,
    pub arg: commonfabric_core_exec::Datum,
    /// The label of the argument.
    pub shape: FactoredLabel,
}

/// Who changed an event or its time, as stored with the time.
#[derive(serde::Serialize, serde::Deserialize)]
struct Person {
    actor: PrincipalId,
    standing: Standing,
}

/// The events of one person that a wake sends.
pub(super) struct Wake {
    /// The person, as stored with the times.
    pub person: Vec<u8>,
    pub targets: BTreeSet<Vec<u8>>,
    pub time: i64,
}

/// The person that an evaluation records events for.
pub(super) fn person(actor: PrincipalId, peer: Option<&Peer>) -> HostResult<Vec<u8>> {
    // Without a session, only an unrestricted person's act is evaluated.
    let standing = peer
        .map_or_else(Standing::own, |peer| Standing::new(&peer.verified))
        .ok_or("Invalid scope of a session")?;
    Ok(rmp_serde::to_vec(&Person { actor, standing })?)
}

/// What an evaluation of a rule found.
pub(super) struct Found<'a> {
    pub place: ([u8; 32], &'a InstancePlan),
    pub rule: RuleId,
    pub actor: PrincipalId,
    /// The markers of all events, including those that were sent.
    pub returned: BTreeSet<[u8; 32]>,
    /// The rows that failed, which say nothing about their events.
    pub failed: BTreeSet<[u8; 32]>,
    /// The person that a changed event is recorded for.
    pub person: &'a [u8],
    /// The targets that a wake sends.
    pub due: Option<&'a BTreeSet<Vec<u8>>>,
    pub time: i64,
}

impl Live {
    /// Returns the events to send now. Records those with a later time, and
    /// removes the recorded ones that were withdrawn.
    pub(super) fn wait_for_time(
        mut self,
        found: Found<'_>,
        events: Vec<Unsent>,
        projected: &mut Projection,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Vec<Unsent>)> {
        let (instance, installed) = found.place;
        let plan = &installed.plan;
        let recorded = self.core.store().due_events(instance, found.rule.0)?;
        if recorded.is_empty() && events.iter().all(|event| event.at.is_none()) {
            return Ok((self, events));
        }
        let classes = LabelStore::open(self.core.store())?;
        let labels = &mut projected.labels;
        let mut held = BTreeMap::new();
        for due in &recorded {
            let shape = classes.class_shape(due.class).ok_or("Missing label")?;
            let marker = due.target.owning_row.ok_or("Missing marker")?;
            held.insert(marker, (due, labels.intern(shape.clone())?));
        }

        let mut send = Vec::new();
        let mut set = Vec::new();
        let mut unpin = Vec::new();
        let mut next = None::<i64>;
        for mut event in events {
            let due = held.get(&event.marker);
            // That the event was not sent earlier depends on each time it had.
            if let Some((_, label)) = due {
                event.arg.label = labels.join_ids(&event.arg.label, label)?;
                event.shape = labels.resolve(&event.arg.label)?.clone();
            }
            let due = due.map(|(due, _)| *due);
            let handler = HandlerId(event.target.handler);
            let digest = match event.at {
                Some(at) => due::digest(plan, handler, at, &event.arg)?,
                None => [0; 32],
            };
            let asked = found
                .due
                .is_some_and(|due| due.contains(&event.target.encode()));
            let step = match due::step(found.time, event.at, digest, due) {
                // A wake sends it as this person.
                Step::Send if event.excluded => Step::Record,
                step => step,
            };
            match step {
                Step::Send => {
                    if let Some(due) = due.filter(|due| due.armed) {
                        // Its commit sends it now. The row keeps the label
                        // until then, and no wake sends it as somebody else.
                        let due = DueEvent {
                            digest: [0; 32],
                            armed: false,
                            ..due.clone()
                        };
                        set.push((due, event.shape.clone()));
                        unpin.push(event.target);
                    }
                    send.push(event);
                }
                Step::SendAsRecorded if asked && !event.excluded => send.push(event),
                Step::SendAsRecorded => next = Some(found.time),
                Step::Keep => {}
                Step::Record => {
                    let at = event.at.unwrap_or_default();
                    next = Some(next.map_or(at, |next| next.min(at)));
                    unpin.push(event.target);
                    let due = DueEvent {
                        target: event.target,
                        owner: event.owner.map(|row| *row.as_bytes()),
                        rule: found.rule.0,
                        at,
                        digest,
                        class: 0,
                        writer: found.person.to_vec(),
                        armed: true,
                    };
                    set.push((due, event.shape));
                }
            }
        }

        let shared = matches!(
            plan.rules[&found.rule].principal,
            RulePrincipal::Writer {
                scope: Scope::PerSpace,
                ..
            }
        );
        let session = projected
            .policy
            .session(&projected.session, 0, &projected.labels)
            .map_err(|_| "Missing clearance")?
            .0;
        let mut hidden = BTreeSet::new();
        for (marker, (due, label)) in &held {
            let own = rmp_serde::from_slice::<Person>(&due.writer)?.actor == found.actor;
            let visible = own
                || shared
                    && projected
                        .labels
                        .can_access_id(session.clearance(), label)?;
            if !visible || due.owner.is_some_and(|row| found.failed.contains(&row)) {
                hidden.insert(*marker);
            }
        }
        let marker = |due: &DueEvent| due.target.owning_row.unwrap_or_default();
        let gone: Vec<_> = due::withdrawn(
            &recorded,
            |due| found.returned.contains(&marker(due)),
            |due| !hidden.contains(&marker(due)),
        )
        .map(|due| due.target)
        .collect();
        unpin.extend(&gone);

        if !set.is_empty() || !gone.is_empty() {
            restore::unpin_issues(self.core.store().path(), &unpin)?;
            let mut store = self.core.into_store()?;
            let mut classes = LabelStore::open(&store)?;
            let set = classes.write(&mut store, |tx| {
                set.into_iter()
                    .map(|(due, shape)| {
                        let class = tx.intern_class_shape(&shape)?;
                        Ok(DueEvent { class, ..due })
                    })
                    .collect::<commonfabric_core_store::labels::Result<Vec<_>>>()
            })?;
            store.set_due_events(&set, &gone)?;
            self.core = SpaceInstance::open(store, settings.sender_role)?;
            settings.configure(&mut self.core);
        }
        if let Some(at) = next
            && let Some(directory) = self.application.directory.upgrade()
        {
            directory.wake_by(self.core.space_id(), at)?;
        }
        Ok((self, send))
    }

    /// Sends the events whose time has come by `time`, each as the person who
    /// last changed it. Returns the time at which to look again.
    pub(in crate::directory) fn send_due_events(
        mut self,
        time: i64,
        policy: Option<&chain::Policy>,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Option<i64>)> {
        let mut next = None;
        let mut groups = BTreeMap::<_, Vec<DueEvent>>::new();
        for due in self.core.store().events_due_by(time)? {
            let group = (due.target.instance, due.writer.clone());
            groups.entry(group).or_default().push(due);
        }
        for ((instance, writer), due) in groups {
            let Person { actor, standing } = rmp_serde::from_slice(&writer)?;
            let key = Id::from_bytes(instance);
            let row = self.reader.borrow_mut().read(|s| s.instance(key))?;
            let installed = match row {
                Some(row) => installation(&mut self.reader.borrow_mut(), key, actor, row.plan)?,
                None => None,
            };
            let rules = installed.as_ref().map(|i| &i.plan.rules);
            let (due, retired) = due
                .into_iter()
                .partition::<Vec<_>, _>(|due| rules.is_some_and(|r| r.contains_key(&RuleId(due.rule))));
            let retired: Vec<_> = retired.iter().map(|due| due.target).collect();
            self = self.set_due(&[], &retired, settings)?;
            let Some(installed) = installed.filter(|_| !due.is_empty()) else {
                continue;
            };
            match standing.decide(self.core.role(actor), policy, time as u64) {
                Decision::Later => next = Some(time + RETRY_MS),
                Decision::Hold => {
                    let space = crate::auth::redacted_space(&self.core.space_id());
                    crate::auth::log_error(
                        &format!("An event at a time was not sent in {space}"),
                        "The access that it was set with has ended",
                    );
                    let held: Vec<_> = due
                        .into_iter()
                        .map(|due| DueEvent { armed: false, ..due })
                        .collect();
                    self = self.set_due(&held, &[], settings)?;
                }
                Decision::Refuse(reason) => {
                    for due in &due {
                        self = self.refuse_due((instance, &installed), due, actor, reason, settings)?;
                    }
                    self.publish_response(instance)?;
                }
                Decision::Send => {
                    self = self.prepare_actor(actor, instance, &installed, settings)?;
                    let targets: BTreeSet<_> = due.iter().map(|due| due.target.encode()).collect();
                    let mut scan = LocalScan {
                        batch: None,
                        retained: Some(DeferredScan {
                            writer: RuleWriter::new(actor, None),
                            deadline: 0,
                            targets: targets.clone(),
                            failed: Default::default(),
                        }),
                        wake: Some(Wake {
                            person: writer,
                            targets,
                            time,
                        }),
                        deferred: Default::default(),
                        unseen: Default::default(),
                        failed: Default::default(),
                    };
                    let (changed, retry);
                    (self, changed, retry) = self.evaluate_issues(
                        None,
                        actor,
                        (instance, &installed),
                        None,
                        (Some(&mut scan), None),
                        settings,
                    )?;
                    next = next.into_iter().chain(retry.map(|at| at as i64)).min();
                    if changed {
                        self.publish_response(instance)?;
                    }
                }
            }
        }
        // An event that could not be sent is tried again after the next commit
        // or when the space next opens (VIEW-71).
        let later = self.core.store().next_due_event(time)?;
        Ok((self, next.into_iter().chain(later).min()))
    }

    fn set_due(
        mut self,
        set: &[DueEvent],
        gone: &[EventTarget],
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        if !set.is_empty() || !gone.is_empty() {
            let mut store = self.core.into_store()?;
            store.set_due_events(set, gone)?;
            self.core = SpaceInstance::open(store, settings.sender_role)?;
            settings.configure(&mut self.core);
        }
        Ok(self)
    }

    /// Records that the event of a person who may no longer write was refused,
    /// so its call reads as an error and nobody sends it.
    fn refuse_due(
        mut self,
        (instance, installed): ([u8; 32], &InstancePlan),
        due: &DueEvent,
        actor: PrincipalId,
        reason: ReasonClass,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        let time = now() as i64;
        let id = due.target.owning_row.ok_or("Missing marker")?;
        self = self.with_ingress()?;
        let admitted = self.application.reserved()?.admit(
            actor,
            due.target,
            Some(id.to_vec()),
            time,
            time,
        )?;
        let Some(Admission::New(entry)) = admitted else {
            // The event was sent before, and its marker says what came of it.
            return self.set_due(&[], &[due.target], settings);
        };
        let queued = entry.queue(installed.hash.0, vec![], None, time, id);
        let plan = &installed.plan;
        let relation = RelationKey {
            lineage: plan.header.lineage,
            relation: RelationId(due.rule),
        };
        let scope = plan.relations[&relation.relation].scope;
        let mut store = self.core.into_store()?;
        let mut classes = LabelStore::open(&store)?;
        let shape = classes.class_shape(due.class).ok_or("Missing label")?;
        let error = Used::unknown().refusal(shape, did(&actor.0))?;
        let error = classes.write(&mut store, |tx| tx.intern_class_shape(&error))?;
        let marker = Marker {
            id,
            instance,
            owner: due
                .owner
                .unwrap_or_else(|| owner(instance, actor.0, scope)),
            partition: if scope == Scope::PerSpace {
                0
            } else {
                crate::exec_core::partition(actor)
            },
            class: due.class,
            depth: 1,
            actor: actor.0,
            time,
            request: None,
            outcome: Outcome::Failed(reason, error),
        };
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        overlay
            .upserts
            .push((relation, marker.row(store.indexes(relation)?)));
        let report = commit(
            &mut store,
            &mut self.application.sequencing,
            &self.application.effects,
            Some(plan),
            queued,
            (overlay, vec![], Effects::default()),
            None,
        )?;
        restore::materialized_issue(store.path(), due.target)?;
        let mut store = Self::install_batch(&mut self.engine, &mut self.application, store, &report)?;
        self.application.replenish(&mut store)?;
        self.core = SpaceInstance::open(store, settings.sender_role)?;
        settings.configure(&mut self.core);
        Ok(self)
    }
}
