//! Retained output windows for native engine readers. Both the application
//! and deployment must opt in. A stored image cannot attest to a gesture.

use crate::{Address, Client, Credentials, Id, Json, Label, Read, Result, now, space};
use commonfabric_core_identity::{ReadDelegation, sha256, verify_chain};
use commonfabric_core_kernel::Atom;
use commonfabric_core_store::replica::{Database, Output, OutputChange, Withdrawal};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, SyncSender},
    },
};

#[cfg(feature = "engine")]
mod archives;
mod description;
pub(crate) use description::Discovery;
pub use description::StoredDescription;
mod frame;
#[cfg(feature = "engine")]
mod passive;
mod preload;
mod windows;
pub(crate) use frame::{Subscription, Tracking};
pub(crate) use windows::LiveOutput;
use windows::Windows;

/// The host withdraws the stored screen by this absolute time even offline.
pub struct StoredOutput {
    pub snapshot: Json,
    pub expires_ms: u64,
    lease: StoredLease,
}

impl StoredOutput {
    /// The lease protects this output until the final display closes.
    pub fn into_parts(self) -> (Json, StoredLease) {
        (self.snapshot, self.lease)
    }

    pub fn lease(&self) -> StoredLease {
        self.lease.clone()
    }
}

/// An inert screen remains valid only while the exact checked record exists.
#[derive(Clone)]
pub struct StoredLease {
    _window: Arc<LiveOutput>,
    version: commonfabric_core_store::replica::OutputVersion,
    expires_ms: u64,
}

impl StoredLease {
    pub fn expires_ms(&self) -> u64 {
        self.expires_ms
    }

    pub fn is_current(&self, replica: &Replica) -> bool {
        replica.database().is_ok_and(|db| {
            let time = now();
            time < self.expires_ms && db.contains(&self.version, time).unwrap_or(false)
        }) && !*replica.invalid.borrow()
            && now() < self.expires_ms
    }
}

/// Shared by the application's mounts for one authenticated reader.
#[derive(Clone)]
pub struct Replica {
    windows: Arc<Mutex<Windows>>,
    description: Arc<Mutex<Option<Arc<Discovery>>>>,
    deployment: Id,
    reader: Id,
    pub(crate) root: PathBuf,
    pub(crate) until: u64,
    db: Arc<Mutex<Database>>,
    login: Arc<Mutex<commonfabric_core_store::replica::LoginObserver>>,
    invalid: tokio::sync::watch::Sender<bool>,
    writer: SyncSender<Work>,
    ahead: Arc<tokio::sync::Semaphore>,
    #[cfg(feature = "engine")]
    archive: Arc<tokio::sync::Semaphore>,
}

#[derive(Clone)]
pub(crate) struct Hold {
    pub(crate) named: bool,
    ended: Retirement,
    checkpoint: u64,
    replica: Replica,
    space: Id,
    id: Id,
    lifetime: u64,
    #[cfg(feature = "engine")]
    layout: Option<Arc<passive::Layout>>,
}

// The ordered writer suppresses a duplicate report from the host only.
// A new subscription gets its own flag. Server refusals always take effect.
#[derive(Clone, Default)]
struct Retirement(Arc<std::sync::atomic::AtomicBool>);

impl Retirement {
    fn claim(&self) -> bool {
        !self.0.swap(true, std::sync::atomic::Ordering::Relaxed)
    }
}

enum Work {
    Description,
    #[cfg(feature = "engine")]
    Archive(Id, Vec<u8>, tokio::sync::OwnedSemaphorePermit),
    Windows,
    End(Id, Retirement),
    Frame(frame::Frame),
    Confirm(HoldKey, Json),
    #[cfg(feature = "engine")]
    Remove(Id, Option<Withdrawal>),
    Flush(mpsc::Sender<()>),
    Checkpoint(tokio::sync::oneshot::Sender<u64>),
    Retire,
}

