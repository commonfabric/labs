//! Indexed bracket references over the checked numeric public item route.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Failure, Result};

use super::{
    Program,
    prose_spans::{LINK_LIMIT, MAX_NUMBER, excerpt, mentions, render},
    row_storage,
};

const INCOMING: &str = "SELECT e.source_number,e.source_key
    FROM row_public_prose_edges AS e INDEXED BY row_public_prose_reverse
    WHERE e.workload=?1 AND e.target_number=?2
      AND NOT EXISTS(SELECT 1 FROM row_item_archive AS a WHERE a.workload=e.workload AND a.row_key=e.source_key)
    ORDER BY e.source_number,e.source_key LIMIT ?3";
const OUTGOING: &str = "SELECT e.target_number,t.row_key
    FROM row_public_prose_edges AS e JOIN row_public_prose_items AS t
      ON t.workload=e.workload AND t.number=e.target_number
    WHERE e.workload=?1 AND e.source_key=?2 ORDER BY e.target_number LIMIT ?3";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    window: String,
    number: String,
    title: String,
    body: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Binding {
    relation: String,
    number: String,
    title: String,
    body: String,
    number_output: String,
    body_output: String,
    archive: Option<String>,
}

impl Binding {
    pub(super) fn verify(value: &Value, display: &Value, program: &Program) -> Result<Self> {
        let refuse = || Failure::new(409, "Invalid checked public item prose references");
        let declaration: Declaration =
            serde_json::from_value(value.clone()).map_err(|_| refuse())?;
        let item = program.public_record.as_ref().ok_or_else(refuse)?;
        let windows = program.compiled.public_windows().ok_or_else(refuse)?;
        if program.private_space
            || !matches!(program.item_key, Some(super::ItemKey::Number))
            || declaration.number != "number"
            || declaration.title == declaration.body
            || [
                "mentions",
                "backlinks",
                "bodyParts",
                "moreMentions",
                "moreBacklinks",
            ]
            .iter()
            .any(|field| item.includes(field))
        {
            return Err(refuse());
        }
        let window = windows
            .iter()
            .find(|window| {
                window.output == declaration.window
                    && window.table == item.relation()
                    && window.limit.is_some()
            })
            .ok_or_else(refuse)?;
        let columns = window.projection.as_ref().ok_or_else(refuse)?;
        if columns.get("$key").map(String::as_str) != Some("$key") {
            return Err(refuse());
        }
        let schema = &program.plan["tables"][&window.table]["fields"];
        let column = |output: &str, kind| {
            columns
                .get(output)
                .filter(|column| {
                    item.includes(output) && column.as_str() != "issuer" && schema[*column] == kind
                })
                .cloned()
                .ok_or_else(refuse)
        };
        Ok(Self {
            number: column(&declaration.number, "integer")?,
            title: column(&declaration.title, "string")?,
            body: column(&declaration.body, "string")?,
            relation: window.table.clone(),
            number_output: declaration.number,
            body_output: declaration.body,
            archive: display["publicItemArchive"]["output"]
                .as_str()
                .filter(|output| {
                    program
                        .item_archive
                        .as_ref()
                        .is_some_and(|binding| binding.outputs(output))
                })
                .map(str::to_owned),
        })
    }

    fn replace(&self, tx: &Transaction<'_>, workload: &str, key: &str, row: &Value) -> Result<()> {
        tx.execute(
            "DELETE FROM row_public_prose_edges WHERE workload=? AND source_key=?",
            params![workload, key],
        )?;
        tx.execute(
            "DELETE FROM row_public_prose_items WHERE workload=? AND row_key=?",
            params![workload, key],
        )?;
        if row.is_null() {
            return Ok(());
        }
        let number = row[&self.number].as_i64().ok_or_else(corrupt)?;
        let body = row[&self.body].as_str().ok_or_else(corrupt)?;
        if !canonical(number, key) {
            return Ok(());
        }
        tx.execute(
            "INSERT INTO row_public_prose_items VALUES(?,?,?)",
            params![workload, number, key],
        )?;
        if archived(tx, workload, key)? {
            return Ok(());
        }
        let mut write =
            tx.prepare_cached("INSERT OR IGNORE INTO row_public_prose_edges VALUES(?,?,?,?)")?;
        for span in mentions(body) {
            if span.number != number {
                write.execute(params![workload, key, number, span.number])?;
            }
        }
        Ok(())
    }

    pub(super) fn advance(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        patches: &Value,
        revision: i64,
    ) -> Result<()> {
        for patch in patches.as_array().ok_or_else(corrupt)? {
            if patch["table"] == self.relation {
                self.replace(
                    tx,
                    workload,
                    patch["key"].as_str().ok_or_else(corrupt)?,
                    &patch["row"],
                )?;
            }
        }
        mark(tx, workload, revision)
    }

    fn build(&self, tx: &Transaction<'_>, workload: &str, revision: i64) -> Result<()> {
        tx.execute(
            "DELETE FROM row_public_prose_edges WHERE workload=?",
            [workload],
        )?;
        tx.execute(
            "DELETE FROM row_public_prose_items WHERE workload=?",
            [workload],
        )?;
        row_storage::visit(tx, workload, "", Some(&self.relation), |_, key, row| {
            self.replace(tx, workload, key, &Value::Object(row.decode()?))?;
            Ok(true)
        })?;
        mark(tx, workload, revision)
    }

    fn resolve(
        &self,
        db: &Connection,
        workload: &str,
        number: i64,
        key: &str,
    ) -> Result<Option<Value>> {
        if !canonical(number, key) {
            return Ok(None);
        }
        let data = row_storage::seek(db, workload, "", &self.relation, key)?;
        let Some(data) = data else { return Ok(None) };
        if data[&self.number].as_i64() != Some(number) {
            return Ok(None);
        }
        let label = data[&self.title].as_str().ok_or_else(corrupt)?;
        Ok(Some(
            json!({"number":number,"key":key,"title":excerpt(label)}),
        ))
    }

