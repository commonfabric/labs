//! The connector owns bytes and pending charges outside space backups.
//! All accesses run under the space writer turn, including collection.

use super::{
    CreationPolicy, Peer, SpaceId,
    create::{Shared, Turn},
    views::Demand,
};
use crate::{
    HostResult,
    auth::{did, hex},
    lifecycle::now,
    protocol::{Dictionaries, ReadOptions, SubscribeMessage},
};
use commonfabric_core_exec::{Datum, Value, space_instance::PrincipalId};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::{
    Clause, IngestOrigin, IngestStamp, IntegrityAtom, Label, LabelDictionary,
    external_ingest_label, picture_record,
};
use commonfabric_core_store::{
    binding::Store,
    schema::{BlobRef, Upload},
};
use hmac::Mac;
use rusqlite::{Connection, params};
use std::rc::Rc;

pub(crate) struct Delivery {
    pub request: SubscribeMessage,
    pub file: BlobRef,
    pub hash: commonfabric_core_ir::plan::PlanHash,
    pub controls: super::application::Controls,
}

pub(crate) use commonfabric_core_protocol::upload::Fetched;

pub(crate) struct Location {
    pub instance: SpaceId,
    pub view: u32,
    pub row: SpaceId,
    pub column: u32,
    pub path: Vec<u32>,
}

fn connector(store: &Store) -> HostResult<Connection> {
    let db = Connection::open(store.path().with_file_name("files.sqlite"))?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS files(hash BLOB PRIMARY KEY, bytes BLOB NOT NULL) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS pending(id BLOB PRIMARY KEY, principal BLOB NOT NULL,
        hash BLOB NOT NULL, size INTEGER NOT NULL, expires INTEGER NOT NULL) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS pending_actor ON pending(principal);
        CREATE INDEX IF NOT EXISTS pending_hash ON pending(hash);
        CREATE TABLE IF NOT EXISTS fetched(id BLOB NOT NULL, received_at TEXT NOT NULL,
        url TEXT NOT NULL, redirects TEXT NOT NULL, final_url TEXT NOT NULL,
        PRIMARY KEY(id, received_at, url, redirects, final_url)) WITHOUT ROWID;")?;
    Ok(db)
}

