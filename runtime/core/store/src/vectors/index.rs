//! Writes derived vector keys in the source transaction. Text and vector
//! memberships share row numbers, including across independent rebuilds.

use commonfabric_core_oplib::vector::{Metric, Vector};
use rusqlite::{Connection, OptionalExtension, params};

use crate::binding::{Error, Result, Writer};

use super::{Entry, Index};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS search_rows (
    n INTEGER PRIMARY KEY AUTOINCREMENT, relation INTEGER NOT NULL, id BLOB NOT NULL,
    UNIQUE (relation, id)
);
CREATE TABLE IF NOT EXISTS search_parts (
    part INTEGER PRIMARY KEY, idx INTEGER NOT NULL, conf INTEGER NOT NULL,
    vals BLOB NOT NULL, UNIQUE (idx, conf, vals)
);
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
CREATE INDEX IF NOT EXISTS vector_presence_class ON search_presence (idx,conf,vals) WHERE idx<0;
CREATE TABLE IF NOT EXISTS vector_sites (
    idx INTEGER PRIMARY KEY, cosine INTEGER NOT NULL, ready INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS vector_origins (
    origin INTEGER PRIMARY KEY, idx INTEGER NOT NULL, source TEXT NOT NULL,
    dimension INTEGER NOT NULL, UNIQUE(idx,source,dimension)
);";

impl Writer<'_> {
    /// Installs an empty site. Origins are allocated on the first eligible key.
    pub fn create_vector_index(&self, index: Index) -> Result<()> {
        self.write_op(|db| db.run(|db| index.create(db, true)))
    }

    /// Installs a site for bounded backfill. A plan upgrade can populate a
    /// fresh site alongside the active one before switching readers.
    pub fn begin_vector_rebuild(&self, index: Index) -> Result<()> {
        self.write_op(|db| db.run(|db| index.create(db, false)))
    }

    /// Publishes a backfilled site atomically with its last catch-up batch.
    pub fn finish_vector_rebuild(&self, index: Index) -> Result<()> {
        self.write_op(|db| {
            if db.execute(
                "UPDATE vector_sites SET ready=1 WHERE idx=? AND cosine=? AND ready=0",
                params![index.site(), index.metric == Metric::Cosine],
            )? != 1
            {
                return Err(Error::Format("Missing vector rebuild"));
            }
            Ok(())
        })
    }

    /// Applies a transition between the exact projections before and after
    /// a row change. An error poisons the enclosing batch.
    pub fn change_vector_index(
        &self,
        index: Index,
        old: Option<&Entry>,
        new: Option<&Entry>,
    ) -> Result<()> {
        self.write_op(|db| db.run(|db| index.change(db, old, new)))
    }
}

impl Index {
    // Text sites use unsigned IDs. Negative IDs give vector sites a disjoint
    // namespace while keeping search_rows live for either kind of membership.
    pub(super) fn site(self) -> i64 {
        -1 - i64::from(self.id)
    }

    fn create(self, db: &Connection, ready: bool) -> Result<()> {
        db.execute_batch(SCHEMA)?;
        db.execute(
            "INSERT INTO vector_sites VALUES(?,?,?)",
            params![self.site(), self.metric == Metric::Cosine, ready],
        )?;
        Ok(())
    }

    pub(super) fn ready(self, db: &Connection) -> rusqlite::Result<Option<bool>> {
        db.prepare_cached("SELECT ready FROM vector_sites WHERE idx=? AND cosine=?")?
            .query_row(params![self.site(), self.metric == Metric::Cosine], |r| {
                r.get(0)
            })
            .optional()
    }

    pub(super) fn origin(self, db: &Connection, key: &Vector) -> rusqlite::Result<Option<i64>> {
        db.prepare_cached(
            "SELECT origin FROM vector_origins WHERE idx=? AND source=? AND dimension=?",
        )?
        .query_row(
            params![self.site(), key.source(), key.components().len()],
            |r| r.get(0),
        )
        .optional()
    }

    pub(super) fn table(self, origin: i64) -> String {
        format!("vectors_{:08x}_{origin:x}", self.id)
    }

