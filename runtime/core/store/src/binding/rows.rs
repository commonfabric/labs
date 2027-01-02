//! Reads class-led windows and stores rows with their visibility keys.

#![forbid(unsafe_code)]

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::{Arc, MutexGuard},
};

use rusqlite::{Params, Row as SqlRow, params, params_from_iter, types::Value as Sql};
use sha2::{Digest, Sha256};

use crate::{
    LabelClassId,
    schema::{
        Access, Column, Index, RelationKey, Schema, Value, index_id, index_name, key,
        packed::{Layout, Slot},
        physical_index,
    },
};

use super::{Catalog, Error, Result, Snapshot, Writer, connection::Database};

pub(crate) const BLOB_THRESHOLD: usize = 512;
const RANGE: usize = 512;
const PRESENT: u8 = 0;
const EXTERNAL: u8 = 1;
const EXTERNAL_PREFIX_LEN: usize = 1 + BLOB_THRESHOLD + 1;
const EXTERNAL_KEY_LEN: usize = EXTERNAL_PREFIX_LEN + 32;

/// Labels that apply to a row as a whole.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RowLabels {
    pub declared: LabelClassId,
    pub derived: LabelClassId,
    pub integrity: LabelClassId,
    pub existence: LabelClassId,
    pub link: LabelClassId,
}

/// Overrides for a reference's own label and integrity.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReferenceLabels {
    pub link: LabelClassId,
    pub supplier: LabelClassId,
    pub requirement: LabelClassId,
}

/// A materialized row keyed by permanent field IDs for the trusted executor.
/// A nested field with its own identifier occupies a separate slot from its root.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub id: [u8; 32],
    pub partition: u32,
    pub owner: [u8; 32],
    pub issuer: Option<[u8; 32]>,
    pub labels: RowLabels,
    pub expiry: Option<crate::TimestampSecs<i64>>,
    pub version: i64,
    pub occurrence: Option<Vec<u8>>,
    pub fields: BTreeMap<u32, Value>,
    pub field_labels: BTreeMap<u32, LabelClassId>,
    pub reference_labels: BTreeMap<u32, ReferenceLabels>,
    /// Decisions supplied by the kernel-facing writer, one class per index.
    pub visibility: BTreeMap<Index, LabelClassId>,
}

impl Row {
    /// Includes the owned payloads and space for the field and label maps.
    fn retained_bytes(&self) -> usize {
        // A nonempty tree holds at least one node, even for a single key.
        let slots = |len: usize| if len == 0 { 0 } else { 1024 + 128 * len };
        size_of::<Self>()
            + self.occurrence.as_ref().map_or(0, Vec::len)
            + slots(self.fields.len())
            + slots(self.field_labels.len())
            + slots(self.reference_labels.len())
            + slots(self.visibility.len())
            + self
                .fields
                .values()
                .map(Value::retained_bytes)
                .sum::<usize>()
    }

    /// Prepares the stored row for an event that writes it again. The row keeps
    /// its fields, with value and label, and the event then replaces those that
    /// it wrote (DATA-15). A row that it `created` keeps only the fields that
    /// `relation` lacks, which belong to a later plan.
    pub fn rewrite(&mut self, relation: &commonfabric_core_ir::plan::RelationDef, created: bool) {
        if !created {
            return;
        }
        let unknown = |id: &u32| {
            let id = commonfabric_core_ir::plan::FieldId(*id);
            !relation.fields.contains_key(&id)
        };
        self.fields.retain(|id, _| unknown(id));
        self.field_labels.retain(|id, _| unknown(id));
        self.reference_labels.retain(|id, _| unknown(id));
    }

    /// Whether the row has stored this field, also an `optional` one as absent.
    /// It has not if an update of the pattern added the field after the last
    /// write. A required field without a value has only a label (STORE-23).
    pub fn has_stored(&self, field: u32, optional: bool) -> bool {
        self.fields.contains_key(&field) || optional && self.field_labels.contains_key(&field)
    }

    /// STORE-73 includes only existence and the fields that decide this key.
    /// The caller resolves class IDs in the dictionary of the current write.
    pub fn index_label<'a>(
        &self,
        relation: &commonfabric_core_ir::plan::RelationDef,
        index: Index,
        resolve: impl Fn(u32) -> Option<&'a commonfabric_core_kernel::FactoredLabel>,
    ) -> Option<commonfabric_core_kernel::FactoredLabel> {
        use commonfabric_core_ir::plan::{IndexDef, OrderColumn, RelationSource, SearchIndexId};
        let keys = match index {
            Index::Owner => vec![],
            Index::Inverse(id) => vec![id],
            Index::Declared(id) => match relation.indexes.get(&SearchIndexId(id))? {
                IndexDef::Owner => vec![],
                IndexDef::Inverse { reference } => vec![reference.0],
                IndexDef::Ordered { keys } => keys
                    .iter()
                    .filter_map(|key| match (&key.column, &relation.source) {
                        (OrderColumn::Field { field }, _) => Some(field.0),
                        (OrderColumn::InputOrder, RelationSource::Occurrences { order, .. }) => {
                            Some(order.0)
                        }
                        _ => None,
                    })
                    .collect(),
                _ => return None,
            },
        };
        self.key_label(keys, resolve)
    }

    /// Joins the labels of the columns `keys`, by which an index orders this row.
    pub(crate) fn key_label<'a>(
        &self,
        keys: impl IntoIterator<Item = u32>,
        resolve: impl Fn(u32) -> Option<&'a commonfabric_core_kernel::FactoredLabel>,
    ) -> Option<commonfabric_core_kernel::FactoredLabel> {
        let mut label = resolve(self.labels.existence)?.clone();
        for id in keys {
            let field = self
                .field_labels
                .get(&id)
                .copied()
                .unwrap_or(self.labels.derived);
            label = label.join(resolve(field)?);
            if matches!(self.fields.get(&id), Some(Value::Ref(_)))
                || self.reference_labels.contains_key(&id)
            {
                let link = self
                    .reference_labels
                    .get(&id)
                    .map_or(self.labels.link, |r| r.link);
                label = label.join(resolve(link)?);
            }
        }
        Some(label)
    }
}

/// A bounded seek over a single visibility class approved by the kernel.
pub struct Window<'a> {
    pub index: Index,
    pub class: LabelClassId,
    /// Equality predicates over consecutive leading index keys. `None` matches absence.
    pub prefix: &'a [Option<Value>],
    pub reverse: bool,
    pub limit: u32,
}

/// A directory collection is identified by its full owner and partition.
/// The partition alone can be shared by distinct principals.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RowScope {
    pub owner: [u8; 32],
    pub partition: u32,
}

impl RowScope {
    pub fn space(owner: [u8; 32]) -> Self {
        Self {
            owner,
            partition: 0,
        }
    }

    fn values(self) -> [Sql; 2] {
        [blob(&self.owner), integer(self.partition)]
    }
}

/// Readers of one store can share physical results within a stable writer
/// epoch. Keep one count, one index page, up to 256 stored rows
/// and two single classes at most.
#[derive(Default)]
pub(super) struct CollectionReads {
    epoch: u64,
    length: Option<(RelationKey, RowScope, usize)>,
    page: Option<CollectionPage>,
    decoded: DecodedRows,
    admission: Option<(CollectionSource, u32)>,
    visibility: Option<(CollectionSource, Index, i64, u32)>,
}

/// Keep complete owner scans separate from individual window rows. Only
/// a complete scan can supply a shared image. Both draw on one store budget.
#[derive(Default)]
struct DecodedRows {
    scans: Vec<(CollectionSource, Arc<[Row]>)>,
    window: Vec<(CollectionSource, Arc<Row>)>,
    count: usize,
    bytes: usize,
}

impl DecodedRows {
    const LIMIT: usize = 256;
    const BYTES: usize = 1024 * 1024;

    fn reserve(&mut self, count: usize, bytes: usize) {
        if self.count + count > Self::LIMIT || self.bytes + bytes > Self::BYTES {
            *self = Self::default();
        }
        self.count += count;
        self.bytes += bytes;
    }
}

/// Class numbers and stored rows belong to one reader snapshot. Each viewer
/// decides which classes it admits.
#[derive(Clone, Copy, PartialEq)]
struct CollectionSource {
    relation: RelationKey,
    scope: RowScope,
    reader: (u64, i64),
}

impl Database {
    /// A parked snapshot may have only part-zero indexes or lack an index
    /// entirely. SQLite can choose a scan for the same predicates and order.
    pub(super) fn projection_source(&self, table: &str, index: impl std::fmt::Display) -> String {
        if self.partial_projections {
            table.to_owned()
        } else {
            format!("{table} INDEXED BY {index}")
        }
    }
}

impl Snapshot<'_> {
    fn collection_source(
        &self,
        relation: RelationKey,
        owner: RowScope,
    ) -> Option<CollectionSource> {
        Some(CollectionSource {
            relation,
            scope: owner,
            reader: self.reader_version()?,
        })
    }

    fn collection_reads(&self) -> Option<MutexGuard<'_, CollectionReads>> {
        let (shared, _, _) = self.combined?;
        let mut reads = shared.collections.lock().expect("collection reads");
        // A pinned reader can outlive a commit. Check after taking the lock
        // so an old snapshot cannot replace a newer result.
        let epoch = self.stable_epoch()?;
        if reads.epoch != epoch {
            *reads = CollectionReads {
                epoch,
                ..Default::default()
            };
        }
        Some(reads)
    }
}

#[derive(PartialEq)]
struct PageKey {
    relation: RelationKey,
    scope: RowScope,
    index: Index,
    class: LabelClassId,
    reverse: bool,
    limit: u32,
}

struct CollectionPage {
    key: PageKey,
    ids: Vec<([u8; 32], u32)>,
}

/// Input for a second representation of a relation. Headers precede all
/// decoded batches so references can resolve across batches. Each row
/// belongs to one batch and batches may arrive out of order.
pub enum ScanBatch<'a> {
    Headers(&'a mut dyn Iterator<Item = ScanHeader>),
    Rows(&'a [Row]),
}

/// Row identity, partition, and owner, before decoding field values.
pub type ScanHeader = ([u8; 32], u32, [u8; 32]);

#[derive(Clone, Copy)]
pub(super) enum Observer<'a> {
    Inline(&'a dyn Fn(ScanBatch<'_>)),
    Parallel(&'a (dyn Fn(ScanBatch<'_>) + Sync)),
}

impl super::Reader {
    /// Builds an image and exposes the scan to a concurrent consumer.
    /// The cache can reuse decoded payloads for rows the caller will read again.
    /// Observations are provisional until the load and installation succeed.
    pub fn load_relation(
        &mut self,
        arena: &crate::image::MemoryAccounting,
        relation: RelationKey,
        columns: &crate::image::RelationColumnSpec,
        cache_blobs: impl Fn(&crate::image::Row) -> bool,
        observe: impl Fn(ScanBatch<'_>) + Sync,
    ) -> Result<(
        crate::image::Positions,
        std::sync::Arc<crate::image::RelationImage>,
    )> {
        self.read(|s| {
            let snapshot = Snapshot {
                db: s.db,
                catalog: s.catalog,
                combined: s.combined,
                observe: Some(Observer::Parallel(&observe)),
            };
            arena.load_relation_from_snapshot(&snapshot, relation, columns, &cache_blobs)
        })
    }
}

/// The entry numbers (SEARCH-46) of a relation's rows that a build has yet to
/// read: those after `after`, up to `last`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextNumbers {
    pub after: i64,
    pub last: i64,
    /// Whether one batch can hold all numbers of the relation.
    pub few: bool,
}

