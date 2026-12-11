//! Workload-isolated indexed search over an explicitly public projection.

use std::collections::BTreeSet;

use commonfabric_core_store::search::{self, Document, Hit, Query};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{Failure, Result};

use super::{Program, row_storage};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    window: String,
    position: String,
    title: String,
    body: String,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Binding {
    relation: String,
    position: String,
    title: String,
    body: String,
}

pub(super) fn unknown() -> Failure {
    Failure::new(404, "Public search is unavailable")
}

impl Binding {
    pub(super) fn relation(&self) -> &str {
        &self.relation
    }

    pub(super) fn verify(spec: &Value, program: &Program) -> Result<Self> {
        let invalid = || {
            Failure::new(
                409,
                "Public search requires a bounded public keyed projection with an Integer position and two text fields",
            )
        };
        let declared: Declaration = serde_json::from_value(spec.clone()).map_err(|_| invalid())?;
        if program.private_space {
            return Err(invalid());
        }
        let windows = program.compiled.public_windows().ok_or_else(invalid)?;
        let window = windows
            .iter()
            .find(|entry| entry.output == declared.window && entry.limit.is_some())
            .ok_or_else(invalid)?;
        let columns = window
            .projection
            .as_ref()
            .filter(|fields| fields.get("$key").map(String::as_str) == Some("$key"))
            .ok_or_else(invalid)?;
        let fields = &program.plan["tables"][&window.table]["fields"];
        let projected = |name: &str, expected| {
            columns
                .get(name)
                .filter(|column| column.as_str() != "issuer" && fields[*column] == expected)
                .cloned()
                .ok_or_else(invalid)
        };
        let title = projected(&declared.title, "string")?;
        let body = projected(&declared.body, "string")?;
        if title == body {
            return Err(invalid());
        }
        Ok(Self {
            relation: window.table.clone(),
            position: projected(&declared.position, "integer")?,
            title,
            body,
        })
    }

    fn document<'a>(
        &self,
        class: u32,
        key: &'a str,
        row: &'a Map<String, Value>,
    ) -> Result<Document<'a>> {
        let invalid = || {
            Failure::new(
                500,
                "Stored row does not match the public search projection",
            )
        };
        let text = |field: &str| row.get(field).and_then(Value::as_str).ok_or_else(invalid);
        Ok(Document {
            key,
            class,
            position: row
                .get(&self.position)
                .and_then(Value::as_i64)
                .ok_or_else(invalid)?,
            title: text(&self.title)?,
            body: text(&self.body)?,
        })
    }
}

fn class(db: &Connection, workload: &str) -> Result<u32> {
    db.prepare_cached("SELECT class FROM row_public_search_bindings WHERE workload=?")?
        .query_row([workload], |row| row.get(0))
        .optional()?
        .ok_or_else(unknown)
}

fn key_prefix(class: u32) -> String {
    format!("public/{class}/")
}

fn put(
    tx: &Transaction<'_>,
    binding: &Binding,
    class: u32,
    key: &str,
    row: &Map<String, Value>,
) -> Result<()> {
    let key = key_prefix(class) + key;
    check_key(tx, class, &key)?;
    search::put(tx, binding.document(class, &key, row)?)?;
    Ok(())
}

fn check_key(db: &Connection, class: u32, key: &str) -> Result<()> {
    let prior: Option<u32> = db
        .prepare_cached("SELECT class FROM row_topic_fts_rows WHERE key=?")?
        .query_row([key], |row| row.get(0))
        .optional()?;
    if prior.is_some_and(|prior| prior != class) {
        return Err(Failure::new(
            409,
            "Public search key belongs to another index",
        ));
    }
    Ok(())
}

pub(super) fn install(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    let Some(binding) = program.public_search.as_deref() else {
        return Ok(());
    };
    search::install(tx)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_public_search_bindings(
           workload TEXT PRIMARY KEY, class INTEGER NOT NULL UNIQUE CHECK(class>0), binding TEXT NOT NULL
         ) WITHOUT ROWID;",
    )?;
    let stored: Option<String> = tx
        .prepare_cached("SELECT binding FROM row_public_search_bindings WHERE workload=?")?
        .query_row([workload], |row| row.get(0))
        .optional()?;
    let declaration = serde_json::to_string(binding)?;
    if let Some(stored) = stored {
        if stored != declaration {
            return Err(Failure::new(
                409,
                "Stored public search has a different field binding",
            ));
        }
        return Ok(());
    }
    let class: u32 = tx.query_row(
        "INSERT INTO row_public_search_bindings
         SELECT ?1,coalesce(max(class),0)+1,?2 FROM row_public_search_bindings
         RETURNING class",
        params![workload, declaration],
        |row| row.get(0),
    )?;
    index_rows(tx, workload, binding, class)
}

