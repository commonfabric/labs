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
        let table = expr["table"].as_str().ok_or_else(invalid)?;
        if expr["$"] == "get"
            && expr["key"] == serde_json::json!({"$":"actor"})
            && matches!(inputs.get(table), Some(Input::ViewerKey))
            && tables[table]["read"] == "self"
        {
            remaining.remove(table);
            continue;
        }
        if expr["$"] != "rows" {
            return Err(invalid());
        }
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

#[derive(Clone, Copy)]
pub(super) enum Extent {
    Board,
    Selected,
    Related,
}

pub(super) struct Budget {
    bounded: bool,
    rows: usize,
    bytes: usize,
}

impl Budget {
    pub(super) fn for_extent(extent: Extent) -> Self {
        match extent {
            Extent::Related => Budget {
                bounded: true,
                rows: 1024,
                bytes: 512 * 1024,
            },
            _ => Budget {
                bounded: false,
                rows: usize::MAX,
                bytes: usize::MAX,
            },
        }
    }

    fn charge(&mut self, bytes: usize) -> Result<()> {
        if !self.bounded {
            return Ok(());
        }
        let full = || Failure::new(413, "Related companion window is too large");
        self.rows = self.rows.checked_sub(1).ok_or_else(full)?;
        self.bytes = self.bytes.checked_sub(bytes).ok_or_else(full)?;
        Ok(())
    }

    fn raw(&mut self, text: &str) -> Result<Value> {
        self.charge(text.len())?;
        Ok(serde_json::from_str(text)?)
    }

    fn stored(&mut self, row: row_storage::Stored<'_>) -> Result<Value> {
        self.charge(row.byte_len())?;
        Ok(Value::Object(row.decode()?))
    }

    fn typed(&mut self, value: Value) -> Result<Value> {
        if self.bounded {
            self.charge(serde_json::to_vec(&value)?.len())?;
        }
        Ok(value)
    }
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
        budget: &mut Budget,
    ) -> Result<()> {
        let reference = Reference::for_relation(self.workload, relation, field);
        let mut query = tx.prepare_cached(&format!(
            "SELECT row_key,body FROM rows INDEXED BY {} WHERE {} AND scope=?1
             AND {} IN (SELECT value FROM json_each(?2))",
            reference.index, reference.predicate, reference.expression,
        ))?;
        let mut rows = query.query(params![self.scope, serde_json::to_string(self.keys)?])?;
        while let Some(row) = rows.next()? {
            output.insert(row.get(0)?, budget.raw(row_storage::text(row, 1)?)?);
        }
        if let Some(layout) = locked_text::lookup(tx, self.workload, relation)? {
            layout.visit(tx, self.scope, Some(self.keys), |key, row| {
                output.insert(key.into(), budget.stored(row)?);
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
                    output.insert(row.get(0)?, budget.stored(layout.read(row, 1)?)?);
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
        budget: &mut Budget,
    ) -> Result<()> {
        let keys = serde_json::to_string(self.keys)?;
        let mut statement = tx.prepare_cached(
            "SELECT row_key,body FROM rows WHERE workload=?1 AND scope=?2 AND relation=?3
             AND row_key IN (SELECT value FROM json_each(?4))",
        )?;
        let mut rows = statement.query(params![self.workload, self.scope, relation, keys])?;
        while let Some(row) = rows.next()? {
            output.insert(row.get(0)?, budget.raw(row_storage::text(row, 1)?)?);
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
                output.insert(row.get(0)?, budget.stored(layout.read(row, 1)?)?);
            }
        }
        if let Some(layout) = locked_text::lookup(tx, self.workload, relation)? {
            for key in self.keys {
                if let Some(row) = layout.seek(tx, self.scope, key)? {
                    output.insert((*key).clone(), budget.typed(Value::Object(row))?);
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
    extent: Extent,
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
    let mut budget = Budget::for_extent(extent);
    let mut additional = Map::new();
    for (relation, mode) in &program.collection_inputs {
        let mut output = Map::new();
        match mode {
            Input::Reference { field, .. } if !matches!(extent, Extent::Board) => {
                selected.references(tx, relation, field, &mut output, &mut budget)?;
            }
            Input::Reference { .. } => {
                row_storage::visit(tx, workload, scope, Some(relation), |_, key, row| {
                    output.insert(key.into(), Value::Object(row.decode()?));
                    Ok(true)
                })?;
            }
            Input::SelectedKey => selected.keyed(tx, relation, &mut output, &mut budget)?,
            Input::ViewerKey => {
                if let Some(row) = row_storage::seek(tx, workload, scope, relation, actor)? {
                    output.insert(actor.into(), budget.typed(Value::Object(row))?);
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
