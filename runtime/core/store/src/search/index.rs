//! Keeps the search tables in the same transaction as their source rows.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_oplib::{Fuel, search::MAX_TERM_BYTES, tokenize};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter, types::Value};

use crate::binding::{Error, Result, Store, TextMaintenance, Writer};
use crate::schema::{RelationKey, Schema};

use super::{DIRECTORY_BASE, Document, Index, fts5, sqlite_version};

/// The layout of the index. It also stands for how the engine computes the
/// texts and parts of a filtered or mapped row: raise it when a change to the
/// engine, or to its Unicode or time zone data, gives another result for the
/// same plan and row.
pub const FORMAT: i64 = 5;

const USER_MERGE: u64 = 16;
pub(crate) const SEGMENT_PRESSURE: u64 = 128;
// FTS5 allocates 2,000 IDs across all levels. Leave space for pending
// postings and merge output even when a batch flushes many segments.
const RETIRE_SEGMENTS: u64 = 1792;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum State {
    // Both permanent retirement and an interrupted reset require cleanup.
    Inactive,
    Building,
    Ready,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS search_rows (
    n INTEGER PRIMARY KEY AUTOINCREMENT, relation INTEGER NOT NULL, id BLOB NOT NULL,
    UNIQUE (relation, id)
);
CREATE TABLE IF NOT EXISTS search_parts (
    part INTEGER PRIMARY KEY, idx INTEGER NOT NULL, conf INTEGER NOT NULL,
    vals BLOB NOT NULL, UNIQUE (idx, conf, vals)
);
CREATE INDEX IF NOT EXISTS search_owner_parts ON search_parts(idx, vals, conf);
CREATE TABLE IF NOT EXISTS search_stats (
    part INTEGER NOT NULL, field INTEGER NOT NULL, n_rows INTEGER NOT NULL,
    n_tokens INTEGER NOT NULL, PRIMARY KEY (part, field)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS search_term_stats (
    part INTEGER NOT NULL, term TEXT NOT NULL, df INTEGER NOT NULL,
    PRIMARY KEY (part, term)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS search_members (
    idx INTEGER NOT NULL, n INTEGER NOT NULL, part INTEGER NOT NULL,
    existence INTEGER NOT NULL, position BLOB NOT NULL, PRIMARY KEY (idx, n)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS search_member_row ON search_members (n);
CREATE TABLE IF NOT EXISTS search_presence (
    idx INTEGER NOT NULL, vals BLOB NOT NULL, existence INTEGER NOT NULL,
    conf INTEGER NOT NULL, n_rows INTEGER NOT NULL,
    PRIMARY KEY (idx, vals, existence, conf)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS search_formats (
    idx INTEGER PRIMARY KEY, fields INTEGER NOT NULL, format INTEGER NOT NULL,
    sqlite TEXT NOT NULL, ready INTEGER NOT NULL
);";

impl Store {
    /// Clears every root index whose number is not in `kept`. Root ownership
    /// survives unpublication and every WAL-sized purge. Kept relations and
    /// directory sites share the search tables.
    pub fn clear_removed_root_sites(&mut self, kept: &BTreeSet<u32>) -> Result<()> {
        let removed = self.read(|s| {
            let db = s.db();
            let tables = db.query(
                "SELECT name FROM sqlite_schema WHERE name IN ('text_sites','root_text_sites')",
                [],
                |r| r.get::<_, String>(0),
            )?;
            let mut ids = BTreeSet::new();
            if tables.iter().any(|t| t == "text_sites") {
                ids.extend(db.query(
                    "SELECT idx FROM text_sites WHERE idx<?1
                     UNION SELECT idx FROM text_classes WHERE idx<?1",
                    [DIRECTORY_BASE],
                    |r| r.get::<_, u32>(0),
                )?);
            }
            if tables.iter().any(|t| t == "root_text_sites") {
                ids.extend(db.query("SELECT idx FROM root_text_sites", [], |r| {
                    r.get::<_, u32>(0)
                })?);
            }
            Ok(&ids - kept)
        })?;
        for id in removed {
            self.clear_text_site(id)?;
        }
        Ok(())
    }

    /// Erases a retired projection in bounded batches. Shared numbers and
    /// numbers of rows still in the collection survive the rebuild.
    pub fn clear_text_site(&mut self, id: u32) -> Result<()> {
        let index = Index { id, fields: 1 };
        self.write(|w| {
            if id < DIRECTORY_BASE {
                w.write_op(|db| crate::binding::register_root_text_site(db, id))?;
            }
            w.start_text_reset(index)
        })?;
        self.purge_retired_text(index)?;
        self.write(|w| {
            w.write_op(|db| {
                db.execute("DELETE FROM search_formats WHERE idx=? AND ready=-2", [id])?;
                db.execute("DELETE FROM meta WHERE k=?", [index.cleanup_key()])?;
                if id < DIRECTORY_BASE {
                    db.execute("DELETE FROM root_text_sites WHERE idx=?", [id])?;
                }
                Ok(())
            })
        })
    }
}

impl Index {
    fn has_storage(self, db: &Connection) -> Result<bool> {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?)",
            [self.table()],
            |r| r.get(0),
        )?)
    }

    fn cleanup_key(self) -> String {
        format!("text_cleanup/{}", self.id)
    }

    // Entry numbers are positive. Zero records a completed walk even
    // after DROP, while a missing cursor starts at the newest entry.
    fn cleanup_cursor(self, db: &Connection) -> Result<i64> {
        Ok(db
            .query_row(
                "SELECT v FROM meta WHERE k=?",
                [self.cleanup_key()],
                |row| row.get::<_, [u8; 8]>(0),
            )
            .optional()?
            .map_or(i64::MAX, i64::from_le_bytes))
    }

    /// Erases one batch of postings or reconciles orphaned entry numbers.
    /// Keep the FTS5 configuration and structure records until DROP can
    /// reopen the contentless table even after a crash during teardown.
    pub(crate) fn purge(
        self,
        db: &Connection,
        mut limit: usize,
        schemas: &BTreeMap<RelationKey, Schema>,
    ) -> Result<bool> {
        db.pragma_update(None, "secure_delete", true)?;
        if !self.has_storage(db)? {
            if self.format(db)? != Some(State::Inactive) {
                return Ok(true);
            }
            return self.reconcile_numbers(db, limit, schemas);
        }
        let table = self.table();
        for (name, keys, predicate) in [
            (format!("{table}_data"), "id", "id > 10"),
            (format!("{table}_idx"), "segid,term", "1"),
            (format!("{table}_docsize"), "id", "1"),
            ("search_members".into(), "idx,n", "idx=?1"),
            (
                "search_presence".into(),
                "idx,vals,existence,conf",
                "idx=?1",
            ),
            (
                "search_term_stats".into(),
                "part,term",
                "part IN (SELECT part FROM search_parts WHERE idx=?1)",
            ),
            (
                "search_stats".into(),
                "part,field",
                "part IN (SELECT part FROM search_parts WHERE idx=?1)",
            ),
            ("search_parts".into(), "part", "idx=?1"),
            ("text_classes".into(), "n", "idx=?1"),
        ] {
            if name == "text_classes"
                && !db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='text_classes')",
                    [],
                    |r| r.get::<_, bool>(0),
                )?
            {
                continue;
            }
            let sql = format!(
                "DELETE FROM {name} WHERE ({keys}) IN
                 (SELECT {keys} FROM {name} WHERE {predicate} LIMIT ?2)"
            );
            limit -= db.execute(&sql, params![self.id, limit])?;
            if limit == 0 {
                return Ok(false);
            }
        }
        if !self.reconcile_numbers(db, limit, schemas)? {
            return Ok(false);
        }
        fts5::register(db)?;
        db.execute_batch(&format!("DROP TABLE {table}"))?;
        Ok(true)
    }

    /// A prior cleanup may already have removed the membership. Walk the
    /// number table backwards so new appends cannot prolong retirement.
    fn reconcile_numbers(
        self,
        db: &Connection,
        limit: usize,
        schemas: &BTreeMap<RelationKey, Schema>,
    ) -> Result<bool> {
        let through = self.cleanup_cursor(db)?;
        if through == 0 {
            return Ok(true);
        }
        let mut select = db.prepare_cached(
            "SELECT n, relation, id, EXISTS (
                SELECT 1 FROM search_members m WHERE m.n=search_rows.n AND
                (m.idx<0 OR EXISTS (
                    SELECT 1 FROM search_formats f WHERE f.idx=m.idx AND f.ready>=0)))
             FROM search_rows WHERE n<=? ORDER BY n DESC LIMIT ?",
        )?;
        let rows = select
            .query_map(params![through, limit], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, u32>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        'numbers: for (n, relation, id, shared) in &rows {
            if *shared {
                continue;
            }
            // Numbers are shared across lineages with the same relation ID.
            for (&source, schema) in schemas {
                if source.relation.0 == *relation
                    && db
                        .prepare_cached(&format!(
                            "SELECT 1 FROM {} WHERE id=?",
                            schema.table(source)
                        ))?
                        .exists([id])?
                {
                    continue 'numbers;
                }
            }
            db.prepare_cached("DELETE FROM search_rows WHERE n=?")?
                .execute([n])?;
        }
        let next = if rows.len() == limit {
            rows[limit - 1].0 - 1
        } else {
            0
        };
        db.execute(
            "INSERT OR REPLACE INTO meta(k,v) VALUES (?,?)",
            params![self.cleanup_key(), next.to_le_bytes()],
        )?;
        Ok(next == 0)
    }
}

