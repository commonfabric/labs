//! SERVER-61 synchronous demand and rank barriers. Rule triggers live in the
//! directory and run as separate turns.

use super::SpaceId;
use crate::HostResult;
use commonfabric_core_ir::plan::UnavailableReason;
use commonfabric_core_store::watermarks::ExportKey;
use std::{
    collections::{BTreeMap, BTreeSet},
    thread,
};

pub const MAX_DERIVATION_HOPS: usize = 16;
pub type Heads = BTreeMap<SpaceId, Head>;

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub generation: u64,
    pub position: u64,
    pub policy_pos: u64,
    pub grant_pos: u64,
    pub role_snapshot: [u8; 32],
    pub exports: BTreeMap<ExportKey, u64>,
}

impl Head {
    fn authority(&self) -> (u64, u64, u64, [u8; 32]) {
        (
            self.generation,
            self.policy_pos,
            self.grant_pos,
            self.role_snapshot,
        )
    }
}

/// A slot identifies one stored handle or wish. Distinct slots can share
/// the same target without losing the last lease on retarget.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub source: SpaceId,
    pub export: ExportKey,
    pub link_label: Vec<u8>,
    pub supplier_integrity: Vec<u8>,
    pub authority_spaces: BTreeSet<SpaceId>,
}

#[derive(Default)]
pub struct WaveCoordinator {
    mounts: BTreeMap<(SpaceId, u64), Mount>,
    ranks: BTreeMap<SpaceId, usize>,
    heads: Heads,
    demand: BTreeMap<SpaceId, usize>,
    invalid: BTreeSet<(SpaceId, u64)>,
    dirty: BTreeSet<SpaceId>,
    detached: Vec<SpaceId>,
}

impl WaveCoordinator {
    pub fn rank(&self, id: SpaceId) -> usize {
        self.ranks.get(&id).copied().unwrap_or(0)
    }

    pub fn retain(&mut self, id: SpaceId, head: Head) {
        *self.demand.entry(id).or_default() += 1;
        self.heads.entry(id).or_insert(head);
    }

    pub fn seed(&mut self, id: SpaceId, head: Head) {
        self.heads.insert(id, head);
    }

    pub fn input(&self, id: SpaceId, slot: u64) -> Result<Option<&Mount>, UnavailableReason> {
        if self.invalid.contains(&(id, slot)) {
            return Err(UnavailableReason::Error);
        }
        Ok(self.mounts.get(&(id, slot)))
    }

    pub fn retarget(
        &mut self,
        id: SpaceId,
        slot: u64,
        target: Option<Mount>,
    ) -> Result<Option<SpaceId>, UnavailableReason> {
        let key = (id, slot);
        let old = self.mounts.remove(&key);
        self.invalid.remove(&key);
        self.dirty.insert(id);
        if let Some(m) = target {
            self.mounts.insert(key, m);
        }
        let valid = self.rank_graph();
        if !valid {
            self.mounts.remove(&key);
            self.invalid.insert(key);
            self.rank_graph();
        }
        let detached = old.map(|m| m.source).filter(|&source| !self.needed(source));
        if let Some(source) = detached {
            let released = self.release(source);
            self.detached.extend(released);
        }
        if valid {
            Ok(detached)
        } else {
            Err(UnavailableReason::Error)
        }
    }

    /// Includes leases lost by a refused retarget. The caller releases
    /// upstream mirrors in this order even when the new input is unavailable.
    pub fn take_detached(&mut self) -> Vec<SpaceId> {
        std::mem::take(&mut self.detached)
    }

    pub fn hot_consumers(&self, source: SpaceId, key: ExportKey) -> usize {
        self.mounts
            .iter()
            .filter_map(|(&(to, _), m)| (m.source == source && m.export == key).then_some(to))
            .collect::<BTreeSet<_>>()
            .len()
    }

    fn needed(&self, id: SpaceId) -> bool {
        self.demand.contains_key(&id) || self.mounts.values().any(|m| m.source == id)
    }

    fn rank_graph(&mut self) -> bool {
        let Some(ranks) = Self::ranks(self.mounts.iter().map(|(&(to, _), m)| (m.source, to)))
        else {
            return false;
        };
        self.ranks = ranks;
        true
    }