fn index_rows(tx: &Transaction<'_>, workload: &str, binding: &Binding, class: u32) -> Result<()> {
    row_storage::visit(tx, workload, "", Some(&binding.relation), |_, key, row| {
        put(tx, binding, class, key, &row.decode()?)?;
        Ok(true)
    })?;
    Ok(())
}

/// Recreate derived search rows after a checkpoint fork replaces its source image.
pub(super) fn rebuild(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    let Some(binding) = program.public_search.as_deref() else {
        return Ok(());
    };
    let class = class(tx, workload)?;
    let keys = tx
        .prepare_cached("SELECT key FROM row_topic_fts_rows WHERE class=?")?
        .query_map([class], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for key in keys {
        search::remove(tx, &key)?;
    }
    index_rows(tx, workload, binding, class)
}

pub(super) fn apply(
    tx: &Transaction<'_>,
    workload: &str,
    program: &Program,
    patches: &Value,
) -> Result<()> {
    let binding = program.public_search.as_deref().ok_or_else(unknown)?;
    let class = class(tx, workload)?;
    let invalid = || Failure::new(500, "Invalid public search row patch");
    for patch in patches.as_array().ok_or_else(invalid)? {
        if patch["table"] != binding.relation {
            continue;
        }
        let key = patch["key"].as_str().ok_or_else(invalid)?;
        match patch.get("row") {
            Some(Value::Null) => {
                let key = key_prefix(class) + key;
                check_key(tx, class, &key)?;
                search::remove(tx, &key)?;
            }
            Some(Value::Object(row)) => put(tx, binding, class, key, row)?,
            _ => return Err(invalid()),
        }
    }
    Ok(())
}

pub(super) fn hit(query: &Query, matched: &Hit, document: Document<'_>) -> Result<Value> {
    if document.position != matched.position {
        return Err(Failure::new(
            500,
            "Public search source does not match its index",
        ));
    }
    let spans = query
        .spans([document.title, document.body])?
        .into_iter()
        .map(|span| json!({"field":span.field,"start":span.start,"end":span.end}))
        .collect::<Vec<_>>();
    Ok(json!({
        "key":document.key,"number":document.position,"title":document.title,"body":document.body,
        "score":matched.score,"spans":spans
    }))
}

fn query(input: &str, prefix: bool) -> Result<Query> {
    Query::new(input, prefix)
        .map_err(|_| Failure::new(400, "Search supports at most 32 terms and 2048 bytes"))
}

fn revision(db: &Connection, workload: &str, program: &Program) -> Result<i64> {
    let stored: Option<(String, i64)> = db
        .prepare_cached("SELECT plan_hash,revision FROM spaces WHERE workload=? AND scope=''")?
        .query_row([workload], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    match stored {
        Some((digest, revision)) if digest == program.digest => Ok(revision),
        Some(_) => Err(Failure::new(
            409,
            "Stored records belong to a different plan version",
        )),
        None => Ok(0),
    }
}

fn reply(
    db: &Connection,
    workload: &str,
    binding: &Binding,
    class: u32,
    query: &Query,
    revision: i64,
    ranks: &[Hit],
) -> Result<Value> {
    let prefix = key_prefix(class);
    let hits = ranks
        .iter()
        .map(|matched| {
            let key = matched.key.strip_prefix(&prefix).ok_or_else(unknown)?;
            let row = row_storage::seek(db, workload, "", &binding.relation, key)?
                .ok_or_else(|| Failure::new(500, "A public search hit has no source row"))?;
            hit(query, matched, binding.document(class, key, &row)?)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"ok":true,"revision":revision,"hits":hits}))
}

pub(super) fn read(
    db: &Connection,
    workload: &str,
    program: &Program,
    input: &str,
    prefix: bool,
) -> Result<Value> {
    let binding = program.public_search.as_deref().ok_or_else(unknown)?;
    let class = class(db, workload)?;
    let revision = revision(db, workload, program)?;
    let query = query(input, prefix)?;
    let ranks = search::ranks(db, &BTreeSet::from([class]), &query, false, 20)?;
    reply(db, workload, binding, class, &query, revision, &ranks)
}

pub(crate) struct Window {
    query: Query,
    search: search::Window,
}

impl Window {
    pub(crate) fn new(input: &str, prefix: bool) -> Result<Self> {
        let query = query(input, prefix)?;
        let search = search::Window::new(query.clone(), BTreeSet::new(), false, 20);
        Ok(Self { query, search })
    }

    pub(super) fn update(
        &mut self,
        db: &mut Connection,
        workload: &str,
        program: &Program,
    ) -> Result<Value> {
        let binding = program.public_search.as_deref().ok_or_else(unknown)?;
        let class = class(db, workload)?;
        let revision = revision(db, workload, program)?;
        self.search.authorize(BTreeSet::from([class]));
        self.search.update(db)?;
        reply(
            db,
            workload,
            binding,
            class,
            &self.query,
            revision,
            self.search.rows(),
        )
    }
}
