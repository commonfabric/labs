//! A checked, maintained order for the first rows of one public collection.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Program, row_storage,
    window_pager::{IndexedWindow, WindowViewer},
};
use crate::{Failure, Result};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    window: String,
    position: String,
    output: String,
    clock: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub(super) struct Window {
    output: String,
    window: String,
    relation: String,
    columns: BTreeMap<String, String>,
    position: String,
    clock: Option<String>,
    limit: i64,
}

const MAX_PUBLIC_WINDOW_ROWS: i64 = 256;

fn invalid() -> Failure {
    Failure::new(409, "Invalid checked public activity window")
}

impl Window {
    pub(super) fn verify(value: &Value, program: &Program, trusted: Option<&str>) -> Result<Self> {
        let spec: Declaration = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
        if program.private_space
            || program.predict
            || program.plan["view"].get("windowPaging").is_some()
            || spec.output.is_empty()
            || !spec.output.as_bytes()[0].is_ascii_alphabetic()
            || !spec
                .output
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            || spec.output.len() > 64
            || matches!(
                spec.output.as_str(),
                "key" | "issuer" | "constructor" | "prototype"
            )
        {
            return Err(invalid());
        }
        let windows = program.compiled.public_windows().ok_or_else(invalid)?;
        let window = windows
            .iter()
            .find(|window| window.output == spec.window)
            .ok_or_else(invalid)?;
        let limit = i64::from(
            window
                .limit
                .filter(|limit| (1..=MAX_PUBLIC_WINDOW_ROWS as u32).contains(limit))
                .ok_or_else(invalid)?,
        );
        let columns = window.projection.as_ref().ok_or_else(invalid)?;
        if columns.get("$key").map(String::as_str) != Some("$key")
            || columns.contains_key(&spec.output)
            || columns.values().any(|column| column == "issuer")
        {
            return Err(invalid());
        }
        let schema = &program.plan["tables"][&window.table]["fields"];
        let integer = |field: &str| {
            columns
                .get(field)
                .filter(|column| schema[*column] == "integer")
                .ok_or_else(invalid)
                .cloned()
        };
        let position = integer(&spec.position)?;
        let clock = spec.clock.as_deref().map(integer).transpose()?;
        if clock.is_none()
            && !(trusted == Some("topics")
                && super::topics_activity::supported(program)
                && window.table == "topics"
                && spec.window == "topics"
                && position == "number"
                && limit == 50
                && spec.output == "activity")
        {
            return Err(invalid());
        }
        Ok(Self {
            output: spec.output,
            window: spec.window,
            relation: window.table.clone(),
            columns: columns.clone(),
            position,
            clock,
            limit,
        })
    }

