//! Topics compatibility projections for the board and archived discussions.

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{Map, Value, json};

use crate::{Failure, Result};

use super::{Program, topics_activity, topics_mentions};

pub(super) fn supported(program: &Program) -> bool {
    let table = &program.plan["tables"]["topics"];
    !program.private_space
        && program.compiled.all_rows_visible()
        && table["read"] == "all"
        && table["fields"]["number"] == "integer"
        && table["fields"]["title"] == "string"
        && table["fields"]["body"] == "string"
        && matches!(
            program.digest.as_str(),
            topics_activity::TOPICS_V2
                | topics_activity::TOPICS_V3
                | topics_activity::TOPICS_V4
                | topics_activity::TOPICS_V5
                | topics_activity::TOPICS_V6
                | topics_activity::TOPICS_V7
        )
}

pub(super) fn retains_legacy_mentions(program: &Program) -> bool {
    program.digest != topics_activity::TOPICS_V7
}

fn installed_revision(connection: &Connection, program: &Program) -> Result<Option<i64>> {
    let stored: Option<(String, i64)> = connection
        .query_row(
            "SELECT plan_hash,revision FROM spaces WHERE workload='topics' AND scope=''",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match stored {
        Some((digest, _)) if digest != program.digest => Err(Failure::new(
            409,
            "Stored rows belong to a different Topics plan version",
        )),
        Some((_, revision)) => Ok(Some(revision)),
        None => Ok(None),
    }
}

pub(super) fn install(connection: &mut Connection, program: &Program) -> Result<()> {
    if !supported(program) {
        return Ok(());
    }
    match installed_revision(connection, program) {
        Err(error) if error.status.as_u16() == 409 => {
            // Other workloads can still run while Topics requires a migration.
            return Ok(());
        }
        result => {
            result?;
        }
    }
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if topics_activity::supported(program) {
        topics_activity::install(&tx)?;
    }
    if retains_legacy_mentions(program) {
        topics_mentions::install(&tx)?;
    }
    if super::topics_links::supported(program) && program.digest != topics_activity::TOPICS_V7 {
        super::topics_links::install(&tx)?;
    }
    tx.commit()?;
    Ok(())
}

/// Retire the old Topics-only search namespace after the declared index is built.
pub(super) fn retire_legacy_index(tx: &Transaction<'_>, program: &Program) -> Result<()> {
    if program.public_search.is_none() || !supported(program) {
        return Ok(());
    }
    let legacy: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='row_topic_fts_version')",
        [],
        |row| row.get(0),
    )?;
    if !legacy {
        return Ok(());
    }
    let version: Option<i64> = tx
        .query_row(
            "SELECT version FROM row_topic_fts_version WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    match version {
        None => return Ok(()),
        Some(1) => {}
        Some(_) => return Err(Failure::new(409, "Unknown legacy Topics search index")),
    }
    let keys = tx
        .prepare_cached("SELECT key FROM row_topic_fts_rows WHERE class=0")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for key in keys {
        commonfabric_core_store::search::remove(tx, &key)?;
    }
    // A previous binary can reconstruct this derived index if rolled back.
    tx.execute("DELETE FROM row_topic_fts_version WHERE singleton=1", [])?;
    Ok(())
}

pub(super) fn apply(tx: &Transaction<'_>, patches: &Value) -> Result<()> {
    let invalid = || Failure::new(500, "Invalid patch for Topics references");
    for patch in patches.as_array().ok_or_else(invalid)? {
        if patch["table"] != "topics" {
            continue;
        }
        let key = patch["key"].as_str().ok_or_else(invalid)?;
        match patch.get("row") {
            Some(Value::Null) => topics_mentions::remove(tx, key)?,
            Some(row) if row.is_object() => topics_mentions::replace(tx, key, row)?,
            _ => return Err(invalid()),
        }
    }
    Ok(())
}

pub(super) fn enrich_search(
    connection: &Connection,
    program: &Program,
    reply: &mut Value,
) -> Result<()> {
    let hits = reply["hits"]
        .as_array_mut()
        .ok_or_else(|| Failure::new(500, "Missing Topics search hit array"))?;
    for hit in hits.iter_mut() {
        let key = hit["key"]
            .as_str()
            .ok_or_else(|| Failure::new(500, "Missing Topics hit key"))?;
        if topics_activity::supported(program) {
            hit["activity"] = json!(topics_activity::summary(connection, key)?);
        }
    }
    Ok(())
}

fn projection(key: &str, row: &Map<String, Value>) -> Result<Value> {
    let invalid = || Failure::new(500, "Invalid public Topics source row");
    Ok(json!({
        "key": key,
        "number": row.get("number").and_then(Value::as_i64).ok_or_else(invalid)?,
        "title": row.get("title").and_then(Value::as_str).ok_or_else(invalid)?,
        "body": row.get("body").and_then(Value::as_str).ok_or_else(invalid)?,
    }))
}

pub(super) fn is_archived(connection: &Connection, key: &str) -> Result<bool> {
    Ok(connection
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM row_item_archive WHERE workload='topics' AND row_key=?1)",
        )?
        .query_row([key], |row| row.get(0))?)
}