struct HoldKey {
    checkpoint: u64,
    id: Id,
    space: Id,
    confirmed: u64,
    until: u64,
    preload: Option<(
        tokio::sync::oneshot::Sender<u64>,
        tokio::sync::OwnedSemaphorePermit,
    )>,
}

fn reader(credentials: &Credentials, grant: Option<&ReadDelegation>) -> Result<(Id, u64)> {
    let deployment = credentials
        .deployment
        .as_ref()
        .ok_or("Pin the replica's deployment")?;
    let time = now();
    let actor = verify_chain(
        &credentials.chain,
        credentials.signer.did(),
        credentials.scope.as_ref(),
        time,
        |_| false,
    )?;
    let until = match grant {
        Some(g) => actor.verify_reads_for(g, time, |_| false)?.expires,
        None => actor.expires.unwrap_or(u64::MAX),
    };
    let links = credentials
        .chain
        .iter()
        .map(|d| d.encode())
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let scope = credentials.scope.as_ref().map(|s| s.encode()).transpose()?;
    let reads_for = grant.map(|g| g.encode()).transpose()?;
    let digest = sha256(&serde_json::to_vec(&(
        "replica-v1",
        deployment.digest(),
        actor.principal.digest(),
        links,
        scope,
        reads_for,
    ))?);
    Ok((digest, until))
}

fn hold_id(address: &Address, args: &Json, options: &Read) -> Result<Id> {
    if !options.parameters.is_empty() {
        if !args.is_null() {
            return Err("Cannot mix named and encoded parameters".into());
        }
        return Ok(sha256(&serde_json::to_vec(&(
            "encoded-window-v1",
            address.to_string(),
            &options.parameters,
            options.count,
            options.after,
            &options.projection,
        ))?));
    }
    Ok(sha256(&serde_json::to_vec(&(
        address.to_string(),
        args,
        options.count,
        options.after,
        &options.projection,
    ))?))
}

// Only public output and absolute deadlines are eligible. The presence of
// any reader-specific, opaque or unresolved clause excludes the whole hold.
fn deadline(snapshot: &Json, mut until: u64) -> Option<u64> {
    let mut include = |value: &Json| -> Option<()> {
        let label: Label = serde_json::from_value(value.clone()).ok()?;
        if label.integrity.iter().any(|atom| {
            matches!(
                atom,
                commonfabric_core_kernel::IntegrityAtom::PolicyCertified {
                    enforcer: Some(Atom::Redacted { .. }),
                    ..
                }
            )
        }) {
            return None;
        }
        for clause in label.confidentiality {
            let [Atom::Expires(end)] = clause.as_slice() else {
                return None;
            };
            until = until.min(end.saturating_mul(1000));
        }
        Some(())
    };
    include(&snapshot["instanceExistence"])?;
    include(&snapshot["existence"])?;
    for row in snapshot["rows"].as_array()? {
        include(&row["existence"])?;
        for k in row["fields"].as_object()?.keys() {
            let labels = row["labels"][k].as_array()?;
            if labels.is_empty() {
                return None;
            }
            for label in labels {
                include(label)?;
            }
        }
    }
    Some(until)
}

fn withdrawal(space: Id, snapshot: &Json) -> Option<Withdrawal> {
    Some(Withdrawal {
        space,
        generation: snapshot["generation"].as_u64()?,
        position: snapshot["position"].as_u64()?,
        user_position: snapshot["userPosition"].as_u64(),
    })
}

