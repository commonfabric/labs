//! Bounded online transforms for checked public primitive rows.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    Store,
    locked_primitive::{Kind, Layout},
    upgrade::Artifact,
};
use crate::{Failure, Result};

const ROWS_PER_TURN: u64 = 64;
const WORK_PER_TURN: Duration = Duration::from_millis(1);

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Transform {
    pub(super) expected_digest: String,
    pub(super) expected_lock_revision: u64,
    pub(super) artifact: Artifact,
    pub(super) relation: String,
    pub(super) field_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation: Option<NamedOperation>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum NamedOperation {
    InvertBoolean,
}

pub(super) enum Operation {
    ShiftInteger(i64),
    InvertBoolean,
}

impl Transform {
    pub(super) fn operation(&self) -> Result<Operation> {
        decode_operation(self.offset, self.operation)
    }
}

fn decode_operation(offset: Option<i64>, operation: Option<NamedOperation>) -> Result<Operation> {
    match (offset, operation) {
        (Some(offset), None) if offset != 0 && offset.unsigned_abs() <= 9_007_199_254_740_991 => {
            Ok(Operation::ShiftInteger(offset))
        }
        (None, Some(NamedOperation::InvertBoolean)) => Ok(Operation::InvertBoolean),
        _ => Err(Failure::new(422, "Expected one transform operation")),
    }
}

impl Operation {
    pub(super) fn kind(&self) -> Kind {
        match self {
            Self::ShiftInteger(_) => Kind::Integer,
            Self::InvertBoolean => Kind::Boolean,
        }
    }

    fn apply(&self, row: &mut Map<String, Value>, field: &str) -> Result<()> {
        match self {
            Self::ShiftInteger(offset) => shift(row, field, *offset),
            Self::InvertBoolean => {
                let value = row
                    .get(field)
                    .and_then(Value::as_bool)
                    .ok_or_else(|| Failure::new(422, "Expected a stored Boolean"))?;
                row.insert(field.to_owned(), Value::Bool(!value));
                Ok(())
            }
        }
    }
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_transform_jobs (
           workload TEXT PRIMARY KEY, request TEXT NOT NULL,
           last_scope TEXT NOT NULL DEFAULT '', last_key TEXT NOT NULL DEFAULT '',
           scanned INTEGER NOT NULL DEFAULT 0 CHECK(scanned IN (0,1)),
           copied INTEGER NOT NULL DEFAULT 0, rechecked INTEGER NOT NULL DEFAULT 0,
           turns INTEGER NOT NULL DEFAULT 0, busiest_us INTEGER NOT NULL DEFAULT 0,
           auto_resume INTEGER NOT NULL DEFAULT 0 CHECK(auto_resume IN (0,1))
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_transform_dirty (
           workload TEXT NOT NULL REFERENCES crr_transform_jobs(workload) ON DELETE CASCADE,
           scope TEXT NOT NULL, row_key TEXT NOT NULL, PRIMARY KEY(workload,scope,row_key)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_transform_batches (
           workload TEXT NOT NULL, lock_revision INTEGER NOT NULL, turn INTEGER NOT NULL,
           first_scan INTEGER NOT NULL, rows INTEGER NOT NULL,
           cursor_scope TEXT NOT NULL, cursor_key TEXT NOT NULL, before_commit_us INTEGER NOT NULL,
           PRIMARY KEY(workload,lock_revision,turn)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_history_floor (
           singleton INTEGER PRIMARY KEY CHECK(singleton=1), floor INTEGER NOT NULL CHECK(floor>0)
         ) STRICT;
         CREATE TABLE IF NOT EXISTS crr_transform_retired (
           workload TEXT NOT NULL, lock_revision INTEGER NOT NULL, table_name TEXT NOT NULL,
           through_batch INTEGER NOT NULL, complete INTEGER NOT NULL DEFAULT 0 CHECK(complete IN (0,1)),
           PRIMARY KEY(workload,lock_revision)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_transform_reclaims (
           workload TEXT NOT NULL, lock_revision INTEGER NOT NULL, turn INTEGER NOT NULL,
           floor INTEGER NOT NULL, removed INTEGER NOT NULL,
           PRIMARY KEY(workload,lock_revision,turn)
         ) STRICT, WITHOUT ROWID;",
    )?;
    if !has_resume_column(db)? {
        db.execute_batch(
          "ALTER TABLE crr_transform_jobs ADD COLUMN auto_resume INTEGER NOT NULL DEFAULT 0 CHECK(auto_resume IN (0,1))"
        )?;
    }
    Ok(())
}

fn has_resume_column(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('crr_transform_jobs') WHERE name='auto_resume')",
        [], |row| row.get(0),
    )?)
}

pub(crate) fn recoverable(path: &Path) -> Result<Option<String>> {
    if !path.try_exists().map_err(Failure::internal)? {
        return Ok(None);
    }
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if !has_resume_column(&db)? {
        return Ok(None);
    }
    Ok(db
        .query_row(
            "SELECT workload FROM crr_transform_jobs WHERE auto_resume=1",
            [],
            |row| row.get(0),
        )
        .optional()?)
}

pub(super) fn staged(db: &Connection, workload: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM crr_transform_jobs WHERE workload=?)",
        [workload],
        |row| row.get(0),
    )?)
}

