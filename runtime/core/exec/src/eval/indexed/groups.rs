//! Reads first rows from class-led order and grouping indexes. A subscription
//! can reuse a fallback order while it fits the retained demand budget.

use super::*;
use commonfabric_core_store::{
    binding::{
        Error, Result, Row as Stored, RowScope, Snapshot,
        groups::{Entry, Groups, Occurrence, Range},
    },
    sequencer::change_floor,
};
use std::sync::{Arc, Mutex};

type RowId = [u8; 32];
/// The rank of a group's first row, where the group first occurs, and the
/// group. Finding the second part reads the whole group. It is absent until a
/// read finds another group of the same rank among its rows.
type Order = (Vec<u8>, Option<Occurrence>, Vec<u8>);
const WALK_MULTIPLE: usize = 8;

#[derive(Clone, Default)]
pub struct Demand(Arc<Mutex<Option<Derived>>>);

#[derive(Clone)]
pub struct FirstRows {
    pub grouped: Index,
    pub demand: Demand,
}

#[derive(Default)]
struct Derived {
    source: Option<(RelationKey, RowScope, Index, Index, u32)>,
    epoch: Option<u64>,
    time: i64,
    position: u64,
    generation: u64,
    classes: Vec<u32>,
    expiry: Option<i64>,
    order: BTreeMap<Order, RowId>,
    by_group: BTreeMap<Vec<u8>, (Vec<u8>, Option<Occurrence>)>,
    witnesses: BTreeMap<RowId, Vec<u8>>,
}

impl Derived {
    // Limit both the number of tree entries and their variable-size keys.
    // The fallback can grow on an incremental update as well as a cold read.
    fn fits(&self, count: usize) -> bool {
        const MAX_GROUPS: usize = 1024;
        const MAX_KEY_BYTES: usize = 1024 * 1024;
        if self.by_group.len() > count.saturating_mul(4).min(MAX_GROUPS) {
            return false;
        }
        let order_bytes = |rank: &Vec<u8>, place: &Option<Occurrence>| {
            rank.capacity() + place.as_ref().map_or(0, |(_, bytes, _)| bytes.capacity())
        };
        let bytes = self.classes.capacity() * size_of::<u32>()
            + self
                .order
                .keys()
                .map(|(rank, place, group)| order_bytes(rank, place) + group.capacity())
                .sum::<usize>()
            + self
                .by_group
                .iter()
                .map(|(group, (rank, place))| order_bytes(rank, place) + group.capacity())
                .sum::<usize>()
            + self.witnesses.values().map(Vec::capacity).sum::<usize>();
        bytes <= MAX_KEY_BYTES
    }

    fn insert(&mut self, order: Order, id: RowId) {
        self.witnesses.insert(id, order.2.clone());
        if let Some(place) = &order.1 {
            self.witnesses.insert(place.2, order.2.clone());
        }
        self.by_group
            .insert(order.2.clone(), (order.0.clone(), order.1.clone()));
        self.order.insert(order, id);
    }

    fn remove(&mut self, group: &[u8]) -> Option<(Order, RowId)> {
        let (rank, place) = self.by_group.remove(group)?;
        let order = (rank, place, group.to_vec());
        let id = self.order.remove(&order)?;
        for witness in [Some(id), order.1.as_ref().map(|place| place.2)]
            .into_iter()
            .flatten()
        {
            // A row that moved to another group can already stand for that one.
            if self.witnesses.get(&witness).is_some_and(|g| g == group) {
                self.witnesses.remove(&witness);
            }
        }
        Some((order, id))
    }

    /// The groups that stand among the first `count` or share the last rank
    /// of these, and whose place among groups of the same rank is unknown.
    fn unplaced(&self, count: usize) -> Vec<Vec<u8>> {
        let mut found = Vec::new();
        let mut orders = self.order.keys().peekable();
        let mut seen = 0;
        while seen < count
            && let Some((rank, place, group)) = orders.next()
        {
            seen += 1;
            let start = found.len();
            // Groups without a known place come first in their rank.
            if place.is_none() && orders.peek().is_some_and(|next| next.0 == *rank) {
                found.push(group.clone());
                while let Some(next) = orders.next_if(|next| next.0 == *rank && next.1.is_none()) {
                    found.push(next.2.clone());
                }
                seen += found.len() - start - 1;
            }
        }
        found
    }
}

struct Read<'a> {
    indexes: Groups,
    classes: &'a [u32],
    snapshot: &'a Snapshot<'a>,
}

