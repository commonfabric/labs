//! The connector owns bytes and pending charges outside space backups.
//! All accesses run under the space writer turn, including collection.

use super::{
    CreationPolicy, Peer, SpaceId,
    application::exports::Isolated,
    create::{Live, Shared, Turn},
    views::Demand,
};
use crate::{
    HostResult,
    auth::hex,
    http::LookupPool,
    lifecycle::now,
    protocol::{Dictionaries, ReadOptions, SubscribeMessage},
};
use commonfabric_core_exec::{Datum, Value, space_instance::PrincipalId};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::{IntegrityAtom, Label, LabelDictionary};
use commonfabric_core_store::{
    binding::Store,
    members::Role,
    schema::{BlobRef, Upload},
};
use hmac::Mac;
use rusqlite::{Connection, params};
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    rc::Rc,
    sync::Arc,
};

/// The delay after which files are collected again, if something else held the
/// space or its files.
const COLLECTION_RETRY_MS: u64 = 1000;

pub(crate) struct Delivery {
    pub request: SubscribeMessage,
    pub file: BlobRef,
    pub hash: commonfabric_core_ir::plan::PlanHash,
}

/// The engine distinguishes a page waiting for a wish from one that
/// no longer shows the file at the requested location.
pub(crate) enum Rechecked {
    Released(BlobRef),
    Unavailable,
    Missing,
}

/// What one attempt to fetch a file received from the place it names.
#[derive(Debug)]
pub(super) enum Fetched {
    File {
        media_type: String,
        bytes: Vec<u8>,
    },

    /// The value could not be read without a turn of each of these spaces.
    Needs(BTreeSet<SpaceId>),

    /// The value cannot be read now, but a later request might succeed.
    Unavailable,

    Refused,
}

/// Where a page shows the file that it asks for.
#[derive(Clone)]
pub(crate) struct Location {
    pub instance: SpaceId,
    pub view: u32,
    pub row: SpaceId,
    pub column: u32,
    pub path: Vec<u32>,

    /// The file, if the page can have computed the view. The server did not send
    /// the view then, and looks for the file in what the page computes from.
    pub file: Option<Reference>,
}

/// The name of a file in a request.
#[derive(Clone)]
pub(crate) struct Reference {
    pub space: SpaceId,
    pub hash: [u8; 32],
    pub media_type: String,
}

impl Reference {
    pub fn names(&self, file: &BlobRef) -> bool {
        self.space == file.space && self.hash == file.hash && self.media_type == file.media_type
    }
}

/// Whether the peer has a role that reads in the space of `live` now.
fn may_read(live: &Live, peer: &Peer) -> bool {
    peer.verified.live(now()).is_ok()
        && peer.active()
        && peer.read_access(live).is_some_and(|role| role.can_read())
}

/// The spaces of the files that the peer was sent at `at`.
fn sent_from(
    live: &Live,
    peer: &Peer,
    at: &Location,
    delivered: Option<&Delivery>,
) -> BTreeSet<SpaceId> {
    let demands = live
        .subscribers
        .get(&peer.id)
        .into_iter()
        .flat_map(|watcher| &watcher.demands)
        .filter_map(|(&sub, demand)| Some(demand.application.as_ref()?.file(sub, at)?.space));
    demands.chain(delivered.map(|d| d.file.space)).collect()
}

fn stored(live: &Live, file: &BlobRef) -> Option<Vec<u8>> {
    let bytes = connector(live.core.store())
        .ok()?
        .query_row(
            "SELECT bytes FROM files WHERE hash=? AND length(bytes)=?",
            (file.hash, file.size),
            |r| r.get::<_, Vec<u8>>(0),
        )
        .ok()?;
    (content_hash(&bytes) == file.hash).then_some(bytes)
}

fn connector(store: &Store) -> HostResult<Connection> {
    let db = Connection::open(store.path().with_file_name("files.sqlite"))?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS files(hash BLOB PRIMARY KEY, bytes BLOB NOT NULL) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS pending(id BLOB PRIMARY KEY, principal BLOB NOT NULL,
        hash BLOB NOT NULL, size INTEGER NOT NULL, expires INTEGER NOT NULL) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS pending_actor ON pending(principal);
        CREATE INDEX IF NOT EXISTS pending_hash ON pending(hash);
        CREATE TABLE IF NOT EXISTS reader_uploads(id BLOB PRIMARY KEY) WITHOUT ROWID;")?;
    Ok(db)
}

