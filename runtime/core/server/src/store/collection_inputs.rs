//! Verified snapshot inputs accompanying a partition-scoped occurrence layout.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{Program, locked_primitive, locked_text, row_storage};
use crate::{Failure, Result};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Input {
    Reference {
        field: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        typed: bool,
    },
    SelectedKey,
    ViewerKey,
}

pub(super) type Inputs = BTreeMap<String, Input>;

impl Input {
    pub(super) fn uses_typed(&self) -> bool {
        matches!(self, Self::Reference { typed: true, .. })
    }
}

fn invalid() -> Failure {
    Failure::new(409, "Collection inputs do not cover the verified row view")
}

pub(super) fn verify(program: &Program, inputs: &Inputs) -> Result<()> {
    if program.layouts.is_empty() && inputs.is_empty() {
        return Ok(());
    }
    if program.layouts.len() != 1 || inputs.len() > 8 {
        return Err(invalid());
    }
    let view = program.plan["view"].as_object().ok_or_else(invalid)?;
    let tables = &program.plan["tables"];
    let mut remaining = inputs.clone();
    for expr in view.values() {
        let table = expr["table"]
            .as_str()
            .filter(|_| expr["$"] == "rows")
            .ok_or_else(invalid)?;
        if program.layouts.contains_key(table) {
            continue;
        }
        let schema = &tables[table];
        let mode = remaining.remove(table).ok_or_else(invalid)?;
        let read = schema["read"].as_str().unwrap_or("all");
        let valid = match mode {
            Input::ViewerKey => read == "self",
            Input::SelectedKey => read == "all",
            Input::Reference { field, .. } => {
                read == "all"
                    && !field.is_empty()
                    && field.len() <= 64
                    && field
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                    && schema["fields"][field] == "string"
            }
        };
        if !valid {
            return Err(invalid());
        }
    }
    if !remaining.is_empty()
        || inputs.values().any(Input::uses_typed)
            && (program.field_lock.is_none() || program.private_space)
    {
        return Err(invalid());
    }
    Ok(())
}

struct Reference {
    index: String,
    predicate: String,
    expression: String,
}

impl Reference {
    fn for_relation(workload: &str, relation: &str, field: &str) -> Self {
        let hash = super::hash(format!("{workload}\0{relation}\0{field}").as_bytes());
        let workload = locked_primitive::literal(workload);
        let relation = locked_primitive::literal(relation);
        Self {
            index: format!("q_{hash}"),
            predicate: format!("workload={workload} AND relation={relation}"),
            expression: format!("json_extract(body,'$.{field}')"),
        }
    }
}

pub(super) fn bind(db: &Connection, workload: &str, program: &Program) -> Result<()> {
    let current: Option<String> = db
        .query_row(
            "SELECT descriptor FROM crr_collection_inputs WHERE workload=?1 AND plan_digest=?2",
            params![workload, program.digest],
            |row| row.get(0),
        )
        .optional()?;
    if current.is_none() && program.collection_inputs.is_empty() {
        return Ok(());
    }
    let declared = serde_json::to_string(&program.collection_inputs)?;
    if current.as_ref().is_some_and(|held| held != &declared) {
        return Err(Failure::new(
            409,
            "Collection inputs differ from the stored plan binding",
        ));
    }
    install_indexes(db, workload, &program.collection_inputs)?;
    if current.is_none() {
        db.execute(
            "INSERT INTO crr_collection_inputs VALUES(?1,?2,?3)",
            params![workload, program.digest, declared],
        )?;
    }
    Ok(())
}