impl Snapshot<'_> {
    /// The generation and the number of the last batch in the log.
    pub fn log_head(&self) -> Result<(u64, u64)> {
        Ok((
            crate::log::meta(self.db, "generation")?,
            crate::log::meta(self.db, "batch")?,
        ))
    }

    /// Stops after one decoder range when deciding whether to share a scan.
    pub fn multiple_ranges(&self, relation: RelationKey) -> Result<bool> {
        self.longer_than(relation, RANGE)
    }

    /// Whether a collection holds more than `rows` rows. It counts no further.
    pub fn longer_than(&self, relation: RelationKey, rows: usize) -> Result<bool> {
        let table = self.catalog.schema(relation)?.table(relation);
        Ok(!self
            .db
            .query(
                &format!("SELECT 1 FROM {table} LIMIT 1 OFFSET {rows}"),
                [],
                |_| Ok(()),
            )?
            .is_empty())
    }

    /// Hydrates on the caller's snapshot without parallel reader or decoder tasks.
    /// The cache can reuse decoded payloads for rows the caller will read again.
    pub fn load_inline(
        &self,
        arena: &crate::image::MemoryAccounting,
        relation: RelationKey,
        columns: &crate::image::RelationColumnSpec,
        cache_blobs: impl Fn(&crate::image::Row) -> bool,
        observe: impl FnMut(ScanBatch<'_>),
    ) -> Result<(crate::image::Positions, Arc<crate::image::RelationImage>)> {
        let observe = std::cell::RefCell::new(observe);
        let snapshot = Snapshot {
            observe: Some(Observer::Inline(&|batch| observe.borrow_mut()(batch))),
            ..*self
        };
        arena.load_relation_from_snapshot(&snapshot, relation, columns, &cache_blobs)
    }

    /// Returns one row by primary identifier if present.
    pub fn get(&self, relation: RelationKey, id: &[u8; 32]) -> Result<Option<Row>> {
        let schema = self.catalog.schema(relation)?;
        let table = schema.table(relation);
        previous_row(self.db, &table, id, schema)?
            .map(|raw| raw.decode(self.db, self.catalog, &table, schema))
            .transpose()
    }

    /// Reuse the physical row only after the window seek selected its ID.
    /// A page still checks visibility and resolves references for each viewer.
    pub fn page_row(&self, relation: RelationKey, id: &[u8; 32]) -> Result<Option<Row>> {
        let selected = self.collection_reads().and_then(|reads| {
            let page = reads.page.as_ref()?;
            if page.key.relation != relation || !page.ids.iter().any(|(row, _)| row == id) {
                return None;
            }
            let source = self.collection_source(relation, page.key.scope)?;
            let found = reads
                .decoded
                .window
                .iter()
                .find(|(key, row)| *key == source && &row.id == id)
                .map(|(_, row)| row.clone());
            Some((source, found))
        });
        let Some((source, previous)) = selected else {
            return self.get(relation, id);
        };
        super::unwanted::check()?;
        if let Some(row) = previous {
            return Ok(Some((*row).clone()));
        }
        let row = self.get(relation, id)?;
        if let Some(row) = &row
            && row.owner == source.scope.owner
            && row.partition == source.scope.partition
            && let bytes = row.retained_bytes()
            && bytes <= DecodedRows::BYTES
            && let Some(mut reads) = self.collection_reads()
        {
            reads.decoded.reserve(1, bytes);
            reads.decoded.window.push((source, Arc::new(row.clone())));
        }
        Ok(row)
    }

    /// Whether a row from the history still has the form of its table. A table
    /// can change the type of a field while it is empty.
    pub(crate) fn accepts_row(&self, relation: RelationKey, row: &Row) -> Result<bool> {
        let schema = self.catalog.schema(relation)?;
        let mut fields = std::borrow::Cow::Borrowed(&row.fields);
        let fits = schema.normalize_values(&mut fields, &row.field_labels);
        Ok(fits.is_ok())
    }

    /// Checks whether a new text site can start with no postings.
    pub fn relation_is_empty(&self, relation: RelationKey) -> Result<bool> {
        let table = self.catalog.schema(relation)?.table(relation);
        Ok(self
            .db
            .query(&format!("SELECT 1 FROM {table} LIMIT 1"), [], |_| Ok(()))?
            .is_empty())
    }

    /// The entry numbers (SEARCH-46) of a relation's rows.
    pub fn text_numbering(&self, relation: RelationKey) -> Result<Option<TextNumbers>> {
        let range = self.db.query(
            "SELECT min(n), max(n), count(*) FROM search_rows WHERE relation = ?",
            [relation.relation.0],
            |raw| {
                let range = raw.get::<_, Option<i64>>(0)?.zip(raw.get(1)?);
                Ok((range, raw.get::<_, i64>(2)?))
            },
        )?;
        let (range, count) = range.into_iter().next().unwrap_or_default();
        Ok(range.map(|(first, last)| TextNumbers {
            after: first - 1,
            last,
            few: count <= Self::NUMBERS,
        }))
    }

    /// How many entry numbers a batch reads.
    const NUMBERS: i64 = 1024;

    /// Reads a bounded batch of the rows with these entry numbers, in the order of
    /// the numbers, with the last number that it looked at. Returns `None` if no
    /// number is left. An index appends entries in this order, which can
    /// differ from identifier order.
    pub fn text_backfill(
        &self,
        relation: RelationKey,
        numbers: TextNumbers,
    ) -> Result<Option<(i64, Vec<Row>)>> {
        let schema = self.catalog.schema(relation)?;
        let table = schema.table(relation);
        // The numbers of all relations are one sequence. A long list reads those
        // between its first and its last one and passes over the others. The few
        // numbers of a short list can lie far apart, so it looks up its own.
        // Vector indexes share this sequence and can use shorter keys. Count
        // every number toward the bound, but only look up possible row IDs.
        let sql = if numbers.few {
            "SELECT n, CASE WHEN length(id) = 32 THEN id END FROM search_rows
             WHERE relation = ?1 AND +n > ?2 AND +n <= ?3 ORDER BY +n LIMIT ?4"
        } else {
            "SELECT n, CASE WHEN relation = ?1 AND length(id) = 32 THEN id END
             FROM search_rows WHERE n > ?2 AND n <= ?3 ORDER BY n LIMIT ?4"
        };
        let numbers = self.db.query(
            sql,
            params![
                relation.relation.0,
                numbers.after,
                numbers.last,
                Self::NUMBERS
            ],
            |raw| Ok((raw.get::<_, i64>(0)?, raw.get::<_, Option<[u8; 32]>>(1)?)),
        )?;
        let Some(&(mut through, ..)) = numbers.last() else {
            return Ok(None);
        };
        let sql = format!(
            "SELECT {} FROM {table} WHERE id = ?",
            schema.value_columns().join(", ")
        );
        let mut rows = Vec::new();
        let mut bytes = 0;
        for (number, id) in numbers {
            let Some(id) = id else { continue };
            self.db.scan(&sql, [id], |raw| {
                let row = read_row(raw, schema)?.decode(self.db, self.catalog, &table, schema)?;
                bytes += row.fields.values().map(Value::decoded_bytes).sum::<usize>();
                rows.push(row);
                Ok(true)
            })?;
            // Finish the crossing row so even one oversized document advances the cursor.
            if bytes >= 8 * 1024 * 1024 {
                through = number;
                break;
            }
        }
        Ok(Some((through, rows)))
    }

    /// Seeks a live prefix of a fixed-width index without reading row payloads.
    pub fn window_ids(
        &self,
        relation: RelationKey,
        window: Window<'_>,
        now: i64,
    ) -> Result<Vec<([u8; 32], u32)>> {
        self.scoped_window_ids(relation, window, now, None)
    }

    /// Restrict the prefix to one instance's live rows before LIMIT.
    pub fn scoped_window_ids(
        &self,
        relation: RelationKey,
        window: Window<'_>,
        now: i64,
        owner: Option<RowScope>,
    ) -> Result<Vec<([u8; 32], u32)>> {
        let schema = self.catalog.schema(relation)?;
        let Some((query, access)) = window_seek(self.db, relation, schema, &window, owner)? else {
            return Ok(vec![]);
        };
        if access.keys.iter().any(|&(column,_)| matches!(column, Column::Field(id) if schema.fields[&id].kind.external_column())) {
            return Err(Error::Format("External order keys require a full window seek"));
        }
        // Most scoped indexes omit expiry. An empty range on this same
        // snapshot lets SQLite answer from the index without fetching each
        // payload. Any expired row keeps the predicate ahead of LIMIT.
        let mut page = None;
        let query = if let Some(owner) = owner {
            let table = schema.table(relation);
            let source = self
                .db
                .projection_source(&table, format_args!("{table}_scoped_exp"));
            let probe = format!(
                "SELECT 1 FROM {source}
                 WHERE expiry IS NOT NULL AND expiry < ? AND owner=? AND part=? LIMIT 1"
            );
            if self
                .db
                .query(&probe, params![now, owner.owner, owner.partition], |_| {
                    Ok(())
                })?
                .is_empty()
            {
                // No row has expired, so the IDs are independent of the
                // reader's time. Keep one unfiltered per-space page.
                if owner.partition == 0
                    && window.prefix.is_empty()
                    && window.limit <= 64
                    && let Some(reads) = self.collection_reads()
                {
                    super::unwanted::check()?;
                    let key = PageKey {
                        relation,
                        scope: owner,
                        index: window.index,
                        class: window.class,
                        reverse: window.reverse,
                        limit: window.limit,
                    };
                    if let Some(saved) = &reads.page
                        && saved.key == key
                    {
                        return Ok(saved.ids.clone());
                    }
                    page = Some((reads, key));
                }
                query
            } else {
                query.live(now)
            }
        } else {
            query.live(now)
        };
        let order = schema.order(access, window.reverse, window.prefix.len());
        let ids = self.db.query(
            &query.select("id, part", &order),
            query.params(window.limit as usize),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if let Some((mut reads, key)) = page {
            reads.page = Some(CollectionPage {
                key,
                ids: ids.clone(),
            });
        }
        Ok(ids)
    }

    /// Loads every row in an installed relation inside the snapshot.
    pub fn scan_relation(&self, relation: RelationKey) -> Result<Vec<Row>> {
        let mut rows = Vec::new();
        self.scan_batches(relation, |batch| {
            rows.extend(batch);
            Ok(())
        })?;
        Ok(rows)
    }

    /// Delivers decoded ranges in identifier order while keeping all blob
    /// lookups on the snapshot's connection. A failed scan invalidates all
    /// provisional ranges, including those already observed by the caller.
    pub(crate) fn scan_batches(
        &self,
        relation: RelationKey,
        consume: impl FnMut(Vec<Row>) -> Result<()>,
    ) -> Result<()> {
        self.scan_selected(relation, None, consume)
    }

    /// Admission normally includes every distinct derived label. Hydration
    /// includes it only when a field uses it. If the headers cannot prove
    /// that a field uses it, let the materializer inspect the payload.
    pub fn uses_derived_labels(&self, relation: RelationKey, owner: RowScope) -> Result<bool> {
        let schema = self.catalog.schema(relation)?;
        let table = schema.table(relation);
        // An owner seek can fetch every payload to compare the two labels.
        // The partial index contains only rows where they differ.
        let source = self
            .db
            .projection_source(&table, format_args!("{table}_admit_deriv"));
        let mut sql = format!(
            "SELECT 1 FROM {source}
            WHERE owner=? AND part=? AND deriv<>exist"
        );
        // A subset of the required columns is sufficient to establish use.
        for (&id, _) in schema
            .fields
            .iter()
            .filter(|(_, f)| f.requires_top_level_value())
            .take(32)
        {
            sql.push_str(&format!(" AND l_{id} IS NOT NULL AND l_{id}<>deriv"));
        }
        sql.push_str(" LIMIT 1");
        Ok(self
            .db
            .query(&sql, params![owner.owner, owner.partition], |_| Ok(()))?
            .is_empty())
    }

    /// Every reference must resolve in the selected target collection, even
    /// on rows skipped by an inverse seek. Time-dependent targets require
    /// the ordinary materializer, which also checks expired headers.
    pub fn collection_references(
        &self,
        source: RelationKey,
        owner: RowScope,
        field: u32,
        target: RelationKey,
        supplier: RowScope,
    ) -> Result<bool> {
        let schema = self.catalog.schema(source)?;
        if !schema
            .fields
            .get(&field)
            .is_some_and(|f| f.column && f.reference)
        {
            return Ok(false);
        }
        let rows = schema.table(source);
        let targets = self.catalog.schema(target)?.table(target);
        let inverse = index_name(Index::Inverse(field));
        if !schema.indexes.contains_key(&inverse) {
            return Ok(false);
        }
        let source = self
            .db
            .projection_source(&targets, format_args!("{targets}_scoped_exp"));
        let expiry = format!(
            "SELECT 1 FROM {source}
             WHERE expiry IS NOT NULL AND owner=? AND part=? LIMIT 1"
        );
        if !self
            .db
            .query(&expiry, params![supplier.owner, supplier.partition], |_| {
                Ok(())
            })?
            .is_empty()
        {
            return Ok(false);
        }
        // Both indexes contain the row ID. Read the supplied IDs once instead
        // of fetching a target payload for every source reference.
        let index = physical_index(&rows, &inverse, true);
        let from_rows = self
            .db
            .projection_source(&rows, format_args!("{index}_scoped"));
        let from_targets = self
            .db
            .projection_source(&targets, format_args!("{targets}_admit_exist"));
        let sql = format!(
            "SELECT 1 FROM {from_rows}
             WHERE owner=? AND part=? AND (f_{field} IS NULL OR f_{field} NOT IN (
                 SELECT id FROM {from_targets}
                 WHERE owner=? AND part=?))
             LIMIT 1"
        );
        Ok(self
            .db
            .query(
                &sql,
                params![
                    owner.owner,
                    owner.partition,
                    supplier.owner,
                    supplier.partition
                ],
                |_| Ok(()),
            )?
            .is_empty())
    }

    /// An upper bound on the number of live rows for omitted scan work.
    pub fn collection_len(&self, relation: RelationKey, owner: RowScope) -> Result<usize> {
        let mut reads = self.collection_reads();
        if let Some((key, instance, count)) = reads.as_ref().and_then(|r| r.length)
            && key == relation
            && instance == owner
        {
            super::unwanted::check()?;
            return Ok(count);
        }
        let table = self.catalog.schema(relation)?.table(relation);
        let source = self
            .db
            .projection_source(&table, format_args!("{table}_admit_exist"));
        let sql = format!("SELECT count(*) FROM {source} WHERE owner=? AND part=?");
        let count = self
            .db
            .query(&sql, params![owner.owner, owner.partition], |r| r.get(0))?[0];
        if let Some(reads) = &mut reads {
            reads.length = Some((relation, owner, count));
        }
        Ok(count)
    }

    /// Register visible targets before decoding any reference fields.
    pub fn collection_ids(&self, relation: RelationKey, owner: RowScope) -> Result<Vec<[u8; 32]>> {
        let table = self.catalog.schema(relation)?.table(relation);
        let sql = format!("SELECT id FROM {table} WHERE owner=? AND part=?");
        self.db
            .query(&sql, params![owner.owner, owner.partition], |r| r.get(0))
    }

    /// Reads the stored rows of a directory collection in identifier order.
    /// Each projection applies its own bindings, expiry and label checks.
    pub fn scan_collection(
        &self,
        relation: RelationKey,
        owner: RowScope,
        mut consume: impl FnMut(Vec<Row>) -> Result<()>,
    ) -> Result<()> {
        let Some(source) = self.collection_source(relation, owner) else {
            return self.scan_selected(relation, Some(owner), consume);
        };
        let previous = self.collection_reads().and_then(|reads| {
            reads
                .decoded
                .scans
                .iter()
                .find(|(key, _)| *key == source)
                .map(|(_, rows)| rows.clone())
        });
        if let Some(rows) = previous {
            super::unwanted::check()?;
            return consume(rows.to_vec());
        }

        // A retained collection fits in one decoder range. Publish it only
        // after every range and the consumer have succeeded.
        let mut kept: Option<(Arc<[Row]>, usize)> = None;
        let mut seen = 0;
        self.scan_selected(relation, Some(owner), |batch| {
            seen += batch.len();
            if seen == batch.len() && seen <= DecodedRows::LIMIT {
                let bytes = batch.iter().map(Row::retained_bytes).sum::<usize>();
                if bytes <= DecodedRows::BYTES {
                    kept = Some((Arc::from(batch.as_slice()), bytes));
                }
            } else {
                kept = None;
            }
            consume(batch)
        })?;
        if let Some((rows, bytes)) = kept
            && let Some(mut reads) = self.collection_reads()
        {
            reads.decoded.reserve(rows.len(), bytes);
            reads.decoded.scans.push((source, rows));
        }
        Ok(())
    }

    /// A scan of one owner covers the table only when its row count equals
    /// the table count from this snapshot. Deliver the same headers and
    /// stored values to the image builder and its observer.
    pub(crate) fn scan_image(
        &self,
        relation: RelationKey,
        count: usize,
        mut consume: impl FnMut(Vec<Row>) -> Result<()>,
    ) -> Result<()> {
        let Some(Observer::Inline(visit)) = self.observe else {
            return self.scan_batches(relation, consume);
        };
        let rows = self.collection_reads().and_then(|reads| {
            let reader = self.reader_version()?;
            reads
                .decoded
                .scans
                .iter()
                .find(|(key, rows)| {
                    key.relation == relation && key.reader == reader && rows.len() == count
                })
                .map(|(_, rows)| rows.clone())
        });
        let Some(rows) = rows else {
            return self.scan_batches(relation, consume);
        };
        super::unwanted::check()?;
        visit(ScanBatch::Headers(
            &mut rows.iter().map(|r| (r.id, r.partition, r.owner)),
        ));
        visit(ScanBatch::Rows(&rows));
        super::unwanted::check()?;
        consume(rows.to_vec())
    }

    /// Delivers complete batches, optionally scoped to one collection.
    /// An error invalidates all prior batches.
    pub fn scan_selected(
        &self,
        relation: RelationKey,
        owner: Option<RowScope>,
        mut consume: impl FnMut(Vec<Row>) -> Result<()>,
    ) -> Result<()> {
        let schema = self.catalog.schema(relation)?;
        let table = schema.table(relation);
        let selection = if owner.is_some() {
            " WHERE owner=? AND part=?"
        } else {
            ""
        };
        let select = format!(
            "SELECT {} FROM {table}{selection} ORDER BY id",
            schema.value_columns().join(", ")
        );

        let mut deliver = |rows| {
            super::unwanted::check()?;
            consume(rows)
        };
        let mut ranges = Vec::<Vec<RawRow>>::new();
        self.db.scan(
            &select,
            params_from_iter(owner.into_iter().flat_map(RowScope::values)),
            |raw| {
                if ranges.last().is_none_or(|rows| rows.len() == RANGE) {
                    ranges.push(Vec::new());
                }
                ranges.last_mut().unwrap().push(read_row(raw, schema)?);
                Ok(true)
            },
        )?;
        let (inline, parallel) = match self.observe {
            Some(Observer::Inline(visit)) => (Some(visit), None),
            Some(Observer::Parallel(visit)) => (None, Some(visit)),
            None => (None, None),
        };
        if let Some(visit) = inline.or(parallel.map(|visit| visit as &dyn Fn(ScanBatch<'_>))) {
            visit(ScanBatch::Headers(
                &mut ranges
                    .iter()
                    .flatten()
                    .map(|r| (r.row.id, r.row.partition, r.row.owner)),
            ));
        }
        let catalog = self.catalog;
        let table = table.as_str();
        // Only blobs needed again must survive a range. Keep a single
        // seek per distinct hash without pinning all payloads until EOF.
        let mut last = HashMap::new();
        let mut addresses = Vec::with_capacity(ranges.len());
        for (i, part) in ranges.iter().enumerate() {
            super::unwanted::check()?;
            let mut keys = Vec::new();
            for row in part {
                row.visit_blobs(catalog, table, schema, |hash| keys.push(hash))?;
            }
            keys.sort_unstable();
            keys.dedup();
            last.extend(keys.iter().map(|&hash| (hash, i)));
            addresses.push(keys);
        }
        let mut fetched = HashMap::new();
        let count = ranges.len();
        let mut attempts = vec![0; count];
        let width = if count <= 1 || inline.is_some() {
            1
        } else {
            std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
        };
        let result = std::thread::scope(|scope| -> Result<()> {
            let mut tasks = VecDeque::<std::thread::ScopedJoinHandle<'_, Result<Vec<Row>>>>::new();
            for (i, ((part, keys), attempted)) in ranges
                .into_iter()
                .zip(addresses)
                .zip(&mut attempts)
                .enumerate()
            {
                if tasks.len() == width {
                    deliver(
                        tasks
                            .pop_front()
                            .unwrap()
                            .join()
                            .map_err(|_| Error::Format("Row decoder failed"))??,
                    )?;
                }
                // Rows without external values are decoded without a statement.
                super::unwanted::check()?;
                let values = BlobCache::fetch(self.db, keys, &mut fetched)?;
                for (hash, _) in &values {
                    if last[hash] == i {
                        fetched.remove(hash);
                    }
                }
                let decode = move || -> Result<Vec<Row>> {
                    let mut blobs = BlobCache::verify(values);
                    let decoded = part
                        .into_iter()
                        .map(|row| {
                            super::unwanted::check()?;
                            *attempted += 1;
                            row.decode_with_blobs(None, catalog, table, schema, &mut blobs)
                        })
                        .collect::<Result<Vec<_>>>()?;
                    super::unwanted::check()?;
                    if let Some(visit) = parallel {
                        visit(ScanBatch::Rows(&decoded));
                    }
                    Ok(decoded)
                };
                if width == 1 {
                    let decoded = decode()?;
                    if let Some(visit) = inline {
                        visit(ScanBatch::Rows(&decoded));
                    }
                    deliver(decoded)?;
                    continue;
                }
                if i + 1 == count {
                    let last = decode();
                    for task in tasks {
                        deliver(
                            task.join()
                                .map_err(|_| Error::Format("Row decoder failed"))??,
                        )?;
                    }
                    deliver(last?)?;
                    break;
                }
                let asked = super::unwanted::asked();
                tasks.push_back(
                    std::thread::Builder::new()
                        .spawn_scoped(scope, move || asked.during(decode))?,
                );
            }
            Ok(())
        });
        let rows_decoded = attempts.into_iter().sum();
        self.db.include_work(super::Work {
            rows_decoded,
            hydration_rows: if self.observe.is_some() {
                rows_decoded
            } else {
                0
            },
            ..Default::default()
        });
        result
    }

    /// Returns up to the requested number of rows in one class and key range.
    pub fn window(&self, relation: RelationKey, window: Window<'_>) -> Result<Vec<Row>> {
        self.scoped_window(relation, window, None)
    }

    /// Restricts the ordered range before LIMIT and decoding. A projection
    /// keeps a row through its expiry second, as client materialization does.
    pub fn scoped_window(
        &self,
        relation: RelationKey,
        window: Window<'_>,
        scope: Option<(RowScope, i64)>,
    ) -> Result<Vec<Row>> {
        let schema = self.catalog.schema(relation)?;
        let Some((query, access)) = window_query(self.db, relation, schema, &window, scope)? else {
            return Ok(Vec::new());
        };
        if window.limit == 0 {
            return Ok(Vec::new());
        }
        let mut read = WindowRead {
            db: self.db,
            schema,
            access,
            reverse: window.reverse,
            limit: window.limit as usize,
            columns: schema.value_columns().join(", "),
            blobs: BlobCache::default(),
            rows: Vec::new(),
        };
        read.seek(&query, window.prefix.len())?;
        let table = schema.table(relation);
        read.rows
            .into_iter()
            .map(|raw| {
                raw.decode_with_blobs(Some(self.db), self.catalog, &table, schema, &mut read.blobs)
            })
            .collect()
    }
}

#[derive(Clone)]
struct Seek {
    source: String,
    filters: String,
    parameters: Vec<Sql>,
}

impl Seek {
    fn live(self, now: i64) -> Self {
        self.constrain("(expiry IS NULL OR expiry >= ?)", [integer(now)])
    }

    fn constrain(mut self, filter: &str, parameters: impl IntoIterator<Item = Sql>) -> Self {
        self.filters.push_str(" AND ");
        self.filters.push_str(filter);
        self.parameters.extend(parameters);
        self
    }

    fn select(&self, columns: &str, order: &str) -> String {
        let order = if order.is_empty() {
            String::new()
        } else {
            format!(" ORDER BY {order}")
        };
        format!(
            "SELECT {columns} FROM {} WHERE {}{order} LIMIT ?",
            self.source, self.filters
        )
    }

    fn params(&self, limit: usize) -> impl Params + '_ {
        params_from_iter(
            self.parameters
                .iter()
                .cloned()
                .chain([integer(limit as i64)]),
        )
    }
}

/// Directory reads fix the owner and partition. The reverse index also
/// lets class discovery jump to the next class within this owner, even
/// when the owner has no rows and siblings have many distinct classes.
pub(super) fn projection_indexes(relation: RelationKey, schema: &Schema) -> Vec<String> {
    projection_upgrade(relation, schema, &BTreeMap::new())
        .into_iter()
        .map(|(ddl, _)| ddl)
        .collect()
}

// Old partial indexes share names with their replacements. Drop each one
// in the transaction that rebuilds it, preserving any covering payload.
pub(super) fn projection_upgrade(
    relation: RelationKey,
    schema: &Schema,
    old: &BTreeMap<String, bool>,
) -> Vec<(String, Option<String>)> {
    let table = schema.table(relation);
    let mut indexes = vec![(Schema::scoped_expiry_index(&table), None)];
    let mut add = |name: String, columns: String, cover: Option<String>| {
        let drop = if old.contains_key(&name) {
            format!("DROP INDEX {name}; ")
        } else {
            String::new()
        };
        let ddl =
            |keys: String| format!("{drop}CREATE INDEX IF NOT EXISTS {name} ON {table} {keys}");
        indexes.push(match cover {
            Some(cover) => (ddl(cover), Some(ddl(columns))),
            None => (ddl(columns), None),
        });
    };
    for (column, predicate) in schema.projection_labels(|_| true) {
        let condition = predicate.map(|p| format!(" WHERE {p}")).unwrap_or_default();
        add(
            format!("{table}_admit_{column}"),
            format!("(owner, part, {column}){condition}"),
            None,
        );
    }
    for (name, access) in &schema.indexes {
        let by_owner = access.keys == [(Column::Owner, false)];
        for reverse in [false, true] {
            let physical = physical_index(&table, name, reverse);
            let prefix = if reverse {
                format!("owner, part, v_{name}")
            } else {
                format!("v_{name}, owner, part")
            };
            let order = schema.order(access, reverse, usize::from(by_owner));
            let physical = format!("{physical}_scoped");
            let cover = (old.get(&physical) == Some(&true)).then(|| {
                format!(
                    "({prefix}, {order}, {})",
                    window_payload(schema, access, name, true)
                )
            });
            add(physical, format!("({prefix}, {order})"), cover);
        }
    }
    indexes
}

fn window_payload(schema: &Schema, access: &Access, name: &str, scoped: bool) -> String {
    let visibility = format!("v_{name}");
    let mut payload = schema.value_columns();
    payload.retain(|column| {
        column != "id"
            && (!scoped || (column != "owner" && column != "part"))
            && column != &visibility
            && !access
                .keys
                .iter()
                .any(|&(key, _)| schema.column(key).1 == *column)
    });
    payload.join(", ")
}

/// Global windows need key order across owners. Directory windows fix
/// both the visibility class and owner before the first order component.
pub(super) fn cover_windows(
    db: &Database,
    plan: &commonfabric_core_ir::plan::ExecutablePlan,
    relation: RelationKey,
    schema: &Schema,
) -> Result<()> {
    for ddl in projection_indexes(relation, schema) {
        db.batch(&ddl)?;
    }
    for (physical, ddl) in uncovered_windows(db, plan, relation, schema)? {
        db.batch(&format!("DROP INDEX {physical}; {ddl}"))?;
    }
    Ok(())
}

/// The names and definitions of the window indexes that `cover_windows`
/// would build again.
pub(super) fn uncovered_windows(
    db: &Database,
    plan: &commonfabric_core_ir::plan::ExecutablePlan,
    relation: RelationKey,
    schema: &Schema,
) -> Result<Vec<(String, String)>> {
    use commonfabric_core_ir::plan::{IndexDef, Operator};
    let table = schema.table(relation);
    let mut uncovered = Vec::new();
    for (&id, definition) in &plan.relations[&relation.relation].indexes {
        let IndexDef::Ordered { keys } = definition else {
            continue;
        };
        if !plan.queries.values().any(|query| {
            query.nodes.iter().any(|node| {
                let Operator::Window { from, spec } = &node.operator else {
                    return false;
                };
                let input = query.nodes.get(from.node.0 as usize);
                spec.order == *keys
                    && matches!(
                        input.map(|n| &n.operator),
                        Some(Operator::Scan { relation: source }) if *source == relation.relation
                    )
            })
        }) {
            continue;
        }
        let name = index_name(Index::Declared(id.0));
        let base = physical_index(&table, &name, false);
        let access = &schema.indexes[&name];
        let order = schema.order(access, false, 0);
        for scoped in [false, true] {
            let physical = if scoped {
                format!("{base}_scoped")
            } else {
                base.clone()
            };
            let payload = window_payload(schema, access, &name, scoped);
            let ddl = if scoped {
                format!(
                    "CREATE INDEX {physical} ON {table} (v_{name}, owner, part, {order}, {})",
                    payload
                )
            } else {
                format!(
                    "CREATE INDEX {physical} ON {table} (v_{name}, {order}, {})",
                    payload
                )
            };
            let current = db.query(
                "SELECT sql FROM sqlite_schema WHERE type='index' AND name=?",
                [&physical],
                |row| row.get::<_, String>(0),
            )?;
            if current.first() != Some(&ddl) {
                uncovered.push((physical, ddl));
            }
        }
    }
    Ok(uncovered)
}

fn window_query<'a>(
    db: &Database,
    relation: RelationKey,
    schema: &'a Schema,
    window: &Window<'_>,
    scope: Option<(RowScope, i64)>,
) -> Result<Option<(Seek, &'a Access)>> {
    let Some((seek, access)) =
        window_seek(db, relation, schema, window, scope.map(|(owner, _)| owner))?
    else {
        return Ok(None);
    };
    let seek = match scope {
        Some((_, now)) => seek.live(now),
        None => seek,
    };
    Ok(Some((seek, access)))
}

fn window_seek<'a>(
    db: &Database,
    relation: RelationKey,
    schema: &'a Schema,
    window: &Window<'_>,
    owner: Option<RowScope>,
) -> Result<Option<(Seek, &'a Access)>> {
    let table = schema.table(relation);
    let name = index_name(window.index);
    let Some(access) = schema.indexes.get(&name) else {
        return Err(Error::Format("Index is absent from the installed relation"));
    };
    if window.prefix.len() > access.keys.len() {
        return Err(Error::Format("Seek prefix exceeds its index key"));
    }
    let mut parameters = vec![integer(window.class)];
    let mut filters = vec![format!("v_{name} = ?")];
    for (&(column, _), value) in access.keys.iter().zip(window.prefix) {
        let (name, order, kind) = schema.column(column);
        if matches!(column, Column::Field(_) | Column::Occurrence) {
            filters.push(format!("({name} IS NULL) = ?"));
            parameters.push(integer(key::presence(value.as_ref())));
        }
        if let Some(value) = value {
            if let Column::Field(id) = column
                && !schema.fields[&id].accepts(value)
            {
                return Err(key::InvalidKey.into());
            }
            let stored = kind.store(value)?;
            if matches!(column, Column::Field(_)) && kind.external_column() {
                parameters.push(Sql::Blob(column_key(&stored, external_hash(&stored))));
            } else {
                parameters.push(Sql::Blob(kind.order_bytes(&stored).to_vec()));
            }
            filters.push(format!("{order} = ?"));
        } else if matches!(column, Column::Owner | Column::Id) {
            return Ok(None);
        } else {
            filters.push(format!("{order} IS NULL"));
        }
    }
    let mut physical = physical_index(&table, &name, window.reverse);
    if owner.is_some() {
        physical.push_str("_scoped");
    }
    let mut seek = Seek {
        source: db.projection_source(&table, physical),
        filters: filters.join(" AND "),
        parameters,
    };
    if let Some(owner) = owner {
        seek = seek.constrain("owner = ? AND part = ?", owner.values());
    }
    Ok(Some((seek, access)))
}