fn prepare(hold: &HoldKey, mut snapshot: Json) -> Result<OutputChange> {
    let Some(generation) = snapshot["generation"].as_u64() else {
        return Ok(OutputChange::Withdraw(hold.id, None));
    };
    let Some(expires) = deadline(&snapshot, hold.until).filter(|end| *end > now()) else {
        return Ok(OutputChange::Withdraw(
            hold.id,
            withdrawal(hold.space, &snapshot),
        ));
    };
    // A persisted page is a new baseline. In particular no old removed
    // field, receipt, action token or session identifier survives as an edit.
    snapshot["edits"] = Json::Array(vec![]);
    snapshot["first"] = Json::Bool(true);
    snapshot["status"] = Json::String("stored".into());
    let output = Output {
        hold: hold.id,
        space: hold.space,
        generation,
        position: snapshot["position"]
            .as_u64()
            .ok_or("Missing window position")?,
        user_position: snapshot["userPosition"].as_u64(),
        confirmed: hold.confirmed,
        expires,
        bytes: serde_json::to_vec(&snapshot)?,
    };
    Ok(OutputChange::Install(output, hold.checkpoint))
}

fn confirm(db: &mut Database, hold: HoldKey, snapshot: Json) -> Result<()> {
    let change = prepare(&hold, snapshot)?;
    if let Some((done, permit)) = hold.preload
        && let OutputChange::Install(output, _) = change
    {
        let expires = output.expires;
        let installed = db.install_after(output, true, hold.checkpoint)?;
        drop(permit);
        if installed {
            let _ = done.send(expires);
        }
        Ok(())
    } else {
        db.publish_frame(vec![change])
    }
}