/// What a receipt's code covers. A record starts with a space's identifier,
/// so no record of an upload equals one that starts with the words below.
fn record(actor: PrincipalId, file: &BlobRef, dates: &[u8], from_address: bool) -> Vec<u8> {
    let origin: &[u8] = if from_address {
        b"picture-address\0"
    } else {
        b""
    };
    [
        origin,
        file.space.as_slice(),
        &actor.0,
        &file.hash,
        &file.size.to_le_bytes(),
        dates,
        file.media_type.as_bytes(),
    ]
    .concat()
}

fn store_file(
    store: &Store,
    policy: &CreationPolicy,
    (actor, role): (PrincipalId, Role),
    file: &BlobRef,
    bytes: &[u8],
    from_address: bool,
    time: u64,
) -> HostResult<Option<Vec<u8>>> {
    if policy.max_file_bytes == 0
        || bytes.len() > policy.max_file_bytes
        || policy.upload_lifetime_ms == 0
    {
        return Ok(None);
    }
    let expires = time
        .checked_add(policy.upload_lifetime_ms)
        .ok_or("Upload expiry overflow")?;
    let mut code = [time.to_le_bytes(), expires.to_le_bytes()].concat();
    let mac = store
        .space_identity()?
        .upload_code(&record(actor, file, &code, from_address));
    code.extend(mac.finalize().into_bytes());
    let id = content_hash(&code);
    let mut db = connector(store)?;
    let tx = db.transaction()?;
    let mut total = file.size;
    {
        // A reader's charge lasts while a row holds the receipt. Counting by
        // receipt makes the answer independent of other people's copies.
        let mut query = tx.prepare(
            "SELECT id,size,expires,id IN reader_uploads FROM pending WHERE principal=? AND id<>?",
        )?;
        for item in query.query_map(params![actor.0, id], |r| {
            Ok((
                r.get::<_, [u8; 32]>(0)?,
                r.get::<_, u64>(1)?,
                r.get::<_, u64>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })? {
            let (claim, size, until, reader) = item?;
            let charge = if store.file_claimed(&claim)? {
                reader && !store.file_retired(&claim)?
            } else {
                until > time
            };
            if charge {
                total = total.saturating_add(size);
            }
        }
    }
    if total > policy.max_pending_file_bytes {
        return Ok(None);
    }
    tx.execute(
        "INSERT OR IGNORE INTO files VALUES(?,?)",
        (file.hash, bytes),
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO pending VALUES(?,?,?,?,?)",
        params![id, actor.0, file.hash, file.size, expires],
    )?;
    if !role.can_write() {
        tx.execute("INSERT OR IGNORE INTO reader_uploads VALUES(?)", [id])?;
    }
    tx.commit()?;
    Ok(Some(code))
}

fn verify(
    store: &Store,
    actor: PrincipalId,
    file: &BlobRef,
    receipt: &[u8],
    time: u64,
) -> Option<Upload> {
    let (dates, code) = receipt.split_first_chunk::<16>()?;
    let received_at = u64::from_le_bytes(dates[..8].try_into().ok()?);
    let expires = u64::from_le_bytes(dates[8..].try_into().ok()?);
    if time < received_at || time >= expires || file.space != store.space_genesis().ok()??.space_id
    {
        return None;
    }
    let identity = store.space_identity().ok()?;
    let from_address = [false, true].into_iter().find(|&from_address| {
        identity
            .upload_code(&record(actor, file, dates, from_address))
            .verify_slice(code)
            .is_ok()
    })?;
    let id = content_hash(receipt);
    if store.file_retired(&id).ok()? {
        return None;
    }
    connector(store)
        .ok()?
        .query_row("SELECT 1 FROM files WHERE hash=?", [file.hash], |_| Ok(()))
        .ok()?;
    Some(Upload {
        id,
        received_at,
        from_address,
    })
}

/// Only this transition turns untrusted event data into a storable file.
/// `author` is the claim for whoever uploaded it, which is not the principal
/// when a delegate did.
/// RULING-PENDING(LABEL-105) The name keeps its ordinary argument label.
pub(crate) fn admit(
    datum: &mut Datum,
    (actor, author): (PrincipalId, Option<&IntegrityAtom>),
    store: Option<&Store>,
    labels: &mut LabelDictionary,
) -> Option<()> {
    let mut child = |d: &mut Datum| admit(d, (actor, author), store, labels);
    match Rc::make_mut(&mut datum.value) {
        Value::Record(fields) => fields.values_mut().try_for_each(child),
        Value::Array(items) | Value::Set(items) => items.iter_mut().try_for_each(child),
        Value::Map(items) => items
            .iter_mut()
            .flat_map(|(k, v)| [k, v])
            .try_for_each(child),
        Value::Some(d) | Value::Union { payload: d, .. } => child(d),
        Value::Upload(input) => {
            let (mut file, code) = *input.clone();
            file.upload = Some(Box::new(verify(store?, actor, &file, &code, now())?));
            let mut label = Label {
                confidentiality: labels
                    .resolve(&datum.label)
                    .ok()?
                    .confidentiality()
                    .to_vec(),
                integrity: author
                    .cloned()
                    .into_iter()
                    .chain([commonfabric_core_exec::runtime::file_evidence(&file)?])
                    .collect(),
            };
            label.integrity.sort();
            *datum = Datum::new(Value::Blob(Box::new(file)), labels.intern(label).ok()?);
            Some(())
        }
        Value::Blob(_) => None,
        _ => Some(()),
    }
}

fn upload_role(peer: &Peer, live: &Live) -> Option<Role> {
    peer.verified.live(now()).ok()?;
    peer.access(live).filter(|role| role.can_read())
}

impl Shared {
    /// Whether the server may download a file for `peer` from an address that
    /// `peer` gave. The address of an agent can hold what the agent has read.
    /// The server does not know that, and the agent's tool checks it, as it does
    /// for text (EFFECT-76, AGENT-56).
    pub(crate) fn may_download(&self, mut turn: Turn, peer: &Peer) -> HostResult<bool> {
        let id = turn.id;
        self.wake_as(&mut turn.slot, id, peer, None)?;
        Ok(turn
            .slot
            .live
            .as_ref()
            .and_then(|live| upload_role(peer, live))
            .is_some())
    }

    pub(crate) fn upload(
        &self,
        mut turn: Turn,
        peer: &Peer,
        media_type: String,
        bytes: &[u8],
        from_address: bool,
    ) -> HostResult<Option<Result<serde_json::Value, ()>>> {
        let id = turn.id;
        self.wake_as(&mut turn.slot, id, peer, None)?;
        let Some(live) = turn.slot.live.as_ref() else {
            return Ok(None);
        };
        let Some(role) = upload_role(peer, live) else {
            return Ok(None);
        };
        let file = BlobRef {
            space: turn.id,
            hash: content_hash(bytes),
            size: bytes.len() as u64,
            media_type,
            upload: None,
        };
        let jobs = self.root.join("file-jobs");
        std::fs::create_dir_all(&jobs)?;
        // The marker survives a restart. The live sweeper receives the
        // deadline directly while the writer still owns this space.
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(jobs.join(hex(&turn.id)))?;
        let staged = now();
        let stored = store_file(
            live.core.store(),
            &self.policy,
            (peer.session.principal, role),
            &file,
            bytes,
            from_address,
            staged,
        )?;
        let Some(code) = stored else {
            return Ok(Some(Err(())));
        };
        self.schedule_file_collection(
            turn.id,
            staged
                .saturating_add(self.policy.upload_lifetime_ms)
                .saturating_add(self.policy.file_retention_ms),
        );
        turn.finish_permit()?;
        Ok(Some(Ok(
            serde_json::json!({"hash":hex(&file.hash),"mediaType":file.media_type,"size":file.size,"receipt":hex(&code)}),
        )))
    }

    /// Returns the media type and the bytes of the file at `at` in the page's
    /// `space`, or `None` if the peer may not have it. An error means that a
    /// later request can succeed.
    ///
    /// The value can read other spaces. An attempt that lacks one of them names
    /// it, and the next attempt takes its turn as well. An attempt that names
    /// no further space ends the read.
    pub(crate) async fn read_file(
        self: &Arc<Self>,
        lookups: &LookupPool,
        space: SpaceId,
        peer: Arc<Peer>,
        at: Location,
    ) -> Option<Result<(String, Vec<u8>), ()>> {
        const ATTEMPTS: usize = 4;
        let at = Arc::new(at);
        let mut spaces = BTreeSet::from([space]);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        for _ in 0..ATTEMPTS {
            let turns = tokio::time::timeout_at(deadline, self.ordered_turns(&spaces));
            let Ok(Some(mut turns)) = turns.await else {
                break;
            };
            let (shared, peer, at) = (self.clone(), peer.clone(), at.clone());
            let fetched = lookups
                .lookup(move || {
                    let mut turn = turns.remove(&space).expect("page turn");
                    shared.fetch(&mut turn, turns, &peer, &at)
                })
                .await
                .ok()?;
            match fetched {
                Fetched::File { media_type, bytes } => return Some(Ok((media_type, bytes))),
                Fetched::Refused => return None,
                Fetched::Needs(more) if !more.is_subset(&spaces) => spaces.extend(more),
                Fetched::Needs(_) | Fetched::Unavailable => break,
            }
        }
        Some(Err(()))
    }

    /// Opens a page or one of its file sources for a peer who can read it.
    fn file_space<'a>(&self, turn: &'a mut Turn, peer: &Peer) -> HostResult<Option<&'a Live>> {
        self.wake_as(&mut turn.slot, turn.id, peer, None)?;
        Ok(turn
            .slot
            .live
            .as_deref()
            .filter(|live| may_read(live, peer)))
    }

    /// Evaluates the value at `at` for the peer and reads the file it holds,
    /// which can belong to another space (EFFECT-59). `sources` are the turns
    /// that the caller holds besides `turn`.
    pub(super) fn fetch(
        &self,
        turn: &mut Turn,
        mut sources: BTreeMap<SpaceId, Turn>,
        peer: &Peer,
        at: &Location,
    ) -> Fetched {
        #[cfg(any(test, debug_assertions))]
        let _turn = super::remote::Active::enter();
        let id = turn.id;
        let live = match self.file_space(turn, peer) {
            Ok(Some(live)) => live,
            Ok(None) => return Fetched::Refused,
            Err(_) => return Fetched::Unavailable,
        };
        let delivered = live
            .engine
            .as_ref()
            .and_then(|engine| engine.delivered_file(peer, at));
        // The evaluation and the read below use one turn of the file's space,
        // so no change of a role, a label or a row there can come between.
        let mut readable = BTreeSet::new();
        let mut missing = BTreeSet::new();
        for space in sent_from(live, peer, at, delivered.as_ref()) {
            if space == id {
                readable.insert(space);
                continue;
            }
            // Another server's space has no files here.
            if self.elsewhere(space) {
                continue;
            }
            let turn = match sources.entry(space) {
                Entry::Occupied(turn) => turn.into_mut(),
                Entry::Vacant(place) => match self.available(space) {
                    Ok(turn) => place.insert(turn),
                    Err(_) => {
                        missing.insert(space);
                        continue;
                    }
                },
            };
            match self.file_space(turn, peer) {
                Ok(Some(_)) => {
                    readable.insert(space);
                }
                Ok(None) => {}
                Err(_) => {
                    missing.insert(space);
                }
            }
        }
        if !missing.is_empty() {
            return Fetched::Needs(missing);
        }
        if readable.is_empty() {
            return Fetched::Refused;
        }
        let mut checked = Rechecked::Missing;
        if let Some(delivery) = delivered.filter(|d| readable.contains(&d.file.space)) {
            let mut needed = BTreeSet::new();
            let result = turn.slot.update(|live| {
                let (live, file) =
                    live.check_file(peer, at.clone(), delivery, &mut sources, &mut needed)?;
                checked = file;
                Ok(live)
            });
            if result.is_err() {
                return Fetched::Unavailable;
            }
            if !needed.is_empty() {
                needed.retain(|&space| !self.elsewhere(space));
                return if needed.is_empty() {
                    Fetched::Unavailable
                } else {
                    Fetched::Needs(needed)
                };
            }
        }
        let Some(live) = turn.slot.live.as_deref() else {
            return Fetched::Unavailable;
        };
        let _isolated = Isolated::new(&live.notes, &[]);
        live.notes.sources.replace(sources);
        let notes = &live.notes;
        let file = match checked {
            Rechecked::Released(file) => Some(file),
            Rechecked::Unavailable => return Fetched::Unavailable,
            Rechecked::Missing => self.evaluate(live, id, peer, at),
        };
        let Some(file) = file else {
            let mut lacking = notes.busy_sources.take();
            let remote = notes.remote.borrow();
            lacking.extend(remote.lacking.union(&remote.closed));
            if lacking.is_empty() {
                return Fetched::Refused;
            }
            // The page can show a server that does not answer beside the file.
            // The turns of the spaces here can then be enough.
            lacking.retain(|&space| !self.elsewhere(space));
            return if lacking.is_empty() {
                Fetched::Unavailable
            } else {
                Fetched::Needs(lacking)
            };
        };
        if !readable.contains(&file.space) {
            return Fetched::Refused;
        }
        let bytes = if file.space == id {
            stored(live, &file)
        } else {
            let sources = notes.sources.borrow();
            let Some(turn) = sources.get(&file.space) else {
                return Fetched::Unavailable;
            };
            turn.slot.live.as_ref().and_then(|live| stored(live, &file))
        };
        bytes.map_or(Fetched::Refused, |bytes| Fetched::File {
            media_type: file.media_type,
            bytes,
        })
    }

    fn evaluate(&self, live: &Live, space: SpaceId, peer: &Peer, at: &Location) -> Option<BlobRef> {
        let verify = |request: SubscribeMessage, branch, sent: &BlobRef| {
            let mut fresh =
                Demand::new(live, peer, &request, &ReadOptions::default(), branch, None)?;
            fresh.release(
                live,
                peer,
                request.sub_id,
                &mut Dictionaries::default(),
                false,
            )?;
            let current = fresh.application.as_ref()?.file(request.sub_id, at)?;
            (current == sent).then(|| current.clone())
        };
        live.subscribers.get(&peer.id).and_then(|watcher| {
            watcher.demands.iter().find_map(|(&sub, demand)| {
                let sent = demand.application.as_ref()?.file(sub, at)?;
                let request = SubscribeMessage {
                    sub_id: sub,
                    request_id: demand.request,
                    space: space.to_vec(),
                    instance: at.instance.to_vec(),
                    view: demand.view,
                    parameters: demand.parameters.clone(),
                    window: demand.window.clone(),
                    held_plan_hashes: vec![],
                    positions: None,
                    include_changes: false,
                    session_values: vec![],
                };
                verify(request, demand.branch, sent)
            })
        })
    }

    fn schedule_file_collection(&self, id: SpaceId, deadline: u64) {
        self.file_deadlines
            .lock()
            .unwrap()
            .entry(id)
            .and_modify(|at| *at = (*at).min(deadline))
            .or_insert(deadline);
        if let Some(signal) = self.parking_signal() {
            let _ = signal.try_send(());
        }
    }

    pub(super) fn collect_files(&self) -> HostResult<()> {
        let root = self.root.join("file-jobs");
        if !root.try_exists()? {
            return Ok(());
        }
        for job in std::fs::read_dir(root)? {
            let job = job?;
            let Some(id) = crate::auth::decode_hex(&job.file_name().to_string_lossy()) else {
                continue;
            };
            let Ok(mut turn) = self.available(id) else {
                continue;
            };
            // A fenced space keeps its job and must not hold up the others.
            if turn.slot.fenced() {
                continue;
            }
            let time = now();
            if turn.slot.live.is_none()
                && self
                    .file_deadlines
                    .lock()
                    .unwrap()
                    .get(&id)
                    .is_some_and(|next| *next > time)
            {
                continue;
            }
            let retry = time.saturating_add(COLLECTION_RETRY_MS);
            if turn.slot.wake(self, id).is_err() {
                if !turn.slot.fenced() {
                    self.file_deadlines.lock().unwrap().insert(id, retry);
                }
                continue;
            }
            if let Some(live) = &turn.slot.live {
                let next = collect(live.core.store(), self.policy.file_retention_ms, time);
                let next = turn.slot.fence_failed(next).unwrap_or(retry);
                if !turn.slot.fenced() {
                    self.file_deadlines.lock().unwrap().insert(id, next);
                }
            } else {
                std::fs::remove_file(job.path())?;
            }
        }
        Ok(())
    }
}