impl Writer<'_> {
    /// Creates an empty ready index in the current batch.
    pub fn create_text_index(&self, index: Index) -> Result<()> {
        self.write_op(|db| db.run(|connection| index.create(connection, true)))
    }

    /// Starts rebuilding an index. Until finished, the caller uses the scan
    /// evaluator. The caller can populate it through multiple bounded batches.
    pub fn begin_text_rebuild(&self, index: Index) -> Result<()> {
        self.finish_text_appends()?;
        self.write_op(|db| {
            db.run(|connection| {
                fts5::register(connection)?;
                connection.execute_batch(SCHEMA)?;
                index.clear(connection)?;
                index.create(connection, false)?;
                self.reset_text_merge(index.id, None);
                Ok(())
            })
        })
    }

    /// Publishes an index after its rebuild and any catch-up writes finish.
    pub fn finish_text_rebuild(&self, index: Index) -> Result<()> {
        self.write_op(|db| {
            db.run(|connection| {
                let changed = connection.execute(
                    "UPDATE search_formats SET ready = 1
                     WHERE idx = ? AND fields = ? AND format = ? AND sqlite = ? AND ready = 0",
                    params![index.id, index.fields, FORMAT, sqlite_version()],
                )?;
                if changed != 1 {
                    if index.format(connection)? == Some(State::Inactive) {
                        return Err(Error::TextIndexRetired);
                    }
                    return Err(Error::Format(
                        "Text search rebuild is absent or out of date",
                    ));
                }
                Ok(())
            })
        })
    }

    /// Applies a projected source-row transition (None means filtered out or absent).
    pub fn change_text_index(
        &self,
        index: Index,
        old: Option<&Document<'_>>,
        new: Option<&Document<'_>>,
    ) -> Result<()> {
        // Descending row numbers can flush a segment on every insert.
        // Check the current directory inside the row transaction, even when
        // this site has no turn in the shared maintenance budget.
        let state = self.write_op(|db| db.run(|c| index.state(c)))?;
        if state != State::Inactive
            && let Some(left) = self.posting_budget.get()
        {
            let fields = old.into_iter().chain(new).flat_map(|row| row.fields);
            let left = fields.fold(left, |n, text| n.saturating_sub(text.index_key().len()));
            self.posting_budget.set(Some(left));
            if left == 0 {
                self.start_text_reset(index)?;
                if let Some(row) = old.or(new) {
                    self.change_text_number(row.key, new.is_some())?;
                }
                return Ok(());
            }
        }
        if state == State::Inactive
            || matches!(
                self.write_op(|db| db.run(|c| index.structure(c, RETIRE_SEGMENTS)))?,
                TextMaintenance::Retire
            )
        {
            if state != State::Inactive {
                self.unpublish_text_site(index)?;
            }
            if let Some(row) = old.or(new) {
                self.change_text_number(row.key, new.is_some())?;
            }
            return Ok(());
        }
        if old.is_some() {
            self.finish_text_appends()?;
        }
        self.write_op(|db| {
            db.run(|connection| {
                if let Some(indices) = self.text_appends.borrow_mut().as_mut()
                    && let std::collections::btree_map::Entry::Vacant(slot) =
                        indices.entry(index.id)
                    && new.is_some()
                {
                    index.append_only(connection, true)?;
                    slot.insert(index);
                }
                if index.change(connection, state, old, new)? {
                    self.queue_text_merge(index, state == State::Building);
                }
                Ok(())
            })
        })
    }

    /// Keeps SEARCH-46 entry order for scans while the retired site's
    /// posting tables drain. Other live indexes can share a row number.
    pub fn change_text_number(&self, key: &super::RowKey, present: bool) -> Result<()> {
        self.write_op(|db| {
            if present {
                db.execute(
                    "INSERT OR IGNORE INTO search_rows(relation,id) VALUES (?,?)",
                    params![key.relation,key.id],
                )?;
            } else {
                db.execute(
                    "DELETE FROM search_rows WHERE relation=? AND id=? AND NOT EXISTS (
                        SELECT 1 FROM search_members m WHERE m.n=search_rows.n AND
                        (m.idx<0 OR EXISTS(SELECT 1 FROM search_formats f WHERE f.idx=m.idx AND f.ready=1)))",
                    params![key.relation,key.id],
                )?;
            }
            Ok(())
        })
    }

    /// Flushes pending inserts before any replacement, removal or commit.
    pub(crate) fn finish_text_appends(&self) -> Result<()> {
        if let Some(indices) = self.text_appends.take() {
            self.write_op(|db| {
                db.run(|connection| {
                    for index in indices.into_values() {
                        index.append_only(connection, false)?;
                    }
                    Ok(())
                })
            })?;
        }
        Ok(())
    }
}

