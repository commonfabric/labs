//! Writes rows in the transaction of a store, and reads the numbers of its text
//! indexes.

#![forbid(unsafe_code)]

use std::{collections::BTreeMap, sync::Arc};

use rusqlite::params;

use crate::{
    schema::{RelationKey, Value, key},
    tables::{
        BlobCache, Observer, RawRow, Row, ScanBatch, external_hash, release_blob,
        rows::{UNHELD, Write, previous_row, read_row, write_values},
    },
};

use super::{Error, Result, Snapshot, Writer, connection::Database};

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
            let snapshot = s.observed(Observer::Parallel(&observe));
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
        let observe = |batch: ScanBatch<'_>| observe.borrow_mut()(batch);
        let snapshot = self.observed(Observer::Inline(&observe));
        arena.load_relation_from_snapshot(&snapshot, relation, columns, &cache_blobs)
    }

    /// Whether a row from the history still has the form of its table. A table
    /// can change the type of a field while it is empty.
    pub(crate) fn accepts_row(&self, relation: RelationKey, row: &Row) -> Result<bool> {
        let schema = self.catalog.schema(relation)?;
        let mut fields = std::borrow::Cow::Borrowed(&row.fields);
        let fits = schema.normalize_values(&mut fields, &row.field_labels);
        Ok(fits.is_ok())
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
                    self.catalog
                        .update_aggregates(self.db, relation, prior, Some(row))?;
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
                    self.catalog
                        .update_aggregates(self.db, relation, Some(&before), None)?;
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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use commonfabric_core_ir::plan::{LineageId, RelationId};
    use rusqlite::OpenFlags;

    use super::*;
    use crate::{
        schema::{Schema, packed::Layout},
        tables::Catalog,
    };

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
        let snapshot = Snapshot::new(&db, &catalog);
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
}
