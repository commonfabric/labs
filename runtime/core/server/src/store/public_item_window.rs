//! An indexed window of explicitly public children of an admitted public item.
use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{Failure, Result, session_role::Role};

use super::{Program, row_storage};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Window {
    relation: String,
    parent: String,
    order: String,
    retired_at: String,
    output: String,
    collection: String,
    fields: Vec<String>,
    limit: usize,
}

impl Window {
    pub(super) fn verify(source: &Value, program: &Program) -> Result<Self> {
        let invalid = || Failure::new(409, "Invalid checked public item child window");
        let window: Window = serde_json::from_value(source.clone()).map_err(|_| invalid())?;
        let parent = program.public_record.as_ref().ok_or_else(invalid)?;
        let relation = &program.plan["tables"][&window.relation];
        let schema = &relation["fields"];
        if program.private_space
            || program.item_key.is_none()
            || !program.compiled.all_rows_visible()
            || relation["read"] != "all"
            || window.relation == parent.relation()
            || parent.includes(&window.output)
            || matches!(
                window.output.as_str(),
                "key" | "discussion" | "mentions" | "backlinks" | "bodyParts"
            )
            || program
                .item_archive
                .as_ref()
                .is_some_and(|archive| archive.outputs(&window.output))
            || matches!(window.collection.as_str(), "more" | "canAdd")
            || ![
                &window.relation,
                &window.parent,
                &window.order,
                &window.retired_at,
                &window.output,
                &window.collection,
            ]
            .into_iter()
            .chain(window.fields.iter())
            .all(|field| identifier(field))
            || window.order == window.retired_at
            || schema[&window.parent] != "string"
            || schema[&window.order] != "integer"
            || schema[&window.retired_at] != "integer"
            || !(1..=100).contains(&window.limit)
            || !(1..=12).contains(&window.fields.len())
            || window.fields.iter().collect::<BTreeSet<_>>().len() != window.fields.len()
            || window.fields.iter().any(|field| {
                field == "id"
                    || (field == "issuer" && relation["write"] != "issuer")
                    || !matches!(
                        schema[field].as_str(),
                        Some("string" | "integer" | "boolean")
                    )
            })
        {
            return Err(invalid());
        }
        Ok(window)
    }

    pub(super) fn supplies(&self, output: &str) -> bool {
        self.output == output
    }

    pub(super) fn attach(
        &self,
        tx: &Connection,
        workload: &str,
        key: &str,
        role: Role,
        item: &mut Value,
    ) -> Result<()> {
        if super::has_cfc_metadata(tx)? {
            return Err(Failure::new(
                409,
                "Public item child windows require an unlabeled store",
            ));
        }
        let mut query = tx.prepare_cached(
            "SELECT row_key FROM row_public_item_children
             WHERE workload=? AND parent=? ORDER BY clock DESC,row_key LIMIT ?",
        )?;
        let mut rows = query.query(params![workload, key, self.limit + 1])?;
        let mut projected = Vec::with_capacity(self.limit);
        let mut more = false;
        while let Some(row) = rows.next()? {
            if projected.len() == self.limit {
                more = true;
                break;
            }
            let id: String = row.get(0)?;
            let mut data = row_storage::seek(tx, workload, "", &self.relation, &id)?
                .ok_or_else(|| Failure::internal("Indexed item child is missing"))?;
            if data.get(&self.parent).and_then(Value::as_str) != Some(key)
                || data.get(&self.retired_at).and_then(Value::as_i64) != Some(0)
            {
                return Err(Failure::internal(
                    "Indexed item child differs from its source",
                ));
            }
            if self.fields.iter().any(|field| {
                !data
                    .get(field)
                    .is_some_and(|value| value.is_string() || value.is_i64() || value.is_boolean())
            }) {
                return Err(Failure::internal("Invalid public item child projection"));
            }
            data.retain(|field, _| self.fields.contains(field));
            data.insert("id".into(), json!(id));
            projected.push(data);
        }
        item[&self.output] = json!({
            "canAdd": role == Role::Writer,
            "more": more,
            &self.collection: projected,
        });
        Ok(())
    }

