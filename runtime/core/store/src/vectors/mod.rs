//! Exact nearest windows over part-keyed SQLite tables and loaded columns.

mod image;
mod index;
mod maintained;
mod query;

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_oplib::vector::{Metric, Vector};

use crate::LabelClassId;
pub use crate::search::{RowKey, RowMode, SearchError};
pub use image::Image;
pub use maintained::Maintained;
pub use query::Data;

/// A plan's vector call site. All inputs to one union use the same metric.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Index {
    pub id: u32,
    pub metric: Metric,
}

/// One composed row-local projection. A failed local predicate omits the
/// entire entry. An undefined key still participates in strict access checks.
/// Contribution joins existence, key and predicate inputs (SEARCH-39).
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub row: RowKey,
    pub position: u64,
    pub existence: LabelClassId,
    pub contribution: LabelClassId,
    pub key_label: LabelClassId,
    pub equality: Vec<u8>,
    pub key: Option<Vector>,
}

impl Entry {
    fn vector(&self, index: Index) -> Option<&Vector> {
        self.key.as_ref().filter(|v| v.searchable(index.metric))
    }
}

/// An input in union order with its canonical encoded equality arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub index: Index,
    pub equality: Vec<u8>,
}

/// Exact continuation key. Source and position together give the input order.
#[derive(Clone, Debug)]
pub struct Cursor {
    pub distance: f64,
    pub source: usize,
    pub position: u64,
    pub row: RowKey,
}

impl Ord for Cursor {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.distance
            .total_cmp(&other.distance)
            .then_with(|| self.source.cmp(&other.source))
            .then_with(|| self.position.cmp(&other.position))
            .then_with(|| self.row.cmp(&other.row))
    }
}

impl PartialOrd for Cursor {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Cursor {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Cursor {}

/// The plan supplies resolved classes and authorizes skip mode. Predicate
/// labels include the session parameters that select parts.
#[derive(Clone, PartialEq)]
pub struct Query {
    pub sources: Vec<Source>,
    pub target: Option<Vector>,
    pub target_label: TimedLabel,
    pub predicate_label: TimedLabel,
    pub known_existence: BTreeSet<LabelClassId>,
    pub readable: BTreeMap<LabelClassId, TimedLabel>,
    pub key_labels: BTreeMap<LabelClassId, TimedLabel>,
    pub mode: RowMode,
    pub after: Option<Cursor>,
    pub offset: usize,
    pub limit: usize,
}

/// Search work at the candidate boundary. SQLite pager misses for the
/// request are measured independently by `binding::Reader::take_work()`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Work {
    pub rows_read: usize,
    pub vectors_read: usize,
}

/// The row's identity addresses its mapped value in the source snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub cursor: Cursor,
    pub distance_label: TimedLabel,
}

/// The window label protects order and membership. Only the key and target
/// contribute to the label on an individual distance.
#[derive(Clone, Debug, PartialEq)]
pub struct Results {
    pub hits: Vec<Hit>,
    pub label: TimedLabel,
    pub work: Work,
    pub audit_required: bool,
}