fn table_names(layout: &Layout, workload: &str) -> (String, String) {
    let table = layout.table(workload);
    let shadow = format!("{table}_transform");
    (table, shadow)
}

impl Store {
    pub(crate) fn begin_transform(
        &mut self,
        workload: &str,
        request: Transform,
        auto_resume: bool,
    ) -> Result<Value> {
        let layout = self.check_transform(workload, &request)?;
        let (table, shadow) = table_names(&layout, workload);
        let encoded = serde_json::to_string(&request)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        let prior: Option<String> = tx
            .query_row(
                "SELECT request FROM crr_transform_jobs WHERE workload=?",
                [workload],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(prior) = prior {
            if prior != encoded {
                return Err(Failure::new(409, "A different transformation is staged"));
            }
            tx.execute(
                "UPDATE crr_transform_jobs SET auto_resume=?2 WHERE workload=?1",
                params![workload, auto_resume],
            )?;
            tx.commit()?;
            return Ok(json!({"ok":true,"resumed":true}));
        }
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM crr_transform_jobs)",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(Failure::new(
                409,
                "A different workload has a staged transformation",
            ));
        }
        layout.create_table(&tx, workload, &shadow)?;
        tx.execute(
            "INSERT INTO crr_transform_jobs(workload,request,auto_resume) VALUES (?,?,?)",
            params![workload, encoded, auto_resume],
        )?;
        // Build the ordered index before filling the shadow. Dirty keys track
        // every committed write to the old table, including deletions.
        let owner = super::locked_primitive::literal(workload);
        let version = request.expected_lock_revision + 1;
        tx.execute_batch(&format!(
            "CREATE INDEX {shadow}_scan_{version} ON {shadow}(visibility,scope,row_key);
             CREATE TRIGGER {table}_dirty_insert AFTER INSERT ON {table}
             BEGIN
               INSERT INTO crr_transform_dirty VALUES ({owner},NEW.scope,NEW.row_key) ON CONFLICT DO NOTHING;
             END;
             CREATE TRIGGER {table}_dirty_update AFTER UPDATE ON {table}
             BEGIN
               INSERT INTO crr_transform_dirty VALUES
                 ({owner},OLD.scope,OLD.row_key),({owner},NEW.scope,NEW.row_key) ON CONFLICT DO NOTHING;
             END;
             CREATE TRIGGER {table}_dirty_delete AFTER DELETE ON {table}
             BEGIN
               INSERT INTO crr_transform_dirty VALUES ({owner},OLD.scope,OLD.row_key) ON CONFLICT DO NOTHING;
             END;",
        ))?;
        tx.commit()?;
        Ok(json!({"ok":true,"resumed":false}))
    }

    pub(crate) fn advance_transform(&mut self, workload: &str, automatic: bool) -> Result<Value> {
        let started = Instant::now();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        let state = tx
            .query_row(
                "SELECT json_extract(request,'$.relation'),json_extract(request,'$.fieldId'),
                    json_extract(request,'$.offset'),json_extract(request,'$.operation'),
                    last_scope,last_key,scanned,auto_resume
               FROM crr_transform_jobs WHERE workload=?",
                [workload],
                |row| {
                    Ok(Progress {
                        relation: row.get(0)?,
                        field_id: row.get(1)?,
                        offset: row.get(2)?,
                        operation: row.get(3)?,
                        scope: row.get(4)?,
                        key: row.get(5)?,
                        scanned: row.get(6)?,
                        auto_resume: row.get(7)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| Failure::new(404, "No staged transformation"))?;
        if automatic && !state.auto_resume {
            return Ok(json!({"ok":true,"paused":true}));
        }
        let layout = super::locked_primitive::layouts(&tx, workload)?
            .into_iter()
            .find(|(relation, _)| relation == &state.relation)
            .map(|(_, layout)| layout)
            .ok_or_else(|| Failure::new(409, "The staged relation is unavailable"))?;
        let named = state
            .operation
            .as_deref()
            .map(|name| match name {
                "invertBoolean" => Ok(NamedOperation::InvertBoolean),
                _ => Err(Failure::new(409, "The staged operation is unavailable")),
            })
            .transpose()?;
        let operation = decode_operation(state.offset, named)?;
        let storage = layout
            .storage_by_kind(&state.field_id, operation.kind())
            .ok_or_else(|| Failure::new(409, "The staged column is unavailable"))?;
        let (table, shadow) = table_names(&layout, workload);
        let keys = if state.scanned {
            dirty_keys(&tx, workload)?
        } else {
            let mut statement = tx.prepare_cached(&format!(
                "SELECT scope,row_key FROM {table} WHERE (scope,row_key)>(?1,?2)
                 ORDER BY scope,row_key LIMIT ?3",
            ))?;
            statement
                .query_map(params![state.scope, state.key, ROWS_PER_TURN], read_key)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut processed = 0usize;
        for (scope, key) in &keys {
            if let Some(mut body) = layout.seek(&tx, workload, scope, key)? {
                operation.apply(&mut body, storage)?;
                layout.write_table(&tx, &shadow, scope, key, &body)?;
            } else {
                tx.prepare_cached(&format!("DELETE FROM {shadow} WHERE scope=? AND row_key=?"))?
                    .execute(params![scope, key])?;
            }
            tx.prepare_cached(
                "DELETE FROM crr_transform_dirty WHERE workload=? AND scope=? AND row_key=?",
            )?
            .execute(params![workload, scope, key])?;
            processed += 1usize;
            if started.elapsed() >= WORK_PER_TURN {
                break;
            }
        }
        let cursor = processed
            .checked_sub(1)
            .and_then(|index| keys.get(index))
            .filter(|_| !state.scanned);
        let (scope, key) = cursor.map_or((&state.scope, &state.key), |pair| (&pair.0, &pair.1));
        let drained = processed == keys.len() && keys.len() < ROWS_PER_TURN as usize;
        let scanned = state.scanned || drained;
        // Finish in the same sequencer turn once all remaining dirty keys
        // fit. No ordinary write can get between catch-up and the swap.
        let encoded: Option<String> = if state.scanned && drained {
            Some(tx.query_row(
                "SELECT request FROM crr_transform_jobs WHERE workload=?",
                [workload],
                |row| row.get(0),
            )?)
        } else {
            None
        };
        let busy = started.elapsed().as_micros() as u64;
        tx.execute(
            "UPDATE crr_transform_jobs SET last_scope=?2,last_key=?3,scanned=?4,
               copied=copied+?5,rechecked=rechecked+?6,turns=turns+1,busiest_us=max(busiest_us,?7)
             WHERE workload=?1",
            params![
                workload,
                scope,
                key,
                scanned,
                if state.scanned { 0 } else { processed },
                if state.scanned { processed } else { 0 },
                busy
            ],
        )?;
        tx.execute(
            "INSERT INTO crr_transform_batches
             SELECT workload,json_extract(request,'$.expectedLockRevision')+1,turns,?2,?3,
                    last_scope,last_key,?4
               FROM crr_transform_jobs WHERE workload=?1",
            params![workload, !state.scanned, processed, busy],
        )?;
        tx.commit()?;
        if let Some(encoded) = encoded {
            let request = serde_json::from_str(&encoded)?;
            self.check_transform(workload, &request)?;
            let mut report = self.complete_transform(workload, request, layout)?;
            report["transformation"]["cutoverTurnMicros"] =
                json!(started.elapsed().as_micros() as u64);
            return Ok(report);
        }
        Ok(json!({"ok":true,"transferring":true,"rows":processed}))
    }
}

struct Progress {
    relation: String,
    field_id: String,
    offset: Option<i64>,
    operation: Option<String>,
    scope: String,
    key: String,
    scanned: bool,
    auto_resume: bool,
}

fn read_key(row: &rusqlite::Row<'_>) -> rusqlite::Result<(String, String)> {
    Ok((row.get(0)?, row.get(1)?))
}

fn dirty_keys(tx: &Transaction<'_>, workload: &str) -> Result<Vec<(String, String)>> {
    let mut statement = tx.prepare_cached(
        "SELECT scope,row_key FROM crr_transform_dirty WHERE workload=? ORDER BY scope,row_key LIMIT ?",
    )?;
    Ok(statement
        .query_map(params![workload, ROWS_PER_TURN], read_key)?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

fn shift(row: &mut Map<String, Value>, storage: &str, offset: i64) -> Result<()> {
    use commonfabric_core_reference::row_scalars::add_integer;
    let result = row
        .get(storage)
        .and_then(Value::as_i64)
        .and_then(|value| add_integer(value, offset))
        .filter(|value| value.unsigned_abs() <= 9_007_199_254_740_991)
        .ok_or_else(|| Failure::new(422, "The transform would exceed the stored Integer range"))?;
    row.insert(storage.to_owned(), json!(result));
    Ok(())
}

pub(super) fn swap(
    tx: &Transaction<'_>,
    workload: &str,
    layout: &Layout,
    version: u64,
    through_batch: i64,
) -> Result<Value> {
    let progress = tx
        .query_row(
            "SELECT copied,rechecked,turns,busiest_us FROM crr_transform_jobs
          WHERE workload=? AND scanned=1 AND NOT EXISTS(
            SELECT 1 FROM crr_transform_dirty WHERE workload=?1
          )",
            [workload],
            |row| {
                Ok(json!({"copiedRows":row.get::<_,u64>(0)?,
          "recheckedRows":row.get::<_,u64>(1)?,"turns":row.get::<_,u64>(2)?,
          "maxBeforeCommitMicros":row.get::<_,u64>(3)?}))
            },
        )
        .optional()?
        .ok_or_else(|| Failure::new(409, "The transform has unfinished rows"))?;
    let (table, shadow) = table_names(layout, workload);
    // Leave retired pages for a maintenance turn. The cutover only changes
    // names and the compatibility view, independent of the row count.
    let retired = format!("{table}_retired_{version}");
    tx.execute_batch(&format!(
        "DROP TRIGGER {table}_dirty_insert;
         DROP TRIGGER {table}_dirty_update;
         DROP TRIGGER {table}_dirty_delete;
         DROP VIEW row_values;
         ALTER TABLE {table} RENAME TO {retired};
         ALTER TABLE {shadow} RENAME TO {table};",
    ))?;
    super::row_storage::refresh_view(tx)?;
    tx.execute(
        "INSERT INTO crr_transform_retired(workload,lock_revision,table_name,through_batch)
         VALUES (?,?,?,?)",
        params![workload, version, retired, through_batch],
    )?;
    tx.execute(
        "DELETE FROM crr_transform_jobs WHERE workload=?",
        [workload],
    )?;
    Ok(progress)
}

impl Store {
    pub(crate) fn reclaim_transform(
        &mut self,
        workload: &str,
        version: u64,
        view_active: bool,
    ) -> Result<Value> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        let (table, boundary, complete): (String, i64, bool) = tx
            .query_row(
                "SELECT table_name,through_batch,complete FROM crr_transform_retired
              WHERE workload=? AND lock_revision=?",
                params![workload, version],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| Failure::new(404, "Unknown retired layout"))?;
        if complete {
            return Ok(json!({"reclaimed":true,"removedRows":0}));
        }
        if view_active {
            return Err(Failure::new(
                409,
                "A view of this workload still has a subscription lease",
            ));
        }
        // Retention policy owns advancement. This path requires the durable
        // floor and checks that the actual batch log agrees with it.
        let floor: Option<i64> = tx
            .query_row(
                "SELECT floor FROM crr_history_floor WHERE singleton=1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let oldest: Option<i64> =
            tx.query_row("SELECT min(sequence) FROM event_batches", [], |row| {
                row.get(0)
            })?;
        let Some(floor) = floor.filter(|floor| *floor > boundary && oldest == Some(*floor)) else {
            return Err(Failure::new(
                409,
                "Retained batch history still covers the old layout",
            ));
        };
        let layout = super::locked_primitive::layouts(&tx, workload)?
            .into_iter()
            .any(|(_, layout)| table == format!("{}_retired_{version}", layout.table(workload)));
        if !layout {
            return Err(Failure::new(
                409,
                "Retired table identity could not be verified",
            ));
        }
        let removed = tx.execute(
            &format!(
                "DELETE FROM {table} WHERE (scope,row_key) IN (
                SELECT scope,row_key FROM {table} ORDER BY scope,row_key LIMIT ?
            )"
            ),
            [ROWS_PER_TURN],
        )?;
        let reclaimed = removed < ROWS_PER_TURN as usize;
        if reclaimed {
            tx.execute_batch(&format!("DROP TABLE {table}"))?;
            tx.execute(
                "UPDATE crr_transform_retired SET complete=1 WHERE workload=? AND lock_revision=?",
                params![workload, version],
            )?;
        }
        tx.execute(
            "INSERT INTO crr_transform_reclaims
             SELECT ?1,?2,coalesce(max(turn),0)+1,?3,?4
               FROM crr_transform_reclaims WHERE workload=?1 AND lock_revision=?2",
            params![workload, version, floor, removed],
        )?;
        tx.commit()?;
        Ok(json!({"reclaimed":reclaimed,"removedRows":removed}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_shift_keeps_the_old_value_on_range_refusal() {
        let mut row = Map::from_iter([("value".into(), json!(9_007_199_254_740_991_i64))]);
        assert_eq!(shift(&mut row, "value", 1).unwrap_err().status, 422);
        assert_eq!(row["value"], 9_007_199_254_740_991_i64);
        shift(&mut row, "value", -1).unwrap();
        assert_eq!(row["value"], 9_007_199_254_740_990_i64);
    }
}
