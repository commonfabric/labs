//! Transactional, part-qualified full-text indexes and viewer-scoped ranking.

mod fts5;
mod index;
mod query;
pub use index::FORMAT;
pub use query::Ranked;

use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_oplib::{search, text::Text};
use std::collections::{BTreeMap, BTreeSet};

use crate::{LabelClassId, binding};

/// Checks the actual normalized term bytes before an event can reach FTS5.
pub fn fits_index(text: &Text) -> bool {
    use commonfabric_core_oplib::{Fuel, tokenize};
    tokenize::tokenize(text, &mut Fuel::new(u64::MAX)).is_ok_and(|tokens| {
        tokens
            .iter()
            .all(|token| token.term.len() <= fts5::MAX_TERM_BYTES)
    })
}

/// The SQLite version used by the native text index.
pub fn sqlite_version() -> &'static str {
    rusqlite::version()
}

/// One call site's durable index ID and ordered field count.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Index {
    pub id: u32,
    pub fields: usize,
}

/// The identity of a source row. Relation numbers are scoped to the store.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct RowKey {
    pub relation: u32,
    pub id: Vec<u8>,
}

/// One row's output of the plan's composed predicate and field projection.
///
/// The caller supplies the exact prior projection on update or removal.
/// Equality keys use the store's canonical key encoding. The contribution
/// class includes existence, all searched fields and all predicate inputs.
pub struct Document<'a> {
    pub key: &'a RowKey,
    pub position: u64,
    pub existence: LabelClassId,
    pub contribution: LabelClassId,
    pub equality: &'a [u8],
    pub fields: &'a [Text],
}

/// A union input in collection order. The equality key binds its filter.
pub struct Source<'a> {
    pub index: Index,
    pub equality: &'a [u8],
}

/// Access computed by the plan's row-set and label policy.
///
/// The caller supplies current, resolved labels and selects Skip only where
/// the source schema and policy permit it. AuditRequired is host metadata.
pub struct Access<'a> {
    pub known_existence: &'a BTreeSet<LabelClassId>,
    pub readable: &'a BTreeMap<LabelClassId, TimedLabel>,
    pub dictionary: &'a mut LabelDictionary,
    pub mode: RowMode,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum RowMode {
    Strict,
    Skip,
}

/// Work measured at the posting and source-row boundaries.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Work {
    /// Readable, nonempty partitions whose statistics were counted.
    pub parts_read: usize,
    /// Query-term occurrences visited by the FTS5 auxiliary function.
    pub postings_read: usize,
    /// Distinct candidate rows returned from FTS5, summed over union inputs.
    pub candidates_read: usize,
    /// Matches sent to BM25 after intersection, pruning and entry selection.
    pub rows_scored: usize,
    /// Original source documents loaded for the final window's spans.
    pub documents_read: usize,
}

/// Stable continuation key in score, input order, and row identity order.
#[derive(Clone, Debug)]
pub struct Cursor {
    pub score: f64,
    pub source: usize,
    pub position: u64,
    pub row: RowKey,
}

pub struct Window<'a> {
    pub offset: usize,
    pub limit: usize,
    pub after: Option<&'a Cursor>,
}

pub struct Hit {
    pub cursor: Cursor,
    pub spans: Vec<search::Span>,
}

/// The statistics label applies to the order, every score and hit existence.
pub struct Results {
    pub hits: Vec<Hit>,
    pub label: TimedLabel,
    pub work: Work,
    /// A skip-mode request owes an audit before release, independently of
    /// whether any hidden row exists. Keep this value at the host boundary.
    pub audit_required: bool,
}

#[derive(Debug)]
pub enum SearchError {
    Store(binding::Error),
    Kernel(commonfabric_core_kernel::KernelFault),
    Operation(commonfabric_core_oplib::Fault),
    Withheld,
    NeedsRebuild,
}

impl From<rusqlite::Error> for SearchError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Store(error.into())
    }
}

impl From<binding::Error> for SearchError {
    fn from(error: binding::Error) -> Self {
        Self::Store(error)
    }
}

impl From<commonfabric_core_oplib::Fault> for SearchError {
    fn from(error: commonfabric_core_oplib::Fault) -> Self {
        Self::Operation(error)
    }
}

impl From<commonfabric_core_kernel::KernelFault> for SearchError {
    fn from(error: commonfabric_core_kernel::KernelFault) -> Self {
        Self::Kernel(error)
    }
}

impl Index {
    fn table(self) -> String {
        format!("search_{:08x}", self.id)
    }

    fn validate(self) -> binding::Result<()> {
        if (1..=2000).contains(&self.fields) {
            Ok(())
        } else {
            Err(binding::Error::Format("Invalid text search field count"))
        }
    }
}
