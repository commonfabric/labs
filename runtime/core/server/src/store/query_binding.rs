//! Durable, read-only query bindings between installed patterns in one space.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_engine::ReadClass;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{
    Program, Store, has_cfc_metadata, locked_primitive, locked_text, mixed_rows, row_storage,
    windows::RangeRead,
};
use crate::{Failure, Result};

#[derive(Clone, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Declaration {
    Provider {
        relation: String,
        key: String,
        fields: Vec<String>,
        limit: u32,
    },
    Consumer {
        relation: String,
        key: String,
        parameter_relation: String,
        parameter_field: String,
    },
}

#[derive(Clone)]
pub(super) enum Definition {
    Provider(Provider),
    Consumer(Consumer),
}

#[derive(Clone)]
pub(super) struct Provider {
    relation: String,
    key: Column,
    fields: Vec<Column>,
    limit: u32,
}

#[derive(Clone)]
pub(super) struct Consumer {
    relation: String,
    key_id: String,
    fields: Vec<Column>,
    parameter_relation: String,
    parameter_field: String,
}

#[derive(Clone)]
pub(super) struct Column {
    pub id: String,
    pub name: String,
    pub storage: String,
    pub kind: String,
    pub former: Vec<String>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Match {
    consumer: String,
    source: String,
}

fn invalid() -> Failure {
    Failure::new(409, "Invalid local query binding declaration")
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_query_bindings(
           consumer TEXT PRIMARY KEY REFERENCES crr_installed_patterns(name),
           source TEXT NOT NULL REFERENCES crr_installed_patterns(name),
           consumer_digest TEXT NOT NULL,
           source_digest TEXT NOT NULL,
           matches TEXT NOT NULL CHECK(json_valid(matches))
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) fn verify(program: &Program, value: &Value) -> Result<Definition> {
    let decl: Declaration = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
    if program.private_space
        || program.predict
        || !program.layouts.is_empty()
        || !program.child_bindings.is_empty()
        || program.observation.is_some()
        || program.embedding.is_some()
    {
        return Err(invalid());
    }
    match decl {
        Declaration::Provider {
            relation,
            key,
            fields,
            limit,
        } => {
            if program.plan["tables"][&relation]["read"] != "all"
                || !matches!(limit, 1..=128)
                || !matches!(fields.len(), 1..=64)
            {
                return Err(invalid());
            }
            let columns = program.query_columns(&relation)?;
            let key = columns
                .iter()
                .find(|column| column.name == key && column.kind == "string")
                .ok_or_else(invalid)?
                .clone();
            let mut seen = BTreeSet::new();
            let fields = fields
                .into_iter()
                .map(|field| {
                    if !seen.insert(field.clone()) {
                        return Err(invalid());
                    }
                    columns
                        .iter()
                        .find(|column| column.name == field)
                        .cloned()
                        .ok_or_else(invalid)
                })
                .collect::<Result<Vec<_>>>()?;
            if !fields.iter().any(|column| column.id == key.id) {
                return Err(invalid());
            }
            Ok(Definition::Provider(Provider {
                relation,
                key,
                fields,
                limit,
            }))
        }
        Declaration::Consumer {
            relation,
            key,
            parameter_relation,
            parameter_field,
        } => {
            let read = &program.plan["tables"][&relation];
            let source = &program.plan["tables"][&parameter_relation];
            if read["read"] != "all"
                || read["write"] != "owner"
                || source["read"] != "self"
                || source["write"] != "self"
                || program.plan["initial"].get(&relation).is_some()
                || mentions_relation(&program.plan["events"], &relation)
                || !mentions_relation(&program.plan["view"], &relation)
            {
                return Err(invalid());
            }
            let fields = program.query_columns(&relation)?;
            let key_id = fields
                .iter()
                .find(|column| column.name == key && column.kind == "string")
                .ok_or_else(invalid)?
                .id
                .clone();
            let parameter = program
                .query_columns(&parameter_relation)?
                .into_iter()
                .find(|column| column.name == parameter_field && column.kind == "string")
                .ok_or_else(invalid)?;
            Ok(Definition::Consumer(Consumer {
                relation,
                key_id,
                fields,
                parameter_relation,
                parameter_field: parameter.storage,
            }))
        }
    }
}

fn mentions_relation(value: &Value, relation: &str) -> bool {
    match value {
        Value::String(value) => value == relation,
        Value::Array(values) => values
            .iter()
            .any(|value| mentions_relation(value, relation)),
        Value::Object(fields) => fields
            .values()
            .any(|value| mentions_relation(value, relation)),
        _ => false,
    }
}

fn match_fields(input: &Consumer, source: &Provider) -> Result<Vec<Match>> {
    input
        .fields
        .iter()
        .map(|target| {
            let mut candidates = source
                .fields
                .iter()
                .filter(|field| field.name == target.name || field.former.contains(&target.name));
            let origin = candidates
                .next()
                .filter(|origin| {
                    origin.kind == target.kind
                        && matches!(origin.kind.as_str(), "string" | "integer" | "boolean")
                        && (origin.id == source.key.id) == (target.id == input.key_id)
                })
                .ok_or_else(|| Failure::new(409, "Incompatible source query field"))?;
            if candidates.next().is_some() {
                return Err(Failure::new(409, "Ambiguous source query field"));
            }
            Ok(Match {
                consumer: target.id.clone(),
                source: origin.id.clone(),
            })
        })
        .collect()
}

impl Provider {
    fn range(&self, db: &Connection, workload: &str) -> Result<RangeRead> {
        if locked_text::lookup(db, workload, &self.relation)?.is_some()
            || mixed_rows::lookup(db, workload, &self.relation)?.is_some()
        {
            return Err(Failure::new(409, "Source query storage is unsupported"));
        }
        let layout = locked_primitive::lookup(db, workload, &self.relation)?;
        RangeRead::compile(
            workload,
            &self.relation,
            &self.key.storage,
            ReadClass::Public,
            self.limit,
            layout.as_ref(),
        )
        .ok_or_else(invalid)
    }
}

pub(super) fn install_index(db: &Connection, name: &str, program: &Program) -> Result<()> {
    if let Some(Definition::Provider(provider)) = program.query_binding.as_deref() {
        provider.range(db, name)?.install(db)?;
    }
    Ok(())
}

impl Program {
    pub(super) fn has_query_input(&self) -> bool {
        self.query_parameter_relation().is_some()
    }

    pub(super) fn query_parameter_relation(&self) -> Option<&str> {
        match self.query_binding.as_deref() {
            Some(Definition::Consumer(input)) => Some(&input.parameter_relation),
            _ => None,
        }
    }
}

impl Store {
    pub(crate) fn query_source_change(&self, name: &str) -> Result<Option<super::Change>> {
        if !self
            .programs
            .get(name)
            .is_some_and(Program::has_query_input)
        {
            return Ok(None);
        }
        Ok(self
            .db
            .query_row(
                "SELECT source FROM crr_query_bindings WHERE consumer=?1",
                [name],
                |row| {
                    Ok(super::Change {
                        workload: row.get(0)?,
                        scope: String::new(),
                    })
                },
            )
            .optional()?)
    }

    pub(crate) fn bind_query(&mut self, name: &str, source: &str) -> Result<Value> {
        let refused = || Failure::new(409, "Choose a local installed query consumer and provider");
        let consumer = self.programs.get(name).ok_or_else(refused)?;
        let provider = self.programs.get(source).ok_or_else(refused)?;
        let (Some(Definition::Consumer(input)), Some(Definition::Provider(output))) = (
            consumer.query_binding.as_deref(),
            provider.query_binding.as_deref(),
        ) else {
            return Err(refused());
        };
        let matches = match_fields(input, output)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        if has_cfc_metadata(&tx)? {
            return Err(Failure::new(
                409,
                "Query bindings require an unlabeled local store",
            ));
        }
        // The foreign keys exclude catalog built-ins and refer to installed artifacts.
        let installed: i64 = tx.query_row(
            "SELECT count(*) FROM crr_installed_patterns WHERE name IN (?1,?2)",
            params![name, source],
            |row| row.get(0),
        )?;
        if installed != 2 {
            return Err(refused());
        }
        tx.execute(
            "INSERT INTO crr_query_bindings VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(consumer) DO UPDATE SET source=excluded.source,
               consumer_digest=excluded.consumer_digest, source_digest=excluded.source_digest,
               matches=excluded.matches",
            params![
                name,
                source,
                consumer.digest,
                provider.digest,
                serde_json::to_string(&matches)?
            ],
        )?;
        tx.commit()?;
        Ok(json!({"consumer":name,"source":source,"fields":matches}))
    }
}

pub(super) fn attach(
    tx: &Transaction<'_>,
    programs: &BTreeMap<String, Program>,
    name: &str,
    scope: &str,
    actor: &str,
    inputs: &mut Value,
) -> Result<()> {
    let consumer = &programs[name];
    let Some(Definition::Consumer(input)) = consumer.query_binding.as_deref() else {
        return Ok(());
    };
    let unavailable = || Failure::new(409, "The bound query source is unavailable");
    if !scope.is_empty() || has_cfc_metadata(tx)? {
        return Err(Failure::new(403, "The bound query source refused the read"));
    }
    let (source, consumer_digest, source_digest, mapping): (String, String, String, String) = tx.query_row(
        "SELECT source,consumer_digest,source_digest,matches FROM crr_query_bindings WHERE consumer=?1",
        [name], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    ).optional()?.ok_or_else(|| Failure::new(409, "The query input has no binding"))?;
    let provider = programs
        .get(&source)
        .filter(|provider| provider.digest == source_digest && consumer.digest == consumer_digest)
        .ok_or_else(unavailable)?;
    let Some(Definition::Provider(output)) = provider.query_binding.as_deref() else {
        return Err(unavailable());
    };
    let matches: Vec<Match> = serde_json::from_str(&mapping)?;
    let mut projection = Vec::new();
    for field in &input.fields {
        let origin = matches
            .iter()
            .find(|matched| matched.consumer == field.id)
            .and_then(|matched| {
                output
                    .fields
                    .iter()
                    .find(|candidate| candidate.id == matched.source)
            })
            .filter(|origin| {
                origin.kind == field.kind
                    && matches!(origin.kind.as_str(), "string" | "integer" | "boolean")
                    && (origin.id == output.key.id) == (field.id == input.key_id)
            })
            .ok_or_else(unavailable)?;
        projection.push((&field.storage, &origin.storage));
    }
    let selector = row_storage::seek(tx, name, scope, &input.parameter_relation, actor)?;
    let mut rows = Map::new();
    if let Some(value) = selector
        .as_ref()
        .and_then(|row| row.get(&input.parameter_field))
    {
        let selected = output.range(tx, &source)?.load(tx, actor, value)?;
        for (key, row) in selected {
            let projected = projection
                .iter()
                .map(|(consumer, source)| {
                    let value = row.get(*source).ok_or_else(unavailable)?;
                    Ok(((*consumer).clone(), value.clone()))
                })
                .collect::<Result<Map<_, _>>>()?;
            rows.insert(key, Value::Object(projected));
        }
    }
    inputs[&input.relation] = Value::Object(rows);
    Ok(())
}