impl Read<'_> {
    /// A stable minimum in each readable class suffices to choose the row.
    fn first(&self, group: &[u8]) -> Result<Option<Entry>> {
        let mut best: Option<Entry> = None;
        for &class in self.classes {
            self.indexes
                .entries(self.snapshot, class, Range::Group(group), |entry| {
                    if best
                        .as_ref()
                        .is_none_or(|b| (&entry.rank, &entry.position) < (&b.rank, &b.position))
                    {
                        best = Some(entry);
                    }
                    Ok(false)
                })?;
        }
        Ok(best)
    }

    fn occurrence(&self, entry: &Entry, left: &mut usize) -> Result<Occurrence> {
        if entry.rank.is_empty() {
            return Ok(entry.position.clone());
        }
        let mut position = entry.position.clone();
        for &class in self.classes {
            self.indexes
                .entries(self.snapshot, class, Range::Group(&entry.group), |e| {
                    *left = left.saturating_sub(1);
                    if e.position < position {
                        position = e.position;
                    }
                    Ok(*left != 0)
                })?;
            if *left == 0 {
                break;
            }
        }
        Ok(position)
    }

    /// Each stream can stop after its own first k winners and the entire
    /// boundary run. No later candidate can enter the merged prefix.
    fn walk(&self, order_classes: &[u32], count: usize) -> Result<Option<Vec<RowId>>> {
        if count == 0 {
            return Ok(Some(vec![]));
        }
        let mut kept = Vec::new();
        let budget = count.saturating_mul(WALK_MULTIPLE);
        let mut remaining = budget.saturating_mul(order_classes.len());
        for &class in order_classes {
            let mut left = budget;
            let start = kept.len();
            let mut last = None;
            self.indexes
                .entries(self.snapshot, class, Range::Order, |candidate| {
                    left -= 1;
                    remaining -= 1;
                    if !self.classes.contains(&candidate.group_class) {
                        return Ok(left != 0);
                    }
                    if kept.len() - start >= count && last.as_ref() != Some(&candidate.rank) {
                        return Ok(false);
                    }
                    if self
                        .first(&candidate.group)?
                        .is_some_and(|winner| winner.position.2 == candidate.position.2)
                    {
                        last = Some(candidate.rank.clone());
                        kept.push(candidate);
                    }
                    Ok(left != 0)
                })?;
            if left == 0 {
                return Ok(None);
            }
        }
        kept.sort_by(|a, b| a.rank.cmp(&b.rank));
        let mut result = Vec::new();
        for run in kept.chunk_by(|a, b| a.rank == b.rank) {
            if run.len() == 1 {
                result.push(run[0].position.2);
            } else {
                let mut tied = Vec::new();
                for entry in run {
                    tied.push((self.occurrence(entry, &mut remaining)?, entry.position.2));
                    if remaining == 0 {
                        return Ok(None);
                    }
                }
                tied.sort();
                result.extend(tied.into_iter().map(|(_, id)| id));
            }
            if result.len() >= count {
                break;
            }
        }
        result.truncate(count);
        Ok(Some(result))
    }

    fn refresh(&self, state: &mut Derived, group: Vec<u8>) -> Result<()> {
        state.remove(&group);
        if let Some(first) = self.first(&group)? {
            let id = first.position.2;
            // Without a rank, a group first occurs at its first row.
            let place = first.rank.is_empty().then_some(first.position);
            let rank = if self.indexes.grouped == self.indexes.ordered {
                vec![]
            } else {
                first.rank
            };
            state.insert((rank, place, group), id);
        }
        Ok(())
    }

    /// Finds where a group first occurs, for each group among the first
    /// `count` that shares its rank with another one.
    fn place(&self, state: &mut Derived, count: usize) -> Result<()> {
        for group in state.unplaced(count) {
            if let Some(first) = self.first(&group)?
                && let Some(((rank, _, group), id)) = state.remove(&group)
            {
                let mut unlimited = usize::MAX;
                let place = self.occurrence(&first, &mut unlimited)?;
                state.insert((rank, Some(place), group), id);
            }
        }
        Ok(())
    }

    fn build(&self, state: &mut Derived) -> Result<()> {
        for &class in self.classes {
            let mut previous = None;
            loop {
                let mut next = None;
                self.indexes.entries(
                    self.snapshot,
                    class,
                    Range::Next(previous.as_deref()),
                    |e| {
                        next = Some(e.group);
                        Ok(false)
                    },
                )?;
                let Some(group) = next else { break };
                if !state.by_group.contains_key(&group) {
                    self.refresh(state, group.clone())?;
                }
                previous = Some(group);
            }
        }
        Ok(())
    }

    /// Only a departure of a witness, or an arrival, can change a group.
    fn update(&self, state: &mut Derived) -> Result<()> {
        let mut dirty = BTreeSet::new();
        let (relation, owner) = (self.indexes.relation, self.indexes.scope.owner);
        for id in self
            .snapshot
            .changed_rows(relation, &owner, state.position)?
        {
            if let Some(group) = state.witnesses.get(&id) {
                dirty.insert(group.clone());
            }
            for &class in self.classes {
                self.indexes
                    .entries(self.snapshot, class, Range::Row(&id), |e| {
                        dirty.insert(e.group);
                        Ok(false)
                    })?;
            }
        }
        for group in dirty {
            self.refresh(state, group)?;
        }
        Ok(())
    }

    fn select(&self, demand: &Demand, order_classes: &[u32], count: usize) -> Result<Vec<RowId>> {
        let mut held = demand
            .0
            .lock()
            .map_err(|_| Error::Format("Group order unavailable"))?;
        let snapshot = self.snapshot;
        let now = self.indexes.time;
        let head = snapshot.image_positions()?;
        let source = Some((
            self.indexes.relation,
            self.indexes.scope,
            self.indexes.grouped,
            self.indexes.ordered,
            snapshot.layout_version()?,
        ));
        let epoch = snapshot.stable_epoch();
        let mut state = if let Some(mut state) = held.take()
            && state.source == source
            && now >= state.time
            && (state.position < head.space_position || (epoch.is_some() && state.epoch == epoch))
            && state.classes == self.classes
            && state.generation == head.generation
            && state.expiry.is_none_or(|t| t >= now)
            && state.position <= head.space_position
            && state.position >= change_floor(snapshot, 0)?
        {
            if state.position != head.space_position {
                self.update(&mut state)?;
                state.position = head.space_position;
                state.expiry = snapshot.scoped_expiry(
                    self.indexes.relation,
                    self.indexes.scope,
                    now.saturating_sub(1),
                )?;
            }
            state.epoch = epoch;
            state.time = now;
            state
        } else {
            if self.indexes.grouped != self.indexes.ordered
                && let Some(ids) = self.walk(order_classes, count)?
            {
                return Ok(ids);
            }
            let mut state = Derived {
                source,
                epoch,
                time: now,
                position: head.space_position,
                generation: head.generation,
                classes: self.classes.to_vec(),
                expiry: snapshot.scoped_expiry(
                    self.indexes.relation,
                    self.indexes.scope,
                    now.saturating_sub(1),
                )?,
                ..Default::default()
            };
            snapshot.record_combined_build();
            self.build(&mut state)?;
            state
        };
        self.place(&mut state, count)?;
        let ids = state.order.values().take(count).copied().collect();
        if state.fits(count) {
            *held = Some(state);
        }
        Ok(ids)
    }
}

