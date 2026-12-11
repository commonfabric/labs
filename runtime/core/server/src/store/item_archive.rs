//! Captured public metadata selected after an authorized point read.

use std::{collections::BTreeSet, path::Path};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{Failure, Result};

use super::{Program, Store, public_record::Lookup};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Projection {
    output: String,
    fields: Vec<String>,
    #[serde(default)]
    summary: Option<Summary>,
    #[serde(default)]
    protection: Option<Protection>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Protection {
    Immutable,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Summary {
    window: String,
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

pub(super) fn contains(db: &Connection, workload: &str, key: &str) -> Result<bool> {
    Ok(db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM row_item_archive WHERE workload=?1 AND row_key=?2)",
        )?
        .query_row(params![workload, key], |row| row.get(0))?)
}

impl Projection {
    pub(super) fn verify(value: &Value, lookup: &Lookup, program: &Program) -> Result<Self> {
        let invalid = || Failure::new(409, "Invalid public item archive projection");
        let projection: Self = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
        if (projection.protects_records() && program.predict)
            || !safe_name(&projection.output)
            || lookup.includes(&projection.output)
            || !fields_are_safe(&projection.fields)
            || projection.summary.as_ref().is_some_and(|summary| {
                projection.output == "activity"
                    || (program
                        .public_search
                        .as_ref()
                        .is_some_and(|search| search.relation() == lookup.relation())
                        && matches!(
                            projection.output.as_str(),
                            "score" | "spans" | "number" | "position" | "title" | "body"
                        ))
                    || !fields_are_safe(&summary.fields)
                    || !summary
                        .fields
                        .iter()
                        .all(|field| projection.fields.contains(field))
                    || program.compiled.public_windows().is_none_or(|windows| {
                        !windows.iter().any(|window| {
                            window.output == summary.window
                                && window.table == lookup.relation()
                                && window.limit.is_some()
                                && window.projection.as_ref().is_some_and(|fields| {
                                    fields.get("$key").map(String::as_str) == Some("$key")
                                        && !fields.contains_key(&projection.output)
                                })
                        })
                    })
            })
        {
            return Err(invalid());
        }
        Ok(projection)
    }

    pub(super) fn same_detail(&self, other: &Self) -> bool {
        self.output == other.output && self.fields == other.fields
    }

    pub(super) fn can_refresh_detail_from(&self, release: &Self) -> bool {
        self.same_detail(release) && (!self.protects_records() || release.protects_records())
    }

    pub(super) fn present(&self, item: &Value) -> bool {
        item.get(&self.output).is_some()
    }

    pub(super) fn outputs(&self, name: &str) -> bool {
        self.output == name
    }

    pub(super) fn protects_records(&self) -> bool {
        self.protection == Some(Protection::Immutable)
    }

    pub(super) fn child_count(
        &self,
        connection: &Connection,
        workload: &str,
        key: &str,
        field: &str,
    ) -> Result<i64> {
        let path = format!("$.{field}");
        Ok(connection
            .prepare_cached(
                "SELECT CASE WHEN json_type(detail,?3)='array'
                         THEN json_array_length(detail,?3) ELSE 0 END
              FROM row_item_archive WHERE workload=?1 AND row_key=?2",
            )?
            .query_row(params![workload, key, path], |row| row.get(0))
            .optional()?
            .unwrap_or(0))
    }

    pub(super) fn attach(
        &self,
        connection: &Connection,
        workload: &str,
        key: &str,
        item: &mut Map<String, Value>,
        slices: &[super::item_children::ArchiveSlice],
    ) -> Result<()> {
        let paths: Vec<_> = slices
            .iter()
            .map(|slice| format!("$.{}", slice.collection))
            .collect();
        let raw: Option<String> = if let Some(first) = paths.first() {
            connection.prepare_cached(
                "SELECT json_remove(detail,?3,?4) FROM row_item_archive WHERE workload=?1 AND row_key=?2",
            )?.query_row(params![workload, key, first, paths.get(1).unwrap_or(first)], |row| row.get(0)).optional()?
        } else {
            connection
                .prepare_cached(
                    "SELECT detail FROM row_item_archive WHERE workload=?1 AND row_key=?2",
                )?
                .query_row([workload, key], |row| row.get(0))
                .optional()?
        };
        let Some(raw) = raw else { return Ok(()) };
        let mut source: Map<String, Value> = serde_json::from_str(&raw)?;
        let mut projected = fields_from(&self.fields, &mut source);
        for (slice, path) in slices.iter().zip(paths) {
            let mut page = Vec::new();
            if slice.range.limit != 0 {
                let mut select = connection.prepare_cached(
                    "SELECT CASE child.type WHEN 'object' THEN child.value ELSE 'null' END
                     FROM row_item_archive AS archive, json_each(archive.detail,?3) AS child
                     WHERE archive.workload=?1 AND archive.row_key=?2
                     LIMIT ?4 OFFSET ?5",
                )?;
                let mut rows = select.query(params![
                    workload,
                    key,
                    path,
                    slice.range.limit,
                    slice.range.offset
                ])?;
                while let Some(row) = rows.next()? {
                    let raw: String = row.get(0)?;
                    let mut value: Value = serde_json::from_str(&raw)?;
                    if let Some(fields) = value.as_object_mut() {
                        fields.retain(|field, _| slice.selected.contains(field));
                    }
                    page.push(value);
                }
            }
            projected.insert(slice.collection.clone(), Value::Array(page));
        }
        item.insert(self.output.clone(), Value::Object(projected));
        Ok(())
    }
}

fn fields_are_safe(fields: &[String]) -> bool {
    (1..=16).contains(&fields.len())
        && fields.iter().all(|field| safe_name(field))
        && fields.iter().collect::<BTreeSet<_>>().len() == fields.len()
}

fn fields_from(fields: &[String], source: &mut Map<String, Value>) -> Map<String, Value> {
    fields
        .iter()
        .filter_map(|field| source.remove(field).map(|value| (field.clone(), value)))
        .collect()
}

fn project_summaries(
    connection: &Connection,
    workload: &str,
    rows: &mut [Value],
    key_field: &str,
    output: &str,
    fields: Option<&[String]>,
) -> Result<()> {
    let keys = rows
        .iter()
        .filter_map(|row| row[key_field].as_str())
        .collect::<Vec<_>>();
    if keys.is_empty() {
        return Ok(());
    }
    let mut select = connection.prepare_cached(
        "SELECT row_key,summary FROM row_item_archive
         WHERE workload=?1 AND summary IS NOT NULL AND row_key IN (SELECT value FROM json_each(?2))"
    )?;
    let mut summaries = std::collections::BTreeMap::new();
    let mut selected = select.query(rusqlite::params![workload, serde_json::to_string(&keys)?])?;
    while let Some(row) = selected.next()? {
        let key: String = row.get(0)?;
        let raw: String = row.get(1)?;
        let mut summary: Value = serde_json::from_str(&raw)?;
        if let Some(fields) = fields {
            let source = summary
                .as_object_mut()
                .ok_or_else(|| Failure::internal("Invalid captured archive summary"))?;
            summary = Value::Object(fields_from(fields, source));
        }
        summaries.insert(key, summary);
    }
    for row in rows {
        if let Some(summary) = row[key_field]
            .as_str()
            .and_then(|key| summaries.remove(key))
        {
            row[output] = summary;
        }
    }
    Ok(())
}

pub(super) fn project_board(
    connection: &Connection,
    workload: &str,
    program: &Program,
    view: &mut Value,
) -> Result<()> {
    let (window, output, fields) = if let Some((projection, summary)) =
        program.item_archive.as_ref().and_then(|projection| {
            projection
                .summary
                .as_ref()
                .map(|summary| (projection, summary))
        }) {
        (
            summary.window.as_str(),
            projection.output.as_str(),
            Some(summary.fields.as_slice()),
        )
    } else if workload == "topics" && super::topics_search::supported(program) {
        // Retained Topics displays predate declared summary fields.
        ("topics", "archive", None)
    } else {
        return Ok(());
    };
    if let Some(rows) = view[window].as_array_mut() {
        project_summaries(connection, workload, rows, "$key", output, fields)?;
    }
    Ok(())
}

pub(super) fn project_search(
    connection: &Connection,
    workload: &str,
    program: &Program,
    reply: &mut Value,
) -> Result<()> {
    let (output, fields) = if let Some((projection, summary)) =
        program.item_archive.as_ref().and_then(|projection| {
            projection
                .summary
                .as_ref()
                .map(|summary| (projection, summary))
        }) {
        if program
            .public_record
            .as_ref()
            .zip(program.public_search.as_ref())
            .is_none_or(|(record, search)| record.relation() != search.relation())
        {
            return Ok(());
        }
        (projection.output.as_str(), Some(summary.fields.as_slice()))
    } else if workload == "topics" && super::topics_search::supported(program) {
        ("archive", None)
    } else {
        return Ok(());
    };
    let hits = reply["hits"]
        .as_array_mut()
        .ok_or_else(|| Failure::internal("Missing archive search hits"))?;
    project_summaries(connection, workload, hits, "key", output, fields)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presentation_refresh_preserves_archive_protection() {
        let public: Projection = serde_json::from_value(json!({
            "output": "archive", "fields": ["title"]
        }))
        .unwrap();
        let immutable = Projection {
            protection: Some(Protection::Immutable),
            ..public.clone()
        };
        assert!(public.can_refresh_detail_from(&immutable));
        assert!(immutable.can_refresh_detail_from(&immutable));
        assert!(!immutable.can_refresh_detail_from(&public));
    }
}
