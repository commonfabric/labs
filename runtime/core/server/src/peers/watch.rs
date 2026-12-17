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
        if (
            self.source_space,
            self.consumer,
            self.watch,
            self.latest_state,
        ) != (
            wake.cursor.source_space,
            wake.cursor.consumer,
            wake.cursor.watch,
            wake.cursor.latest_state,
        ) {
            return Err("Mismatched rule wake".into());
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
        db.save_watch(peer, self)?;
        for group in pending.chunks(if self.latest_state {
            pending.len().max(1)
        } else {
            1
        }) {
            let label = commonfabric_core_store::watermarks::trigger_label(group)?;
            commit(group, &label)?;
            for e in group {
                self.acked_by_gen.get_mut(&e.key.origin_gen).unwrap().last =
                    Some((e.key.source_pos, e.key.ordinal));
            }
            db.save_watch(peer, self)?;
        }
        self.verify_through(&wake.through)?;
        db.save_watch(peer, self)?;
        Ok(self.clone())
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
            w.drain(db, peer, wake, |events, label| {
                commit(&registered, events, label)
            })?;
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
            let wake = if authorized(&w) {
                w.renew(s)?
            } else {
                RuleWake {
                    cursor: w.clone(),
                    events: vec![],
                    through: BTreeMap::new(),
                    revoked: true,
                }
            };
            if before_trim || wake.revoked || !wake.events.is_empty() {
                self.push_watch(db, &wake)?;
            }
        }
        Ok(())
    }

    /// Only a durable receiver cursor authorizes advancing the source.
    /// Bound the acknowledged positions to the exact wake sent on this call.
    pub fn push_watch(&self, db: &Catalog, wake: &RuleWake) -> HostResult<()> {
        let peer = self.remote().digest();
        let ack = self.rule_wake(wake).map_err(watch_error)?;
        let mut expected = wake.cursor.clone();
        if wake.revoked {
            return db.cancel_watch(peer, &expected, true);
        }
        for e in &wake.events {
            let a = expected
                .acked_by_gen
                .get_mut(&e.key.origin_gen)
                .ok_or("Unknown rule generation")?;
            a.last = Some((e.key.source_pos, e.key.ordinal));
        }
        expected.verify_through(&wake.through)?;
        if ack != expected {
            return Err("Mismatched RuleWatch acknowledgment".into());
        }
        db.acknowledge_watch(peer, &ack)
    }
}

fn watch_error(failure: Failure) -> Box<dyn std::error::Error + Send + Sync> {
    format!("Rule watch failed {failure:?}").into()
}
