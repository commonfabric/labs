//! Indexed, issuer-owned edits over append-only public item children.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{Failure, Result};

use super::{Program, item_children::Slice, public_item_window::identifier, row_storage};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Window {
    entries: Entries,
    changes: Changes,
    output: String,
    collection: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Entries {
    relation: String,
    parent: String,
    order: String,
    text: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Changes {
    relation: String,
    target: String,
    parent: String,
    retired: String,
    text: String,
    edited: String,
}

impl Window {
    pub(super) fn verify(source: &Value, program: &Program) -> Result<Self> {
        let refused = || Failure::new(409, "Invalid checked public item overlay window");
        let window: Window = serde_json::from_value(source.clone()).map_err(|_| refused())?;
        let parent = program.public_record.as_ref().ok_or_else(refused)?;
        let entries = &window.entries;
        let changes = &window.changes;
        let columns = |relation: &str, fields: &[(&str, &str)]| {
            let table = &program.plan["tables"][relation];
            table["read"] == "all"
                && table["write"] == "issuer"
                && table["fields"]["issuer"] == "string"
                && fields.iter().all(|(field, kind)| {
                    *field != "issuer" && identifier(field) && table["fields"][field] == *kind
                })
                && fields
                    .iter()
                    .map(|(field, _)| field)
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    == fields.len()
        };
        if program.private_space
            || program.item_key.is_none()
            || !program.compiled.all_rows_visible()
            || ![
                &entries.relation,
                &changes.relation,
                &window.output,
                &window.collection,
            ]
            .into_iter()
            .all(|name| identifier(name))
            || entries.relation == changes.relation
            || entries.relation == parent.relation()
            || changes.relation == parent.relation()
            || parent.includes(&window.output)
            || matches!(
                window.output.as_str(),
                "key" | "mentions" | "backlinks" | "bodyParts"
            )
            || matches!(window.collection.as_str(), "count" | "canManageComments")
            || program
                .item_archive
                .as_ref()
                .is_some_and(|archive| archive.outputs(&window.output))
            || program
                .public_item_window
                .as_ref()
                .is_some_and(|other| other.supplies(&window.output))
            || !columns(
                &entries.relation,
                &[
                    (&entries.parent, "string"),
                    (&entries.order, "integer"),
                    (&entries.text, "string"),
                ],
            )
            || !columns(
                &changes.relation,
                &[
                    (&changes.target, "string"),
                    (&changes.parent, "string"),
                    (&changes.retired, "boolean"),
                    (&changes.text, "string"),
                    (&changes.edited, "integer"),
                ],
            )
        {
            return Err(refused());
        }
        Ok(window)
    }

    pub(super) fn supplies(&self, projection: &str, collection: &str) -> bool {
        self.output == projection && self.collection == collection
    }

    pub(super) fn count(&self, db: &Connection, workload: &str, key: &str) -> Result<i64> {
        require_unlabeled(db)?;
        Ok(db
            .prepare_cached(
                "SELECT visible FROM row_public_edited_count WHERE workload=? AND parent=?",
            )?
            .query_row(params![workload, key], |row| row.get(0))
            .optional()?
            .unwrap_or(0))
    }

    pub(super) fn attach(
        &self,
        db: &Connection,
        workload: &str,
        key: &str,
        slice: Option<Slice>,
        item: &mut Value,
    ) -> Result<()> {
        let count = self.count(db, workload, key)?;
        let (limit, offset) = slice.map_or((-1, 0), |slice| (slice.limit, slice.offset));
        let mut select = db.prepare_cached(
            "SELECT row_key,change_key FROM row_public_edited_entry WHERE workload=? AND parent=? AND live=1
             ORDER BY clock,row_key LIMIT ? OFFSET ?",
        )?;
        let mut rows = select.query(params![workload, key, limit, offset])?;
        let mut projection = Vec::new();
        while let Some(row) = rows.next()? {
            let child: String = row.get(0)?;
            let base = row_storage::seek(db, workload, "", &self.entries.relation, &child)?
                .ok_or_else(malformed)?;
            if text(&base, &self.entries.parent)? != key {
                return Err(malformed());
            }
            let issuer = text(&base, "issuer")?;
            let clock = integer(&base, &self.entries.order)?;
            let mut entry = json!({"id":child,"body":text(&base, &self.entries.text)?,"issuer":issuer,"createdAt":clock});
            if let Some(change) = row.get::<_, Option<String>>(1)? {
                let overlay = row_storage::seek(db, workload, "", &self.changes.relation, &change)?
                    .ok_or_else(malformed)?;
                if text(&overlay, &self.changes.target)? != child
                    || text(&overlay, &self.changes.parent)? != key
                    || text(&overlay, "issuer")? != issuer
                    || boolean(&overlay, &self.changes.retired)?
                {
                    return Err(malformed());
                }
                entry["body"] = json!(text(&overlay, &self.changes.text)?);
                entry["editedAt"] = json!(integer(&overlay, &self.changes.edited)?);
            }
            projection.push(entry);
        }
        if item[&self.output].is_null() {
            item[&self.output] = json!({});
        }
        let detail = item[&self.output].as_object_mut().ok_or_else(malformed)?;
        let count_field = if detail.contains_key("commentCount") {
            "commentCount"
        } else {
            "count"
        };
        detail.insert(count_field.into(), json!(count));
        detail.insert("canManageComments".into(), json!(true));
        detail.insert(self.collection.clone(), json!(projection));
        Ok(())
    }

    pub(super) fn validate(&self, db: &Connection, workload: &str, patches: &Value) -> Result<()> {
        let patches = patches.as_array().ok_or_else(malformed)?;
        if !patches.iter().any(|patch| {
            patch["table"] == self.entries.relation || patch["table"] == self.changes.relation
        }) {
            return Ok(());
        }
        if super::has_cfc_metadata(db)? {
            return Err(conflict());
        }
        let mut new_entries = std::collections::BTreeMap::new();
        let mut entry_exists = db.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM row_public_edited_entry WHERE workload=? AND row_key=?)",
        )?;
        for patch in patches
            .iter()
            .filter(|patch| patch["table"] == self.entries.relation)
        {
            let key = patch["key"].as_str().ok_or_else(malformed)?;
            if entry_exists.query_row(params![workload, key], |row| row.get::<_, bool>(0))? {
                return Err(conflict());
            }
            new_entries.insert(key, patch["row"].as_object().ok_or_else(conflict)?);
        }
        let mut targets = std::collections::BTreeSet::new();
        for patch in patches
            .iter()
            .filter(|patch| patch["table"] == self.changes.relation)
        {
            let change = patch["key"].as_str().ok_or_else(malformed)?;
            let overlay = patch["row"].as_object().ok_or_else(conflict)?;
            let (target, parent, issuer) = self.change_scope(overlay)?;
            if !targets.insert(target) {
                return Err(conflict());
            }
            let existing;
            let original = if let Some(base) = new_entries.get(target) {
                *base
            } else {
                existing = row_storage::seek(db, workload, "", &self.entries.relation, target)?
                    .ok_or_else(conflict)?;
                &existing
            };
            if text(original, &self.entries.parent)? != parent
                || text(original, "issuer")? != issuer
            {
                return Err(conflict());
            }
            self.check_mapping(db, workload, target, change)?;
        }
        Ok(())
    }

    fn change_scope<'a>(&self, row: &'a Map<String, Value>) -> Result<(&'a str, &'a str, &'a str)> {
        Ok((
            text(row, &self.changes.target)?,
            text(row, &self.changes.parent)?,
            text(row, "issuer")?,
        ))
    }

    fn check_mapping(
        &self,
        db: &Connection,
        workload: &str,
        target: &str,
        change: &str,
    ) -> Result<()> {
        if db.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM row_public_edited_entry
             WHERE workload=? AND ((change_key=? AND row_key<>?) OR (row_key=? AND change_key<>?)))",
        )?.query_row(params![workload,change,target,target,change], |row| row.get::<_, bool>(0))? {
            return Err(conflict());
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
        let patches = patches.as_array().ok_or_else(malformed)?;
        for patch in patches
            .iter()
            .filter(|patch| patch["table"] == self.entries.relation)
        {
            self.insert(
                tx,
                workload,
                patch["key"].as_str().ok_or_else(malformed)?,
                patch["row"].as_object().ok_or_else(conflict)?,
            )?;
        }
        for patch in patches
            .iter()
            .filter(|patch| patch["table"] == self.changes.relation)
        {
            self.apply_change(
                tx,
                workload,
                patch["key"].as_str().ok_or_else(malformed)?,
                patch["row"].as_object().ok_or_else(conflict)?,
            )?;
        }
        mark(tx, workload, revision)
    }

    fn insert(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        key: &str,
        row: &Map<String, Value>,
    ) -> Result<()> {
        let parent = text(row, &self.entries.parent)?;
        let clock = integer(row, &self.entries.order)?;
        text(row, &self.entries.text)?;
        text(row, "issuer")?;
        if tx.execute(
            "INSERT OR IGNORE INTO row_public_edited_entry(workload,row_key,parent,clock,live)
             VALUES(?,?,?,?,1)",
            params![workload, key, parent, clock],
        )? != 1
        {
            return Err(conflict());
        }
        adjust(tx, workload, parent, 1)
    }

    fn apply_change(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        change: &str,
        row: &Map<String, Value>,
    ) -> Result<()> {
        let (target, parent, issuer) = self.change_scope(row)?;
        let live = !boolean(row, &self.changes.retired)?;
        text(row, &self.changes.text)?;
        integer(row, &self.changes.edited)?;
        let base = row_storage::seek(tx, workload, "", &self.entries.relation, target)?
            .ok_or_else(conflict)?;
        if text(&base, &self.entries.parent)? != parent || text(&base, "issuer")? != issuer {
            return Err(conflict());
        }
        self.check_mapping(tx, workload, target, change)?;
        let prior_live: bool = tx.prepare_cached(
            "SELECT live FROM row_public_edited_entry WHERE workload=? AND row_key=? AND parent=?",
        )?.query_row(params![workload, target, parent], |row| row.get(0))
          .optional()?.ok_or_else(conflict)?;
        tx.execute(
            "UPDATE row_public_edited_entry SET change_key=?,live=? WHERE workload=? AND row_key=?",
            params![change, live, workload, target],
        )?;
        if prior_live != live {
            adjust(tx, workload, parent, if live { 1 } else { -1 })?;
        }
        Ok(())
    }

    fn build(&self, tx: &Transaction<'_>, workload: &str, revision: i64) -> Result<()> {
        tx.execute(
            "DELETE FROM row_public_edited_entry WHERE workload=?",
            [workload],
        )?;
        tx.execute(
            "DELETE FROM row_public_edited_count WHERE workload=?",
            [workload],
        )?;
        row_storage::visit(
            tx,
            workload,
            "",
            Some(&self.entries.relation),
            |_, key, row| {
                self.insert(tx, workload, key, &row.decode()?)?;
                Ok(true)
            },
        )?;
        row_storage::visit(
            tx,
            workload,
            "",
            Some(&self.changes.relation),
            |_, key, row| {
                self.apply_change(tx, workload, key, &row.decode()?)?;
                Ok(true)
            },
        )?;
        mark(tx, workload, revision)
    }
}

