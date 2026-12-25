//! Keeps the times of the events that wait for one, and sends each event once
//! its time has come (VIEW-71).
use super::*;
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_store::binding::DueEvent;

/// How many times are stored together.
const PORTION: usize = 256;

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

/// What an evaluation of a rule found.
pub(super) struct Found<'a> {
    pub place: ([u8; 32], &'a InstancePlan),
    pub rule: RuleId,
    /// The person whose events these are, where they belong to one.
    pub person: Option<PrincipalId>,
    /// The markers of all events, including those that were sent. None where
    /// the evaluation may have missed some, so that it withdraws nothing.
    pub returned: Option<BTreeSet<[u8; 32]>>,
    /// The rows that failed, which say nothing about their events.
    pub failed: BTreeSet<[u8; 32]>,
    pub time: i64,
}

/// The time after `now` at which an event with a period is due, where it was
/// due at `at`.
fn after(at: i64, period: i64, now: i64) -> i64 {
    at.saturating_add(((now - at) / period + 1).saturating_mul(period))
}

/// The key under which the event of a period is admitted once for each time.
pub(super) fn retry_key(marker: [u8; 32], at: i64) -> [u8; 32] {
    content_hash(&[&marker[..], &at.to_be_bytes()].concat())
}

impl Live {
    /// Returns when the event of the period of `rule` was due, where that was
    /// at `now` or earlier. The first evaluation with this period starts it.
    pub(super) fn period_due(
        mut self,
        (instance, id): ([u8; 32], RuleId),
        rule: &RuleDef,
        now: i64,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Option<i64>)> {
        let (RuleTrigger::Schedule { minutes }, RulePrincipal::Writer { site, .. }) =
            (&rule.trigger, &rule.principal)
        else {
            return Err("Missing period".into());
        };
        let period = i64::try_from(minutes * 60_000)?;
        let marker = issues::periodic(&self.application.identity, Id::from_bytes(instance), *site)
            .map_err(|_| "Invalid period")?;
        let target = EventTarget {
            instance,
            handler: rule.handler.0,
            owning_row: Some(*marker.as_bytes()),
        };
        let recorded = self.core.store().due_events(instance, id.0)?;
        // A later time was stored while the clock was ahead.
        let latest = now.saturating_add(period);
        if let [due] = &recorded[..]
            && due.period == Some(period)
            && due.target == target
            && due.at <= latest
        {
            let at = due.at;
            return Ok((self, (at <= now).then_some(at)));
        }
        let gone = Vec::from_iter(recorded.iter().map(|due| due.target));
        // An upgrade that changes only the verb keeps the time.
        let at = (recorded.iter())
            .find(|due| due.period == Some(period) && due.target.owning_row == target.owning_row)
            .map_or(latest, |due| due.at.min(latest));
        let due = DueEvent {
            target,
            owner: None,
            user: None,
            rule: id.0,
            at,
            period: Some(period),
            class: 0,
        };
        self = self.set_due_times(&[due], &gone, settings)?;
        Ok((self, (at <= now).then_some(at)))
    }

    /// Moves the time of a period past `now`, once its event was sent or there
    /// was none to send.
    pub(super) fn next_period(
        self,
        (instance, id): ([u8; 32], RuleId),
        now: i64,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        let recorded = self.core.store().due_events(instance, id.0)?;
        let next = recorded.into_iter().filter_map(|due| {
            let at = after(due.at, due.period?, now);
            (due.at <= now).then_some(DueEvent { at, ..due })
        });
        self.set_due_times(&Vec::from_iter(next), &[], settings)
    }

    /// Stores the times, and wakes the space at the first of those in `set`.
    fn set_due_times(
        mut self,
        set: &[DueEvent],
        gone: &[EventTarget],
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        self = self.change_store(settings, |store| Ok(store.set_due_events(set, gone)?))?;
        if let Some(at) = set.iter().map(|due| due.at).min()
            && let Some(directory) = self.application.directory.upgrade()
        {
            directory.wake_by(self.core.space_id(), at)?;
        }
        Ok(self)
    }