// The pinned FTS5 structure starts with a four-byte cookie, followed
// by SQLite varints. Each level lists its merge inputs and segment count,
// then the ID and first and last leaf of each segment.
fn maintenance(block: &[u8], minimum: u64) -> Option<TextMaintenance> {
    let mut bytes = block.get(4..)?.iter().copied();
    let mut varint = || {
        let mut n = 0_u64;
        for _ in 0..8 {
            let byte = bytes.next()?;
            n = (n << 7) | u64::from(byte & 127);
            if byte < 128 {
                return Some(n);
            }
        }
        Some((n << 8) | u64::from(bytes.next()?))
    };
    let levels = varint()?;
    let total = varint()?;
    if total >= RETIRE_SEGMENTS {
        return Some(TextMaintenance::Retire);
    }
    if total < minimum {
        return Some(TextMaintenance::Idle);
    }
    varint()?; // Write counter.
    for _ in 0..levels {
        let merging = varint()?;
        let segments = varint()?;
        if merging != 0 || segments >= USER_MERGE {
            return Some(TextMaintenance::Merge(total));
        }
        for _ in 0..segments * 3 {
            varint()?;
        }
    }
    Some(TextMaintenance::Idle)
}

impl Index {
    // FTS5 stores its level directory in record 10. A healthy level may
    // have USER_MERGE - 1 segments, so total count alone cannot tell us
    // whether the merge command would do any work.
    pub(crate) fn maintenance(self, db: &Connection) -> Result<TextMaintenance> {
        match self.format(db)? {
            None => return Ok(TextMaintenance::Idle),
            Some(State::Inactive) => {
                return Ok(if self.has_storage(db)? || self.cleanup_cursor(db)? != 0 {
                    TextMaintenance::Cleanup
                } else {
                    TextMaintenance::Idle
                });
            }
            _ => {}
        }
        self.structure(db, 0)
    }

