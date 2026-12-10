//! Integration for the installed public Topics workload's fixed title/body search.

use std::collections::BTreeSet;

use commonfabric_core_store::search::{self, Document, Query};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{Value, json};

use crate::{Failure, Result};

use super::Program;

const PUBLIC: u32 = 0;

pub(super) fn supported(program: &Program) -> bool {
    let table = &program.plan["tables"]["topics"];
    !program.private_space
        && program.compiled.all_rows_visible()
        && table["read"] == "all"
        && table["fields"]["number"] == "integer"
        && table["fields"]["title"] == "string"
        && table["fields"]["body"] == "string"
        && program.digest == "7be529e239ba4a5e804b6204873068131003b32e4d339580df60cfb4680128db"
}

fn document<'a>(key: &'a str, row: &'a Value) -> Result<Document<'a>> {
    let corrupt = || Failure::new(500, "Invalid public Topics source row");
    Ok(Document {
        key,
        class: PUBLIC,
        position: row["number"].as_i64().ok_or_else(corrupt)?,
        title: row["title"].as_str().ok_or_else(corrupt)?,
        body: row["body"].as_str().ok_or_else(corrupt)?,
    })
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
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_topic_fts_version(
           singleton INTEGER PRIMARY KEY CHECK(singleton=1), version INTEGER NOT NULL
         );",
    )?;
    let version: Option<i64> = tx
        .query_row(
            "SELECT version FROM row_topic_fts_version WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if version == Some(1) {
        search::install(&tx)?;
        tx.commit()?;
        return Ok(());
    }
    if version.is_some() {
        return Err(Failure::new(500, "Unsupported Topics search index version"));
    }
    search::install(&tx)?;
    {
        let mut select = tx.prepare(
            "SELECT row_key,body FROM rows
             WHERE workload='topics' AND scope='' AND relation='topics' ORDER BY row_key",
        )?;
        let mut rows = select.query([])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let body: String = row.get(1)?;
            let value: Value = serde_json::from_str(&body)?;
            search::put(&tx, document(&key, &value)?)?;
        }
    }
    tx.execute("INSERT INTO row_topic_fts_version VALUES (1,1)", [])?;
    tx.commit()?;
    Ok(())
}

pub(super) fn apply(tx: &Transaction<'_>, patches: &Value) -> Result<()> {
    let invalid = || Failure::new(500, "Invalid patch for public Topics index");
    for patch in patches.as_array().ok_or_else(invalid)? {
        if patch["table"] != "topics" {
            continue;
        }
        let key = patch["key"].as_str().ok_or_else(invalid)?;
        match patch.get("row") {
            Some(Value::Null) => search::remove(tx, key)?,
            Some(row) if row.is_object() => search::put(tx, document(key, row)?)?,
            _ => return Err(invalid()),
        }
    }
    Ok(())
}

pub(super) fn read(
    connection: &Connection,
    program: &Program,
    input: &str,
    prefix: bool,
) -> Result<Value> {
    if !supported(program) {
        return Err(Failure::new(404, "Topics search is unavailable"));
    }
    let query = Query::new(input, prefix)
        .map_err(|_| Failure::new(400, "Search supports at most 32 terms and 2048 bytes"))?;
    let Some(revision) = installed_revision(connection, program)? else {
        return Ok(json!({"ok":true,"revision":0,"hits":[]}));
    };

    let hits = search::ranks(connection, &BTreeSet::from([PUBLIC]), &query, false, 20)?;
    let mut select = connection.prepare_cached(
        "SELECT body FROM rows WHERE workload='topics' AND scope='' AND relation='topics' AND row_key=?1",
    )?;
    let mut results = Vec::with_capacity(hits.len());
    for hit in hits {
        let body: String = select.query_row([&hit.key], |row| row.get(0))?;
        let value: Value = serde_json::from_str(&body)?;
        let document = document(&hit.key, &value)?;
        let spans = query
            .spans([document.title, document.body])?
            .into_iter()
            .map(|span| json!({"field":span.field,"start":span.start,"end":span.end}))
            .collect::<Vec<_>>();
        results.push(json!({
            "key":hit.key,"number":document.position,"title":document.title,"body":document.body,
            "score":hit.score,"spans":spans
        }));
    }
    Ok(json!({"ok":true,"revision":revision,"hits":results}))
}
