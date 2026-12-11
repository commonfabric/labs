//! Canonical row binding for legacy JSON rows and typed ballot relations.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde_json::{Map, Value};

use crate::{Failure, Result};

const BALLOT_SCHEMA_VERSION: u32 = 2;
pub(super) const TEXT_SCHEMA_VERSION: u32 = 3;
pub(super) const TYPED_SCHEMA_VERSION: u32 = 4;

const POLL: &str = "lunch_poll";
const STRINGS: [&str; 3] = ["issuer", "optionId", "color"];

#[derive(Clone, Copy)]
struct Layout {
    relation: &'static str,
    table: &'static str,
    periodic: bool,
}

const VOTE: Layout = Layout {
    relation: "votes",
    table: "r_d7a893232a360c6b2556614de8a066c2d8eeb618f288caa6fea51d7c64493757",
    periodic: false,
};
const PERIODIC: Layout = Layout {
    relation: "periodVotes",
    table: "r_1bcc715b5bf902958804e28f2c3ad371db173cdf3e4901914f01cadb67c2ee75",
    periodic: true,
};
const LAYOUTS: [Layout; 2] = [VOTE, PERIODIC];

fn layout(workload: &str, relation: &str) -> Option<Layout> {
    if workload != POLL {
        return None;
    }
    LAYOUTS
        .into_iter()
        .find(|layout| layout.relation == relation)
}

pub(super) fn typed(workload: &str, relation: &str) -> bool {
    layout(workload, relation).is_some() || super::locked_text::eligible(workload, relation)
}

impl Layout {
    fn columns(self) -> &'static str {
        if self.periodic {
            "issuer,option_id,color,day,round"
        } else {
            "issuer,option_id,color"
        }
    }

    fn read<'a>(self, row: &'a Row<'_>, column: usize) -> Result<Stored<'a>> {
        let fields = [
            bytes(row, column)?,
            bytes(row, column + 1)?,
            bytes(row, column + 2)?,
        ];
        let period = if self.periodic {
            Some([row.get(column + 3)?, row.get(column + 4)?])
        } else {
            None
        };
        Ok(Stored::Ballot(fields, period))
    }

    fn write(
        self,
        tx: &Transaction<'_>,
        scope: &str,
        key: &str,
        row: &Map<String, Value>,
    ) -> Result<bool> {
        let mut fields = STRINGS
            .iter()
            .filter_map(|name| row.get(*name)?.as_str().map(str::as_bytes));
        let (Some(issuer), Some(option), Some(color)) =
            (fields.next(), fields.next(), fields.next())
        else {
            return Ok(false);
        };
        let period = match (self.periodic, row.len()) {
            (false, 3) => None,
            (true, 5) => match (
                row.get("day").and_then(Value::as_i64),
                row.get("round").and_then(Value::as_i64),
            ) {
                (Some(day), Some(round)) => Some([day, round]),
                _ => return Ok(false),
            },
            _ => return Ok(false),
        };

        delete_json(tx, POLL, scope, self.relation, key)?;
        let table = self.table;
        if let Some([day, round]) = period {
            tx.prepare_cached(&format!(
                "INSERT INTO {table}(scope,row_key,issuer,option_id,color,day,round) VALUES (?,?,?,?,?,?,?)
                 ON CONFLICT(scope,row_key) DO UPDATE SET issuer=excluded.issuer,option_id=excluded.option_id,
                 color=excluded.color,day=excluded.day,round=excluded.round",
            ))?.execute(params![scope, key, issuer, option, color, day, round])?;
        } else {
            tx.prepare_cached(&format!(
                "INSERT INTO {table}(scope,row_key,issuer,option_id,color) VALUES (?,?,?,?,?)
                 ON CONFLICT(scope,row_key) DO UPDATE SET
                 issuer=excluded.issuer,option_id=excluded.option_id,color=excluded.color",
            ))?
            .execute(params![scope, key, issuer, option, color])?;
        }
        mark_typed(tx, BALLOT_SCHEMA_VERSION)?;
        Ok(true)
    }
}

pub(super) fn install(db: &Connection) -> Result<()> {
    super::locked_text::install_schema(db)?;
    super::locked_primitive::install_schema(db)?;
    for layout in LAYOUTS {
        // Identifiers come only from the locked layout constants above.
        let Layout {
            relation,
            table,
            periodic,
        } = layout;
        let period_columns = if periodic {
            "day INTEGER NOT NULL, round INTEGER NOT NULL,"
        } else {
            ""
        };
        db.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS {table} (
                workload TEXT GENERATED ALWAYS AS ('lunch_poll') VIRTUAL,
                scope TEXT NOT NULL,
                row_key TEXT NOT NULL,
                issuer BLOB NOT NULL,
                option_id BLOB NOT NULL,
                color BLOB NOT NULL,
                {period_columns}
                PRIMARY KEY (scope,row_key),
                FOREIGN KEY (workload,scope) REFERENCES spaces(workload,scope)
             ) STRICT, WITHOUT ROWID;
             ",
        ))?;
        install_single_copy_guards(db, POLL, relation, table)?;
    }
    refresh_view(db)
}