    /// Returns the events to send now. Records the times of the others, and
    /// removes those of events that were withdrawn.
    pub(super) fn wait_for_time(
        mut self,
        found: Found<'_>,
        events: Vec<Unsent>,
        labels: &mut LabelDictionary,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Vec<Unsent>)> {
        let recorded = self.core.store().due_events(found.place.0, found.rule.0)?;
        if recorded.is_empty() && events.iter().all(|event| event.at.is_none()) {
            return Ok((self, events));
        }
        let user = found.person.map(|person| person.0);
        let marker = |due: &DueEvent| due.target.owning_row.unwrap_or_default();
        let held: BTreeMap<_, _> = recorded.iter().map(|due| (marker(due), due)).collect();
        let classes = LabelStore::open(self.core.store())?;
        let mut send = Vec::new();
        let mut set = Vec::new();
        // An upgrade can give a call another verb.
        let mut replaced = Vec::new();
        for mut event in events {
            let due = held.get(&event.marker);
            // That the event was not sent earlier depends on each time it had.
            if let Some(due) = due {
                let earlier = classes.class_shape(due.class).ok_or("Missing label")?;
                let earlier = labels.intern(earlier.clone())?;
                event.arg.label = labels.join_ids(&event.arg.label, &earlier)?;
                event.shape = labels.resolve(&event.arg.label)?.clone();
            }
            let other = due.filter(|due| due.target != event.target);
            // A wake follows for an event that this evaluation leaves out after
            // its time was moved into the past.
            let waits = (event.at).is_some_and(|at| at > found.time)
                || event.at.is_some() && event.excluded && due.is_some();
            if event.excluded && !waits {
                continue;
            }
            replaced.extend(other.map(|due| due.target));
            // The transaction that sends an event removes the time of its target.
            if let Some(at) = event.at.filter(|_| waits || other.is_some()) {
                let same = |due: &&DueEvent| {
                    due.at == at
                        && due.target == event.target
                        && classes.class_shape(due.class) == Some(&event.shape)
                };
                if !due.is_some_and(same) {
                    let due = DueEvent {
                        target: event.target,
                        owner: event.owner.map(|row| *row.as_bytes()),
                        user,
                        rule: found.rule.0,
                        at,
                        period: None,
                        class: 0,
                    };
                    set.push((due, event.shape.clone()));
                }
            }
            if !waits {
                send.push(event);
            }
        }
        let gone: Vec<_> = recorded
            .iter()
            .filter(|due| due.user == user)
            .filter(|due| (found.returned.as_ref()).is_some_and(|r| !r.contains(&marker(due))))
            .filter(|due| due.owner.is_none_or(|row| !found.failed.contains(&row)))
            .map(|due| due.target)
            .chain(replaced)
            .collect();
        if set.is_empty() && gone.is_empty() {
            return Ok((self, send));
        }

        // Whichever evaluation finds the event at its time may send it.
        let path = self.core.store().path();
        let set_targets = set.iter().map(|(due, _)| due.target);
        restore::unpin_issues(path, &Vec::from_iter(set_targets.chain(gone.clone())))?;
        let next = set.iter().map(|(due, _)| due.at).min();
        self = self.change_store(settings, |store| {
            store.set_due_events(&[], &gone)?;
            let mut classes = LabelStore::open(store)?;
            // A list can have more times than one transaction may write.
            for some in set.chunks(PORTION) {
                let some = classes.write(store, |tx| {
                    some.iter()
                        .map(|(due, shape)| {
                            let class = tx.intern_class_shape(shape)?;
                            Ok(DueEvent {
                                class,
                                ..due.clone()
                            })
                        })
                        .collect::<commonfabric_core_store::labels::Result<Vec<_>>>()
                })?;
                store.set_due_events(&some, &[])?;
            }
            Ok(())
        })?;
        if let Some(at) = next
            && let Some(directory) = self.application.directory.upgrade()
        {
            directory.wake_by(self.core.space_id(), at)?;
        }
        Ok((self, send))
    }

    /// Changes the store outside an event, and opens the space again.
    pub(super) fn change_store(
        mut self,
        settings: &CreationPolicy,
        write: impl FnOnce(&mut Store) -> HostResult<()>,
    ) -> HostResult<Self> {
        let mut store = self.core.into_store()?;
        write(&mut store)?;
        self.core = SpaceInstance::open(store, settings.sender_role)?;
        settings.configure(&mut self.core);
        Ok(self)
    }