struct WindowRead<'a> {
    db: &'a Database,
    schema: &'a Schema,
    access: &'a Access,
    reverse: bool,
    limit: usize,
    columns: String,
    blobs: BlobCache,
    rows: Vec<RawRow>,
}

impl WindowRead<'_> {
    fn external(&self, column: Column) -> bool {
        matches!(column, Column::Field(id) if self.schema.fields[&id].kind.external_column())
    }

    fn remaining(&self) -> usize {
        self.limit - self.rows.len()
    }

    /// Reads the rows of `query` in the order of the keys from `position` on.
    fn seek(&mut self, query: &Seek, position: usize) -> Result<()> {
        self.seek_keys(query, position, false)
    }

    /// The same for a query that excludes rows without a value for the key at
    /// `position`.
    fn seek_present(&mut self, query: &Seek, position: usize) -> Result<()> {
        self.seek_keys(query, position, true)
    }

    fn seek_keys(&mut self, query: &Seek, position: usize, first_present: bool) -> Result<()> {
        if !self.access.keys[position..]
            .iter()
            .any(|&(column, _)| self.external(column))
        {
            let order = if first_present {
                self.schema
                    .order_present(self.access, self.reverse, position)
            } else {
                self.schema.order(self.access, self.reverse, position)
            };
            self.rows.extend(select_rows(
                self.db,
                &query.select(&self.columns, &order),
                query.params(self.remaining()),
                self.schema,
            )?);
            return Ok(());
        }

        let (column, descending) = self.access.keys[position];
        let (name, key, _) = self.schema.column(column);
        let nullable = !first_present && matches!(column, Column::Field(_) | Column::Occurrence);
        let present = if nullable {
            query
                .clone()
                .constrain(&format!("({name} IS NULL) = 0"), [])
        } else {
            query.clone()
        };
        let descending = descending ^ self.reverse;
        let direction = if descending { "DESC" } else { "ASC" };
        let order = format!("{key} {direction}");
        let after = if descending { "<" } else { ">" };
        let mut next = present.clone();

        while self.remaining() > 0 {
            let Some(value) = self.first_key(&next, &key, &order)? else {
                break;
            };
            if self.external(column) && external_prefix(&value).is_some() {
                // The prefix and external tag bound a contiguous run of hash keys.
                let low = value[..EXTERNAL_PREFIX_LEN].to_vec();
                let mut high = low.clone();
                high[EXTERNAL_PREFIX_LEN - 1] += 1;
                let group = if descending {
                    present
                        .clone()
                        .constrain(&format!("{key} >= ?"), [blob(&low)])
                } else {
                    present
                        .clone()
                        .constrain(&format!("{key} < ?"), [blob(&high)])
                };
                let keys = self.external_keys(&group, &key, &order, after, value, descending)?;
                for value in keys {
                    self.seek(
                        &present
                            .clone()
                            .constrain(&format!("{key} = ?"), [Sql::Blob(value)]),
                        position + 1,
                    )?;
                    if self.remaining() == 0 {
                        break;
                    }
                }
                next = if descending {
                    present
                        .clone()
                        .constrain(&format!("{key} < ?"), [Sql::Blob(low)])
                } else {
                    present
                        .clone()
                        .constrain(&format!("{key} >= ?"), [Sql::Blob(high)])
                };
            } else {
                self.seek(
                    &present
                        .clone()
                        .constrain(&format!("{key} = ?"), [blob(&value)]),
                    position + 1,
                )?;
                next = present
                    .clone()
                    .constrain(&format!("{key} {after} ?"), [Sql::Blob(value)]);
            }
        }

        if nullable && self.remaining() > 0 {
            let absent = query
                .clone()
                .constrain(&format!("({name} IS NULL) = 1 AND {key} IS NULL"), []);
            if !self
                .db
                .query(&absent.select("1", ""), absent.params(1), |_| Ok(()))?
                .is_empty()
            {
                self.seek(&absent, position + 1)?;
            }
        }
        Ok(())
    }

    fn first_key(&self, query: &Seek, key: &str, order: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db
            .query(&query.select(key, order), query.params(1), |row| row.get(0))?
            .pop())
    }

    fn external_keys(
        &mut self,
        group: &Seek,
        key: &str,
        order: &str,
        after: &str,
        first: Vec<u8>,
        descending: bool,
    ) -> Result<Vec<Vec<u8>>> {
        let mut keys = vec![first];
        loop {
            // A strict bound jumps over every row with the same hash.
            let next = group.clone().constrain(
                &format!("{key} {after} ?"),
                [blob(keys.last().expect("first group key"))],
            );
            let Some(value) = self.first_key(&next, key, order)? else {
                break;
            };
            keys.push(value);
        }
        if keys.len() > 1 {
            for key in &keys {
                load_column(self.db, &mut self.blobs, key)?;
            }
            keys.sort_unstable_by(|left, right| {
                let left = &self.blobs.bytes[&left[EXTERNAL_PREFIX_LEN..]];
                let right = &self.blobs.bytes[&right[EXTERNAL_PREFIX_LEN..]];
                if descending {
                    right.cmp(left)
                } else {
                    left.cmp(right)
                }
            });
        }
        Ok(keys)
    }
}

