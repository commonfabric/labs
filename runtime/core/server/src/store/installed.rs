//! First installation is one writer transaction, including the plan's initial rows.

use super::{Program, Store, collection_layout, open_space, upgrade::Artifact, windows};
use crate::{Failure, Result};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) fn check_catalog(db: &Connection, seeds: &BTreeMap<String, Program>) -> Result<()> {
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
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn restore(db: &Connection, programs: &mut BTreeMap<String, Program>) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_installed_patterns(
        name TEXT PRIMARY KEY, digest TEXT NOT NULL, artifact TEXT NOT NULL)",
    )?;
    let mut query = db.prepare("SELECT name, digest, artifact FROM crr_installed_patterns")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        let digest: String = row.get(1)?;
        let artifact: Artifact = serde_json::from_str(&row.get::<_, String>(2)?)?;
        let program = artifact.verified_program(false, false)?;
        if digest != program.digest || programs.insert(name, program).is_some() {
            return Err(Failure::new(409, "Conflicting installed plan identity"));
        }
    }
    Ok(())
}

impl Program {
    pub(super) fn install_windows(&mut self, name: &str, db: &Connection) -> Result<()> {
        if !self.predict
            && let Some(windows) = self.compiled.public_windows()
        {
            let primitive: BTreeMap<_, _> = super::locked_primitive::layouts(db, name)?
                .into_iter()
                .collect();
            self.windows = windows
                .into_iter()
                .map(|window| {
                    let layout = primitive.get(&window.table);
                    windows::WindowRead::compile(name, window, layout)
                })
                .collect();
            for window in self.windows.iter().flatten() {
                window.install(db)?;
            }
        }
        Ok(())
    }
}

impl Store {
    pub(crate) fn install_pattern(&mut self, name: &str, artifact: Artifact) -> Result<Value> {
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
        let mut program = artifact.verified_program(false, false)?;
        let encoded = serde_json::to_string(&artifact)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        let prior: Option<String> = tx
            .query_row(
                "SELECT artifact FROM crr_installed_patterns WHERE name=?",
                [name],
                |r| r.get(0),
            )
            .optional()?;
        if self.programs.contains_key(name) {
            if prior.as_deref() == Some(encoded.as_str())
                && self.programs[name].digest == program.digest
            {
                return Ok(json!({"id":name,"digest":program.digest,"installed":false}));
            }
            return Err(Failure::new(
                409,
                "Pattern ID already belongs to an installed version",
            ));
        }
        collection_layout::install_in(&tx, name, &program.layouts)?;
        super::locked_text::install_program(&tx, name, &program)?;
        super::locked_primitive::install(&tx, name, &program)?;
        program.install_windows(name, &tx)?;
        open_space(&tx, name, "", &program)?;
        tx.execute(
            "INSERT INTO crr_installed_patterns VALUES(?,?,?)",
            params![name, program.digest, encoded],
        )?;
        tx.commit()?;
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
