//! Captured public metadata selected after an authorized point read.

use std::{collections::BTreeSet, path::Path};

use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{Failure, Result};

use super::{Store, public_record::Lookup};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Projection {
    output: String,
    fields: Vec<String>,
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.as_bytes()[0].is_ascii_alphabetic()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !matches!(
            name,
            "actor"
                | "authorship"
                | "canEdit"
                | "issuer"
                | "role"
                | "key"
                | "constructor"
                | "prototype"
        )
}

impl Projection {
    pub(super) fn verify(value: &Value, lookup: &Lookup) -> Result<Self> {
        let invalid = || Failure::new(409, "Invalid public item archive projection");
        let projection: Self = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
        if !safe_name(&projection.output)
            || lookup.includes(&projection.output)
            || !(1..=16).contains(&projection.fields.len())
            || !projection.fields.iter().all(|field| safe_name(field))
            || projection.fields.iter().collect::<BTreeSet<_>>().len() != projection.fields.len()
        {
            return Err(invalid());
        }
        Ok(projection)
    }

    pub(super) fn outputs(&self, name: &str) -> bool {
        self.output == name
    }

    pub(super) fn attach(
        &self,
        connection: &Connection,
        workload: &str,
        key: &str,
        item: &mut Map<String, Value>,
    ) -> Result<bool> {
        let raw: Option<String> = connection
            .prepare_cached("SELECT detail FROM row_item_archive WHERE workload=?1 AND row_key=?2")?
            .query_row([workload, key], |row| row.get(0))
            .optional()?;
        if let Some(raw) = raw {
            let mut source: Map<String, Value> = serde_json::from_str(&raw)?;
            let projected: Map<String, Value> = self
                .fields
                .iter()
                .filter_map(|field| source.remove(field).map(|value| (field.clone(), value)))
                .collect();
            item.insert(self.output.clone(), Value::Object(projected));
            return Ok(true);
        }
        Ok(false)
    }
}

pub(super) fn install(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_item_archive(
           workload TEXT NOT NULL, row_key TEXT NOT NULL,
           summary TEXT CHECK(summary IS NULL OR json_valid(summary)),
           detail TEXT NOT NULL CHECK(json_valid(detail)),
           PRIMARY KEY(workload,row_key)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

fn legacy_topics(db: &Connection) -> Result<bool> {
    has_object(db, "public_topic_archive")
}

fn legacy_items(db: &Connection) -> Result<bool> {
    has_object(db, "row_public_item_archives")
}

fn has_object(db: &Connection, name: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1)",
        [name],
        |row| row.get(0),
    )?)
}

pub(super) fn require_canonical(db: &Connection) -> Result<()> {
    if legacy_topics(db)?
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM public_topic_archive)",
            [],
            |row| row.get::<_, bool>(0),
        )?
        || legacy_items(db)?
            && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM row_public_item_archives)",
                [],
                |row| row.get::<_, bool>(0),
            )?
    {
        return Err(Failure::new(
            409,
            "Stop the host and run --migrate-item-archives on this database",
        ));
    }
    Ok(())
}

impl Store {
    pub(crate) fn migrate_item_archives(path: &Path) -> Result<Value> {
        super::maintenance::stopped(path, |tx| {
            install(tx)?;
            let mut copied = 0;
            if legacy_topics(tx)? {
                copied += tx.execute(
                    "INSERT INTO row_item_archive(workload,row_key,summary,detail)
                     SELECT 'topics',row_key,summary,detail FROM public_topic_archive",
                    [],
                )?;
            }
            if legacy_items(tx)? {
                copied += tx.execute(
                    "INSERT INTO row_item_archive(workload,row_key,detail)
                     SELECT workload,row_key,detail FROM row_public_item_archives",
                    [],
                )?;
            }
            tx.execute_batch(
                "DROP VIEW IF EXISTS row_public_item_archive;
                 DROP TABLE IF EXISTS public_topic_archive;
                 DROP TABLE IF EXISTS row_public_item_archives;",
            )?;
            if has_object(tx, "row_topic_activity")? {
                super::topics_activity::install_archive_triggers(tx)?;
            }
            super::row_storage::mark_typed(tx, super::row_storage::ITEM_ARCHIVE_SCHEMA_VERSION)?;
            let format: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
            Ok(json!({"copied":copied,"format":format}))
        })
    }
}
