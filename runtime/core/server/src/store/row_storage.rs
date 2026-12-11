//! Canonical row binding for legacy JSON rows and typed ballot relations.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde_json::{Map, Value};

use crate::{Failure, Result};

use super::mixed_rows;

pub(super) const TEXT_SCHEMA_VERSION: u32 = 3;
pub(super) const TYPED_SCHEMA_VERSION: u32 = 4;
pub(super) const ATTACHMENTS_SCHEMA_VERSION: u32 = 5;
pub(super) const ITEM_ARCHIVE_SCHEMA_VERSION: u32 = 6;

pub(super) fn install(db: &Connection) -> Result<()> {
    super::locked_text::install_schema(db)?;
    super::locked_primitive::install_schema(db)?;
    mixed_rows::install_schema(db)?;
    super::append_order::install(db)?;
    refresh_view(db)
}

/// Both backing layouts enforce that only one can own a logical row key.
/// The caller supplies locked physical identifiers, never event input.
pub(super) fn install_single_copy_guards(
    db: &Connection,
    workload: &str,
    relation: &str,
    table: &str,
    retained: bool,
) -> Result<()> {
    let identity = if retained {
        relation.to_owned()
    } else {
        super::hash(format!("{workload}\0{relation}").as_bytes())
    };
    let workload = super::locked_primitive::literal(workload);
    let relation = super::locked_primitive::literal(relation);
    db.execute_batch(&format!(
        "CREATE TRIGGER IF NOT EXISTS typed_{identity}_insert BEFORE INSERT ON {table}
         WHEN EXISTS (SELECT 1 FROM rows WHERE workload={workload} AND relation={relation}
                      AND scope=new.scope AND row_key=new.row_key)
         BEGIN SELECT RAISE(ABORT,'Row key already stored as JSON'); END;
         CREATE TRIGGER IF NOT EXISTS typed_{identity}_key_update BEFORE UPDATE OF scope,row_key ON {table}
         WHEN EXISTS (SELECT 1 FROM rows WHERE workload={workload} AND relation={relation}
                      AND scope=new.scope AND row_key=new.row_key)
         BEGIN SELECT RAISE(ABORT,'Row key already stored as JSON'); END;
         CREATE TRIGGER IF NOT EXISTS json_{identity}_insert BEFORE INSERT ON rows
         WHEN new.workload={workload} AND new.relation={relation}
         AND EXISTS (SELECT 1 FROM {table} WHERE scope=new.scope AND row_key=new.row_key)
         BEGIN SELECT RAISE(ABORT,'Row key already stored in typed columns'); END;
         CREATE TRIGGER IF NOT EXISTS json_{identity}_key_update BEFORE UPDATE OF workload,scope,relation,row_key ON rows
         WHEN new.workload={workload} AND new.relation={relation}
         AND EXISTS (SELECT 1 FROM {table} WHERE scope=new.scope AND row_key=new.row_key)
         BEGIN SELECT RAISE(ABORT,'Row key already stored in typed columns'); END;",
    ))?;
    Ok(())
}

pub(super) fn refresh_view(db: &Connection) -> Result<()> {
    let mut view = String::from(
        "CREATE VIEW row_values AS SELECT workload,scope,relation,row_key,body FROM rows",
    );
    view.push_str(&mixed_rows::projection(db)?);
    view.push_str(&super::locked_text::projection(db)?);
    view.push_str(&super::locked_primitive::projection(db)?);
    let existing: Option<String> = db
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE type='view' AND name='row_values'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if existing.as_deref() != Some(view.as_str()) {
        let replace = format!("DROP VIEW IF EXISTS row_values; {view}");
        if db.is_autocommit() {
            let tx = db.unchecked_transaction()?;
            tx.execute_batch(&replace)?;
            tx.commit()?;
        } else {
            db.execute_batch(&replace)?;
        }
    }
    Ok(())
}

pub(super) fn mark_typed(tx: &Transaction<'_>, version: u32) -> Result<()> {
    let current: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current < version {
        tx.pragma_update(None, "user_version", version)?;
    }
    Ok(())
}

