//! First installation is one writer transaction, including the plan's initial rows.

use super::{Program, Store, collection_layout, hash, open_space, upgrade::Artifact, windows};
use crate::{Failure, Result};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn check_catalog(db: &Connection, seeds: &BTreeMap<String, Program>) -> Result<()> {
    super::room_directory::check_personal_destinations(seeds.values())?;
    let tx = db.unchecked_transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_catalog_scope (
        workload TEXT PRIMARY KEY, private INTEGER NOT NULL, predict INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID",
    )?;
    let mut existing = tx.prepare("SELECT workload FROM crr_catalog_scope")?;
    for name in existing.query_map([], |row| row.get::<_, String>(0))? {
        if !seeds.contains_key(&name?) {
            return Err(Failure::new(
                409,
                "A previously configured pattern is missing from the catalog",
            ));
        }
    }
    drop(existing);
    for (id, program) in seeds {
        tx.execute(
            "INSERT INTO crr_catalog_scope VALUES(?,?,?) ON CONFLICT DO NOTHING",
            params![id, program.private_space, program.predict],
        )?;
        let matches: bool = tx.query_row(
            "SELECT private=?2 AND predict=?3 FROM crr_catalog_scope WHERE workload=?1",
            params![id, program.private_space, program.predict],
            |row| row.get(0),
        )?;
        if !matches {
            return Err(Failure::new(
                409,
                "Catalog partition or prediction mode differs from this store",
            ));
        }
        if program.embedding.is_some() {
            let stored: Option<String> = tx
                .query_row(
                    "SELECT plan_hash FROM spaces WHERE workload=?1 AND scope=''",
                    [id],
                    |row| row.get(0),
                )
                .optional()?;
            if stored
                .as_ref()
                .is_some_and(|digest| digest != &program.digest)
            {
                return Err(Failure::new(
                    409,
                    "Configured embedding query differs from the stored identity",
                ));
            }
        }
        super::embedding::pin(&tx, id, program)?;
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn restore(db: &Connection, programs: &mut BTreeMap<String, Program>) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_installed_patterns(
        name TEXT PRIMARY KEY, digest TEXT NOT NULL, artifact TEXT NOT NULL)",
    )?;
    let tx = db.unchecked_transaction()?;
    let mut query = tx.prepare("SELECT name, digest, artifact FROM crr_installed_patterns")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        let digest: String = row.get(1)?;
        let artifact: Artifact = serde_json::from_str(&row.get::<_, String>(2)?)?;
        let owner = super::scalar_observation::owner(&tx, &name)?;
        let mut program = artifact.verified_program(owner.is_some(), false)?;
        super::embedding::restore_identity(&mut program, &digest)?;
        super::embedding::pin(&tx, &name, &program)?;
        super::boolean_undo::adopt_legacy(&tx, &name, &mut program)?;
        super::boolean_undo::import_legacy_evidence(&tx, &name, &program)?;
        if owner.is_some() != program.observation.is_some() {
            return Err(Failure::new(
                409,
                "Invalid persisted scalar observation binding",
            ));
        }
        if digest != program.digest || programs.insert(name, program).is_some() {
            return Err(Failure::new(409, "Conflicting installed plan identity"));
        }
    }
    drop(rows);
    drop(query);
    tx.commit()?;
    Ok(())
}

