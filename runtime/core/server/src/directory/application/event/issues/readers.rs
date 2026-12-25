//! Finds the instances whose calls read a changed instance of the same space,
//! so that a commit evaluates their calls as well (VIEW-90).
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

/// The part of a chain of events that a scan evaluates.
#[derive(Clone, Copy)]
pub(in crate::directory) struct Chain {
    /// The depth of its next event (VIEW-70).
    pub(super) depth: u32,
    /// Whether the instance itself changed, and not only one that it reads.
    pub(super) changed: bool,
}

/// A scan that a commit staged follows the commit's own change.
impl Default for Chain {
    fn default() -> Self {
        Self {
            depth: 1,
            changed: true,
        }
    }
}

/// Who began a chain of events, and how their evaluations are queued.
pub(super) struct Scan {
    pub(super) person: PrincipalId,
    pub(super) handler: u32,
    pub(super) batch: u64,
}

/// What the events of an evaluation changed.
#[derive(Default)]
pub(super) struct Fired {
    /// The instances that were evaluated. They have no event left to send.
    pub(super) evaluated: BTreeSet<[u8; 32]>,
    /// The instances that an event was passed on to.
    pub(super) forwarded: BTreeSet<[u8; 32]>,
    /// The depth of the last event, or zero where there was none.
    pub(super) depth: u32,
}

impl Fired {
    pub(super) fn any(&self) -> bool {
        self.depth > 0
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.evaluated.extend(other.evaluated);
        self.forwarded.extend(other.forwarded);
        self.depth = self.depth.max(other.depth);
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

impl Live {
    /// The instances whose calls may have read `changed`.
    pub(super) fn readers(&mut self, changed: [u8; 32]) -> HostResult<Vec<[u8; 32]>> {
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
            let bound = bindings
                .values()
                .any(|b| matches!(b.source, Source::Instance(_) | Source::Reference(_)));
            let Some(plan) = row.map(|row| row.plan) else {
                slot.insert(None);
                continue;
            };
            let calls = match plans.entry((plan, bound)) {
                Entry::Occupied(calls) => calls.into_mut(),
                Entry::Vacant(slot) => {
                    let (store, checked) = (self.core.store(), &self.application.plans);
                    let installed = installed_plan(reader, store, checked, id, plan)?;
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
        let _t = crate::directory::application::tally::Site(7, std::time::Instant::now());
        let depth = next.max(fired.depth + 1);
        if depth > HOP_LIMIT + 1 {
            return Ok(self);
        }
        let mut found = BTreeMap::new();
        for &instance in fired.evaluated.union(&fired.forwarded) {
            for reader in self.readers(instance)? {
                found.insert(reader, false);
            }
        }
        found.extend(fired.forwarded.iter().map(|&instance| (instance, true)));
        // An instance that reads several changed ones is evaluated once, after
        // all of them.
        for entry in pending.iter() {
            let target = entry.event.target();
            if entry.causing_batch == Some(scan.batch)
                && target.handler == scan.handler
                && let Some(chain) = self.application.chains.get_mut(&entry.event.ingress())
                && let Some(changed) = found.remove(&target.instance)
            {
                chain.depth = chain.depth.max(depth);
                chain.changed |= changed;
            }
        }
        for (instance, changed) in found {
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
            let event = event.reserve_internal(scan.person, target);
            let event = event.ok_or("Missing event number")?;
            let batch = Some(scan.batch);
            let (mut store, resume) = self.core.pause_rows()?;
            store.write(|w| enqueue_internal(w, &event, batch))?;
            self.core = resume(store)?;
            let chain = Chain { depth, changed };
            self.application.chains.insert(event.ingress(), chain);
            pending.push_back(PendingInternal {
                event,
                causing_batch: batch,
            });
        }
        Ok(self)
    }
}