    fn pager(&self) -> IndexedWindow<'_> {
        let select = if self.clock.is_none() {
            "SELECT a.row_key,a.stamp,a.metadata,r.body
             FROM row_activity_rank AS a INDEXED BY row_activity_rank_order
             JOIN row_activity_bindings AS b ON b.workload=a.workload
             JOIN rows AS r ON r.workload=a.workload AND r.scope=''
               AND r.relation=json_extract(b.descriptor,'$.relation') AND r.row_key=a.row_key
             WHERE a.workload=?1 ORDER BY a.stamp DESC,a.position DESC,a.row_key LIMIT ?2 OFFSET ?3"
        } else {
            "SELECT row_key,stamp,metadata FROM row_activity_rank INDEXED BY row_activity_rank_order
             WHERE workload=?1 ORDER BY stamp DESC,position DESC,row_key LIMIT ?2 OFFSET ?3"
        };
        IndexedWindow {
            name: if self.clock.is_none() {
                "board"
            } else {
                &self.window
            },
            page_size: self.limit,
            by_workload: true,
            select,
        }
    }

    pub(super) fn paging_field(&self) -> &'static str {
        if self.clock.is_none() {
            "topicPaging"
        } else {
            "windowPaging"
        }
    }

    pub(super) fn set_limit(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        actor: &str,
        shown: i64,
    ) -> Result<bool> {
        if self.clock.is_some() && (shown > MAX_PUBLIC_WINDOW_ROWS || super::has_cfc_metadata(tx)?)
        {
            return Err(Failure::new(
                422,
                "Public activity pages are unavailable at this limit",
            ));
        }
        self.pager().set_limit(
            tx,
            &WindowViewer {
                workload,
                scope: "",
                actor,
            },
            shown,
        )
    }

    pub(super) fn project(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        actor: &str,
        view: &mut Value,
    ) -> Result<()> {
        if self.clock.is_some() && super::has_cfc_metadata(tx)? {
            return Ok(());
        }
        let (rows, mut page) = self.pager().read(
            tx,
            &WindowViewer {
                workload,
                scope: "",
                actor,
            },
            |rank| {
                let key: String = rank.get(0)?;
                let row = if self.clock.is_none() {
                    let encoded: String = rank.get(3)?;
                    serde_json::from_str(&encoded)?
                } else {
                    row_storage::seek(tx, workload, "", &self.relation, &key)?.ok_or_else(|| {
                        Failure::internal("Activity index references a missing row")
                    })?
                };
                let mut projected = serde_json::Map::new();
                for (field, source) in &self.columns {
                    let value = if source == "$key" {
                        json!(key)
                    } else {
                        row.get(source).cloned().ok_or_else(|| {
                            Failure::internal("Activity row is missing a projected field")
                        })?
                    };
                    projected.insert(field.clone(), value);
                }
                let stamp: i64 = rank.get(1)?;
                let metadata: Option<String> = rank.get(2)?;
                let metadata = match metadata {
                    Some(metadata) => serde_json::from_str(&metadata)?,
                    None => json!({"lastActivityAt":stamp}),
                };
                projected.insert(self.output.clone(), metadata);
                Ok(Value::Object(projected))
            },
        )?;
        view[&self.window] = json!(rows);
        if self.clock.is_some()
            && page["shown"]
                .as_i64()
                .is_some_and(|size| size + self.limit > MAX_PUBLIC_WINDOW_ROWS)
        {
            page["more"] = json!(false);
        }
        view[self.paging_field()] = page;
        Ok(())
    }

    pub(super) fn apply(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        patches: &Value,
    ) -> Result<()> {
        let Some(clock) = &self.clock else {
            return Ok(());
        };
        for patch in patches
            .as_array()
            .ok_or_else(|| Failure::internal("Missing activity window patches"))?
        {
            if patch["table"] != self.relation {
                continue;
            }
            let key = patch["key"]
                .as_str()
                .ok_or_else(|| Failure::internal("Missing activity row key"))?;
            if patch["row"].is_null() {
                tx.execute(
                    "DELETE FROM row_activity_rank WHERE workload=?1 AND row_key=?2",
                    params![workload, key],
                )?;
            } else {
                self.put(tx, workload, key, clock, &patch["row"])?;
            }
        }
        Ok(())
    }

    fn put(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        key: &str,
        clock: &str,
        row: &Value,
    ) -> Result<()> {
        let position = row[&self.position]
            .as_i64()
            .ok_or_else(|| Failure::internal("Missing activity position"))?;
        let stamp = row[clock]
            .as_i64()
            .ok_or_else(|| Failure::internal("Missing activity clock"))?;
        tx.execute(
            "INSERT INTO row_activity_rank(workload,row_key,position,stamp) VALUES (?1,?2,?3,?4)
             ON CONFLICT(workload,row_key) DO UPDATE SET position=excluded.position,stamp=excluded.stamp",
            params![workload,key,position,stamp],
        )?;
        Ok(())
    }
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_activity_bindings(
           workload TEXT PRIMARY KEY, descriptor TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS row_activity_rank(
           workload TEXT NOT NULL, row_key TEXT NOT NULL, position INTEGER NOT NULL,
           stamp INTEGER NOT NULL, metadata TEXT, PRIMARY KEY(workload,row_key)
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS row_activity_rank_order
           ON row_activity_rank(workload,stamp DESC,position DESC,row_key);",
    )?;
    Ok(())
}

pub(super) fn bind(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    let held: Option<String> = tx
        .query_row(
            "SELECT descriptor FROM row_activity_bindings WHERE workload=?1",
            [workload],
            |row| row.get(0),
        )
        .optional()?;
    let Some(window) = &program.activity_window else {
        if held.is_some() {
            return Err(Failure::new(
                409,
                "The stored activity window binding is missing",
            ));
        }
        return Ok(());
    };
    let descriptor = serde_json::to_string(window)?;
    if let Some(held) = held {
        if held != descriptor {
            return Err(Failure::new(
                409,
                "The stored activity window binding differs",
            ));
        }
        return Ok(());
    }
    if let Some(clock) = &window.clock {
        row_storage::visit(tx, workload, "", Some(&window.relation), |_, key, row| {
            window.put(tx, workload, key, clock, &Value::Object(row.decode()?))?;
            Ok(true)
        })?;
    } else {
        super::topics_activity::bind_rank(tx)?;
    }
    tx.execute(
        "INSERT INTO row_activity_bindings VALUES (?1,?2)",
        params![workload, descriptor],
    )?;
    Ok(())
}