pub(super) enum Stored<'a> {
    Json(&'a [u8]),
    LockedText(Vec<(&'a str, &'a [u8])>),
    Primitive(Vec<(&'a str, super::locked_primitive::Primitive<'a>)>),
}

impl Stored<'_> {
    pub(super) fn byte_len(&self) -> usize {
        match self {
            Self::LockedText(fields) => fields.iter().map(|(_, bytes)| bytes.len()).sum(),
            Self::Primitive(fields) => fields.iter().map(|(_, value)| value.byte_len()).sum(),
            Self::Json(bytes) => bytes.len(),
        }
    }

    pub(super) fn decode(self) -> Result<Map<String, Value>> {
        match self {
            Self::LockedText(fields) => fields
                .into_iter()
                .map(|(name, bytes)| {
                    let text = std::str::from_utf8(bytes).map_err(Failure::internal)?;
                    Ok((name.into(), Value::String(text.into())))
                })
                .collect(),
            Self::Primitive(fields) => fields
                .into_iter()
                .map(|(name, value)| Ok((name.into(), value.decode()?)))
                .collect(),
            Self::Json(bytes) => Ok(serde_json::from_slice(bytes)?),
        }
    }
}

fn bytes<'a>(row: &'a Row<'_>, column: usize) -> Result<&'a [u8]> {
    row.get_ref(column)?.as_bytes().map_err(Failure::internal)
}

pub(super) fn text<'a>(row: &'a Row<'_>, column: usize) -> Result<&'a str> {
    row.get_ref(column)?.as_str().map_err(Failure::internal)
}

pub(super) fn seek(
    db: &Connection,
    workload: &str,
    scope: &str,
    relation: &str,
    key: &str,
) -> Result<Option<Map<String, Value>>> {
    if let Some(layout) = mixed_rows::lookup(db, workload, relation)? {
        let mut query = db.prepare_cached(&format!(
            "SELECT {} FROM {} WHERE scope=? AND row_key=?",
            layout.columns(),
            layout.table(),
        ))?;
        let mut rows = query.query(params![scope, key])?;
        if let Some(row) = rows.next()? {
            return layout.read(row, 0)?.decode().map(Some);
        }
    }
    if let Some(layout) = super::locked_text::lookup(db, workload, relation)?
        && let Some(row) = layout.seek(db, scope, key)?
    {
        return Ok(Some(row));
    }
    if let Some(layout) = super::locked_primitive::lookup(db, workload, relation)? {
        return layout.seek(db, workload, scope, key);
    }
    let body: Option<String> = db
        .prepare_cached(
            "SELECT body FROM rows WHERE workload=? AND scope=? AND relation=? AND row_key=?",
        )?
        .query_row(params![workload, scope, relation, key], |row| row.get(0))
        .optional()?;
    body.map(|body| serde_json::from_str(&body).map_err(Into::into))
        .transpose()
}

