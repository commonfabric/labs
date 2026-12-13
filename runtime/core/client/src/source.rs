//! Conditional installs, nonmutating compile reports and direct source reads.

use commonfabric_core_abi::{
    administration::{Condition as WireCondition, Options},
    source::{LockMode, SaveResult, SourceMessage, SourceResult},
};
use commonfabric_core_compiler::PlanLock;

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
    pub async fn save(&mut self, address: &Address, save: Save) -> Result<Json> {
        self.check_authority(address)?;
        let id = save.event_id;
        let condition = match save.condition {
            Condition::First => WireCondition::First,
            Condition::Revision(_) if save.bundle.lock.is_none() => {
                return Err(usage("A revision requires the lineage lock").into());
            }
            Condition::Revision(n) => WireCondition::ExpectedRevision(n),
        };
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
        let args = json!({"entry":save.bundle.entry,"condition":format!("{condition:?}")});
        let bytes = SourceMessage::SavePattern {
            request_id: 1,
            space: space(address)?.to_vec(),
            bundle: save.bundle,
            lock_mode,
            expected_plan_hash: None,
        }
        .encode_with(&options)
        .ok_or("Invalid source request")?;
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
            SaveResult::Rejected { diagnostics } => ("rejected", diagnostics),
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
            SaveResult::Refused => ("refused", vec![]),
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
                        "severity": format!("{:?}",d.severity), "rule": d.rule, "message": d.message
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
