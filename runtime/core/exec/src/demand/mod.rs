//! Consumer lifetimes and a byte-limited parked cache for one active space.

use crate::eval::invalidation::{Change, Interest, Positions, Range, Registry};
use commonfabric_core_ir::plan::{Demand, PlanHash, ViewId};
use std::collections::{BTreeMap, BTreeSet};

/// Authenticated class includes scope, readable classes and trust context.
/// The parameter encoding includes locale and time zone.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Key {
    pub plan: PlanHash,
    pub view: ViewId,
    pub parameters: Vec<u8>,
    pub class: Vec<u8>,
    pub window: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Consumer {
    Subscription { session: u64, id: u64 },
    Rule(u64),
    Parent(u64),
}

/// Retained result and the exact registration that produced it.
pub struct Cached<T> {
    pub value: T,
    pub positions: Positions,
    pub interests: Vec<Interest>,
    pub ranges: Vec<Range>,
    /// Bytes owned by the result and its variable-sized registration buffers.
    pub bytes: usize,
}

struct Entry<T> {
    cached: Cached<T>,
    consumers: BTreeSet<Consumer>,
    last_read: u64,
    until: u64,
}

/// Owns values only while the space is active. Cold entries have no tombstone.
pub struct Views<T> {
    entries: BTreeMap<Key, Entry<T>>,
    active: Registry<Key>,
    grace: u64,
    capacity: usize,
    clock: u64,
}

impl<T> Views<T> {
    pub fn new(grace: u64, capacity: usize) -> Self {
        Self {
            entries: BTreeMap::new(),
            active: Registry::default(),
            grace,
            capacity,
            clock: 0,
        }
    }

    pub fn state(&self, key: &Key) -> Demand {
        match self.entries.get(key) {
            None => Demand::Cold,
            Some(e) if e.consumers.is_empty() => Demand::Parked,
            _ => Demand::Maintained,
        }
    }

    pub fn retained(&self) -> usize {
        self.entries.len()
    }

    pub fn parked_bytes(&self) -> usize {
        self.entries
            .iter()
            .filter(|(_, e)| e.consumers.is_empty())
            .map(|(k, e)| {
                e.cached.bytes.saturating_add(
                    size_of::<Entry<T>>()
                        + size_of::<Key>()
                        + k.parameters.capacity()
                        + k.class.capacity()
                        + k.window.capacity(),
                )
            })
            .fold(0, usize::saturating_add)
    }

    /// Reuses a snapshot only at identical input positions. The refresh
    /// callback may seek changes in the retained ranges before rereading.
    pub fn acquire(
        &mut self,
        key: Key,
        consumer: Consumer,
        now: u64,
        floor: u64,
        current: &Positions,
        refresh: impl FnOnce(Option<&Cached<T>>) -> Cached<T>,
    ) -> &T {
        self.trim(now, floor);
        self.clock += 1;
        let mut consumers = BTreeSet::new();
        let previous = self.entries.remove(&key).map(|entry| {
            if !entry.consumers.is_empty() {
                self.active.register(&key, &entry.cached.interests, false);
            }
            consumers = entry.consumers;
            entry.cached
        });
        consumers.insert(consumer);
        let cached = match previous {
            Some(mut entry) if entry.positions.current(current) => {
                entry.positions.batch = current.batch;
                entry
            }
            old => refresh(old.as_ref().filter(|e| {
                e.positions.generation == current.generation && e.positions.batch >= floor
            })),
        };
        self.active.register(&key, &cached.interests, true);
        &self
            .entries
            .entry(key)
            .or_insert(Entry {
                cached,
                consumers,
                until: 0,
                last_read: self.clock,
            })
            .cached
            .value
    }