fn conflict() -> Failure {
    Failure::new(422, "An item edit requires its original issuer and parent")
}

fn malformed() -> Failure {
    Failure::internal("Invalid checked item overlay row")
}

fn text<'a>(row: &'a Map<String, Value>, field: &str) -> Result<&'a str> {
    row.get(field).and_then(Value::as_str).ok_or_else(malformed)
}

fn integer(row: &Map<String, Value>, field: &str) -> Result<i64> {
    row.get(field).and_then(Value::as_i64).ok_or_else(malformed)
}

fn boolean(row: &Map<String, Value>, field: &str) -> Result<bool> {
    row.get(field)
        .and_then(Value::as_bool)
        .ok_or_else(malformed)
}

fn require_unlabeled(db: &Connection) -> Result<()> {
    if super::has_cfc_metadata(db)? {
        return Err(Failure::new(
            409,
            "Public item overlay windows require an unlabeled store",
        ));
    }
    Ok(())
}

fn adjust(tx: &Transaction<'_>, workload: &str, parent: &str, change: i64) -> Result<()> {
    if change > 0 {
        tx.execute(
            "INSERT INTO row_public_edited_count VALUES(?,?,1)
             ON CONFLICT(workload,parent) DO UPDATE SET visible=visible+1",
            params![workload, parent],
        )?;
    } else if tx.execute(
        "UPDATE row_public_edited_count SET visible=visible-1 WHERE workload=? AND parent=? AND visible>0",
        params![workload, parent],
    )? != 1 {
        return Err(malformed());
    }
    Ok(())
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
        "UPDATE row_public_edited_bindings SET revision=? WHERE workload=?",
        params![revision, workload],
    )? != 1
    {
        return Err(malformed());
    }
    Ok(())
}