pub(super) fn install_schema(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_collection_inputs(
            workload TEXT NOT NULL, plan_digest TEXT NOT NULL, descriptor TEXT NOT NULL,
            PRIMARY KEY(workload,plan_digest)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) fn install_indexes(db: &Connection, workload: &str, inputs: &Inputs) -> Result<()> {
    for (relation, mode) in inputs {
        if let Input::Reference { field, typed } = mode {
            let reference = Reference::for_relation(workload, relation, field);
            db.execute_batch(&format!(
                "CREATE INDEX IF NOT EXISTS {} ON rows(scope,{},row_key) WHERE {};",
                reference.index, reference.expression, reference.predicate,
            ))?;
            if let Some(layout) = locked_primitive::lookup(db, workload, relation)? {
                let table = layout.table(workload);
                let column = layout.order_column(field).ok_or_else(invalid)?;
                db.execute_batch(&format!(
                    "CREATE INDEX IF NOT EXISTS {}_p ON {table}(visibility,scope,{column},row_key);",
                    reference.index,
                ))?;
            } else if *typed {
                return Err(invalid());
            }
            if let Some(layout) = locked_text::lookup(db, workload, relation)?
                && !layout.references(field)
            {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

pub(super) struct Selection<'a> {
    pub(super) workload: &'a str,
    pub(super) scope: &'a str,
    pub(super) keys: &'a [&'a String],
}

impl Selection<'_> {
    pub(super) fn references(
        &self,
        tx: &Transaction<'_>,
        relation: &str,
        field: &str,
        output: &mut Map<String, Value>,
    ) -> Result<()> {
        let reference = Reference::for_relation(self.workload, relation, field);
        let mut query = tx.prepare_cached(&format!(
            "SELECT row_key,body FROM rows INDEXED BY {} WHERE {} AND scope=?1
             AND {} IN (SELECT value FROM json_each(?2))",
            reference.index, reference.predicate, reference.expression,
        ))?;
        let mut rows = query.query(params![self.scope, serde_json::to_string(self.keys)?])?;
        while let Some(row) = rows.next()? {
            output.insert(
                row.get(0)?,
                serde_json::from_str(row_storage::text(row, 1)?)?,
            );
        }
        if let Some(layout) = locked_text::lookup(tx, self.workload, relation)? {
            layout.visit(tx, self.scope, Some(self.keys), |key, row| {
                output.insert(key.into(), Value::Object(row.decode()?));
                Ok(true)
            })?;
        }
        if let Some(layout) = locked_primitive::lookup(tx, self.workload, relation)? {
            let table = layout.table(self.workload);
            let field = layout.order_column(field).ok_or_else(invalid)?;
            let columns = layout.columns();
            let mut query = tx.prepare_cached(&format!(
                "SELECT row_key,{columns} FROM {table} INDEXED BY {}_p
                 WHERE visibility=0 AND scope=? AND {field}=?",
                reference.index,
            ))?;
            for key in self.keys {
                let mut rows = query.query(params![self.scope, key.as_bytes()])?;
                while let Some(row) = rows.next()? {
                    output.insert(row.get(0)?, Value::Object(layout.read(row, 1)?.decode()?));
                }
            }
        }
        Ok(())
    }

    fn keyed(
        &self,
        tx: &Transaction<'_>,
        relation: &str,
        output: &mut Map<String, Value>,
    ) -> Result<()> {
        let keys = serde_json::to_string(self.keys)?;
        let mut statement = tx.prepare_cached(
            "SELECT row_key,body FROM rows WHERE workload=?1 AND scope=?2 AND relation=?3
             AND row_key IN (SELECT value FROM json_each(?4))",
        )?;
        let mut rows = statement.query(params![self.workload, self.scope, relation, keys])?;
        while let Some(row) = rows.next()? {
            output.insert(
                row.get(0)?,
                serde_json::from_str(row_storage::text(row, 1)?)?,
            );
        }
        if let Some(layout) = locked_primitive::lookup(tx, self.workload, relation)? {
            let table = layout.table(self.workload);
            let columns = layout.columns();
            let mut statement = tx.prepare_cached(&format!(
                "SELECT row_key,{columns} FROM {table} WHERE visibility=0 AND scope=?1
                 AND row_key IN (SELECT value FROM json_each(?2))",
            ))?;
            let mut rows = statement.query(params![self.scope, keys])?;
            while let Some(row) = rows.next()? {
                output.insert(row.get(0)?, Value::Object(layout.read(row, 1)?.decode()?));
            }
        }
        if let Some(layout) = locked_text::lookup(tx, self.workload, relation)? {
            for key in self.keys {
                if let Some(row) = layout.seek(tx, self.scope, key)? {
                    output.insert((*key).clone(), Value::Object(row));
                }
            }
        }
        Ok(())
    }
}

pub(super) fn attach(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    program: &Program,
    actor: &str,
    snapshot: &mut Value,
    detail: bool,
) -> Result<()> {
    if program.collection_inputs.is_empty() {
        return Ok(());
    }
    let collection = program.layouts.keys().next().ok_or_else(invalid)?;
    let keys = snapshot[collection]
        .as_object()
        .ok_or_else(invalid)?
        .keys()
        .collect::<Vec<_>>();
    let selected = Selection {
        workload,
        scope,
        keys: &keys,
    };
    let mut additional = Map::new();
    for (relation, mode) in &program.collection_inputs {
        let mut output = Map::new();
        match mode {
            Input::Reference { field, .. } if detail => {
                selected.references(tx, relation, field, &mut output)?;
            }
            Input::Reference { .. } => {
                row_storage::visit(tx, workload, scope, Some(relation), |_, key, row| {
                    output.insert(key.into(), Value::Object(row.decode()?));
                    Ok(true)
                })?;
            }
            Input::SelectedKey => selected.keyed(tx, relation, &mut output)?,
            Input::ViewerKey => {
                if let Some(row) = row_storage::seek(tx, workload, scope, relation, actor)? {
                    output.insert(actor.into(), Value::Object(row));
                }
            }
        }
        additional.insert(relation.clone(), Value::Object(output));
    }
    snapshot
        .as_object_mut()
        .ok_or_else(invalid)?
        .extend(additional);
    Ok(())
}
