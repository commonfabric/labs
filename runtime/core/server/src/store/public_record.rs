//! Verified keyed reads from explicitly public, directly projected relations.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    Failure, Result,
    session_role::{Role, Session},
};

use super::{Program, locked_primitive::Kind, row_storage};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    window: String,
    fields: Vec<String>,
    ownership: Option<String>,
    activity: Option<String>,
}

#[derive(Clone, Eq, PartialEq)]
pub(super) struct Lookup {
    relation: String,
    fields: Vec<Column>,
    issuer_ownership: bool,
    activity: Option<String>,
}

#[derive(Clone, Eq, PartialEq)]
struct Column {
    name: String,
    source: String,
    kind: Kind,
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ItemKey {
    Key,
    Number,
}

pub(super) const MAX_ITEM_NUMBER: i64 = (1 << 53) - 1;

pub(super) fn item_number(key: &str) -> Option<i64> {
    let digits = key.strip_prefix('[')?.strip_suffix(']')?;
    let number: i64 = digits.parse().ok()?;
    ((1..=MAX_ITEM_NUMBER).contains(&number) && key == format!("[{number}]")).then_some(number)
}

impl ItemKey {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Number => "number",
        }
    }

    pub(super) fn verify(spec: &Value, lookup: &Lookup) -> Result<Self> {
        match spec.as_str() {
            Some("key") => Ok(Self::Key),
            Some("number")
                if lookup
                    .fields
                    .iter()
                    .any(|column| column.name == "number" && column.kind == Kind::Integer) =>
            {
                Ok(Self::Number)
            }
            _ => Err(Failure::new(
                409,
                "An item route requires a verified key format",
            )),
        }
    }

    pub(crate) fn valid(self, key: &str) -> bool {
        match self {
            Self::Key => !key.is_empty() && key.len() <= 4096 && !key.chars().any(char::is_control),
            Self::Number => item_number(key).is_some(),
        }
    }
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
        let table = &program.plan["tables"][&window.table];
        let source_fields = &table["fields"];
        let issuer_ownership = match declaration.ownership.as_deref() {
            None => false,
            Some("issuer")
                if program.compiled.all_rows_visible()
                    && table["read"] == "all"
                    && table["write"] == "issuer"
                    && source_fields["issuer"] == "string"
                    && declaration
                        .fields
                        .iter()
                        .all(|name| !matches!(name.as_str(), "authorship" | "canEdit")) =>
            {
                true
            }
            _ => return Err(invalid()),
        };
        if let Some(name) = &declaration.activity
            && (!super::public_item_window::identifier(name)
                || declaration.fields.contains(name)
                || matches!(
                    name.as_str(),
                    "key"
                        | "issuer"
                        | "authorship"
                        | "canEdit"
                        | "mentions"
                        | "backlinks"
                        | "bodyParts"
                        | "moreMentions"
                        | "moreBacklinks"
                )
                || !program
                    .activity_window
                    .as_ref()
                    .is_some_and(|activity| activity.supplies_detail_for(&window.table)))
        {
            return Err(invalid());
        }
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
            issuer_ownership,
            activity: declaration.activity,
        })
    }

    pub(super) fn relation(&self) -> &str {
        &self.relation
    }

    pub(super) fn includes(&self, name: &str) -> bool {
        self.fields.iter().any(|column| column.name == name)
            || (self.issuer_ownership && matches!(name, "authorship" | "canEdit"))
    }

    pub(super) fn supplies_detail_context(&self) -> bool {
        self.issuer_ownership && self.activity.is_some()
    }

    pub(super) fn activity_projection(&self) -> Option<&str> {
        self.activity.as_deref()
    }

    pub(super) fn same_fields(&self, expected: &Self) -> bool {
        self.relation == expected.relation && self.fields == expected.fields
    }

    pub(super) fn project_detail_context(
        &self,
        db: &Connection,
        workload: &str,
        program: &Program,
        actor: &Session,
        source: &Map<String, Value>,
        item: &mut Value,
    ) -> Result<()> {
        let captured = program
            .item_archive
            .as_ref()
            .is_some_and(|archive| archive.present(item));
        if self.issuer_ownership && !captured {
            if super::has_cfc_metadata(db)? {
                return Err(Failure::new(
                    409,
                    "Item ownership requires an unlabeled store",
                ));
            }
            let issuer = source
                .get("issuer")
                .and_then(Value::as_str)
                .ok_or_else(|| Failure::internal("Public record issuer is missing"))?;
            let own = issuer == actor.id;
            item["authorship"] = json!(if own { "you" } else { "a local member" });
            item["canEdit"] = json!(own && actor.role == Role::Writer);
        }
        if let Some(output) = &self.activity {
            let activity = program
                .activity_window
                .as_ref()
                .ok_or_else(|| Failure::internal("Missing checked activity window"))?;
            let key = item["key"].as_str().ok_or_else(unknown)?;
            item[output] = activity
                .item_metadata(db, workload, key)?
                .ok_or_else(unknown)?;
        }
        Ok(())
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
