//! The offline queue accepts only explicitly prepared, ordinary exported
//! verbs. Each request uses the journal's normal encoding and replay rules.

use super::*;
use crate::{Replica, read::Target};
use commonfabric_core_identity::sha256;
use commonfabric_core_protocol::describe::{Callable, Type};
use commonfabric_core_store::replica::{Call, Database, Output};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Serialize, Deserialize)]
struct Prepared {
    address: String,
    target: String,
    plan: Id,
    verb: u32,
    expires: u64,
}

#[derive(Serialize, Deserialize)]
struct Waiting {
    prepared: Prepared,
    args: Json,
}

#[derive(Serialize, Deserialize)]
struct Report {
    status: String,
    address: String,
    target: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dependency: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generation: Option<u64>,
}

impl Report {
    fn from_call(call: &Call) -> Result<Self> {
        let mut next = u64::MAX;
        Self::pending(call, now(), &mut next)
    }

    fn pending(call: &Call, time: u64, next: &mut u64) -> Result<Self> {
        if call.uncertain {
            let entry = Entry::decode(&call.bytes).map_err(|_| "Malformed queued call")?;
            let (ClientMessage::Event(event), _, None) =
                ClientMessage::decode_scoped(&entry.request)?
            else {
                return Err("Expected a queued export".into());
            };
            return Ok(Self {
                status: "uncertain".into(),
                address: entry.target,
                target: Some(query_target(&event, None)?),
                dependency: None,
                generation: None,
            });
        }
        let waiting: Waiting = serde_json::from_slice(&call.bytes)?;
        let status = if time < call.created {
            *next = (*next).min(call.created);
            "expired"
        } else if time >= waiting.prepared.expires {
            "expired"
        } else {
            *next = (*next).min(waiting.prepared.expires);
            "waiting"
        };
        Ok(Self {
            status: status.into(),
            address: waiting.prepared.address,
            target: None,
            dependency: None,
            generation: None,
        })
    }

    // A local failure remains useful after a restore. A remembered
    // success cannot stand in for a receipt that the server has lost.
    fn without_receipt(&self) -> LabeledOutcome {
        if committed(&self.status) {
            return outcome("unknowable");
        }
        let mut result = outcome(&self.status);
        if let Some(id) = self.dependency {
            result.json["dependency"] = json!(hex::encode(id));
        }
        result
    }

    fn summary(&self, event: Id) -> Json {
        let mut summary =
            json!({"event":hex::encode(event),"status":self.status,"address":self.address});
        if let Some(id) = self.dependency {
            summary["dependency"] = json!(hex::encode(id));
        }
        summary
    }
}

fn committed(status: &str) -> bool {
    // A withheld result still acknowledges the commit. Undisclosed
    // disposition does not establish whether the operation succeeded.
    matches!(status, "committed" | "withheld")
}

// Each prerequisite precedes its dependents. Keep the identifiers even
// after a commit, since a later lease can see a restored deployment.
fn settle(db: &mut Database, call: &Call, reply: &Json, expires: u64, dismiss: bool) -> Result<()> {
    let mut report = Report::from_call(call)?;
    let status = reply["status"].as_str().ok_or("Missing outcome status")?;
    report.status = status.into();
    report.generation = reply["generation"].as_u64();
    if let Some(id) = reply["dependency"].as_str() {
        report.dependency = Some(hex::decode(id)?.as_slice().try_into()?);
    }
    let success = committed(status);
    let summary = if dismiss {
        None
    } else {
        Some((!success, serde_json::to_vec(&report)?))
    };
    let mut affected = BTreeSet::from([call.event]);
    db.settle(call, expires, summary, |child| {
        if success || !child.after.iter().any(|id| affected.contains(id)) {
            return Ok(None);
        }
        affected.insert(child.event);
        let mut failure = Report::from_call(child)?;
        failure.status = format!(
            "dependency-{}",
            status.strip_prefix("dependency-").unwrap_or(status)
        );
        failure.dependency = Some(call.event);
        Ok(Some(serde_json::to_vec(&failure)?))
    })
}

fn confirmed(report: &Report, result: &Json) -> bool {
    committed(&report.status)
        && result["status"].as_str().is_some_and(committed)
        && report.generation.is_some()
        && result["generation"].as_u64() == report.generation
}

