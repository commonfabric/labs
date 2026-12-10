//! Binds a configured public export at startup and checks its source grant on every read.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path as FilePath, PathBuf},
    sync::Arc,
};

use crate::{App, Failure, Program, Result, authenticated, cookie, directory::Space};
use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Spec {
    pub consumer: String,
    pub name: String,
    source: String,
    workload: String,
    export: String,
    lock: BTreeMap<String, Field>,
    fields: Vec<Requested>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    id: u32,
    #[serde(default)]
    former: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Requested {
    id: u32,
    name: String,
    kind: String,
}

pub(crate) struct Binding {
    source: Arc<Space>,
    source_name: String,
    plan_digest: String,
    workload: String,
    export: String,
    // Source lock ID, consumer lock ID and current source projection key.
    fields: Vec<(u32, u32, String)>,
    grants: PathBuf,
    consumer: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    #[serde(default)]
    peer: Option<String>,
    viewer: String,
    consumer: String,
    binding: String,
    workload: String,
    export: String,
    plan_digest: String,
    fields: BTreeMap<u32, String>,
}

impl Spec {
    pub(crate) fn bind(
        &self,
        directory: &FilePath,
        spaces: &BTreeMap<String, Arc<Space>>,
        programs: &BTreeMap<String, Program>,
    ) -> std::result::Result<Binding, String> {
        let source = spaces
            .get(&self.source)
            .ok_or("Unknown source space")?
            .clone();
        if !spaces.contains_key(&self.consumer) || !super::directory::valid_name(&self.name) {
            return Err("Unknown consumer or invalid binding name".into());
        }
        let schema = programs
            .get(&self.workload)
            .and_then(|p| p.export_schema(&self.export))
            .ok_or("Export requires a bounded public projection")?;
        let mut ids = BTreeSet::new();
        let mut names = BTreeMap::new();
        for (name, field) in &self.lock {
            if !schema.contains_key(name) || !ids.insert(field.id) {
                return Err("Invalid source field lock".into());
            }
            for alias in std::iter::once(name).chain(&field.former) {
                if names.insert(alias, (name, field.id)).is_some() {
                    return Err("Ambiguous source field name".into());
                }
            }
        }
        if self.fields.is_empty() {
            return Err("The consumer must request fields".into());
        }
        let mut consumers = BTreeSet::new();
        let mut fields = Vec::new();
        for input in &self.fields {
            let (name, source_id) = names.get(&input.name).ok_or("Unknown requested field")?;
            if !consumers.insert(input.id)
                || schema.get(*name).copied() != Some(input.kind.as_str())
            {
                return Err("Incompatible consumer field".into());
            }
            fields.push((*source_id, input.id, (*name).clone()));
        }
        Ok(Binding {
            source,
            source_name: self.source.clone(),
            plan_digest: programs[&self.workload].digest.clone(),
            workload: self.workload.clone(),
            export: self.export.clone(),
            fields,
            grants: directory.join(format!("{}.exports.json", self.source)),
            consumer: self.consumer.clone(),
            name: self.name.clone(),
        })
    }
}

impl Binding {
    fn allowed(&self, viewer: &str, peer: Option<&str>) -> Result<bool> {
        let bytes = match std::fs::read(&self.grants) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(Failure::internal(e)),
        };
        let grants: Vec<Grant> = serde_json::from_slice(&bytes)?;
        Ok(grants.iter().any(|g| {
            g.peer.as_deref() == peer
                && g.viewer == viewer
                && g.consumer == self.consumer
                && g.binding == self.name
                && g.workload == self.workload
                && g.export == self.export
                && g.plan_digest == self.plan_digest
                && self
                    .fields
                    .iter()
                    .all(|(id, _, name)| g.fields.get(id) == Some(name))
        }))
    }

    pub(super) fn read_for(&self, viewer: &str, peer: Option<&str>) -> Result<Value> {
        self.source.with(|db|{
            if !self.allowed(viewer,peer)?{return Err(Failure::new(403,"Source refused the bound read"));}
            let (generation,position,rows)=db.public_export(&self.workload,&self.export,viewer)?;
            let mapped=rows.as_array().ok_or_else(||Failure::new(500,"Invalid exported rows"))?.iter().map(|row|{
                let mut output=serde_json::Map::new();
                for (_,id,name) in &self.fields {
                    output.insert(id.to_string(),row.get(name).cloned().ok_or_else(||Failure::new(500,"Missing exported field"))?);
                }
                Ok(Value::Object(output))
            }).collect::<Result<Vec<_>>>()?;
            Ok(json!({"kind":"rows","source":self.source_name,"generation":generation,"position":position,"rows":mapped}))
        })
    }
}

pub(crate) async fn read(
    State(app): State<App>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Json<Value>> {
    let token = cookie(&headers, &app.cookie_name);
    let viewer = app
        .with_store(move |db| authenticated(db, token.as_deref()))
        .await?;
    let binding = app
        .bindings
        .get(&name)
        .cloned()
        .ok_or_else(|| Failure::new(404, "Unavailable binding"))?;
    Ok(Json(
        tokio::task::spawn_blocking(move || binding.read_for(&viewer.id, None))
            .await
            .map_err(Failure::internal)??,
    ))
}
