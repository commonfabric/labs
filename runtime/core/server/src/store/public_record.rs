//! Verified keyed reads from explicitly public, directly projected relations.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{Failure, Result};

use super::{Program, locked_primitive::Kind, row_storage};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    window: String,
    fields: Vec<String>,
}

#[derive(Clone)]
pub(super) struct Lookup {
    relation: String,
    fields: Vec<Column>,
}

#[derive(Clone)]
struct Column {
    name: String,
    source: String,
    kind: Kind,
}

pub(super) struct Record {
    pub(super) source: Map<String, Value>,
    pub(super) projection: Map<String, Value>,
}

pub(super) fn unknown() -> Failure {
    Failure::new(404, "Unknown public record")
}

impl Lookup {
    pub(super) fn verify(spec: &Value, program: &Program) -> Result<Self> {
        let invalid = || {
            Failure::new(
                409,
                "A public record lookup requires a bounded public keyed projection",
            )
        };
        let declaration: Declaration =
            serde_json::from_value(spec.clone()).map_err(|_| invalid())?;
        if program.private_space {
            return Err(invalid());
        }
        let windows = program.compiled.public_windows().ok_or_else(invalid)?;
        let window = windows
            .iter()
            .find(|item| item.output == declaration.window && item.limit.is_some())
            .ok_or_else(invalid)?;
        let projected = window.projection.as_ref().ok_or_else(invalid)?;
        let source_fields = &program.plan["tables"][&window.table]["fields"];
        if projected.get("$key").map(String::as_str) != Some("$key")
            || !(1..=8).contains(&declaration.fields.len())
            || declaration.fields.iter().collect::<BTreeSet<_>>().len() != declaration.fields.len()
        {
            return Err(invalid());
        }
        let fields = declaration
            .fields
            .into_iter()
            .map(|name| {
                let source = projected.get(&name).ok_or_else(invalid)?;
                if matches!(name.as_str(), "key" | "$key" | "issuer")
                    || matches!(source.as_str(), "$key" | "issuer")
                {
                    return Err(invalid());
                }
                let kind =
                    serde_json::from_value(source_fields[source].clone()).map_err(|_| invalid())?;
                Ok(Column {
                    name,
                    source: source.clone(),
                    kind,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            relation: window.table.clone(),
            fields,
        })
    }

    pub(super) fn projects(&self, relation: &str, fields: &[&str]) -> bool {
        self.relation == relation
            && fields.len() == self.fields.len()
            && fields.iter().all(|field| {
                self.fields
                    .iter()
                    .any(|column| column.name == *field && column.source == *field)
            })
    }

    pub(super) fn read(
        &self,
        connection: &Connection,
        workload: &str,
        program: &Program,
        key: &str,
    ) -> Result<Record> {
        let digest: Option<String> = connection
            .prepare_cached("SELECT plan_hash FROM spaces WHERE workload=?1 AND scope=''")?
            .query_row([workload], |row| row.get(0))
            .optional()?;
        match digest.as_deref() {
            None => return Err(unknown()),
            Some(digest) if digest != program.digest => {
                return Err(Failure::new(
                    409,
                    "Stored records belong to a different plan version",
                ));
            }
            Some(_) => {}
        }
        self.read_at(connection, workload, key)
    }

    pub(super) fn read_at(
        &self,
        connection: &Connection,
        workload: &str,
        key: &str,
    ) -> Result<Record> {
        let source = row_storage::seek(connection, workload, "", &self.relation, key)?
            .ok_or_else(unknown)?;
        let mut projection = Map::new();
        projection.insert("key".into(), json!(key));
        for column in &self.fields {
            let value = source
                .get(&column.source)
                .filter(|value| match column.kind {
                    Kind::Integer => value.as_i64().is_some(),
                    Kind::Boolean => value.is_boolean(),
                    Kind::String => value.is_string(),
                })
                .ok_or_else(|| {
                    Failure::new(500, "A stored record does not match its projection")
                })?;
            projection.insert(column.name.clone(), value.clone());
        }
        Ok(Record { source, projection })
    }
}