pub(super) fn install(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    let Some(window) = program.public_edited_window.as_deref() else {
        return Ok(());
    };
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_public_edited_bindings(
            workload TEXT PRIMARY KEY,binding TEXT NOT NULL,revision INTEGER NOT NULL
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS row_public_edited_entry(
            workload TEXT NOT NULL,row_key TEXT NOT NULL,parent TEXT NOT NULL,clock INTEGER NOT NULL,
            live INTEGER NOT NULL CHECK(live IN (0,1)),change_key TEXT,
            PRIMARY KEY(workload,row_key), UNIQUE(workload,change_key)
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS row_public_edited_visible
           ON row_public_edited_entry(workload,parent,clock,row_key) WHERE live=1;
         CREATE TABLE IF NOT EXISTS row_public_edited_count(
            workload TEXT NOT NULL,parent TEXT NOT NULL,visible INTEGER NOT NULL CHECK(visible>=0),
            PRIMARY KEY(workload,parent)
         ) STRICT, WITHOUT ROWID;",
    )?;
    let current = revision(tx, workload)?;
    let encoded = serde_json::to_string(window)?;
    let stored: Option<(String, i64)> = tx
        .prepare_cached("SELECT binding,revision FROM row_public_edited_bindings WHERE workload=?")?
        .query_row([workload], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    if let Some((binding, indexed)) = stored {
        if binding != encoded {
            return Err(Failure::new(
                409,
                "Stored public item overlay has a different binding",
            ));
        }
        if indexed == current {
            return Ok(());
        }
    } else {
        tx.execute(
            "INSERT INTO row_public_edited_bindings VALUES(?,?,?)",
            params![workload, encoded, current],
        )?;
    }
    window.build(tx, workload, current)
}

pub(super) fn rebuild(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    if let Some(window) = program.public_edited_window.as_deref() {
        window.build(tx, workload, revision(tx, workload)?)?;
    }
    Ok(())
}