impl Program {
    pub(super) fn install_windows(&mut self, name: &str, db: &Connection) -> Result<()> {
        super::query_binding::install_index(db, name, self)?;
        if self.predict {
            return Ok(());
        }
        let public = self.compiled.public_windows();
        let equality = self
            .layouts
            .is_empty()
            .then(|| self.compiled.equality_windows())
            .flatten();
        if public.is_none() && equality.is_none() {
            return Ok(());
        }
        let primitive: BTreeMap<_, _> = super::locked_primitive::layouts(db, name)?
            .into_iter()
            .collect();
        let text = super::locked_text::layouts(db, name)?;
        let mixed = super::mixed_rows::layouts(db, name)?;
        let supported = |relation: &str| {
            !mixed.contains_key(relation) && !text.iter().any(|(name, _)| name == relation)
        };
        self.windows = public.and_then(|windows| {
            windows
                .into_iter()
                .map(|window| {
                    if !supported(&window.table) {
                        return None;
                    }
                    let layout = primitive.get(&window.table);
                    windows::WindowRead::compile(name, window, layout)
                })
                .collect()
        });
        self.equality_windows = equality.and_then(|windows| {
            windows
                .into_iter()
                .map(|window| {
                    if !supported(&window.table) {
                        return None;
                    }
                    let layout = primitive.get(&window.table);
                    windows::EqualityRead::compile(name, window, layout)
                })
                .collect()
        });
        for window in self.windows.iter().flatten() {
            window.install(db)?;
        }
        for window in self.equality_windows.iter().flatten() {
            window.install(db)?;
        }
        Ok(())
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChildImport {
    provider: String,
    plan_digest: String,
    component_digest: String,
    site: String,
}

fn child_link_refused() -> Failure {
    Failure::new(409, "The installed child does not match its pinned binding")
}

fn visit_child(node: &mut Value, site: &str, mut found: impl FnMut(&mut Value)) -> usize {
    fn visit(node: &mut Value, site: &str, found: &mut dyn FnMut(&mut Value)) -> usize {
        if let Some(items) = node.as_array_mut() {
            return items.iter_mut().map(|item| visit(item, site, found)).sum();
        }
        if node["child"]["site"] == site {
            found(node);
            return 1;
        }
        if let Some(fields) = node.as_object_mut() {
            return ["children", "item", "yes", "no"]
                .iter()
                .filter_map(|key| fields.get_mut(*key).map(|child| visit(child, site, found)))
                .sum();
        }
        0
    }
    visit(node, site, &mut found)
}

fn field_ids(lock: &Value, relation: &str) -> Option<Value> {
    let table = lock["relations"]
        .as_array()?
        .iter()
        .find(|table| table["name"] == relation)?;
    let columns = table["fields"]
        .as_array()?
        .iter()
        .filter(|field| field["retired"] != true)
        .map(|field| {
            let id = field["id"].as_str()?;
            Some((id, json!([field["storage"], field["type"]])))
        })
        .collect::<Option<BTreeMap<_, _>>>()?;
    Some(json!([table["id"], columns]))
}

fn child_contract(node: &Value) -> Value {
    let mut contract = node["child"].clone();
    if let Some(fields) = contract.as_object_mut() {
        fields.remove("siteId");
        fields.remove("path");
    }
    contract
}

fn projected_fields(projection: &Value) -> Option<BTreeSet<&str>> {
    projection["project"]
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect()
}

impl Store {
    pub(super) fn link_child(&self, artifact: &mut Artifact) -> Result<bool> {
        let Some(display) = artifact.display.as_mut().and_then(Value::as_object_mut) else {
            return Ok(false);
        };
        let Some(import) = display.remove("childImport") else {
            return Ok(false);
        };
        let link: ChildImport =
            serde_json::from_value(import.clone()).map_err(|_| child_link_refused())?;
        let provider = self
            .programs
            .get(&link.provider)
            .filter(|provider| provider.digest == link.plan_digest)
            .ok_or_else(child_link_refused)?;
        let mut template = provider.display["template"].clone();
        let mut component = Value::Null;
        if visit_child(&mut template, &link.site, |node| component = node.clone()) != 1 {
            return Err(child_link_refused());
        }
        let verbs = crate::template::child_verbs(&component["child"])?;
        let mut steps = serde_json::Map::new();
        for verb in &verbs {
            if display["verbs"][verb] != provider.display["verbs"][verb] {
                return Err(child_link_refused());
            }
            let body = provider.plan["events"]
                .get(*verb)
                .ok_or_else(child_link_refused)?;
            steps.insert((*verb).to_owned(), body.clone());
        }
        // Existing one-action imports pin the instruction array directly.
        let code = if verbs.len() == 1 {
            &steps[verbs[0]]
        } else {
            &json!(steps)
        };
        if hash(json!([component, code]).to_string().as_bytes()) != link.component_digest {
            return Err(child_link_refused());
        }
        let binding = provider
            .child_bindings
            .get(verbs[0])
            .filter(|binding| binding.site == link.site)
            .ok_or_else(child_link_refused)?;
        let state = binding.state.as_ref().ok_or_else(child_link_refused)?;
        let lock = provider
            .field_lock
            .as_ref()
            .ok_or_else(child_link_refused)?;
        for relation in [&binding.table, &state.relation] {
            if provider.plan["tables"].get(relation) != artifact.plan["tables"].get(relation)
                || field_ids(lock, relation).ok_or_else(child_link_refused)?
                    != field_ids(&artifact.field_lock, relation).ok_or_else(child_link_refused)?
            {
                return Err(child_link_refused());
            }
        }
        let local_view = &artifact.plan["view"][&binding.collection];
        if local_view["table"] != binding.table
            || projected_fields(local_view)
                != projected_fields(&provider.plan["view"][&binding.collection])
        {
            return Err(child_link_refused());
        }
        let mut inserted = false;
        let template = display.get_mut("template").ok_or_else(child_link_refused)?;
        if visit_child(template, &link.site, |node| {
            if child_contract(node) == child_contract(&component) && node["item"].is_null() {
                node["item"] = component["item"].clone();
                inserted = true;
            }
        }) != 1
            || !inserted
        {
            return Err(child_link_refused());
        }
        let events = artifact.plan["events"]
            .as_object_mut()
            .ok_or_else(child_link_refused)?;
        for (verb, body) in steps {
            if events.insert(verb, body).is_some() {
                return Err(child_link_refused());
            }
        }
        // Persist the linked code and its provenance together. Reopening the
        // consumer verifies the stored program without re-resolving a name.
        display.insert("linkedChild".into(), import);
        Ok(true)
    }
}

impl Store {
    pub(crate) fn install_pattern(&mut self, name: &str, artifact: Artifact) -> Result<Value> {
        self.install_pattern_with_observation_owner(name, artifact, None)
    }

    pub(crate) fn install_pattern_with_observation_owner(
        &mut self,
        name: &str,
        mut artifact: Artifact,
        observation_owner: Option<&str>,
    ) -> Result<Value> {
        if !crate::directory::valid_name(name)
            || artifact.source.as_ref().is_none_or(String::is_empty)
            || artifact
                .display
                .as_ref()
                .and_then(|v| v["title"].as_str())
                .is_none_or(|v| v.trim().is_empty() || v.len() > 160)
        {
            return Err(Failure::new(
                400,
                "Expected a pattern ID, source and display title",
            ));
        }
        if artifact.observation.is_some() != observation_owner.is_some() {
            return Err(Failure::new(
                422,
                "A scalar observation requires an operator owner binding",
            ));
        }
        self.link_child(&mut artifact)?;
        let mut program = artifact.verified_program(observation_owner.is_some(), false)?;
        super::boolean_undo::adopt_legacy(&self.db, name, &mut program)?;
        let encoded = serde_json::to_string(&artifact)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        if super::child_viewers::enabled(&program) {
            super::child_viewers::install_owner_index(&tx)?;
        }
        let prior: Option<(String, String)> = tx
            .query_row(
                "SELECT digest,artifact FROM crr_installed_patterns WHERE name=?",
                [name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((digest, body)) = &prior
            && body == &encoded
        {
            super::embedding::restore_identity(&mut program, digest)?;
            super::embedding::pin(&tx, name, &program)?;
        }
        if prior.is_some() || self.programs.contains_key(name) {
            if prior
                .as_ref()
                .is_none_or(|(digest, body)| digest != &program.digest || body != &encoded)
                || super::scalar_observation::owner(&tx, name)?.as_deref() != observation_owner
                || self
                    .programs
                    .get(name)
                    .is_some_and(|p| p.digest != program.digest)
            {
                return Err(Failure::new(
                    409,
                    "Pattern ID already belongs to an installed version",
                ));
            }
            let receipt = json!({"id":name,"digest":program.digest,"installed":false});
            if !self.programs.contains_key(name) {
                // A prior commit can have reached the database before its label checkpoint.
                program.install_windows(name, &tx)?;
                tx.commit()?;
                self.writer.sync_labels(&self.db)?;
                self.programs.insert(name.to_owned(), program);
            }
            return Ok(receipt);
        }
        if let Some((owner, observation)) = observation_owner.zip(program.observation.as_deref()) {
            observation.bind(&tx, name, owner)?;
        }
        collection_layout::install_in(&tx, name, &program.layouts)?;
        super::mixed_rows::install_program(&tx, name, &program)?;
        super::locked_text::install_program(&tx, name, &program)?;
        super::locked_primitive::install(&tx, name, &program)?;
        super::collection_inputs::bind(&tx, name, &program)?;
        super::chat_files::bind(&tx, name, &program)?;
        super::room_access::pin(&tx, name, &program)?;
        program.install_windows(name, &tx)?;
        super::public_search::install(&tx, name, &program)?;
        super::public_item_window::install(&tx, name, &program)?;
        super::public_prose_references::install(&tx, name, &program)?;
        super::public_edited_window::install(&tx, name, &program)?;
        super::activity_rank::bind(&tx, name, &program)?;
        open_space(&tx, name, observation_owner.unwrap_or(""), &program)?;
        super::embedding::pin(&tx, name, &program)?;
        tx.execute(
            "INSERT INTO crr_installed_patterns VALUES(?,?,?)",
            params![name, program.digest, encoded],
        )?;
        tx.commit()?;
        if observation_owner.is_some() {
            self.writer.sync_labels(&self.db)?;
        }
        let receipt = json!({"id":name,"digest":program.digest,"installed":true});
        self.programs.insert(name.to_owned(), program);
        Ok(receipt)
    }

    pub(crate) fn pattern_artifact(&self, name: &str) -> Result<Option<Artifact>> {
        let digest = &self
            .programs
            .get(name)
            .ok_or_else(|| Failure::new(404, "Unknown pattern"))?
            .digest;
        // The current revision can rename a source field without changing plan bytes.
        let encoded: Option<String> = self.db.query_row(
            "SELECT artifact FROM crr_plan_versions WHERE workload=?1 AND digest=?2 ORDER BY revision DESC LIMIT 1",
            params![name,digest],|r|r.get(0)).optional()?;
        let encoded = match encoded {
            Some(value) => Some(value),
            None => self
                .db
                .query_row(
                    "SELECT artifact FROM crr_installed_patterns WHERE name=? AND digest=?",
                    params![name, digest],
                    |r| r.get(0),
                )
                .optional()?,
        };
        encoded
            .map(|s| serde_json::from_str(&s).map_err(Failure::from))
            .transpose()
    }
}