impl Replica {
    /// Transient errors leave the last delivery subject to its original
    /// expiry. They do not grant an extension or report a withdrawal.
    pub fn transient_read(error: &(dyn std::error::Error + 'static)) -> bool {
        crate::retry::busy_after(error).is_some()
            || error
                .downcast_ref::<crate::ClientError>()
                .is_some_and(|e| e.is_unreachable() || e.is_timeout())
    }

    /// Opens the reader's copy before connecting. The host supplies a
    /// separate device key and a directory in private application storage.
    pub fn open(
        base: &Path,
        credentials: &Credentials,
        reads_for: Option<&ReadDelegation>,
        key: Id,
        budget: u64,
    ) -> Result<Self> {
        let (reader, until) = reader(credentials, reads_for)?;
        let root = base.join(hex::encode(reader));
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&root)?;
        let metadata = root.symlink_metadata()?;
        if !metadata.is_dir() {
            return Err("Expected private replica directory".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o077 != 0 {
                return Err("Expected private replica directory".into());
            }
        }
        let db = Database::open(&root.join("outputs.sqlite3"), reader, key, budget)?;
        let login = Arc::new(Mutex::new(db.observe_login()?));
        let db = Arc::new(Mutex::new(db));
        let invalid = tokio::sync::watch::Sender::new(false);
        // Reserve room for a preload, a coalesced window update, discovery
        // and one bounded plan archive.
        let (writer, rx) = mpsc::sync_channel(8 + 4);
        let description = Arc::new(Mutex::new(None::<Arc<Discovery>>));
        let pending = description.clone();
        let windows = Arc::new(Mutex::new(Windows::default()));
        let changes = windows.clone();
        let store = db.clone();
        let retired = invalid.clone();
        std::thread::Builder::new()
            .name("fabric-output".into())
            .spawn(move || {
                while let Ok(work) = rx.recv() {
                    let lock = || store.lock().map_err(|_| "Replica unavailable");
                    let result: Result<()> = (|| {
                        if *retired.borrow() {
                            return Err("Replica retired".into());
                        }
                        Windows::publish(&changes, &store, matches!(work, Work::Windows))?;
                        match work {
                            Work::Description => {
                                // A busy store can skip optional metadata. A
                                // dropped output or withdrawal is different.
                                let current = pending.lock().unwrap().take();
                                if let Some(discovery) = current {
                                    let _ = discovery.save(&store);
                                }
                                Ok(())
                            }
                            #[cfg(feature = "engine")]
                            Work::Archive(root, bytes, _permit) => {
                                let _ = lock()?.try_save_archive(root, bytes);
                                Ok(())
                            }
                            Work::Windows => Ok(()),
                            Work::Frame(frame) => {
                                // Decoding the message and checking labels must not
                                // contend with readers of the SQLite connection.
                                let changes = frame.changes()?;
                                if changes.is_empty() {
                                    return Ok(());
                                }
                                lock()?.publish_frame(changes)
                            }
                            Work::Confirm(key, snapshot) => confirm(&mut *lock()?, key, snapshot),
                            Work::End(id, ended) => {
                                if ended.claim() {
                                    lock()?.withdraw(id, None)?;
                                }
                                Ok(())
                            }
                            #[cfg(feature = "engine")]
                            Work::Remove(id, version) => lock()?.withdraw(id, version),
                            Work::Checkpoint(ack) => {
                                let _ = ack.send(lock()?.checkpoint()?);
                                Ok(())
                            }
                            Work::Flush(ack) => {
                                let _ = ack.send(());
                                Ok(())
                            }
                            Work::Retire => Err("Replica retired".into()),
                        }
                    })();
                    if result.is_err() || *retired.borrow() {
                        retired.send_replace(true);
                        let _ = Database::retire_when_idle(&store, || {
                            std::thread::sleep(std::time::Duration::from_millis(50));
                        });
                        return;
                    }
                }
            })?;
        Ok(Self {
            windows,
            description,
            login,
            deployment: credentials
                .deployment
                .as_ref()
                .ok_or("Missing deployment")?
                .digest(),
            reader,
            root,
            until,
            db,
            invalid,
            writer,
            ahead: Arc::new(tokio::sync::Semaphore::new(1)),
            #[cfg(feature = "engine")]
            archive: Arc::new(tokio::sync::Semaphore::new(1)),
        })
    }

    /// Check the identity of this login even if the deployment declined
    /// output retention. Poll on a worker while a native session is open.
    pub fn login_present(&self) -> Result<bool> {
        Ok(self.login_revision()?.is_some())
    }

    pub(crate) fn login_revision(&self) -> Result<Option<i64>> {
        self.login
            .lock()
            .map_err(|_| "Login observer unavailable")?
            .revision()
    }

    /// Reports local retirement without touching SQLite. A false result
    /// cannot establish that a stored record is still authorized.
    pub fn locally_retired(&self) -> bool {
        *self.invalid.borrow() || now() >= self.until
    }

    /// True after revocation, sign-out, or failed durable storage.
    pub fn is_invalid(&self) -> bool {
        if *self.invalid.borrow() {
            return true;
        }
        if now() >= self.until
            || !self
                .db
                .lock()
                .ok()
                .is_some_and(|db| db.active().unwrap_or(false))
        {
            self.revoke();
            return true;
        }
        false
    }

    /// Wakes any reader of this replica, including a reader that starts
    /// waiting after sign-out.
    pub async fn invalidated(&self) {
        let mut signal = self.invalid.subscribe();
        // The local watch wakes immediately. Another process commits
        // revocation in SQLite and cannot notify this process's watch.
        while !*signal.borrow() {
            let replica = self.clone();
            tokio::select! {
                _ = signal.changed() => return,
                closed = tokio::task::spawn_blocking(move || replica.is_invalid()) => {
                    if closed.unwrap_or(true) { return; }
                }
            }
            tokio::select! {
                _ = signal.changed() => return,
                _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => (),
            }
        }
    }

    /// Loads a complete stored observation with no discovery or socket I/O.
    pub fn load(
        &self,
        address: &Address,
        args: &Json,
        options: &Read,
    ) -> Result<Option<StoredOutput>> {
        self.load_id(hold_id(address, args, options)?, None)
    }

    fn load_id(&self, id: Id, window: Option<(u32, u32)>) -> Result<Option<StoredOutput>> {
        if self.is_invalid() {
            return Ok(None);
        }
        let (bytes, version, claim) = {
            let mut db = self.database()?;
            let Some((bytes, version)) = db.load_mounted(id, now())? else {
                return Ok(None);
            };
            (bytes, version, Arc::new(LiveOutput::mounted(self, id)))
        };
        let mut snapshot: Json = serde_json::from_slice(&bytes)?;
        let Some(expires_ms) =
            deadline(&snapshot, self.until.min(version.expires())).filter(|end| *end > now())
        else {
            return Ok(None);
        };
        snapshot
            .as_object_mut()
            .ok_or("Invalid retained window")?
            .remove("projection");
        if let Some((offset, count)) = window
            && !preload::select(&mut snapshot, offset, count)?
        {
            return Ok(None);
        }
        // Reconstruct a first delivery from the ordered, complete image.
        let mut edits = Vec::new();
        for (index, row) in snapshot["rows"]
            .as_array()
            .ok_or("Missing rows")?
            .iter()
            .enumerate()
        {
            let mut update = row.clone();
            update["view"] = snapshot["view"].clone();
            update["slot"] = snapshot["slot"].clone();
            update["op"] = "update".into();
            update["removed"] = Json::Array(vec![]);
            edits.push(
                serde_json::json!({"op":"place","at":index,"address":row["address"],
                "view":snapshot["view"], "slot":snapshot["slot"]}),
            );
            edits.push(update);
        }
        snapshot["edits"] = Json::Array(edits);
        if self.is_invalid() || expires_ms <= now() {
            return Ok(None);
        }
        Ok(Some(StoredOutput {
            snapshot,
            lease: StoredLease {
                _window: claim,
                version,
                expires_ms,
            },
            expires_ms,
        }))
    }

    /// Waits for all preceding writes. Intended for orderly shutdown or tests.
    pub fn flush(&self) -> Result<()> {
        let (ack, rx) = mpsc::channel();
        self.writer
            .send(Work::Flush(ack))
            .map_err(|_| "Replica unavailable")?;
        rx.recv().map_err(|_| "Replica unavailable".into())
    }

    /// Retires every writer in this generation and removes all output
    /// windows. On sign-out the application also removes the device key.
    pub fn erase(&self) -> Result<()> {
        self.invalid.send_replace(true);
        let result = self.db.lock().map_err(|_| "Replica unavailable")?.clear();
        let _ = self.writer.try_send(Work::Retire);
        result
    }

    /// Revoke output handles while preserving unsettled events for this reader.
    pub fn withdraw(&self) -> Result<()> {
        self.invalid.send_replace(true);
        let result = self.db.lock().map_err(|_| "Replica unavailable")?.retire();
        let _ = self.writer.try_send(Work::Retire);
        result
    }

    pub(crate) fn revoke(&self) {
        self.invalid.send_replace(true);
        let _ = self.writer.try_send(Work::Retire);
    }

    fn queue(&self, work: Work) {
        if !*self.invalid.borrow() && self.writer.try_send(work).is_err() {
            // A dropped withdrawal could leave an old page visible.
            self.revoke();
        }
    }

    pub(crate) fn database(&self) -> Result<std::sync::MutexGuard<'_, Database>> {
        if *self.invalid.borrow() || now() >= self.until {
            return Err("Replica is no longer available".into());
        }
        self.db.lock().map_err(|_| "Replica unavailable".into())
    }

