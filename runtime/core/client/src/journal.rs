//! Each immutable request is published before transmission. A separate receipt
//! replaces pending state without risking the original bytes during a crash.

use std::{
    fs::{self, File},
    io::{self, BufWriter, ErrorKind, Read, Seek, Write},
    path::PathBuf,
    time::{Duration, SystemTime},
};

use commonfabric_core_identity::{PublicKey, did_from_public_key};
use commonfabric_core_protocol::outcome::{self, Disposition};
use commonfabric_core_protocol::protocol::{ClientMessage, EventMessage, FrameMessage, Outcome};
use commonfabric_core_protocol::{
    MAX_FRAME_BYTES,
    administration::Options,
    outcome_query::{OutcomeQuery, Settled, SettledState, branch_target},
    payload::{blob, boolean, optional},
    source::SourceMessage,
    space::Create,
    wire::Reader,
};
use tempfile::NamedTempFile;
use tokio::time::{error::Elapsed, timeout};

use crate::retry::{BusyKind, Outage, busy_after, retry_after};
use crate::session::Key;
use crate::source::EarlierSave;
use crate::{
    Address, Client, ClientError, ClientResult, Entity, Failure, Id, Json, Label, Result, at,
    fixed, json, now, parse_lenient, space, usage, values,
};

/// A verb response with the label of the observation the server released.
/// Missing or withheld observations have no label, including on replay.
#[derive(Debug, Default)]
pub struct LabeledOutcome {
    pub json: Json,
    /// JSON Pointers relative to the result, derived only from wire references.
    pub result_references: Vec<String>,
    pub result_label: Option<Label>,
    pub detail_label: Option<Label>,
}

impl LabeledOutcome {
    fn from_receipt(json: Json, receipt: &outcome::ReceivedOutcome) -> Self {
        let mut reply = Self {
            json,
            ..Default::default()
        };
        if let Disposition::Committed {
            result: outcome::Shown::Value(value),
            ..
        } = &receipt.disposition
        {
            reply.result_references = values::reference_paths(value);
        }
        if let Some(entry) = &receipt.observation {
            match receipt.disposition {
                Disposition::Committed { .. } => reply.result_label = Some(entry.label.clone()),
                Disposition::Refused { .. } | Disposition::PlanChanged | Disposition::Fault => {
                    reply.detail_label = Some(entry.label.clone())
                }
                _ => {}
            }
        }
        reply
    }
}

#[derive(Clone)]
pub struct Journal(pub PathBuf);

/// Whether a journaled event can be given up. See [`Client::retire`].
pub enum Retirement {
    /// The event has an outcome, or its fate cannot be proven. Its entry stays.
    Kept(LabeledOutcome),
    /// The server never recorded the event.
    Unrecorded(Unrecorded),
}

/// Holds the journal lock of an event that the server never recorded. While
/// it is held, nothing in this journal can record an outcome for the event.
/// Dropping it keeps the entry.
pub struct Unrecorded {
    journal: Journal,
    name: String,
    _lock: File,
}

impl Unrecorded {
    /// Deletes the journaled request. Its event ID is then unknown here.
    pub fn remove(self) -> ClientResult<()> {
        fs::remove_file(self.journal.0.join(format!("{}.entry", self.name)))?;
        self.journal.sync()
    }
}

// Allow one full request frame and as much space for arguments and metadata.
const MAX_JOURNAL_BYTES: usize = 2 * MAX_FRAME_BYTES;
const MAX_INSTANCES: usize = 1024;

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    sent_generation: Option<u64>,
    client_event_id: Id,
    deployment: String,
    principal: String,
    timestamp: u64,
    target: String,
    verb: String,
    reserved: bool,
    args: Json,
    instances: Vec<String>,
    branch: Option<u64>,
    request: Vec<u8>,
}

impl Entry {
    const HEADER: &[u8] = b"CFJR";

    /// Refuses a request that replaced `other` under the same event ID.
    fn check_same(&self, other: &Self) -> ClientResult<()> {
        if self.timestamp != other.timestamp || self.request != other.request {
            return Err(ClientError::Journal(
                "Journal request changed during settlement".into(),
            ));
        }
        Ok(())
    }

    fn check_size(size: u64) -> ClientResult<()> {
        if size > MAX_JOURNAL_BYTES as u64 {
            return Err(ClientError::Journal("Journal entry too large".into()));
        }
        Ok(())
    }

    fn write(&self, file: &mut impl Write) -> Result<()> {
        fn field(file: &mut impl Write, bytes: &[u8]) -> Result<()> {
            file.write_all(&u32::try_from(bytes.len())?.to_le_bytes())?;
            file.write_all(bytes)?;
            Ok(())
        }

        if self.instances.len() > MAX_INSTANCES {
            return Err(ClientError::Journal("Too many journal instances".into()).into());
        }
        file.write_all(Self::HEADER)?;
        field(file, &self.request)?;
        file.write_all(&self.client_event_id)?;
        file.write_all(&self.timestamp.to_le_bytes())?;
        file.write_all(&[u8::from(self.reserved), u8::from(self.branch.is_some())])?;
        if let Some(branch) = self.branch {
            file.write_all(&branch.to_le_bytes())?;
        }
        for text in [&self.deployment, &self.principal, &self.target, &self.verb] {
            field(file, text.as_bytes())?;
        }
        file.write_all(&u32::try_from(self.instances.len())?.to_le_bytes())?;
        for instance in &self.instances {
            field(file, instance.as_bytes())?;
        }
        field(file, &serde_json::to_vec(&self.args)?)?;
        if let Some(generation) = self.sent_generation {
            file.write_all(&generation.to_le_bytes())?;
        }
        Ok(())
    }

    fn decode(bytes: &[u8]) -> commonfabric_core_protocol::Result<Self> {
        use commonfabric_core_protocol::Error;

        fn text(read: &mut Reader<'_>) -> commonfabric_core_protocol::Result<String> {
            std::str::from_utf8(blob(read)?)
                .map(str::to_owned)
                .map_err(|_| Error::Encoding)
        }

        let mut read = Reader::payload(bytes.strip_prefix(Self::HEADER).ok_or(Error::Version)?);
        let request = blob(&mut read)?;
        let client_event_id = read.fixed()?;
        let timestamp = read.u64()?;
        let reserved = boolean(&mut read)?;
        let branch = optional(&mut read, |r| r.u64())?;
        let deployment = text(&mut read)?;
        let principal = text(&mut read)?;
        let target = text(&mut read)?;
        let verb = text(&mut read)?;
        let mut instances = Vec::new();
        for _ in 0..read.count(MAX_INSTANCES, 4)? {
            instances.push(text(&mut read)?);
        }
        let args = serde_json::from_slice(blob(&mut read)?).map_err(|_| Error::Encoding)?;
        let sent_generation = if read.remaining().is_empty() {
            None
        } else {
            Some(read.u64()?)
        };
        read.finish()?;
        Ok(Self {
            sent_generation,
            client_event_id,
            deployment,
            principal,
            timestamp,
            target,
            verb,
            reserved,
            args,
            instances,
            branch,
            request: request.to_vec(),
        })
    }
}

fn space_key_name(key: &PublicKey) -> String {
    format!("{}.space", hex::encode(did_from_public_key(key).digest()))
}

impl Journal {
    /// Creates the private journal directory, or checks that its path is a directory.
    pub fn prepare(&self) -> Result<()> {
        if self.0.as_os_str().is_empty() {
            return Err("Missing journal path".into());
        }
        let mut dir = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.recursive(true).create(&self.0)?;
        Ok(())
    }

