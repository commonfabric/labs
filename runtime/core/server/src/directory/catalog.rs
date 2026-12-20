//! Sparse host indexes. An active row owns one unit of already charged quota.
//! Recovery can therefore finish either side of a record rename exactly once.

use super::{
    SpaceId,
    create::{Registration, read_registration},
    layout,
    restore::read_restore,
};
use crate::lifecycle::chain::Revocations;
use crate::peers::watch::RuleWatch;
use crate::{HostResult, auth::decode_hex};
use commonfabric_core_identity::{DelegationId, MlDsa65Did, Revocation, Target};
use commonfabric_core_ir::plan::LineageId;
use commonfabric_core_store::watermarks::ExportKey;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeSet;
use std::sync::{Arc, RwLock};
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

pub struct Catalog(Mutex<Connection>, Mutex<Drains>);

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
        let mut db = Connection::open(root.join("catalog.sqlite"))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")?;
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
        }
        tx.commit()?;
        Ok(Self(Mutex::new(db), Mutex::default()))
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
        let db = self.db();
        if db
            .prepare_cached("SELECT 1 FROM active WHERE space_id=? AND creating=0")?
            .exists([id])?
        {
            return Ok(());
        }
        db.execute(
            "INSERT INTO active(space_id,owner) VALUES(?,?)
            ON CONFLICT(space_id) DO UPDATE SET creating=0",
            [id, owner],
        )?;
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

    /// Indexes revocation proofs from a mounted space's restore journal so
    /// revocations recorded on another host are honoured locally.
    pub fn index_revocations(&self, id: SpaceId, proofs: &[Vec<u8>]) -> HostResult<()> {
        if proofs.is_empty() {
            return Ok(());
        }
        let mut db = self.db();
        let tx = db.transaction()?;
        index_proofs(&tx, id, proofs)?;
        tx.commit()?;
        Ok(())
    }

    /// Only after data removal. The tombstone and issuer proofs survive.
    pub fn release(&self, id: SpaceId) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        if !credit_charged(&tx, id)? {
            // Backward compatibility for catalogs where `active` held the
            // reservation before `charged` existed; a moved-in space that was
            // never charged on this host simply has no creator count to credit.
            if let Some(owner) = tx
                .query_row("SELECT owner FROM active WHERE space_id=?", [id], |r| {
                    r.get::<_, SpaceId>(0)
                })
                .optional()?
            {
                tx.execute(
                    "UPDATE creators SET spaces=spaces-1 WHERE owner=? AND spaces>0",
                    [owner],
                )?;
                tx.execute("DELETE FROM creators WHERE spaces<=0 AND owner=?", [owner])?;
            }
        }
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

    pub fn recover_revocations(&self, id: SpaceId, proofs: &[Vec<u8>]) -> HostResult<()> {
        if !proofs.is_empty() {
            let mut db = self.db();
            let tx = db.transaction()?;
            index_proofs(&tx, id, proofs)?;
            tx.commit()?;
        }
        Ok(())
    }

    pub(super) fn provider(
        self: &Arc<Self>,
        external: Arc<dyn Revocations>,
        directory: std::sync::Weak<super::create::Shared>,
    ) -> HostResult<Arc<dyn Revocations>> {
        let db = self.db();
        let mut query = db.prepare("SELECT issuer,target FROM revocations")?;
        let local = query
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Arc::new(IndexedRevocations {
            catalog: self.clone(),
            local: RwLock::new(local),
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

/// Only catalog-less deployments need discovery. Schema and initial work
/// commit together, so an interrupted import can start from the beginning.
fn import_directory(root: &Path, tx: &Connection) -> HostResult<()> {
    for id in entries(&root.join("records"))? {
        match read_registration(root, id)? {
            Registration::Active { owner, .. } => charge(tx, id, owner, false)?,
            Registration::Deleted => {
                let journal = layout::locate(&root.join("restore"), id)?;
                if journal.try_exists()? {
                    index_proofs(tx, id, &read_restore(&journal)?.revocations)?;
                }
            }
            _ => return Err("Missing imported record".into()),
        }
    }
    for id in entries(&root.join("data"))? {
        if !tx
            .prepare("SELECT 1 FROM active WHERE space_id=?")?
            .exists([id])?
        {
            if matches!(read_registration(root, id)?, Registration::Unknown) {
                super::create::remove_unpublished(root, id)?;
            } else {
                super::create::remove_data(root, id)?;
            }
        }
    }
    Ok(())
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

/// The two target domains have distinct widths (16-byte delegation ID or
/// 32-byte delegate digest). Queries also check the deployment provider.
struct IndexedRevocations {
    directory: std::sync::Weak<super::create::Shared>,
    local: RwLock<BTreeSet<(SpaceId, Vec<u8>)>>,
    catalog: Arc<Catalog>,
    external: Arc<dyn Revocations>,
}

impl Revocations for IndexedRevocations {
    fn revoked(
        &self,
        issuer: &MlDsa65Did,
        id: DelegationId,
        delegate: &MlDsa65Did,
    ) -> Option<bool> {
        let local = self.local.read().ok()?;
        if local.contains(&(issuer.digest(), id.to_vec()))
            || local.contains(&(issuer.digest(), delegate.digest().to_vec()))
        {
            Some(true)
        } else {
            drop(local);
            // IDENT-21. A local index miss says nothing about a foreign issuer.
            if self.external.local_only() && !self.directory.upgrade()?.hosts_home(issuer.digest())
            {
                return None;
            }
            self.external.revoked(issuer, id, delegate)
        }
    }

    fn record(&self, issuer: &MlDsa65Did, target: &Target) -> HostResult<()> {
        self.external.record(issuer, target)?;
        index_target(&self.catalog.db(), issuer.digest(), target)?;
        let bytes = match target {
            Target::Id(link) => link.to_vec(),
            Target::Delegate(key) => key.digest().to_vec(),
        };
        self.local
            .write()
            .expect("revocation index")
            .insert((issuer.digest(), bytes));
        Ok(())
    }
}

fn index_target(db: &Connection, id: SpaceId, target: &Target) -> HostResult<()> {
    let sql = "INSERT OR IGNORE INTO revocations VALUES(?,?)";
    match target {
        Target::Id(link) => db.execute(sql, params![id, link])?,
        Target::Delegate(key) => db.execute(sql, [id, key.digest()])?,
    };
    Ok(())
}

fn index_proofs(db: &Connection, id: SpaceId, proofs: &[Vec<u8>]) -> HostResult<()> {
    for bytes in proofs {
        let proof = Revocation::decode(bytes)?;
        if proof.issuer.digest() != id {
            return Err("Invalid revocation issuer".into());
        }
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
        let bytes = rmp_serde::to_vec(writer)?;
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