    pub(crate) fn permit_lifetime(&self, lifetime_ms: Option<u64>) -> Result<bool> {
        let Some(lifetime) = lifetime_ms else {
            return Ok(false);
        };
        self.db
            .lock()
            .map_err(|_| "Replica unavailable")?
            .permit_lifetime(lifetime)
    }

    pub(crate) fn matches(
        &self,
        credentials: &Credentials,
        grant: Option<&ReadDelegation>,
    ) -> Result<bool> {
        Ok(self.reader == reader(credentials, grant)?.0)
    }
}

impl Hold {
    pub(crate) async fn new(
        client: &Client,
        address: &Address,
        args: &Json,
        options: &Read,
    ) -> Result<Option<Self>> {
        let Some((replica, lifetime)) = client.output_replica() else {
            return Ok(None);
        };
        // Never hold up a live read for another writer. A missed checkpoint
        // cannot override a refusal, even if the read is otherwise eligible.
        let db = replica.db.clone();
        let checkpoint = tokio::task::spawn_blocking(move || db.try_lock().ok()?.checkpoint().ok())
            .await
            .ok()
            .flatten()
            .unwrap_or(0);
        Ok(Some(Self {
            checkpoint,
            replica,
            lifetime,
            #[cfg(feature = "engine")]
            layout: None,
            id: hold_id(address, args, options)?,
            named: options.parameters.is_empty(),
            ended: Default::default(),
            space: space(address)?,
        }))
    }

