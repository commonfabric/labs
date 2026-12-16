//! Each immutable request is published before transmission. A separate receipt
//! replaces pending state without risking the original bytes during a crash.

use std::{
    fs::{self, File},
    path::PathBuf,
    time::{Duration, SystemTime},
};

use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_protocol::outcome::{self, Disposition};
use commonfabric_core_protocol::protocol::{ClientMessage, EventMessage, FrameMessage, Outcome};
use commonfabric_core_protocol::{
    outcome_query::{OutcomeQuery, Settled, SettledState},
    source::SourceMessage,
    space::Create,
};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::session::Key;
use crate::{
    Address, Client, ClientError, ClientResult, Entity, Id, Json, Label, Result, at, fixed, json,
    now, parse_lenient, space, usage, values,
};

/// A verb response with the label of the observation the server released.
/// Missing or withheld observations have no label, including on replay.
#[derive(Debug, Default)]
pub struct LabeledOutcome {
    pub json: Json,
    pub result_label: Option<Label>,
    pub detail_label: Option<Label>,
}

impl LabeledOutcome {
    fn from_receipt(json: Json, receipt: &outcome::Outcome) -> Self {
        let mut reply = Self {
            json,
            ..Default::default()
        };
        if let Some(entry) = &receipt.observation {
            match receipt.disposition {
                Disposition::Committed { .. } => reply.result_label = Some(entry.label.clone()),
                Disposition::Refused { .. } => reply.detail_label = Some(entry.label.clone()),
                _ => {}
            }
        }
        reply
    }
}

#[derive(Clone)]
pub struct Journal(pub PathBuf);

#[derive(Serialize, Deserialize)]
struct Entry {
    client_event_id: String,
    deployment: String,
    principal: String,
    timestamp: u64,
    target: String,
    verb: String,
    reserved: bool,
    args: Json,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    instances: Vec<String>,
    branch: Option<u64>,
    request: String,
}

impl Journal {
    fn publish(&self, name: &str, value: &impl Serialize, replace: bool) -> Result<()> {
        let mut dir = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.recursive(true).create(&self.0)?;
        let mut file = NamedTempFile::new_in(&self.0)?;
        serde_json::to_writer(&mut file, value)?;
        file.as_file().sync_all()?;
        let path = self.0.join(name);
        if replace {
            file.persist(path)?;
        } else {
            file.persist_noclobber(path).map_err(|e| {
                if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                    ClientError::JournalAlreadyUsed(name.trim_end_matches(".json").into())
                } else {
                    ClientError::Journal(e.error.to_string())
                }
            })?;
        }
        #[cfg(unix)]
        File::open(&self.0)?.sync_all()?;
        Ok(())
    }

    fn open_entry(&self, name: &str) -> ClientResult<File> {
        File::open(self.0.join(format!("{name}.json"))).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                ClientError::JournalUnknown(name.into())
            } else {
                ClientError::Journal(e.to_string())
            }
        })
    }

    fn load(&self, id: Id) -> Result<Entry> {
        let name = hex::encode(id);
        let file = self.open_entry(&name)?;
        let entry: Entry =
            serde_json::from_reader(file).map_err(|e| ClientError::Journal(e.to_string()))?;
        if entry.client_event_id != name {
            return Err(ClientError::Journal("Journal identifier mismatch".into()).into());
        }
        Ok(entry)
    }

    // Settlement and deletion both touch the receipt. A concurrent replay
    // must never recreate a receipt after its request has been pruned.
    fn lock_entry(&self, name: &str) -> ClientResult<File> {
        let file = self.open_entry(name)?;
        file.lock()?;
        Ok(file)
    }

    /// Deletes a settled request and its receipt. Pending requests are retained.
    pub fn clear(&self, id: Id) -> ClientResult<()> {
        let name = hex::encode(id);
        let _lock = self.lock_entry(&name)?;
        self.load(id).map_err(ClientError::classify)?;
        let receipt = self.0.join(format!("{name}.receipt"));
        if !receipt.try_exists()? {
            return Err(ClientError::Journal("Cannot clear a pending event".into()));
        }
        let saved: Json = serde_json::from_reader(File::open(&receipt)?)
            .map_err(|e| ClientError::Journal(e.to_string()))?;
        if saved["client_event_id"] != name || !saved["status"].is_string() {
            return Err(ClientError::Journal("Invalid settlement receipt".into()));
        }
        // Keep the request ID reserved until the old receipt is gone.
        fs::remove_file(receipt)?;
        fs::remove_file(self.0.join(format!("{name}.json")))?;
        #[cfg(unix)]
        File::open(&self.0)?.sync_all()?;
        Ok(())
    }

    /// Prunes by receipt modification time. `None` selects every settled event.
    pub fn prune_settled(&self, older_than: Option<Duration>) -> ClientResult<usize> {
        if !self.0.try_exists()? {
            return Ok(0);
        }
        let now = SystemTime::now();
        let mut removed = 0;
        for file in fs::read_dir(&self.0)? {
            let file = file?;
            let path = file.path();
            if path.extension().is_none_or(|ext| ext != "receipt") || !file.file_type()?.is_file() {
                continue;
            }
            let Some(id) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| fixed::<32>(s).ok())
            else {
                continue;
            };
            if let Some(age) = older_than
                && now
                    .duration_since(file.metadata()?.modified()?)
                    .unwrap_or_default()
                    < age
            {
                continue;
            }
            self.clear(id)?;
            removed += 1;
        }
        Ok(removed)
    }

    /// Lists receipts and pending requests without exposing arguments or proofs.
    pub fn list(&self, pending_only: bool) -> Result<Vec<Json>> {
        if !self.0.try_exists()? {
            return Ok(vec![]);
        }
        let mut entries = Vec::new();
        for file in fs::read_dir(&self.0)? {
            let path = file?.path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let Some(id) = path
                .file_stem()
                .and_then(|name| name.to_str())
                .and_then(|s| fixed::<32>(s).ok())
            else {
                continue;
            };
            let receipt = self.0.join(format!("{}.receipt", hex::encode(id)));
            if pending_only && receipt.try_exists()? {
                continue;
            }
            let entry = self.load(id)?;
            let outcome: Json = if receipt.try_exists()? {
                serde_json::from_reader(File::open(receipt)?)?
            } else {
                Json::Null
            };
            entries.push(json!({
                "client_event_id": entry.client_event_id, "timestamp": entry.timestamp,
                "target": entry.target, "verb": entry.verb, "principal": entry.principal,
                "branch": entry.branch, "outcome": outcome
            }));
        }
        entries.sort_by_key(|v| v["timestamp"].as_u64());
        Ok(entries)
    }
}

