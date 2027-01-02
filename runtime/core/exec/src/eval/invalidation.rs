//! Compares view dependencies at a durable snapshot and routes key changes.

use commonfabric_core_ir::plan::ViewInput;
use commonfabric_core_store::schema::{Index, RelationKey, Value};
use std::collections::BTreeMap;
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
use std::collections::BTreeSet;

/// Each revision belongs to its own input. Batch is only for history retention.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Positions {
    pub generation: u64,
    pub batch: u64,
    pub inputs: BTreeMap<ViewInput, u64>,
}

impl Positions {
    pub fn current(&self, other: &Self) -> bool {
        self.generation == other.generation && self.inputs == other.inputs
    }

    /// Sets a relation's deadline on first demand, on a relevant write,
    /// or after its previous deadline fires. Zero means no live deadline.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn schedule_expiry(
        &mut self,
        snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
        key: RelationKey,
        now: i64,
    ) -> commonfabric_core_store::binding::Result<()> {
        if let Some(deadline) = self.inputs.get_mut(&ViewInput::NextExpiry {
            relation: key.relation,
        }) {
            // T-LABEL-17 includes the expiry second. Invalidate on the next tick.
            *deadline = snapshot
                .next_expiry(key, now.saturating_sub(1))?
                .and_then(|end| u64::try_from(end).ok())
                .map_or(0, |end| end + 1);
        }
        Ok(())
    }

    /// Advances ambient revisions without opening a database snapshot.
    pub fn tick(&mut self, now: u64) {
        for (input, revision) in &mut self.inputs {
            if let Some(period) = input.period() {
                *revision = now / period;
            } else if matches!(input, ViewInput::NextExpiry { .. }) && now >= *revision {
                *revision = 0;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Stream {
    pub relation: RelationKey,
    pub index: Index,
    pub partition: u32,
    pub class: u32,
}

/// Inclusive bounds in declared order. Empty bounds leave that end open.
#[derive(Clone, Debug)]
pub struct Range {
    pub stream: Stream,
    pub input: ViewInput,
    pub lower: Vec<Option<Value>>,
    pub upper: Vec<Option<Value>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Freshness {
    Current,
    Changed,
    Cold,
}

#[cfg(not(target_arch = "wasm32"))]
pub fn catch_up(
    snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
    previous: &Positions,
    current: &Positions,
    floor: u64,
    ranges: &[Range],
) -> commonfabric_core_store::binding::Result<Freshness> {
    use commonfabric_core_store::sequencer::{ChangeWindow, read_change_range};
    if previous.generation != current.generation
        || previous.batch < floor
        || previous.batch > current.batch
    {
        return Ok(Freshness::Cold);
    }
    if previous.current(current) {
        return Ok(Freshness::Current);
    }
    if previous.inputs.keys().ne(current.inputs.keys()) {
        return Ok(Freshness::Changed);
    }
    for (input, &position) in &previous.inputs {
        if current.inputs[input] == position {
            continue;
        }
        if current.inputs[input] < position
            || !matches!(
                input,
                ViewInput::Relation { .. }
                    | ViewInput::ThroughField { .. }
                    | ViewInput::BindingRelation { .. }
            )
        {
            return Ok(Freshness::Changed);
        }
        let mut indexed = false;
        for range in ranges.iter().filter(|r| &r.input == input) {
            indexed = true;
            let Stream {
                relation,
                index,
                partition,
                class,
            } = range.stream;
            let changes = read_change_range(
                snapshot,
                relation,
                ChangeWindow {
                    index,
                    partition,
                    visibility: class,
                    lower: &range.lower,
                    upper: &range.upper,
                    after: position,
                },
            )?;
            if !changes.is_empty() {
                return Ok(Freshness::Changed);
            }
        }
        if !indexed {
            return Ok(Freshness::Changed);
        }
    }
    Ok(Freshness::Current)
}

/// A half-open interval in the full encoded order. A short page has no end.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Interest {
    Input(ViewInput),
    Keys {
        stream: Stream,
        start: Vec<u8>,
        end: Option<Vec<u8>>,
    },
}

pub enum Change<'a> {
    Input(&'a ViewInput),
    Keys {
        stream: Stream,
        before: Option<&'a [u8]>,
        after: Option<&'a [u8]>,
    },
}

#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
type Segments<K> = BTreeMap<Vec<u8>, BTreeSet<K>>;

/// Disjoint segments allow one predecessor lookup per old and new key.
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub(crate) struct Registry<K> {
    inputs: BTreeMap<ViewInput, BTreeSet<K>>,
    keys: BTreeMap<Stream, Segments<K>>,
}

#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
impl<K> Default for Registry<K> {
    fn default() -> Self {
        Self {
            inputs: BTreeMap::new(),
            keys: BTreeMap::new(),
        }
    }
}

#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
impl<K: Ord + Clone> Registry<K> {
    pub fn register(&mut self, key: &K, interests: &[Interest], add: bool) {
        let edit = |set: &mut BTreeSet<K>| {
            if add {
                set.insert(key.clone());
            } else {
                set.remove(key);
            }
        };
        for interest in interests {
            match interest {
                Interest::Input(input) => {
                    let set = self.inputs.entry(input.clone()).or_default();
                    edit(set);
                    if set.is_empty() {
                        self.inputs.remove(input);
                    }
                }
                Interest::Keys { stream, start, end } => {
                    let map = self.keys.entry(*stream).or_default();
                    for point in std::iter::once(start).chain(end) {
                        if !map.contains_key(point) {
                            let previous = map
                                .range(..point.clone())
                                .next_back()
                                .map(|(_, v)| v.clone())
                                .unwrap_or_default();
                            map.insert(point.clone(), previous);
                        }
                    }
                    for (point, set) in map.range_mut(start.clone()..) {
                        if end.as_ref().is_some_and(|e| point >= e) {
                            break;
                        }
                        edit(set);
                    }
                    if !add {
                        for point in std::iter::once(start).chain(end) {
                            let previous = map.range(..point.clone()).next_back();
                            if map.get(point).is_some_and(|set| {
                                previous.map_or(set.is_empty(), |(_, before)| before == set)
                            }) {
                                map.remove(point);
                            }
                        }
                        if map.is_empty() {
                            self.keys.remove(stream);
                        }
                    }
                }
            }
        }
    }

    pub fn affected(&self, changes: &[Change<'_>]) -> BTreeSet<K> {
        let mut result = BTreeSet::new();
        for change in changes {
            match change {
                Change::Input(input) => {
                    if let Some(set) = self.inputs.get(input) {
                        result.extend(set.iter().cloned());
                    }
                }
                Change::Keys {
                    stream,
                    before,
                    after,
                } => {
                    if let Some(map) = self.keys.get(stream) {
                        for point in before.iter().chain(after) {
                            if let Some((_, set)) = map.range(..=point.to_vec()).next_back() {
                                result.extend(set.iter().cloned());
                            }
                        }
                    }
                }
            }
        }
        result
    }
}

/// The exact published cut of a mounted input. A new generation or a
/// change of authority invalidates even a byte-identical export (XSPACE-57).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExportRevision {
    pub space: [u8; 32],
    pub generation: u64,
    pub instance: [u8; 32],
    pub plan: commonfabric_core_ir::plan::PlanHash,
    pub export_rev: u64,

    /// The batch at which the supplier last loaded its image. A load can
    /// follow a change that no row write reports, such as a new value for an
    /// input that no row holds yet. A producer counts `export_rev` on its own,
    /// so the two numbers have no common order.
    pub loaded: u64,

    pub authority: commonfabric_core_kernel::MemoPosition,
    pub roles: u64,
    pub clock: u64,
}

/// Local serials let positions distinguish a retarget even when the two
/// sources happen to have the same durable revision.
#[derive(Default)]
pub struct Bindings {
    inputs: BTreeMap<commonfabric_core_ir::plan::InputId, (Option<ExportRevision>, u64)>,
}

impl Bindings {
    /// Records presence as well as absence so a first grant wakes a miss.
    pub fn bind(
        &mut self,
        id: commonfabric_core_ir::plan::InputId,
        revision: Option<ExportRevision>,
    ) -> bool {
        let entry = self.inputs.entry(id).or_default();
        if entry.0 == revision {
            return false;
        }
        *entry = (revision, entry.1.checked_add(1).expect("binding revision"));
        true
    }

    /// Returns the serial of this input alone.
    pub fn position(&self, id: commonfabric_core_ir::plan::InputId) -> u64 {
        self.inputs.get(&id).map_or(0, |entry| entry.1)
    }
}