impl FirstRows {
    pub(super) fn rows(
        &self,
        snapshot: &Snapshot<'_>,
        indexes: Groups,
        order_classes: &[u32],
        count: usize,
        allows: impl Fn(u32) -> bool,
    ) -> Result<Option<Vec<Stored>>> {
        let key = indexes.relation;
        let classes =
            snapshot.projection_classes(key, self.grouped, indexes.time, indexes.scope)?;
        if classes.iter().any(|&id| !allows(id)) {
            return Ok(None);
        }
        self.readable(snapshot, indexes, order_classes, &classes, count)
    }

    /// A host performing an audited skip supplies both approved class sets.
    /// An order class can contain a group key the viewer cannot read.
    pub fn readable(
        &self,
        snapshot: &Snapshot<'_>,
        indexes: Groups,
        order_classes: &[u32],
        classes: &[u32],
        count: usize,
    ) -> Result<Option<Vec<Stored>>> {
        let key = indexes.relation;
        if indexes.grouped != self.grouped {
            return Ok(None);
        }
        let read = Read {
            indexes,
            classes,
            snapshot,
        };
        // Incremental demand tracks the shared space position only.
        let ids = if read.indexes.scope.partition == 0 {
            read.select(&self.demand, order_classes, count)?
        } else {
            read.select(&Demand::default(), order_classes, count)?
        };
        let mut rows = Vec::new();
        for (i, id) in ids.into_iter().enumerate() {
            let mut row = snapshot
                .get(key, &id)?
                .ok_or(Error::Format("Missing group winner"))?;
            if row.owner != read.indexes.scope.owner
                || row.partition != read.indexes.scope.partition
                || row.expiry.is_some_and(|t| t.0 < read.indexes.time)
                || !row
                    .visibility
                    .get(&self.grouped)
                    .is_some_and(|c| classes.contains(c))
            {
                return Ok(None);
            }
            // The restricted scan retains group order within equal ranks.
            row.occurrence = Some((i as u64).to_be_bytes().to_vec());
            rows.push(row);
        }
        Ok(Some(rows))
    }
}
