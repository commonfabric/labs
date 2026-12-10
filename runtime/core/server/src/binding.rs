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
    fields: Vec<(u32, u32, String, String)>,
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
            fields.push((*source_id, input.id, (*name).clone(), input.kind.clone()));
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

/// A predicate and projection over consumer field IDs in the installed export.
#[derive(Clone, serde::Serialize, Deserialize)]
pub(crate) struct Selection(pub(crate) u32, pub(crate) Value, pub(crate) Vec<u32>);

impl Binding {
    pub(super) fn observe_source_commits(&self) -> tokio::sync::broadcast::Receiver<String> {
        self.source.observe_commits()
    }

    pub(super) async fn source_changed(
        &self,
        commits: &mut tokio::sync::broadcast::Receiver<String>,
    ) -> bool {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            match commits.recv().await {
                Ok(workload) if workload == self.workload => return true,
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return false,
            }
        }
    }

    pub(super) fn source_name(&self) -> &str {
        &self.source_name
    }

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
                    .all(|(id, _, name, _)| g.fields.get(id) == Some(name))
        }))
    }

    pub(super) fn read_for(
        &self,
        viewer: &str,
        peer: Option<&str>,
        selection: Option<&Selection>,
        measure: bool,
    ) -> Result<Value> {
        self.source.with(|db| {
            let check_grant = || {
                if self.allowed(viewer, peer)? { Ok(()) }
                else { Err(Failure::new(403, "Source refused the bound read")) }
            };
            check_grant()?;
            let mut projected = self.fields.iter().collect::<Vec<_>>();
            let mut predicate = None;
            if let Some(Selection(key, value, columns)) = selection {
                let ids: BTreeSet<_> = columns.iter().copied().collect();
                let field = self.fields.iter().find(|(_, id, _, _)| id == key);
                projected.retain(|(_, id, _, _)| ids.contains(id));
                if ids.is_empty() || ids.len() != columns.len() || projected.len() != ids.len() {
                    return Err(Failure::new(400, "Invalid bound projection"));
                }
                let (_, _, name, kind) =
                    field.ok_or_else(|| Failure::new(400, "Invalid bound predicate"))?;
                let valid = match kind.as_str() {
                    "integer" => value.as_i64().is_some_and(|n| n.unsigned_abs() < (1_u64 << 53)),
                    "boolean" => value.is_boolean(),
                    "string" => value.as_str().is_some_and(|v| v.len() <= 1024),
                    _ => false,
                };
                if !valid {
                    return Err(Failure::new(400, "Invalid bound predicate value"));
                }
                predicate = Some((name,value));
            }
            let (generation, position, data) = db.public_export(
                &self.workload, &self.export, &self.plan_digest, viewer, measure,
            )?;
            let rows = data.as_array().ok_or_else(|| Failure::new(500,"Invalid exported rows"))?;
            let mut mapped = Vec::new();
            for row in rows {
                if predicate.is_some_and(|(name, value)| row.get(name) != Some(value)) { continue; }
                let mut output = serde_json::Map::new();
                for (_, id, name, _) in &projected {
                    let value = row.get(name).ok_or_else(|| Failure::new(500,"Missing exported field"))?;
                    output.insert(id.to_string(), value.clone());
                }
                mapped.push(output);
            }
            check_grant()?;
            Ok(json!({"kind":"rows","source":self.source_name,"generation":generation,"position":position,
                "rows":mapped,"label":commonfabric_core_kernel::Label::default()}))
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
        tokio::task::spawn_blocking(move || binding.read_for(&viewer.id, None, None, false))
            .await
            .map_err(Failure::internal)??,
    ))
}
