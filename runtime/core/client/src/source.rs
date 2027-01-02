//! Conditional installs, nonmutating compile reports and direct source reads.

use crate::session::Key;
use crate::{Address, Client, Id, Json, Result, SourceBundle, json, space, usage, values};
use commonfabric_core_protocol::{
    administration::{Condition as WireCondition, Options},
    source::{LockMode, SaveResult, SourceMessage, SourceResult},
};

/// A save that this client sent before. See [`Client::earlier_saves`].
pub struct EarlierSave {
    pub event_id: Id,

    /// Whether the server can no longer be asked what became of it.
    pub expired: bool,

    /// The answer in the journal.
    pub receipt: Option<Json>,
}

/// An editor guards the lineage revision even for comment-only changes.
#[derive(Clone, Copy)]
pub enum Condition {
    First,
    Revision(u64),
}

#[derive(Clone)]
pub struct Save {
    pub bundle: SourceBundle,
    pub condition: Condition,
    pub check: bool,
    pub update_lock: bool,
    pub edits: Vec<crate::LockEdit>,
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

    /// The first issuer owns the requests in a session acting for a person.
    pub fn requester_home(&self) -> Result<Address> {
        let person = self
            .credentials
            .chain
            .first()
            .map_or(self.principal(), |link| &link.issuer);
        Ok(Address::new(
            self.authority.clone(),
            Some(person.to_string()),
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

    /// The journaled saves that are the same as `save`, oldest first, or only
    /// those without an answer. Unless one is expired, [`Client::replay`] gives
    /// its result, where a new event is refused for the revision that it raised
    /// (LIFE-66). A save that names no revision has none, because the same source
    /// can be installed twice on purpose.
    pub fn earlier_saves(
        &self,
        address: &Address,
        save: &Save,
        unanswered: bool,
    ) -> Result<Vec<EarlierSave>> {
        if save.check || !matches!(save.condition, Condition::Revision(_)) {
            return Ok(vec![]);
        }
        let request = self.save_request(address, save, save.event_id)?;
        self.same_saves(address, &request, unanswered)
    }

    pub async fn send_save(&mut self, address: &Address, save: Save) -> Result<Json> {
        self.check_authority(address)?;
        let id = save.event_id;
        let entry = save.bundle.entry.clone();
        let (message, options) = self.save_request(address, &save, id)?;
        let condition = options.condition.expect("a save has a condition");
        let args = json!({"entry":entry,"condition":format!("{condition:?}")});
        let SourceMessage::SavePattern { request_id, .. } = message else {
            unreachable!("a save sends its source")
        };
        let bytes = message.encode_with(&options).ok_or_else(|| {
            invalid_bundle(
                &entry,
                "Source request exceeds the wire limits or is invalid",
            )
        })?;
        if save.check {
            let reply = self.exchange(Key::Request(request_id), bytes).await?;
            self.saved(&reply, id, true, address)
        } else {
            Ok(self
                .submit_labeled(id, address, "save", (args, vec![]), bytes, false)
                .await?
                .json)
        }
    }

    /// The message of a save as the event `id`.
    fn save_request(
        &self,
        address: &Address,
        save: &Save,
        id: Id,
    ) -> Result<(SourceMessage, Options)> {
        let condition = match save.condition {
            Condition::First => WireCondition::First,
            Condition::Revision(_) if save.bundle.lock.is_none() => {
                return Err(usage("A revision requires the lineage lock").into());
            }
            Condition::Revision(n) => WireCondition::ExpectedRevision(n),
        };
        if !save.edits.is_empty() && !self.lock_edits {
            return Err(usage("Server does not offer lock-edits").into());
        }
        let options = Options {
            edits: save.edits.clone(),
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
        let message = SourceMessage::SavePattern {
            request_id: self.request_id()?,
            space: space(address)?.to_vec(),
            bundle: save.bundle.clone(),
            lock_mode,
            expected_plan_hash: None,
        };
        Ok((message, options))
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
                seq: _,
                request_id: _,
                result,
                outcome,
            },
            options,
        )) = SourceMessage::decode_with(bytes)
        else {
            return Err("Expected save result".into());
        };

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
        if check && !options.guests.is_empty() {
            reply["guests"] = json!(options.guests);
        }
        let (status, diagnostics) = match result {
            SaveResult::Accepted {
                plan_hash,
                lock,
                sub_plan_hashes,
                diagnostics,
            } if !check => {
                let text = String::from_utf8(lock)?;
                reply["lineage"] = json!(serde_json::from_str::<LockIdentity>(&text)?.lineage);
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
            SaveResult::Refused if check && options.checked() => ("checked", options.check_notices),
            SaveResult::Refused => {
                // A session can hide an inaccessible target before directory dispatch.
                if reply["class"].is_null() {
                    reply["class"] = json!("not-found");
                }
                ("refused", vec![])
            }
            SaveResult::Fault => ("fault", vec![]),
            // A check changes nothing, so its unknown answer is a refusal.
            SaveResult::Unknown(number) if check => {
                reply["class"] = json!("unknown");
                reply["number"] = json!(number);
                ("refused", vec![])
            }
            SaveResult::Unknown(number) => {
                reply["number"] = json!(number);
                ("uncertain", vec![])
            }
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

    /// Fetches a readable bundle and its debug section without a subscription.
    pub async fn source(&mut self, address: &Address, hash: Id) -> Result<Json> {
        self.check_authority(address)?;
        let request_id = self.request_id()?;
        let request = SourceMessage::FetchSource {
            request_id,
            space: space(address)?.to_vec(),
            plan_hash: hash,
        };
        let bytes = self
            .exchange(
                Key::Request(request_id),
                request.encode().ok_or("Invalid source request")?,
            )
            .await?;
        let Some((
            SourceMessage::SourceReply {
                seq: _,
                request_id: _,
                plan_hash,
                result,
            },
            options,
        )) = SourceMessage::decode_with(&bytes)
        else {
            return Err("Expected source reply".into());
        };

        if plan_hash != hash {
            return Err("Source plan mismatch".into());
        }
        let mut reply = match result {
            SourceResult::Found {
                bundle_hash,
                bundle,
                compiler_version,
                debug,
                ..
            }
            | SourceResult::FoundWithHistory {
                bundle_hash,
                bundle,
                compiler_version,
                debug,
                ..
            } => json!({
                "status":"found","bundle_id":hex::encode(bundle_hash),"entry":bundle.entry,"modules":bundle.modules,
                "lock":bundle.lock.map(String::from_utf8).transpose()?,"compiler_version":compiler_version,"debug":debug.map(hex::encode)
            }),
            SourceResult::NoSource => json!({"status":"no-source"}),
            SourceResult::Refused => json!({"status":"refused"}),
            SourceResult::Unknown(number) => crate::ClientError::unknown_answer(number).0,
        };
        reply["revision"] = json!(options.revision);
        reply["plan_hash"] = json!(hex::encode(hash));
        reply["address"] = json!(address.to_string());
        Ok(reply)
    }
}

#[derive(serde::Deserialize)]
struct LockIdentity {
    lineage: String,
}

pub fn invalid_bundle(entry: &str, message: impl ToString) -> crate::Failure {
    crate::Failure(json!({
        "status":"rejected","class":"invalid",
        "diagnostics":[{"file":entry,"line":1,"column":1,"severity":"Error",
            "rule":"bundle","code":"bundle","message":message.to_string()}]
    }))
}