/// Both backing layouts enforce that only one can own a logical row key.
/// The caller supplies locked physical identifiers, never event input.
pub(super) fn install_single_copy_guards(
    db: &Connection,
    workload: &str,
    relation: &str,
    table: &str,
) -> Result<()> {
    db.execute_batch(&format!(
        "CREATE TRIGGER IF NOT EXISTS typed_{relation}_insert BEFORE INSERT ON {table}
         WHEN EXISTS (SELECT 1 FROM rows WHERE workload='{workload}' AND relation='{relation}'
                      AND scope=new.scope AND row_key=new.row_key)
         BEGIN SELECT RAISE(ABORT,'Row key already stored as JSON'); END;
         CREATE TRIGGER IF NOT EXISTS typed_{relation}_key_update BEFORE UPDATE OF scope,row_key ON {table}
         WHEN EXISTS (SELECT 1 FROM rows WHERE workload='{workload}' AND relation='{relation}'
                      AND scope=new.scope AND row_key=new.row_key)
         BEGIN SELECT RAISE(ABORT,'Row key already stored as JSON'); END;
         CREATE TRIGGER IF NOT EXISTS json_{relation}_insert BEFORE INSERT ON rows
         WHEN new.workload='{workload}' AND new.relation='{relation}'
         AND EXISTS (SELECT 1 FROM {table} WHERE scope=new.scope AND row_key=new.row_key)
         BEGIN SELECT RAISE(ABORT,'Row key already stored in typed columns'); END;
         CREATE TRIGGER IF NOT EXISTS json_{relation}_key_update BEFORE UPDATE OF workload,scope,relation,row_key ON rows
         WHEN new.workload='{workload}' AND new.relation='{relation}'
         AND EXISTS (SELECT 1 FROM {table} WHERE scope=new.scope AND row_key=new.row_key)
         BEGIN SELECT RAISE(ABORT,'Row key already stored in typed columns'); END;",
    ))?;
    Ok(())
}