    fn structure(self, db: &Connection, minimum: u64) -> Result<TextMaintenance> {
        let block: Vec<u8> = db
            .prepare_cached(&format!(
                "SELECT block FROM {}_data WHERE id=10",
                self.table()
            ))?
            .query_row([], |r| r.get(0))?;
        // Let SQLite handle unfamiliar structure records.
        Ok(maintenance(&block, minimum).unwrap_or(if minimum == 0 {
            TextMaintenance::Merge(SEGMENT_PRESSURE)
        } else {
            TextMaintenance::Idle
        }))
    }

    // Positive steps resume the current level merge. A negative step would
    // regroup every segment for a full optimization on each invocation.
    pub(crate) fn merge(self, db: &Connection, pages: i32) -> Result<bool> {
        fts5::register(db)?;
        db.pragma_update(None, "secure_delete", true)?;
        let table = self.table();
        let before = db.total_changes();
        db.execute(
            &format!("INSERT INTO {table}({table}, rank) VALUES('merge', ?)"),
            [pages],
        )?;
        // The command itself counts as one change even with no eligible level.
        Ok(db.total_changes() - before >= 2)
    }

    // FTS5 probes older segments for possible deletes even on pure inserts
    // with long position lists. A fresh membership has no postings to erase.
    // Changing the setting flushes the previous mode's pending postings.
    // SQLite page erasure stays on throughout the transaction.
    fn append_only(self, db: &Connection, enable: bool) -> Result<()> {
        fts5::register(db)?;
        let table = self.table();
        db.execute(
            &format!("INSERT INTO {table}({table}, rank) VALUES('secure-delete', ?)"),
            [!enable],
        )?;
        Ok(())
    }