    pub(crate) async fn resume(&self) -> Option<crate::read::Retained> {
        let hold = self.clone();
        tokio::task::spawn_blocking(move || {
            // A busy writer must never delay a live subscription.
            let replica = &hold.replica;
            if *replica.invalid.borrow() {
                return None;
            }
            let (bytes, expires) = replica
                .db
                .try_lock()
                .ok()?
                .try_resume(hold.id, now())
                .ok()??;
            let state: Json = serde_json::from_slice(&bytes).ok()?;
            if deadline(&state, replica.until.min(expires))? <= now() {
                return None;
            }
            Some(crate::read::Retained {
                generation: state["generation"].as_u64()?,
                positions: commonfabric_core_protocol::protocol::Positions {
                    space: state["position"].as_u64()?,
                    user: state["userPosition"].as_u64(),
                },
                projection: hex::decode(state["projection"].as_str()?).ok()?,
                plan: commonfabric_core_ir::plan::PlanHash(
                    hex::decode(state["plan"].as_str()?).ok()?.try_into().ok()?,
                ),
                address: state["address"].as_str()?.into(),
            })
        })
        .await
        .ok()?
    }

    fn key(&self) -> HoldKey {
        let confirmed = now();
        HoldKey {
            checkpoint: self.checkpoint,
            id: self.id,
            space: self.space,
            confirmed,
            until: self
                .replica
                .until
                .min(confirmed.saturating_add(self.lifetime)),
            preload: None,
        }
    }

    pub(crate) fn record(&self, snapshot: &Json) {
        self.record_owned(snapshot.clone());
    }

    pub(crate) fn record_owned(&self, snapshot: Json) {
        self.replica.queue(Work::Confirm(self.key(), snapshot));
    }

    pub(crate) fn open_failed(&self, error: &crate::ClientError) {
        if error.is_not_found() || error.is_refused() {
            self.remove();
        }
    }

    // The writer withdraws a failed transfer before the replacement
    // subscribes. Its checkpoint must include that withdrawal. A busy
    // writer can cost a cache hit, but cannot delay the live retry.
    pub(crate) async fn recover(&mut self) {
        self.restart();
        let (ack, ready) = tokio::sync::oneshot::channel();
        let _ = self.replica.writer.try_send(Work::Checkpoint(ack));
        self.checkpoint = tokio::time::timeout(std::time::Duration::from_millis(100), ready)
            .await
            .ok()
            .and_then(|result| result.ok())
            .unwrap_or(0);
    }

    // Busy replaces a subscription. A delayed host callback keeps its
    // original token, including when it is already in the writer queue.
    pub(crate) fn restart(&mut self) {
        self.ended.claim();
        self.ended = Retirement::default();
    }

    // Either the session ends the subscription in its frame or the
    // caller observes a permanent local failure. A delayed caller must
    // never repeat a withdrawal after another subscription has opened.
    pub(crate) fn remove(&self) {
        if !self.ended.0.load(std::sync::atomic::Ordering::Relaxed) {
            self.replica.queue(Work::End(self.id, self.ended.clone()));
        }
    }
}

#[cfg(test)]
mod tests;