    /// Orders a snapshot of the live leases without holding the watcher
    /// lock while a consumer waits for its writer.
    pub(super) fn delivery_ranks(
        source: SpaceId,
        mut downstream: impl FnMut(SpaceId) -> BTreeSet<SpaceId>,
    ) -> Vec<BTreeMap<SpaceId, BTreeSet<SpaceId>>> {
        let mut pending = BTreeSet::from([source]);
        let mut visited = BTreeSet::new();
        let mut inputs = BTreeMap::<_, BTreeSet<_>>::new();
        while let Some(from) = pending.pop_first() {
            if visited.insert(from) {
                for to in downstream(from) {
                    if to != source {
                        inputs.entry(to).or_default().insert(from);
                        pending.insert(to);
                    }
                }
            }
        }
        let ranks = Self::ranks(
            inputs
                .iter()
                .flat_map(|(&to, from)| from.iter().map(move |&id| (id, to))),
        );
        let mut groups = BTreeMap::<usize, BTreeMap<_, _>>::new();
        for (to, sources) in inputs {
            // A cyclic graph can still invalidate its direct consumers.
            // The evaluator refuses the cyclic input under its own authority.
            if let Some(rank) = ranks.as_ref().and_then(|r| r.get(&to)) {
                groups.entry(*rank).or_default().insert(to, sources);
            } else if sources.contains(&source) {
                groups
                    .entry(1)
                    .or_default()
                    .insert(to, BTreeSet::from([source]));
            }
        }
        groups.into_values().collect()
    }

    /// Leaves the spaces of `ranks` out that neither read one of `consumers`,
    /// directly or through others, nor are read by one.
    pub(super) fn keep_related(
        ranks: &mut Vec<BTreeMap<SpaceId, BTreeSet<SpaceId>>>,
        consumers: &BTreeSet<SpaceId>,
    ) {
        // Every space comes after those that it reads.
        let mut related = consumers.clone();
        for (id, inputs) in ranks.iter().flatten() {
            if !inputs.is_disjoint(&related) {
                related.insert(*id);
            }
        }
        let mut sources = consumers.clone();
        for (id, inputs) in ranks.iter().rev().flatten() {
            if sources.contains(id) {
                sources.extend(inputs);
            }
        }
        related.append(&mut sources);
        for group in ranks.iter_mut() {
            group.retain(|id, _| related.contains(id));
        }
        ranks.retain(|group| !group.is_empty());
    }

    fn ranks(
        edges: impl Iterator<Item = (SpaceId, SpaceId)> + Clone,
    ) -> Option<BTreeMap<SpaceId, usize>> {
        let mut ranks = BTreeMap::new();
        for _ in 0..=MAX_DERIVATION_HOPS {
            let mut changed = false;
            for (source, to) in edges.clone() {
                let depth = ranks.get(&source).copied().unwrap_or(0) + 1;
                if depth > MAX_DERIVATION_HOPS {
                    return None;
                }
                let rank = ranks.entry(to).or_default();
                if depth > *rank {
                    *rank = depth;
                    changed = true;
                }
            }
            if !changed {
                return Some(ranks);
            }
        }
        None
    }

    /// The returned order is also the order for releasing peer mirrors.
    pub fn release(&mut self, id: SpaceId) -> Vec<SpaceId> {
        if let Some(count) = self.demand.get_mut(&id) {
            *count -= 1;
            if *count > 0 {
                return vec![];
            }
            self.demand.remove(&id);
        }
        let mut queue = BTreeSet::from([(self.rank(id), id)]);
        let mut released = vec![];
        while let Some((_, next)) = queue.pop_last() {
            if self.needed(next) {
                continue;
            }
            released.push(next);
            self.heads.remove(&next);
            self.dirty.remove(&next);
            self.invalid.retain(|(to, _)| *to != next);
            self.mounts.retain(|&(to, _), m| {
                if to == next {
                    queue.insert((self.ranks.get(&m.source).copied().unwrap_or(0), m.source));
                }
                to != next
            });
        }
        self.rank_graph();
        released
    }