    pub(super) fn advance(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        patches: &Value,
        revision: i64,
    ) -> Result<()> {
        let invalid = || Failure::internal("Invalid item child patch");
        for patch in patches.as_array().ok_or_else(invalid)? {
            if patch["table"] != self.relation {
                continue;
            }
            let key = patch["key"].as_str().ok_or_else(invalid)?;
            let data = patch["row"].as_object();
            if !patch["row"].is_null() && data.is_none() {
                return Err(invalid());
            }
            self.index_row(tx, workload, key, data)?;
        }
        self.mark(tx, workload, revision)
    }

    fn mark(&self, tx: &Transaction<'_>, workload: &str, revision: i64) -> Result<()> {
        if tx.execute(
            "UPDATE row_public_item_child_bindings SET revision=? WHERE workload=?",
            params![revision, workload],
        )? != 1
        {
            return Err(Failure::internal("Missing public item child binding"));
        }
        Ok(())
    }

    fn index_row(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        key: &str,
        row: Option<&Map<String, Value>>,
    ) -> Result<()> {
        if let Some(data) = row {
            let invalid = || Failure::internal("Invalid indexed item child");
            let retired = data
                .get(&self.retired_at)
                .and_then(Value::as_i64)
                .filter(|value| *value >= 0)
                .ok_or_else(invalid)?;
            if retired == 0 {
                let parent = data
                    .get(&self.parent)
                    .and_then(Value::as_str)
                    .ok_or_else(invalid)?;
                let order = data
                    .get(&self.order)
                    .and_then(Value::as_i64)
                    .ok_or_else(invalid)?;
                tx.execute(
                    "INSERT INTO row_public_item_children(workload,row_key,parent,clock)
                     VALUES(?,?,?,?) ON CONFLICT(workload,row_key) DO UPDATE SET parent=excluded.parent,clock=excluded.clock",
                    params![workload, key, parent, order],
                )?;
                return Ok(());
            }
        }
        tx.execute(
            "DELETE FROM row_public_item_children WHERE workload=? AND row_key=?",
            params![workload, key],
        )?;
        Ok(())
    }

    fn build(&self, tx: &Transaction<'_>, workload: &str, revision: i64) -> Result<()> {
        tx.execute(
            "DELETE FROM row_public_item_children WHERE workload=?",
            [workload],
        )?;
        row_storage::visit(tx, workload, "", Some(&self.relation), |_, key, row| {
            self.index_row(tx, workload, key, Some(&row.decode()?))?;
            Ok(true)
        })?;
        self.mark(tx, workload, revision)
    }
}

pub(super) fn identifier(value: &str) -> bool {
    let mut bytes = value.bytes();
    value.len() <= 64
        && !matches!(value, "constructor" | "prototype")
        && bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn revision(db: &Connection, workload: &str) -> Result<i64> {
    Ok(db
        .prepare_cached("SELECT revision FROM spaces WHERE workload=? AND scope=''")?
        .query_row([workload], |row| row.get(0))
        .optional()?
        .unwrap_or(0))
}

pub(super) fn install(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    let Some(binding) = program.public_item_window.as_deref() else {
        return Ok(());
    };
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_public_item_child_bindings(
          workload TEXT PRIMARY KEY,binding TEXT NOT NULL,revision INTEGER NOT NULL
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS row_public_item_children(
          workload TEXT NOT NULL,row_key TEXT NOT NULL,parent TEXT NOT NULL,clock INTEGER NOT NULL,
          PRIMARY KEY(workload,row_key)
        ) STRICT, WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS row_public_item_child_order
          ON row_public_item_children(workload,parent,clock DESC,row_key);",
    )?;
    let stored: Option<(String, i64)> = tx
        .prepare_cached(
            "SELECT binding,revision FROM row_public_item_child_bindings WHERE workload=?",
        )?
        .query_row([workload], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let encoded = serde_json::to_string(binding)?;
    let current = revision(tx, workload)?;
    if let Some((stored, indexed)) = stored {
        if stored != encoded {
            return Err(Failure::new(
                409,
                "Stored public item child window has a different binding",
            ));
        }
        if indexed == current {
            return Ok(());
        }
    } else {
        tx.execute(
            "INSERT INTO row_public_item_child_bindings VALUES(?,?,?)",
            params![workload, encoded, current],
        )?;
    }
    binding.build(tx, workload, current)
}

pub(super) fn rebuild(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    if let Some(binding) = program.public_item_window.as_deref() {
        binding.build(tx, workload, revision(tx, workload)?)?;
    }
    Ok(())
}