fn busy(error: &(dyn std::error::Error + 'static)) -> Option<LabeledOutcome> {
    let after = crate::retry::busy_after(error)?;
    let mut result = outcome("busy");
    result.json["retry_after_ms"] = after.into();
    Some(result)
}

// A busy resolver has no opinion about the queued verb. Preserve its
// retry interval and leave this item unsent, together with its dependents.
fn revalidation_error(error: Box<dyn std::error::Error + Send + Sync>) -> Result<LabeledOutcome> {
    if let Some(crate::Failure(reply)) = error.downcast_ref() {
        match reply["status"].as_str() {
            Some("busy") => return Err(error),
            Some("plan-changed") => return Ok(outcome("plan-changed")),
            _ => {}
        }
    }
    let error = ClientError::classify(error);
    if error.is_refused() || error.is_not_found() {
        return Ok(outcome("refused"));
    }
    Err(error.into())
}

fn retry_delay(result: &Json, attempt: u32) -> Option<Duration> {
    if attempt >= 3 || !matches!(result["status"].as_str(), Some("busy" | "admitted")) {
        return None;
    }
    let delay = result["retry_after_ms"]
        .as_u64()
        .unwrap_or(0)
        .max(250 << attempt);
    // Leave longer waits for a later drain. Never shorten the server's delay.
    (delay <= 5000).then_some(Duration::from_millis(delay))
}

fn permission(address: &Address) -> Id {
    sha256(format!("offline-verb-v1/{address}").as_bytes())
}

fn allowed(t: &Target) -> bool {
    fn scalar(ty: &Type) -> bool {
        match ty {
            Type::Scalar(_) => true,
            Type::Optional(inner) => scalar(inner),
            _ => false,
        }
    }
    !t.export.needs_person
        && t.export.callable == Some(Callable::Meets)
        && t.description.lineage.0 != *b"commonfabric-space-instance-v001"
        && t.description
            .existence
            .as_ref()
            .is_some_and(|v| v.label == Label::default())
        && matches!(&t.export.event, Some(Type::Record(fields)) if fields.iter().all(|f| scalar(&f.ty)))
}

/// A local reader of pending calls and undismissed failures. Each
/// observation is a complete list. Successful receipts remain separate.
pub struct QueueWatch {
    replica: Replica,
    version: Option<i64>,
    checked: u64,
    deadline: u64,
    previous: Option<Vec<Json>>,
}

impl QueueWatch {
    /// Check on a blocking worker at the host's notice interval. A clock
    /// rollback or a deadline can change status without a SQLite write.
    pub fn poll(&mut self) -> Result<Option<Vec<Json>>> {
        self.poll_with(now)
    }

    fn poll_with(&mut self, mut clock: impl FnMut() -> u64) -> Result<Option<Vec<Json>>> {
        if self.replica.locally_retired() {
            return Err("Replica retired".into());
        }
        // Read the counter first. If settlement races the read transaction,
        // its commit will cause another lookup on the next poll.
        let version = self.replica.login_revision()?.ok_or("Login ended")?;
        let time = clock();
        if self.version == Some(version) && time >= self.checked && time < self.deadline {
            return Ok(None);
        }
        let (calls, deadline, time) = self.replica.queue_snapshot(clock)?;
        self.checked = time;
        self.deadline = deadline;
        self.version = Some(version);
        if self.previous.as_ref() == Some(&calls) {
            return Ok(None);
        }
        self.previous = Some(calls.clone());
        Ok(Some(calls))
    }
}

impl Replica {
    /// Syncs a waiting call before reporting it. The host reserves a fresh
    /// identifier and records this only on an explicit offline action.
    pub fn enqueue_call(&self, address: &Address, args: &Json, id: Id) -> Result<Json> {
        self.enqueue_call_after(address, args, id, &[])
    }

    /// The trusted host can name earlier calls on this reader and space.
    /// Only prerequisites already present at insertion can become edges.
    pub fn enqueue_call_after(
        &self,
        address: &Address,
        args: &Json,
        id: Id,
        after: &[Id],
    ) -> Result<Json> {
        if after.len() > 32
            || after.contains(&id)
            || after.iter().collect::<BTreeSet<_>>().len() != after.len()
        {
            return Err(usage("Expected distinct earlier calls").into());
        }
        let mut db = self.database()?;
        let time = now();
        let (bytes, expires) = db
            .load(permission(address), time)?
            .ok_or("Verb not prepared for offline use")?;
        let prepared: Prepared = serde_json::from_slice(&bytes)?;
        if prepared.address != address.to_string()
            || prepared.expires != expires
            || args
                .as_object()
                .is_none_or(|fields| fields.values().any(|v| v.is_object() || v.is_array()))
        {
            return Err(usage("Expected a prepared verb and scalar arguments").into());
        }
        let owner = space(address)?;
        db.enqueue_checked(id, time, after, |queue| {
            if now() >= prepared.expires {
                return Err(usage("Offline permission expired").into());
            }
            let mut pending = Vec::new();
            for call in queue.pending {
                if !after.contains(&call.event) {
                    continue;
                }
                let report = Report::from_call(&call)?;
                if report.status == "expired" {
                    return Err(usage("An offline dependency expired").into());
                }
                if space(&parse_lenient(&report.address, None)?)? != owner {
                    return Err(usage("Expected a dependency in the same space").into());
                }
                pending.push(call.event);
            }
            if pending.len() + queue.reports.len() != after.len() {
                return Err(usage("Unknown offline dependency").into());
            }
            for (_, bytes) in queue.reports {
                let report: Report = serde_json::from_slice(&bytes)?;
                if !committed(&report.status)
                    || space(&parse_lenient(&report.address, None)?)? != owner
                {
                    return Err(usage("Expected a confirmed offline dependency").into());
                }
            }
            let bytes = serde_json::to_vec(&Waiting {
                prepared,
                args: args.clone(),
            })?;
            if bytes.len() > 65536 {
                return Err(usage("Offline call is too large").into());
            }
            Ok(bytes)
        })?;
        Ok(json!({"status":"waiting","event":hex::encode(id)}))
    }

    /// Show pending calls and undismissed failures without releasing
    /// arguments, results or refusal details.
    pub fn queued_calls(&self) -> Result<Vec<Json>> {
        self.queue_snapshot(now).map(|(items, _, _)| items)
    }

    pub fn watch_calls(&self) -> QueueWatch {
        QueueWatch {
            replica: self.clone(),
            version: None,
            checked: 0,
            deadline: 0,
            previous: None,
        }
    }

    fn queue_snapshot(&self, mut clock: impl FnMut() -> u64) -> Result<(Vec<Json>, u64, u64)> {
        let queue = self.database()?.queue(None, clock())?;
        // A concurrent enqueue may have committed while we waited for the snapshot.
        let time = clock();
        let mut deadline = u64::MAX;
        let mut items = Vec::new();
        for call in queue.pending {
            items.push(Report::pending(&call, time, &mut deadline)?.summary(call.event));
        }
        for (event, bytes) in queue.reports {
            items.push(serde_json::from_slice::<Report>(&bytes)?.summary(event));
        }
        if self.locally_retired() {
            return Err("Replica retired".into());
        }
        Ok((items, deadline, time))
    }

    /// A dismissal acknowledges only a terminal failure.
    pub fn dismiss_call(&self, event: Id) -> Result<()> {
        let mut db = self.database()?;
        if let Some(call) = db.calls()?.into_iter().find(|c| c.event == event)
            && Report::from_call(&call)?.status == "expired"
        {
            return settle(&mut db, &call, &json!({"status":"expired"}), now(), true);
        }
        db.dismiss(event)
    }

    fn sender(&self) -> Result<Option<File>> {
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.root.join("sender.lock"))?;
        match try_lock_request(&file) {
            Ok(()) => Ok(Some(file)),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }
}

fn outcome(status: &str) -> LabeledOutcome {
    LabeledOutcome {
        json: json!({"status":status}),
        ..Default::default()
    }
}

impl Client {
    /// Pins an ordinary verb after a live description. Permission expires
    /// with the deployment's retention grant or the reader's authority.
    pub async fn prepare_offline_call(&mut self, address: &Address) -> Result<()> {
        let (replica, lifetime) = self
            .output_replica()
            .ok_or("Attach an authorized replica")?;
        let hold = permission(address);
        let checkpoint = {
            let mut db = replica.database()?;
            db.remove(hold, None)?;
            db.checkpoint()?
        };
        self.clear_cache();
        let t = self.target(address, true).await?;
        if !allowed(&t) {
            return Err(
                usage("Only public ordinary verbs with scalar arguments can be queued").into(),
            );
        }
        let created = now();
        let expires = replica.until.min(created.saturating_add(lifetime));
        let bytes = serde_json::to_vec(&Prepared {
            address: address.to_string(),
            target: t.address.to_string(),
            plan: t.description.plan_hash.0,
            verb: t.export.id,
            expires,
        })?;
        let space = space(address)?;
        let generation = self
            .generations
            .lock()
            .unwrap()
            .get(&space)
            .copied()
            .unwrap_or_default();
        let mut db = replica.database()?;
        db.install_after(
            Output {
                hold,
                space,
                generation,
                position: 0,
                user_position: None,
                confirmed: created,
                expires,
                bytes,
            },
            false,
            checkpoint,
        )?;
        if db.load(hold, created)?.is_none() {
            return Err("Offline permission unavailable".into());
        }
        Ok(())
    }

    /// A terminal receipt is always queried under the current reader's
    /// authority. Only its routing digest was retained, never the release.
    pub async fn queued_outcome(&mut self, id: Id) -> Result<Option<LabeledOutcome>> {
        let Some((replica, _)) = self.output_replica() else {
            return Ok(None);
        };
        let report = {
            let mut queue = replica.database()?.queue(Some(id), now())?;
            if let Some(call) = queue.pending.into_iter().find(|c| c.event == id) {
                let pending = Report::from_call(&call)?;
                return Ok(Some(outcome(&pending.status)));
            }
            let Some((_, bytes)) = queue.reports.pop() else {
                return Ok(None);
            };
            serde_json::from_slice::<Report>(&bytes)?
        };
        let Some(target) = report.target else {
            return Ok(Some(report.without_receipt()));
        };
        let address = parse_lenient(&report.address, None)?;
        let result = self.query_labeled(&address, target, id).await?;
        if replica.is_invalid() {
            return Err("Replica retired".into());
        }
        if result.json["status"] == "not-recorded" {
            return Ok(Some(report.without_receipt()));
        }
        Ok(Some(result))
    }

    /// One sender owns the oldest action until settlement or cancellation.
    /// A crash releases the lock. An uncertain action always probes first.
    pub async fn send_queued(&mut self) -> Result<Option<LabeledOutcome>> {
        self.send_head(false).await
    }

    /// Keep ownership of the head for up to three short retries. Each
    /// attempt checks the original identifier for a receipt before replay.
    pub async fn send_queued_with_retry(&mut self) -> Result<Option<LabeledOutcome>> {
        self.send_head(true).await
    }

    async fn send_head(&mut self, retry: bool) -> Result<Option<LabeledOutcome>> {
        let (replica, _) = self
            .output_replica()
            .ok_or("Attach an authorized replica")?;
        // The other sender may exit between an enqueue and the last
        // drain. Wait for ownership while this lease is still active.
        let _sender = loop {
            if let Some(file) = replica.sender()? {
                break file;
            }
            if self.output_replica().is_none() || replica.is_invalid() {
                return Err("Replica retired".into());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        let Some(mut call) = replica.database()?.calls()?.into_iter().next() else {
            return Ok(None);
        };
        let mut lease = self.clone();
        lease.auto_reconnect = false;
        // This sender records its own retry deadline across restarts.
        lease.set_busy_retry(None);
        let mut attempt = 0;
        let mut result = loop {
            let remaining = call.retry_at.saturating_sub(now());
            let result = if remaining > 0 {
                let mut paused = outcome("busy");
                paused.json["retry_after_ms"] = remaining.into();
                paused
            } else {
                let delivered = tokio::select! {
                    biased;
                    _ = replica.invalidated() => return Err("Replica retired".into()),
                    result = lease.deliver_call(&replica,&call) => result,
                };
                let result = match delivered {
                    Ok(value) => value,
                    Err(error) => busy(&*error).ok_or(error)?,
                };
                if matches!(result.json["status"].as_str(), Some("busy" | "admitted")) {
                    let delay = result.json["retry_after_ms"]
                        .as_u64()
                        .unwrap_or(0)
                        .max(250 << attempt);
                    let mut db = replica.database()?;
                    call = db
                        .calls()?
                        .into_iter()
                        .next()
                        .filter(|c| c == &call || c.event == call.event && c.uncertain)
                        .ok_or("Queued call changed")?;
                    let deadline = now().saturating_add(delay);
                    db.defer(&call, deadline)?;
                    call.retry_at = deadline;
                }
                result
            };
            let Some(delay) = retry_delay(&result.json, attempt).filter(|_| retry) else {
                break result;
            };
            tokio::select! {
                biased;
                _ = replica.invalidated() => return Err("Replica retired".into()),
                _ = tokio::time::sleep(delay) => (),
            }
            if !lease.is_connected() {
                break result;
            }
            attempt += 1;
            call = replica
                .database()?
                .calls()?
                .into_iter()
                .next()
                .filter(|c| c == &call || c.event == call.event && c.uncertain)
                .ok_or("Queued call changed")?;
        };
        result.json["event"] = json!(hex::encode(call.event));
        if !matches!(
            result.json["status"].as_str(),
            Some("busy" | "admitted" | "not-recorded")
        ) {
            // Sending replaced the waiting payload with its exact journal
            // entry. Retain the routing digest so a later host can ask for
            // a labeled outcome without persisting the arguments.
            let mut db = replica.database()?;
            let current = db
                .calls()?
                .into_iter()
                .next()
                .ok_or("Missing queued call")?;
            if current.event != call.event || !current.uncertain && current != call {
                return Err("Queued call changed".into());
            }
            settle(
                &mut db,
                &current,
                &result.json,
                now().saturating_add(self.retry_window_ms),
                false,
            )?;
        }
        Ok(Some(result))
    }

    // Restore takes the directory writer.lock exclusively. Probing and
    // sending on this one lease with reconnect disabled therefore share a
    // generation. A multi-writer server must check these edges at admission.
    async fn blocked_dependency(
        &mut self,
        replica: &Replica,
        call: &Call,
        owner: Id,
    ) -> Result<Option<LabeledOutcome>> {
        for &id in &call.after {
            let failed = || {
                let mut failure = outcome("dependency-unconfirmed");
                failure.json["dependency"] = hex::encode(id).into();
                Some(failure)
            };
            let Some((_, bytes)) = replica.database()?.queue(Some(id), now())?.reports.pop() else {
                return Ok(failed());
            };
            let report: Report = serde_json::from_slice(&bytes)?;
            let address = parse_lenient(&report.address, None)?;
            let Some(target) = report.target.filter(|_| committed(&report.status)) else {
                return Ok(failed());
            };
            if space(&address)? != owner {
                return Ok(failed());
            }
            let receipt = match self.query_labeled(&address, target, id).await {
                Ok(value) => value,
                Err(error) if busy(&*error).is_some() => return Err(error),
                Err(error) => {
                    let error = ClientError::classify(error);
                    if error.is_refused() || error.is_not_found() {
                        return Ok(failed());
                    }
                    return Err(error.into());
                }
            };
            if !confirmed(&report, &receipt.json) {
                return Ok(failed());
            }
        }
        Ok(None)
    }

    async fn deliver_call(&mut self, replica: &Replica, call: &Call) -> Result<LabeledOutcome> {
        let event_id = call.event;
        if call.uncertain {
            let entry = Entry::decode(&call.bytes).map_err(|_| "Malformed queued call")?;
            let (ClientMessage::Event(event), _, None) =
                ClientMessage::decode_scoped(&entry.request)?
            else {
                return Err("Expected a queued export".into());
            };
            if entry.client_event_id != event_id
                || event.client_event_id != event_id
                || entry.reserved
                || entry.branch.is_some()
                || event.evidence.is_some()
                || entry.deployment != self.deployment.as_str()
                || entry.principal != self.principal.as_str()
            {
                return Err("Queued call does not belong to this session".into());
            }
            let address = parse_lenient(&entry.target, None)?;
            self.check_authority(&address)?;
            if let Some(result) = self.recover_call(&entry).await? {
                return Ok(result);
            }
            if now() < entry.timestamp
                || now().saturating_sub(entry.timestamp) >= self.retry_window_ms
            {
                return Ok(outcome("unknowable"));
            }
            self.clear_cache();
            let t = match self.target(&address, true).await {
                Ok(target) => target,
                Err(error) => return revalidation_error(error),
            };
            if t.address != address
                || !allowed(&t)
                || event.plan != Some(t.description.plan_hash.0)
                || event.handler != t.export.id
            {
                return Ok(outcome("plan-changed"));
            }
            if let Some(blocked) = self
                .blocked_dependency(replica, call, space(&address)?)
                .await?
            {
                return Ok(blocked);
            }
            // Rechecking several receipts may itself cross the retry cutoff.
            let time = now();
            if time < entry.timestamp || time - entry.timestamp >= self.retry_window_ms {
                return Ok(outcome("unknowable"));
            }
            replica.database()?.calls()?;
            return self.transmit_entry(&entry, true).await;
        }

        let Waiting { prepared, args } = serde_json::from_slice(&call.bytes)?;
        let address = parse_lenient(&prepared.address, None)?;
        if self.journaled(event_id)?.is_some() {
            return Ok(outcome("refused"));
        }
        if now() < call.created || now() >= prepared.expires {
            return Ok(outcome("expired"));
        }
        self.clear_cache();
        let t = match self.target(&address, true).await {
            Ok(target) => target,
            Err(error) => return revalidation_error(error),
        };
        if t.address.to_string() != prepared.target
            || t.description.plan_hash.0 != prepared.plan
            || t.export.id != prepared.verb
        {
            return Ok(outcome("plan-changed"));
        }
        if !allowed(&t) {
            return Ok(outcome("refused"));
        }
        let Ok((event, instances)) = values::event(
            self,
            &t.address,
            t.instance,
            t.description.plan_hash,
            &t.export,
            event_id,
            &args,
        )
        .await
        else {
            return Ok(outcome("refused"));
        };
        if let Some(blocked) = self
            .blocked_dependency(replica, call, space(&address)?)
            .await?
        {
            return Ok(blocked);
        }
        if !instances.is_empty() || now() >= prepared.expires {
            return Ok(outcome("expired"));
        }
        let entry = Entry {
            sent_generation: self
                .generations
                .lock()
                .unwrap()
                .get(&space(&address)?)
                .copied(),
            client_event_id: event_id,
            deployment: self.deployment.to_string(),
            principal: self.principal.to_string(),
            timestamp: event.created_at_ms as u64,
            target: prepared.target,
            verb: t.export.name,
            reserved: false,
            args,
            instances,
            branch: None,
            request: ClientMessage::Event(event).encode()?,
        };
        let mut bytes = Vec::new();
        entry.write(&mut bytes)?;
        if let Err(error) = replica.database()?.sending(call, bytes) {
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::StorageFull)
            {
                return Ok(outcome("queue-full"));
            }
            return Err(error);
        }
        self.transmit_entry(&entry, false).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_identity::SigningKey;

    fn open_queue(dir: &tempfile::TempDir) -> Result<Replica> {
        let credentials = crate::Credentials {
            signer: SigningKey::from_seed(&[4; 32]),
            deployment: Some(SigningKey::from_seed(&[5; 32]).did().clone()),
            chain: vec![],
            scope: None,
        };
        Replica::open(dir.path(), &credentials, None, [6; 32], 65536)
    }

    fn prepare(r: &Replica, seed: u8) -> Result<Address> {
        let address = parse_lenient(
            &format!(
                "cf://localhost/{}/~root/add",
                SigningKey::from_seed(&[seed; 32]).did()
            ),
            None,
        )?;
        let confirmed = now();
        let expires = confirmed + 60000;
        r.database()?.write(Output {
            hold: permission(&address),
            space: space(&address)?,
            generation: 1,
            position: 0,
            user_position: None,
            confirmed,
            expires,
            bytes: serde_json::to_vec(&Prepared {
                address: address.to_string(),
                target: address.to_string(),
                plan: [1; 32],
                verb: 1,
                expires,
            })?,
        })?;
        Ok(address)
    }

    #[test]
    fn independent_queue_watchers_see_peer_changes_and_deadlines_without_receipts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let reader = open_queue(&dir)?;
        let writer = open_queue(&dir)?;
        let other = tempfile::tempdir()?;
        let mut unrelated = open_queue(&other)?.watch_calls();
        let mut first = reader.watch_calls();
        let mut second = reader.watch_calls();
        for watch in [&mut first, &mut second, &mut unrelated] {
            assert_eq!(watch.poll()?, Some(vec![]));
        }
        let address = prepare(&writer, 9)?;
        assert!(first.poll()?.is_none());
        let event = [1; 32];
        writer.enqueue_call(&address, &json!({"title":"local draft"}), event)?;
        let expected =
            json!({"status":"waiting","event":hex::encode(event),"address":address.to_string()});
        let mut times = [0, 0, now()].into_iter();
        assert_eq!(
            first.poll_with(|| times.next().unwrap())?,
            Some(vec![expected.clone()])
        );
        assert!(reader.login_present()?);
        assert_eq!(second.poll()?, Some(vec![expected.clone()]));
        assert!(first.poll()?.is_none());
        assert!(unrelated.poll()?.is_none());

        let deadline = first.deadline;
        assert_ne!(deadline, u64::MAX);
        assert!(first.poll_with(|| deadline - 1)?.is_none());
        assert_eq!(
            first.poll_with(|| deadline)?.unwrap()[0]["status"],
            "expired"
        );
        assert_eq!(first.poll()?, Some(vec![expected]));

        let dependent = [2; 32];
        writer.enqueue_call_after(&address, &json!({}), dependent, &[event])?;
        let mut db = writer.database()?;
        let call = db.calls()?.remove(0);
        settle(
            &mut db,
            &call,
            &json!({"status":"refused","detail":"private reason"}),
            deadline,
            false,
        )?;
        drop(db);
        let failures = first.poll()?.unwrap();
        assert_eq!(failures.len(), 2);
        assert_eq!(
            failures[0],
            json!({"status":"refused","address":address.to_string(),"event":hex::encode(event)})
        );
        assert_eq!(
            failures[1],
            json!({"status":"dependency-refused","address":address.to_string(),
            "event":hex::encode(dependent),"dependency":hex::encode(event)})
        );
        writer.dismiss_call(event)?;
        writer.dismiss_call(dependent)?;
        assert_eq!(first.poll()?, Some(vec![]));
        assert_eq!(second.poll()?, Some(vec![]));
        writer.withdraw()?;
        assert!(reader.login_present()?);
        assert!(first.poll().is_err());
        Ok(())
    }

    #[test]
    fn a_restored_or_missing_commit_cannot_authorize_a_dependent() {
        let report = Report {
            address: "verb".into(),
            target: Some([1; 32]),
            status: "committed".into(),
            generation: Some(2),
            dependency: None,
        };
        assert_eq!(report.without_receipt().json["status"], "unknowable");
        for status in ["committed", "withheld"] {
            assert!(confirmed(
                &report,
                &json!({"status":status, "generation":2})
            ));
            assert!(!confirmed(
                &report,
                &json!({"status":status, "generation":3})
            ));
            assert!(!confirmed(&report, &json!({"status":status})));
        }
        for status in [
            "undisclosed",
            "not-recorded",
            "unknowable",
            "admitted",
            "refused",
        ] {
            assert!(!confirmed(
                &report,
                &json!({"status":status,"generation":2})
            ));
        }
    }

    #[test]
    fn a_replacement_sender_cannot_skip_a_dependency_or_shorten_the_retry_delay() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let r = open_queue(&dir)?;
        let address = prepare(&r, 9)?;
        let (parent, child) = ([1; 32], [2; 32]);
        r.enqueue_call(&address, &json!({}), parent)?;
        r.enqueue_call_after(&address, &json!({}), child, &[parent])?;
        let limit = now() + 60000;
        let mut db = r.database()?;
        let current = db.calls()?.remove(0);
        settle(
            &mut db,
            &current,
            &json!({"status":"committed","generation":1}),
            limit,
            false,
        )?;
        let waiting = db.calls()?.remove(0);
        db.sending(&waiting, b"exact request".to_vec())?;
        let sent = db.calls()?.remove(0);
        db.defer(&sent, limit)?;
        assert!(db.defer(&sent, 1).is_err());
        drop(db);
        drop(r);
        let r = open_queue(&dir)?;
        let mut db = r.database()?;
        let recovered = db.calls()?.remove(0);
        assert_eq!(recovered.event, child);
        assert_eq!(recovered.after, [parent]);
        assert!(recovered.uncertain);
        assert_eq!(recovered.bytes, b"exact request");
        db.defer(&recovered, 1)?;
        assert_eq!(db.calls()?[0].retry_at, limit);
        Ok(())
    }

    #[test]
    fn retry_pacing_never_shortens_a_server_delay_or_retries_a_terminal_outcome() {
        let busy = json!({"status":"busy","retry_after_ms":1200});
        let retry = super::busy(&crate::Failure(busy.clone())).unwrap();
        assert_eq!(retry.json, busy);
        let typed = ClientError::Busy {
            message: "Moving".into(),
            retry_after_ms: Some(1200),
        };
        assert_eq!(super::busy(&typed).unwrap().json, busy);
        assert_eq!(retry_delay(&busy, 0), Some(Duration::from_millis(1200)));
        assert_eq!(retry_delay(&busy, 3), None);
        assert_eq!(
            retry_delay(&json!({"status":"busy","retry_after_ms":5001}), 0),
            None
        );
        assert_eq!(
            retry_delay(&json!({"status":"admitted"}), 2),
            Some(Duration::from_secs(1))
        );
        for status in ["committed", "withheld", "unknowable", "refused"] {
            assert_eq!(retry_delay(&json!({"status":status}), 0), None);
        }
    }

    #[test]
    fn failed_dependencies_are_rolled_back_in_order_before_takeover() -> Result<()> {
        for status in [
            "refused",
            "unknowable",
            "plan-changed",
            "fault",
            "undisclosed",
        ] {
            let dir = tempfile::tempdir()?;
            let r = open_queue(&dir)?;
            let address = prepare(&r, 9)?;
            let args = json!({"text":"undelivered"});
            let [root, left, independent, right, leaf] = [1, 2, 3, 4, 5].map(|n| [n; 32]);
            r.enqueue_call(&address, &args, root)?;
            r.enqueue_call_after(&address, &args, left, &[root])?;
            r.enqueue_call(&address, &args, independent)?;
            r.enqueue_call_after(&address, &args, right, &[root, independent])?;
            r.enqueue_call_after(&address, &args, leaf, &[left, right])?;
            let first = r.sender()?.unwrap();
            let next = open_queue(&dir)?;
            assert!(next.sender()?.is_none());
            let head = r.database()?.calls()?.remove(0);
            settle(
                &mut *r.database()?,
                &head,
                &json!({"status":status}),
                now() + 60000,
                false,
            )?;
            drop(first);
            drop(r);
            let _sender = next.sender()?.unwrap();
            let calls = next.database()?.calls()?;
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].event, independent);
            assert!(!calls[0].uncertain);
            let notices = next.queued_calls()?;
            assert_eq!(notices.len(), 5);
            assert_eq!(notices[0]["status"], "waiting");
            assert_eq!(notices[1]["status"], status);
            for (notice, id) in notices[2..].iter().zip([left, right, leaf]) {
                assert_eq!(notice["event"], hex::encode(id));
                assert_eq!(notice["status"], format!("dependency-{status}"));
                assert_eq!(notice["dependency"], hex::encode(root));
                assert!(!notice.to_string().contains("undelivered"));
            }
            assert!(
                next.enqueue_call_after(&address, &args, [7; 32], &[root])
                    .is_err()
            );
            next.dismiss_call(root)?;
            assert_eq!(open_queue(&dir)?.queued_calls()?.len(), 4);
        }
        Ok(())
    }

    #[test]
    fn every_predecessor_must_commit_before_a_waiting_call_is_ready() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let r = open_queue(&dir)?;
        let address = prepare(&r, 9)?;
        let other = prepare(&r, 8)?;
        let [a, b, c, d] = [1, 2, 3, 4].map(|n| [n; 32]);
        let args = json!({});
        r.enqueue_call(&address, &args, a)?;
        assert!(r.enqueue_call_after(&other, &args, b, &[a]).is_err());
        for invalid in [vec![b], vec![d], vec![a, a]] {
            assert!(r.enqueue_call_after(&address, &args, b, &invalid).is_err());
        }
        r.enqueue_call(&address, &args, b)?;
        r.enqueue_call_after(&address, &args, c, &[a, b])?;
        let mut db = r.database()?;
        let head = db.calls()?.remove(0);
        // A failure while reconciling cannot commit just the parent.
        assert!(
            db.settle(&head, now() + 60000, Some((false, vec![])), |_| Err(
                "interrupted".into()
            ))
            .is_err()
        );
        assert_eq!(db.calls()?.len(), 3);
        settle(
            &mut db,
            &head,
            &json!({"status":"committed","generation":1}),
            now() + 60000,
            false,
        )?;
        let calls = db.calls()?;
        assert_eq!(calls[0].event, b);
        assert_eq!(calls[1].after, vec![a, b]);
        drop(db);
        drop(r);
        let r = open_queue(&dir)?;
        let head = r.database()?.calls()?.remove(0);
        settle(
            &mut *r.database()?,
            &head,
            &json!({"status":"withheld","generation":1}),
            now() + 60000,
            false,
        )?;
        r.enqueue_call_after(&address, &args, d, &[a, b])?;
        let calls = r.database()?.calls()?;
        assert_eq!(calls.iter().map(|c| c.event).collect::<Vec<_>>(), [c, d]);
        for call in calls {
            assert_eq!(call.after, vec![a, b]);
        }
        Ok(())
    }

    #[test]
    fn dismissing_an_expired_call_preserves_failures_for_its_dependents() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let r = open_queue(&dir)?;
        let address = prepare(&r, 9)?;
        let mut request = Waiting {
            args: json!({}),
            prepared: Prepared {
                address: address.to_string(),
                target: address.to_string(),
                plan: [1; 32],
                verb: 1,
                expires: now(),
            },
        };
        let parent = [1; 32];
        r.database()?
            .enqueue(parent, now(), serde_json::to_vec(&request)?)?;
        request.prepared.expires += 60000;
        r.database()?
            .enqueue_checked([2; 32], now(), &[parent], |_| {
                Ok(serde_json::to_vec(&request)?)
            })?;
        let error = r
            .enqueue_call_after(&address, &json!({}), [3; 32], &[parent])
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<crate::Failure>().unwrap().0["message"],
            "An offline dependency expired"
        );
        let independent = [4; 32];
        r.enqueue_call(&address, &json!({}), independent)?;
        r.dismiss_call(parent)?;
        let pending = r.database()?.calls()?;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].event, independent);
        let calls = r.queued_calls()?;
        assert_eq!(calls.len(), 2);
        let child = calls
            .iter()
            .find(|item| item["event"] == hex::encode([2; 32]))
            .unwrap();
        assert_eq!(child["status"], "dependency-expired");
        assert_eq!(child["dependency"], hex::encode(parent));
        Ok(())
    }

    #[test]
    fn only_one_sender_owns_the_head_even_after_restart_or_authority_withdrawal() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let credentials = crate::Credentials {
            signer: SigningKey::from_seed(&[4; 32]),
            deployment: Some(SigningKey::from_seed(&[5; 32]).did().clone()),
            chain: vec![],
            scope: None,
        };
        let open = || Replica::open(dir.path(), &credentials, None, [6; 32], 65536);
        let first = open()?;
        let second = open()?;
        let sender = first.sender()?.unwrap();
        assert!(second.sender()?.is_none());
        for n in 1..=32 {
            first.database()?.enqueue([n; 32], now(), vec![n])?;
        }
        assert!(
            first
                .database()?
                .enqueue([33; 32], now(), vec![33])
                .is_err()
        );
        let pending = first.database()?.calls()?;
        assert_eq!(pending.len(), 32);
        assert!(first.database()?.sending(&pending[1], vec![9]).is_err());
        assert!(
            first
                .database()?
                .sending(&pending[0], vec![1; 65536])
                .is_err()
        );
        assert!(!first.database()?.calls()?[0].uncertain);
        first
            .database()?
            .sending(&pending[0], b"an exact journal entry".to_vec())?;
        drop(sender);
        let _next = second.sender()?.unwrap();
        first.withdraw()?;
        assert!(second.database()?.calls().is_err());
        let reopened = open()?;
        let calls = reopened.database()?.calls()?;
        assert_eq!(calls.len(), 32);
        assert!(calls[0].uncertain);
        assert_eq!(calls[0].bytes, b"an exact journal entry");
        assert!(!calls[1].uncertain);
        reopened
            .database()?
            .finish(calls[0].event, now() + 60000, false, vec![0])?;
        assert_eq!(reopened.database()?.calls()?[0].event, [2; 32]);
        assert!(
            reopened
                .database()?
                .enqueue([1; 32], now(), vec![1])
                .is_err()
        );
        reopened.erase()?;
        assert!(open()?.database()?.calls()?.is_empty());
        Ok(())
    }

    #[test]
    fn expired_and_refused_calls_remain_visible_without_their_arguments_until_dismissed()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let credentials = crate::Credentials {
            signer: SigningKey::from_seed(&[4; 32]),
            deployment: Some(SigningKey::from_seed(&[5; 32]).did().clone()),
            chain: vec![],
            scope: None,
        };
        let open = || Replica::open(dir.path(), &credentials, None, [6; 32], 65536);
        let r = open()?;
        let address = "verb".to_string();
        let bytes = serde_json::to_vec(&Waiting {
            prepared: Prepared {
                address: address.clone(),
                target: address.clone(),
                plan: [0; 32],
                verb: 1,
                expires: now(),
            },
            args: json!({"title":"offline argument"}),
        })?;
        for (i, status) in ["expired", "refused", "plan-changed", "unknowable"]
            .into_iter()
            .enumerate()
        {
            let event = [i as u8; 32];
            r.database()?.enqueue(event, now(), bytes.clone())?;
            assert_eq!(r.queued_calls()?[0]["status"], "expired");
            let report = Report {
                status: status.into(),
                address: address.clone(),
                target: None,
                dependency: None,
                generation: None,
            };
            r.database()?
                .finish(event, now(), true, serde_json::to_vec(&report)?)?;
        }
        r.database()?.enqueue([9; 32], now(), bytes.clone())?;
        r.dismiss_call([9; 32])?;
        assert!(r.database()?.calls()?.is_empty());
        drop(r);
        let r = open()?;
        let calls = r.queued_calls()?;
        assert_eq!(calls.len(), 4);
        for (i, status) in ["expired", "refused", "plan-changed", "unknowable"]
            .into_iter()
            .enumerate()
        {
            let event = [i as u8; 32];
            assert_eq!(
                calls[i],
                json!({"status":status,"event":hex::encode(event),"address":"verb"})
            );
            r.dismiss_call(event)?;
            assert!(r.dismiss_call(event).is_err());
        }
        assert!(open()?.queued_calls()?.is_empty());
        Ok(())
    }
}