fn query_target(event: &EventMessage, branch: Option<u64>) -> Result<Id> {
    let target = event.outcome_target().ok_or("Invalid event target")?;
    Ok(branch.map_or(target, |id| {
        content_hash(&[target.as_slice(), &id.to_le_bytes()].concat())
    }))
}

impl Client {
    pub(crate) async fn submit_labeled(
        &mut self,
        id: Id,
        address: &Address,
        verb: &str,
        (args, instances): (Json, Vec<String>),
        bytes: Vec<u8>,
        reserved: bool,
    ) -> Result<LabeledOutcome> {
        let entry = Entry {
            client_event_id: hex::encode(id),
            deployment: self.deployment.to_string(),
            principal: self.principal.to_string(),
            timestamp: now(),
            target: address.to_string(),
            verb: verb.into(),
            reserved,
            args,
            instances,
            branch: self.branch,
            request: hex::encode(&bytes),
        };
        let journal = self.journal.clone();
        let entry = tokio::task::spawn_blocking(move || -> Result<_> {
            journal.publish(&format!("{}.json", entry.client_event_id), &entry, false)?;
            Ok(entry)
        })
        .await??;
        self.transmit(entry, bytes, false).await
    }

    fn entry(&self, id: Id) -> Result<Entry> {
        let entry = self.journal.load(id)?;
        let address = parse_lenient(&entry.target, None)?;
        if entry.principal != self.principal.as_str()
            || entry.deployment != self.deployment.as_str()
            || address.authority() != &self.authority
        {
            return Err(usage("Journal entry belongs to another principal or deployment").into());
        }
        Ok(entry)
    }

    /// Resends the original request, including its timestamp, branch and evidence.
    pub async fn replay(&mut self, id: Id) -> Result<Json> {
        Ok(self.replay_labeled(id).await?.json)
    }

    /// Replays the journaled request and returns the newly released labels.
    pub async fn replay_labeled(&mut self, id: Id) -> Result<LabeledOutcome> {
        let entry = self.entry(id)?;
        if now().saturating_sub(entry.timestamp) >= self.retry_window_ms {
            return Err(usage("Retry window elapsed").into());
        }
        let bytes = hex::decode(&entry.request)?;
        self.resolve_instances(&entry).await?;
        self.transmit(entry, bytes, true).await
    }

