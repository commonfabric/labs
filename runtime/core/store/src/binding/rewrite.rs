//! Rewrites a store whose row tables SQLite clusters by identifier, so that
//! its rows lie in the order they were written. The first open does this once.

use std::{
    fs::{self, File},
    io,
    path::Path,
    sync::{Mutex, PoisonError},
    time::Instant,
};

use rusqlite::{OpenFlags, Transaction, TransactionBehavior};

use super::{Database, Error, Result, probe};
use crate::park::lock::{self, SpaceLock};

const CLUSTERED: &str = ") WITHOUT ROWID, STRICT";
const CLUSTERED_ID: &str = "(id BLOB PRIMARY KEY ";

pub(super) fn needed(db: &Database) -> Result<bool> {
    let tables = db.query(
        "SELECT 1 FROM sqlite_schema WHERE type='table' AND sql GLOB '*' || ? LIMIT 1",
        [CLUSTERED],
        |_| Ok(()),
    )?;
    Ok(!tables.is_empty())
}

/// Puts a rewritten copy in the place of the file and returns its lock. One
/// rename does this after the copy is durable, so a crash at any point
/// leaves either file whole.
pub(super) fn replace(db: Database, path: &Path, lock: SpaceLock) -> Result<SpaceLock> {
    // Each copy needs room for a second file. Take that room once.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);

    let next = lock::sidecar(path, "-next");
    remove(&next)?;
    let sizes = db.query(
        "SELECT page_count, page_size FROM pragma_page_count, pragma_page_size",
        [],
        |row| Ok((row.get::<_, u64>(0)?, row.get::<_, u64>(1)?)),
    )?;
    let (pages, page_size) = sizes[0];
    let size = pages * page_size;
    // The copy is smaller than the file. Sorting a large index needs more.
    let needed = size + size / 2;
    let free = probe::free_bytes(path)?;
    #[cfg(all(test, unix))]
    let free = crate::park::fault::wake("disk space").map_or(0, |()| free);
    if free < needed {
        return Err(Error::DiskSpace { needed, free });
    }
    // Leaving WAL mode moves every commit into the file, and fails while
    // another connection still reads it.
    if db.query("PRAGMA journal_mode = DELETE", [], |row| {
        row.get::<_, String>(0)
    })? != ["delete"]
    {
        return Err(Error::Format(
            "Cannot acquire rollback journal for store migration",
        ));
    }
    drop(db);
    // SQLite ignores a failure to delete this file, whose commits the store
    // holds now, and would apply it to the copy that takes the same name. Its
    // removal has to outlast a power failure before the copy is in place.
    remove(&lock::sidecar(path, "-wal"))?;
    let directory = File::open(path.parent().expect("canonical space path"))?;
    directory.sync_all()?;

    eprintln!("Rewriting a space of {} MB", size / 1_000_000);
    let start = Instant::now();
    let replaced = copy(path, &next, page_size).and_then(|()| {
        File::open(&next)?.sync_all()?;
        let (_, copied) = lock::acquire(&next)?;
        #[cfg(all(test, unix))]
        crate::park::fault::crash("before the rewritten file is in place");
        fs::rename(&next, path)?;
        #[cfg(all(test, unix))]
        crate::park::fault::crash("after the rewritten file is in place");
        directory.sync_all()?;
        Ok(copied)
    });
    if replaced.is_err() {
        // The next attempt removes what remains.
        let _ = remove(&next);
    } else {
        eprintln!(
            "Rewrote the space in {:.1} s, to {} MB",
            start.elapsed().as_secs_f64(),
            path.metadata()?.len() / 1_000_000
        );
    }
    drop(lock);
    replaced
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

fn copy(path: &Path, next: &Path, page_size: u64) -> Result<()> {
    // The rows of a clustered table lie in random order. Fetching them one
    // by one takes longer than reading the file once from start to end.
    io::copy(&mut File::open(path)?, &mut io::sink())?;
    // Whoever may not read the store may not read the copy at any time.
    File::create_new(next)?.set_permissions(path.metadata()?.permissions())?;
    let db = Database::open(
        next,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
    )?;
    // Nobody reads this file before it is synced, and a failure discards it.
    db.batch(&format!(
        "PRAGMA page_size = {page_size};
         PRAGMA auto_vacuum = INCREMENTAL;
         PRAGMA journal_mode = OFF;
         PRAGMA synchronous = OFF;
         PRAGMA foreign_keys = OFF;
         PRAGMA main.cache_size = -262144;
         PRAGMA temp.cache_size = -262144;"
    ))?;
    let old = path.to_str().ok_or(Error::Format("Invalid space path"))?;
    db.execute("ATTACH ? AS old", [old])?;
    let tx = Transaction::new_unchecked(&db.db, TransactionBehavior::Deferred)?;
    let tables = db.query(
        "SELECT name, sql FROM old.sqlite_schema
         WHERE type='table' AND rootpage<>0 AND name NOT GLOB 'sqlite_*' ORDER BY rowid",
        [],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    for (table, sql) in tables {
        let Some(row_table) = sql.strip_suffix(CLUSTERED) else {
            db.batch(&sql)?;
            fill(&db, &table, &format!("old.\"{table}\" NOT INDEXED"))?;
            continue;
        };
        let (_, columns) = row_table
            .split_once(CLUSTERED_ID)
            .ok_or(Error::Format("Unexpected row table schema"))?;
        db.batch(&format!(
            "CREATE TABLE {table} (id BLOB NOT NULL PRIMARY KEY {columns}) STRICT;
             CREATE TEMP TABLE written (n INTEGER PRIMARY KEY, written_id BLOB);
             INSERT INTO temp.written (written_id)
                 SELECT id FROM old.{table} ORDER BY part, version, id;"
        ))?;
        let ordered = format!("temp.written CROSS JOIN old.{table} ON id = written_id ORDER BY n");
        fill(&db, &table, &ordered)?;
        db.batch("DROP TABLE temp.written")?;
        #[cfg(all(test, unix))]
        {
            crate::park::fault::crash("during the rewrite");
            crate::park::fault::wake("rewrite")?;
        }
    }
    // An index on a clustered table ends with the identifier even if its
    // definition does not name it.
    let indexes = db.query(
        "SELECT i.sql, t.sql GLOB '*' || ? AND NOT EXISTS (
             SELECT 1 FROM pragma_index_xinfo(i.name, 'old') WHERE name='id' AND key)
         FROM old.sqlite_schema AS i
         JOIN old.sqlite_schema AS t ON t.type='table' AND t.name=i.tbl_name
         WHERE i.type='index' AND i.sql IS NOT NULL ORDER BY i.rowid",
        [CLUSTERED],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?)),
    )?;
    for (sql, implicit) in indexes {
        db.batch(&if implicit { name_id(&sql)? } else { sql })?;
    }
    // SQLite creates this table with the first one that needs it, and does
    // not count the numbers of rows that are gone.
    let sequences = "SELECT 1 FROM old.sqlite_schema WHERE name='sqlite_sequence'";
    if !db.query(sequences, [], |_| Ok(()))?.is_empty() {
        db.batch(
            "DELETE FROM main.sqlite_sequence;
             INSERT INTO main.sqlite_sequence SELECT * FROM old.sqlite_sequence;",
        )?;
    }
    // A virtual table has no pages of its own, only this definition.
    db.batch(
        "PRAGMA writable_schema = ON;
         INSERT INTO main.sqlite_schema SELECT * FROM old.sqlite_schema
             WHERE type IN ('view','trigger') OR (type='table' AND rootpage=0);
         PRAGMA writable_schema = OFF;",
    )?;
    Ok(tx.commit()?)
}

