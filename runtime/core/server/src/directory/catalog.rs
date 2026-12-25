//! Sparse host indexes. An active row owns one unit of already charged quota.
//! Recovery can therefore finish either side of a record rename exactly once.

use super::{
    SpaceId,
    create::{Registration, read_registration},
    layout,
    restore::read_restore,
};
use crate::lifecycle::{Sessions, chain::Revocations};
use crate::peers::watch::RuleWatch;
use crate::{HostResult, auth::decode_hex};
use commonfabric_core_identity::{DelegationId, MlDsa65Did, Revocation, Target};
use commonfabric_core_ir::plan::LineageId;
use commonfabric_core_store::watermarks::ExportKey;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock, RwLock};
use std::{
    fs,
    path::Path,
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// A parked follow, indexed by the source and lineage named by FOLLOW-54.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Follow {
    pub source_space: SpaceId,
    pub lineage: LineageId,
    pub publisher: SpaceId,
}

type Stream = (SpaceId, SpaceId, SpaceId, SpaceId);
type Drains = std::collections::BTreeMap<Stream, std::sync::Weak<Mutex<()>>>;

pub struct Catalog(Mutex<Connection>, Mutex<Drains>, OnRecord);

/// The revocations that the database holds, for the checks of a running
/// server. The two target domains have distinct widths: a 16-byte delegation
/// ID or a 32-byte delegate digest.
struct OnRecord {
    targets: RwLock<BTreeSet<(SpaceId, Vec<u8>)>>,
    /// The sessions that a revocation can end, once the server has any.
    sessions: OnceLock<Sessions>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct RuleCut {
    pub source: SpaceId,
    pub generation: u64,
    pub position: u64,
}

#[derive(Clone)]
pub(super) struct PendingRule {
    pub id: i64,
    pub consumer: SpaceId,
    pub cut: RuleCut,
    pub writer: super::routing::RuleWriter,
}

#[derive(Clone, Copy)]
pub struct Active {
    pub id: SpaceId,
    pub owner: SpaceId,
    pub creating: bool,
}

impl Catalog {
    pub fn open(root: &Path, import: bool) -> HostResult<Self> {
        commonfabric_core_store::binding::initialize_sqlite()?;
        let file = root.join("catalog.sqlite");
        let mut db = Connection::open(&file)
            .and_then(|db| {
                db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;
                Ok(db)
            })
            .map_err(|error| {
                let file = file.display();
                format!("Cannot read {file}: {error}. Nothing was removed.")
            })?;
        if !db
            .prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='active'")?
            .exists([])?
        {
            let tx = db.transaction()?;
            tx.execute_batch(
                "
                CREATE TABLE active(space_id BLOB PRIMARY KEY, owner BLOB NOT NULL,
                    creating INTEGER NOT NULL DEFAULT 0) WITHOUT ROWID;
                CREATE TABLE charged(space_id BLOB PRIMARY KEY, owner BLOB NOT NULL) WITHOUT ROWID;
                CREATE TABLE legacy_charges(owner BLOB PRIMARY KEY, spaces INTEGER NOT NULL
                    CHECK(spaces >= 0)) WITHOUT ROWID;
                CREATE TABLE creators(owner BLOB PRIMARY KEY, spaces INTEGER NOT NULL
                    CHECK(spaces >= 0)) WITHOUT ROWID;
                CREATE TABLE next_due(space_id BLOB PRIMARY KEY, deadline INTEGER NOT NULL)
                    WITHOUT ROWID;
                CREATE INDEX deadlines ON next_due(deadline,space_id);
                CREATE TABLE follows(space_id BLOB, source_space BLOB, lineage BLOB, publisher BLOB,
                    PRIMARY KEY(space_id,source_space,lineage)) WITHOUT ROWID;
                CREATE INDEX followers ON follows(source_space,lineage,space_id);
                CREATE TABLE revocations(issuer BLOB, target BLOB,
                    PRIMARY KEY(issuer,target)) WITHOUT ROWID;
            ",
            )?;
            if import {
                eprintln!("Building {} from the registrations", file.display());
                import_directory(root, &tx)?;
            }
            tx.commit()?;
            fs::File::open(root)?.sync_all()?;
        }
        let migrate = !db
            .prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='mounted_sources'")?
            .exists([])?;
        let migrate_charged = !db
            .prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='charged'")?
            .exists([])?;
        let tx = db.transaction()?;
        tx.execute_batch("
            CREATE TABLE IF NOT EXISTS charged (
                space_id BLOB PRIMARY KEY, owner BLOB NOT NULL) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS legacy_charges (
                owner BLOB PRIMARY KEY, spaces INTEGER NOT NULL CHECK(spaces >= 0)) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS view_sources (
                consumer BLOB, source_space BLOB, kind INTEGER,
                PRIMARY KEY(consumer,source_space,kind)) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS mounted_sources (
                consumer BLOB, source_space BLOB, kind INTEGER,
                PRIMARY KEY(consumer,source_space,kind)) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS dep_edges (
                consumer BLOB, source_space BLOB, kind INTEGER, rule_backed INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(consumer,source_space,kind)) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS parked_rules ON dep_edges(source_space,consumer)
                WHERE kind=1 OR rule_backed=1;
            CREATE TABLE IF NOT EXISTS export_consumers (
                source_space BLOB,export_key BLOB,consumer BLOB,
                PRIMARY KEY(source_space,export_key,consumer)) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS mounted_exports ON export_consumers(consumer);
            CREATE TABLE IF NOT EXISTS rule_intents(
                consumer BLOB NOT NULL, source BLOB NOT NULL, generation INTEGER NOT NULL,
                position INTEGER NOT NULL, writer BLOB NOT NULL,
                UNIQUE(consumer,source,generation,position));
            CREATE TABLE IF NOT EXISTS rule_queue(
                id INTEGER PRIMARY KEY AUTOINCREMENT, consumer BLOB NOT NULL, source BLOB NOT NULL,
                generation INTEGER NOT NULL, position INTEGER NOT NULL, writer BLOB NOT NULL,
                UNIQUE(consumer,source,generation,position));
            CREATE INDEX IF NOT EXISTS pending_rules ON rule_queue(consumer,id);
            CREATE TABLE IF NOT EXISTS rule_watches (
                peer BLOB,source_space BLOB,consumer BLOB,watch BLOB,registration BLOB NOT NULL,upstream INTEGER NOT NULL,
                PRIMARY KEY(peer,source_space,consumer,watch,upstream)) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS watched_sources ON rule_watches(source_space);
        ")?;
        if migrate {
            tx.execute_batch(
                "INSERT INTO mounted_sources SELECT consumer,source_space,kind FROM dep_edges;
                INSERT OR IGNORE INTO dep_edges(consumer,source_space,kind)
                SELECT space_id,source_space,0 FROM follows;",
            )?;
            mark_backed(&tx)?;
        }
        if migrate_charged {
            tx.execute_batch("INSERT OR IGNORE INTO charged SELECT space_id, owner FROM active;")?;
            let records = root.join("records");
            if records.is_dir() {
                for id in entries(&records)? {
                    if let Registration::Active { owner, .. } = read_registration(root, id)? {
                        tx.execute(
                            "INSERT OR IGNORE INTO charged VALUES(?,?)",
                            params![id, owner],
                        )?;
                    }
                }
            }
            // Any remaining gap between `creators.spaces` and `charged` comes
            // from pre-migration parked spaces whose records are not under
            // `root/records` (e.g. mounted datasets or catalog-only tests).
            // Track that deficit so waking them claims their existing charge
            // rather than double-charging the creator.
            tx.execute_batch(
                "INSERT OR REPLACE INTO legacy_charges(owner, spaces)
                SELECT c.owner, c.spaces - COALESCE(ch.cnt, 0)
                FROM creators c
                LEFT JOIN (SELECT owner, COUNT(*) AS cnt FROM charged GROUP BY owner) ch
                    ON ch.owner = c.owner
                WHERE c.spaces > COALESCE(ch.cnt, 0);",
            )?;
        }
        tx.commit()?;
        let targets = db
            .prepare("SELECT issuer,target FROM revocations")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let on_record = OnRecord {
            targets: RwLock::new(targets),
            sessions: OnceLock::new(),
        };
        Ok(Self(Mutex::new(db), Mutex::default(), on_record))
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.0.lock().expect("directory catalog")
    }

    pub fn recovery(&self) -> HostResult<Vec<Active>> {
        let db = self.db();
        let mut rows =
            db.prepare("SELECT space_id,owner,creating FROM active ORDER BY space_id")?;
        Ok(rows
            .query_map([], |r| {
                Ok(Active {
                    id: r.get(0)?,
                    owner: r.get(1)?,
                    creating: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?)
    }

    /// The space's entry in [`recovery`](Self::recovery), if any.
    pub fn active(&self, id: SpaceId) -> HostResult<Option<Active>> {
        Ok(self
            .db()
            .query_row(
                "SELECT owner,creating FROM active WHERE space_id=?",
                [id],
                |r| {
                    Ok(Active {
                        id,
                        owner: r.get(0)?,
                        creating: r.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn reserve(&self, id: SpaceId, owner: SpaceId, limit: usize) -> HostResult<bool> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let count: usize = tx
            .query_row("SELECT spaces FROM creators WHERE owner=?", [owner], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or(0);
        if count >= limit {
            return Ok(false);
        }
        charge(&tx, id, owner, true)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn mark_open(&self, id: SpaceId, owner: SpaceId) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO active(space_id,owner) VALUES(?,?)
            ON CONFLICT(space_id) DO UPDATE SET creating=0",
            [id, owner],
        )?;
        // Charge the creator when an existing space opens (e.g. moves onto or
        // returns to this host after eviction) so `charged` always tracks every
        // space currently accounted against `creators.spaces`. If the creator
        // has unattributed pre-migration parked charges, claim one instead of
        // incrementing `creators.spaces` a second time.
        if tx.execute(
            "INSERT OR IGNORE INTO charged VALUES(?,?)",
            params![id, owner],
        )? == 1
        {
            if tx.execute(
                "UPDATE legacy_charges SET spaces=spaces-1 WHERE owner=? AND spaces>0",
                [owner],
            )? == 1
            {
                tx.execute(
                    "DELETE FROM legacy_charges WHERE owner=? AND spaces<=0",
                    [owner],
                )?;
            } else {
                tx.execute(
                    "INSERT INTO creators VALUES(?,1) ON CONFLICT(owner) DO UPDATE SET spaces=spaces+1",
                    [owner],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn parked(&self, id: SpaceId) -> HostResult<()> {
        self.db()
            .execute("DELETE FROM active WHERE space_id=?", [id])?;
        Ok(())
    }

    /// Credits a space's per-creator quota on this host when the space leaves
    /// (evicted or unmounted in gated cluster mode). Idempotent: crediting a
    /// space that was not charged on this host, or was already credited, is a
    /// no-op.
    pub fn credit(&self, id: SpaceId) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        credit_charged(&tx, id)?;
        tx.commit()?;
        Ok(())
    }

    /// Removes consumer-side dependency edges and queued rule work for a space
    /// that has departed this host so local sources stop queueing rule waves
    /// for it.
    pub fn clear_departed_consumer(&self, id: SpaceId) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM rule_queue WHERE consumer=?", [id])?;
        tx.execute("DELETE FROM rule_intents WHERE consumer=?", [id])?;
        tx.execute("DELETE FROM follows WHERE space_id=?", [id])?;
        tx.execute("DELETE FROM export_consumers WHERE consumer=?", [id])?;
        tx.execute("DELETE FROM view_sources WHERE consumer=?", [id])?;
        tx.execute("DELETE FROM mounted_sources WHERE consumer=?", [id])?;
        tx.execute("DELETE FROM dep_edges WHERE consumer=?", [id])?;
        mark_backed(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Only after data removal. The tombstone and issuer proofs survive.
    pub fn release(&self, id: SpaceId) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        // Only credit if `charged` holds a reservation for `id`, preventing
        // double-credit across evict -> return -> delete or moved-in spaces.
        let _ = credit_charged(&tx, id)?;
        tx.execute("DELETE FROM active WHERE space_id=?", [id])?;
        tx.execute(
            "DELETE FROM rule_queue WHERE consumer=?1 OR source=?1",
            [id],
        )?;
        tx.execute(
            "DELETE FROM rule_intents WHERE consumer=?1 OR source=?1",
            [id],
        )?;
        tx.execute("DELETE FROM follows WHERE space_id=?", [id])?;
        tx.execute(
            "DELETE FROM export_consumers WHERE consumer=?1 OR source_space=?1",
            [id],
        )?;
        tx.execute(
            "DELETE FROM view_sources WHERE consumer=?1 OR source_space=?1",
            [id],
        )?;
        tx.execute(
            "DELETE FROM mounted_sources WHERE consumer=?1 OR source_space=?1",
            [id],
        )?;
        tx.execute("DELETE FROM next_due WHERE space_id=?", [id])?;
        tx.execute(
            "DELETE FROM dep_edges WHERE consumer=?1 OR source_space=?1",
            [id],
        )?;
        tx.execute(
            "DELETE FROM rule_watches WHERE (consumer=?1 OR source_space=?1) AND upstream IN (0,1)",
            [id],
        )?;
        mark_backed(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Takes over the revocations in the files of space `id`, which another
    /// host can have recorded, and ends the sessions that use a delegation
    /// they revoke.
    pub fn recover_revocations(&self, id: SpaceId, proofs: &[Vec<u8>]) -> HostResult<()> {
        let revocations = self.index_revocations(id, proofs)?;
        if let Some(sessions) = self.2.sessions.get() {
            sessions.end_revoked(&revocations);
        }
        Ok(())
    }

    /// As [`Self::recover_revocations`] for a [`Revocations`] provider, which
    /// must not call the session registry. Each session's next use ends it.
    pub(super) fn index_revocations(
        &self,
        id: SpaceId,
        proofs: &[Vec<u8>],
    ) -> HostResult<Vec<Revocation>> {
        let revocations = decode_proofs(id, proofs)?;
        if !revocations.is_empty() {
            self.put_on_record(id, revocations.iter().map(|r| &r.target))?;
        }
        Ok(revocations)
    }

    fn on_record(
        &self,
        issuer: &MlDsa65Did,
        id: DelegationId,
        delegate: &MlDsa65Did,
    ) -> Option<bool> {
        let targets = self.2.targets.read().ok()?;
        Some(
            targets.contains(&(issuer.digest(), id.to_vec()))
                || targets.contains(&(issuer.digest(), delegate.digest().to_vec())),
        )
    }

    /// Adds an issuer's revocations to the database and then to the set that
    /// every check reads.
    fn put_on_record<'a>(
        &self,
        issuer: SpaceId,
        targets: impl Iterator<Item = &'a Target> + Clone,
    ) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for target in targets.clone() {
            index_target(&tx, issuer, target)?;
        }
        tx.commit()?;
        drop(db);
        self.2
            .targets
            .write()
            .map_err(|_| "Revocation records unavailable")?
            .extend(targets.map(|target| (issuer, target_bytes(target))));
        Ok(())
    }

    /// The provider that asks this catalog first. `sessions` are those of the
    /// server that uses the provider.
    pub(super) fn provider(
        self: &Arc<Self>,
        external: Arc<dyn Revocations>,
        directory: std::sync::Weak<super::create::Shared>,
        sessions: &Sessions,
    ) -> HostResult<Arc<dyn Revocations>> {
        self.2
            .sessions
            .set(sessions.clone())
            .map_err(|_| "The directory already has a server")?;
        Ok(Arc::new(IndexedRevocations {
            catalog: self.clone(),
            external,
            directory,
        }))
    }

    pub fn schedule(&self, id: SpaceId, next: Option<SystemTime>) -> HostResult<()> {
        if let Some(time) = next {
            self.db().execute(
                "INSERT OR REPLACE INTO next_due VALUES(?,?)",
                params![id, nanos(time)?],
            )?;
        } else {
            self.db()
                .execute("DELETE FROM next_due WHERE space_id=?", [id])?;
        }
        Ok(())
    }

    /// Arms the durable wake for `at`, in milliseconds since the start of 1970,
    /// and keeps an earlier one. People choose this time, so one outside the
    /// range of the timer is moved into it.
    pub fn wake_by(&self, id: SpaceId, at: i64) -> HostResult<()> {
        wake_by(&self.db(), id, at)
    }

    /// Moves the wakes of these spaces to `next`.
    pub fn postpone(&self, ids: &[SpaceId], next: SystemTime) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for id in ids {
            tx.execute(
                "UPDATE next_due SET deadline=? WHERE space_id=?",
                params![nanos(next)?, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn earliest(&self) -> HostResult<Option<SystemTime>> {
        let time: Option<u64> = self
            .db()
            .query_row(
                "SELECT deadline FROM next_due ORDER BY deadline LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(time.map(|n| UNIX_EPOCH + Duration::from_nanos(n)))
    }

    pub fn is_due(&self, id: SpaceId, now: SystemTime) -> HostResult<bool> {
        Ok(self
            .db()
            .prepare("SELECT 1 FROM next_due WHERE space_id=? AND deadline<=?")?
            .exists(params![id, nanos(now)?])?)
    }

    pub fn due(&self, now: SystemTime) -> HostResult<Vec<SpaceId>> {
        let db = self.db();
        let mut rows = db.prepare(
            "SELECT space_id FROM next_due WHERE deadline<=? ORDER BY deadline,space_id",
        )?;
        Ok(rows
            .query_map([nanos(now)?], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    pub fn replace_follows(&self, id: SpaceId, follows: &[Follow]) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM follows WHERE space_id=?", [id])?;
        for f in follows {
            tx.execute(
                "INSERT INTO follows VALUES(?,?,?,?)",
                [id, f.source_space, f.lineage.0, f.publisher],
            )?;
        }
        rebuild_edges(&tx, id)?;
        tx.commit()?;
        Ok(())
    }

    pub fn follows(&self, id: SpaceId) -> HostResult<Vec<Follow>> {
        let db = self.db();
        let mut rows = db.prepare(
            "SELECT source_space,lineage,publisher FROM follows
            WHERE space_id=? ORDER BY source_space,lineage",
        )?;
        Ok(rows
            .query_map([id], |r| {
                Ok(Follow {
                    source_space: r.get(0)?,
                    lineage: LineageId(r.get(1)?),
                    publisher: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?)
    }

    pub fn followers(&self, source: SpaceId, lineage: LineageId) -> HostResult<Vec<SpaceId>> {
        let db = self.db();
        let mut rows = db.prepare(
            "SELECT space_id FROM follows WHERE source_space=? AND lineage=? ORDER BY space_id",
        )?;
        Ok(rows
            .query_map([source, lineage.0], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }
}

fn nanos(time: SystemTime) -> HostResult<i64> {
    Ok(time.duration_since(UNIX_EPOCH)?.as_nanos().try_into()?)
}

fn charge(tx: &Connection, id: SpaceId, owner: SpaceId, creating: bool) -> HostResult<()> {
    tx.execute(
        "INSERT INTO active VALUES(?,?,?)",
        params![id, owner, creating],
    )?;
    if tx.execute(
        "INSERT OR IGNORE INTO charged VALUES(?,?)",
        params![id, owner],
    )? == 1
    {
        tx.execute(
            "INSERT INTO creators VALUES(?,1) ON CONFLICT(owner) DO UPDATE SET spaces=spaces+1",
            [owner],
        )?;
    }
    Ok(())
}

fn credit_charged(tx: &Connection, id: SpaceId) -> HostResult<bool> {
    let Some(owner) = tx
        .query_row("SELECT owner FROM charged WHERE space_id=?", [id], |r| {
            r.get::<_, SpaceId>(0)
        })
        .optional()?
    else {
        return Ok(false);
    };
    tx.execute("DELETE FROM charged WHERE space_id=?", [id])?;
    tx.execute(
        "UPDATE creators SET spaces=spaces-1 WHERE owner=? AND spaces>0",
        [owner],
    )?;
    tx.execute("DELETE FROM creators WHERE spaces<=0 AND owner=?", [owner])?;
    Ok(true)
}

fn wake_by(db: &Connection, id: SpaceId, at: i64) -> HostResult<()> {
    db.execute(
        "INSERT INTO next_due VALUES(?,?) ON CONFLICT(space_id)
         DO UPDATE SET deadline=excluded.deadline WHERE excluded.deadline<deadline",
        params![id, at.max(0).saturating_mul(1_000_000)],
    )?;
    Ok(())
}

/// Reads when an event of the space whose files are in `root` is due, in
/// milliseconds since the start of 1970. If that cannot be read, the space opens
/// once.
pub(super) fn stored_due(root: &Path, id: SpaceId) -> HostResult<Option<i64>> {
    let file = layout::locate(&root.join("data"), id)?.join("space.sqlite");
    if !file.try_exists()? {
        return Ok(None);
    }
    Ok(commonfabric_core_store::binding::next_due_at(&file).unwrap_or(Some(0)))
}

/// Only catalog-less deployments need discovery. Schema and initial work
/// commit together, so an interrupted import can start from the beginning.
fn import_directory(root: &Path, tx: &Connection) -> HostResult<()> {
    for id in entries(&root.join("records"))? {
        match read_registration(root, id)? {
            Registration::Active { owner, .. } => {
                charge(tx, id, owner, false)?;
                if let Some(at) = stored_due(root, id)? {
                    wake_by(tx, id, at)?;
                }
            }
            Registration::Deleted => {
                let journal = layout::locate(&root.join("restore"), id)?;
                if journal.try_exists()? {
                    index_proofs(tx, id, &read_restore(&journal)?.revocations)?;
                }
            }
            _ => return Err("Missing imported record".into()),
        }
    }
    let mut unpublished = vec![];
    let mut deleted = vec![];
    for id in entries(&root.join("data"))? {
        match read_registration(root, id)? {
            Registration::Active { .. } => {}
            Registration::Unknown if super::create::unfinished(root, id)? => unpublished.push(id),
            Registration::Unknown => {
                return Err(unregistered(root)?.ok_or("Missing registration")?.into());
            }
            _ => deleted.push(id),
        }
    }
    // Every space with content is registered, so the rest can go.
    for id in unpublished {
        super::create::abandon_creation(root, id)?;
    }
    for id in deleted {
        let removed =
            super::create::remove_deleted(root, id, |revoked| index_proofs(tx, id, revoked));
        if let Err(error) = removed {
            crate::auth::log_error("Cannot remove a deleted space", error);
            tx.execute("INSERT INTO active VALUES(?1,?1,0)", [id])?;
        }
    }
    Ok(())
}

/// Tells an operator which registrations are missing. The server serves a
/// space only under its registration, so the directory keeps files that have
/// none and does not open. Gives nothing if no space with content lacks one.
pub(super) fn unregistered(root: &Path) -> HostResult<Option<String>> {
    let mut missing = vec![];
    for id in entries(&root.join("data"))? {
        if matches!(read_registration(root, id)?, Registration::Unknown)
            && !super::create::unfinished(root, id)?
        {
            missing.push(id);
        }
    }
    Ok((!missing.is_empty()).then(|| missing_registrations(root, &missing)))
}

/// Tells an operator what to do about `missing`, whose files have no
/// registration.
pub(super) fn missing_registrations(root: &Path, missing: &[SpaceId]) -> String {
    let records = root.join("records");
    let mut message = format!(
        "No registration in {} for {} of the spaces in {}",
        records.display(),
        missing.len(),
        root.join("data").display(),
    );
    // The two shards find a file and keep its identifier out of the log.
    for (n, id) in missing.iter().take(5).enumerate() {
        let path = layout::sharded_path(Path::new("records"), *id);
        let shard = path.parent().expect("sharded path").display();
        let separator = if n == 0 { ":" } else { "," };
        message.push_str(&format!("{separator} {shard}/…"));
    }
    if missing.len() > 5 {
        message.push_str(", …");
    }
    message.push_str(
        ". Nothing was removed. Restore the files of `records` from the backup that \
         holds `data`, or move the directories of spaces that you do not want out of `data`.",
    );
    message
}

fn entries(tree: &Path) -> HostResult<Vec<SpaceId>> {
    let mut ids = vec![];
    for entry in fs::read_dir(tree)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or("Invalid directory key")?;
        if name.starts_with(".tmp") {
            continue;
        }
        if let Some(id) = decode_hex(name) {
            ids.push(id);
        } else if name.len() == 2 && entry.file_type()?.is_dir() {
            for second in fs::read_dir(entry.path())? {
                let second = second?;
                if !second.file_type()?.is_dir() {
                    return Err("Invalid directory shard".into());
                }
                for leaf in fs::read_dir(second.path())? {
                    let leaf = leaf?;
                    let key = leaf.file_name();
                    let key = key.to_str().ok_or("Invalid directory key")?;
                    if key.starts_with(".tmp") {
                        continue;
                    }
                    let id = decode_hex(key).ok_or("Invalid directory key")?;
                    if layout::sharded_path(tree, id) != leaf.path() {
                        return Err("Misplaced directory entry".into());
                    }
                    ids.push(id);
                }
            }
        } else {
            return Err("Invalid directory key".into());
        }
    }
    Ok(ids)
}

/// Queries the catalog and then the deployment provider.
struct IndexedRevocations {
    directory: std::sync::Weak<super::create::Shared>,
    catalog: Arc<Catalog>,
    external: Arc<dyn Revocations>,
}

impl Revocations for IndexedRevocations {
    fn establish_home(&self, genesis: &commonfabric_core_abi::space::Genesis) -> HostResult<()> {
        if !self.external.local_only() {
            return Err("Home unavailable".into());
        }
        let id = genesis.space_id;
        if let Some(directory) = self.directory.upgrade()
            && matches!(
                read_registration(&directory.root, id),
                Ok(Registration::Unknown)
            )
            && let Ok(turn) = directory.available(id)
        {
            // The directory checks the genesis signature and enforces
            // creation policy. Only a published Home can answer revocations.
            let actor = commonfabric_core_store::events::PrincipalId(id);
            directory.create(actor, genesis, turn, Vec::new())?;
        }
        Ok(())
    }

    fn revoked(
        &self,
        issuer: &MlDsa65Did,
        id: DelegationId,
        delegate: &MlDsa65Did,
    ) -> Option<bool> {
        if self.catalog.on_record(issuer, id, delegate)? {
            return Some(true);
        }
        if self.external.local_only() {
            // IDENT-21. A local index miss says nothing about a foreign issuer.
            if !self.directory.upgrade()?.hosts_home(issuer.digest()) {
                return None;
            }
            // The home can have put revocations on record just now.
            if self.catalog.on_record(issuer, id, delegate)? {
                return Some(true);
            }
        }
        self.external.revoked(issuer, id, delegate)
    }

    fn record(&self, issuer: &MlDsa65Did, target: &Target) -> HostResult<()> {
        self.external.record(issuer, target)?;
        self.catalog
            .put_on_record(issuer.digest(), std::iter::once(target))
    }
}

fn target_bytes(target: &Target) -> Vec<u8> {
    match target {
        Target::Id(link) => link.to_vec(),
        Target::Delegate(key) => key.digest().to_vec(),
    }
}

fn index_target(db: &Connection, id: SpaceId, target: &Target) -> HostResult<()> {
    db.execute(
        "INSERT OR IGNORE INTO revocations VALUES(?,?)",
        params![id, target_bytes(target)],
    )?;
    Ok(())
}

fn decode_proofs(id: SpaceId, proofs: &[Vec<u8>]) -> HostResult<Vec<Revocation>> {
    proofs
        .iter()
        .map(|bytes| {
            let proof = Revocation::decode_stored(bytes)?;
            if proof.issuer.digest() != id {
                return Err("Invalid revocation issuer".into());
            }
            Ok(proof)
        })
        .collect()
}

fn index_proofs(db: &Connection, id: SpaceId, proofs: &[Vec<u8>]) -> HostResult<()> {
    for proof in decode_proofs(id, proofs)? {
        index_target(db, id, &proof.target)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EdgeKind {
    DerivedExport = 0,
    RuleTrigger = 1,
}

// UNION visits each ancestor once, including in reciprocal rule graphs.
// Only registration changes pay for walking upstream.
fn mark_backed(db: &Connection) -> HostResult<()> {
    db.execute_batch("WITH RECURSIVE backed(id) AS (
        SELECT source_space FROM dep_edges WHERE kind=1
        UNION SELECT source_space FROM rule_watches WHERE upstream=1
        UNION SELECT e.source_space FROM dep_edges e JOIN backed b ON e.consumer=b.id WHERE e.kind=0
    ) UPDATE dep_edges SET rule_backed=consumer IN backed WHERE kind=0 AND rule_backed<>(consumer IN backed)")?;
    Ok(())
}

// Keep subscriptions and release follows independent. Removing a follow
// cannot remove a projection of the same source or turn it into a rule.
fn rebuild_edges(db: &Connection, id: SpaceId) -> HostResult<()> {
    db.execute("DELETE FROM dep_edges WHERE consumer=?", [id])?;
    db.execute(
        "INSERT OR IGNORE INTO dep_edges(consumer,source_space,kind)
        SELECT consumer,source_space,kind FROM mounted_sources WHERE consumer=?1
        UNION ALL SELECT consumer,source_space,kind FROM view_sources WHERE consumer=?1
        UNION ALL SELECT consumer,source_space,0 FROM export_consumers WHERE consumer=?1
        UNION ALL SELECT space_id,source_space,0 FROM follows WHERE space_id=?1",
        [id],
    )?;
    mark_backed(db)
}

impl Catalog {
    pub(super) fn replace_views(
        &self,
        consumer: SpaceId,
        edges: &std::collections::BTreeMap<SpaceId, EdgeKind>,
    ) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM view_sources WHERE consumer=?", [consumer])?;
        for (&source, &kind) in edges {
            tx.execute(
                "INSERT INTO view_sources VALUES(?,?,?)",
                params![consumer, source, kind as u8],
            )?;
        }
        rebuild_edges(&tx, consumer)?;
        tx.commit()?;
        Ok(())
    }

    pub fn replace_edges(
        &self,
        consumer: SpaceId,
        edges: &[(SpaceId, EdgeKind)],
    ) -> HostResult<()> {
        self.replace_dependencies(consumer, edges, &[])
    }

    pub fn parked_consumers(&self, source: SpaceId, key: ExportKey) -> HostResult<usize> {
        Ok(self.db().query_row(
            "SELECT count(*) FROM export_consumers WHERE source_space=? AND export_key=?
            AND NOT EXISTS (SELECT 1 FROM active WHERE space_id=consumer)",
            params![source, rmp_serde::to_vec(&key)?],
            |r| r.get(0),
        )?)
    }

    pub(super) fn mounted_exports(
        &self,
        consumer: SpaceId,
    ) -> HostResult<BTreeSet<(SpaceId, ExportKey)>> {
        let db = self.db();
        let mut stmt = db.prepare_cached(
            "SELECT source_space,export_key FROM export_consumers WHERE consumer=?",
        )?;
        let mut rows = stmt.query([consumer])?;
        let mut exports = BTreeSet::new();
        while let Some(row) = rows.next()? {
            exports.insert((
                row.get(0)?,
                rmp_serde::from_slice(&row.get::<_, Vec<u8>>(1)?)?,
            ));
        }
        Ok(exports)
    }

    pub fn replace_dependencies(
        &self,
        consumer: SpaceId,
        edges: &[(SpaceId, EdgeKind)],
        exports: &[(SpaceId, ExportKey)],
    ) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM mounted_sources WHERE consumer=?", [consumer])?;
        tx.execute("DELETE FROM export_consumers WHERE consumer=?", [consumer])?;
        for &(source, key) in exports {
            tx.execute(
                "INSERT OR IGNORE INTO export_consumers VALUES(?,?,?)",
                params![source, rmp_serde::to_vec(&key)?, consumer],
            )?;
        }
        for &(source, kind) in edges {
            tx.execute(
                "INSERT OR IGNORE INTO mounted_sources(consumer,source_space,kind) VALUES(?,?,?)",
                params![consumer, source, kind as u8],
            )?;
        }
        rebuild_edges(&tx, consumer)?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn parked_downstream(&self, source: SpaceId) -> HostResult<usize> {
        Ok(self.db().query_row("SELECT count(DISTINCT consumer) FROM dep_edges WHERE source_space=? AND NOT EXISTS (SELECT 1 FROM active WHERE space_id=consumer)",[source],|r|r.get(0))?)
    }

    pub(super) fn queue_rules(
        &self,
        source: SpaceId,
        cut: (u64, u64),
        writer: &super::routing::RuleWriter,
        targets: &BTreeSet<SpaceId>,
    ) -> HostResult<()> {
        if targets.is_empty() {
            return Ok(());
        }
        let bytes = rmp_serde::to_vec_named(writer)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        for target in targets {
            tx.execute("INSERT INTO rule_intents(consumer,source,generation,position,writer) VALUES(?,?,?,?,?)
                ON CONFLICT(consumer,source,generation,position) DO NOTHING",params![target,source,cut.0,cut.1,bytes])?;
        }
        // The intent survives a failed queue insertion. Keep the first
        // writer even if another notification retries the same cut.
        tx.commit()?;
        Self::enqueue_intents(&mut db, Some(source))
    }

    /// Whether a later change of the same source also waits to run the rules of
    /// the same consumer.
    pub(super) fn superseded(&self, cause: &PendingRule) -> HostResult<bool> {
        let cut = cause.cut;
        Ok(self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM rule_queue
             WHERE consumer=? AND source=? AND (generation,position)>(?,?))",
            params![cause.consumer, cut.source, cut.generation, cut.position],
            |row| row.get(0),
        )?)
    }

    pub(super) fn recover_intents(&self) -> HostResult<()> {
        Self::enqueue_intents(&mut self.db(), None)
    }

    fn enqueue_intents(db: &mut Connection, source: Option<SpaceId>) -> HostResult<()> {
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO rule_queue(consumer,source,generation,position,writer)
             SELECT consumer,source,generation,position,writer FROM rule_intents
             WHERE ?1 IS NULL OR source=?1 ORDER BY rowid
             ON CONFLICT(consumer,source,generation,position) DO NOTHING",
            [source],
        )?;
        tx.execute(
            "DELETE FROM rule_intents WHERE ?1 IS NULL OR source=?1",
            [source],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn pending_rules(&self, cut: Option<RuleCut>) -> HostResult<Vec<PendingRule>> {
        let db = self.db();
        let mut stmt = db.prepare_cached(
            "SELECT id,consumer,source,generation,position,writer FROM rule_queue
             WHERE ?1 IS NULL OR (source=?1 AND generation=?2 AND position=?3) ORDER BY id",
        )?;
        let mut rows = stmt.query(params![
            cut.map(|c| c.source),
            cut.map(|c| c.generation),
            cut.map(|c| c.position)
        ])?;
        let mut causes = Vec::new();
        while let Some(row) = rows.next()? {
            causes.push(PendingRule {
                id: row.get(0)?,
                consumer: row.get(1)?,
                cut: RuleCut {
                    source: row.get(2)?,
                    generation: row.get(3)?,
                    position: row.get(4)?,
                },
                writer: rmp_serde::from_slice(&row.get::<_, Vec<u8>>(5)?)?,
            });
        }
        Ok(causes)
    }

    pub(super) fn finish_rules(&self, ids: &[i64]) -> HostResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut db = self.db();
        let tx = db.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM rule_queue WHERE id=?", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Removes those of the rules `older` that an earlier change of the same
    /// source queued for the same consumer as rule `id`. Returns the removed
    /// ones.
    pub(super) fn supersede_rules(&self, id: i64, older: &[i64]) -> HostResult<Vec<i64>> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let mut removed = Vec::new();
        for &old in older {
            let changed = tx.execute(
                "DELETE FROM rule_queue WHERE id=?1 AND id<?2 AND (consumer,source)=
                 (SELECT consumer,source FROM rule_queue WHERE id=?2)",
                [old, id],
            )?;
            if changed == 1 {
                removed.push(old);
            }
        }
        tx.commit()?;
        Ok(removed)
    }

    pub(super) fn triggers_rule(&self, source: SpaceId, consumer: SpaceId) -> HostResult<bool> {
        Ok(self
            .db()
            .prepare_cached(
                "SELECT 1 FROM dep_edges WHERE source_space=? AND consumer=? AND kind=1",
            )?
            .exists(params![source, consumer])?)
    }

    pub fn parked_wakes(&self, source: SpaceId) -> HostResult<Vec<SpaceId>> {
        self.rule_wakes(source, false)
    }

    // A space can remain open between waves without a subscriber. Include
    // those rule targets in delivery, but exclude them from parked counts.
    pub(super) fn rule_wakes(
        &self,
        source: SpaceId,
        include_open: bool,
    ) -> HostResult<Vec<SpaceId>> {
        let db = self.db();
        let mut stmt = db.prepare_cached(
            "SELECT DISTINCT consumer FROM dep_edges INDEXED BY parked_rules
          WHERE source_space=? AND (kind=1 OR rule_backed=1)
          AND (? OR rule_backed=1 OR NOT EXISTS (SELECT 1 FROM active WHERE space_id=consumer)) ORDER BY consumer",
        )?;
        Ok(stmt
            .query_map(params![source, include_open], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn drain_lock(&self, peer: SpaceId, watch: &RuleWatch) -> Arc<Mutex<()>> {
        let key = (peer, watch.source_space, watch.consumer, watch.watch);
        let mut drains = self.1.lock().unwrap();
        if let Some(lock) = drains.get(&key).and_then(std::sync::Weak::upgrade) {
            return lock;
        }
        drains.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::default();
        drains.insert(key, Arc::downgrade(&lock));
        lock
    }

    pub(crate) fn pending_ends(&self, peer: SpaceId) -> HostResult<Vec<RuleWatch>> {
        self.peer_watches(peer, 2)
    }

    pub fn save_watch(&self, peer: SpaceId, w: &RuleWatch) -> HostResult<()> {
        self.store_watch(peer, w, false, false)
    }

    pub fn register_consumer(&self, peer: SpaceId, w: &RuleWatch) -> HostResult<()> {
        self.store_watch(peer, w, true, false)
    }

    /// A late reply cannot recreate a canceled watch or rewind its cursor.
    pub(crate) fn acknowledge_watch(&self, peer: SpaceId, w: &RuleWatch) -> HostResult<()> {
        self.store_watch(peer, w, true, true)
    }

    fn store_watch(
        &self,
        peer: SpaceId,
        w: &RuleWatch,
        upstream: bool,
        require_existing: bool,
    ) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        // A canceled consumer (-1) and a pending source revocation (2)
        // reserve the stream identity even across a directory restart.
        if tx.prepare("SELECT 1 FROM rule_watches WHERE peer=? AND source_space=? AND consumer=? AND watch=? AND upstream=?")?
            .exists(params![peer, w.source_space, w.consumer, w.watch, if upstream {2} else {-1}])? {
            return Err("RuleWatch canceled".into());
        }
        let prior = tx
            .query_row(
                "SELECT registration FROM rule_watches
             WHERE peer=? AND source_space=? AND consumer=? AND watch=? AND upstream=?",
                params![peer, w.source_space, w.consumer, w.watch, upstream],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()?;
        let mut merged;
        let mut w = w;
        if let Some(bytes) = prior {
            let old: RuleWatch = rmp_serde::from_slice(&bytes)?;
            if require_existing && old.same_watch(w) {
                merged = w.clone();
                merged.advance_from(&old);
                w = &merged;
            }
            if old.latest_state != w.latest_state
                || old.source_gen > w.source_gen
                || old.acked_by_gen.iter().any(|(g, a)| {
                    w.acked_by_gen.get(g).is_none_or(|b| {
                        b.last < a.last || b.verified_through_batch < a.verified_through_batch
                    })
                })
            {
                return Err("Stale RuleWatch cursor".into());
            }
            if old == *w {
                return Ok(());
            }
        } else {
            if require_existing {
                return Err("RuleWatch canceled".into());
            }
            tx.execute(
                "INSERT INTO rule_watches VALUES(?,?,?,?,?,?)",
                params![
                    peer,
                    w.source_space,
                    w.consumer,
                    w.watch,
                    rmp_serde::to_vec(w)?,
                    upstream
                ],
            )?;
            mark_backed(&tx)?;
            tx.commit()?;
            return Ok(());
        }
        tx.execute(
            "UPDATE rule_watches SET registration=?
             WHERE peer=? AND source_space=? AND consumer=? AND watch=? AND upstream=?",
            params![
                rmp_serde::to_vec(w)?,
                peer,
                w.source_space,
                w.consumer,
                w.watch,
                upstream
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn cancel_watch(&self, peer: SpaceId, w: &RuleWatch, upstream: bool) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        if upstream {
            tx.execute("DELETE FROM rule_watches WHERE peer=? AND source_space=? AND consumer=? AND watch=? AND upstream=1",
                params![peer,w.source_space,w.consumer,w.watch])?;
        } else {
            tx.execute("UPDATE rule_watches SET upstream=-1 WHERE peer=? AND source_space=? AND consumer=? AND watch=? AND upstream=0",
                params![peer,w.source_space,w.consumer,w.watch])?;
        }
        mark_backed(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn defer_revocation(&self, peer: SpaceId, w: &RuleWatch) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("UPDATE rule_watches SET upstream=2 WHERE peer=? AND source_space=? AND consumer=? AND watch=? AND upstream=1",
            params![peer,w.source_space,w.consumer,w.watch])?;
        mark_backed(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn pending_revocation(&self, peer: SpaceId, w: &RuleWatch) -> HostResult<bool> {
        Ok(self.watch_in_state(peer, w, 2)?.is_some())
    }

    pub(crate) fn confirm_revocation(&self, peer: SpaceId, w: &RuleWatch) -> HostResult<()> {
        let Some(pending) = self.watch_in_state(peer, w, 2)? else {
            return Ok(());
        };
        self.db().execute("DELETE FROM rule_watches WHERE peer=? AND source_space=? AND consumer=? AND watch=? AND upstream=2 AND registration=?",
            params![peer,w.source_space,w.consumer,w.watch, rmp_serde::to_vec(&pending)?])?;
        Ok(())
    }

    pub fn watches(&self, peer: SpaceId) -> HostResult<Vec<RuleWatch>> {
        self.peer_watches(peer, 0)
    }

    fn peer_watches(&self, peer: SpaceId, state: i32) -> HostResult<Vec<RuleWatch>> {
        let db = self.db();
        let mut stmt =
            db.prepare("SELECT registration FROM rule_watches WHERE peer=? AND upstream=?")?;
        stmt.query_map(params![peer, state], |r| r.get::<_, Vec<u8>>(0))?
            .map(|bytes| Ok(rmp_serde::from_slice(&bytes?)?))
            .collect()
    }
}

impl super::Directory {
    pub fn dependency_catalog(&self) -> &Catalog {
        &self.shared.catalog
    }
}

impl Catalog {
    // Registration identity is stable while acknowledgments advance.
    pub(super) fn registered_watch(
        &self,
        peer: SpaceId,
        watch: &RuleWatch,
    ) -> HostResult<Option<RuleWatch>> {
        self.watch_in_state(peer, watch, 1)
    }

    pub(crate) fn watch_in_state(
        &self,
        peer: SpaceId,
        watch: &RuleWatch,
        state: i32,
    ) -> HostResult<Option<RuleWatch>> {
        let bytes = self
            .db()
            .query_row(
                "SELECT registration FROM rule_watches
             WHERE peer=? AND source_space=? AND consumer=? AND watch=? AND upstream=?",
                params![peer, watch.source_space, watch.consumer, watch.watch, state],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()?;
        Ok(bytes
            .map(|b| rmp_serde::from_slice::<RuleWatch>(&b))
            .transpose()?
            .filter(|current| current.same_watch(watch)))
    }

    pub fn source_watches(&self, source: SpaceId) -> HostResult<Vec<(SpaceId, RuleWatch)>> {
        let db = self.db();
        let mut stmt = db.prepare(
            "SELECT peer,registration FROM rule_watches WHERE source_space=? AND upstream IN (1,2)",
        )?;
        stmt.query_map([source], |r| Ok((r.get(0)?, r.get::<_, Vec<u8>>(1)?)))?
            .map(|row| {
                let (peer, bytes) = row?;
                Ok((peer, rmp_serde::from_slice(&bytes)?))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server goes back to the program before this one when a release fails.
    #[test]
    fn an_older_server_reads_the_stored_writers() -> HostResult<()> {
        use commonfabric_core_store::{
            binding::{Began, Store},
            events::PrincipalId,
            space::Provenance,
        };
        #[derive(serde::Deserialize)]
        struct Older {
            actor: PrincipalId,
            session: Option<SpaceId>,
            proof: Option<Provenance>,
        }
        let dir = tempfile::tempdir()?;
        let actor = PrincipalId([1; 32]);
        let writer = super::super::routing::RuleWriter::of_chain(Began {
            person: actor,
            by_time: true,
        });
        let consumers = BTreeSet::from([[2; 32]]);
        let mut store = Store::open(dir.path().join("space.sqlite"))?;
        store.install_origins()?;
        super::super::restore::stage_engine_intent(&store, &writer, &consumers)?;
        let catalog = Catalog::open(dir.path(), false)?;
        catalog.queue_rules([3; 32], (0, 1), &writer, &consumers)?;
        let queued = "SELECT writer FROM rule_queue";
        let queued: Vec<u8> = catalog.db().query_row(queued, [], |r| r.get(0))?;
        for bytes in [store.engine_intent()?.unwrap().writer, queued] {
            let older: Older = rmp_serde::from_slice(&bytes)?;
            assert_eq!(older.actor, actor);
            assert!(older.session.is_none() && older.proof.is_none());
        }
        Ok(())
    }

    #[test]
    fn a_wake_keeps_an_earlier_one_and_accepts_every_time() -> HostResult<()> {
        let dir = tempfile::tempdir()?;
        let catalog = Catalog::open(dir.path(), false)?;
        let millis = |ms| UNIX_EPOCH + Duration::from_millis(ms);
        catalog.wake_by([1; 32], 50)?;
        assert_eq!(catalog.earliest()?, Some(millis(50)));
        catalog.wake_by([1; 32], 70)?;
        assert_eq!(catalog.earliest()?, Some(millis(50)));
        catalog.wake_by([1; 32], 20)?;
        assert_eq!(catalog.earliest()?, Some(millis(20)));

        catalog.wake_by([2; 32], i64::MIN)?;
        assert_eq!(catalog.due(UNIX_EPOCH)?, [[2; 32]]);
        catalog.schedule([1; 32], None)?;
        catalog.schedule([2; 32], None)?;
        catalog.wake_by([1; 32], i64::MAX)?;
        assert!(catalog.earliest()? > Some(millis(8_000_000_000_000)));
        // Only a space with a wake can be postponed.
        catalog.postpone(&[[1; 32], [3; 32]], millis(90))?;
        assert_eq!(catalog.due(millis(90))?, [[1; 32]]);
        Ok(())
    }

    /// Regression test for 1.A7: upgrading a pre-`charged` catalog that holds a
    /// parked space must not charge that space a second time when it wakes,
    /// both when `records/` is absent (catalog-only) and when `records/` holds
    /// the parked space's registration on disk.
    #[test]
    fn upgraded_catalog_does_not_double_charge_parked_space() {
        // Case 1: catalog-only upgrade (no `records/` directory on disk).
        {
            let dir = tempfile::tempdir().unwrap();
            let (a, x, y, z, w) = ([1u8; 32], [2u8; 32], [3u8; 32], [4u8; 32], [5u8; 32]);
            {
                let catalog = Catalog::open(dir.path(), false).unwrap();
                assert!(catalog.reserve(x, a, 2).unwrap());
                catalog.mark_open(x, a).unwrap();
                assert!(catalog.reserve(y, a, 2).unwrap());
                catalog.mark_open(y, a).unwrap();
                catalog.parked(x).unwrap();
                // Emulate pre-upgrade schema without `charged` / `legacy_charges`.
                catalog
                    .db()
                    .execute_batch("DROP TABLE charged; DROP TABLE legacy_charges;")
                    .unwrap();
            }
            let catalog = Catalog::open(dir.path(), false).unwrap();
            // Waking parked X and then deleting it must leave count == 1 (only Y).
            catalog.mark_open(x, a).unwrap();
            catalog.release(x).unwrap();
            assert!(
                catalog.reserve(z, a, 2).unwrap(),
                "creator over-counted after upgrade: Y alone fills a limit of 2"
            );
            catalog.mark_open(z, a).unwrap();
            assert!(
                !catalog.reserve(w, a, 2).unwrap(),
                "limit 2 must still be enforced after upgrade"
            );
        }

        // Case 2: on-disk directory upgrade where `records/` holds parked X.
        // Deleting or crediting X without waking it first must also credit once,
        // and an arriving space W must still be charged normally.
        {
            let dir = tempfile::tempdir().unwrap();
            let (a, x, y, z, w) = ([11u8; 32], [12u8; 32], [13u8; 32], [14u8; 32], [15u8; 32]);
            {
                let catalog = Catalog::open(dir.path(), false).unwrap();
                assert!(catalog.reserve(x, a, 2).unwrap());
                catalog.mark_open(x, a).unwrap();
                assert!(catalog.reserve(y, a, 2).unwrap());
                catalog.mark_open(y, a).unwrap();
                catalog.parked(x).unwrap();
                // Write parked X's active registration under `records/`.
                let rec_path = layout::sharded_path(&dir.path().join("records"), x);
                fs::create_dir_all(rec_path.parent().unwrap()).unwrap();
                let record = Registration::Active {
                    owner: a,
                    genesis: [0; 32],
                    instance: [0; 32],
                    generation: 0,
                };
                fs::write(&rec_path, serde_json::to_vec(&record).unwrap()).unwrap();
                catalog
                    .db()
                    .execute_batch("DROP TABLE charged; DROP TABLE legacy_charges;")
                    .unwrap();
            }
            let catalog = Catalog::open(dir.path(), false).unwrap();
            // Waking X is a no-op (already backfilled into `charged` from records).
            catalog.mark_open(x, a).unwrap();
            assert!(!catalog.reserve(z, a, 2).unwrap(), "limit 2 still full");
            // Releasing X credits once, leaving room for Z.
            catalog.release(x).unwrap();
            assert!(catalog.reserve(z, a, 2).unwrap());
            catalog.mark_open(z, a).unwrap();
            assert!(!catalog.reserve(w, a, 2).unwrap());
        }
    }

    /// Regression test for F5: evict -> return -> delete must not double-credit.
    #[test]
    fn evict_return_delete_does_not_double_credit() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(dir.path(), false).unwrap();
        let (a, x, y, z, w) = ([1u8; 32], [2u8; 32], [3u8; 32], [4u8; 32], [5u8; 32]);
        assert!(catalog.reserve(x, a, 2).unwrap());
        catalog.mark_open(x, a).unwrap();
        assert!(catalog.reserve(y, a, 2).unwrap());
        catalog.mark_open(y, a).unwrap();
        assert!(!catalog.reserve(z, a, 2).unwrap(), "limit 2 reached");
        catalog.parked(x).unwrap();
        catalog.credit(x).unwrap();
        catalog.mark_open(x, a).unwrap();
        catalog.release(x).unwrap();
        assert!(catalog.reserve(z, a, 2).unwrap());
        catalog.mark_open(z, a).unwrap();
        assert!(
            !catalog.reserve(w, a, 2).unwrap(),
            "creator must not hold 3 live spaces against limit 2"
        );
    }

    /// Regression test for A7 (kills `A7_NORECORDS`): a pre-upgrade catalog
    /// whose parked space exists only as an on-disk `Registration::Active`
    /// record (with NO `active` table row) must backfill `charged` from
    /// `records/` with zero `legacy_charges`, credit cleanly if released
    /// without waking first, and never double-charge on reopen.
    #[test]
    fn upgraded_catalog_backfills_charged_from_on_disk_records_without_waking() {
        let dir = tempfile::tempdir().unwrap();
        let (a, x, y, z, w) = ([21u8; 32], [22u8; 32], [23u8; 32], [24u8; 32], [25u8; 32]);
        {
            let catalog = Catalog::open(dir.path(), false).unwrap();
            assert!(catalog.reserve(x, a, 2).unwrap());
            catalog.mark_open(x, a).unwrap();
            assert!(catalog.reserve(y, a, 2).unwrap());
            catalog.mark_open(y, a).unwrap();
            // Park X so it has NO row in `active`, only an on-disk Active record.
            catalog.parked(x).unwrap();
            let rec_path = layout::sharded_path(&dir.path().join("records"), x);
            fs::create_dir_all(rec_path.parent().unwrap()).unwrap();
            let record = Registration::Active {
                owner: a,
                genesis: [0; 32],
                instance: [0; 32],
                generation: 0,
            };
            fs::write(&rec_path, serde_json::to_vec(&record).unwrap()).unwrap();
            catalog
                .db()
                .execute_batch("DROP TABLE charged; DROP TABLE legacy_charges;")
                .unwrap();
        }

        // First open migrates: both X (from `records/`) and Y (from `active`)
        // must be in `charged`, with 0 legacy deficit.
        {
            let catalog = Catalog::open(dir.path(), false).unwrap();
            let (charged_count, legacy_sum): (i64, i64) = {
                let db = catalog.db();
                let charged: i64 = db
                    .query_row("SELECT COUNT(*) FROM charged", [], |r| r.get(0))
                    .unwrap();
                let legacy: i64 = db
                    .query_row(
                        "SELECT COALESCE(SUM(spaces), 0) FROM legacy_charges",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                (charged, legacy)
            };
            assert_eq!(
                charged_count, 2,
                "on-disk Active record for parked X must be backfilled into charged"
            );
            assert_eq!(
                legacy_sum, 0,
                "exact records/ backfill must leave zero legacy_charges"
            );
            // Limit 2 is full and waking X must not double-charge.
            assert!(!catalog.reserve(z, a, 2).unwrap());
        }

        // Second open is idempotent; releasing parked X WITHOUT waking it first
        // must credit `creators.spaces` immediately because X is in `charged`.
        let catalog = Catalog::open(dir.path(), false).unwrap();
        catalog.release(x).unwrap();
        assert!(
            catalog.reserve(z, a, 2).unwrap(),
            "releasing backfilled parked X without waking must free its creator slot"
        );
        catalog.mark_open(z, a).unwrap();
        assert!(
            !catalog.reserve(w, a, 2).unwrap(),
            "limit 2 must remain enforced after releasing X and reserving Z"
        );
    }
}