enum Write<'a> {
    Insert(&'a mut String),
    Upsert,
    Replace(&'a RawRow),
}

/// The stored representation of a row verified in this write transaction.
pub(crate) struct CheckedRow<'w, 'db> {
    writer: &'w Writer<'db>,
    relation: RelationKey,
    prior: RawRow,
}

impl CheckedRow<'_, '_> {
    /// Applies the change after history has retained the prior values.
    pub(crate) fn apply(self, after: Option<&Row>) -> Result<()> {
        let id = self.prior.row.id;
        match after {
            Some(row) if row.id == id => {
                self.writer
                    .write_row(self.relation, row, Write::Replace(&self.prior))
            }
            Some(_) => Err(Error::Format("Mismatched replacement row")),
            None => self
                .writer
                .delete_row(self.relation, &id, Some(self.prior))
                .map(|_| ()),
        }
    }
}

impl<'db> Writer<'db> {
    /// Checks the sequencer's prior value and retains its packed bytes and
    /// column keys for blob accounting and index maintenance.
    pub(crate) fn check_row(
        &self,
        relation: RelationKey,
        id: &[u8; 32],
        expected: &Row,
    ) -> Result<CheckedRow<'_, 'db>> {
        let schema = self.catalog.schema(relation)?;
        let table = schema.table(relation);
        let changed = || Error::Format("Durable row changed outside the sequencer");
        let mut prior = previous_row(self.db, &table, id, schema)?.ok_or_else(changed)?;
        prior.unpack(
            Some(self.db),
            self.catalog,
            &table,
            schema,
            &mut BlobCache::default(),
        )?;
        if &prior.row != expected {
            return Err(changed());
        }
        Ok(CheckedRow {
            writer: self,
            relation,
            prior,
        })
    }

    /// Returns one row by primary identifier inside the active write transaction.
    pub fn get(&self, relation: RelationKey, id: &[u8; 32]) -> Result<Option<Row>> {
        let schema = self.catalog.schema(relation)?;
        let table = schema.table(relation);
        previous_row(self.db, &table, id, schema)?
            .map(|raw| raw.decode(self.db, self.catalog, &table, schema))
            .transpose()
    }

    /// Inserts or replaces a row and clears its prior exact deadline bindings.
    pub fn upsert(&self, relation: RelationKey, row: &Row) -> Result<()> {
        self.record_space_change(|| {
            crate::space::replay::Mutation::Row(
                relation.lineage.0,
                relation.relation.0,
                Box::new(row.clone()),
            )
        });
        self.write_row(relation, row, Write::Upsert)
    }

    /// Inserts a row absent in the sequencer snapshot. The primary key
    /// checks absence again inside the writer transaction.
    pub(crate) fn insert_new(
        &self,
        relation: RelationKey,
        row: &Row,
        sql: &mut String,
    ) -> Result<()> {
        self.write_row(relation, row, Write::Insert(sql))
    }

    fn write_row(&self, relation: RelationKey, row: &Row, write: Write<'_>) -> Result<()> {
        self.row_operation(|| {
            self.note_change(relation);
            let schema = self.catalog.schema(relation)?;
            let table = schema.table(relation);
            let aggregates = self.catalog.aggregates.contains_key(&relation);
            let files = schema.can_hold_files();
            if aggregates || files {
                let fetched;
                let prior = match &write {
                    Write::Insert(_) => None,
                    Write::Replace(prior) => Some(&prior.row),
                    Write::Upsert => {
                        fetched = self.get(relation, &row.id)?;
                        fetched.as_ref()
                    }
                };
                if files {
                    super::files::change(self.db, prior, Some(row))?;
                }
                if aggregates {
                    self.update_aggregates(relation, prior, Some(row))?;
                }
            }
            if !matches!(write, Write::Insert(_)) {
                super::sender::refresh(self.db, relation, schema, row)?;
            }
            write_values(self.db, self.catalog, &table, &table, schema, row, write)?;
            clear_row_deadlines(self.db, relation, &row.id)
        })
    }

    fn note_change(&self, relation: RelationKey) {
        if let Some(changed) = self.changed_relations.borrow_mut().as_mut() {
            changed.insert(relation);
        }
        if self.committing_batch.get().is_none() {
            self.unlogged.set(true);
        }
    }

    /// Deletes a row and releases its large value references and deadline bindings.
    pub fn delete(&self, relation: RelationKey, id: &[u8; 32]) -> Result<bool> {
        self.delete_row(relation, id, None)
    }

    fn delete_row(
        &self,
        relation: RelationKey,
        id: &[u8; 32],
        checked: Option<RawRow>,
    ) -> Result<bool> {
        self.row_operation(|| {
            let schema = self.catalog.schema(relation)?;
            let table = schema.table(relation);
            let decoded = checked.is_some();
            let prior = match checked {
                Some(prior) => prior,
                None => {
                    let Some(prior) = previous_row(self.db, &table, id, schema)? else {
                        return Ok(false);
                    };
                    prior
                }
            };
            self.note_change(relation);
            let hashes = prior.blob_hashes(self.catalog, &table, schema)?;
            let aggregates = self.catalog.aggregates.contains_key(&relation);
            let files = schema.can_hold_files();
            if aggregates || files {
                let before = if decoded {
                    prior.row
                } else {
                    prior.decode(self.db, self.catalog, &table, schema)?
                };
                if files {
                    super::files::change(self.db, Some(&before), None)?;
                }
                if aggregates {
                    self.update_aggregates(relation, Some(&before), None)?;
                }
            }
            self.db
                .execute(&format!("DELETE FROM {table} WHERE id = ?"), [id])?;
            for hash in hashes {
                release_blob(self.db, &hash)?;
            }
            super::sender::remove(self.db, (relation, *id))?;
            clear_row_deadlines(self.db, relation, id)?;
            if self.catalog.collaborative {
                crate::sequencer::text::remove(self.db, relation, *id)?;
            }
            Ok(true)
        })
    }

    /// Finds expiry candidates for the engine in expiry order.
    pub fn expiring(
        &self,
        relation: RelationKey,
        through: i64,
        limit: u32,
    ) -> Result<Vec<[u8; 32]>> {
        let schema = self.catalog.schema(relation)?;
        let table = schema.table(relation);
        self.db.query(
            &format!(
                "SELECT id FROM {table} INDEXED BY {table}_exp
                WHERE expiry IS NOT NULL AND expiry <= ? ORDER BY expiry, id LIMIT ?"
            ),
            params![through, limit],
            |row| row.get(0),
        )
    }
}

fn clear_row_deadlines(db: &Database, relation: RelationKey, id: &[u8; 32]) -> Result<()> {
    db.execute(
        "DELETE FROM label_deadlines WHERE lineage = ? AND relation = ? AND row_id = ?",
        params![relation.lineage.0, relation.relation.0, id],
    )?;
    Ok(())
}

pub(super) struct RawRow {
    row: Row,
    payload: Vec<u8>,
    columns: BTreeMap<u32, Vec<u8>>,
}

impl RawRow {
    pub(super) fn decode(
        self,
        db: &Database,
        catalog: &Catalog,
        table: &str,
        schema: &Schema,
    ) -> Result<Row> {
        self.decode_with_blobs(Some(db), catalog, table, schema, &mut BlobCache::default())
    }

    fn decode_with_blobs(
        mut self,
        db: Option<&Database>,
        catalog: &Catalog,
        table: &str,
        schema: &Schema,
        blobs: &mut BlobCache,
    ) -> Result<Row> {
        self.unpack(db, catalog, table, schema, blobs)?;
        Ok(self.row)
    }

    fn unpack(
        &mut self,
        db: Option<&Database>,
        catalog: &Catalog,
        table: &str,
        schema: &Schema,
        blobs: &mut BlobCache,
    ) -> Result<()> {
        let row = &mut self.row;
        if let Some(db) = db {
            db.record_decode();
        }
        let layout = catalog.layout(table, Layout::payload_layout(&self.payload)?)?;
        let mut query_error = None;
        let unpacked = layout.decode_with(&self.payload, |hash, kind| match blobs.get(db, hash) {
            Ok(bytes) => bytes.map(|bytes| kind.load(bytes)),
            Err(error) => {
                query_error = Some(error);
                None
            }
        });
        if let Some(error) = query_error {
            return Err(error);
        }
        row.fields = unpacked?;
        for (&field, value) in &self.columns {
            let kind = schema.fields[&field].kind;
            let stored = if kind.external_column() {
                column_bytes(db, blobs, value)?
            } else {
                value.as_slice()
            };
            row.fields.insert(field, kind.load(stored)?);
        }
        Ok(())
    }

    pub(super) fn blob_hashes(
        &self,
        catalog: &Catalog,
        table: &str,
        schema: &Schema,
    ) -> Result<BTreeSet<[u8; 32]>> {
        let mut hashes = BTreeSet::new();
        self.visit_blobs(catalog, table, schema, |hash| {
            hashes.insert(hash);
        })?;
        Ok(hashes)
    }

    fn visit_blobs(
        &self,
        catalog: &Catalog,
        table: &str,
        schema: &Schema,
        mut visit: impl FnMut([u8; 32]),
    ) -> Result<()> {
        let layout = catalog.layout(table, Layout::payload_layout(&self.payload)?)?;
        layout.slots(&self.payload, |_, _, _, slot| {
            if let Slot::External(hash) = slot {
                visit(*hash);
            }
        })?;
        for (&field, bytes) in &self.columns {
            if schema.fields[&field].kind.external_column()
                && let Slot::External(hash) = column_slot(bytes)?
            {
                visit(*hash);
            }
        }
        Ok(())
    }
}

pub(super) fn select_rows(
    db: &Database,
    sql: &str,
    parameters: impl Params,
    schema: &Schema,
) -> Result<Vec<RawRow>> {
    db.query(sql, parameters, |raw| read_row(raw, schema))
}

fn read_row(raw: &SqlRow<'_>, schema: &Schema) -> rusqlite::Result<RawRow> {
    let mut row = Row {
        id: raw.get(0)?,
        partition: raw.get(1)?,
        owner: raw.get(2)?,
        issuer: raw.get(3)?,
        labels: RowLabels {
            declared: raw.get(4)?,
            derived: raw.get(5)?,
            integrity: raw.get(6)?,
            existence: raw.get(7)?,
            link: raw.get(8)?,
        },
        expiry: raw.get::<_, Option<i64>>(9)?.map(crate::TimestampSecs),
        version: raw.get(10)?,
        occurrence: raw.get(11)?,
        fields: BTreeMap::new(),
        field_labels: BTreeMap::new(),
        reference_labels: BTreeMap::new(),
        visibility: BTreeMap::new(),
    };
    let mut columns = BTreeMap::new();
    let mut slot = crate::schema::HEADER.len();
    for (&id, def) in &schema.fields {
        if def.column {
            if let Some(value) = raw.get(slot)? {
                columns.insert(id, value);
            }
            slot += 1;
        }
        if let Some(label) = raw.get(slot)? {
            row.field_labels.insert(id, label);
        }
        slot += 1;
        if def.reference {
            if let Some(bytes) = raw.get::<_, Option<[u8; 12]>>(slot)? {
                row.reference_labels.insert(
                    id,
                    ReferenceLabels {
                        link: u32::from_be_bytes(bytes[0..4].try_into().expect("four bytes")),
                        supplier: u32::from_be_bytes(bytes[4..8].try_into().expect("four bytes")),
                        requirement: u32::from_be_bytes(
                            bytes[8..12].try_into().expect("four bytes"),
                        ),
                    },
                );
            }
            slot += 1;
        }
    }
    for name in schema.indexes.keys() {
        row.visibility.insert(index_id(name), raw.get(slot)?);
        slot += 1;
    }
    Ok(RawRow {
        row,
        payload: raw.get(12)?,
        columns,
    })
}

pub(super) fn upsert(
    db: &Database,
    catalog: &Catalog,
    relation: &str,
    table: &str,
    schema: &Schema,
    row: &Row,
) -> Result<()> {
    write_values(db, catalog, relation, table, schema, row, Write::Upsert)
}

fn write_values(
    db: &Database,
    catalog: &Catalog,
    relation: &str,
    table: &str,
    schema: &Schema,
    row: &Row,
    write: Write<'_>,
) -> Result<()> {
    schema.accepts_columns(row).map_err(Error::Format)?;
    let mut fields = Cow::Borrowed(&row.fields);
    schema
        .normalize_values(&mut fields, &row.field_labels)
        .map_err(Error::Format)?;
    let packed = fields
        .iter()
        .filter(|(id, _)| !schema.fields[id].column)
        .map(|(&id, value)| (id, value.clone()))
        .collect();
    let layout = catalog.layout(relation, schema.layout)?;
    let mut blobs = BTreeMap::<[u8; 32], Vec<u8>>::new();
    let mut externalize = |bytes: &[u8]| {
        let hash = external_hash(bytes)?;
        blobs.entry(hash).or_insert_with(|| bytes.to_vec());
        Some(hash)
    };
    let payload = layout.encode(&packed, &mut externalize)?;
    let change_blobs = matches!(write, Write::Upsert)
        && (schema
            .fields
            .values()
            .any(|field| field.column && field.kind.external_column())
            || catalog
                .layouts
                .values()
                .any(|(owner, layout)| owner == relation && !layout.fields().is_empty()));
    let fetched;
    let prior = match &write {
        Write::Replace(prior) => Some(*prior),
        Write::Upsert if change_blobs => {
            fetched = previous_row(db, table, &row.id, schema)?;
            fetched.as_ref()
        }
        _ => None,
    };
    // SQLite rewrites both directions of every index whose columns
    // appear in SET. Skip unchanged keys when updating a packed field.
    let mut unchanged = BTreeSet::new();
    if let Some(prior) = &prior {
        // Partial indexes also depend on columns used by their predicates.
        if prior.row.partition == row.partition {
            unchanged.insert("part".to_owned());
        }
        if prior.row.labels.existence == row.labels.existence {
            unchanged.insert("exist".to_owned());
        }
        if prior.row.labels.derived == row.labels.derived {
            unchanged.insert("deriv".to_owned());
        }
        if prior.row.owner == row.owner {
            unchanged.insert("owner".to_owned());
        }
        if prior.row.occurrence == row.occurrence {
            unchanged.insert("occurrence".to_owned());
        }
    }
    let mut values = vec![
        blob(&row.id),
        integer(row.partition),
        blob(&row.owner),
        row.issuer.as_ref().map_or(Sql::Null, |id| blob(id)),
        integer(row.labels.declared),
        integer(row.labels.derived),
        integer(row.labels.integrity),
        integer(row.labels.existence),
        integer(row.labels.link),
        row.expiry.map_or(Sql::Null, |t| integer(t.0)),
        integer(row.version),
        row.occurrence.as_ref().map_or(Sql::Null, |key| blob(key)),
        Sql::Blob(payload),
    ];
    for (&id, field) in &schema.fields {
        if field.column {
            let value = fields
                .get(&id)
                .map(|value| field.kind.store(value))
                .transpose()?;
            let stored = value.map(|bytes| {
                if field.kind.external_column() {
                    column_key(&bytes, externalize(&bytes))
                } else {
                    bytes
                }
            });
            if prior
                .as_ref()
                .is_some_and(|prior| prior.columns.get(&id) == stored.as_ref())
            {
                unchanged.insert(format!("f_{id}"));
            }
            values.push(stored.map_or(Sql::Null, Sql::Blob));
        }
        if prior
            .as_ref()
            .is_some_and(|prior| prior.row.field_labels.get(&id) == row.field_labels.get(&id))
        {
            unchanged.insert(format!("l_{id}"));
        }
        values.push(
            row.field_labels
                .get(&id)
                .copied()
                .map_or(Sql::Null, integer),
        );
        if field.reference {
            let labels = row.reference_labels.get(&id).map_or(Sql::Null, |label| {
                Sql::Blob(
                    [label.link, label.supplier, label.requirement]
                        .into_iter()
                        .flat_map(u32::to_be_bytes)
                        .collect(),
                )
            });
            values.push(labels);
        }
    }
    for name in schema.indexes.keys() {
        let label = row
            .visibility
            .get(&index_id(name))
            .ok_or(Error::Format("A row is missing an index visibility class"))?;
        if prior
            .as_ref()
            .is_some_and(|prior| prior.row.visibility[&index_id(name)] == *label)
        {
            unchanged.insert(format!("v_{name}"));
        }
        values.push(integer(*label));
    }
    let mut old = prior
        .as_ref()
        .map(|prior| prior.blob_hashes(catalog, relation, schema))
        .transpose()?
        .unwrap_or_default();
    for (hash, bytes) in blobs {
        if !old.remove(&hash) {
            retain_blob(db, &hash, &bytes)?;
        }
    }

    if let Write::Insert(sql) = write {
        if sql.is_empty() {
            let columns = schema.value_columns();
            *sql = format!(
                "INSERT INTO {table} ({}) VALUES ({})",
                columns.join(", "),
                vec!["?"; columns.len()].join(", ")
            );
        }
        db.execute(sql, params_from_iter(values))?;
        return Ok(());
    }
    let columns = schema.value_columns();
    let placeholders = vec!["?"; columns.len()].join(", ");
    let updates = columns[1..]
        .iter()
        .filter(|name| !unchanged.contains(*name))
        .map(|name| format!("{name} = excluded.{name}"))
        .collect::<Vec<_>>()
        .join(", ");
    db.execute(
        &format!(
            "INSERT INTO {table} ({}) VALUES ({placeholders})
            ON CONFLICT (id) DO UPDATE SET {updates}",
            columns.join(", ")
        ),
        params_from_iter(values),
    )?;
    for hash in old {
        release_blob(db, &hash)?;
    }
    Ok(())
}

/// Encodes the bytes SQLite compares and the reference used to load large values.
pub(crate) fn column_key(bytes: &[u8], hash: Option<[u8; 32]>) -> Vec<u8> {
    let mut key = Vec::with_capacity(hash.map_or(1 + bytes.len(), |_| EXTERNAL_KEY_LEN));
    key.push(PRESENT);
    if let Some(hash) = hash {
        key.extend(&bytes[..BLOB_THRESHOLD]);
        key.push(EXTERNAL);
        key.extend(hash);
    } else {
        key.extend(bytes);
    }
    key
}

/// Returns the durable blob address for an oversized stored value.
pub(crate) fn external_hash(bytes: &[u8]) -> Option<[u8; 32]> {
    (bytes.len() > BLOB_THRESHOLD).then(|| Sha256::digest(bytes).into())
}

fn external_prefix(value: &[u8]) -> Option<&[u8]> {
    (value.len() == EXTERNAL_KEY_LEN
        && value[0] == PRESENT
        && value[EXTERNAL_PREFIX_LEN - 1] == EXTERNAL)
        .then(|| &value[1..1 + BLOB_THRESHOLD])
}

pub(crate) fn column_hash(bytes: &[u8]) -> Result<[u8; 32]> {
    match column_slot(&column_key(bytes, None))? {
        Slot::External(hash) => Ok(*hash),
        _ => Err(Error::Format("Expected an external column")),
    }
}

fn column_slot(value: &[u8]) -> Result<Slot<'_>> {
    match value.split_first() {
        Some((&PRESENT, bytes)) if bytes.len() <= BLOB_THRESHOLD => Ok(Slot::Inline(bytes)),
        _ if external_prefix(value).is_some() => Ok(Slot::External(
            value[EXTERNAL_PREFIX_LEN..]
                .try_into()
                .expect("digest length"),
        )),
        _ => Err(Error::Format("Invalid column value tag or length")),
    }
}