/// Copies the rows of a table from the old file, in the order of the source.
fn fill(db: &Database, table: &str, source: &str) -> Result<()> {
    // SQLite computes the hidden columns.
    let columns = db
        .query(
            "SELECT name FROM pragma_table_xinfo(?, 'old') WHERE hidden=0 ORDER BY cid",
            [table],
            |row| Ok(format!("\"{}\"", row.get::<_, String>(0)?)),
        )?
        .join(", ");
    let copied = db.execute(
        &format!("INSERT INTO main.\"{table}\" ({columns}) SELECT {columns} FROM {source}"),
        [],
    )?;
    // SQLite reports a damaged row or index only where a check fails, and
    // otherwise skips it. The old file is the only place to repair it from.
    // The first count reads the smallest index, and the second the table.
    let expected = db.query(
        &format!(
            "SELECT count(*) FROM old.\"{table}\"
             UNION ALL SELECT count(*) FROM old.\"{table}\" NOT INDEXED"
        ),
        [],
        |row| row.get::<_, usize>(0),
    )?;
    if expected != [copied, copied] {
        return Err(Error::Sqlite(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            Some(format!(
                "Copied {copied} rows of {table}, whose index holds {} and whose table holds {}",
                expected[0], expected[1]
            )),
        )));
    }
    Ok(())
}

/// Adds the identifier as the last column of an index definition.
fn name_id(sql: &str) -> Result<String> {
    let (columns, condition) = match sql.split_once(") WHERE ") {
        Some((columns, condition)) => (columns, format!(" WHERE {condition}")),
        None => (
            sql.strip_suffix(')')
                .ok_or(Error::Format("Unexpected row index schema"))?,
            String::new(),
        ),
    };
    Ok(format!("{columns}, id){condition}"))
}