    fn create(self, db: &Connection, ready: bool) -> Result<()> {
        self.validate()?;
        fts5::register(db)?;
        db.pragma_update(None, "secure_delete", true)?;
        db.execute_batch(SCHEMA)?;
        let table = self.table();
        let fields = (1..=self.fields)
            .map(|n| format!("f_{n}"))
            .collect::<Vec<_>>();
        db.execute(
            "INSERT INTO search_formats VALUES (?, ?, ?, ?, ?)",
            params![self.id, self.fields, FORMAT, sqlite_version(), ready],
        )?;
        // Automatic merge work scales with both the flush size and the
        // number of levels. Secure deletion also dirties consumed pages.
        // Reserve the row transaction's WAL budget for the rows themselves.
        db.execute_batch(&format!(
            "CREATE VIRTUAL TABLE {table} USING fts5(
                {}, content = '', detail = 'full', tokenize = 'core'
            );
            INSERT INTO {table}({table}, rank) VALUES('automerge', 0);
            INSERT INTO {table}({table}, rank) VALUES('usermerge', {USER_MERGE});
            INSERT INTO {table}({table}, rank) VALUES('crisismerge', 1999);
            INSERT INTO {table}({table}, rank) VALUES('secure-delete', 1);",
            fields.join(", ")
        ))?;
        Ok(())
    }

    fn clear(self, db: &Connection) -> Result<()> {
        db.pragma_update(None, "secure_delete", true)?;
        db.execute_batch(&format!("DROP TABLE IF EXISTS {};", self.table()))?;
        db.execute("DELETE FROM meta WHERE k=?", [self.cleanup_key()])?;
        // Entry order is durable even while the last site is being rebuilt.
        db.execute(
            "DELETE FROM search_term_stats WHERE part IN (SELECT part FROM search_parts WHERE idx = ?)",
            [self.id],
        )?;
        db.execute("DELETE FROM search_members WHERE idx = ?", [self.id])?;
        db.execute(
            "DELETE FROM search_stats WHERE part IN (SELECT part FROM search_parts WHERE idx = ?)",
            [self.id],
        )?;
        db.execute("DELETE FROM search_parts WHERE idx = ?", [self.id])?;
        db.execute("DELETE FROM search_presence WHERE idx = ?", [self.id])?;
        db.execute("DELETE FROM search_formats WHERE idx = ?", [self.id])?;
        Ok(())
    }

    fn state(self, db: &Connection) -> Result<State> {
        self.format(db)?
            .ok_or(Error::Format("Text search index needs a rebuild"))
    }

    pub(super) fn format(self, db: &Connection) -> rusqlite::Result<Option<State>> {
        db.prepare_cached(
            "SELECT ready FROM search_formats
             WHERE idx = ? AND (ready IN (-2,-1) OR (fields = ? AND format = ? AND sqlite = ?))",
        )?
        .query_row(
            params![self.id, self.fields, FORMAT, sqlite_version()],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map(|ready| match ready {
            Some(-2 | -1) => Some(State::Inactive),
            Some(0) => Some(State::Building),
            Some(1) => Some(State::Ready),
            _ => None,
        })
    }

    // Returns whether the change added postings that may need merging.
    fn change(
        self,
        db: &Connection,
        state: State,
        old: Option<&Document<'_>>,
        new: Option<&Document<'_>>,
    ) -> Result<bool> {
        let Some(key) = old.or(new).map(|row| row.key) else {
            return Ok(false);
        };
        self.validate()?;
        if old
            .into_iter()
            .chain(new)
            .any(|row| row.key != key || row.fields.len() != self.fields)
        {
            return Err(Error::Format(
                "Text search row has a mismatched identity or field count",
            ));
        }
        if old.is_none() {
            // A rebuild can have numbered the row already. Even an ignored
            // insert advances SQLite's sequence on each restart.
            let insert = if state == State::Building {
                "INSERT INTO search_rows(relation, id)
                 SELECT ?1, ?2 WHERE NOT EXISTS (
                     SELECT 1 FROM search_rows WHERE relation = ?1 AND id = ?2)"
            } else {
                "INSERT OR IGNORE INTO search_rows(relation, id) VALUES (?, ?)"
            };
            db.prepare_cached(insert)?
                .execute(params![key.relation, key.id])?;
        }
        let number = db
            .prepare_cached("SELECT n FROM search_rows WHERE relation = ? AND id = ?")?
            .query_row(params![key.relation, key.id], |row| row.get(0))?;
        if let (Some(old), Some(new)) = (old, new)
            && old.contribution == new.contribution
            && old.existence == new.existence
            && old.equality == new.equality
            && old.tested == new.tested
            && old.fields == new.fields
        {
            if old.position != new.position {
                let part = self.part(db, old)?;
                let changed = db
                    .prepare_cached(
                        "UPDATE search_members SET position = ?1
                     WHERE idx = ?2 AND n = ?3 AND part = ?4 AND existence = ?5 AND position = ?6",
                    )?
                    .execute(params![
                        new.position.to_be_bytes(),
                        self.id,
                        number,
                        part,
                        old.existence,
                        old.position.to_be_bytes()
                    ])?;
                if changed != 1 {
                    return Err(Error::Format("Prior text search membership does not match"));
                }
            }
            return Ok(false);
        }

        fts5::register(db)?;
        db.pragma_update(None, "secure_delete", true)?;
        if let Some(old) = old {
            let part = self.part(db, old)?;
            let removed = db
                .prepare_cached(
                    "DELETE FROM search_members
                 WHERE idx = ? AND n = ? AND part = ? AND existence = ? AND position = ?",
                )?
                .execute(params![
                    self.id,
                    number,
                    part,
                    old.existence,
                    old.position.to_be_bytes()
                ])?;
            if removed != 1 {
                return Err(Error::Format("Prior text search membership does not match"));
            }
            self.postings(db, part, number, old, -1)?;
            db.prepare_cached("DELETE FROM search_stats WHERE part = ? AND n_rows = 0")?
                .execute([part])?;
            db.prepare_cached(
                "DELETE FROM search_parts WHERE part = ?
                 AND NOT EXISTS (SELECT 1 FROM search_stats WHERE part = ?)",
            )?
            .execute([part, part])?;
        }
        if let Some(new) = new {
            db.prepare_cached(
                "INSERT OR IGNORE INTO search_parts(idx, conf, vals) VALUES (?, ?, ?)",
            )?
            .execute(params![self.id, new.contribution, new.equality])?;
            let part = self.part(db, new)?;
            db.prepare_cached("INSERT INTO search_members VALUES (?, ?, ?, ?, ?)")?
                .execute(params![
                    self.id,
                    number,
                    part,
                    new.existence,
                    new.position.to_be_bytes()
                ])?;
            self.postings(db, part, number, new, 1)?;
        } else if state == State::Ready {
            // Draining a partial build removes postings, while the source
            // row retains its number throughout the rebuild.
            db.prepare_cached(
                "DELETE FROM search_rows WHERE n = ?1
                 AND NOT EXISTS (SELECT 1 FROM search_members m WHERE n = ?1
                    AND (idx < 0 OR EXISTS(SELECT 1 FROM search_formats f WHERE f.idx=m.idx AND ready=1)))",
            )?
            .execute([number])?;
        }
        Ok(new.is_some())
    }

    fn part(self, db: &Connection, row: &Document<'_>) -> rusqlite::Result<i64> {
        db.prepare_cached("SELECT part FROM search_parts WHERE idx = ? AND conf = ? AND vals = ?")?
            .query_row(params![self.id, row.contribution, row.equality], |row| {
                row.get(0)
            })
    }

    fn postings(
        self,
        db: &Connection,
        part: i64,
        number: i64,
        row: &Document<'_>,
        direction: i64,
    ) -> Result<()> {
        let table = self.table();
        let columns = (1..=self.fields)
            .map(|index| format!("f_{index}"))
            .collect::<Vec<_>>();
        let arguments = vec!["CAST(? AS TEXT)"; self.fields].join(", ");
        let (command, prefix) = if direction == 1 {
            (String::new(), "")
        } else {
            (format!("{table}, "), "'delete', ")
        };
        let sql = format!(
            "INSERT INTO {table}({command}rowid, {}) VALUES ({prefix}?, {arguments})",
            columns.join(", ")
        );
        let header = fts5::header(part);
        let mut values = vec![Value::Integer(number)];
        // RETURNING takes a statement savepoint that flushes pending FTS5
        // postings. Check the new totals in the update predicate so inserts
        // can share a segment until the transaction syncs.
        let mut stats = db.prepare_cached(if direction > 0 {
            "INSERT INTO search_stats VALUES (?1, ?2, 1, ?3)
             ON CONFLICT (part, field) DO UPDATE SET n_rows = n_rows + 1, n_tokens = n_tokens + ?3
             WHERE n_rows >= 0 AND n_tokens >= 0"
        } else {
            "UPDATE search_stats SET n_rows = n_rows - 1, n_tokens = n_tokens - ?3
             WHERE part = ?1 AND field = ?2 AND n_rows >= 1 AND n_tokens >= ?3
             AND (n_rows > 1 OR n_tokens = ?3)"
        })?;
        let mut distinct = BTreeSet::new();
        for (field, text) in row.fields.iter().enumerate() {
            let tokens = tokenize::tokenize(text, &mut Fuel::new(u64::MAX))
                .map_err(|_| Error::Format("Cannot tokenize text search field"))?;
            let length = i64::try_from(tokens.len())
                .map_err(|_| Error::Format("Text search field is too large"))?;
            // Prefix counts come from postings. Only exact query terms
            // need a document frequency in this table.
            distinct.extend(
                tokens
                    .into_iter()
                    .map(|token| token.term)
                    .filter(|term| term.len() <= MAX_TERM_BYTES),
            );
            if stats.execute(params![part, field, length])? != 1 {
                return Err(Error::Format(
                    "Text search statistics do not match the prior row",
                ));
            }
            let mut bytes = Vec::with_capacity(header.len() + text.index_key().len());
            bytes.extend_from_slice(header.as_bytes());
            bytes.extend_from_slice(text.index_key());
            values.push(Value::Blob(bytes));
        }
        // A document contributes once per word across all its fields.
        let mut frequency = db.prepare_cached(if direction > 0 {
            "INSERT INTO search_term_stats VALUES (?, ?, 1)
             ON CONFLICT(part, term) DO UPDATE SET df = df + 1"
        } else {
            "UPDATE search_term_stats SET df = df - 1 WHERE part = ? AND term = ? AND df > 0"
        })?;
        for term in distinct {
            if frequency.execute(params![part, term])? != 1 {
                return Err(Error::Format("Invalid search document frequency"));
            }
            if direction < 0 {
                db.prepare_cached(
                    "DELETE FROM search_term_stats WHERE part = ? AND term = ? AND df = 0",
                )?
                .execute(params![part, term])?;
            }
        }
        db.prepare_cached(&sql)?
            .execute(params_from_iter(&values))?;
        let part = (row.equality, row.contribution);
        let tested = row.tested.iter().map(|(vals, class)| (&**vals, *class));
        for (vals, class) in std::iter::once(part).chain(tested) {
            db.prepare_cached(
                "INSERT INTO search_presence VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (idx, vals, existence, conf)
                 DO UPDATE SET n_rows = n_rows + ?5",
            )?
            .execute(params![self.id, vals, row.existence, class, direction])?;
            if direction < 0 {
                db.prepare_cached(
                    "DELETE FROM search_presence WHERE idx = ? AND vals = ? AND existence = ?
                     AND conf = ? AND n_rows = 0",
                )?
                .execute(params![self.id, vals, row.existence, class])?;
            }
        }
        Ok(())
    }
}