    /// Publishes the replay key before the pending request. Key files are
    /// synced before rename and immutable for a given digest. Publishing
    /// the entry syncs the directory even if another writer just renamed
    /// the same key into place.
    fn publish_pending(&self, entry: &Entry, public: Option<&[u8]>) -> Result<()> {
        if let Some(bytes) = public {
            let key: &PublicKey = bytes.try_into()?;
            let name = space_key_name(key);
            let path = self.0.join(&name);
            let matches = fs::symlink_metadata(&path)
                .is_ok_and(|meta| meta.is_file() && meta.len() == bytes.len() as u64)
                && fs::read(path).is_ok_and(|stored| stored == bytes);
            if !matches {
                self.publish(&name, true, |file| Ok(file.write_all(key)?))?;
            }
        }
        self.publish_entry(entry)
    }

    fn publish_entry(&self, entry: &Entry) -> Result<()> {
        let name = hex::encode(entry.client_event_id);
        if self.0.join(format!("{name}.json")).try_exists()?
            || self.0.join(format!("{name}.receipt")).try_exists()?
        {
            return Err(ClientError::JournalAlreadyUsed(name).into());
        }
        self.publish(&format!("{name}.entry"), false, |file| {
            entry.write(file)?;
            Entry::check_size(file.stream_position()?)?;
            Ok(())
        })
    }