    // Session naming rights expire on disconnect. Resolve the exact IDs from
    // admission, including the original target of any root alias.
    async fn resolve_instances(&mut self, entry: &Entry) -> Result<()> {
        if !entry.instances.is_empty() {
            let target = parse_lenient(&entry.target, None)?;
            let base = at(
                &target,
                target.entity().ok_or("Missing entity")?.clone(),
                vec![],
            )?;
            // A sender cannot resolve the target, and a committed receipt
            // survives a revoked provider. Admission decides redelivery.
            for address in std::iter::once(Ok(base))
                .chain(entry.instances.iter().map(|s| parse_lenient(s, None)))
            {
                if let Err(error) = self.lookup(&address?).await
                    && !crate::read::not_found(&*error)
                {
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// Queries a call from any session of its original principal.
    pub async fn outcome(&mut self, id: Id) -> Result<Json> {
        Ok(self.outcome_labeled(id).await?.json)
    }

    /// Queries a journaled call with the labels released to this session.
    pub async fn outcome_labeled(&mut self, id: Id) -> Result<LabeledOutcome> {
        let entry = self.entry(id)?;
        let Ok((ClientMessage::Event(event), _, branch)) =
            ClientMessage::decode_scoped(&hex::decode(&entry.request)?)
        else {
            return Err(usage(
                "Only verb calls support outcome. Use replay for save, create or set-root.",
            )
            .into());
        };
        let address = parse_lenient(&entry.target, None)?;
        let result = self
            .query_labeled(&address, query_target(&event, branch)?, id)
            .await?;
        self.record(entry, result).await
    }

    pub async fn query(&mut self, address: &Address, target: Id, id: Id) -> Result<Json> {
        Ok(self.query_labeled(address, target, id).await?.json)
    }

    /// Queries a known event target with its released observation label.
    pub async fn query_labeled(
        &mut self,
        address: &Address,
        target: Id,
        id: Id,
    ) -> Result<LabeledOutcome> {
        self.check_authority(address)?;
        let request = OutcomeQuery {
            request_id: self.request_id()?,
            space_id: space(address)?,
            target,
            client_event_id: id,
        };
        let bytes = self
            .exchange(
                Key::Request(request.request_id),
                request.encode().ok_or("Invalid outcome request")?,
            )
            .await?;
        let Some(Settled {
            seq: _,
            request_id: _,
            state,
        }) = Settled::decode(&bytes)
        else {
            return Err("Expected settled".into());
        };

        let mut reply = match state {
            SettledState::Found(receipt) if receipt.event.as_deref() == Some(id.as_slice()) => {
                LabeledOutcome::from_receipt(values::receipt(&receipt, address)?, &receipt)
            }
            SettledState::Found(_) => return Err("Unexpected receipt ID".into()),
            SettledState::Admitted => LabeledOutcome {
                json: json!({"status":"admitted"}),
                ..Default::default()
            },
            SettledState::NotRecorded { trimmed_before_ms } => LabeledOutcome {
                json: json!({"status":"not-recorded","trimmed_before_ms":trimmed_before_ms}),
                ..Default::default()
            },
        };
        reply.json["client_event_id"] = json!(hex::encode(id));
        reply.json["outcome_target"] = json!(hex::encode(target));
        reply.json["address"] = json!(address.to_string());
        Ok(reply)
    }

    async fn record(&self, entry: Entry, mut outcome: LabeledOutcome) -> Result<LabeledOutcome> {
        let journal = self.journal.clone();
        tokio::task::spawn_blocking(move || {
            Self::settle(&journal, &entry, &mut outcome.json)?;
            Ok(outcome)
        })
        .await?
    }

    fn settle(journal: &Journal, entry: &Entry, result: &mut Json) -> Result<()> {
        result["client_event_id"] = json!(entry.client_event_id);
        result["address"] = json!(entry.target);
        if entry.reserved && result["status"] == "committed" {
            let address = parse_lenient(&entry.target, None)?;
            let bytes = || result["result"].as_str().ok_or("Missing reserved result");
            match entry.verb.as_str() {
                "instantiate" => {
                    result["instance"] =
                        json!(at(&address, Entity::Row(fixed(bytes()?)?), vec![])?.to_string())
                }
                "branch" => result["branch"] = json!(u64::from_le_bytes(fixed(bytes()?)?)),
                "invite" => {
                    result["invitation"] = entry.args.get("id").unwrap_or(&entry.args["1"]).clone()
                }
                _ => (),
            }
        }
        if !matches!(
            result["status"].as_str(),
            Some("busy" | "admitted" | "not-recorded")
        ) {
            let _lock = journal.lock_entry(&entry.client_event_id)?;
            let current = journal.load(fixed(&entry.client_event_id)?)?;
            if current.timestamp != entry.timestamp || current.request != entry.request {
                return Err(ClientError::Journal(
                    "Journal request changed during settlement".into(),
                )
                .into());
            }
            let name = format!("{}.receipt", entry.client_event_id);
            let previous = journal.0.join(&name);
            if previous.try_exists()? {
                let old: Json = serde_json::from_reader(File::open(previous)?)?;
                if old["status"] != "rejected" {
                    return Ok(());
                }
            }
            journal.publish(&name, result, true)?;
        }
        Ok(())
    }

    async fn transmit(
        &mut self,
        entry: Entry,
        mut bytes: Vec<u8>,
        replay: bool,
    ) -> Result<LabeledOutcome> {
        let address = parse_lenient(&entry.target, None)?;
        let id = fixed::<32>(&entry.client_event_id)?;
        let space_id = space(&address)?;
        let (event, designation) = match ClientMessage::decode_scoped(&bytes) {
            Ok((ClientMessage::Event(m), _, branch))
                if m.client_event_id == id
                    && m.space == space_id
                    && matches!(address.entity(), Some(Entity::Row(row)) if m.instance == *row)
                    && branch == entry.branch =>
            {
                (Some(m), false)
            }
            Ok((
                ClientMessage::DesignateRoot {
                    client_event_id,
                    space,
                    instance: Some(instance),
                },
                _,
                None,
            )) if client_event_id == id
                && space == space_id
                && entry.branch.is_none()
                && matches!(address.entity(), Some(Entity::Row(row)) if instance == *row) =>
            {
                (None, true)
            }
            _ => (None, false),
        };
        let mut needs_edits = false;
        let create = Create::decode(&bytes);
        let is_create = create.is_some();
        // The journal preserves the proof and payload. Correlation IDs belong
        // to the current lease, including on replay of an older journal.
        let key = if event.is_some() || designation {
            Key::Event(id)
        } else if let Some(mut create) = create {
            if create.genesis.space_id != space_id
                || create.genesis.first_owner != self.principal.digest()
            {
                return Err("Invalid journal genesis".into());
            }
            if replay {
                create.request_id = self.request_id()?;
                bytes = create.encode().ok_or("Invalid genesis")?;
            }
            Key::Request(create.request_id)
        } else {
            let Some((mut request, options)) = SourceMessage::decode_with(&bytes) else {
                return Err("Invalid journal request".into());
            };
            let SourceMessage::SavePattern {
                space, request_id, ..
            } = &mut request
            else {
                return Err("Invalid journal request".into());
            };
            needs_edits = !options.edits.is_empty();
            if needs_edits && !self.lock_edits {
                return Err("Server does not offer lock-edits".into());
            }
            if options.client_event_id.as_deref() != Some(&id)
                || *space != space_id
                || options.branch != entry.branch
                || options.check
            {
                return Err("Invalid journal save".into());
            }
            if replay {
                *request_id = self.request_id()?;
            }
            let key = Key::Request(*request_id);
            if replay {
                bytes = request
                    .encode_with(&options)
                    .ok_or("Invalid journal save")?;
            }
            key
        };
        let reply = match self.exchange(key, bytes.clone()).await {
            Ok(reply) => reply,
            Err(e)
                if e.is::<std::io::Error>()
                    || e.is::<tokio_tungstenite::tungstenite::Error>()
                    || e.is::<tokio::time::error::Elapsed>()
                    || e.downcast_ref::<ClientError>()
                        .is_some_and(ClientError::is_unreachable) =>
            {
                let mut next = self.reopened().await?;
                if (needs_edits && !next.lock_edits)
                    || next.deployment != self.deployment
                    || next.principal != self.principal
                    || now().saturating_sub(entry.timestamp) >= next.retry_window_ms
                {
                    return Err(e);
                }
                next.resolve_instances(&entry).await?;
                let reply = next.exchange(key, bytes).await?;
                *self = next;
                reply
            }
            Err(e) => return Err(e),
        };
        let result = if event.is_some() || designation {
            let (frame, _) = FrameMessage::decode_batch(&reply)?;

            let item = frame
                .replies
                .iter()
                .find(|m| m.client_event_id == id)
                .ok_or("Missing event reply")?;
            let mut result = values::outcome(&item.kind, &address)?;
            if let Some(event) = event {
                result["outcome_target"] = json!(hex::encode(query_target(&event, entry.branch)?));
            } else if result["status"] == "rejected" {
                result["message"] = json!(
                    "An owner must select an existing instance of the root lineage specified at creation."
                );
            }
            match &item.kind {
                Outcome::Receipt(receipt) => LabeledOutcome::from_receipt(result, receipt),
                _ => LabeledOutcome {
                    json: result,
                    ..Default::default()
                },
            }
        } else {
            let json = if is_create {
                self.created(&reply, &address)?
            } else {
                self.saved(&reply, id, false, &address)?
            };
            LabeledOutcome {
                json,
                ..Default::default()
            }
        };
        if matches!(
            result.json["status"].as_str(),
            Some("plan-changed" | "refused" | "undisclosed")
        ) || entry.verb == "save"
        {
            self.clear_cache();
        }
        self.record(entry, result).await
    }
}
