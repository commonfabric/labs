//! Equality ranges for loaded images, event overlays and conflict checks.

use super::{Change, Datum, Row, RowKey, Staged, Value, World, value::ScalarKey};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
#[cfg(not(target_arch = "wasm32"))]
use std::collections::{BTreeMap, BTreeSet};

/// A range includes misses. A change can cross either end of the range.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeyRange {
    pub relation: RelationId,
    pub index: SearchIndexId,
    pub fields: Vec<FieldId>,
    pub values: Vec<Datum>,
}

impl KeyRange {
    fn matches(&self, row: &Row) -> bool {
        self.fields.iter().zip(&self.values).all(|(field, value)| {
            row.fields
                .get(field)
                .is_some_and(|v| v.value.same_key(&value.value))
        })
    }

    /// Independent full-image oracle for checking a directory load. Observe
    /// nonmatches even after the requested prefix has been collected.
    pub fn recompute(&self, world: &World, limit: usize) -> SeekResult {
        let mut result = SeekResult::default();
        for key in world.ordered_keys(self.relation) {
            let row = world.rows.get(&key).expect("ordered row");
            let order = world.row_order.get(&key);
            for label in contributors(row, &self.fields).chain(order.map(|v| &v.1)) {
                if !result.labels.contains(label) {
                    result.labels.push(label.clone());
                }
            }
            if result.rows.len() < limit && self.matches(row) {
                if let Some(partition) = world.partitions.get(&key) {
                    result.partitions.insert(key.clone(), partition.clone());
                }
                result.rows.push((key, row.clone(), order.map(|v| v.0)));
            }
        }
        result
    }

    pub fn conflicts(&self, key: &RowKey, before: Option<&Row>, after: Option<&Row>) -> bool {
        self.relation == key.relation
            && (before.is_some_and(|r| self.matches(r)) || after.is_some_and(|r| self.matches(r)))
    }
}

/// A host seek returns the matching rows and every contributing class.
#[derive(Default)]
pub struct SeekResult {
    pub labels: Vec<TimedLabel>,
    pub rows: Vec<(RowKey, Row, Option<u64>)>,
    /// The same partition evidence as a hydrated world for personal rows.
    pub partitions: std::collections::BTreeMap<RowKey, Vec<u8>>,
}

pub type Seek<'a> = dyn Fn(&KeyRange, usize, &mut LabelDictionary) -> Result<Option<SeekResult>, crate::Refusal>
    + 'a;

type Key = Vec<ScalarKey>;
type Position = (bool, u64, RowKey);

pub(super) fn scalar(values: impl IntoIterator<Item = impl AsRef<Value>>) -> Option<Key> {
    values
        .into_iter()
        .map(|v| ScalarKey::new(v.as_ref()))
        .collect()
}

/// An absent optional field has a key as well. Its row stays in the index, and
/// so the row's labels still contribute to every lookup.
fn row_key(fields: &[FieldId], row: &Row) -> Option<Key> {
    fields
        .iter()
        .map(|f| match row.fields.get(f) {
            Some(value) => ScalarKey::new(&value.value),
            None => Some(ScalarKey::Undefined),
        })
        .collect()
}

#[derive(Default)]
pub(super) struct Updates(PlanTable<(RelationId, SearchIndexId), Delta>);

#[derive(Default)]
struct Delta {
    cursor: usize,
    groups: Groups<Members>,
    previous: super::RowTable<(Key, Vec<TimedLabel>)>,
    changed: super::RowTable<()>,
    moved: bool,
    created: super::RowTable<usize>,
    labels: LabelCounts,
}

/// A seek counts departures from the original image even when no new row
/// matches that key.
#[derive(Default)]
struct Members {
    rows: super::RowTable<()>,
    departures: usize,
}

/// Keys can arrive in any order. The browser shares one grow-only index
/// across the two payload types. A group's slot is private to this index.
#[derive(Default)]
struct Groups<T> {
    #[cfg(target_arch = "wasm32")]
    slots: commonfabric_core_kernel::index::Index<Key, usize>,
    #[cfg(not(target_arch = "wasm32"))]
    slots: BTreeMap<Key, usize>,
    values: Vec<T>,
}