type BlobBytes = Option<Arc<[u8]>>;
type BlobEntry = ([u8; 32], BlobBytes);

#[derive(Default)]
pub(crate) struct BlobCache {
    bytes: HashMap<[u8; 32], BlobBytes>,
}

const FETCH_BLOB: &str = "SELECT bytes FROM blobs WHERE hash = ?";

impl BlobCache {
    /// Keep a single seek per address, even across decode ranges. The
    /// reader retains the bytes and each worker verifies its own input.
    fn fetch(
        db: &Database,
        keys: Vec<[u8; 32]>,
        fetched: &mut HashMap<[u8; 32], BlobBytes>,
    ) -> Result<Vec<BlobEntry>> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        fetched.reserve(keys.len());
        let mut values = Vec::with_capacity(keys.len());
        db.run(|conn| {
            let mut statement = conn.prepare_cached(FETCH_BLOB)?;
            for hash in keys {
                let value = match fetched.entry(hash) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        let mut bytes = None;
                        db.visit_rows(&mut statement, [&hash], |row| {
                            bytes = Some(Arc::from(blob_bytes(row)?));
                            Ok(false)
                        })?;
                        entry.insert(bytes)
                    }
                };
                values.push((hash, value.clone()));
            }
            Ok(())
        })?;
        Ok(values)
    }

    fn verify(values: Vec<BlobEntry>) -> Self {
        Self {
            bytes: values
                .into_iter()
                .map(|(hash, bytes)| (hash, bytes.filter(|v| Sha256::digest(v).as_slice() == hash)))
                .collect(),
        }
    }

    fn get(&mut self, db: Option<&Database>, hash: &[u8; 32]) -> Result<Option<&[u8]>> {
        let bytes = match self.bytes.entry(*hash) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let Some(bytes) =
                    verified_blob(db.ok_or(Error::Format("Missing scanned blob"))?, hash)?
                else {
                    return Ok(None);
                };
                entry.insert(Some(bytes))
            }
        };
        Ok(bytes.as_deref())
    }
}

