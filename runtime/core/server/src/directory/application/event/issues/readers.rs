//! Finds the instances whose calls read a changed instance of the same space,
//! so that a commit evaluates their calls as well (VIEW-72).
use super::*;
use commonfabric_core_store::{
    events::{PendingInternal, enqueue_internal},
    instances::Source,
};

/// What the calls in the space scope of an instance last read of others.
pub(in crate::directory) struct CallReads {
    plan: PlanHash,
    /// The calls that have not been evaluated since the space was opened. They
    /// can read any instance.
    unknown: BTreeSet<RuleId>,
    read: BTreeMap<RuleId, BTreeSet<[u8; 32]>>,
}

impl CallReads {
    fn may_read(&self, instance: &[u8; 32]) -> bool {
        !self.unknown.is_empty() || self.read.values().any(|read| read.contains(instance))
    }
}

/// Who began a chain of events, and how their evaluations are queued.
pub(super) struct Scan {
    pub(super) request: Option<[u8; 32]>,
    pub(super) writer: RuleWriter,
    pub(super) personal: bool,
    pub(super) handler: u32,
    pub(super) batch: u64,
}

impl DeferredScan {
    pub(super) fn after(writer: &RuleWriter, follow: restore::Follow) -> Self {
        DeferredScan {
            depth: follow.depth.saturating_sub(1),
            follow: Some(follow),
            unfinished: Default::default(),
            writer: writer.clone(),
            deadline: 0,
            targets: Default::default(),
            failed: Default::default(),
            again: false,
            homes: Default::default(),
            due: None,
        }
    }
}

/// What the events of an evaluation changed.
#[derive(Default)]
pub(super) struct Fired {
    /// The last change of each instance in the chain.
    evaluated: BTreeMap<[u8; 32], u32>,
    /// The last event passed on to each instance. Another call in the
    /// same scan can reach its limit without ending these chains.
    forwarded: BTreeMap<[u8; 32], u32>,
}

impl Fired {
    pub(super) fn any(&self) -> bool {
        !self.evaluated.is_empty() || !self.forwarded.is_empty()
    }

    pub(super) fn evaluated(&mut self, instance: [u8; 32], depth: u32) {
        let last = self.evaluated.entry(instance).or_default();
        *last = (*last).max(depth);
    }

    pub(super) fn forwarded(&mut self, instance: [u8; 32], depth: u32) {
        let last = self.forwarded.entry(instance).or_default();
        *last = (*last).max(depth);
    }

    pub(super) fn merge(&mut self, other: Self) {
        for (id, depth) in other.evaluated {
            self.evaluated(id, depth);
        }
        for (id, depth) in other.forwarded {
            self.forwarded(id, depth);
        }
    }

    fn changes(&self, next: u32) -> impl Iterator<Item = ([u8; 32], u32, bool)> {
        let direct = self.evaluated.iter().map(|(id, d)| (*id, *d, false));
        let passed = self.forwarded.iter().map(|(id, d)| (*id, *d, true));
        direct.chain(passed).filter_map(move |(id, at, forward)| {
            let depth = next.max(at + 1);
            (depth <= HOP_LIMIT + 1).then_some((id, depth, forward))
        })
    }
}

impl restore::Follow {
    fn read(&mut self, instance: [u8; 32], depth: u32) {
        if depth > self.depth {
            let at = self.inputs.entry(instance).or_default();
            *at = (*at).max(depth);
        }
    }
}

/// The calls in the space scope of `plan`, if one can read another instance.
fn space_calls(plan: &ExecutablePlan, bound: bool) -> Option<BTreeSet<RuleId>> {
    let scope = Scope::PerSpace;
    let calls = plan.rules.iter().filter(
        |(_, rule)| matches!(rule.principal, RulePrincipal::Writer { scope: s, .. } if s == scope),
    );
    let calls: BTreeSet<_> = calls.map(|(&id, _)| id).collect();
    let reads = bound || !plan.interface.requires.is_empty();
    (reads && !calls.is_empty()).then_some(calls)
}