    fn captured(
        &self,
        db: &Connection,
        workload: &str,
        array: &Value,
    ) -> Result<BTreeMap<i64, Value>> {
        let mut resolved = BTreeMap::new();
        for entry in array.as_array().into_iter().flatten().take(LINK_LIMIT + 1) {
            let (Some(number), Some(key)) = (entry["number"].as_i64(), entry["key"].as_str())
            else {
                continue;
            };
            if let Some(value) = self.resolve(db, workload, number, key)? {
                resolved.insert(number, value);
            }
        }
        Ok(resolved)
    }

    pub(super) fn attach(&self, db: &Connection, workload: &str, item: &mut Value) -> Result<()> {
        if super::has_cfc_metadata(db)? {
            return Err(Failure::new(
                409,
                "Public prose references require an unlabeled store",
            ));
        }
        let key = item["key"].as_str().ok_or_else(corrupt)?;
        let number = item[&self.number_output].as_i64().ok_or_else(corrupt)?;
        if !canonical(number, key) {
            return Err(corrupt());
        }
        let captured = self
            .archive
            .as_ref()
            .map_or(&Value::Null, |name| &item[name]);
        let mut outgoing = self.captured(db, workload, &captured["mentions"])?;
        let mut incoming = self.captured(db, workload, &captured["backlinks"])?;
        if captured.is_null() {
            let mut read = db.prepare_cached(OUTGOING)?;
            let mut rows = read.query(params![workload, key, LINK_LIMIT + 1])?;
            while let Some(row) = rows.next()? {
                let (target, target_key): (i64, String) = (row.get(0)?, row.get(1)?);
                if let Some(link) = self.resolve(db, workload, target, &target_key)? {
                    outgoing.insert(target, link);
                }
            }
        }
        let mut read = db.prepare_cached(INCOMING)?;
        let mut rows = read.query(params![workload, number, LINK_LIMIT + 1])?;
        while let Some(row) = rows.next()? {
            let (source, source_key): (i64, String) = (row.get(0)?, row.get(1)?);
            if let Some(link) = self.resolve(db, workload, source, &source_key)? {
                incoming.insert(source, link);
            }
        }

        render(
            item,
            self.archive.as_deref(),
            &self.body_output,
            outgoing,
            incoming,
        )
    }
}

fn corrupt() -> Failure {
    Failure::internal("Invalid checked item prose reference")
}

fn canonical(number: i64, key: &str) -> bool {
    (1..=MAX_NUMBER).contains(&number) && key == format!("[{number}]")
}

fn archived(db: &Connection, workload: &str, key: &str) -> Result<bool> {
    Ok(db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM row_item_archive WHERE workload=? AND row_key=?)",
        )?
        .query_row(params![workload, key], |row| row.get(0))?)
}

fn revision(db: &Connection, workload: &str) -> Result<i64> {
    Ok(db
        .prepare_cached("SELECT revision FROM spaces WHERE workload=? AND scope=''")?
        .query_row([workload], |row| row.get(0))
        .optional()?
        .unwrap_or(0))
}

fn mark(tx: &Transaction<'_>, workload: &str, revision: i64) -> Result<()> {
    if tx.execute(
        "UPDATE row_public_prose_bindings SET revision=? WHERE workload=?",
        params![revision, workload],
    )? != 1
    {
        return Err(corrupt());
    }
    Ok(())
}

pub(super) fn install(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    let Some(binding) = program.public_prose_references.as_deref() else {
        return Ok(());
    };
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_public_prose_bindings(
           workload TEXT PRIMARY KEY,binding TEXT NOT NULL,revision INTEGER NOT NULL
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS row_public_prose_items(
           workload TEXT NOT NULL,number INTEGER NOT NULL,row_key TEXT NOT NULL,
           PRIMARY KEY(workload,number), UNIQUE(workload,row_key)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS row_public_prose_edges(
           workload TEXT NOT NULL,source_key TEXT NOT NULL,source_number INTEGER NOT NULL,target_number INTEGER NOT NULL,
           PRIMARY KEY(workload,source_key,target_number)
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS row_public_prose_reverse
           ON row_public_prose_edges(workload,target_number,source_number,source_key);
         CREATE TRIGGER IF NOT EXISTS row_public_prose_archive_insert AFTER INSERT ON row_item_archive
         BEGIN UPDATE row_public_prose_bindings SET revision=-1 WHERE workload=NEW.workload; END;
         CREATE TRIGGER IF NOT EXISTS row_public_prose_archive_delete AFTER DELETE ON row_item_archive
         BEGIN UPDATE row_public_prose_bindings SET revision=-1 WHERE workload=OLD.workload; END;",
    )?;
    let current = revision(tx, workload)?;
    let encoded = serde_json::to_string(binding)?;
    let stored: Option<(String, i64)> = tx
        .prepare_cached("SELECT binding,revision FROM row_public_prose_bindings WHERE workload=?")?
        .query_row([workload], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    if let Some((prior, indexed)) = stored {
        if prior != encoded {
            return Err(Failure::new(
                409,
                "Stored prose references have a different binding",
            ));
        }
        if current == indexed {
            return Ok(());
        }
    } else {
        tx.execute(
            "INSERT INTO row_public_prose_bindings VALUES(?,?,?)",
            params![workload, encoded, current],
        )?;
    }
    binding.build(tx, workload, current)
}

pub(super) fn rebuild(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    if let Some(binding) = program.public_prose_references.as_deref() {
        binding.build(tx, workload, revision(tx, workload)?)?;
    }
    Ok(())
}