pub(crate) fn load_column<'a>(
    db: &Database,
    blobs: &'a mut BlobCache,
    value: &'a [u8],
) -> Result<&'a [u8]> {
    column_bytes(Some(db), blobs, value)
}

fn column_bytes<'a>(
    db: Option<&Database>,
    blobs: &'a mut BlobCache,
    value: &'a [u8],
) -> Result<&'a [u8]> {
    match column_slot(value)? {
        Slot::Inline(bytes) => Ok(bytes),
        Slot::External(hash) => {
            let bytes = blobs.get(db, hash)?.ok_or(Error::Format(
                "A column references an invalid or unknown large value",
            ))?;
            let prefix = &value[1..1 + BLOB_THRESHOLD];
            if bytes.len() <= BLOB_THRESHOLD || !bytes.starts_with(prefix) {
                return Err(Error::Format("External column bytes differ from their key"));
            }
            Ok(bytes)
        }
    }
}

/// Loads a blob whose bytes match its address.
pub(crate) fn fetch_blob(db: &Database, hash: &[u8; 32]) -> Result<Option<Vec<u8>>> {
    verified_blob(db, hash)
}

fn blob_bytes<'a>(row: &'a SqlRow<'_>) -> Result<&'a [u8]> {
    row.get_ref(0)?
        .as_blob()
        .map_err(|_| Error::Format("Invalid blob bytes"))
}

fn verified_blob<T: for<'a> From<&'a [u8]>>(db: &Database, hash: &[u8; 32]) -> Result<Option<T>> {
    let mut value = None;
    db.scan(FETCH_BLOB, [hash], |row| {
        let bytes = blob_bytes(row)?;
        if Sha256::digest(bytes).as_slice() == hash {
            value = Some(T::from(bytes));
        }
        Ok(false)
    })?;
    Ok(value)
}

/// What `refs` is for a value that nothing refers to (STORE-76). SQLite writes a
/// whole value again if its count takes another number of bytes, as 1 and 2 do.
/// From this number on a count keeps its width, so a change writes one page. An
/// older server counts from zero, and keeps a value that it finds with this number.
const UNHELD: i64 = 1 << 60;