/// Visits one partition or relation. Returning false stops both SQLite cursors.
pub(super) fn visit(
    db: &Connection,
    workload: &str,
    scope: &str,
    relation: Option<&str>,
    mut read: impl FnMut(&str, &str, Stored<'_>) -> Result<bool>,
) -> Result<bool> {
    let mut legacy = db.prepare_cached(if relation.is_some() {
        "SELECT relation,row_key,body FROM rows WHERE workload=?1 AND scope=?2 AND relation=?3
         ORDER BY row_key"
    } else {
        "SELECT relation,row_key,body FROM rows WHERE workload=?1 AND scope=?2
         ORDER BY relation,row_key"
    })?;
    let mut rows = if let Some(relation) = relation {
        legacy.query(params![workload, scope, relation])?
    } else {
        legacy.query(params![workload, scope])?
    };
    while let Some(row) = rows.next()? {
        if !read(text(row, 0)?, text(row, 1)?, Stored::Json(bytes(row, 2)?))? {
            return Ok(false);
        }
    }
    let mixed = if let Some(relation) = relation {
        mixed_rows::lookup(db, workload, relation)?
            .map(|layout| (relation.to_owned(), layout))
            .into_iter()
            .collect()
    } else {
        mixed_rows::layouts(db, workload)?
    };
    for (name, layout) in mixed {
        let mut query = db.prepare_cached(&format!(
            "SELECT row_key,{} FROM {} WHERE scope=? ORDER BY row_key",
            layout.columns(),
            layout.table(),
        ))?;
        let mut rows = query.query([scope])?;
        while let Some(row) = rows.next()? {
            if !read(&name, text(row, 0)?, layout.read(row, 1)?)? {
                return Ok(false);
            }
        }
    }
    if let Some(relation) = relation {
        if let Some(layout) = super::locked_text::lookup(db, workload, relation)?
            && !layout.visit(db, scope, None, |key, row| read(relation, key, row))?
        {
            return Ok(false);
        }
    } else {
        for (name, layout) in super::locked_text::layouts(db, workload)? {
            if !layout.visit(db, scope, None, |key, row| read(&name, key, row))? {
                return Ok(false);
            }
        }
    }
    if let Some(relation) = relation {
        if let Some(layout) = super::locked_primitive::lookup(db, workload, relation)? {
            return layout.visit(db, workload, scope, |key, row| read(relation, key, row));
        }
    } else {
        for (name, layout) in super::locked_primitive::layouts(db, workload)? {
            if !layout.visit(db, workload, scope, |key, row| read(&name, key, row))? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub(super) fn write(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    relation: &str,
    key: &str,
    row: Option<&Map<String, Value>>,
) -> Result<()> {
    if let Some(layout) = mixed_rows::lookup(tx, workload, relation)? {
        if let Some(row) = row
            && layout.write(tx, workload, relation, scope, key, row)?
        {
            return Ok(());
        }
        let table = layout.table();
        tx.prepare_cached(&format!("DELETE FROM {table} WHERE scope=? AND row_key=?"))?
            .execute(params![scope, key])?;
    }
    if let Some(layout) = super::locked_text::lookup(tx, workload, relation)? {
        if let Some(row) = row
            && layout.write(tx, workload, relation, scope, key, row)?
        {
            return Ok(());
        }
        layout.delete(tx, scope, key)?;
    }
    if let Some(layout) = super::locked_primitive::lookup(tx, workload, relation)? {
        return match row {
            Some(row) => layout.write(tx, workload, scope, key, row),
            None => layout.delete(tx, workload, scope, key),
        };
    }
    if let Some(row) = row {
        write_json(tx, workload, scope, relation, key, row)?;
    } else {
        delete_json(tx, workload, scope, relation, key)?;
    }
    Ok(())
}

pub(super) fn delete_json(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    relation: &str,
    key: &str,
) -> Result<()> {
    tx.prepare_cached(
        "DELETE FROM rows WHERE workload=? AND scope=? AND relation=? AND row_key=?",
    )?
    .execute(params![workload, scope, relation, key])?;
    Ok(())
}

fn write_json(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    relation: &str,
    key: &str,
    row: &Map<String, Value>,
) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO rows(workload,scope,relation,row_key,body) VALUES (?,?,?,?,?)
         ON CONFLICT(workload,scope,relation,row_key) DO UPDATE SET body=excluded.body",
    )?
    .execute(params![
        workload,
        scope,
        relation,
        key,
        serde_json::to_string(row)?
    ])?;
    Ok(())
}

/// An executable upgrade that changes this relation's fields may need to
/// leave the typed layout. Stage its old fields in the common migration
/// representation inside the same upgrade transaction.
pub(super) fn demote_for_upgrade(
    tx: &Transaction<'_>,
    workload: &str,
    relation: &str,
) -> Result<()> {
    if let Some(layout) = mixed_rows::lookup(tx, workload, relation)? {
        let table = layout.table();
        // Removing the old canonical copy first is safe within the transaction.
        // RETURNING buffers affected rows, so migrate bounded batches.
        loop {
            let selected = {
                let mut query = tx.prepare_cached(&format!(
                    "DELETE FROM {table} WHERE (scope,row_key) IN (
                        SELECT scope,row_key FROM {table} ORDER BY scope,row_key LIMIT 256
                     ) RETURNING scope,row_key,{}",
                    layout.columns()
                ))?;
                let mut rows = query.query([])?;
                let mut selected = Vec::new();
                while let Some(row) = rows.next()? {
                    selected.push((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        layout.read(row, 2)?.decode()?,
                    ));
                }
                selected
            };
            if selected.is_empty() {
                break;
            }
            for (scope, key, row) in selected {
                write_json(tx, workload, &scope, relation, &key, &row)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const POLL: &str = "lunch_poll";
    const PERIODIC: &str = "r_1bcc715b5bf902958804e28f2c3ad371db173cdf3e4901914f01cadb67c2ee75";
    const VOTES: &str = "votes";
    const TYPED: &str = "r_d7a893232a360c6b2556614de8a066c2d8eeb618f288caa6fea51d7c64493757";

    fn storage() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "PRAGMA page_size=4096; PRAGMA foreign_keys=ON; PRAGMA user_version=1;
             CREATE TABLE spaces(workload TEXT, scope TEXT, PRIMARY KEY(workload,scope));
             CREATE TABLE rows(
                workload TEXT NOT NULL, scope TEXT NOT NULL, relation TEXT NOT NULL,
                row_key TEXT NOT NULL, body TEXT NOT NULL,
                PRIMARY KEY(workload,scope,relation,row_key),
                FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             );
             INSERT INTO spaces VALUES('lunch_poll','');",
        )
        .unwrap();
        install(&db).unwrap();
        db
    }

    #[test]
    fn period_ballots_store_exact_scalar_columns_and_reopen_the_schema_idempotently() {
        let mut db = storage();
        let schema_version = |db: &Connection| {
            db.pragma_query_value(None, "schema_version", |row| row.get::<_, u32>(0))
                .unwrap()
        };
        let before = schema_version(&db);
        install(&db).unwrap();
        assert_eq!(schema_version(&db), before);

        let relation = "periodVotes";
        let body = json!({"issuer":"stable-actor","optionId":"noodles","color":"yellow","day":20800,"round":3});
        let tx = db.transaction().unwrap();
        write(&tx, POLL, "", relation, "first", body.as_object()).unwrap();
        tx.commit().unwrap();
        let types: String = db.query_row(
            &format!("SELECT typeof(issuer)||','||typeof(option_id)||','||typeof(color)||','||typeof(day)||','||typeof(round) FROM {}", PERIODIC),
            [],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(types, "blob,blob,blob,integer,integer");
        assert_eq!(
            seek(&db, POLL, "", relation, "first").unwrap(),
            body.as_object().cloned()
        );
        let legacy: u32 = db
            .query_row(
                "SELECT count(*) FROM rows WHERE relation='periodVotes'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(legacy, 0);

        let mut visited = 0;
        visit(&db, POLL, "", None, |relation, _, stored| {
            assert_eq!(relation, "periodVotes");
            assert!(matches!(&stored, Stored::Primitive(_)));
            assert_eq!(Value::Object(stored.decode()?), body);
            visited += 1;
            Ok(true)
        })
        .unwrap();
        assert_eq!(visited, 1);
    }

    #[test]
    fn version_fence_is_atomic_with_the_first_typed_write() {
        let mut db = storage();
        let body = json!({"issuer":"stable-actor","optionId":"noodles","color":"green"});
        let version = |db: &Connection| {
            db.pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
                .unwrap()
        };
        assert_eq!(version(&db), 1);
        let failed = db.transaction().unwrap();
        write(&failed, POLL, "", VOTES, "first", body.as_object()).unwrap();
        assert_eq!(version(&failed), mixed_rows::SCHEMA_VERSION);
        failed.rollback().unwrap();
        assert_eq!(version(&db), 1);
        assert!(seek(&db, POLL, "", VOTES, "first").unwrap().is_none());
        let committed = db.transaction().unwrap();
        write(&committed, POLL, "", VOTES, "first", body.as_object()).unwrap();
        committed.commit().unwrap();
        assert_eq!(version(&db), mixed_rows::SCHEMA_VERSION);
    }

    #[test]
    fn relation_cutover_can_change_its_layout_and_roll_back_without_mirrors() {
        let mut db = storage();
        let body = json!({"issuer":"stable-actor","optionId":"noodles","color":"green"});
        let turn = db.transaction().unwrap();
        write(&turn, POLL, "", VOTES, "first", body.as_object()).unwrap();
        turn.commit().unwrap();

        let migration = db.transaction().unwrap();
        demote_for_upgrade(&migration, POLL, VOTES).unwrap();
        let count = |db: &Connection, table: &str| {
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get::<_, u64>(0)
            })
            .unwrap()
        };
        assert_eq!(count(&migration, TYPED), 0);
        assert_eq!(count(&migration, "rows"), 1);
        assert_eq!(
            seek(&migration, POLL, "", VOTES, "first").unwrap(),
            body.as_object().cloned(),
        );
        migration.rollback().unwrap();
        assert_eq!(count(&db, TYPED), 1);
        assert_eq!(count(&db, "rows"), 0);

        let body = json!({"issuer":"stable-actor","optionId":"noodles","color":"green","extra":1});
        let turn = db.transaction().unwrap();
        write(&turn, POLL, "", VOTES, "first", body.as_object()).unwrap();
        turn.commit().unwrap();
        assert_eq!(count(&db, TYPED), 0);
        assert_eq!(count(&db, "rows"), 1);
        assert_eq!(
            seek(&db, POLL, "", VOTES, "first").unwrap(),
            body.as_object().cloned()
        );
    }

    #[test]
    fn typed_ballots_reduce_sqlite_pages_and_skip_json_decodes() {
        let key = |periodic: bool, row: &Value| {
            if periodic {
                json!([row["issuer"], row["optionId"], row["day"], row["round"]]).to_string()
            } else {
                json!([row["issuer"], row["optionId"]]).to_string()
            }
        };
        for relation in ["votes", "periodVotes"] {
            let periodic = relation == "periodVotes";
            for size in [100u32, 1_000, 10_000] {
                let mut measurement = Vec::new();
                for typed in [false, true] {
                    let mut db = storage();
                    let tx = db.transaction().unwrap();
                    for index in 0..size {
                        let actor = format!("f0a01000-c012-4fd1-8c23-{index:012}");
                        let mut row = json!({"issuer":actor,"optionId":"noodles","color":"green"});
                        if periodic {
                            row["day"] = json!(20800 + index % 5);
                            row["round"] = json!(index % 2);
                        }
                        let key = key(periodic, &row);
                        let body = row.as_object().unwrap();
                        if typed {
                            write(&tx, POLL, "", relation, &key, Some(body)).unwrap();
                        } else {
                            write_json(&tx, POLL, "", relation, &key, body).unwrap();
                        }
                    }
                    tx.commit().unwrap();
                    db.execute_batch("VACUUM").unwrap();
                    let pages: u32 = db
                        .pragma_query_value(None, "page_count", |row| row.get(0))
                        .unwrap();
                    let mut rows = 0;
                    let mut json_decodes = 0;
                    let started = std::time::Instant::now();
                    visit(&db, POLL, "", Some(relation), |_, stored_key, stored| {
                        json_decodes += usize::from(matches!(stored, Stored::Json(_)));
                        let body = Value::Object(stored.decode()?);
                        assert_eq!(body["color"], "green");
                        assert_eq!(stored_key, key(periodic, &body));
                        rows += 1;
                        Ok(true)
                    })
                    .unwrap();
                    assert_eq!(rows, size);
                    assert_eq!(json_decodes, if typed { 0 } else { size as usize });
                    measurement.push((pages, started.elapsed()));
                }
                assert!(measurement[1].0 < measurement[0].0, "{measurement:?}");
                eprintln!(
                    "{size} {relation} rows: legacy {:?}, typed {:?} (4096-byte pages, one debug scan)",
                    measurement[0], measurement[1]
                );
            }
        }
    }
}
