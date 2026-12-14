//! Conditional installs, nonmutating compile reports and direct source reads.

use commonfabric_core_abi::{
    administration::{Condition as WireCondition, Options},
    source::{LockMode, SaveResult, SourceMessage, SourceResult},
};
use commonfabric_core_compiler::{
    CompileRequest, PlanLock, lock::default_lineage, resolve_bindings,
};

use crate::{Address, Client, Id, Json, Result, SourceBundle, json, space, usage, values};

/// An editor guards the lineage revision even for comment-only changes.
pub enum Condition {
    First,
    Revision(u64),
}

pub struct Save {
    pub bundle: SourceBundle,
    pub condition: Condition,
    pub check: bool,
    pub update_lock: bool,
    pub event_id: Id,
}

impl Client {
    /// The authenticated principal's home at the connected deployment.
    pub fn home_address(&self) -> Result<Address> {
        Ok(Address::new(
            self.authority.clone(),
            Some(self.principal().to_string()),
            None,
            vec![],
        )?)
    }

    /// Returns the installed hash and conditional save revision, if present.
    pub async fn installed_lineage(
        &mut self,
        base: &Address,
        lineage: Id,
    ) -> Result<Option<(Id, u64)>> {
        self.catalog_row(base, "lineages", lineage)
            .await?
            .map(|row| {
                Ok((
                    crate::fixed(row["2"].as_str().ok_or("Missing plan hash")?)?,
                    row["3"].as_u64().ok_or("Missing revision")?,
                ))
            })
            .transpose()
    }

    /// Supplies the principal only for the authenticated home root.
    pub async fn root_bindings(
        &mut self,
        base: &Address,
        lineage: Id,
        mut bindings: Json,
    ) -> Result<Json> {
        if base.space() == Some(self.principal().as_str())
            && let Some(row) = self.catalog_row(base, "lineages", lineage).await?
            && row["4"] == true
        {
            let hash = crate::fixed(row["2"].as_str().ok_or("Missing plan hash")?)?;
            let source = self.source(base, hash).await?;
            if let Some(text) = source["lock"].as_str() {
                let lock = PlanLock::parse(text).map_err(|_| "Invalid installed lock")?;
                if let Some(input) = lock.principal_input("owner")
                    && let Some(map) = bindings.as_object_mut()
                {
                    map.entry(input.to_string())
                        .or_insert_with(|| json!(self.principal().as_str()));
                }
            }
        }
        Ok(bindings)
    }