/// Establish the count format before a writer can interpret any count as
/// biased. An older server can still add a plain count after this point.
/// Even one byte per reference would exceed SQLite's database size at 2^60.
pub(super) fn prepare_blob_counts(db: &Database) -> Result<()> {
    let marker = db.query(
        "SELECT v = X'01' FROM meta WHERE k='wide_blob_counts'",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    match marker.as_slice() {
        [true] => return Ok(()),
        [] => (),
        _ => return Err(Error::Format("Unknown blob count format")),
    }
    if !db
        .query(
            "SELECT 1 FROM blobs WHERE refs >= ? LIMIT 1",
            [UNHELD],
            |_| Ok(()),
        )?
        .is_empty()
    {
        return Err(Error::Format("Ambiguous blob reference count"));
    }
    db.execute(
        "INSERT INTO meta (k, v) VALUES ('wide_blob_counts', X'01')",
        [],
    )?;
    Ok(())
}

impl super::Store {
    /// Widen old counts before a large copy. This changes no ownership, so
    /// each group can commit independently even if the event later fails.
    pub(crate) fn widen_counts<'a>(
        &mut self,
        fields: impl Iterator<Item = &'a Value>,
        verify: impl Fn(&Database) -> Result<()>,
    ) -> Result<()> {
        let old = self.read(|snapshot| {
            let mut old = BTreeMap::new();
            for value in fields {
                let compound;
                let bytes = match value {
                    Value::Bytes(bytes) | Value::Text(bytes) | Value::Opaque(bytes) => bytes,
                    Value::Record(_)
                    | Value::Array(_)
                    | Value::Union(..)
                    | Value::Vector(_)
                    | Value::Blob(_) => {
                        compound = key::Kind::Compound.store(value)?;
                        &compound
                    }
                    _ => continue,
                };
                if let Some(hash) = external_hash(bytes)
                    && !snapshot
                        .db
                        .query(
                            "SELECT 1 FROM blobs WHERE hash=? AND refs < ?",
                            params![hash, UNHELD],
                            |_| Ok(()),
                        )?
                        .is_empty()
                {
                    old.insert(hash, bytes.len());
                }
            }
            Ok(old)
        })?;
        let mut pending = old.into_iter().peekable();
        while pending.peek().is_some() {
            self.write_batch(|writer| {
                verify(writer.db())?;
                let mut total = 0;
                while let Some(&(hash, size)) = pending.peek() {
                    if total > 0 && total + size > 8 << 20 {
                        break;
                    }
                    writer.db().execute(
                        "UPDATE blobs SET refs = refs + ?2 WHERE hash = ?1 AND refs < ?2",
                        params![hash, UNHELD],
                    )?;
                    total += size;
                    pending.next();
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}

/// Adds a durable reference to a blob, checking its identity and reference count.
pub(crate) fn retain_blob(db: &Database, hash: &[u8; 32], bytes: &[u8]) -> Result<()> {
    if db.execute(
        "INSERT INTO blobs (hash, refs, bytes) VALUES (?1, ?3 + 1, ?2)
         ON CONFLICT(hash) DO UPDATE SET refs = refs + 1 + iif(refs < ?3, ?3, 0)
         WHERE bytes = excluded.bytes AND refs < 2 * ?3 - 1 AND refs != ?3 - 1",
        params![hash, bytes, UNHELD],
    )? != 1
    {
        return Err(Error::Format(
            "Blob hash collision or reference count overflow",
        ));
    }
    Ok(())
}

/// Adds a durable reference to a blob that the store has.
pub(crate) fn retain_existing(db: &Database, hash: &[u8; 32]) -> Result<()> {
    if db.execute(
        "UPDATE blobs SET refs = refs + 1 + iif(refs < ?2, ?2, 0)
         WHERE hash = ?1 AND refs < 2 * ?2 - 1 AND refs != ?2 - 1",
        params![hash, UNHELD],
    )? != 1
    {
        return Err(Error::Format("Missing blob or reference count overflow"));
    }
    Ok(())
}

/// Removes a value that an older server left without a reference. Returns
/// whether there was one.
pub(super) fn remove_unheld(db: &Database) -> Result<bool> {
    // The index `blobs_unheld` has the same condition, with the number in it.
    let removed = db.execute(
        &format!(
            "DELETE FROM blobs WHERE hash =
             (SELECT hash FROM blobs WHERE refs = {UNHELD} LIMIT 1)"
        ),
        [],
    )?;
    Ok(removed != 0)
}

/// Releases one durable blob reference and removes the blob when it is unheld.
pub(crate) fn release_blob(db: &Database, hash: &[u8; 32]) -> Result<()> {
    release_references(db, hash, 1)
}

pub(super) fn release_references(db: &Database, hash: &[u8; 32], refs: u64) -> Result<()> {
    if db.execute(
        "DELETE FROM blobs WHERE hash = ?1 AND ?2 < ?3 AND refs IN (?2, ?3 + ?2)",
        params![hash, refs, UNHELD],
    )? == 0
        && db.execute(
            "UPDATE blobs SET refs = refs - ?2 + iif(refs < ?3, ?3, 0)
             WHERE hash = ?1 AND ?2 < ?3 AND
             (refs BETWEEN ?2 + 1 AND ?3 - 1 OR refs BETWEEN ?3 + ?2 + 1 AND 2 * ?3 - 1)",
            params![hash, refs, UNHELD],
        )? == 0
    {
        return Err(Error::Format("A row references an unknown large value"));
    }
    Ok(())
}

fn previous_row(
    db: &Database,
    table: &str,
    id: &[u8; 32],
    schema: &Schema,
) -> Result<Option<RawRow>> {
    select_rows(
        db,
        &format!(
            "SELECT {} FROM {table} WHERE id = ?",
            schema.value_columns().join(", ")
        ),
        [id],
        schema,
    )
    .map(|mut rows| rows.pop())
}

fn integer(value: impl Into<i64>) -> Sql {
    Sql::Integer(value.into())
}

fn blob(value: &[u8]) -> Sql {
    Sql::Blob(value.to_vec())
}

impl Snapshot<'_> {
    /// Jumps over each complete class using the leading index component.
    pub fn live_classes(&self, relation: RelationKey, index: Index, now: i64) -> Result<Vec<u32>> {
        self.index_classes(relation, index, now, None)
    }

    /// Checks the labels that projection admission would see on every
    /// owned row, including those of each field that the projection's plan
    /// `reads`. An earlier plan does not have every field of the table.
    pub fn projection_admitted(
        &self,
        relation: RelationKey,
        owner: RowScope,
        reads: impl Fn(u32) -> bool,
        admits: impl Fn(u32) -> bool,
    ) -> Result<bool> {
        let schema = self.catalog.schema(relation)?;
        let table = schema.table(relation);
        let source = self.collection_source(relation, owner);
        if let Some(source) = source
            && let Some((at, class)) = self.collection_reads().and_then(|r| r.admission)
            && source == at
        {
            super::unwanted::check()?;
            return Ok(admits(class));
        }
        let mut checked = BTreeSet::new();
        let complete = std::cell::Cell::new(true);
        for (column, predicate) in schema.projection_labels(|id| {
            let read = reads(id);
            if !read {
                complete.set(false);
            }
            read
        }) {
            let condition = predicate.map(|p| format!("AND {p}")).unwrap_or_default();
            let source = self
                .db
                .projection_source(&table, format_args!("{table}_admit_{column}"));
            let select =
                format!("SELECT {column} FROM {source} WHERE owner=? AND part=? {condition}");
            let order = format!("ORDER BY {column} LIMIT 1");
            let mut found = self
                .db
                .query(
                    &format!("{select} {order}"),
                    params![owner.owner, owner.partition],
                    |r| r.get::<_, u32>(0),
                )?
                .pop();
            // Every row in this scope has an existence class. The other
            // indexes cover subsets of those same rows.
            if found.is_none() {
                if column == "exist" {
                    return Ok(true);
                }
                continue;
            }
            let next = format!("{select} AND {column}>? {order}");
            while let Some(class) = found {
                if checked.insert(class) && !admits(class) {
                    return Ok(false);
                }
                found = self
                    .db
                    .query(&next, params![owner.owner, owner.partition, class], |r| {
                        r.get::<_, u32>(0)
                    })?
                    .pop();
            }
        }
        // Existence is read even by plans that omit fields. If every field
        // has that same class, any subset of them gives the same single class.
        if complete.get()
            && checked.len() == 1
            && let Some(class) = checked.first()
            && let Some(source) = source
            && let Some(mut saved) = self.collection_reads()
        {
            saved.admission = Some((source, *class));
        }
        Ok(true)
    }

    /// The classes contributing to a projection, including rows whose
    /// expiry falls in the current second.
    pub fn projection_classes(
        &self,
        relation: RelationKey,
        index: Index,
        now: i64,
        owner: RowScope,
    ) -> Result<Vec<u32>> {
        let source = self.collection_source(relation, owner);
        if let Some(source) = source
            && let Some((at, key, time, class)) = self.collection_reads().and_then(|r| r.visibility)
            && at == source
            && key == index
        {
            super::unwanted::check()?;
            // Expiry is inclusive. No row may have crossed that boundary
            // between the two reads, even if the second viewer is earlier.
            let table = self.catalog.schema(relation)?.table(relation);
            if time == now
                || self
                    .db
                    .query(
                        &format!("SELECT 1 FROM {table} WHERE owner=? AND part=? AND expiry >= ? AND expiry < ? LIMIT 1"),
                        params![owner.owner, owner.partition, time.min(now), time.max(now)],
                        |_| Ok(()),
                    )?
                    .is_empty()
            {
                return Ok(vec![class]);
            }
        }
        let classes = self.index_classes(relation, index, now, Some(owner))?;
        if let [class] = classes.as_slice()
            && let Some(source) = source
            && let Some(mut saved) = self.collection_reads()
        {
            saved.visibility = Some((source, index, now, *class));
        }
        Ok(classes)
    }

    fn index_classes(
        &self,
        relation: RelationKey,
        index: Index,
        now: i64,
        owner: Option<RowScope>,
    ) -> Result<Vec<u32>> {
        let name = index_name(index);
        let schema = self.catalog.schema(relation)?;
        if !schema.indexes.contains_key(&name) {
            return Err(Error::Format("Unknown index"));
        }
        let table = schema.table(relation);
        let physical = if owner.is_some() {
            format!("{}_scoped", physical_index(&table, &name, true))
        } else {
            physical_index(&table, &name, false)
        };
        let scope = if owner.is_some() {
            "(expiry IS NULL OR expiry>=?2) AND owner=?3 AND part=?4"
        } else {
            "(expiry IS NULL OR expiry>=?2) AND ?3 IS NULL AND ?4 IS NULL"
        };
        let source = self.db.projection_source(&table, physical);
        let sql = format!(
            "SELECT v_{name} FROM {source}
            WHERE v_{name}>?1 AND {scope} ORDER BY v_{name} LIMIT 1"
        );
        let mut classes = vec![];
        let mut previous = -1i64;
        while let Some(class) = self
            .db
            .query(
                &sql,
                params![
                    previous,
                    now,
                    owner.map(|o| o.owner),
                    owner.map(|o| o.partition)
                ],
                |r| r.get::<_, u32>(0),
            )?
            .pop()
        {
            classes.push(class);
            previous = class.into();
        }
        Ok(classes)
    }

    /// Seeks the end of an owned collection at the projection's expiry time.
    pub fn seek_append_position(
        &self,
        relation: RelationKey,
        owner: RowScope,
        now: i64,
    ) -> Result<u64> {
        let table = self.catalog.schema(relation)?.table(relation);
        let missing = format!(
            "SELECT 1 FROM {table} WHERE owner=? AND part=? AND occurrence IS NULL AND (expiry IS NULL OR expiry>=?) LIMIT 1"
        );
        if !self
            .db
            .query(&missing, params![owner.owner, owner.partition, now], |_| {
                Ok(())
            })?
            .is_empty()
        {
            return Ok(u64::MAX);
        }
        let sql = format!(
            "SELECT occurrence FROM {table} WHERE owner=? AND part=? AND (expiry IS NULL OR expiry>=?) ORDER BY occurrence DESC LIMIT 1"
        );
        let last = self
            .db
            .query(&sql, params![owner.owner, owner.partition, now], |row| {
                row.get::<_, Option<[u8; 8]>>(0)
            })?
            .pop();
        match last {
            None => Ok(0),
            Some(Some(bytes)) => Ok(u64::from_be_bytes(bytes).saturating_add(1)),
            Some(None) => Err(Error::Format("Missing occurrence")),
        }
    }

    /// Returns the first free position after the rows that `owner` holds in a
    /// partition of the relation, or `None` where one of them has no position
    /// or can expire. The pass over the table reads no field of a row.
    pub fn append_position(
        &self,
        relation: RelationKey,
        owner: &[u8; 32],
        partition: u32,
    ) -> Result<Option<u64>> {
        let table = self.catalog.schema(relation)?.table(relation);
        let sql = format!(
            "SELECT MAX(occurrence), COUNT(*) = COUNT(occurrence) AND COUNT(expiry) = 0
             FROM {table} WHERE owner = ? AND part = ?"
        );
        let (last, plain) = self
            .db
            .query(&sql, params![owner, partition], |row| {
                Ok((row.get::<_, Option<[u8; 8]>>(0)?, row.get::<_, bool>(1)?))
            })?
            .pop()
            .ok_or(Error::Format("Missing relation positions"))?;
        Ok(match last {
            _ if !plain => None,
            Some(last) => u64::from_be_bytes(last).checked_add(1),
            None => Some(0),
        })
    }

    /// The next live deadline within one directory collection.
    pub fn scoped_expiry(
        &self,
        relation: RelationKey,
        scope: RowScope,
        after: i64,
    ) -> Result<Option<i64>> {
        let table = self.catalog.schema(relation)?.table(relation);
        let source = self
            .db
            .projection_source(&table, format_args!("{table}_scoped_exp"));
        let sql = format!(
            "SELECT expiry FROM {source}
             WHERE owner=? AND part=? AND expiry > ? ORDER BY expiry LIMIT 1"
        );
        Ok(self
            .db
            .query(&sql, params![scope.owner, scope.partition, after], |row| {
                row.get(0)
            })?
            .pop())
    }

    /// Returns the first live deadline through the engine's partial index.
    pub fn next_expiry(&self, relation: RelationKey, after: i64) -> Result<Option<i64>> {
        let schema = self.catalog.schema(relation)?;
        let table = schema.table(relation);
        let sql = format!(
            "SELECT expiry FROM {table} INDEXED BY {table}_exp
             WHERE expiry > ? ORDER BY expiry LIMIT 1"
        );
        Ok(self.db.query(&sql, [after], |row| row.get(0))?.pop())
    }

    /// Reads full order keys for merging independent class seeks.
    pub fn ordered_page(
        &self,
        relation: RelationKey,
        window: Window<'_>,
        after: Option<&crate::image::Cursor>,
    ) -> Result<Vec<(Vec<u8>, crate::image::Cursor, Row)>> {
        self.scoped_ordered_page(relation, window, after, None)
    }

    /// Applies the projection scope to both the first page and every
    /// suffix seek when advancing a class in the merge.
    pub fn scoped_ordered_page(
        &self,
        relation: RelationKey,
        window: Window<'_>,
        after: Option<&crate::image::Cursor>,
        scope: Option<(RowScope, i64)>,
    ) -> Result<Vec<(Vec<u8>, crate::image::Cursor, Row)>> {
        use crate::image::Cursor;
        let schema = self.catalog.schema(relation)?;
        let Some((query, access)) = window_query(self.db, relation, schema, &window, scope)? else {
            return Ok(vec![]);
        };
        let encode = |cursor: &Cursor| {
            cursor
                .encode(
                    access
                        .keys
                        .iter()
                        .map(|&(col, desc)| (schema.column(col).2, desc ^ window.reverse)),
                )
                .map_err(|_| Error::Format("Invalid index cursor"))
        };
        let start = after.map(encode).transpose()?;
        let mut read = WindowRead {
            db: self.db,
            schema,
            access,
            reverse: window.reverse,
            limit: window.limit as usize,
            columns: schema.value_columns().join(", "),
            blobs: BlobCache::default(),
            rows: vec![],
        };
        if let Some(cursor) = after {
            read.resume(relation, &window, cursor, scope)?;
        } else {
            read.seek(&query, window.prefix.len())?;
        }
        let table = schema.table(relation);
        let mut result = Vec::new();
        for raw in read.rows {
            let row = raw.decode_with_blobs(
                Some(self.db),
                self.catalog,
                &table,
                schema,
                &mut read.blobs,
            )?;
            let values = access
                .keys
                .iter()
                .map(|&(col, _)| match col {
                    Column::Field(f) => row.fields.get(&f).cloned(),
                    Column::Id => Some(Value::Ref(row.id)),
                    Column::Owner => Some(Value::Ref(row.owner)),
                    Column::Occurrence => row.occurrence.clone().map(Value::Bytes),
                })
                .collect();
            let cursor = Cursor { values, id: row.id };
            let key = encode(&cursor)?;
            if start.as_ref().is_none_or(|s| key > *s) {
                result.push((key, cursor, row));
            }
        }
        Ok(result)
    }
}

impl WindowRead<'_> {
    // Seek successive disjoint suffixes, longest equal prefix first. This keeps
    // missing values last even for mixed ascending and descending components.
    fn resume(
        &mut self,
        relation: RelationKey,
        window: &Window<'_>,
        cursor: &crate::image::Cursor,
        scope: Option<(RowScope, i64)>,
    ) -> Result<()> {
        for ((&(column, _), value), expected) in self
            .access
            .keys
            .iter()
            .zip(&cursor.values)
            .zip(window.prefix)
        {
            let kind = self.schema.column(column).2;
            if key::encode(kind, value.as_ref(), false)?
                != key::encode(kind, expected.as_ref(), false)?
            {
                return Err(Error::Format("Cursor outside index prefix"));
            }
        }
        for pos in (window.prefix.len()..=self.access.keys.len()).rev() {
            if self.remaining() == 0 {
                break;
            }
            let Some((seek, _)) = window_query(
                self.db,
                relation,
                self.schema,
                &Window {
                    prefix: &cursor.values[..pos],
                    ..*window
                },
                scope,
            )?
            else {
                continue;
            };
            let Some(&(column, desc)) = self.access.keys.get(pos) else {
                self.seek(
                    &seek.constrain("id > ?", [Sql::Blob(cursor.id.to_vec())]),
                    pos,
                )?;
                continue;
            };
            let Some(value) = &cursor.values[pos] else {
                continue;
            };
            let (name, key, kind) = self.schema.column(column);
            let stored = kind.store(value)?;
            let bytes = kind.order_bytes(&stored);
            let op = if desc ^ self.reverse { "<" } else { ">" };
            let boundary = if self.external(column) {
                column_key(bytes, external_hash(bytes))
            } else {
                bytes.to_vec()
            };
            let nullable = matches!(column, Column::Field(_) | Column::Occurrence);
            let present = if nullable {
                seek.clone().constrain(&format!("({name} IS NULL) = 0"), [])
            } else {
                seek.clone()
            };
            let rest = if self.external(column) && external_prefix(&boundary).is_some() {
                let low = &boundary[..EXTERNAL_PREFIX_LEN];
                let mut high = low.to_vec();
                high[EXTERNAL_PREFIX_LEN - 1] += 1;
                let run = present.clone().constrain(
                    &format!("{key} >= ? AND {key} < ?"),
                    [blob(low), blob(&high)],
                );
                let desc = desc ^ self.reverse;
                let order = format!("{key} {}", if desc { "DESC" } else { "ASC" });
                if let Some(first) = self.first_key(&run, &key, &order)? {
                    for physical in self.external_keys(&run, &key, &order, op, first, desc)? {
                        let full = load_column(self.db, &mut self.blobs, &physical)?;
                        if (desc && full < bytes) || (!desc && full > bytes) {
                            self.seek(
                                &present
                                    .clone()
                                    .constrain(&format!("{key} = ?"), [blob(&physical)]),
                                pos + 1,
                            )?;
                            if self.remaining() == 0 {
                                return Ok(());
                            }
                        }
                    }
                }
                if desc {
                    present.constrain(&format!("{key} < ?"), [blob(low)])
                } else {
                    present.constrain(&format!("{key} >= ?"), [blob(&high)])
                }
            } else {
                present.constrain(&format!("{key} {op} ?"), [Sql::Blob(boundary)])
            };
            self.seek_present(&rest, pos)?;
            if nullable && self.remaining() > 0 {
                self.seek(
                    &seek.constrain(&format!("({name} IS NULL) = 1 AND {key} IS NULL"), []),
                    pos + 1,
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use commonfabric_core_ir::plan::{LineageId, RelationId};
    use rusqlite::OpenFlags;

    use super::*;

    #[test]
    fn text_backfill_stops_stepping_sqlite_at_the_decoded_byte_bound() -> Result<()> {
        let relation = RelationKey {
            lineage: LineageId([1; 32]),
            relation: RelationId(1),
        };
        let schema = Schema {
            layout: 1,
            generation: 0,
            fields: Default::default(),
            indexes: Default::default(),
        };
        let table = schema.table(relation);
        let layout = Layout::new(1, [(1, key::Kind::Bytes)].into());
        let bytes = layout.encode(&[(1, Value::Bytes(vec![1; 1024 * 1024]))].into(), |_| None)?;
        let db = Database::open(
            Path::new(":memory:"),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        db.batch(&schema.create_table(&table))?;
        db.batch("CREATE TABLE search_rows (n INTEGER PRIMARY KEY, relation INTEGER, id BLOB)")?;
        for id in 1..=12u8 {
            // Another relation interleaves its numbers. Vector indexes
            // contribute short keys under both relation numbers.
            let number = 100 - 2 * i64::from(id);
            let key = [id; 32];
            let other = if id <= 5 { &key[..8] } else { &key[..] };
            let relation = if id == 5 { 1 } else { 2 };
            db.execute(
                "INSERT INTO search_rows VALUES (?,1,?), (?,?,?)",
                params![number, key, number + 1, relation, other],
            )?;
            db.execute(
                &format!(
                    "INSERT INTO {table} VALUES (?,0,zeroblob(32),NULL,0,0,0,0,0,NULL,0,NULL,?)"
                ),
                params![[id; 32], bytes],
            )?;
        }
        let catalog = Catalog {
            schemas: [(relation, schema)].into(),
            layouts: [(1, (table, layout))].into(),
            ..Default::default()
        };
        let snapshot = Snapshot {
            db: &db,
            catalog: &catalog,
            observe: None,
            combined: None,
        };
        db.take_work();
        let range = snapshot.text_numbering(relation)?.expect("numbers");
        assert_eq!((range.after, range.last, range.few), (75, 98, true));
        // A long list looks at the numbers from 76 to 98, a short one at its own.
        // Neither reads a row that follows the bound.
        for (few, looked) in [(false, 23), (true, 13)] {
            let batch = |after| {
                let numbers = TextNumbers {
                    after,
                    few,
                    ..range
                };
                snapshot.text_backfill(relation, numbers)
            };
            db.take_work();
            let (through, page) = batch(range.after)?.expect("a batch");
            assert_eq!((through, page.len()), (90, 8));
            assert_eq!(page[0].id, [12; 32]);
            assert_eq!(db.take_work().rows_read, looked + 8);
            let (through, rest) = batch(through)?.expect("a batch");
            assert_eq!((through, rest.len()), (98, 4));
            assert_eq!(rest[0].id, [4; 32]);
            assert!(batch(through)?.is_none());
        }
        Ok(())
    }

    #[test]
    fn scoped_ids_filter_expired_rows_before_the_limit_and_keep_the_deadline_second() -> Result<()>
    {
        let relation = RelationKey {
            lineage: LineageId([42; 32]),
            relation: RelationId(29),
        };
        let index = Index::Declared(17);
        let schema = Schema {
            layout: 0,
            generation: 0,
            fields: BTreeMap::new(),
            indexes: [(
                index_name(index),
                Access {
                    keys: vec![(Column::Id, false)],
                },
            )]
            .into(),
        };
        let db = Database::open(
            Path::new(":memory:"),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        let table = schema.table(relation);
        db.batch(&schema.create_table(&table))?;
        for ddl in schema
            .create_indexes(&table)
            .into_iter()
            .chain(projection_indexes(relation, &schema))
        {
            db.batch(&ddl)?;
        }
        let catalog = Catalog {
            schemas: [(relation, schema)].into(),
            ..Default::default()
        };
        let snapshot = Snapshot {
            db: &db,
            catalog: &catalog,
            observe: None,
            combined: None,
        };
        let owner = [7; 32];
        for (id, part, who, expiry) in [
            (1u8, 0, [5; 32], None),
            (2, 1, owner, None),
            (3, 0, owner, Some(12)),
            (4, 0, owner, Some(13)),
            (5, 0, owner, None),
        ] {
            db.execute(
                &format!("INSERT INTO {table} VALUES (?,?,?,NULL,0,0,0,0,0,?,0,NULL,X'',0)"),
                params![[id; 32], part, who, expiry],
            )?;
        }
        for (now, expected) in [(11, 3), (12, 3), (13, 4), (14, 5)] {
            let window = Window {
                index,
                class: 0,
                prefix: &[],
                reverse: false,
                limit: 1,
            };
            assert_eq!(
                snapshot.scoped_window_ids(relation, window, now, Some(RowScope::space(owner)))?,
                vec![([expected; 32], 0)]
            );
        }
        Ok(())
    }

    #[test]
    fn t_store_9_explain_uses_an_index_seek_with_no_temporary_sort() {
        let relation = RelationKey {
            lineage: LineageId([42; 32]),
            relation: RelationId(29),
        };
        let index = Index::Declared(17);
        let schema = Schema {
            layout: 0,
            generation: 0,
            fields: BTreeMap::new(),
            indexes: BTreeMap::from([(
                index_name(index),
                Access {
                    keys: vec![(Column::Occurrence, false), (Column::Id, false)],
                },
            )]),
        };
        let db = Database::open(
            Path::new(":memory:"),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .unwrap();
        let collations = db
            .query("PRAGMA collation_list", [], |row| row.get::<_, String>(1))
            .unwrap();
        assert_eq!(
            collations.into_iter().collect::<BTreeSet<_>>(),
            ["BINARY", "NOCASE", "RTRIM"].map(str::to_owned).into(),
        );
        let table = schema.table(relation);
        db.batch(&schema.create_table(&table)).unwrap();
        for ddl in schema.create_indexes(&table) {
            db.batch(&ddl).unwrap();
        }
        for prefix in [None, Some(Value::Bytes(vec![1, 2, 3]))] {
            for reverse in [false, true] {
                let (query, access) = window_query(
                    &db,
                    relation,
                    &schema,
                    &Window {
                        index,
                        class: 3,
                        prefix: std::slice::from_ref(&prefix),
                        reverse,
                        limit: 50,
                    },
                    None,
                )
                .unwrap()
                .unwrap();
                let order = schema.order(access, reverse, 1);
                let sql = query.select(&schema.value_columns().join(", "), &order);
                let details = db
                    .query(
                        &format!("EXPLAIN QUERY PLAN {sql}"),
                        query.params(50),
                        |row| row.get::<_, String>(3),
                    )
                    .unwrap();
                let physical = physical_index(&table, &index_name(index), reverse);
                assert!(
                    details.iter().any(|line| line
                        .contains(&format!("SEARCH {table} USING INDEX {physical}"))
                        && line.contains("v_x17=? AND <expr>=? AND occurrence=?")),
                    "{details:?}"
                );
                assert!(
                    !details.iter().any(|line| line.contains("TEMP B-TREE")),
                    "{details:?}"
                );
            }
        }
    }
}
