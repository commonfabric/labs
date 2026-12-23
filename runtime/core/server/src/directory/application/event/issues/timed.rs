//! Keeps the times of the events that wait for one, and sends each event once
//! its time has come (VIEW-71).
use super::*;
use commonfabric_core_store::binding::DueEvent;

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

impl Live {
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
        for mut event in events {
            let due = held.get(&event.marker);
            // That the event was not sent earlier depends on each time it had.
            if let Some(due) = due {
                let earlier = classes.class_shape(due.class).ok_or("Missing label")?;
                let earlier = labels.intern(earlier.clone())?;
                event.arg.label = labels.join_ids(&event.arg.label, &earlier)?;
                event.shape = labels.resolve(&event.arg.label)?.clone();
            }
            match event.at {
                // A wake follows for an event that this evaluation leaves out
                // after its time was moved into the past.
                Some(at) if at > found.time || event.excluded && due.is_some() => {
                    if due.is_none_or(|due| due.at != at) {
                        let due = DueEvent {
                            target: event.target,
                            owner: event.owner.map(|row| *row.as_bytes()),
                            user,
                            rule: found.rule.0,
                            at,
                            class: 0,
                        };
                        set.push((due, event.shape));
                    }
                }
                _ if event.excluded => {}
                _ => send.push(event),
            }
        }
        let gone: Vec<_> = recorded
            .iter()
            .filter(|due| due.user == user)
            .filter(|due| (found.returned.as_ref()).is_some_and(|r| !r.contains(&marker(due))))
            .filter(|due| due.owner.is_none_or(|row| !found.failed.contains(&row)))
            .map(|due| due.target)
            .collect();
        if set.is_empty() && gone.is_empty() {
            return Ok((self, send));
        }

        // Whichever evaluation finds the event at its time may send it.
        let path = self.core.store().path();
        let set_targets = set.iter().map(|(due, _)| due.target);
        restore::unpin_issues(path, &Vec::from_iter(set_targets.chain(gone.clone())))?;
        let next = set.iter().map(|(due, _)| due.at).min();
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
        if let Some(at) = next
            && let Some(directory) = self.application.directory.upgrade()
        {
            directory.wake_by(self.core.space_id(), at)?;
        }
        Ok((self, send))
    }

    /// Sends the events whose time has come by `time`. Returns the time at
    /// which to look again. An event that could not be sent is tried again
    /// after the next commit or when the space next opens.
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
            let installed = match (row, user.or(self.core.instance_creator(id))) {
                (Some(row), Some(actor)) => {
                    installation(&mut self.reader.borrow_mut(), id, actor, row.plan)?
                }
                _ => None,
            };
            let Some(installed) = installed else {
                continue;
            };
            let writes = |user: &PrincipalId| self.core.role(*user).is_some_and(Role::can_write);
            let session = user.filter(writes).map(Peer::detached).transpose()?;
            let person = session.as_deref().map(|p| (p.session.principal, Some(p)));
            let mut scan = LocalScan {
                batch: None,
                retained: Some(DeferredScan {
                    writer: RuleWriter::new(user.unwrap_or(PrincipalId(instance)), None),
                    deadline: 0,
                    targets: due.iter().map(|due| due.target.encode()).collect(),
                    failed: Default::default(),
                }),
                deferred: Default::default(),
                unseen: Default::default(),
                failed: Default::default(),
            };
            let (changed, retry);
            let place = (instance, &installed);
            (self, changed, retry) =
                self.evaluate_issues(person, place, None, (Some(&mut scan), None), settings)?;
            renewed = renewed.into_iter().chain(retry.map(|at| at as i64)).min();
            if changed {
                self.publish_response(instance)?;
            }
        }
        let later = self.core.store().next_due_event(time)?;
        Ok((self, renewed.into_iter().chain(later).min()))
    }
}