pub(super) fn refresh_view(db: &Connection) -> Result<()> {
    let mut view = String::from(
        "CREATE VIEW row_values AS SELECT workload,scope,relation,row_key,body FROM rows",
    );
    for Layout {
        relation,
        table,
        periodic,
    } in LAYOUTS
    {
        let (day, round) = if periodic {
            (",'day',day", ",'round',round")
        } else {
            ("", "")
        };
        use std::fmt::Write as _;
        write!(
            view,
            " UNION ALL SELECT 'lunch_poll',scope,'{relation}',row_key,
               json_object('color',CAST(color AS TEXT){day},'issuer',CAST(issuer AS TEXT),
                           'optionId',CAST(option_id AS TEXT){round}) FROM {table}",
        )
        .expect("write compatibility view SQL");
    }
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
    Ballot([&'a [u8]; 3], Option<[i64; 2]>),
    LockedText(Vec<(&'a str, &'a [u8])>),
    Primitive(Vec<(&'a str, super::locked_primitive::Primitive<'a>)>),
}

impl Stored<'_> {
    pub(super) fn byte_len(&self) -> usize {
        match self {
            Self::LockedText(fields) => fields.iter().map(|(_, bytes)| bytes.len()).sum(),
            Self::Primitive(fields) => fields.iter().map(|(_, value)| value.byte_len()).sum(),
            Self::Json(bytes) => bytes.len(),
            Self::Ballot(fields, period) => {
                fields.iter().map(|field| field.len()).sum::<usize>()
                    + usize::from(period.is_some()) * 16
            }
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
            Self::Ballot(fields, period) => {
                let mut row = Map::new();
                for (name, bytes) in STRINGS.into_iter().zip(fields) {
                    let text = std::str::from_utf8(bytes).map_err(Failure::internal)?;
                    row.insert(name.into(), Value::String(text.into()));
                }
                if let Some([day, round]) = period {
                    row.insert("day".into(), Value::from(day));
                    row.insert("round".into(), Value::from(round));
                }
                Ok(row)
            }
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
    if let Some(layout) = layout(workload, relation) {
        let mut query = db.prepare_cached(&format!(
            "SELECT {} FROM {} WHERE scope=? AND row_key=?",
            layout.columns(),
            layout.table,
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
    if workload == POLL {
        for layout in LAYOUTS
            .into_iter()
            .filter(|layout| relation.is_none_or(|name| name == layout.relation))
        {
            let mut query = db.prepare_cached(&format!(
                "SELECT row_key,{} FROM {} WHERE scope=? ORDER BY row_key",
                layout.columns(),
                layout.table,
            ))?;
            let mut rows = query.query([scope])?;
            while let Some(row) = rows.next()? {
                if !read(layout.relation, text(row, 0)?, layout.read(row, 1)?)? {
                    return Ok(false);
                }
            }
        }
    }
    if relation.is_none_or(|relation| relation == super::locked_text::REACTIONS)
        && let Some(layout) =
            super::locked_text::lookup(db, workload, super::locked_text::REACTIONS)?
        && !layout.visit(db, scope, None, |key, row| {
            read(super::locked_text::REACTIONS, key, row)
        })?
    {
        return Ok(false);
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

/// Reads reactions only for the room and thread selected by the caller's
/// existing admission. The historical JSON arm still uses its scope/key index.
pub(super) fn visit_fabrichat_reactions(
    tx: &Transaction<'_>,
    scope: &str,
    messages: Option<&[&String]>,
    mut read: impl FnMut(&str, Stored<'_>) -> Result<()>,
) -> Result<()> {
    let sql = if messages.is_some() {
        "SELECT row_key,body FROM rows INDEXED BY row_fabrichat_reaction_message
         WHERE workload='fabrichat' AND scope=?1 AND relation='reactions'
           AND json_extract(body,'$.messageId') IN (SELECT value FROM json_each(?2))"
    } else {
        "SELECT row_key,body FROM rows WHERE workload='fabrichat' AND scope=?1 AND relation='reactions'"
    };
    let mut statement = tx.prepare_cached(sql)?;
    let mut rows = match messages {
        Some(messages) => statement.query(params![scope, serde_json::to_string(messages)?])?,
        None => statement.query([scope])?,
    };
    while let Some(row) = rows.next()? {
        read(text(row, 0)?, Stored::Json(bytes(row, 1)?))?;
    }
    if let Some(layout) =
        super::locked_text::lookup(tx, "fabrichat", super::locked_text::REACTIONS)?
    {
        layout.visit(tx, scope, messages, |key, row| {
            read(key, row)?;
            Ok(true)
        })?;
    }
    Ok(())
}

pub(super) fn write(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    relation: &str,
    key: &str,
    row: Option<&Map<String, Value>>,
) -> Result<()> {
    if let Some(layout) = layout(workload, relation) {
        if let Some(row) = row
            && layout.write(tx, scope, key, row)?
        {
            return Ok(());
        }
        let table = layout.table;
        tx.prepare_cached(&format!("DELETE FROM {table} WHERE scope=? AND row_key=?"))?
            .execute(params![scope, key])?;
    }
    if let Some(layout) = super::locked_text::lookup(tx, workload, relation)? {
        if let Some(row) = row
            && layout.write(tx, scope, key, row)?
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
    if let Some(layout) = layout(workload, relation) {
        let table = layout.table;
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

    const VOTES: &str = VOTE.relation;
    const TYPED: &str = VOTE.table;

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

        let relation = PERIODIC.relation;
        let body = json!({"issuer":"stable-actor","optionId":"noodles","color":"yellow","day":20800,"round":3});
        let tx = db.transaction().unwrap();
        write(&tx, POLL, "", relation, "first", body.as_object()).unwrap();
        tx.commit().unwrap();
        let types: String = db.query_row(
            &format!("SELECT typeof(issuer)||','||typeof(option_id)||','||typeof(color)||','||typeof(day)||','||typeof(round) FROM {}", PERIODIC.table),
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
            assert_eq!(relation, PERIODIC.relation);
            assert!(matches!(&stored, Stored::Ballot(_, Some([20800, 3]))));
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
        assert_eq!(version(&failed), BALLOT_SCHEMA_VERSION);
        failed.rollback().unwrap();
        assert_eq!(version(&db), 1);
        assert!(seek(&db, POLL, "", VOTES, "first").unwrap().is_none());
        let committed = db.transaction().unwrap();
        write(&committed, POLL, "", VOTES, "first", body.as_object()).unwrap();
        committed.commit().unwrap();
        assert_eq!(version(&db), BALLOT_SCHEMA_VERSION);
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
        let key = |layout: Layout, row: &Value| {
            if layout.periodic {
                json!([row["issuer"], row["optionId"], row["day"], row["round"]]).to_string()
            } else {
                json!([row["issuer"], row["optionId"]]).to_string()
            }
        };
        for layout in LAYOUTS {
            let relation = layout.relation;
            for size in [100u32, 1_000, 10_000] {
                let mut measurement = Vec::new();
                for typed in [false, true] {
                    let mut db = storage();
                    let tx = db.transaction().unwrap();
                    for index in 0..size {
                        let actor = format!("f0a01000-c012-4fd1-8c23-{index:012}");
                        let mut row = json!({"issuer":actor,"optionId":"noodles","color":"green"});
                        if layout.periodic {
                            row["day"] = json!(20800 + index % 5);
                            row["round"] = json!(index % 2);
                        }
                        let key = key(layout, &row);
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
                        assert_eq!(stored_key, key(layout, &body));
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