fn collect(store: &Store, retention: u64, time: u64) -> HostResult<u64> {
    let mut db = connector(store)?;
    let tx = db.transaction()?;
    let cutoff = time.saturating_sub(retention);
    let mut next = u64::MAX;
    {
        let mut query = tx.prepare("SELECT id,expires,id IN reader_uploads FROM pending")?;
        let receipts = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, [u8; 32]>(0)?,
                    r.get::<_, u64>(1)?,
                    r.get::<_, bool>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (id, expires, reader) in receipts {
            if store.file_claimed(&id)? {
                if reader && !store.file_retired(&id)? {
                    continue;
                }
            } else if expires > cutoff {
                next = next.min(expires);
                continue;
            }
            tx.execute("DELETE FROM pending WHERE id=?", [id])?;
        }
        tx.execute(
            "DELETE FROM reader_uploads WHERE id NOT IN (SELECT id FROM pending)",
            [],
        )?;
    }
    {
        let mut query = tx.prepare("SELECT hash FROM files WHERE NOT EXISTS (SELECT 1 FROM pending WHERE pending.hash=files.hash)")?;
        let hashes = query
            .query_map([], |r| r.get::<_, [u8; 32]>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for hash in hashes {
            if let Some(removed) = store.file_unheld_since(&hash)? {
                if removed <= cutoff {
                    tx.execute("DELETE FROM files WHERE hash=?", [hash])?;
                } else {
                    next = next.min(removed);
                }
            }
        }
    }
    tx.commit()?;
    Ok(next.saturating_add(retention))
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_ir::{
        identity::{Id, SiteId},
        plan::LineageId,
    };
    use commonfabric_core_kernel::ExternalIngest;
    use commonfabric_core_store::{
        instances::{Labeled, StateKey},
        schema::Value as Stored,
        space::Genesis,
    };

    #[test]
    fn an_upload_names_whoever_sent_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space.sqlite")).unwrap();
        store.prepare_instances().unwrap();
        let alice = PrincipalId([1; 32]);
        store
            .initialize_space(Genesis {
                space_id: [3; 32],
                first_owner: alice,
                root_lineage: None,
                created_at_ms: 1,
            })
            .unwrap();
        let policy = CreationPolicy {
            max_file_bytes: 3,
            max_pending_file_bytes: 3,
            upload_lifetime_ms: 60_000,
            ..Default::default()
        };
        let file = BlobRef {
            space: [3; 32],
            hash: content_hash(b"abc"),
            size: 3,
            media_type: "image/png".into(),
            upload: None,
        };
        let code = store_file(
            &store,
            &policy,
            (alice, Role::Writer),
            &file,
            b"abc",
            false,
            now(),
        )
        .unwrap()
        .unwrap();
        let direct = IntegrityAtom::AuthoredBy {
            sender: "alice".into(),
            message_id: None,
        };
        let indirect = IntegrityAtom::AuthoredFor {
            principal: "alice".into(),
            delegate: "agent".into(),
        };
        for author in [Some(direct), Some(indirect), None] {
            let mut labels = LabelDictionary::new();
            let mut datum = Datum::new(
                Value::Upload(Box::new((file.clone(), code.clone()))),
                labels.public(),
            );
            admit(
                &mut datum,
                (alice, author.as_ref()),
                Some(&store),
                &mut labels,
            )
            .unwrap();
            let integrity = labels.resolve(&datum.label).unwrap().integrity().to_vec();
            let authors = integrity.iter().filter(|a| a.is_authorship());
            assert!(authors.eq(author.iter()), "{integrity:?}");
            // The host's own evidence for the bytes does not depend on the author.
            assert_eq!(integrity.len(), 1 + usize::from(author.is_some()));
        }
    }

    #[test]
    fn a_picture_from_an_address_says_so_and_an_upload_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space.sqlite")).unwrap();
        store.prepare_instances().unwrap();
        let alice = PrincipalId([1; 32]);
        store
            .initialize_space(Genesis {
                space_id: [3; 32],
                first_owner: alice,
                root_lineage: None,
                created_at_ms: 1,
            })
            .unwrap();
        let policy = CreationPolicy {
            max_file_bytes: 3,
            max_pending_file_bytes: 6,
            upload_lifetime_ms: 60_000,
            ..Default::default()
        };
        let mut file = BlobRef {
            space: [3; 32],
            hash: content_hash(b"abc"),
            size: 3,
            media_type: "image/png".into(),
            upload: None,
        };
        let mut channel = |from_address| {
            let time = now();
            let code = store_file(
                &store,
                &policy,
                (alice, Role::Writer),
                &file,
                b"abc",
                from_address,
                time,
            )
            .unwrap()
            .unwrap();
            let upload = verify(&store, alice, &file, &code, time).unwrap();
            assert_eq!(upload.from_address, from_address);
            file.upload = Some(Box::new(upload));
            match commonfabric_core_exec::runtime::file_evidence(&file) {
                Some(IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
                    channel, ..
                })) => channel,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(channel(true), "picture-address");
        assert!(channel(false).starts_with("upload/"));
    }

    #[test]
    fn t_effect_20_receipts_pending_budget_and_collection() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space.sqlite")).unwrap();
        store.prepare_instances().unwrap();
        let alice = PrincipalId([1; 32]);
        let bob = PrincipalId([2; 32]);
        let space = [3; 32];
        store
            .initialize_space(Genesis {
                space_id: space,
                first_owner: alice,
                root_lineage: None,
                created_at_ms: 1,
            })
            .unwrap();
        let policy = CreationPolicy {
            max_file_bytes: 3,
            max_pending_file_bytes: 3,
            upload_lifetime_ms: 10,
            ..Default::default()
        };
        let file = BlobRef {
            space,
            hash: content_hash(b"abc"),
            size: 3,
            media_type: "image/png".into(),
            upload: None,
        };
        let upload = |who, at| {
            store_file(
                &store,
                &policy,
                (who, Role::Reader),
                &file,
                b"abc",
                false,
                at,
            )
            .unwrap()
        };
        let db = connector(&store).unwrap();
        let count = || {
            db.query_row("SELECT count(*) FROM files", [], |r| r.get::<_, usize>(0))
                .unwrap()
        };
        let a = upload(alice, 100).unwrap();
        assert!(upload(alice, 101).is_none());
        let b = upload(bob, 100).unwrap();
        assert_eq!(count(), 1);
        assert_ne!(a, b);
        assert!(verify(&store, bob, &file, &a, 109).is_none());
        assert!(verify(&store, alice, &file, &a, 110).is_none());
        for bad in [
            BlobRef {
                space: [9; 32],
                ..file.clone()
            },
            BlobRef {
                size: 2,
                ..file.clone()
            },
            BlobRef {
                media_type: "text/html".into(),
                ..file.clone()
            },
            BlobRef {
                hash: [0; 32],
                ..file.clone()
            },
        ] {
            assert!(verify(&store, alice, &bad, &a, 109).is_none());
        }
        collect(&store, 5, 114).unwrap();
        assert_eq!(count(), 1);
        collect(&store, 5, 115).unwrap();
        assert_eq!(count(), 0);
        // Replay the same clock and signing identity with the order reversed.
        assert_eq!(upload(bob, 100).unwrap(), b);
        assert_eq!(upload(alice, 100).unwrap(), a);
        let mut held = file.clone();
        held.upload = Some(Box::new(verify(&store, alice, &held, &a, 109).unwrap()));
        let key = StateKey {
            site: SiteId([1; 32]),
            lineage: LineageId([2; 32]),
            partition: &alice.0,
        };
        let owner = Id::from_bytes([3; 32]);
        let empty = Labeled {
            label: 0,
            value: Stored::Array(vec![]),
        };
        let value = Stored::Blob(Box::new(held));
        let pair = Labeled {
            label: 0,
            value: Stored::Array(vec![Some(value.clone()), Some(value)]),
        };
        store
            .write(|w| w.handle_state(key, owner, &empty, |_, _| Ok(pair.clone())))
            .unwrap();
        assert!(store.file_unheld_since(&file.hash).unwrap().is_none());
        store
            .write(|w| w.handle_state(key, owner, &empty, |_, _| Ok(empty.clone())))
            .unwrap();
        assert!(verify(&store, alice, &file, &a, 109).is_none());
        assert!(verify(&store, bob, &file, &b, 109).is_some());
        store
            .write(|w| w.handle_state(key, owner, &empty, |_, _| Ok(pair.clone())))
            .unwrap();
        collect(&store, 5, 115).unwrap();
        assert_eq!(count(), 1);
        // Changing roles leaves the receipt's charge with the uploader.
        for role in [Role::Reader, Role::Writer] {
            assert!(
                store_file(&store, &policy, (alice, role), &file, b"abc", false, 116)
                    .unwrap()
                    .is_none()
            );
        }
        store.write(|w| w.remove_owned(owner)).unwrap();
        let removed = store.file_unheld_since(&file.hash).unwrap().unwrap();
        collect(&store, 5, removed + 4).unwrap();
        assert_eq!(count(), 1);
        collect(&store, 5, removed + 5).unwrap();
        assert_eq!(count(), 0);
    }
}