impl<T: Default> Groups<T> {
    fn get(&self, key: &Key) -> Option<&T> {
        self.slots.get(key).map(|&slot| &self.values[slot])
    }

    fn group(&mut self, key: Key) -> &mut T {
        let slot = match self.slots.get(&key) {
            Some(&slot) => slot,
            None => {
                let slot = self.values.len();
                self.values.push(T::default());
                self.slots.insert(key, slot);
                slot
            }
        };
        &mut self.values[slot]
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl Groups<Vec<Position>> {
    /// A browser image supplies each row exactly once. Order each group
    /// before taking any prefix, including the row key tie break.
    fn order_positions(&mut self) {
        for positions in &mut self.values {
            stable_sort_by(positions, Ord::cmp);
        }
    }
}

impl Updates {
    /// Each staged write enters a range index at most once per event.
    pub(super) fn advance(
        &mut self,
        range: &KeyRange,
        key: &Key,
        world: &World,
        staged: &[Staged],
        rows: &super::RowTable<Option<Row>>,
        fetched: &super::RowTable<Row>,
    ) -> usize {
        let delta = self.0.entry((range.relation, range.index)).or_default();
        for (i, entry) in staged.iter().enumerate().skip(delta.cursor) {
            let row = match &entry.change {
                Change::Create(k, _) if k.relation == range.relation => {
                    delta.labels.add(&entry.label);
                    delta.created.insert(k.clone(), i);
                    k
                }
                Change::MoveAfter(k, _) if k.relation == range.relation => {
                    delta.labels.add(&entry.label);
                    delta.moved = true;
                    continue;
                }
                Change::Set(k, f, _) if range.fields.contains(f) => k,
                Change::Remove(k) => k,
                _ => continue,
            };
            if row.relation != range.relation {
                continue;
            }
            if delta.changed.insert(row.clone(), ()).is_none()
                && let Some(old) = world
                    .rows
                    .get(row)
                    .or_else(|| fetched.get(row))
                    .and_then(|v| row_key(&range.fields, v))
            {
                delta.groups.group(old).departures += 1;
            }
            if let Some((old, labels)) = delta.previous.remove(row) {
                delta.groups.group(old).rows.remove(row);
                delta.labels.remove(labels);
            }
            if let Some(Some(value)) = rows.get(row)
                && let Some(new) = row_key(&range.fields, value)
            {
                let labels = delta.labels.insert(contributors(value, &range.fields));
                delta.groups.group(new.clone()).rows.insert(row.clone(), ());
                delta.previous.insert(row.clone(), (new, labels));
            }
        }
        delta.cursor = staged.len();
        if delta.moved {
            world.rows.len()
        } else {
            delta.groups.get(key).map_or(0, |group| group.departures)
        }
    }

    pub(super) fn merge(
        &self,
        range: &KeyRange,
        key: &Key,
        world: &World,
        overlay: &super::Overlay,
        mut found: Vec<Position>,
    ) -> (Vec<RowKey>, Vec<TimedLabel>, bool) {
        let delta = &self.0[&(range.relation, range.index)];
        found.retain(|(_, _, k)| !delta.changed.contains_key(k));
        let mut appended = vec![];
        for k in delta
            .groups
            .get(key)
            .into_iter()
            .flat_map(|g| g.rows.keys())
        {
            if let Some(i) = delta.created.get(k) {
                appended.push((*i, k.clone()));
            } else {
                let order = world
                    .row_order
                    .get(k)
                    .map(|p| p.0)
                    .or_else(|| overlay.fetched_order.get(k).copied());
                found.push((order.is_none(), order.unwrap_or_default(), k.clone()));
            }
        }
        stable_sort_by(&mut found, Ord::cmp);
        stable_sort_by(&mut appended, Ord::cmp);
        let mut ordered: Vec<_> = found
            .into_iter()
            .map(|(_, _, k)| k)
            .chain(appended.into_iter().map(|(_, k)| k))
            .collect();
        if delta.moved {
            // The anchor need not match this range. Moves already require a
            // complete order, so replay them before selecting its members.
            let mut order = world.ordered_keys(range.relation);
            for entry in &overlay.staged {
                if let Change::Create(k, _) | Change::MoveAfter(k, _) = &entry.change
                    && k.relation == range.relation
                {
                    entry.change.reorder(&mut order);
                }
            }
            let members: PlanKeys<_> = ordered.into_iter().collect();
            order.retain(|k| members.contains(k));
            ordered = order;
        }
        (ordered, delta.labels.current(), !delta.previous.is_empty())
    }
}

fn contributors<'a>(row: &'a Row, fields: &'a [FieldId]) -> impl Iterator<Item = &'a TimedLabel> {
    std::iter::once(&row.existence).chain(
        fields
            .iter()
            .filter_map(|f| row.fields.get(f).map(|v| &v.label)),
    )
}

/// A class contributes until its last row leaves the index. Staged
/// occurrence edits contribute independently of their row's current key.
#[derive(Default)]
struct LabelCounts(Vec<(TimedLabel, usize)>);

impl LabelCounts {
    fn add(&mut self, label: &TimedLabel) {
        if let Some((_, n)) = self.0.iter_mut().find(|(v, _)| v == label) {
            *n += 1;
        } else {
            self.0.push((label.clone(), 1));
        }
    }

    fn insert<'a>(&mut self, labels: impl Iterator<Item = &'a TimedLabel>) -> Vec<TimedLabel> {
        let mut added = Vec::new();
        for label in labels {
            if !added.contains(label) {
                self.add(label);
                added.push(label.clone());
            }
        }
        added
    }

    fn remove(&mut self, labels: Vec<TimedLabel>) {
        for label in labels {
            self.0.iter_mut().find(|(v, _)| *v == label).unwrap().1 -= 1;
        }
        self.0.retain(|(_, n)| *n > 0);
    }

    fn current(&self) -> Vec<TimedLabel> {
        self.0.iter().map(|(label, _)| label.clone()).collect()
    }
}

#[derive(Default)]
pub(crate) struct Indexes(PlanTable<(RelationId, Vec<FieldId>), Index>);

#[derive(Default)]
struct Index {
    #[cfg(target_arch = "wasm32")]
    entries: Groups<Vec<Position>>,
    #[cfg(not(target_arch = "wasm32"))]
    entries: BTreeMap<Key, BTreeSet<Position>>,
    // Only the server patches a retained index. A browser snapshot has no
    // dirty rows and never needs the inverse mapping used to remove them.
    #[cfg(not(target_arch = "wasm32"))]
    previous: BTreeMap<RowKey, (Key, Position, Vec<TimedLabel>)>,
    labels: LabelCounts,
    #[cfg(not(target_arch = "wasm32"))]
    dirty: BTreeSet<RowKey>,
    ready: bool,
    #[cfg(not(target_arch = "wasm32"))]
    key_bytes: usize,
    #[cfg(not(target_arch = "wasm32"))]
    order: std::rc::Rc<()>,
}

impl Indexes {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn estimated_bytes(&self) -> usize {
        // Each position also has an inverse entry holding its keys and labels.
        self.0
            .iter()
            .map(|((_, fields), index)| {
                index.previous.len() * (256 + 128 * fields.len())
                    + 64 * index.dirty.len()
                    + index.key_bytes
            })
            .sum()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn changed(&mut self, key: &RowKey) {
        for ((r, _), index) in &mut self.0 {
            if key.relation == *r {
                index.dirty.insert(key.clone());
            }
        }
    }