fn record(actor: PrincipalId, file: &BlobRef, dates: &[u8]) -> Vec<u8> {
    [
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
    actor: PrincipalId,
    file: &BlobRef,
    bytes: &[u8],
    fetched: &[Fetched],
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
        .upload_code(&record(actor, file, &code));
    code.extend(mac.finalize().into_bytes());
    let id = content_hash(&code);
    let mut db = connector(store)?;
    let tx = db.transaction()?;
    let mut total = file.size;
    {
        let mut query =
            tx.prepare("SELECT id,size FROM pending WHERE principal=? AND expires>? AND id<>?")?;
        for item in query.query_map(params![actor.0, time, id], |r| {
            Ok((r.get::<_, [u8; 32]>(0)?, r.get::<_, u64>(1)?))
        })? {
            let (claim, size) = item?;
            if !store.file_claimed(&claim)? {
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
    for fetch in fetched {
        tx.execute(
            "INSERT OR IGNORE INTO fetched VALUES(?,?,?,?,?)",
            params![
                id,
                fetch.received_at,
                fetch.url,
                fetch.redirects.join(" "),
                fetch.final_url
            ],
        )?;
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
    store
        .space_identity()
        .ok()?
        .upload_code(&record(actor, file, dates))
        .verify_slice(code)
        .ok()?;
    let id = content_hash(receipt);
    if store.file_retired(&id).ok()? {
        return None;
    }
    connector(store)
        .ok()?
        .query_row("SELECT 1 FROM files WHERE hash=?", [file.hash], |_| Ok(()))
        .ok()?;
    Some(Upload { id, received_at })
}

/// The evidence of each fetch the upload behind `file` stated, as the host
/// that received the bytes minted it (§18.3.4), and the caveats of each web
/// page the fetches read from, redirects included, as an anonymous fetch's
/// values carry them (§5.6.1).
fn fetch_evidence(store: &Store, file: &BlobRef) -> Option<(Vec<IntegrityAtom>, Vec<Clause>)> {
    let upload = file.upload.as_ref()?;
    let db = connector(store).ok()?;
    let mut query = db
        .prepare("SELECT received_at,url,redirects,final_url FROM fetched WHERE id=?")
        .ok()?;
    let rows = query
        .query_map([upload.id], |r| {
            Ok(Fetched {
                received_at: r.get(0)?,
                url: r.get(1)?,
                redirects: r
                    .get::<_, String>(2)?
                    .split(' ')
                    .filter(|r| !r.is_empty())
                    .map(Into::into)
                    .collect(),
                final_url: r.get(3)?,
            })
        })
        .ok()?
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let digest = format!("sha256:{}", hex(&file.hash));
    let run = hex(&upload.id);
    let mut evidence = Vec::new();
    let mut caveats = Vec::new();
    for fetch in &rows {
        evidence.extend(
            picture_record(
                &run,
                &fetch.url,
                &fetch.final_url,
                &fetch.received_at,
                &digest,
                None,
            )?
            .evidence,
        );
        // SPEC-PENDING https://github.com/commonfabric/specs/pull/167
        caveats.extend(fetched_label(fetch, file.hash)?.confidentiality);
    }
    Some((evidence, caveats))
}

/// Whether `fetch` is a well-formed statement of an anonymous fetch that
/// received the bytes with digest `hash`. A trusted fetcher states only the
/// fetches of the host's web fetcher, which are anonymous (TOOL-28).
fn valid_fetch(fetch: &Fetched, hash: [u8; 32]) -> bool {
    fetched_label(fetch, hash).is_some()
}

/// The label of what an anonymous fetch received: a web page's caveats for
/// each origin it read from.
fn fetched_label(fetch: &Fetched, hash: [u8; 32]) -> Option<Label> {
    let origin = IngestOrigin::UrlFetch {
        url: fetch.url.clone(),
        redirects: fetch.redirects.clone(),
        anonymous: true,
        final_url: fetch.final_url.clone(),
    };
    let stamp = IngestStamp {
        authenticated_origin: None,
        received_at: fetch.received_at.clone(),
        value_digest: hash,
        confidentiality: vec![],
    };
    external_ingest_label(&origin, &stamp)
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
            let store = store?;
            file.upload = Some(Box::new(verify(store, actor, &file, &code, now())?));
            let (fetched, caveats) = fetch_evidence(store, &file)?;
            let mut label = Label {
                confidentiality: [
                    labels.resolve(&datum.label).ok()?.confidentiality(),
                    &caveats[..],
                ]
                .concat(),
                // Bytes a web fetch received are no one's words: their
                // store adds no claim of its own to the fetch's evidence
                // (§13.14.5, WF4).
                integrity: author
                    .filter(|_| fetched.is_empty())
                    .cloned()
                    .into_iter()
                    .chain([commonfabric_core_exec::runtime::file_evidence(&file)?])
                    .chain(fetched)
                    .collect(),
            };
            label.integrity.sort();
            label.integrity.dedup();
            *datum = Datum::new(Value::Blob(Box::new(file)), labels.intern(label).ok()?);
            Some(())
        }
        Value::Blob(_) => None,
        _ => Some(()),
    }
}

impl Shared {
    pub(crate) fn upload(
        &self,
        mut turn: Turn,
        peer: &Peer,
        media_type: String,
        bytes: &[u8],
        fetched: &[Fetched],
    ) -> Result<Option<Result<serde_json::Value, ()>>, crate::interconnect::GateRefusal> {
        let Some(()) = turn.slot.wake(self, turn.id).ok() else {
            return Ok(None);
        };
        let Some(live) = turn.slot.live.as_ref() else {
            return Ok(None);
        };
        if peer.verified.live(now()).is_err()
            || !peer.access(live).is_some_and(|role| role.can_write())
        {
            return Ok(None);
        }
        let file = BlobRef {
            space: turn.id,
            hash: content_hash(bytes),
            size: bytes.len() as u64,
            media_type,
            upload: None,
        };
        if !fetched.is_empty()
            && (!self
                .policy
                .trusted_fetchers
                .contains(&did(&peer.session.session_signing_key))
                || !fetched.iter().all(|fetch| valid_fetch(fetch, file.hash)))
        {
            return Ok(None);
        }
        let jobs = self.root.join("file-jobs");
        if std::fs::create_dir_all(&jobs).is_err() {
            return Ok(None);
        }
        // The marker survives a restart. The live sweeper receives the
        // deadline directly while the writer still owns this space.
        if std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(jobs.join(hex(&turn.id)))
            .is_err()
        {
            return Ok(None);
        }
        let staged = now();
        let Ok(stored) = store_file(
            live.core.store(),
            &self.policy,
            peer.session.principal,
            &file,
            bytes,
            fetched,
            staged,
        ) else {
            return Ok(None);
        };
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

    pub(crate) fn fetch(
        &self,
        mut turn: Turn,
        peer: &Peer,
        at: Location,
    ) -> Option<(String, Vec<u8>)> {
        turn.slot.wake(self, turn.id).ok()?;
        let live = turn.slot.live.as_ref()?;
        peer.verified.live(now()).ok()?;
        if !peer.active() || !peer.read_access(live)?.can_read() {
            return None;
        }
        let verify = |request: SubscribeMessage, branch, sent: &BlobRef, engine| {
            let mut fresh =
                Demand::new(live, peer, &request, &ReadOptions::default(), branch, None)?;
            if let Some((hash, controls)) = engine {
                fresh.application.as_mut()?.for_fetch(hash, controls)?;
            }
            fresh.release(
                live,
                peer,
                request.sub_id,
                &mut Dictionaries::default(),
                false,
            )?;
            let current = fresh.application.as_ref()?.file(request.sub_id, &at)?;
            (current == sent && current.space == turn.id).then(|| current.clone())
        };
        let file = live
            .subscribers
            .get(&peer.id)
            .and_then(|watcher| {
                watcher.demands.iter().find_map(|(&sub, demand)| {
                    let sent = demand.application.as_ref()?.file(sub, &at)?;
                    let request = SubscribeMessage {
                        sub_id: sub,
                        request_id: demand.request,
                        space: turn.id.to_vec(),
                        instance: at.instance.to_vec(),
                        view: demand.view,
                        parameters: demand.parameters.clone(),
                        window: demand.window.clone(),
                        held_plan_hashes: vec![],
                        positions: None,
                        include_changes: false,
                    };
                    verify(request, demand.branch, sent, None)
                })
            })
            .or_else(|| {
                let delivery = live.engine.as_ref()?.delivered_file(peer, &at)?;
                verify(
                    delivery.request,
                    None,
                    &delivery.file,
                    Some((delivery.hash, delivery.controls)),
                )
            })?;
        let db = connector(live.core.store()).ok()?;
        let bytes = db
            .query_row(
                "SELECT bytes FROM files WHERE hash=? AND length(bytes)=?",
                (file.hash, file.size),
                |r| r.get::<_, Vec<u8>>(0),
            )
            .ok()?;
        (content_hash(&bytes) == file.hash).then_some((file.media_type, bytes))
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
            turn.slot.wake(self, id)?;
            if let Some(live) = &turn.slot.live {
                let next = collect(live.core.store(), self.policy.file_retention_ms, time)?;
                self.file_deadlines.lock().unwrap().insert(id, next);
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
    {
        let mut query = tx.prepare("SELECT id FROM pending")?;
        let ids = query
            .query_map([], |r| r.get::<_, [u8; 32]>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for id in ids {
            if store.file_claimed(&id)? {
                tx.execute("DELETE FROM pending WHERE id=?", [id])?;
            }
        }
    }
    tx.execute("DELETE FROM pending WHERE expires<=?", [cutoff])?;
    tx.execute(
        "DELETE FROM fetched WHERE NOT EXISTS (SELECT 1 FROM pending WHERE pending.id=fetched.id)",
        [],
    )?;
    let mut next = tx
        .query_row("SELECT MIN(expires) FROM pending", [], |r| {
            r.get::<_, Option<u64>>(0)
        })?
        .unwrap_or(u64::MAX);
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
        let code = store_file(&store, &policy, alice, &file, b"abc", &[], now())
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
    fn an_admitted_file_carries_the_evidence_of_each_fetch_its_upload_stated() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space.sqlite")).unwrap();
        store.prepare_instances().unwrap();
        let alice = PrincipalId([1; 32]);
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
            max_file_bytes: 10,
            max_pending_file_bytes: 100,
            upload_lifetime_ms: 60_000,
            ..Default::default()
        };
        let time = now();
        let author = IntegrityAtom::AuthoredBy {
            sender: "alice".into(),
            message_id: None,
        };
        let file = |bytes: &[u8]| BlobRef {
            space,
            hash: content_hash(bytes),
            size: bytes.len() as u64,
            media_type: "image/png".into(),
            upload: None,
        };
        let fetched = [
            Fetched {
                received_at: "2026-12-20T10:00:00Z".into(),
                url: "http://a.example/go".into(),
                redirects: vec!["https://d.example/hop".into()],
                final_url: "https://b.example:8443/pic.png".into(),
            },
            Fetched {
                received_at: "2026-12-20T10:00:01Z".into(),
                url: "https://c.example/pic.png".into(),
                redirects: Vec::new(),
                final_url: "https://c.example/pic.png".into(),
            },
        ];
        let admitted = |bytes: &[u8], fetched: &[Fetched]| {
            let code = store_file(&store, &policy, alice, &file(bytes), bytes, fetched, time)
                .unwrap()
                .unwrap();
            let mut labels = LabelDictionary::new();
            let mut datum = Datum::new(
                Value::Upload(Box::new((file(bytes), code))),
                labels.intern(Label::default()).unwrap(),
            );
            admit(
                &mut datum,
                (alice, Some(&author)),
                Some(&store),
                &mut labels,
            )
            .unwrap();
            assert!(matches!(datum.value.as_ref(), Value::Blob(_)));
            let label = labels.resolve(&datum.label).unwrap();
            (label.integrity().to_vec(), label.confidentiality().to_vec())
        };
        let digest = format!("sha256:{}", hex(&content_hash(b"fetched")));
        let (integrity, confidentiality) = admitted(b"fetched", &fetched);
        // Each page it was fetched from, redirects included, gives both caveats.
        let caveat = |kind: &str, origin: &str| {
            vec![commonfabric_core_kernel::Atom::Caveat {
                kind: kind.into(),
                source: commonfabric_core_kernel::CaveatSource::WebPage(origin.into()),
            }]
        };
        for origin in [
            "http://a.example",
            "https://d.example",
            "https://b.example:8443",
            "https://c.example",
        ] {
            for kind in [
                commonfabric_core_kernel::PROMPT_INJECTION,
                commonfabric_core_kernel::PROMPT_INFLUENCE,
            ] {
                assert!(
                    confidentiality.contains(&caveat(kind, origin)),
                    "{kind} of {origin}"
                );
            }
        }
        assert_eq!(confidentiality.len(), 8, "{confidentiality:?}");
        for fetch in &fetched {
            assert!(integrity.contains(&IntegrityAtom::ExternalIngest(
                commonfabric_core_kernel::ExternalIngest::UrlFetch {
                    url: fetch.url.clone(),
                    final_url: fetch.final_url.clone(),
                    received_at: fetch.received_at.clone(),
                    value_digest: digest.clone(),
                }
            )));
        }
        for host in ["b.example:8443", "c.example"] {
            assert!(integrity.contains(&IntegrityAtom::NetworkProvenance {
                host: host.into(),
                tls: true,
                code_hash: None,
            }));
        }
        assert!(
            !integrity.iter().any(IntegrityAtom::is_authorship),
            "fetched bytes are no one's words: {integrity:?}"
        );
        let (plain, unfetched) = admitted(b"plain", &[]);
        assert!(
            unfetched.is_empty(),
            "an upload no fetch stated has no caveat"
        );
        assert!(!plain.iter().any(|atom| matches!(
            atom,
            IntegrityAtom::NetworkProvenance { .. }
                | IntegrityAtom::ExternalIngest(
                    commonfabric_core_kernel::ExternalIngest::UrlFetch { .. }
                )
        )));
        assert!(plain.contains(&author), "{plain:?}");
        let db = connector(&store).unwrap();
        let rows = || {
            db.query_row("SELECT count(*) FROM fetched", [], |r| r.get::<_, usize>(0))
                .unwrap()
        };
        assert_eq!(rows(), 2);
        collect(&store, 0, time + 60_000).unwrap();
        assert_eq!(rows(), 0);
    }

    #[test]
    fn a_fetch_statement_is_valid_only_for_web_addresses_and_a_utc_time() {
        let hash = content_hash(b"bytes");
        let fetch = |received_at: &str, url: &str| Fetched {
            received_at: received_at.into(),
            url: url.into(),
            redirects: Vec::new(),
            final_url: "https://b.example/pic.png".into(),
        };
        assert!(!valid_fetch(
            &Fetched {
                redirects: vec!["ftp://a.example/".into()],
                ..fetch("2026-12-20T10:00:00Z", "https://a.example/")
            },
            hash
        ));
        assert!(valid_fetch(
            &fetch("2026-12-20T10:00:00Z", "https://a.example/"),
            hash
        ));
        assert!(!valid_fetch(
            &fetch("2026-12-20T10:00:00+01:00", "https://a.example/"),
            hash
        ));
        assert!(!valid_fetch(
            &fetch("yesterday", "https://a.example/"),
            hash
        ));
        assert!(!valid_fetch(
            &fetch("2026-12-20T10:00:00Z", "ftp://a.example/"),
            hash
        ));
        assert!(!valid_fetch(
            &fetch("2026-12-20T10:00:00Z", "https://u@a.example/"),
            hash
        ));
        assert!(!valid_fetch(
            &fetch("2026-12-20T10:00:00Z", "https://a.example/"),
            [0; 32]
        ));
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
        let upload = |who, at| store_file(&store, &policy, who, &file, b"abc", &[], at).unwrap();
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
        store.write(|w| w.remove_owned(owner)).unwrap();
        let removed = store.file_unheld_since(&file.hash).unwrap().unwrap();
        collect(&store, 5, removed + 4).unwrap();
        assert_eq!(count(), 1);
        collect(&store, 5, removed + 5).unwrap();
        assert_eq!(count(), 0);
    }
}