pub(super) fn detail(
    connection: &Connection,
    program: &Program,
    key: &str,
    actor: &crate::session_role::Session,
) -> Result<Value> {
    if !supported(program) {
        return Err(Failure::new(404, "Unknown topic"));
    }
    let (row, mut topic) = if let Some(lookup) = &program.public_record
        && lookup.projects("topics", &["number", "title", "body"])
    {
        let saved = lookup
            .read(connection, "topics", program, key)
            .map_err(|error| {
                if error.status.as_u16() == 404 {
                    Failure::new(404, "Unknown topic")
                } else {
                    error
                }
            })?;
        (saved.source, Value::Object(saved.projection))
    } else {
        // Retained artifacts already supported this detail route.
        if installed_revision(connection, program)?.is_none() {
            return Err(Failure::new(404, "Unknown topic"));
        }
        let row = super::row_storage::seek(connection, "topics", "", "topics", key)?
            .ok_or_else(|| Failure::new(404, "Unknown topic"))?;
        let topic = projection(key, &row)?;
        (row, topic)
    };
    let archived: Option<String> = connection
        .prepare_cached(
            "SELECT detail FROM row_item_archive WHERE workload='topics' AND row_key=?1",
        )?
        .query_row([key], |r| r.get(0))
        .optional()?;
    if let Some(archived) = archived {
        topic["archive"] = serde_json::from_str(&archived)?;
    }
    // This route is retained for earlier clients and also follows the current binding.
    if let Some(window) = &program.public_item_window {
        window.attach(connection, "topics", key, actor.role, &mut topic)?;
    }
    enrich_detail(connection, program, key, actor, &row, &mut topic, None)?;
    if let Some(window) = &program.public_edited_window {
        window.attach(connection, "topics", key, None, &mut topic)?;
        if window.supplies("discussion", "comments") {
            bridge_edited_count(&mut topic)?;
        }
    }
    if let Some(prose) = &program.public_prose_references {
        prose.attach(connection, "topics", &mut topic)?;
    }
    let stamp = super::hash(topic.to_string().as_bytes());
    Ok(json!({"ok":true,"topic":topic,"stamp":stamp}))
}

pub(super) fn bridge_edited_count(item: &mut Value) -> Result<()> {
    let detail = item["discussion"]
        .as_object_mut()
        .ok_or_else(|| Failure::internal("Missing indexed discussion"))?;
    if let Some(count) = detail.remove("count") {
        detail.insert("commentCount".into(), count);
    }
    Ok(())
}

pub(super) fn enrich_detail(
    connection: &Connection,
    program: &Program,
    key: &str,
    actor: &crate::session_role::Session,
    row: &Map<String, Value>,
    topic: &mut Value,
    discussion_slice: Option<super::item_children::Slice>,
) -> Result<()> {
    if topic.get("archive").is_none()
        && matches!(
            program.digest.as_str(),
            topics_activity::TOPICS_V5 | topics_activity::TOPICS_V6 | topics_activity::TOPICS_V7
        )
    {
        let own = row.get("issuer").and_then(Value::as_str) == Some(actor.id.as_str());
        topic["authorship"] = json!(if own { "you" } else { "a local member" });
        topic["canEdit"] = json!(own && actor.role == crate::session_role::Role::Writer);
    }
    if let Some(activity) = program
        .activity_window
        .as_ref()
        .filter(|window| window.authored_metadata())
    {
        topic["discussion"] = activity
            .item_metadata(connection, "topics", key)?
            .ok_or_else(|| Failure::new(404, "Unknown topic"))?;
    } else if topics_activity::supported(program) {
        topic["discussion"] = if program
            .public_edited_window
            .as_ref()
            .is_some_and(|window| window.supplies("discussion", "comments"))
        {
            topics_activity::summary(connection, key)?
                .ok_or_else(|| Failure::new(404, "Unknown topic"))?
        } else {
            topics_activity::discussion(connection, program, key, discussion_slice)?
        };
    }
    if program.public_prose_references.is_none() && retains_legacy_mentions(program) {
        topics_mentions::detail(connection, topic)?;
    }
    if super::topics_links::supported(program)
        && program
            .public_item_window
            .as_ref()
            .is_none_or(|window| !window.supplies("webLinks"))
    {
        topic["webLinks"] = super::topics_links::detail(
            connection,
            key,
            actor.role == crate::session_role::Role::Writer,
        )?;
    }
    Ok(())
}

// Archived plans predate authored lookups. Bind their reviewed declaration at
// load time; their views use the same verified lookup as the source successor.
pub(super) fn bind_retained_reference_lookup(program: &mut Program) -> Result<()> {
    if program.reference_lookup.is_none() && supported(program) {
        let declaration = json!({
            "window":"topics", "links":"references", "sourceKey":"sourceId",
            "targetKey":"targetId", "output":"referencedTopics", "fields":["number","title"],
        });
        program.reference_lookup = Some(super::reference_lookup::Lookup::verify(
            &declaration,
            program,
        )?);
    }
    Ok(())
}