    fn ensure_table(self, db: &Connection, key: &Vector) -> Result<String> {
        if let Some(origin) = self.origin(db, key)? {
            return Ok(self.table(origin));
        }
        db.execute(
            "INSERT INTO vector_origins(idx,source,dimension) VALUES(?,?,?)",
            params![self.site(), key.source(), key.components().len()],
        )?;
        // A rowid table lets SQLite keep larger blobs on the leaf page.
        // The separate primary key index still selects each part in row order.
        let table = self.table(db.last_insert_rowid());
        db.execute_batch(&format!(
            "CREATE TABLE {table} (
            part INTEGER NOT NULL, row_n INTEGER NOT NULL, ord BLOB NOT NULL,
            key_label INTEGER NOT NULL, vec BLOB NOT NULL,
            PRIMARY KEY(part, row_n));"
        ))?;
        Ok(table)
    }

    fn change(self, db: &Connection, old: Option<&Entry>, new: Option<&Entry>) -> Result<()> {
        if old.zip(new).is_some_and(|(a, b)| a.row != b.row) || self.ready(db)?.is_none() {
            return Err(Error::Format("Invalid vector site or row transition"));
        }
        // SQLite may relocate cells while splitting a page even on insertion.
        db.pragma_update(None, "secure_delete", true)?;
        if let Some(old) = old {
            if let Some(key) = old.vector(self) {
                self.remove(db, old, key)?;
            }
            self.presence(db, old, -1)?;
        }
        if let Some(new) = new {
            self.presence(db, new, 1)?;
            if let Some(key) = new.vector(self) {
                self.insert(db, new, key)?;
            }
        }
        Ok(())
    }

    /// Counts existence/contribution pairs so strict reads can refuse before
    /// touching vector data, including for undefined and zero-norm keys.
    fn presence(self, db: &Connection, entry: &Entry, delta: i64) -> Result<()> {
        let remaining: i64 = db
            .prepare_cached(
                "INSERT INTO search_presence VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(idx,vals,existence,conf) DO UPDATE SET n_rows=n_rows+?5 RETURNING n_rows",
            )?
            .query_row(
                params![
                    self.site(),
                    entry.equality,
                    entry.existence,
                    entry.contribution,
                    delta
                ],
                |r| r.get(0),
            )?;
        if remaining < 0 {
            return Err(Error::Format("Missing vector presence"));
        }
        if remaining == 1 && delta == 1 {
            db.prepare_cached("INSERT OR IGNORE INTO search_parts(idx,conf,vals) VALUES(?,?,?)")?
                .execute(params![self.site(), entry.contribution, entry.equality])?;
        }
        if remaining == 0 {
            db.prepare_cached(
                "DELETE FROM search_presence WHERE idx=? AND vals=? AND existence=? AND conf=?",
            )?
            .execute(params![
                self.site(),
                entry.equality,
                entry.existence,
                entry.contribution
            ])?;
            db.prepare_cached("DELETE FROM search_parts WHERE idx=?1 AND conf=?2 AND vals=?3
               AND NOT EXISTS (SELECT 1 FROM search_presence WHERE idx<0 AND idx=?1 AND conf=?2 AND vals=?3)")?
                .execute(params![self.site(), entry.contribution, entry.equality])?;
        }
        Ok(())
    }

    fn insert(self, db: &Connection, entry: &Entry, key: &Vector) -> Result<()> {
        let table = self.ensure_table(db, key)?;
        db.prepare_cached("INSERT OR IGNORE INTO search_rows(relation,id) VALUES(?,?)")?
            .execute(params![entry.row.relation, entry.row.id])?;
        let (part, n) = self.location(db, entry)?;
        db.prepare_cached("INSERT INTO search_members VALUES(?,?,?,?,?)")?
            .execute(params![
                self.site(),
                n,
                part,
                entry.existence,
                entry.position.to_be_bytes()
            ])?;
        db.prepare_cached(&format!("INSERT INTO {table} VALUES(?,?,?,?,?)"))?
            .execute(params![
                part,
                n,
                entry.position.to_be_bytes(),
                entry.key_label,
                encode(key)
            ])?;
        Ok(())
    }

    fn location(self, db: &Connection, entry: &Entry) -> Result<(i64, i64)> {
        Ok(db
            .prepare_cached(
                "SELECT part,n FROM search_parts CROSS JOIN search_rows
            WHERE idx=? AND conf=? AND vals=? AND relation=? AND id=?",
            )?
            .query_row(
                params![
                    self.site(),
                    entry.contribution,
                    entry.equality,
                    entry.row.relation,
                    entry.row.id
                ],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
    }

    /// Zeros the old payload at its full length before any replacement,
    /// including moves between parts and changes of origin (SEARCH-29).
    fn remove(self, db: &Connection, entry: &Entry, key: &Vector) -> Result<()> {
        let origin = self
            .origin(db, key)?
            .ok_or(Error::Format("Missing vector origin"))?;
        let table = self.table(origin);
        let (part, n) = self.location(db, entry)?;
        let erased = db
            .prepare_cached(&format!(
                "UPDATE {table} SET vec=zeroblob(length(vec))
             WHERE part=? AND row_n=? AND ord=? AND key_label=? AND vec=?"
            ))?
            .execute(params![
                part,
                n,
                entry.position.to_be_bytes(),
                entry.key_label,
                encode(key)
            ])?;
        if erased != 1 {
            return Err(Error::Format("Prior vector does not match"));
        }
        db.prepare_cached(&format!("DELETE FROM {table} WHERE part=? AND row_n=?"))?
            .execute([part, n])?;
        if db
            .prepare_cached(
                "DELETE FROM search_members WHERE idx=? AND n=? AND part=? AND existence=?",
            )?
            .execute(params![self.site(), n, part, entry.existence])?
            != 1
        {
            return Err(Error::Format("Prior vector membership does not match"));
        }
        db.prepare_cached(
            "DELETE FROM search_rows WHERE n=?1 AND NOT EXISTS
                            (SELECT 1 FROM search_members WHERE n=?1)",
        )?
        .execute([n])?;
        if !db
            .prepare_cached(&format!("SELECT EXISTS(SELECT 1 FROM {table})"))?
            .query_row([], |r| r.get::<_, bool>(0))?
        {
            db.execute_batch(&format!("DROP TABLE {table}"))?;
            db.execute("DELETE FROM vector_origins WHERE origin=?", [origin])?;
        }
        Ok(())
    }
}

fn encode(key: &Vector) -> Vec<u8> {
    key.components()
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}