    /// Evaluation produces staged heads. Only the returned cut may be
    /// published. Drain concurrent commits at each barrier and restart from
    /// the earliest affected rank before scheduling a join.
    pub fn run(
        &mut self,
        mut commits: Heads,
        mut arrivals: impl FnMut() -> Heads,
        evaluate: impl Fn(SpaceId, &Heads, &BTreeSet<SpaceId>) -> HostResult<Head> + Sync,
    ) -> HostResult<Heads> {
        let mut cut = self.heads.clone();
        let mut dirty = self.dirty.clone();
        let mut staged = Heads::new();
        let mut authorities = BTreeSet::new();
        loop {
            for (id, new) in commits {
                let old = cut.insert(id, new.clone());
                if old
                    .as_ref()
                    .is_none_or(|h| h.authority() != new.authority())
                {
                    authorities.insert(id);
                }
                for (&(to, _), m) in &self.mounts {
                    if m.source == id
                        && old.as_ref().and_then(|h| h.exports.get(&m.export))
                            != new.exports.get(&m.export)
                    {
                        dirty.insert(to);
                    }
                }
            }
            let mut affected = BTreeSet::new();
            for rank in 1..=MAX_DERIVATION_HOPS {
                for (&(to, _), m) in &self.mounts {
                    if self.rank(to) == rank
                        && (authorities.contains(&m.source)
                            || affected.contains(&m.source)
                            || !m.authority_spaces.is_disjoint(&authorities))
                    {
                        affected.insert(to);
                    }
                }
            }
            dirty.extend(affected);
            authorities.clear();
            let Some(rank) = dirty.iter().map(|&id| self.rank(id)).min() else {
                break;
            };
            let group: Vec<_> = dirty
                .iter()
                .copied()
                .filter(|&id| self.rank(id) == rank)
                .collect();
            let changed = changed_authorities(&self.heads, &cut);
            let results = parallel(&group, |id| evaluate(*id, &cut, &changed))?;
            commits = Heads::new();
            for (id, result) in group.into_iter().zip(results) {
                dirty.remove(&id);
                staged.insert(id, result.clone());
                commits.insert(id, result);
            }
            for (id, h) in arrivals() {
                // A local head supersedes the staged output, but still
                // owes evaluation against the wave's pinned upstream cut.
                if staged.remove(&id).is_some() {
                    dirty.insert(id);
                }
                commits.insert(id, h);
            }
        }
        self.heads = cut;
        self.dirty.clear();
        Ok(staged)
    }
}

fn changed_authorities(old: &Heads, new: &Heads) -> BTreeSet<SpaceId> {
    new.iter()
        .filter_map(|(&id, h)| {
            old.get(&id)
                .is_none_or(|v| v.authority() != h.authority())
                .then_some(id)
        })
        .collect()
}

pub(super) fn parallel<I: Sync, T: Send>(
    items: &[I],
    f: impl Fn(&I) -> HostResult<T> + Sync,
) -> HostResult<Vec<T>> {
    if items.len() <= 1 {
        return std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            items.iter().map(f).collect()
        }))
        .map_err(|_| "Space worker panicked")?;
    }
    let workers = thread::available_parallelism()
        .map_or(2, usize::from)
        .clamp(2, 16);
    let mut results = Vec::new();
    for chunk in items.chunks(workers) {
        thread::scope(|scope| -> HostResult<()> {
            let handles = chunk
                .iter()
                .map(|item| scope.spawn(|| f(item)))
                .collect::<Vec<_>>();
            // Join every worker even after an error. A second unjoined
            // panic would otherwise unwind the enclosing scope.
            let joined = handles
                .into_iter()
                .map(|handle| handle.join())
                .collect::<Vec<_>>();
            for value in joined {
                results.push(value.map_err(|_| "Space worker panicked")??);
            }
            Ok(())
        })?;
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The changed space 1 is read by 2, 3 and 4, and 3 by 5. Space 6 reads 5
    /// and 4.
    #[test]
    fn a_next_round_reaches_only_what_its_rules_read_and_change() {
        let space = |n: u8| [n; 32];
        let set = |ids: &[u8]| ids.iter().map(|&n| space(n)).collect::<BTreeSet<_>>();
        let graph = || {
            WaveCoordinator::delivery_ranks(space(1), |from| match from[0] {
                1 => set(&[2, 3, 4]),
                3 => set(&[5]),
                4 | 5 => set(&[6]),
                _ => BTreeSet::new(),
            })
        };
        for (consumers, kept) in [
            (&[2][..], &[2][..]),
            (&[5], &[3, 5, 6]),
            (&[4], &[4, 6]),
            (&[2, 6], &[2, 3, 4, 5, 6]),
            (&[7], &[]),
        ] {
            let mut ranks = graph();
            WaveCoordinator::keep_related(&mut ranks, &set(consumers));
            let ids: BTreeSet<_> = ranks.iter().flat_map(|g| g.keys().copied()).collect();
            assert_eq!(ids, set(kept), "{consumers:?}");
            assert!(ranks.iter().all(|group| !group.is_empty()));
        }
    }
}
