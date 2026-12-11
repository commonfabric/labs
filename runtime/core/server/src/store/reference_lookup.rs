//! Public key lookups driven by the rows and links already in a scoped view.

use std::collections::BTreeSet;

use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{Failure, Result};

use super::{Program, row_storage};

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Declaration {
    window: String,
    links: String,
    source_key: String,
    target_key: String,
    output: String,
    fields: Vec<String>,
}

#[derive(Clone)]
pub(super) struct Lookup {
    declaration: Declaration,
    relation: String,
    summary_columns: Vec<String>,
}

impl Lookup {
    pub(super) fn verify(spec: &Value, program: &Program) -> Result<Self> {
        let invalid = || {
            Failure::new(
                409,
                "Reference lookup requires public direct row projections",
            )
        };
        let declaration: Declaration =
            serde_json::from_value(spec.clone()).map_err(|_| invalid())?;
        if program.private_space || program.predict {
            return Err(invalid());
        }
        let windows = program.compiled.public_windows().ok_or_else(invalid)?;
        let visible = windows
            .iter()
            .find(|item| item.output == declaration.window && item.limit.is_some())
            .ok_or_else(invalid)?;
        let links = windows
            .iter()
            .find(|item| item.output == declaration.links)
            .ok_or_else(invalid)?;
        let visible_columns = visible.projection.as_ref().ok_or_else(invalid)?;
        let link_columns = links.projection.as_ref().ok_or_else(invalid)?;
        let link_fields = &program.plan["tables"][&links.table]["fields"];
        if visible_columns.get("$key").map(String::as_str) != Some("$key")
            || [&declaration.source_key, &declaration.target_key]
                .into_iter()
                .any(|key| {
                    link_columns
                        .get(key)
                        .is_none_or(|stored| link_fields[stored] != "string")
                })
            || program.plan["view"].get(&declaration.output).is_some()
            || declaration.output.is_empty()
            || declaration.output.len() > 64
            || !declaration
                .output
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            || declaration.fields.is_empty()
            || declaration.fields.len() > 8
            || declaration.fields.iter().collect::<BTreeSet<_>>().len() != declaration.fields.len()
            || declaration.fields.iter().any(|field| {
                matches!(field.as_str(), "key" | "$key")
                    || visible_columns.get(field).is_none_or(|stored| {
                        !matches!(
                            program.plan["tables"][&visible.table]["fields"][stored].as_str(),
                            Some("integer" | "string" | "boolean")
                        )
                    })
            })
        {
            return Err(invalid());
        }
        let summary_columns = declaration
            .fields
            .iter()
            .map(|field| visible_columns[field].clone())
            .collect();
        Ok(Self {
            summary_columns,
            declaration,
            relation: visible.table.clone(),
        })
    }

    pub(super) fn project(
        &self,
        db: &Connection,
        workload: &str,
        scope: &str,
        view: &mut Value,
    ) -> Result<()> {
        let binding = &self.declaration;
        let displayed = members(&view[&binding.window])
            .filter_map(|row| row["$key"].as_str())
            .collect::<BTreeSet<_>>();
        let related = members(&view[&binding.links])
            .filter(|link| {
                link[&binding.source_key]
                    .as_str()
                    .is_some_and(|id| displayed.contains(id))
            })
            .filter_map(|link| link[&binding.target_key].as_str())
            .filter(|key| !displayed.contains(key))
            .collect::<BTreeSet<_>>();
        let mut summaries = Vec::with_capacity(related.len());
        for key in related {
            if let Some(row) = row_storage::seek(db, workload, scope, &self.relation, key)? {
                let mut summary = Map::new();
                summary.insert("key".into(), json!(key));
                for (field, column) in binding.fields.iter().zip(&self.summary_columns) {
                    let value = row.get(column).ok_or_else(|| {
                        Failure::new(500, "A stored reference row is missing a projected field")
                    })?;
                    summary.insert(field.clone(), value.clone());
                }
                summaries.push(summary);
            }
        }
        if !summaries.is_empty() {
            if view.get(&binding.output).is_some() {
                return Err(Failure::new(
                    500,
                    "A reference lookup overwrites a view field",
                ));
            }
            view[&binding.output] = json!(summaries);
        }
        Ok(())
    }
}

fn members(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}