    /// An unlocked first save can use the lineage already named at genesis.
    /// Independent patterns still receive fresh server-assigned lineages.
    async fn root_lock(
        &mut self,
        address: &Address,
        bundle: &SourceBundle,
    ) -> Result<Option<Vec<u8>>> {
        let row = match self.catalog_row(address, "space", space(address)?).await {
            Ok(Some(row)) => row,
            Ok(None) => return Ok(None),
            Err(e)
                if e.downcast_ref::<crate::Failure>()
                    .is_some_and(|f| f.0["status"] == "not-found") =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let Some(root) = row["2"].as_str() else {
            return Ok(None);
        };
        let request = CompileRequest {
            entry: bundle.entry.clone(),
            modules: bundle.modules.clone(),
            lock: None,
            lock_mode: commonfabric_core_compiler::LockMode::Init,
            limits: Default::default(),
        };
        if let Ok(analysis) = resolve_bindings(&request)
            && default_lineage(&analysis, &bundle.entry) == root
        {
            let lock = PlanLock::new(root.into())
                .and_then(|l| l.to_json())
                .map_err(|_| "Invalid root lineage")?;
            return Ok(Some(lock.into_bytes()));
        }
        Ok(None)
    }

    pub async fn save(&mut self, address: &Address, mut save: Save) -> Result<Json> {
        self.check_authority(address)?;
        let id = save.event_id;
        let condition = match save.condition {
            Condition::First => WireCondition::First,
            Condition::Revision(_) if save.bundle.lock.is_none() => {
                return Err(usage("A revision requires the lineage lock").into());
            }
            Condition::Revision(n) => WireCondition::ExpectedRevision(n),
        };
        if address.space() == Some(self.principal().as_str())
            && matches!(save.condition, Condition::First)
            && save.bundle.lock.is_none()
            && !save.update_lock
            && let Some(lock) = self.root_lock(address, &save.bundle).await?
        {
            save.bundle.lock = Some(lock);
            save.update_lock = true;
        }
        let options = Options {
            condition: Some(condition),
            client_event_id: Some(id.to_vec()),
            check: save.check,
            branch: self.branch,
            ..Default::default()
        };
        let lock_mode = match (save.bundle.lock.is_some(), save.update_lock) {
            (false, false) => LockMode::Init,
            (true, false) => LockMode::Check,
            (true, true) => LockMode::Update,
            (false, true) => return Err(usage("Updating a lock requires an input lock").into()),
        };
        let entry = save.bundle.entry.clone();
        let args = json!({"entry":entry,"condition":format!("{condition:?}")});
        let bytes = SourceMessage::SavePattern {
            request_id: 1,
            space: space(address)?.to_vec(),
            bundle: save.bundle,
            lock_mode,
            expected_plan_hash: None,
        }
        .encode_with(&options)
        .ok_or_else(|| {
            crate::bundle::invalid_bundle(
                &entry,
                "Source request exceeds the wire limits or is invalid",
            )
        })?;
        if save.check {
            let reply = self.exchange(bytes).await?;
            self.saved(&reply, id, true, address)
        } else {
            self.submit(id, address, "save", args, bytes, false).await
        }
    }

    pub(crate) fn saved(
        &mut self,
        bytes: &[u8],
        id: Id,
        check: bool,
        address: &Address,
    ) -> Result<Json> {
        let Some((
            SourceMessage::SavePatternResult {
                seq,
                request_id: 1,
                result,
                outcome,
            },
            options,
        )) = SourceMessage::decode_with(bytes)
        else {
            return Err("Expected save result".into());
        };
        self.sequence(seq)?;
        if options.client_event_id.as_deref().is_some_and(|v| v != id) {
            return Err("Save ID mismatch".into());
        }
        let mut reply = json!({
            "address": address.to_string(), "revision": options.revision,
            "bundle_id": options.bundle_id.map(hex::encode), "check": check, "changes": []
        });
        if let Some(report) = &options.report {
            reply["class"] = json!(report.refusal);
            reply["changes"] = json!(report.changes);
            reply["plan_hash"] = json!(report.plan_hash.map(hex::encode));
        }
        let (status, diagnostics) = match result {
            SaveResult::Accepted {
                plan_hash,
                lock,
                sub_plan_hashes,
                diagnostics,
            } if !check => {
                let text = String::from_utf8(lock)?;
                reply["lineage"] = json!(
                    PlanLock::parse(&text)
                        .map_err(|_| "Invalid returned lock")?
                        .lineage
                );
                reply["lock"] = json!(text);
                reply["plan_hash"] = json!(hex::encode(plan_hash));
                reply["sub_plans"] =
                    json!(sub_plan_hashes.iter().map(hex::encode).collect::<Vec<_>>());
                let receipt = values::receipt(
                    outcome.as_deref().ok_or("Missing install receipt")?,
                    address,
                )?;
                if receipt["status"] != "committed" {
                    return Err("Uncommitted install".into());
                }
                reply["receipt"] = receipt;
                ("committed", diagnostics)
            }
            SaveResult::Rejected { diagnostics } => {
                if reply["class"].is_null() || reply["class"] == "compile" {
                    reply["class"] = json!("invalid");
                }
                ("rejected", diagnostics)
            }
            SaveResult::Busy { retry_after_ms } => {
                reply["retry_after_ms"] = json!(retry_after_ms);
                ("busy", vec![])
            }
            SaveResult::Refused
                if check
                    && options.check
                    && options
                        .report
                        .is_some_and(|r| r.refusal.is_none() && r.plan_hash.is_some()) =>
            {
                ("checked", vec![])
            }
            SaveResult::Refused => {
                // A session can hide an inaccessible target before directory dispatch.
                if reply["class"].is_null() {
                    reply["class"] = json!("not-found");
                }
                ("refused", vec![])
            }
            SaveResult::Fault => ("fault", vec![]),
            _ => return Err("Unexpected install or plan claim".into()),
        };
        reply["status"] = json!(status);
        reply["diagnostics"] = Json::Array(
            diagnostics
                .iter()
                .map(|d| {
                    json!({
                        "file": d.file, "line": d.line, "column": d.column,
                        "severity": format!("{:?}",d.severity), "rule": d.rule, "code": d.rule, "message": d.message
                    })
                })
                .collect(),
        );
        Ok(reply)
    }

    /// Fetches the owner's bundle without opening any subscription.
    pub async fn source(&mut self, address: &Address, hash: Id) -> Result<Json> {
        self.check_authority(address)?;
        let request = SourceMessage::FetchSource {
            request_id: 1,
            space: space(address)?.to_vec(),
            plan_hash: hash,
        };
        let bytes = self
            .exchange(request.encode().ok_or("Invalid source request")?)
            .await?;
        let Some((
            SourceMessage::SourceReply {
                seq,
                request_id: 1,
                plan_hash,
                result,
            },
            options,
        )) = SourceMessage::decode_with(&bytes)
        else {
            return Err("Expected source reply".into());
        };
        self.sequence(seq)?;
        if plan_hash != hash {
            return Err("Source plan mismatch".into());
        }
        let mut reply = match result {
            SourceResult::Found {
                bundle_hash,
                bundle,
                compiler_version,
                ..
            }
            | SourceResult::FoundWithHistory {
                bundle_hash,
                bundle,
                compiler_version,
                ..
            } => json!({
                "status":"found","bundle_id":hex::encode(bundle_hash),"entry":bundle.entry,"modules":bundle.modules,
                "lock":bundle.lock.map(String::from_utf8).transpose()?,"compiler_version":compiler_version
            }),
            SourceResult::NoSource => json!({"status":"no-source"}),
            SourceResult::Refused => json!({"status":"refused"}),
        };
        reply["revision"] = json!(options.revision);
        reply["plan_hash"] = json!(hex::encode(hash));
        reply["address"] = json!(address.to_string());
        Ok(reply)
    }
}