    fn publish(
        &self,
        name: &str,
        replace: bool,
        write: impl FnOnce(&mut BufWriter<&mut File>) -> Result<()>,
    ) -> Result<()> {
        self.prepare()?;
        let mut file = NamedTempFile::new_in(&self.0)?;
        {
            let mut writer = BufWriter::new(file.as_file_mut());
            write(&mut writer)?;
            writer.flush()?;
        }
        file.as_file().sync_all()?;
        let path = self.0.join(name);
        if replace {
            file.persist(path)?;
        } else {
            file.persist_noclobber(path).map_err(|e| {
                if e.error.kind() == ErrorKind::AlreadyExists {
                    ClientError::JournalAlreadyUsed(name.trim_end_matches(".entry").into())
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
        match File::open(self.0.join(format!("{name}.entry"))) {
            Ok(file) => Ok(file),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                // Recovery treats an unknown ID as proof the request was never sent.
                if self.0.join(format!("{name}.json")).try_exists()? {
                    return Err(ClientError::Journal("Unsupported journal format".into()));
                }
                Err(ClientError::JournalUnknown(name.into()))
            }
            Err(e) => Err(ClientError::Journal(e.to_string())),
        }
    }

    fn read_entry(name: &str, file: &File) -> ClientResult<Entry> {
        Entry::check_size(file.metadata()?.len())?;
        let mut bytes = Vec::new();
        // The file can grow after the metadata check.
        file.take(MAX_JOURNAL_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        Entry::check_size(bytes.len() as u64)?;
        let entry = Entry::decode(&bytes)
            .map_err(|e| ClientError::Journal(format!("Invalid journal entry: {e:?}")))?;
        if hex::encode(entry.client_event_id) != name {
            return Err(ClientError::Journal("Journal identifier mismatch".into()));
        }
        Ok(entry)
    }

    fn load(&self, id: Id) -> ClientResult<Entry> {
        let name = hex::encode(id);
        Self::read_entry(&name, &self.open_entry(&name)?)
    }

    /// Holds the request lock across receipt publication or removal.
    fn lock_entry(&self, name: &str) -> ClientResult<File> {
        let file = self.open_entry(name)?;
        file.lock()?;
        self.check_locked(name, &file)?;
        Ok(file)
    }

    fn check_locked(&self, name: &str, file: &File) -> ClientResult<()> {
        // A clear can unlink the request while we wait. Its lock gives us
        // no rights over a replacement that reuses the same event ID.
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let locked = file.metadata()?;
            let current = match fs::metadata(self.0.join(format!("{name}.entry"))) {
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    return Err(ClientError::JournalUnknown(name.into()));
                }
                result => result?,
            };
            if (locked.dev(), locked.ino()) != (current.dev(), current.ino()) {
                return Err(ClientError::JournalUnknown(name.into()));
            }
        }
        Ok(())
    }

    /// Deletes a settled request and its receipt. Pending requests are retained.
    pub fn clear(&self, id: Id) -> ClientResult<()> {
        let name = hex::encode(id);
        let lock = self.lock_entry(&name)?;
        if !self.remove_settled(&name, &lock, None)? {
            return Err(ClientError::JournalPending(name));
        }
        Ok(())
    }

    fn remove_settled(
        &self,
        name: &str,
        lock: &File,
        older_than: Option<Duration>,
    ) -> ClientResult<bool> {
        let receipt = self.0.join(format!("{name}.receipt"));
        let file = match File::open(&receipt) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            result => result?,
        };
        if let Some(age) = older_than
            && SystemTime::now()
                .duration_since(file.metadata()?.modified()?)
                .unwrap_or_default()
                < age
        {
            return Ok(false);
        }
        Self::read_entry(name, lock)?;
        let saved: Json =
            serde_json::from_reader(file).map_err(|e| ClientError::Journal(e.to_string()))?;
        if saved["client_event_id"] != name || !saved["status"].is_string() {
            return Err(ClientError::Journal("Invalid settlement receipt".into()));
        }
        // Keep the request ID reserved until the old receipt is gone.
        fs::remove_file(receipt)?;
        fs::remove_file(self.0.join(format!("{name}.entry")))?;
        self.sync()?;
        Ok(true)
    }

    /// Makes completed renames and removals durable.
    fn sync(&self) -> ClientResult<()> {
        #[cfg(unix)]
        File::open(&self.0)?.sync_all()?;
        Ok(())
    }

    /// Whether the event ID is in use here. An ID that is not in use was never
    /// sent, because a request is published before it is transmitted.
    pub fn holds(&self, id: Id) -> ClientResult<bool> {
        match self.open_entry(&hex::encode(id)) {
            Ok(_) => Ok(true),
            Err(ClientError::JournalUnknown(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Locks a request that has no receipt, or returns the receipt.
    fn lock_unrecorded(&self, entry: &Entry) -> Result<std::result::Result<Unrecorded, Json>> {
        let name = hex::encode(entry.client_event_id);
        let lock = self.lock_entry(&name)?;
        Self::read_entry(&name, &lock)?.check_same(entry)?;
        if let Some(receipt) = self.receipt(entry)? {
            return Ok(Err(receipt));
        }
        Ok(Ok(Unrecorded {
            journal: self.clone(),
            name,
            _lock: lock,
        }))
    }

    fn receipt(&self, entry: &Entry) -> Result<Option<Json>> {
        let path = self
            .0
            .join(format!("{}.receipt", hex::encode(entry.client_event_id)));
        let file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let receipt: Json = serde_json::from_reader(file)?;
        if receipt["client_event_id"] != hex::encode(entry.client_event_id)
            || receipt["address"] != entry.target
        {
            return Err(ClientError::Journal("Journal receipt mismatch".into()).into());
        }
        Ok(Some(receipt))
    }

    fn prune_receipt(
        &self,
        file: io::Result<fs::DirEntry>,
        older_than: Option<Duration>,
    ) -> ClientResult<bool> {
        let file = file?;
        let path = file.path();
        if path.extension().is_none_or(|ext| ext != "receipt") || !file.file_type()?.is_file() {
            return Ok(false);
        }
        let Some(id) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| fixed::<32>(s).ok())
        else {
            return Ok(false);
        };
        let name = hex::encode(id);
        let lock = self.open_entry(&name)?;
        match lock.try_lock() {
            Ok(()) => self.check_locked(&name, &lock)?,
            Err(fs::TryLockError::WouldBlock) => return Ok(false),
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }
        self.remove_settled(&name, &lock, older_than)
    }

    /// Prunes idle receipts by modification time. `None` selects every age.
    pub fn prune_settled(&self, older_than: Option<Duration>) -> ClientResult<usize> {
        let files = match fs::read_dir(&self.0) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(0),
            result => result?,
        };
        let mut removed = 0;
        for file in files {
            match self.prune_receipt(file, older_than) {
                Ok(true) => removed += 1,
                Ok(false) | Err(ClientError::JournalUnknown(_)) => (),
                Err(ClientError::Io(e)) if e.kind() == ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
        }
        Ok(removed)
    }

    /// The event IDs of the requests, or only of those without a receipt.
    fn ids(&self, pending_only: bool) -> Result<Vec<Id>> {
        if !self.0.try_exists()? {
            return Ok(vec![]);
        }
        let mut ids = Vec::new();
        for file in fs::read_dir(&self.0)? {
            let path = file?.path();
            if path.extension().is_none_or(|ext| ext != "entry") {
                continue;
            }
            let Some(id) = path
                .file_stem()
                .and_then(|name| name.to_str())
                .and_then(|s| fixed::<32>(s).ok())
            else {
                continue;
            };
            if pending_only && path.with_extension("receipt").try_exists()? {
                continue;
            }
            ids.push(id);
        }
        Ok(ids)
    }

    /// Lists receipts and pending requests without exposing arguments or proofs.
    pub fn list(&self, pending_only: bool) -> Result<Vec<Json>> {
        let mut entries = Vec::new();
        for id in self.ids(pending_only)? {
            let receipt = self.0.join(format!("{}.receipt", hex::encode(id)));
            let entry = self.load(id)?;
            let outcome: Json = if receipt.try_exists()? {
                serde_json::from_reader(File::open(receipt)?)?
            } else {
                Json::Null
            };
            entries.push(json!({
                "client_event_id": hex::encode(entry.client_event_id), "timestamp": entry.timestamp,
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
    Ok(branch.map_or(target, |id| branch_target(target, id)))
}

fn is_final(outcome: &Json) -> bool {
    !matches!(
        outcome["status"].as_str(),
        Some("busy" | "admitted" | "not-recorded" | "uncertain")
    )
}

pub(crate) fn uncertain_miss(result: &Json, generation: Option<u64>, created: f64) -> Result<bool> {
    let trimmed = result["trimmed_before_ms"]
        .as_i64()
        .ok_or("Missing retry floor")?;
    Ok(
        generation.is_some_and(|sent| sent > result["generation"].as_u64().unwrap_or_default())
            || result["journal_gap_gen"]
                .as_u64()
                .is_some_and(|gap| generation.is_none_or(|sent| sent < gap))
            || created < trimmed as f64,
    )
}

/// Whether the connection ended without a reason, or could not be made.
fn lost(error: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|err| err.kind() != ErrorKind::TimedOut)
        || error.is::<tokio_tungstenite::tungstenite::Error>()
        || error.is::<hyper::Error>()
        || error
            .downcast_ref::<ClientError>()
            .is_some_and(ClientError::is_unreachable)
}

/// The wait that the server asks for before a new connection, if `error` is an
/// end or a refusal after which a client connects again by itself (CONN-11,
/// CONN-17). A `restart` without a time answers a release and asks for none.
fn asked_to_return(error: &(dyn std::error::Error + Send + Sync + 'static)) -> Option<u32> {
    let reply = &error.downcast_ref::<Failure>()?.0;
    match (reply["status"].as_str()?, reply["reason"].as_str()?) {
        ("closing", "restart") if reply["retry_after_ms"].is_null() => None,
        ("closing", "restart" | "expired") | ("refused", "unavailable") => Some(retry_after(reply)),
        _ => None,
    }
}

impl Client {
    /// Journals and sends a write, then waits out `busy` replies as the
    /// busy retry policy allows, resending the journaled request.
    pub(crate) async fn submit_labeled(
        &mut self,
        id: Id,
        address: &Address,
        verb: &str,
        args: (Json, Vec<String>),
        bytes: Vec<u8>,
        reserved: bool,
    ) -> Result<LabeledOutcome> {
        let mut outage = self.outage(BusyKind::Write);
        let first =
            Box::pin(self.submit_once(&outage, id, address, verb, args, bytes, reserved)).await;
        Box::pin(self.settle_busy(&mut outage, id, first)).await
    }

    /// Journals and sends a write once. `outage` limits the waits for a new
    /// connection.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn submit_once(
        &mut self,
        outage: &Outage,
        id: Id,
        address: &Address,
        verb: &str,
        (args, instances): (Json, Vec<String>),
        bytes: Vec<u8>,
        reserved: bool,
    ) -> Result<LabeledOutcome> {
        let entry = Entry {
            sent_generation: self
                .generations
                .lock()
                .unwrap()
                .get(&space(address)?)
                .copied(),
            client_event_id: id,
            deployment: self.deployment.to_string(),
            principal: self.principal.to_string(),
            timestamp: now(),
            target: address.to_string(),
            verb: verb.into(),
            reserved,
            args,
            instances,
            branch: self.branch,
            request: bytes,
        };
        let space_id = space(address)?;
        let public = self.space_keys.lock().unwrap().get(&space_id).cloned();
        let journal = self.journal.clone();
        let entry = tokio::task::spawn_blocking(move || -> Result<_> {
            journal.publish_pending(&entry, public.as_deref())?;
            Ok(entry)
        })
        .await??;
        Box::pin(self.transmit(outage, entry, false)).await
    }

    /// What this session can conclude from an answer about event `id`. After an
    /// answer that it does not know, the event may have taken effect, and only
    /// an outcome that it knows settles it (CONN-28). So `not-recorded` then
    /// permits neither to send the event again nor to give it up.
    pub(crate) fn concluded(&self, id: Id, mut answer: LabeledOutcome) -> LabeledOutcome {
        if is_final(&answer.json) {
            self.uncertain.lock().unwrap().remove(&id);
        }
        if answer.json["status"] == "uncertain" {
            let number = answer.json["number"].clone();
            self.uncertain.lock().unwrap().insert(id, number);
        } else if answer.json["status"] == "not-recorded"
            && let Some(uncertain) = self.uncertain(id)
        {
            answer = uncertain;
        }
        answer
    }

    /// The state of event `id` if this session got an unknown answer about it.
    pub(crate) fn uncertain(&self, id: Id) -> Option<LabeledOutcome> {
        let number = self.uncertain.lock().unwrap().get(&id)?.clone();
        Some(LabeledOutcome {
            json: json!({
                "status":"uncertain","number":number,"client_event_id":hex::encode(id)
            }),
            ..Default::default()
        })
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

    fn optional_entry(&self, id: Id) -> Result<Option<Entry>> {
        match self.entry(id) {
            Ok(entry) => Ok(Some(entry)),
            Err(e) if matches!(e.downcast_ref(), Some(ClientError::JournalUnknown(_))) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The journaled saves that are `request` under another event, oldest first.
    pub(crate) fn same_saves(
        &self,
        address: &Address,
        request: &(SourceMessage, Options),
        pending_only: bool,
    ) -> Result<Vec<EarlierSave>> {
        let mut found = Vec::new();
        for id in self.journal.ids(pending_only)? {
            // Another process can clear an entry, and a damaged one is no save.
            let Ok(entry) = self.entry(id) else { continue };
            if id.as_slice() == request.1.client_event_id.as_deref().unwrap_or_default()
                || entry.verb != "save"
                || entry.target != address.to_string()
                || entry.branch != self.branch
            {
                continue;
            }
            let Some((mut message, mut options)) = SourceMessage::decode_with(&entry.request)
            else {
                continue;
            };
            if let (
                SourceMessage::SavePattern { request_id, .. },
                SourceMessage::SavePattern {
                    request_id: other, ..
                },
            ) = (&mut message, &request.0)
            {
                *request_id = *other;
            }
            options
                .client_event_id
                .clone_from(&request.1.client_event_id);
            if (&message, &options) == (&request.0, &request.1) {
                let earlier = EarlierSave {
                    event_id: id,
                    expired: now().saturating_sub(entry.timestamp) >= self.retry_window_ms,
                    receipt: self.journal.receipt(&entry)?,
                };
                found.push((entry.timestamp, earlier));
            }
        }
        found.sort_by_key(|(timestamp, _)| *timestamp);
        Ok(found.into_iter().map(|(_, earlier)| earlier).collect())
    }

    /// Returns the original creation time and arguments for recovery on
    /// this principal and deployment. A missing request was never sent.
    pub fn journaled(&self, id: Id) -> Result<Option<(u64, String, Json)>> {
        let Some(entry) = self.optional_entry(id)? else {
            return Ok(None);
        };
        let created = match ClientMessage::decode_scoped(&entry.request) {
            Ok((ClientMessage::Event(event), _, _)) => event.created_at_ms as u64,
            _ => entry.timestamp,
        };
        Ok(Some((created, entry.verb, entry.args)))
    }

    /// The instance that a journaled event targets.
    pub fn journaled_target(&self, id: Id) -> Result<Option<Address>> {
        let Some(entry) = self.optional_entry(id)? else {
            return Ok(None);
        };
        let target = parse_lenient(&entry.target, None)?;
        let entity = target.entity().ok_or("Missing entity")?.clone();
        Ok(Some(at(&target, entity, vec![])?))
    }

    /// Whether this event has a durable refusal, even after the replay
    /// window ends. An absent or ambiguous receipt cannot authorize a new ID.
    pub fn journaled_refusal(&self, id: Id) -> Result<bool> {
        Ok(self.journaled_status(id)?.as_deref() == Some("refused"))
    }

    /// The status on a stored receipt, without its result or reason.
    /// A missing receipt leaves the effect of the event uncertain.
    pub fn journaled_status(&self, id: Id) -> Result<Option<String>> {
        let Some(entry) = self.optional_entry(id)? else {
            return Ok(None);
        };
        Ok(self
            .journal
            .receipt(&entry)?
            .and_then(|receipt| receipt["status"].as_str().map(str::to_owned)))
    }

    /// Checks for settlement before resending an uncertain invocation.
    pub async fn replay(&mut self, id: Id) -> Result<Json> {
        Ok(self.replay_labeled(id).await?.json)
    }

    /// Replays the journaled request and returns the newly released labels.
    /// Waits out `busy` replies as the busy retry policy allows.
    pub async fn replay_labeled(&mut self, id: Id) -> Result<LabeledOutcome> {
        let mut outage = self.outage(BusyKind::Write);
        let first = Box::pin(self.replay_once(&outage, id)).await;
        Box::pin(self.settle_busy(&mut outage, id, first)).await
    }

    /// While the journaled write `id` is answered `busy` (`result`), waits
    /// as asked and resends it, until `outage` or the retry window ends.
    /// The person confirmed it once, and it is journaled once.
    pub(crate) async fn settle_busy(
        &mut self,
        outage: &mut Outage,
        id: Id,
        mut result: Result<LabeledOutcome>,
    ) -> Result<LabeledOutcome> {
        loop {
            let after = match &result {
                Ok(outcome) if outcome.json["status"] == "busy" => retry_after(&outcome.json),
                Ok(_) => return result,
                Err(error) => match busy_after(error.as_ref()) {
                    Some(after) => after,
                    None => return result,
                },
            };
            let Some(wait) = outage.plan(after) else {
                return result;
            };
            let Some(entry) = self.optional_entry(id)? else {
                return result;
            };
            let resend_at = now().saturating_add(u64::try_from(wait.as_millis())?);
            if resend_at >= entry.timestamp.saturating_add(self.retry_window_ms) {
                return result;
            }
            // A busy server may or may not hold the write. It answers one that
            // it holds with the stored outcome and runs one that it does not,
            // so resend it without asking first.
            self.busy.lock().unwrap().insert(id);
            outage.pause(after, wait).await;
            if now().saturating_sub(entry.timestamp) >= self.retry_window_ms {
                self.busy.lock().unwrap().remove(&id);
                return result;
            }
            result = Box::pin(self.replay_once(outage, id)).await;
        }
    }

    async fn replay_once(&mut self, outage: &Outage, id: Id) -> Result<LabeledOutcome> {
        let entry = self.entry(id)?;
        if now().saturating_sub(entry.timestamp) >= self.retry_window_ms {
            return Err(usage("Retry window elapsed").into());
        }
        let busy = self.busy.lock().unwrap().remove(&id);
        if (!busy || self.uncertain(id).is_some())
            && let Some(result) = self.recover_call(&entry).await?
        {
            return self.record(entry, result).await;
        }
        self.resolve_instances(&entry).await?;
        Box::pin(self.transmit(outage, entry, true)).await
    }

    // CALL-10. A missing receipt only licenses replay within retained history.
    // After `None` the entry can be sent again, unless its answer is uncertain.
    async fn recover_call(&mut self, entry: &Entry) -> Result<Option<LabeledOutcome>> {
        let (created, reviewed) = match ClientMessage::decode_scoped(&entry.request) {
            Ok((ClientMessage::Event(event), _, _)) => {
                (event.created_at_ms, event.evidence.is_some())
            }
            _ if entry.verb == "save" => (entry.timestamp as f64, false),
            // The server has no query for the other requests.
            _ => return Ok(None),
        };
        let mut result = self.query_entry(entry, entry.client_event_id).await?;
        if result.json["status"] == "not-recorded" {
            if uncertain_miss(&result.json, entry.sent_generation, created)? {
                result.json["status"] = json!("unknowable");
            } else if reviewed {
                result.json["status"] = json!("fresh-gesture-required");
            } else {
                return Ok(None);
            }
        }
        Ok(Some(result))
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
        let result = self.query_entry(&entry, id).await?;
        self.record(entry, result).await
    }

    /// Looks up a verb once without recording a receipt or replaying it.
    pub async fn probe_labeled(&mut self, id: Id) -> Result<Option<LabeledOutcome>> {
        let entry = self.entry(id)?;
        if entry.verb == "save"
            && let Some(json) = self.journal.receipt(&entry)?
        {
            return Ok(Some(LabeledOutcome {
                json,
                ..Default::default()
            }));
        }
        let mut result = self.query_entry(&entry, id).await?;
        Self::annotate(&entry, &mut result.json)?;
        Ok(Some(result))
    }

    /// Asks whether a verb's or save's journaled event can be given up instead
    /// of replayed. A caller that has decided not to resend an event uses this
    /// to learn that the event can never take effect, and records that before
    /// [`Unrecorded::remove`]. An outcome found on the way is journaled, as
    /// [`Client::outcome`] does. A miss outside the server's retained history
    /// proves nothing, so it is returned as `unknowable`.
    pub async fn retire(&mut self, id: Id) -> Result<Retirement> {
        let entry = self.entry(id)?;
        let mut result = self.query_entry(&entry, id).await?;
        if result.json["status"] != "not-recorded" {
            return Ok(Retirement::Kept(self.record(entry, result).await?));
        }
        let created = match ClientMessage::decode_scoped(&entry.request) {
            Ok((ClientMessage::Event(event), _, _)) => event.created_at_ms,
            _ => entry.timestamp as f64,
        };
        if uncertain_miss(&result.json, entry.sent_generation, created)? {
            Self::annotate(&entry, &mut result.json)?;
            result.json["status"] = json!("unknowable");
            return Ok(Retirement::Kept(result));
        }
        let journal = self.journal.clone();
        tokio::task::spawn_blocking(move || {
            Ok(match journal.lock_unrecorded(&entry)? {
                Ok(unrecorded) => Retirement::Unrecorded(unrecorded),
                Err(json) => Retirement::Kept(LabeledOutcome {
                    json,
                    ..Default::default()
                }),
            })
        })
        .await?
    }

    async fn query_entry(&mut self, entry: &Entry, id: Id) -> Result<LabeledOutcome> {
        if let Some((SourceMessage::SavePattern { .. }, options)) =
            SourceMessage::decode_with(&entry.request)
        {
            if options.check
                || options.branch != entry.branch
                || options.client_event_id.as_deref() != Some(&id)
            {
                return Err(usage("Invalid installation journal entry").into());
            }
            let address = parse_lenient(&entry.target, None)?;
            let target =
                commonfabric_core_protocol::outcome_query::installation_target(options.branch);
            let mut reply = self.query_labeled(&address, target, id).await?;
            if reply.json["status"] == "committed" {
                let bytes = hex::decode(
                    reply.json["result"]
                        .as_str()
                        .ok_or("Missing installation receipt")?,
                )?;
                let saved = self.saved(&bytes, id, false, &address)?;
                if saved["status"] == "uncertain" {
                    reply.json = saved;
                    return Ok(self.concluded(id, reply));
                }
                if saved["status"] != "committed" {
                    return Err("Invalid installation receipt".into());
                }
                reply.json["result"] = saved["plan_hash"].clone();
                reply
                    .json
                    .as_object_mut()
                    .unwrap()
                    .extend(saved.as_object().unwrap().clone());
                self.clear_cache();
            }
            return Ok(reply);
        }
        let Ok((ClientMessage::Event(event), _, branch)) =
            ClientMessage::decode_scoped(&entry.request)
        else {
            return Err(usage("Use replay for create or set-root.").into());
        };
        let address = parse_lenient(&entry.target, None)?;
        self.query_labeled(&address, query_target(&event, branch)?, id)
            .await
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
            .await;
        let state = match bytes {
            Ok(bytes) => Settled::decode(&bytes).ok_or("Expected settled")?.state,
            // The refusal of a question says nothing about the event.
            Err(error) => match ClientError::unknown_number(error.as_ref()) {
                Some(number) => SettledState::Unknown(number),
                None => return Err(error),
            },
        };

        let reply = match state {
            SettledState::Found(receipt) if receipt.event.as_deref() == Some(id.as_slice()) => {
                LabeledOutcome::from_receipt(values::receipt(&receipt, address)?, &receipt)
            }
            SettledState::Found(_) => return Err("Unexpected receipt ID".into()),
            SettledState::Unknown(number) => LabeledOutcome {
                json: json!({"status":"uncertain","number":number}),
                ..Default::default()
            },
            SettledState::Admitted => LabeledOutcome {
                json: json!({"status":"admitted"}),
                ..Default::default()
            },
            SettledState::NotRecorded { trimmed_before_ms } => LabeledOutcome {
                json: json!({"status":"not-recorded","trimmed_before_ms":trimmed_before_ms}),
                ..Default::default()
            },
            SettledState::NotRecordedWithRestore {
                trimmed_before_ms,
                restore,
            } => {
                let mut json = json!({
                    "status": "not-recorded",
                    "trimmed_before_ms": trimmed_before_ms,
                    "generation": restore.generation,
                });
                if let Some(gap) = restore.journal_gap_gen {
                    json["journal_gap_gen"] = json!(gap);
                }
                LabeledOutcome {
                    json,
                    ..Default::default()
                }
            }
        };
        if let Some(generation) = reply.json["generation"].as_u64() {
            self.generations
                .lock()
                .unwrap()
                .insert(request.space_id, generation);
        }
        let mut reply = self.concluded(id, reply);
        reply.json["client_event_id"] = json!(hex::encode(id));
        reply.json["outcome_target"] = json!(hex::encode(target));
        reply.json["address"] = json!(address.to_string());
        Ok(reply)
    }

    async fn record(&self, entry: Entry, outcome: LabeledOutcome) -> Result<LabeledOutcome> {
        let mut outcome = self.concluded(entry.client_event_id, outcome);
        let journal = self.journal.clone();
        tokio::task::spawn_blocking(move || {
            Self::settle(&journal, &entry, &mut outcome.json)?;
            Ok(outcome)
        })
        .await?
    }

    fn annotate(entry: &Entry, result: &mut Json) -> Result<()> {
        result["client_event_id"] = json!(hex::encode(entry.client_event_id));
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
        Ok(())
    }

    fn settle(journal: &Journal, entry: &Entry, result: &mut Json) -> Result<()> {
        Self::annotate(entry, result)?;
        if is_final(result) {
            let name = hex::encode(entry.client_event_id);
            let lock = journal.lock_entry(&name)?;
            Journal::read_entry(&name, &lock)?.check_same(entry)?;
            let name = format!("{name}.receipt");
            let previous = journal.0.join(&name);
            if previous.try_exists()? {
                let old: Json = serde_json::from_reader(File::open(previous)?)?;
                // Another session of the principal can be told more.
                if old["status"] != "rejected" && old["status"] != "undisclosed" {
                    return Ok(());
                }
            }
            journal.publish(&name, true, |file| {
                serde_json::to_writer(file, result)?;
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Rebinds correlation to this lease while preserving the journaled proof and payload.
    fn reissue(&self, key: Key, bytes: Vec<u8>) -> Result<(Key, Vec<u8>)> {
        if let Key::Event(_) = key {
            return Ok((key, bytes));
        }
        let id = self.request_id()?;
        let bytes = if let Some(mut create) = Create::decode(&bytes) {
            create.request_id = id;
            create.encode().ok_or("Invalid genesis")?
        } else {
            let (mut request, options) =
                SourceMessage::decode_with(&bytes).ok_or("Invalid journal request")?;
            let SourceMessage::SavePattern { request_id, .. } = &mut request else {
                return Err("Invalid journal request".into());
            };
            *request_id = id;
            request
                .encode_with(&options)
                .ok_or("Invalid journal save")?
        };
        Ok((Key::Request(id), bytes))
    }

    // A shortened peer DID cannot be inverted into the full SPACE-1 key.
    // Check the key against the address before persisting it for signed retries.
    pub(crate) async fn signing_coordinates(&self, address: &Address) -> Result<Id> {
        use commonfabric_core_protocol::resolve::{RESOLVED, Resolve};
        let request_id = self.request_id()?;
        let request = Resolve {
            request_id,
            address: address.to_string(),
        };
        let bytes = self
            .exchange(
                Key::Request(request_id),
                request
                    .signing_coordinates()
                    .ok_or("Invalid space address")?,
            )
            .await?;
        let (RESOLVED, mut reader) = Reader::message(&bytes).map_err(|_| "Invalid resolution")?
        else {
            return Err("Expected space resolution".into());
        };
        reader.u64().map_err(|_| "Missing sequence")?;
        let fields = reader
            .optional_fields::<17>()
            .map_err(|_| "Invalid resolution fields")?;
        let key = fields[15].ok_or("Unavailable space key")?.try_into()?;
        if commonfabric_core_identity::did_from_public_key(key).digest() != space(address)? {
            return Err("Invalid space key".into());
        }
        self.remember_space_key(key)?;
        Ok(fields[16].ok_or("Missing reserved plan")?.try_into()?)
    }

    /// Remembers the public space key for CLIENT-112 on digest-addressed routes.
    pub fn remember_space_key(&self, key: &PublicKey) -> Result<()> {
        self.journal
            .publish(&space_key_name(key), true, |file| Ok(file.write_all(key)?))
    }

    pub(crate) fn space_key(&self, id: &[u8]) -> Result<Option<Vec<u8>>> {
        let signer = &self.credentials.signer;
        if id == signer.did().digest() {
            return Ok(Some(signer.public_key().to_vec()));
        }
        if let Some(key) = self.space_keys.lock().unwrap().get(id) {
            return Ok(Some(key.clone()));
        }
        let file = self.journal.0.join(format!("{}.space", hex::encode(id)));
        if !file.try_exists()? {
            return Ok(None);
        }
        let key = std::fs::read(file)?;
        if id != did_from_public_key(key.as_slice().try_into()?).digest() {
            return Err("Invalid space key".into());
        }
        Ok(Some(key))
    }

    fn sign_save(&self, entry: &Entry, bytes: &[u8]) -> Result<Vec<u8>> {
        use commonfabric_core_protocol::{
            administration::Options,
            interaction::{Action, Body, Invocation, Save, Signed},
        };
        let session = self.interaction.as_ref().ok_or("Missing signing session")?;
        let (message, options) = SourceMessage::decode_with(bytes).ok_or("Invalid save")?;
        let SourceMessage::SavePattern {
            request_id,
            ref space,
            expected_plan_hash,
            ..
        } = message
        else {
            return Err("Expected save".into());
        };
        let space = self.space_key(space)?.ok_or("Missing space public key")?;
        // Split the canonical source ABI at the lock mode and tagged options.
        let bare = message.encode().ok_or("Invalid save")?;
        let mode = bare.len() - 6 - if expected_plan_hash.is_some() { 32 } else { 0 };
        let field = |opts: Options| -> Result<Vec<u8>> {
            let frame = message.encode_with(&opts).ok_or("Invalid save option")?;
            Ok(frame.get(bare.len() + 5..).unwrap_or_default().to_vec())
        };
        let mut compile_options = vec![bare[mode]];
        compile_options.extend(field(Options {
            edits: options.edits,
            ..Default::default()
        })?);
        let condition = field(Options {
            condition: options.condition,
            ..Default::default()
        })?;
        let mut signed = Signed {
            session_slot: session.session_slot,
            request_id,
            space,
            body: Body::Invoke(Invocation {
                branch: entry.branch,
                client_event_id: entry.client_event_id.to_vec(),
                created_at_ms: entry.timestamp,
                event_seq: request_id.into(),
                action: Action::Save(Save {
                    bundle: bare[50..mode].to_vec(),
                    compile_options,
                    expected_plan_hash,
                    condition,
                }),
            }),
            signature: vec![],
        };
        let payload = signed
            .payload(
                session.session_anchor,
                None,
                commonfabric_core_identity::sha256,
            )
            .map_err(|_| "Invalid save payload")?;
        signed.signature = self.credentials.signer.try_sign_cose(&payload)?.to_vec();
        signed.encode().map_err(|_| "Invalid signed save".into())
    }

    fn sign_event(
        &self,
        event: Option<&EventMessage>,
        entry: &Entry,
        original: Vec<u8>,
    ) -> Result<Vec<u8>> {
        use commonfabric_core_identity::sha256;
        use commonfabric_core_protocol::interaction::{
            Action, Authority, Body, Event, Invocation, Signed, Target,
        };
        let branch = entry.branch;
        let Some(m) = event else {
            if matches!(
                SourceMessage::decode(&original),
                Some(SourceMessage::SavePattern { .. })
            ) {
                return self.sign_save(entry, &original);
            }
            return Ok(original);
        };
        let session = self.interaction.as_ref().ok_or("Missing signing session")?;
        let plan_hash = m.plan.ok_or("Missing signing plan")?;
        if let Some(proof) = &m.evidence {
            let signed = Signed::decode(proof).map_err(|_| "Expected signed review evidence")?;
            let payload = signed
                .payload(session.session_anchor, None, sha256)
                .map_err(|_| "Invalid review")?;
            commonfabric_core_identity::verify_indexed(
                self.credentials.signer.public_key(),
                session.session_slot,
                signed.session_slot,
                &payload,
                &signed.signature,
            )
            .map_err(|_| "Review belongs to another session")?;
            return Ok(proof.clone());
        }
        let mut dependencies = Vec::new();
        if !m.dependencies.is_empty() {
            dependencies.extend(u32::try_from(m.dependencies.len())?.to_le_bytes());
            for id in &m.dependencies {
                dependencies.extend(u32::try_from(id.len())?.to_le_bytes());
                dependencies.extend(id);
            }
        }
        let signer = &self.credentials.signer;
        let space = self
            .space_key(&m.space)?
            .ok_or("Missing space public key")?;
        let request_id = self.request_id()?;
        let mut signed = Signed {
            request_id,
            session_slot: session.session_slot,
            space,
            body: Body::Invoke(Invocation {
                branch,
                client_event_id: m.client_event_id.clone(),
                event_seq: request_id.into(),
                created_at_ms: m.created_at_ms as u64,
                action: Action::Event(Box::new(Event {
                    target: Target {
                        instance: m.instance.as_slice().try_into()?,
                        handler: m.handler,
                        owning_row: m.owning_row.as_deref().map(TryInto::try_into).transpose()?,
                    },
                    plan_hash,
                    after_burst_id: None,
                    sealed_burst: None,
                    arguments: m.arguments.clone(),
                    dependencies,
                    session_scope_values: m.session_values.clone(),
                    authority: Authority::Export,
                    // An earlier server takes no signature over a statement.
                    statement: if self.statements {
                        m.statement.clone()
                    } else {
                        vec![]
                    },
                })),
            }),
            signature: vec![],
        };
        signed.signature = signer
            .try_sign_cose(
                &signed
                    .payload(session.session_anchor, None, sha256)
                    .map_err(|_| "Invalid event payload")?,
            )?
            .to_vec();
        signed.encode().map_err(|_| "Invalid signed event".into())
    }

    /// Whether this session, opened in place of `previous`, may send `entry`
    /// again.
    fn may_resend(&self, previous: &Self, entry: &Entry) -> bool {
        self.deployment == previous.deployment
            && self.principal == previous.principal
            && now().saturating_sub(entry.timestamp) < self.retry_window_ms
    }

    /// Opens a session in place of this one, which ended with `ended`. Connects
    /// at once after a lost connection. Otherwise waits as the server asked, and
    /// again while it is still away. Returns `None` if a client does not connect
    /// again by itself after `ended`, or not within `outage`.
    async fn reopened_after(
        &self,
        ended: &(dyn std::error::Error + Send + Sync + 'static),
        outage: &Outage,
    ) -> Result<Option<Self>> {
        let mut asked = asked_to_return(ended);
        if asked.is_none() && !lost(ended) {
            return Ok(None);
        }
        let mut attempt = 0;
        loop {
            if let Some(retry_after_ms) = asked {
                let Some(wait) = outage.plan_connection(retry_after_ms, attempt) else {
                    return Ok(None);
                };
                tokio::time::sleep(wait).await;
                attempt += 1;
            }
            // An attempt that stalls must not outlast the limit either.
            let left = asked.map_or(Duration::MAX, |_| outage.left());
            let error = match timeout(left, Box::pin(self.reopened())).await {
                Ok(Ok(next)) => return Ok(Some(next)),
                Ok(Err(error)) => error,
                Err(elapsed) => elapsed.into(),
            };
            asked = match asked_to_return(&*error) {
                // A server that announced its absence may not listen yet.
                None if asked.is_some() && (lost(&*error) || error.is::<Elapsed>()) => Some(0),
                None => return Err(error),
                asked => asked,
            };
        }
    }

    /// Sends a journaled write. If the session ends, sends it again on a new
    /// one, at most once and only if the server has no outcome for it.
    async fn transmit(
        &mut self,
        outage: &Outage,
        entry: Entry,
        replay: bool,
    ) -> Result<LabeledOutcome> {
        if let Some(writer) = self.writer.as_mut() {
            let sent = match Box::pin(writer.transmit(outage, entry.clone(), replay)).await {
                Err(e) if self.auto_reconnect => {
                    let Some(mut next) = self.reopened_after(&*e, outage).await? else {
                        return Err(e);
                    };
                    if (entry.verb == "save" && self.lock_edits && !next.lock_edits)
                        || !next.may_resend(self, &entry)
                    {
                        return Err(e);
                    }
                    if let Some(result) = next.recover_call(&entry).await? {
                        *self = next;
                        return self.record(entry, result).await;
                    }
                    let writer = next.writer.as_mut().ok_or("Missing writing session")?;
                    let sent = Box::pin(writer.transmit(outage, entry.clone(), true)).await?;
                    *self = next;
                    sent
                }
                sent => sent?,
            };
            if sent.json["status"] != "undisclosed" {
                return Ok(sent);
            }
            self.clear_cache();
            let found = self.query_entry(&entry, entry.client_event_id).await?;
            return self.record(entry, found).await;
        }
        let address = parse_lenient(&entry.target, None)?;
        let id = entry.client_event_id;
        let bytes = &entry.request;
        let space_id = space(&address)?;
        let (event, designation) = match ClientMessage::decode_scoped(bytes) {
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
        let create = Create::decode(bytes);
        let is_create = create.is_some();
        let key = if event.is_some() || designation {
            Key::Event(id)
        } else if let Some(create) = create {
            if create.genesis.space_id != space_id
                || create.genesis.first_owner != self.principal.digest()
            {
                return Err("Invalid journal genesis".into());
            }
            Key::Request(create.request_id)
        } else {
            let Some((request, options)) = SourceMessage::decode_with(bytes) else {
                return Err("Invalid journal request".into());
            };
            let SourceMessage::SavePattern {
                space, request_id, ..
            } = request
            else {
                return Err("Invalid journal request".into());
            };
            needs_edits = !options.edits.is_empty();
            if needs_edits && !self.lock_edits {
                return Err("Server does not offer lock-edits".into());
            }
            if options.client_event_id.as_deref() != Some(&id)
                || space != space_id
                || options.branch != entry.branch
                || options.check
            {
                return Err("Invalid journal save".into());
            }
            if self.space_key(&space_id)?.is_none() {
                let base = Address::new(
                    address.authority().clone(),
                    address.space().map(str::to_owned),
                    None,
                    vec![],
                )?;
                self.signing_coordinates(&base).await?;
            }
            Key::Request(request_id)
        };
        // Another request can have got an unknown answer about the event since
        // the server was asked about it.
        if replay && let Some(uncertain) = self.uncertain(id) {
            return self.record(entry, uncertain).await;
        }
        let bytes = bytes.clone();
        let (key, bytes) = if replay {
            self.reissue(key, bytes)?
        } else {
            (key, bytes)
        };
        let bytes = self.sign_event(event.as_ref(), &entry, bytes)?;
        let reply = match self.exchange(key, bytes).await {
            Ok(reply) => reply,
            Err(e) if self.auto_reconnect => {
                let Some(mut next) = self.reopened_after(&*e, outage).await? else {
                    return Err(e);
                };
                if (needs_edits && !next.lock_edits) || !next.may_resend(self, &entry) {
                    return Err(e);
                }
                if let Some(result) = next.recover_call(&entry).await? {
                    *self = next;
                    return self.record(entry, result).await;
                }
                next.resolve_instances(&entry).await?;
                let (key, bytes) = next.reissue(key, entry.request.clone())?;
                let bytes = next.sign_event(event.as_ref(), &entry, bytes)?;
                let reply = next.exchange(key, bytes).await?;
                *self = next;
                reply
            }
            Err(e) => return Err(e),
        };
        let result = if event.is_some() || designation {
            let (frame, _) = FrameMessage::decode_batch(&reply)?;
            if let Ok((_, Some(generation))) =
                commonfabric_core_protocol::protocol::ServerMessage::decode_positioned(&reply)
            {
                self.generations
                    .lock()
                    .unwrap()
                    .insert(space_id, generation);
            }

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
        if result.json["status"] == "busy" {
            self.busy.lock().unwrap().insert(id);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(id: Id) -> Entry {
        Entry {
            sent_generation: None,
            client_event_id: id,
            deployment: String::new(),
            principal: String::new(),
            timestamp: now(),
            target: String::new(),
            verb: "save".into(),
            reserved: false,
            args: Json::Null,
            instances: vec![],
            branch: None,
            request: vec![0],
        }
    }

    fn settled(journal: &Journal, id: Id) -> Result<()> {
        let entry = pending(id);
        journal.publish_entry(&entry)?;
        Client::settle(journal, &entry, &mut json!({"status":"committed"}))
    }

    #[test]
    fn an_unrecorded_event_is_removed_only_on_request_and_never_over_a_receipt() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal(dir.path().to_owned());
        let entry = pending([1; 32]);
        journal.publish_entry(&entry)?;

        drop(journal.lock_unrecorded(&entry)?.unwrap());
        assert!(journal.holds([1; 32])?);
        assert!(matches!(
            journal.clear([1; 32]),
            Err(ClientError::JournalPending(_))
        ));

        // Settlement by another caller waits for the lock and then loses.
        let held = journal.lock_unrecorded(&entry)?.unwrap();
        std::thread::scope(|scope| {
            let settle = scope
                .spawn(|| Client::settle(&journal, &entry, &mut json!({"status":"committed"})));
            held.remove().unwrap();
            assert!(settle.join().unwrap().is_err());
        });
        assert!(!journal.holds([1; 32])?);
        assert!(fs::read_dir(dir.path())?.next().is_none());

        settled(&journal, [2; 32])?;
        let receipt = journal
            .lock_unrecorded(&journal.load([2; 32])?)?
            .err()
            .unwrap();
        assert_eq!(receipt["status"], "committed");
        assert!(journal.holds([2; 32])?);
        Ok(())
    }

    #[test]
    fn a_miss_is_certain_only_within_the_history_that_the_server_kept() {
        let miss = json!({"trimmed_before_ms":10,"generation":4,"journal_gap_gen":4});
        assert!(!uncertain_miss(&miss, Some(4), 10.0).unwrap());
        for (name, sent, created, changed) in [
            ("trimmed", Some(4), 9.0, json!({})),
            ("rolled back", Some(4), 10.0, json!({"generation":3})),
            (
                "gap",
                Some(4),
                10.0,
                json!({"generation":5,"journal_gap_gen":5}),
            ),
            ("unknown generation", None, 10.0, json!({})),
        ] {
            let mut miss = miss.clone();
            for (key, value) in changed.as_object().unwrap() {
                miss[key] = value.clone();
            }
            assert!(uncertain_miss(&miss, sent, created).unwrap(), "{name}");
        }
        assert!(uncertain_miss(&json!({"generation":4}), Some(4), 10.0).is_err());
    }

    #[test]
    fn a_request_that_reused_the_event_id_is_not_retired() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal(dir.path().to_owned());
        let mut entry = pending([1; 32]);
        journal.publish_entry(&entry)?;
        entry.request = vec![1];
        assert!(journal.lock_unrecorded(&entry).is_err());
        assert!(journal.holds([1; 32])?);
        Ok(())
    }

    #[test]
    fn rejects_an_oversized_file_before_reading_it() -> Result<()> {
        let mut file = tempfile::tempfile()?;
        file.set_len(MAX_JOURNAL_BYTES as u64 + 1)?;
        assert!(matches!(
            Journal::read_entry(&hex::encode([1; 32]), &file),
            Err(ClientError::Journal(_))
        ));
        assert_eq!(file.stream_position()?, 0);
        Ok(())
    }

    #[test]
    fn does_not_publish_an_entry_too_large_to_read() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal(dir.path().to_owned());
        let mut entry = pending([1; 32]);
        entry.request.resize(MAX_JOURNAL_BYTES, 0);
        assert!(journal.publish_entry(&entry).is_err());
        assert!(journal.list(true)?.is_empty());
        Ok(())
    }

    #[test]
    fn enforces_the_instance_limit_on_write() -> Result<()> {
        let mut entry = pending([1; 32]);
        entry.instances = vec![String::new(); MAX_INSTANCES];
        let mut bytes = Vec::new();
        entry.write(&mut bytes)?;
        assert_eq!(Entry::decode(&bytes).unwrap(), entry);
        entry.instances.push(String::new());
        assert!(entry.write(&mut io::sink()).is_err());
        Ok(())
    }

    #[test]
    fn rejects_excess_instances_in_an_otherwise_valid_entry() -> Result<()> {
        let mut bytes = Vec::new();
        pending([1; 32]).write(&mut bytes)?;
        // Replace the empty instance list with a count and empty strings.
        let args = b"\x04\0\0\0null";
        let prefix = bytes
            .strip_suffix(args)
            .unwrap()
            .strip_suffix(&[0; 4])
            .unwrap();
        let mut bytes = prefix.to_vec();
        let count = MAX_INSTANCES + 1;
        bytes.extend_from_slice(&(count as u32).to_le_bytes());
        bytes.resize(bytes.len() + 4 * count, 0);
        bytes.extend_from_slice(args);
        assert!(matches!(
            Entry::decode(&bytes),
            Err(commonfabric_core_protocol::Error::Limit)
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn pending_requests_reuse_the_published_key_and_repair_missing_or_damaged_keys() -> Result<()> {
        use std::os::unix::fs::MetadataExt;

        let dir = tempfile::tempdir()?;
        let journal = Journal(dir.path().to_owned());
        let signer = commonfabric_core_identity::SigningKey::from_seed(&[42; 32]);
        let key = signer.public_key();
        let path = dir.path().join(space_key_name(key));
        let publish = |id| -> Result<()> {
            let entry = pending([id; 32]);
            journal.publish_pending(&entry, Some(key))?;
            let reopened = Journal(dir.path().to_owned());
            assert_eq!(reopened.load(entry.client_event_id)?, entry);
            assert_eq!(fs::read(&path)?, key.as_slice());
            Ok(())
        };

        publish(1)?;
        let original = File::open(&path)?;
        publish(2)?;
        assert_eq!(original.metadata()?.ino(), path.metadata()?.ino());
        fs::remove_file(&path)?;
        publish(3)?;
        fs::write(&path, vec![0; key.len()])?;
        publish(4)?;
        Ok(())
    }

    #[test]
    fn journal_persists_the_original_request_bytes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal(dir.path().to_owned());
        let id = [7; 32];
        let entry = Entry {
            sent_generation: None,
            client_event_id: id,
            deployment: "deployment".into(),
            principal: "principal".into(),
            timestamp: u64::MAX,
            target: "target".into(),
            verb: "add".into(),
            reserved: true,
            args: json!({"field":"added"}),
            instances: vec!["one".into(), "two".into()],
            branch: Some(0),
            request: ClientMessage::DesignateRoot {
                client_event_id: id.to_vec(),
                space: vec![0xff; 32],
                instance: Some(vec![0x80; 32]),
            }
            .encode()?,
        };
        journal.publish_entry(&entry)?;
        let path = dir.path().join(format!("{}.entry", hex::encode(id)));
        let mut bytes = fs::read(&path)?;
        let mut payload = Reader::payload(bytes.strip_prefix(b"CFJR").unwrap());
        assert_eq!(blob(&mut payload).unwrap(), entry.request);
        assert_eq!(journal.load(id)?, entry);
        assert!(journal.publish_entry(&entry).is_err());
        assert!(matches!(
            Journal::read_entry(&hex::encode([8; 32]), &File::open(path)?),
            Err(ClientError::Journal(_))
        ));
        assert!(Entry::decode(&bytes[..bytes.len() - 1]).is_err());
        bytes.push(0);
        assert!(Entry::decode(&bytes).is_err());
        Ok(())
    }

    #[test]
    fn lists_binary_requests_while_preserving_legacy_reservations() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal(dir.path().to_owned());
        let id = [7; 32];
        let legacy = [8; 32];
        journal.publish_entry(&pending(id))?;
        fs::write(
            dir.path().join(format!("{}.json", hex::encode(legacy))),
            "{}",
        )?;
        for pending_only in [true, false] {
            let entries = journal.list(pending_only)?;
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0]["client_event_id"], hex::encode(id));
        }
        assert!(matches!(
            journal
                .publish_entry(&pending(legacy))
                .unwrap_err()
                .downcast_ref(),
            Some(ClientError::JournalAlreadyUsed(_))
        ));
        Ok(())
    }

    #[test]
    fn incompatible_journal_entries_keep_their_event_ids_reserved() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal(dir.path().to_owned());
        let id = [8; 32];
        fs::write(dir.path().join(format!("{}.json", hex::encode(id))), "{}")?;
        assert!(matches!(journal.load(id), Err(ClientError::Journal(_))));
        assert!(matches!(
            settled(&journal, id).unwrap_err().downcast_ref(),
            Some(ClientError::JournalAlreadyUsed(_))
        ));
        Ok(())
    }

    #[test]
    fn concurrent_pruners_skip_vanished_entries_and_count_each_removal_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal(dir.path().to_owned());
        for n in 0..8 {
            settled(&journal, [n; 32])?;
        }
        // Model a directory entry whose request is already gone at lock time.
        fs::remove_file(dir.path().join(format!("{}.entry", hex::encode([0; 32]))))?;
        let busy = journal.lock_entry(&hex::encode([1; 32]))?;
        let removed = std::thread::scope(|scope| -> ClientResult<_> {
            let other = scope.spawn(|| journal.prune_settled(Some(Duration::ZERO)));
            let count = journal.prune_settled(None)?;
            Ok(count + other.join().unwrap()?)
        })?;
        assert_eq!(removed, 6);
        drop(busy);
        assert_eq!(journal.prune_settled(None)?, 1);
        assert!(journal.list(false)?.is_empty());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_waiter_on_an_unlinked_request_cannot_lock_its_replacement() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let journal = Journal(dir.path().to_owned());
        let id = [1; 32];
        let name = hex::encode(id);
        settled(&journal, id)?;
        let vanished = journal.open_entry(&name)?;
        let stale = journal.open_entry(&name)?;
        journal.clear(id)?;
        vanished.lock()?;
        assert!(matches!(
            journal.check_locked(&name, &vanished),
            Err(ClientError::JournalUnknown(_))
        ));
        drop(vanished);
        settled(&journal, id)?;
        stale.lock()?;
        assert!(matches!(
            journal.check_locked(&name, &stale),
            Err(ClientError::JournalUnknown(_))
        ));
        assert_eq!(journal.prune_settled(None)?, 1);
        Ok(())
    }
}