/// Whether a queued instance reads another one still to run, even through
/// one that has no place in the queue yet (VIEW-72).
fn waits_for(
    reads: &BTreeMap<[u8; 32], Option<CallReads>>,
    instance: [u8; 32],
    pending: &BTreeSet<[u8; 32]>,
) -> bool {
    let mut visit = vec![instance];
    let mut seen = BTreeSet::from([instance]);
    while let Some(next) = visit.pop() {
        if let Some(Some(calls)) = reads.get(&next) {
            for &input in calls.read.values().flatten() {
                if seen.insert(input) {
                    if pending.contains(&input) {
                        return true;
                    }
                    visit.push(input);
                }
            }
        }
    }
    false
}

impl Live {
    /// After a restart no call has recorded its inputs. Find the order
    /// before sending an event that would consume a key on stale inputs.
    pub(super) fn discover_reads(
        mut self,
        (person, payer, unattended): (Option<Person<'_>>, PrincipalId, bool),
        instance: [u8; 32],
        installed: &InstancePlan,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        if !self.application.call_reads.contains_key(&instance) {
            self.readers(instance)?;
        }
        let Some(Some(calls)) = self.application.call_reads.get(&instance) else {
            return Ok(self);
        };
        let unknown = calls.unknown.clone();
        let creator = self.creator(instance)?;
        let creator = creator.as_ref().map(|(actor, peer)| (*actor, &**peer));
        for id in unknown {
            let Some(rule) = installed.plan.rules.get(&id) else {
                continue;
            };
            let Some(who) = runner(&rule.principal, creator, person) else {
                continue;
            };
            self = self.prepare_actor(who.actor, instance, installed, settings)?;
            let before = self.notes.busy_sources.take();
            let others = self.notes.remote_dependencies.take();
            let projection = binding::Reader::with_snapshot(&self.reader, now() / 1000, || {
                self.rule_projection(
                    who.peer,
                    (who.actor, payer, unattended),
                    (instance, installed),
                    id,
                    false,
                )
            });
            self.notes.busy_sources.replace(before);
            self.notes.remote_dependencies.replace(others);
            if let Some(projection) = projection? {
                self.record_call_reads((instance, installed), id, &projection.dependencies);
            }
        }
        Ok(self)
    }

    pub(super) fn unknown_reads(&self, instance: [u8; 32]) -> bool {
        match self.application.call_reads.get(&instance) {
            None => true,
            Some(None) => false,
            Some(Some(calls)) => !calls.unknown.is_empty(),
        }
    }

    /// Pick from the whole chain each time. A new change can add a
    /// prerequisite of an instance that was already waiting. In a cycle
    /// the oldest scan goes first, still under the chain's hop limit.
    pub(super) fn next_scan(
        &self,
        pending: &mut VecDeque<PendingInternal>,
        inspected: &BTreeSet<u64>,
    ) -> Option<PendingInternal> {
        let first = pending.front()?;
        let handler = first.event.target().handler;
        if pending.len() == 1 || !ISSUE_SCANS.contains(&handler) {
            return pending.pop_front();
        }
        let same = |entry: &PendingInternal| {
            entry.causing_batch == first.causing_batch
                && entry.event.target().handler == handler
                && entry.event.principal() == first.event.principal()
        };
        if let Some(index) = pending.iter().position(|entry| {
            same(entry)
                && !inspected.contains(&entry.event.ingress())
                && self.unknown_reads(entry.event.target().instance)
        }) {
            return pending.remove(index);
        }
        let waiting = pending
            .iter()
            .filter(|e| same(e))
            .map(|e| e.event.target().instance)
            .collect();
        let index = pending.iter().position(|e| {
            same(e)
                && !waits_for(
                    &self.application.call_reads,
                    e.event.target().instance,
                    &waiting,
                )
        });
        pending.remove(index.unwrap_or(0))
    }

    /// The instances whose calls may have read `changed`.
    pub(in crate::directory) fn readers(&mut self, changed: [u8; 32]) -> HostResult<Vec<[u8; 32]>> {
        // A single instance cannot have a reader beside it. A press there
        // need not load the instance, its plan or its bindings for this scan.
        if !self
            .core
            .rule_instances()
            .any(|view| *view.instance_id.as_bytes() != changed)
        {
            return Ok(Vec::new());
        }
        let known = &mut self.application.call_reads;
        let mut plans = BTreeMap::new();
        for view in self.core.rule_instances() {
            let id = view.instance_id;
            let Entry::Vacant(slot) = known.entry(*id.as_bytes()) else {
                continue;
            };
            let reader = &mut *self.reader.borrow_mut();
            let (row, bindings) = reader.read(|s| Ok((s.instance(id)?, s.bindings(id)?)))?;
            // A collection of another instance is bound when the space installs
            // the reader. The type of the input does not say whose rows it has.
            let bound = bindings.values().any(|b| {
                matches!(
                    b.source,
                    Source::Instance(_) | Source::Reference(_) | Source::Query { .. }
                )
            });
            let Some(plan) = row.map(|row| row.plan) else {
                slot.insert(None);
                continue;
            };
            let calls = match plans.entry((plan, bound)) {
                Entry::Occupied(calls) => calls.into_mut(),
                Entry::Vacant(slot) => {
                    let (store, checked) = (self.core.store(), &self.application.plans);
                    let installed = installed_plan(reader, store, checked, id, plan, || {
                        self.core.plan_lock(plan)
                    })?;
                    slot.insert(installed.ready().and_then(|i| space_calls(&i.plan, bound)))
                }
            };
            slot.insert(calls.clone().map(|unknown| CallReads {
                plan,
                unknown,
                read: Default::default(),
            }));
        }
        let readers = known.iter().filter_map(|(&id, reads)| {
            (id != changed && reads.as_ref()?.may_read(&changed)).then_some(id)
        });
        Ok(readers.collect())
    }

    /// Records which instances a call read. Each person can read others, so what
    /// a call read for one of them stays when it runs as another.
    pub(super) fn record_call_reads(
        &mut self,
        (instance, installed): ([u8; 32], &InstancePlan),
        rule: RuleId,
        dependencies: &BTreeSet<[u8; 32]>,
    ) {
        let known = &mut self.application.call_reads;
        let Some(Some(reads)) = known.get_mut(&instance) else {
            return;
        };
        if reads.plan != installed.hash {
            known.remove(&instance);
            return;
        }
        if !reads.unknown.remove(&rule) && !reads.read.contains_key(&rule) {
            return;
        }
        let read = reads.read.entry(rule).or_default();
        if !firing::personal(&installed.plan.rules[&rule].principal) {
            read.clear();
        }
        let others = dependencies.iter().filter(|&&other| other != instance);
        read.extend(others.copied());
    }

    /// Adds the evaluation of the instances that read what `fired` changed to
    /// `pending`, in the chain of `scan`. Its next event has at least the depth
    /// `next`. Past the limit of VIEW-70 the next commit finds them.
    pub(super) fn follow(
        mut self,
        scan: &Scan,
        next: u32,
        fired: &Fired,
        pending: &mut VecDeque<PendingInternal>,
    ) -> HostResult<Self> {
        let start = || restore::Follow {
            request: scan.request,
            presses: scan.writer.presses.clone(),
            immediate: true,
            changed: false,
            personal: scan.personal,
            inputs: Default::default(),
            depth: next,
        };
        let mut found = BTreeMap::new();
        for (instance, depth, forwarded) in fired.changes(next) {
            for reader in self.readers(instance)? {
                found
                    .entry(reader)
                    .or_insert_with(start)
                    .read(instance, depth);
            }
            if forwarded {
                let follow = found.entry(instance).or_insert_with(start);
                follow.changed = true;
                follow.depth = follow.depth.max(depth);
            }
        }
        // An instance that reads several changed ones is evaluated once, after
        // all of them.
        let mut updates = Vec::new();
        for entry in pending.iter() {
            let target = entry.event.target();
            let ingress = entry.event.ingress();
            if entry.causing_batch != Some(scan.batch)
                || target.handler != scan.handler
                || entry.event.principal() != scan.writer.actor
                || !found.contains_key(&target.instance)
            {
                continue;
            }
            let mut queued = match self.deferred_scan(ingress)? {
                Some(queued) => queued,
                // A handler already queued its own scan in the same
                // batch. Keep its first hop for independent calls.
                None if scan.personal => DeferredScan::after(
                    &scan.writer,
                    restore::Follow {
                        changed: true,
                        depth: 1,
                        ..start()
                    },
                ),
                None => continue,
            };
            if queued.writer == scan.writer
                && let Some(follow) = &mut queued.follow
                && follow.immediate
                && follow.personal == scan.personal
                && let Some(added) = found.remove(&target.instance)
            {
                if !added.changed && added.inputs.is_empty() {
                    continue;
                }
                follow.changed |= added.changed;
                follow.depth = follow.depth.max(added.depth);
                for (input, depth) in added.inputs {
                    follow.read(input, depth);
                }
                updates.push((ingress, rmp_serde::to_vec_named(&queued)?));
            }
        }
        if !updates.is_empty() {
            let (mut store, resume) = self.core.pause_rows()?;
            store.write(|w| {
                for (ingress, bytes) in &updates {
                    w.keep_scan(*ingress, bytes)?;
                }
                Ok(())
            })?;
            self.core = resume(store)?;
        }
        for (instance, follow) in found {
            let id = Id::from_bytes(instance);
            let Some(row) = self.reader.borrow_mut().read(|s| s.instance(id))? else {
                continue;
            };
            self = self.with_ingress()?;
            let target = EventTarget {
                instance,
                handler: scan.handler,
                owning_row: Some(row.plan.0),
            };
            let event = self.application.reserved()?;
            let event = event.reserve_internal(scan.writer.actor, target);
            let event = event.ok_or("Missing event number")?;
            let batch = Some(scan.batch);
            let queued = DeferredScan::after(&scan.writer, follow);
            let bytes = rmp_serde::to_vec_named(&queued)?;
            let (mut store, resume) = self.core.pause_rows()?;
            store.write(|w| {
                enqueue_internal(w, &event, batch)?;
                if let Some(limits) = &scan.writer.limits {
                    w.record_scan_limits(event.ingress(), &limits.name, &limits.bytes)?;
                }
                w.keep_scan(event.ingress(), &bytes)
            })?;
            self.core = resume(store)?;
            pending.push_back(PendingInternal {
                event,
                causing_batch: batch,
            });
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_at_the_limit_keeps_earlier_forwarded_changes() {
        let mut fired = Fired::default();
        fired.forwarded([1; 32], 1);
        fired.evaluated([2; 32], HOP_LIMIT + 1);
        assert_eq!(fired.changes(1).collect::<Vec<_>>(), [([1; 32], 2, true)]);
    }

    #[test]
    fn a_reader_waits_even_when_an_intermediate_call_is_not_queued_yet() {
        let [a, b, c, d] = [1, 2, 3, 4].map(|n| [n; 32]);
        let call = |dependencies: &[[u8; 32]]| {
            Some(CallReads {
                plan: PlanHash([0; 32]),
                unknown: Default::default(),
                read: [(RuleId(1), dependencies.iter().copied().collect())].into(),
            })
        };
        let reads = [(b, call(&[a])), (c, call(&[b])), (d, call(&[a, c]))].into();
        assert!(waits_for(&reads, d, &[d, b].into()));
        assert!(!waits_for(&reads, b, &[d, b].into()));
        assert!(waits_for(&reads, d, &[d, c].into()));
        assert!(!waits_for(&reads, d, &[d].into()));
    }
}