    /// Visits each matching maintained view once, even when both keys match.
    pub fn commit(
        &mut self,
        changes: &[Change<'_>],
        mut refresh: impl FnMut(&Key, &Cached<T>) -> Cached<T>,
    ) -> usize {
        let affected = self.active.affected(changes);
        for key in &affected {
            let entry = self.entries.get_mut(key).expect("maintained view");
            let mut next = refresh(key, &entry.cached);
            // A window can replace its bounds. A refresh must preserve
            // subscriptions to policy, clock and other unbounded inputs.
            for interest in &entry.cached.interests {
                if matches!(interest, Interest::Input(_)) && !next.interests.contains(interest) {
                    next.interests.push(interest.clone());
                }
            }
            if entry.cached.interests != next.interests {
                self.active.register(key, &entry.cached.interests, false);
                self.active.register(key, &next.interests, true);
            }
            entry.cached = next;
        }
        affected.len()
    }

    pub fn release(&mut self, key: &Key, consumer: Consumer, now: u64) {
        if let Some(entry) = self.entries.get_mut(key)
            && entry.consumers.remove(&consumer)
            && entry.consumers.is_empty()
        {
            self.active.register(key, &entry.cached.interests, false);
            entry.until = now.saturating_add(self.grace);
            self.trim(now, 0);
        }
    }

    pub fn disconnect(&mut self, session: u64, now: u64) {
        let mut leaving = vec![];
        for (key, entry) in &self.entries {
            for &consumer in &entry.consumers {
                if matches!(consumer, Consumer::Subscription { session: id, .. } if id == session) {
                    leaving.push((key.clone(), consumer));
                }
            }
        }
        for (key, consumer) in leaving {
            self.release(&key, consumer, now);
        }
    }

    pub fn trim(&mut self, now: u64, floor: u64) {
        self.entries.retain(|_, e| {
            !e.consumers.is_empty() || (e.until > now && e.cached.positions.batch >= floor)
        });
        while self.parked_bytes() > self.capacity {
            let Some((key, _)) = self
                .entries
                .iter()
                .filter(|(_, e)| e.consumers.is_empty())
                .min_by_key(|(_, e)| e.last_read)
            else {
                break;
            };
            self.entries.remove(&key.clone());
        }
    }

    pub fn park(&mut self) {
        self.entries.clear();
        self.active = Registry::default();
    }
}

use crate::{Refusal, VerifiedPlan};
use commonfabric_core_ir::plan::{InputId, RelationId, ViewInput};

/// Installation evidence supplied by the space after resolving its inputs.
#[derive(Default)]
pub struct Sources {
    pub expiring: BTreeSet<RelationId>,
    pub mirrors: BTreeSet<InputId>,
    pub bindings: BTreeMap<InputId, RelationId>,
}

/// A view admitted with its binding-dependent input set.
pub struct Installed<'a> {
    plan: PlanHash,
    view: ViewId,
    inputs: &'a BTreeSet<ViewInput>,
}

impl<'a> Installed<'a> {
    pub fn new(
        plan: &VerifiedPlan<'a>,
        view: ViewId,
        sources: &Sources,
    ) -> Result<Self, commonfabric_core_verify::PlanRejection> {
        plan.verify_view_inputs(view, &sources.expiring, &sources.mirrors, &sources.bindings)?;
        Ok(Self {
            plan: plan.hash(),
            view,
            inputs: &plan.executable().views[&view].inputs,
        })
    }

    /// Registers every dependency. A range narrows only its own row input.
    pub fn acquire<'b, T>(
        &self,
        views: &'b mut Views<T>,
        request: Request<'_>,
        refresh: impl FnOnce(Option<&Cached<T>>) -> Cached<T>,
    ) -> Result<&'b T, Refusal> {
        let Request {
            key,
            consumer,
            now,
            floor,
            current,
        } = request;
        if self.plan != key.plan
            || self.view != key.view
            || self.inputs.iter().ne(current.inputs.keys())
        {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        Ok(views.acquire(key, consumer, now, floor, current, |old| {
            let mut entry = refresh(old);
            entry.positions = current.clone();
            for input in self.inputs {
                let interest = Interest::Input(input.clone());
                let ranged = entry.ranges.iter().any(|r| {
                    r.input == *input
                        && entry
                            .interests
                            .iter()
                            .any(|i| matches!(i,Interest::Keys{stream,..} if *stream==r.stream))
                });
                if !ranged && !entry.interests.contains(&interest) {
                    entry.interests.push(interest);
                }
            }
            entry
        }))
    }
}

pub struct Request<'a> {
    pub key: Key,
    pub consumer: Consumer,
    pub now: u64,
    pub floor: u64,
    pub current: &'a Positions,
}

#[cfg(not(target_arch = "wasm32"))]
impl Installed<'_> {
    /// Checks the retained ranges before reacquiring a parked subscription.
    /// Missing history or a failed seek leads to a fresh read at this snapshot.
    pub fn acquire_at<'a, T>(
        &self,
        views: &'a mut Views<T>,
        request: Request<'_>,
        snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
        refresh: impl FnOnce() -> Cached<T>,
    ) -> Result<&'a T, Refusal> {
        use crate::eval::invalidation::{Freshness, catch_up};
        if self.plan != request.key.plan
            || self.view != request.key.view
            || self.inputs.iter().ne(request.current.inputs.keys())
        {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        if let Some(entry) = views.entries.get_mut(&request.key)
            && entry.consumers.is_empty()
            && entry.until > request.now
            && matches!(
                catch_up(
                    snapshot,
                    &entry.cached.positions,
                    request.current,
                    request.floor,
                    &entry.cached.ranges
                ),
                Ok(Freshness::Current)
            )
        {
            entry.cached.positions = request.current.clone();
        }
        self.acquire(views, request, |_| refresh())
    }
}
