//! Directory rule watches survive disconnection and sibling restores.

use crate::{HostResult, directory::catalog::Catalog};
use commonfabric_core_store::{
    binding::Snapshot,
    watermarks::{Occurrence, SpaceId},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Ack {
    pub verified_through_batch: u64,
    pub last: Option<(u64, u32)>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuleWatch {
    pub source_space: SpaceId,
    pub consumer: SpaceId,
    pub watch: [u8; 32],
    pub source_gen: u64,
    pub acked_by_gen: BTreeMap<u64, Ack>,
    pub latest_state: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuleWake {
    pub cursor: RuleWatch,
    pub events: Vec<Occurrence>,
    /// Segment limits become verified only after the last firing commits.
    pub through: BTreeMap<u64, u64>,
    pub revoked: bool,
}

impl RuleWatch {
    pub(crate) fn revocation(&self) -> RuleWake {
        RuleWake {
            cursor: self.clone(),
            events: vec![],
            through: Default::default(),
            revoked: true,
        }
    }

    pub fn renew(&self, s: &Snapshot<'_>) -> HostResult<RuleWake> {
        let head = s.image_positions()?;
        self.reconcile(
            s,
            head.batch,
            head.space_position,
            commonfabric_core_store::log::history_floor(s)?,
        )
    }

    /// A segment ends at the next fork. Preserve the cursors of siblings
    /// for later restores, but never use them to skip ancestor occurrences.
    pub fn reconcile(
        &self,
        s: &Snapshot<'_>,
        batch: u64,
        pos: u64,
        floor: u64,
    ) -> HostResult<RuleWake> {
        let lineage = s.generation_lineage()?;
        let start = lineage
            .iter()
            .position(|(g, _)| self.acked_by_gen.contains_key(g))
            .ok_or("restore-gap")?;
        let mut cursor = self.clone();
        let mut events = vec![];
        let mut limits = BTreeMap::new();
        for (i, &(generation, _)) in lineage.iter().enumerate().skip(start) {
            cursor.source_gen = generation;
            let end = lineage.get(i + 1).map_or(pos, |x| x.1);
            let prior = s.fork_batch(generation)?;
            let through = if let Some(&(g, _)) = lineage.get(i + 1) {
                s.fork_batch(g)?
            } else {
                batch
            };
            limits.insert(generation, through);
            let ack = cursor.acked_by_gen.entry(generation).or_default();
            let verified = ack.verified_through_batch.max(prior);
            if verified < through && floor > verified.saturating_add(1) {
                return Err("RuleWatch trim overflow".into());
            }
            let pending =
                s.occurrences(self.source_space, self.watch, generation, ack.last, end)?;
            let quiet = pending
                .first()
                .map_or(through, |e| e.batch.saturating_sub(1));
            ack.verified_through_batch = verified.max(quiet);
            events.extend(pending);
        }
        Ok(RuleWake {
            cursor,
            events,
            through: limits,
            revoked: false,
        })
    }

    /// Renewals and wakes share a path. The receiver commits a firing under
    /// its generation-scoped retry key before saving its directory cursor.
    pub fn drain(
        &mut self,
        db: &Catalog,
        peer: SpaceId,
        wake: RuleWake,
        mut commit: impl FnMut(
            &[Occurrence],
            &commonfabric_core_kernel::FactoredLabel,
        ) -> HostResult<()>,
    ) -> HostResult<Self> {
        if !self.same_watch(&wake.cursor) {
            return Err("Mismatched rule wake".into());
        }
        // A network round trip can overlap another connection's entire
        // drain. Choose the suffix only after taking the stream lock.
        let lock = db.drain_lock(peer, self);
        let _guard = lock.lock().unwrap();
        if let Some(current) = db.watch_in_state(peer, self, 0)? {
            *self = current;
        }
        if wake.revoked {
            db.cancel_watch(peer, self, false)?;
            return Ok(self.clone());
        }
        if wake.cursor.source_gen < self.source_gen {
            return Ok(self.clone());
        }
        self.source_gen = wake.cursor.source_gen;
        for (g, ack) in wake.cursor.acked_by_gen {
            let local = self.acked_by_gen.entry(g).or_default();
            local.verified_through_batch =
                local.verified_through_batch.max(ack.verified_through_batch);
        }
        let pending: Vec<_> = wake
            .events
            .into_iter()
            .filter(|e| {
                self.acked_by_gen
                    .get(&e.key.origin_gen)
                    .and_then(|a| a.last)
                    < Some((e.key.source_pos, e.key.ordinal))
            })
            .collect();
        if pending.iter().any(|e| {
            e.key.source_space != self.source_space
                || !self.acked_by_gen.contains_key(&e.key.origin_gen)
        }) || pending.windows(2).any(|w| w[0].key >= w[1].key)
        {
            return Err("Invalid rule occurrence order".into());
        }
        // A replay can start before the local cursor. Save the quiet
        // prefix up to the first outstanding firing in each generation.
        for segment in pending.chunk_by(|a, b| a.key.origin_gen == b.key.origin_gen) {
            let first = &segment[0];
            let ack = self.acked_by_gen.get_mut(&first.key.origin_gen).unwrap();
            ack.verified_through_batch = ack
                .verified_through_batch
                .max(first.batch.saturating_sub(1));
        }
        db.save_watch(peer, self)?;
        let mut remaining = pending.as_slice();
        while !remaining.is_empty() {
            let size = if self.latest_state {
                remaining.len()
            } else {
                1
            };
            let (group, rest) = remaining.split_at(size);
            let label = commonfabric_core_store::watermarks::trigger_label(group)?;
            commit(group, &label)?;
            for e in group {
                let generation = e.key.origin_gen;
                let ack = self.acked_by_gen.get_mut(&generation).unwrap();
                ack.last = Some((e.key.source_pos, e.key.ordinal));
                // Another ordinal can still be outstanding in this batch.
                let through = match rest.first() {
                    Some(next) if next.key.origin_gen == generation => next.batch.saturating_sub(1),
                    _ => wake.through.get(&generation).copied().unwrap_or(e.batch),
                };
                ack.verified_through_batch = ack.verified_through_batch.max(through);
            }
            remaining = rest;
            db.save_watch(peer, self)?;
        }
        self.verify_through(&wake.through)?;
        db.save_watch(peer, self)?;
        Ok(self.clone())
    }

    /// A queued wake can outlive an acknowledgment on another connection.
    /// Preserve progress on each branch before reading the retained suffix.
    pub(crate) fn advance_from(&mut self, prior: &Self) {
        debug_assert!(self.same_watch(prior));
        self.source_gen = self.source_gen.max(prior.source_gen);
        for (&generation, previous) in &prior.acked_by_gen {
            let ack = self.acked_by_gen.entry(generation).or_default();
            ack.last = ack.last.max(previous.last);
            ack.verified_through_batch = ack
                .verified_through_batch
                .max(previous.verified_through_batch);
        }
    }

    pub(crate) fn same_watch(&self, other: &Self) -> bool {
        self.source_space == other.source_space
            && self.consumer == other.consumer
            && self.watch == other.watch
            && self.latest_state == other.latest_state
    }

    fn covers(&self, expected: &Self) -> bool {
        self.same_watch(expected)
            && self.source_gen == expected.source_gen
            && self.acked_by_gen.keys().all(|&g| g <= self.source_gen)
            && expected.acked_by_gen.iter().all(|(g, a)| {
                self.acked_by_gen.get(g).is_some_and(|b| {
                    b.last >= a.last && b.verified_through_batch >= a.verified_through_batch
                })
            })
    }

    fn verify_through(&mut self, limits: &BTreeMap<u64, u64>) -> HostResult<()> {
        for (generation, &batch) in limits {
            let ack = self
                .acked_by_gen
                .get_mut(generation)
                .ok_or("Unknown rule generation")?;
            ack.verified_through_batch = ack.verified_through_batch.max(batch);
        }
        Ok(())
    }
}

use super::Peer;
use commonfabric_core_exec::remote::Failure;

impl Peer {
    /// Run at reconnect and from the directory timer. A match-free renewal
    /// persists progress without dispatching the parked space.
    pub fn renew_watches(
        &self,
        db: &Catalog,
        mut commit: impl FnMut(
            &RuleWatch,
            &[Occurrence],
            &commonfabric_core_kernel::FactoredLabel,
        ) -> HostResult<()>,
    ) -> HostResult<()> {
        let peer = self.remote().digest();
        for mut w in db.watches(peer)? {
            let wake = self.rule_watch(&w).map_err(watch_error)?;
            let registered = w.clone();
            let revoked = wake.revoked;
            let completed = w.drain(db, peer, wake, |events, label| {
                commit(&registered, events, label)
            })?;
            if revoked {
                self.confirm_revocation(&completed)?;
            } else if completed != registered {
                // Register the durable cursor before the source trims. Any
                // concurrent arrivals remain pending until their own drain.
                let next = self.rule_watch(&completed).map_err(watch_error)?;
                if !completed.same_watch(&next.cursor) {
                    return Err("Mismatched rule wake".into());
                }
                if next.revoked {
                    w.drain(db, peer, next, |_, _| unreachable!())?;
                    self.confirm_revocation(&completed)?;
                }
            }
        }
        Ok(())
    }

    /// Run after source durability and before trimming. Check authority
    /// again before sending retained labels to the registered server.
    pub fn notify_watches(
        &self,
        db: &Catalog,
        source: SpaceId,
        s: &Snapshot<'_>,
        before_trim: bool,
        authorized: impl Fn(&RuleWatch) -> bool,
    ) -> HostResult<()> {
        for (peer, w) in db.source_watches(source)? {
            if peer != self.remote().digest() {
                continue;
            }
            let wake = if db.pending_revocation(peer, &w)? {
                w.revocation()
            } else if authorized(&w) {
                w.renew(s)?
            } else {
                db.defer_revocation(peer, &w)?;
                w.revocation()
            };
            if before_trim || wake.revoked || !wake.events.is_empty() {
                self.push_watch(db, &wake)?;
            }
        }
        Ok(())
    }

    /// Only a durable receiver cursor authorizes advancing the source.
    /// A restored source can have a shorter ancestor segment than the
    /// consumer has already drained.
    pub fn push_watch(&self, db: &Catalog, wake: &RuleWake) -> HostResult<()> {
        let peer = self.remote().digest();
        let mut ack = self.rule_wake(wake).map_err(watch_error)?;
        let mut expected = wake.cursor.clone();
        if wake.revoked {
            if !ack.same_watch(&expected) {
                return Err("Mismatched revocation acknowledgment".into());
            }
            return db.confirm_revocation(peer, &expected);
        }
        for e in &wake.events {
            let a = expected
                .acked_by_gen
                .get_mut(&e.key.origin_gen)
                .ok_or("Unknown rule generation")?;
            a.last = Some((e.key.source_pos, e.key.ordinal));
        }
        expected.verify_through(&wake.through)?;
        if !ack.covers(&expected) {
            return Err("Mismatched RuleWatch acknowledgment".into());
        }
        // Preserve longer ancestor and sibling histories. This wake can
        // authorize trimming the active generation only through its own cut.
        if let Some(active) = expected.acked_by_gen.remove(&expected.source_gen) {
            ack.acked_by_gen.insert(expected.source_gen, active);
        }
        db.acknowledge_watch(peer, &ack)
    }
}

fn watch_error(failure: Failure) -> Box<dyn std::error::Error + Send + Sync> {
    format!("Rule watch failed {failure:?}").into()
}

#[cfg(test)]
#[test]
fn replay_verifies_quiet_batches_before_a_failed_firing() {
    use commonfabric_core_kernel::{FactoredLabel, Label};
    use commonfabric_core_store::{binding::Store, two_commit::encode_label, watermarks::RetryKey};

    let root = tempfile::tempdir().unwrap();
    let db = Catalog::open(root.path(), false).unwrap();
    let peer = [4; 32];
    let mut watch = RuleWatch {
        source_space: [1; 32],
        consumer: [2; 32],
        watch: [3; 32],
        source_gen: 0,
        acked_by_gen: [(0, Ack::default())].into(),
        latest_state: false,
    };
    let label = encode_label(&FactoredLabel::try_from(Label::default()).unwrap()).unwrap();
    let mut source = Store::open_in_memory().unwrap();
    source
        .write(|tx| {
            for batch in [1, 5] {
                tx.retain_occurrence(
                    watch.watch,
                    &Occurrence {
                        key: RetryKey {
                            source_space: watch.source_space,
                            origin_gen: 0,
                            source_pos: batch,
                            ordinal: 0,
                        },
                        batch,
                        before_label: None,
                        after_label: Some(label.clone()),
                    },
                )?;
            }
            Ok(())
        })
        .unwrap();
    let wake = |w: &RuleWatch, end, floor| {
        source
            .read(|s| Ok(w.reconcile(s, end, end, floor)))
            .unwrap()
            .unwrap()
    };
    db.register_consumer(peer, &watch).unwrap();
    let replay = wake(&watch, 5, 0);
    let first = wake(&watch, 1, 0);
    let stream = watch.clone();
    watch
        .drain(&db, peer, first, |_, _| {
            assert!(db.drain_lock(peer, &stream).try_lock().is_err());
            Ok(())
        })
        .unwrap();
    let early = watch.clone();
    db.acknowledge_watch(peer, &early).unwrap();
    let current = db
        .source_watches(watch.source_space)
        .unwrap()
        .pop()
        .unwrap()
        .1;
    assert_ne!(current, replay.cursor);
    assert!(current.same_watch(&replay.cursor));
    let mut queued = replay.cursor.clone();
    queued.advance_from(&current);
    let pending = wake(&queued, 5, 0);
    assert_eq!(pending.events.len(), 1);
    assert_eq!(pending.events[0].batch, 5);
    let error = watch
        .drain(&db, peer, replay, |events, _| {
            assert_eq!(events[0].batch, 5);
            Err("interrupted".into())
        })
        .unwrap_err();
    assert_eq!(error.to_string(), "interrupted");
    let mut saved = db.watches(peer).unwrap().pop().unwrap();
    assert_eq!(saved.acked_by_gen[&0].last, Some((1, 0)));
    assert_eq!(saved.acked_by_gen[&0].verified_through_batch, 4);
    let retry = wake(&saved, 5, 5);
    assert_eq!(retry.events.len(), 1);
    assert_eq!(retry.events[0].batch, 5);
    saved.drain(&db, peer, retry, |_, _| Ok(())).unwrap();
    assert_eq!(saved.acked_by_gen[&0].verified_through_batch, 5);
    db.acknowledge_watch(peer, &saved).unwrap();
    db.acknowledge_watch(peer, &early).unwrap();
    assert_eq!(
        db.source_watches(watch.source_space).unwrap(),
        [(peer, saved)]
    );
}
