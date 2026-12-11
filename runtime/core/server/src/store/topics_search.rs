//! Integration for the installed public Topics workload's fixed title/body search.

use std::collections::BTreeSet;

use commonfabric_core_store::search::{self, Document, Query};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{Value, json};

use crate::{Failure, Result};

use super::{Program, topics_activity, topics_mentions};

const PUBLIC: u32 = 0;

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
        )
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
         );
         CREATE TABLE IF NOT EXISTS public_topic_archive(
           row_key TEXT PRIMARY KEY, summary TEXT NOT NULL, detail TEXT NOT NULL
         ) WITHOUT ROWID;",
    )?;
    if topics_activity::supported(program) {
        topics_activity::install(&tx)?;
    }
    topics_mentions::install(&tx)?;
    if super::topics_links::supported(program) {
        super::topics_links::install(&tx)?;
    }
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
            Some(Value::Null) => {
                search::remove(tx, key)?;
                topics_mentions::remove(tx, key)?;
            }
            Some(row) if row.is_object() => {
                let document = document(key, row)?;
                search::put(tx, document)?;
                topics_mentions::replace(tx, key, row)?;
            }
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
    response(connection, program, &query, revision, &hits)
}

fn response(
    connection: &Connection,
    program: &Program,
    query: &Query,
    revision: i64,
    hits: &[search::Hit],
) -> Result<Value> {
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
        let mut result = json!({
            "key":hit.key,"number":document.position,"title":document.title,"body":document.body,
            "score":hit.score,"spans":spans
        });
        if topics_activity::supported(program) {
            result["activity"] = json!(topics_activity::summary(connection, &hit.key)?);
        }
        results.push(result);
    }
    archive_summaries(connection, &mut results, "key")?;
    Ok(json!({"ok":true,"revision":revision,"hits":results}))
}

pub(crate) struct TopicSearch {
    query: Query,
    maintained: search::Window,
}

impl TopicSearch {
    pub(crate) fn new(input: &str, prefix: bool) -> Result<Self> {
        let query = Query::new(input, prefix)
            .map_err(|_| Failure::new(400, "Search supports at most 32 terms and 2048 bytes"))?;
        let maintained = search::Window::new(query.clone(), BTreeSet::from([PUBLIC]), false, 20);
        Ok(Self { query, maintained })
    }

    pub(super) fn update(
        &mut self,
        connection: &mut Connection,
        program: &Program,
    ) -> Result<Value> {
        if !supported(program) {
            return Err(Failure::new(404, "Topics search is unavailable"));
        }
        let revision = installed_revision(connection, program)?.unwrap_or(0);
        self.maintained.update(connection)?;
        response(
            connection,
            program,
            &self.query,
            revision,
            self.maintained.rows(),
        )
    }
}

fn projection(document: Document<'_>, body: bool) -> Value {
    let mut value = json!({
        "key": document.key,
        "number": document.position,
        "title": document.title,
    });
    if body {
        value["body"] = json!(document.body);
    }
    value
}

pub(super) fn is_archived(connection: &Connection, key: &str) -> Result<bool> {
    Ok(connection
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM public_topic_archive WHERE row_key=?1)")?
        .query_row([key], |row| row.get(0))?)
}

pub(super) fn detail(
    connection: &Connection,
    program: &Program,
    key: &str,
    actor: &crate::session_role::Session,
) -> Result<Value> {
    if !supported(program) || installed_revision(connection, program)?.is_none() {
        return Err(Failure::new(404, "Unknown topic"));
    }
    let source: Option<String> = connection.query_row(
        "SELECT body FROM rows WHERE workload='topics' AND scope='' AND relation='topics' AND row_key=?1",
        [key], |row|row.get(0),
    ).optional()?;
    let row: Value =
        serde_json::from_str(&source.ok_or_else(|| Failure::new(404, "Unknown topic"))?)?;
    let mut topic = projection(document(key, &row)?, true);
    let archived: Option<String> = connection
        .prepare_cached("SELECT detail FROM public_topic_archive WHERE row_key=?1")?
        .query_row([key], |r| r.get(0))
        .optional()?;
    if let Some(archived) = archived {
        topic["archive"] = serde_json::from_str(&archived)?;
    } else if matches!(
        program.digest.as_str(),
        topics_activity::TOPICS_V5 | topics_activity::TOPICS_V6
    ) {
        let own = row["issuer"].as_str() == Some(actor.id.as_str());
        topic["authorship"] = json!(if own { "you" } else { "a local member" });
        topic["canEdit"] = json!(own && actor.role == crate::session_role::Role::Writer);
    }
    if topics_activity::supported(program) {
        topic["discussion"] = topics_activity::discussion(connection, program, key)?;
    }
    topics_mentions::detail(connection, &mut topic)?;
    if super::topics_links::supported(program) {
        topic["webLinks"] = super::topics_links::detail(
            connection,
            key,
            actor.role == crate::session_role::Role::Writer,
        )?;
    }
    let stamp = super::hash(topic.to_string().as_bytes());
    Ok(json!({"ok":true,"topic":topic,"stamp":stamp}))
}

/// Join captured public metadata only to rows already admitted to this viewer.
fn archive_summaries(connection: &Connection, topics: &mut [Value], key: &str) -> Result<()> {
    let keys = topics
        .iter()
        .filter_map(|row| row[key].as_str())
        .collect::<Vec<_>>();
    if keys.is_empty() {
        return Ok(());
    }
    let mut select = connection.prepare_cached(
        "SELECT row_key,summary FROM public_topic_archive WHERE row_key IN (SELECT value FROM json_each(?1))"
    )?;
    let mut summaries = std::collections::BTreeMap::new();
    let mut rows = select.query([serde_json::to_string(&keys)?])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let encoded: String = row.get(1)?;
        summaries.insert(id, serde_json::from_str::<Value>(&encoded)?);
    }
    for topic in topics {
        if let Some(summary) = topic[key].as_str().and_then(|id| summaries.remove(id)) {
            topic["archive"] = summary;
        }
    }
    Ok(())
}

/// Supply off-window reference titles without expanding the board's own window.
pub(super) fn reference_titles(connection: &Connection, view: &mut Value) -> Result<()> {
    if let Some(topics) = view["topics"].as_array_mut() {
        archive_summaries(connection, topics, "$key")?;
    }
    let displayed = view["topics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|topic| topic["$key"].as_str())
        .collect::<BTreeSet<_>>();
    let related = view["references"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|link| {
            link["sourceId"]
                .as_str()
                .is_some_and(|id| displayed.contains(id))
        })
        .filter_map(|link| link["targetId"].as_str())
        .filter(|key| !displayed.contains(key))
        .collect::<BTreeSet<_>>();
    if related.is_empty() {
        return Ok(());
    }
    let mut select = connection.prepare_cached(
        "SELECT body FROM rows WHERE workload='topics' AND scope='' AND relation='topics' AND row_key=?1",
    )?;
    let mut summaries = Vec::with_capacity(related.len());
    for key in related {
        let source: Option<String> = select.query_row([key], |row| row.get(0)).optional()?;
        if let Some(source) = source {
            let row: Value = serde_json::from_str(&source)?;
            summaries.push(projection(document(key, &row)?, false));
        }
    }
    if !summaries.is_empty() {
        view["referencedTopics"] = json!(summaries);
    }
    Ok(())
}