    /// When to look again for an evaluation that no person's act started, if
    /// another turn holds one of the `busy` spaces that it has to read. What a
    /// person's act started runs without that space (VIEW-95).
    pub(super) fn after_busy(&self, busy: &BTreeSet<SpaceId>) -> Option<i64> {
        let directory = self.application.directory.upgrade()?;
        let occupied =
            |space: &SpaceId| !directory.elsewhere(*space) && directory.admit_local(*space).is_ok();
        (busy.iter().any(occupied))
            .then(|| (now() as i64).saturating_add(crate::directory::create::RESEND_MS))
    }

    /// Sends the events whose time has come by `time`. Returns the time at
    /// which to look again. An event that could not be sent is tried again
    /// after the next commit or when the space next opens, or in a moment where
    /// it needs a space that is occupied.
    pub(in crate::directory) fn send_due_events(
        mut self,
        time: i64,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, Option<i64>)> {
        let mut groups = BTreeMap::<_, Vec<DueEvent>>::new();
        for due in self.core.store().events_due_by(time)? {
            let group = (due.target.instance, due.user);
            groups.entry(group).or_default().push(due);
        }
        let mut renewed = None;
        for ((instance, user), due) in groups {
            let id = Id::from_bytes(instance);
            let user = user.map(PrincipalId);
            let row = self.reader.borrow_mut().read(|s| s.instance(id))?;
            let installed = match row {
                Some(row) => match self.installed_plan(id, row.plan)? {
                    Delayed::Ready(installed) => Some(*installed),
                    // A later build can accept the plan (LIFE-98).
                    Delayed::Refused => {
                        self.application.unevaluated.refused = true;
                        continue;
                    }
                    Delayed::Gone => None,
                },
                None => None,
            };
            // An upgrade can leave out a call or change its scope, and an
            // instance can be removed.
            let (due, gone): (Vec<_>, Vec<_>) = due.into_iter().partition(|due| {
                let plan = installed.as_ref().map(|installed| &installed.plan);
                plan.and_then(|plan| plan.rules.get(&RuleId(due.rule)))
                    .is_some_and(|rule| {
                        matches!(rule.principal, RulePrincipal::Writer { .. })
                            && firing::personal(&rule.principal) == user.is_some()
                    })
            });
            let gone = Vec::from_iter(gone.into_iter().map(|due| due.target));
            if !gone.is_empty() {
                self =
                    self.change_store(settings, |store| Ok(store.set_due_events(&[], &gone)?))?;
            }
            let Some(installed) = installed.filter(|_| !due.is_empty()) else {
                continue;
            };
            // The next commit evaluates the rules of the events that this run
            // does not send.
            let rules = BTreeSet::from_iter(due.iter().map(|due| due.rule));
            (self.application.settled_rules)
                .retain(|key, _| key.0 != instance || !rules.contains(&key.1.0));
            let person = match user {
                Some(user)
                    if self.core.role(user).is_some_and(Role::can_write)
                        && reads_instance(&mut self.reader.borrow_mut(), id, user)? =>
                {
                    Some(Peer::detached(user)?)
                }
                Some(_) => None,
                // No person's act started these. What they cause runs as the
                // creator too.
                None => self.creator(instance)?.map(|(_, peer)| peer),
            };
            let person = person.as_deref().map(|p| (p.session.principal, Some(p)));
            let began = self.began_by_time(instance, user);
            let place = (instance, &installed);
            let before;
            (self, before) = self.note_due(began, place, settings)?;
            let mut scan = LocalScan {
                time: Some((time, rules)),
                retained: Some(DeferredScan {
                    targets: due.iter().map(|due| due.target.encode()).collect(),
                    ..DeferredScan::new(RuleWriter::of_chain(began))
                }),
                before,
                ..Default::default()
            };
            let chain = Chain { began, person };
            let (changed, retry);
            (self, changed, retry) =
                self.evaluate_issues(chain, place, None, (Some(&mut scan), None), settings)?;
            renewed = renewed.into_iter().chain(retry.map(|at| at as i64)).min();
            if changed {
                self.publish_unasked(instance, began)?;
                // The chain goes on as after a commit, so what is over its
                // budget is kept and sent later.
                self = self.drain_issues(None, settings)?.0;
            }
        }
        let later = self.core.store().next_due_event(time)?;
        Ok((self, renewed.into_iter().chain(later).min()))
    }
}