    fn refresh(
        &mut self,
        world: &World,
        relation: RelationId,
        fields: &[FieldId],
        partition: Option<&[u8]>,
    ) -> &Index {
        #[cfg(not(target_arch = "wasm32"))]
        let order = if partition.is_none() {
            let (order, moved) = world.row_order.take_positions(relation);
            for key in moved {
                self.changed(&key);
            }
            Some(order)
        } else {
            None
        };
        let index = self.0.entry((relation, fields.to_vec())).or_default();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(order) = order
            && !std::rc::Rc::ptr_eq(&index.order, &order)
        {
            *index = Index {
                order,
                ..Default::default()
            };
        }
        let included = |key: &RowKey| {
            partition.is_none_or(|p| world.partitions.get(key).is_some_and(|v| v == p))
        };
        if !index.ready {
            for (key, row) in world
                .rows
                .range(RowKey::start(relation)..)
                .take_while(|(k, _)| k.relation == relation)
            {
                if included(key) {
                    index.insert(world, fields, key, row);
                }
            }
            #[cfg(target_arch = "wasm32")]
            index.entries.order_positions();
            index.ready = true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        for key in std::mem::take(&mut index.dirty) {
            if let Some((old, position, labels)) = index.previous.remove(&key) {
                let entries = index.entries.get_mut(&old).unwrap();
                entries.remove(&position);
                #[cfg(not(target_arch = "wasm32"))]
                {
                    index.key_bytes -= key_bytes(&old, entries.is_empty());
                }
                if entries.is_empty() {
                    index.entries.remove(&old);
                }
                index.labels.remove(labels);
            }
            if included(&key)
                && let Some(row) = world.rows.get(&key)
            {
                index.insert(world, fields, &key, row);
            }
        }
        index
    }

    pub(super) fn lookup(
        &mut self,
        world: &World,
        range: &KeyRange,
        key: &Key,
        limit: usize,
        partition: Option<&[u8]>,
    ) -> (Vec<Position>, Vec<TimedLabel>) {
        let index = self.refresh(world, range.relation, &range.fields, partition);
        (
            index
                .entries
                .get(key)
                .into_iter()
                .flatten()
                .take(limit)
                .cloned()
                .collect(),
            index.labels.current(),
        )
    }
}

/// Each row owns its inverse key. The forward index owns one more
/// copy per distinct key, shared by all positions in its bucket.
#[cfg(not(target_arch = "wasm32"))]
fn key_bytes(key: &Key, distinct: bool) -> usize {
    fn payload_bytes(part: &ScalarKey) -> usize {
        match part {
            ScalarKey::Union(_, inner) => size_of::<ScalarKey>() + payload_bytes(inner),
            ScalarKey::Text(t) | ScalarKey::Principal(t) => t.index_key().len(),
            ScalarKey::Bytes(b) | ScalarKey::Opaque(b) => b.0.len(),
            _ => 0,
        }
    }
    let bytes: usize = key.iter().map(payload_bytes).sum();
    bytes * (1 + usize::from(distinct))
}

impl Index {
    fn insert(&mut self, world: &World, fields: &[FieldId], key: &RowKey, row: &Row) {
        let Some(value) = row_key(fields, row) else {
            return;
        };
        let occurrence = world.row_order.get(key);
        let position = (
            occurrence.is_none(),
            occurrence.map_or(0, |v| v.0),
            key.clone(),
        );
        let contributors = contributors(row, fields).chain(occurrence.map(|v| &v.1));
        #[cfg(target_arch = "wasm32")]
        {
            for label in contributors {
                self.labels.add(label);
            }
            self.entries.group(value).push(position);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let labels = self.labels.insert(contributors);
            let entries = self.entries.entry(value.clone()).or_default();
            self.key_bytes += key_bytes(&value, entries.is_empty());
            entries.insert(position.clone());
            self.previous.insert(key.clone(), (value, position, labels));
        }
    }
}

/// Each set of postings belongs to one immutable provider snapshot and
/// partition. In particular, an empty result cannot cross readers.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub(crate) struct ProviderIndexes(BTreeMap<(RelationId, FieldId), Option<ProviderRange>>);

#[cfg(not(target_arch = "wasm32"))]
struct ProviderRange {
    index: Index,
    width: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl ProviderIndexes {
    pub(crate) fn candidates(
        &mut self,
        source: &crate::eval::Evaluator<'_>,
        site: (RelationId, FieldId),
        value: &Datum,
        counts: &mut crate::eval::EvalCounters,
        fuel: u64,
        dictionary: &mut LabelDictionary,
    ) -> Option<(Vec<crate::RowKey>, u64)> {
        use commonfabric_core_oplib::collections::MAX_VALUE_BYTES;
        const MAX_SITES: usize = 8;
        const MAX_BYTES: usize = MAX_VALUE_BYTES / MAX_SITES;
        let width = |v: &Value| match v {
            Value::Text(s) => Some(s.index_key().len()),
            Value::Number(_) | Value::Int(_) | Value::Enum(_) | Value::Bool(_) => Some(0),
            _ => None,
        };
        let argument = width(&value.value)?;
        if argument > MAX_BYTES {
            return None;
        }
        let world = source.world;
        let (relation, field) = site;
        if self.0.len() >= MAX_SITES && !self.0.contains_key(&site) {
            self.0.pop_first();
        }
        let mut retry = false;
        let range = self.0.entry(site).or_insert_with(|| {
            let mut index = Index::default();
            let mut max = 0;
            let mut labels = None;
            for (k, row) in world
                .rows
                .range(RowKey::start(relation)..)
                .take_while(|(k, _)| k.relation == relation)
            {
                if !source.in_scope(k) {
                    continue;
                }
                counts.index_rows += 1;
                let operand = row.fields.get(&field)?;
                if !dictionary
                    .can_access_id(source.session.clearance(), &operand.label)
                    .ok()?
                {
                    return None;
                }
                let current = (
                    &row.existence,
                    world.row_order.get(k).map(|p| &p.1),
                    &operand.label,
                );
                // A retained row must make every observation of an omitted
                // miss. Mixed label classes require the ordinary scan.
                if *labels.get_or_insert(current) != current {
                    return None;
                }
                let size = width(&operand.value)?;
                max = max.max(size);
                // Charge space for both copies of a new key before
                // creating either. Reserve the scan even on a cold miss.
                if index.key_bytes + 2 * size + (index.previous.len() + 1) * 384 > MAX_BYTES {
                    return None;
                }
                if (64 + 4 * (max + argument) as u64) * world.rows.len() as u64 > fuel {
                    retry = true;
                    return None;
                }
                index.insert(world, &[field], k, row);
            }
            Some(ProviderRange { index, width: max })
        });
        if retry {
            self.0.remove(&site);
            return None;
        }
        let range = range.as_ref()?;
        let key = vec![ScalarKey::new(&value.value)?];
        counts.lookups += 1;
        let mut rows = range
            .index
            .entries
            .get(&key)
            .into_iter()
            .flatten()
            .map(|(_, _, k)| k.clone())
            .collect::<Vec<_>>();
        if rows.is_empty()
            && let Some(first) = range.index.previous.keys().next()
        {
            // Even a miss observes the predicate and argument on a nonempty source.
            rows.push(first.clone());
        }
        Some((rows, (argument + range.width) as u64))
    }
}

#[test]
fn a_browser_prefix_orders_ties_by_row_and_missing_positions_last() {
    use commonfabric_core_ir::identity::Id;

    let row = |n| RowKey {
        relation: RelationId(1),
        id: Id::from_bytes([n; 32]),
    };
    let key = vec![ScalarKey::Int(1)];
    let mut groups = Groups::default();
    let positions: &mut Vec<Position> = groups.group(key.clone());
    positions.extend([
        (true, 0, row(1)),
        (false, 9, row(2)),
        (false, 3, row(4)),
        (false, 3, row(3)),
    ]);
    groups.order_positions();
    let ordered = groups.get(&key).unwrap();
    assert_eq!(&ordered[..2], &[(false, 3, row(3)), (false, 3, row(4))]);
    assert_eq!(&ordered[2..], &[(false, 9, row(2)), (true, 0, row(1))]);
}

#[test]
fn a_second_visit_to_a_group_keeps_its_rows_and_departures() {
    use commonfabric_core_ir::identity::Id;

    let mut groups = Groups::<Members>::default();
    let key = |n| vec![ScalarKey::Int(n)];
    let row = |n| RowKey {
        relation: RelationId(1),
        id: Id::from_bytes([n; 32]),
    };
    for n in (0..=255u8).rev() {
        let group = groups.group(key(n.into()));
        group.rows.insert(row(n), ());
        group.departures = n.into();
    }
    for n in 0..=255u8 {
        let group = groups.group(key(n.into()));
        assert!(group.rows.contains_key(&row(n)));
        assert_eq!(group.departures, usize::from(n));
        group.rows.remove(&row(n));
    }
    assert!(groups.get(&key(256)).is_none());
    assert_eq!(groups.get(&key(255)).unwrap().departures, 255);
}

#[test]
fn removing_a_staged_row_releases_its_key_label_but_keeps_the_order_observation() {
    use super::{Destination, Overlay};
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_kernel::{Atom, Label};

    let mut dictionary = LabelDictionary::new();
    let public = dictionary.public();
    let private = dictionary
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        })
        .unwrap();
    let relation = RelationId(1);
    let field = FieldId(0);
    let range = KeyRange {
        relation,
        index: SearchIndexId(0),
        fields: vec![field],
        values: vec![Datum::new(Value::Int(1), public.clone())],
    };
    let key = scalar(range.values.iter().map(|v| &v.value)).unwrap();
    let id = RowKey {
        relation,
        id: Id::from_bytes([1; 32]),
    };
    let row = Row {
        existence: public.clone(),
        fields: [(field, Datum::new(Value::Int(1), private.clone()))].into(),
    };
    let stage = |change| Staged {
        change,
        label: public.clone(),
        destination: Destination::Membership(relation),
        site: InstructionSite {
            function: FunctionId(0),
            block_path: vec![],
            instruction: 0,
        },
        bound_verbs: Default::default(),
        text: None,
    };
    let world = World::default();
    let mut overlay = Overlay::default();
    let mut updates = Updates::default();
    let mut seek = |overlay: &Overlay| {
        updates.advance(
            &range,
            &key,
            &world,
            &overlay.staged,
            &overlay.rows,
            &overlay.fetched,
        );
        updates.merge(&range, &key, &world, overlay, vec![])
    };
    overlay
        .staged
        .push(stage(Change::Create(id.clone(), row.clone())));
    overlay.rows.insert(id.clone(), Some(row));
    let (rows, labels, live) = seek(&overlay);
    assert!(live && labels.contains(&private));
    assert_eq!(rows.as_slice(), std::slice::from_ref(&id));
    overlay.staged.push(stage(Change::Remove(id.clone())));
    overlay.rows.insert(id, None);
    assert_eq!(seek(&overlay), (vec![], vec![public], false));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn projection_bytes_charge_the_values_of_other_instances() {
    use commonfabric_core_ir::{identity::Id, plan::InterfaceId};

    const MIB: usize = 1024 * 1024;
    let mut world = World::default();
    let empty = world.projection_bytes();
    let public = LabelDictionary::new().public();
    let value = Datum::new(Value::Bytes(Bytes(vec![0; MIB])), public);
    let member = (Id::from_bytes([1; 32]), InterfaceId(0), None);
    world.member_values.insert(member, value);
    assert!(world.projection_bytes() >= empty + MIB);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn projection_bytes_charge_both_owned_copies_of_long_index_keys() {
    use commonfabric_core_ir::identity::Id;

    let mut world = World::default();
    let public = LabelDictionary::new().public();
    let relation = RelationId(1);
    let field = FieldId(0);
    let mut keys = vec![];
    const MIB: usize = 1024 * 1024;
    for n in 1..=6 {
        let key = RowKey {
            relation,
            id: Id::from_bytes([n; 32]),
        };
        let value = Value::Bytes(Bytes(vec![n % 5; MIB]));
        world.rows.insert(
            key.clone(),
            Row {
                existence: public.clone(),
                fields: [(field, Datum::new(value, public.clone()))].into(),
            },
        );
        keys.push(key);
    }
    let rows = world.projection_bytes();
    assert!(rows + 6 * MIB < 16 * MIB);
    world
        .rows
        .keyed
        .borrow_mut()
        .refresh(&world, relation, &[field], None);
    // Six inverse keys share five distinct forward keys.
    assert!((rows + 11 * MIB..rows + 12 * MIB).contains(&world.projection_bytes()));
    for key in keys {
        world.rows.remove(&key);
    }
    world
        .rows
        .keyed
        .borrow_mut()
        .refresh(&world, relation, &[field], None);
    assert!(world.projection_bytes() < MIB);
}
