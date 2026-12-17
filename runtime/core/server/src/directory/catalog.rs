//! Sparse host indexes. An active row owns one unit of already charged quota.
//! Recovery can therefore finish either side of a record rename exactly once.

use super::{
    SpaceId,
    create::{Registration, read_registration},
    layout,
    restore::read_restore,
};
use crate::lifecycle::chain::Revocations;
use crate::{HostResult, auth::decode_hex};
use commonfabric_core_identity::{DelegationId, MlDsa65Did, Revocation, Target};
use commonfabric_core_ir::plan::LineageId;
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

pub(super) struct Catalog(Mutex<Connection>);

pub(super) struct Active {
    pub id: SpaceId,
    pub owner: SpaceId,
    pub creating: bool,
}

impl Catalog {
    pub fn open(root: &Path, import: bool) -> HostResult<Self> {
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
        Ok(Self(Mutex::new(db)))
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

    /// Only after data removal. The tombstone and issuer proofs survive.
    pub fn release(&self, id: SpaceId) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        if tx.execute(
            "UPDATE creators SET spaces=spaces-1 WHERE owner=
            (SELECT owner FROM active WHERE space_id=?)",
            [id],
        )? != 1
        {
            return Err("Missing creation reservation".into());
        }
        tx.execute(
            "DELETE FROM creators WHERE spaces=0 AND owner=
            (SELECT owner FROM active WHERE space_id=?)",
            [id],
        )?;
        tx.execute("DELETE FROM active WHERE space_id=?", [id])?;
        tx.execute("DELETE FROM follows WHERE space_id=?", [id])?;
        tx.execute("DELETE FROM next_due WHERE space_id=?", [id])?;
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

    pub fn provider(
        self: &Arc<Self>,
        external: Arc<dyn Revocations>,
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
    tx.execute(
        "INSERT INTO creators VALUES(?,1) ON CONFLICT(owner) DO UPDATE SET spaces=spaces+1",
        [owner],
    )?;
    Ok(())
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
