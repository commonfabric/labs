//! Sparse host indexes. An active row owns one unit of already charged quota.
//! Recovery can therefore finish either side of a record rename exactly once.

use super::{
    SpaceId,
    application::RuleKey,
    create::{Registration, read_registration},
    layout,
    restore::read_restore,
};
use crate::lifecycle::{
    Sessions,
    chain::{Revocations, SessionLimits},
};
use crate::peers::watch::RuleWatch;
use crate::{HostResult, auth::decode_hex};
use commonfabric_core_identity::{DelegationId, MlDsa65Did, Revocation, Target};
use commonfabric_core_ir::plan::{LineageId, RuleId};
use commonfabric_core_store::{events::PrincipalId, watermarks::ExportKey};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeMap, BTreeSet};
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
    /// The rule firings between the change and the act that started the chain.
    pub depth: u32,
}

impl PendingRule {
    fn read(mut rows: rusqlite::Rows<'_>) -> HostResult<Vec<Self>> {
        let mut rules = Vec::new();
        while let Some(row) = rows.next()? {
            let mut writer: super::routing::RuleWriter =
                rmp_serde::from_slice(&row.get::<_, Vec<u8>>(5)?)?;
            writer.presses = stored_presses(row.get(7)?)?;
            let limits = writer.session.zip(row.get(8)?);
            writer.limits = limits.and_then(|(name, bytes)| SessionLimits::read(name, bytes));
            rules.push(Self {
                id: row.get(0)?,
                consumer: row.get(1)?,
                cut: RuleCut {
                    source: row.get(2)?,
                    generation: row.get(3)?,
                    position: row.get(4)?,
                },
                writer,
                depth: row.get(6)?,
            });
        }
        Ok(rules)
    }
}

/// The presses in a column of the rule queue. A server that knows no presses
/// leaves it empty.
fn stored_presses(column: Option<Vec<u8>>) -> HostResult<Vec<String>> {
    let presses = column.map(|bytes| rmp_serde::from_slice(&bytes));
    Ok(presses.transpose()?.unwrap_or_default())
}

fn presses_to_store(presses: &[String]) -> HostResult<Option<Vec<u8>>> {
    let some = Some(presses).filter(|presses| !presses.is_empty());
    Ok(some.map(rmp_serde::to_vec).transpose()?)
}

/// Adds the `more` presses that `presses` does not have.
pub(super) fn add_presses(presses: &mut Vec<String>, more: &[String]) {
    for press in more {
        if !presses.contains(press) {
            presses.push(press.clone());
        }
    }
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
        let migrate_watching = !db
            .prepare("SELECT 1 FROM sqlite_schema WHERE type='index' AND name='watching_rules'")?
            .exists([])?;
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS request_spaces(
            space_id BLOB, person BLOB, PRIMARY KEY(space_id,person)) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS requests_by_person ON request_spaces(person,space_id);",
        )?;
        for table in ["rule_intents", "rule_queue"] {
            let columns =
                format!("SELECT count(*),sum(name='depth') FROM pragma_table_info('{table}')");
            let columns = tx.query_row(&columns, [], |r| {
                Ok((r.get::<_, u32>(0)?, r.get::<_, Option<u32>>(1)?))
            })?;
            if matches!(columns, (1.., Some(0))) {
                let add =
                    format!("ALTER TABLE {table} ADD COLUMN depth INTEGER NOT NULL DEFAULT 0");
                tx.execute(&add, [])?;
            }
        }
        tx.execute_batch("
            CREATE TABLE IF NOT EXISTS charged (
                space_id BLOB PRIMARY KEY, owner BLOB NOT NULL) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS legacy_charges (
                owner BLOB PRIMARY KEY, spaces INTEGER NOT NULL CHECK(spaces >= 0)) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS view_sources (
                consumer BLOB, source_space BLOB, kind INTEGER,
                PRIMARY KEY(consumer,source_space,kind)) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS rule_sources (
                consumer BLOB, instance BLOB, rule INTEGER, person BLOB, source_space BLOB,
                PRIMARY KEY(consumer,instance,rule,person,source_space)) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS rule_readers ON rule_sources(source_space,consumer);
            CREATE TABLE IF NOT EXISTS mounted_sources (
                consumer BLOB, source_space BLOB, kind INTEGER,
                PRIMARY KEY(consumer,source_space,kind)) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS dep_edges (
                consumer BLOB, source_space BLOB, kind INTEGER, rule_backed INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(consumer,source_space,kind)) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS parked_rules ON dep_edges(source_space,consumer)
                WHERE kind=1 OR rule_backed=1;
            CREATE INDEX IF NOT EXISTS watching_rules ON dep_edges(source_space,consumer)
                WHERE kind=2;
            CREATE TABLE IF NOT EXISTS export_consumers (
                source_space BLOB,export_key BLOB,consumer BLOB,
                PRIMARY KEY(source_space,export_key,consumer)) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS mounted_exports ON export_consumers(consumer);
            CREATE TABLE IF NOT EXISTS rule_intents(
                consumer BLOB NOT NULL, source BLOB NOT NULL, generation INTEGER NOT NULL,
                position INTEGER NOT NULL, writer BLOB NOT NULL,
                depth INTEGER NOT NULL DEFAULT 0, presses BLOB, limits BLOB,
                UNIQUE(consumer,source,generation,position));
            CREATE TABLE IF NOT EXISTS rule_queue(
                id INTEGER PRIMARY KEY AUTOINCREMENT, consumer BLOB NOT NULL, source BLOB NOT NULL,
                generation INTEGER NOT NULL, position INTEGER NOT NULL, writer BLOB NOT NULL,
                depth INTEGER NOT NULL DEFAULT 0, presses BLOB, limits BLOB,
                UNIQUE(consumer,source,generation,position));
            CREATE INDEX IF NOT EXISTS pending_rules ON rule_queue(consumer,id);
            CREATE TABLE IF NOT EXISTS rule_cuts(
                consumer BLOB NOT NULL, source BLOB NOT NULL, generation INTEGER NOT NULL,
                position INTEGER NOT NULL, PRIMARY KEY(consumer,source)) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS rule_watches (
                peer BLOB,source_space BLOB,consumer BLOB,watch BLOB,registration BLOB NOT NULL,upstream INTEGER NOT NULL,
                PRIMARY KEY(peer,source_space,consumer,watch,upstream)) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS watched_sources ON rule_watches(source_space);
        ")?;
        for table in ["rule_intents", "rule_queue"] {
            for column in ["presses", "limits"] {
                let named = "SELECT 1 FROM pragma_table_info(?) WHERE name=?";
                if !tx.prepare(named)?.exists([table, column])? {
                    let add = format!("ALTER TABLE {table} ADD COLUMN {column} BLOB");
                    tx.execute_batch(&add)?;
                }
            }
        }
        if migrate {
            tx.execute_batch(
                "INSERT INTO mounted_sources SELECT consumer,source_space,kind FROM dep_edges;
                INSERT OR IGNORE INTO dep_edges(consumer,source_space,kind)
                SELECT space_id,source_space,0 FROM follows;",
            )?;
        }
        if migrate_watching {
            // An open page with a rule had the kind of a mounted rule.
            tx.execute_batch(
                "UPDATE view_sources SET kind=2 WHERE kind=1;
                DELETE FROM dep_edges WHERE kind=1 AND (consumer,source_space) NOT IN
                    (SELECT consumer,source_space FROM mounted_sources WHERE kind=1);
                INSERT OR IGNORE INTO dep_edges(consumer,source_space,kind)
                SELECT consumer,source_space,kind FROM view_sources WHERE kind=2;",
            )?;
        }
        if migrate || migrate_watching {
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
        tx.execute("DELETE FROM rule_cuts WHERE consumer=?", [id])?;
        tx.execute("DELETE FROM request_spaces WHERE space_id=?", [id])?;
        tx.execute("DELETE FROM follows WHERE space_id=?", [id])?;
        tx.execute("DELETE FROM export_consumers WHERE consumer=?", [id])?;
        tx.execute("DELETE FROM view_sources WHERE consumer=?", [id])?;
        tx.execute("DELETE FROM rule_sources WHERE consumer=?", [id])?;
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
        tx.execute("DELETE FROM rule_cuts WHERE consumer=?1 OR source=?1", [id])?;
        tx.execute("DELETE FROM request_spaces WHERE space_id=?", [id])?;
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
            "DELETE FROM rule_sources WHERE consumer=?1 OR source_space=?1",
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

    /// This index only locates spaces. A read checks the current membership,
    /// request, lease and labels in one snapshot of each space.
    pub fn replace_requests(&self, space: SpaceId, people: &[PrincipalId]) -> HostResult<()> {
        let mut db = self.db();
        let mut indexed =
            db.prepare("SELECT person FROM request_spaces WHERE space_id=? ORDER BY person")?;
        let current = indexed
            .query_map([space], |r| Ok(PrincipalId(r.get(0)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(indexed);
        if current == people {
            return Ok(());
        }
        let tx = db.transaction()?;
        tx.execute("DELETE FROM request_spaces WHERE space_id=?", [space])?;
        for person in people {
            tx.execute("INSERT INTO request_spaces VALUES(?,?)", [space, person.0])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn request_spaces(&self, person: PrincipalId) -> HostResult<Vec<SpaceId>> {
        let db = self.db();
        let mut rows = db.prepare(
            "SELECT space_id FROM request_spaces LEFT JOIN active USING(space_id)
            WHERE person=? AND (creating IS NULL OR creating=0) ORDER BY space_id",
        )?;
        Ok(rows
            .query_map([person.0], |r| r.get(0))?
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

/// The spaces that each trigger query of a space reads.
pub(super) type RuleSources = BTreeMap<RuleKey, BTreeSet<SpaceId>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EdgeKind {
    DerivedExport = 0,
    /// A rule of the consumer reads an export that the consumer keeps a copy of.
    /// The delivery that updates the copy also evaluates the rule. Only tests
    /// record this kind.
    RuleTrigger = 1,
    /// The trigger query of a rule of the consumer reads the source itself. The
    /// rule runs after the source has published its change (VIEW-95).
    WatchingRule = 2,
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

/// Records `cut` as the last cut of `source` for which the rules of `consumer`
/// were queued.
fn record_cut(
    db: &Connection,
    consumer: SpaceId,
    source: SpaceId,
    (generation, position): (u64, u64),
) -> HostResult<()> {
    db.execute(
        "INSERT INTO rule_cuts(consumer,source,generation,position) VALUES(?,?,?,?)
         ON CONFLICT(consumer,source) DO UPDATE
         SET generation=excluded.generation,position=excluded.position
         WHERE (excluded.generation,excluded.position)
             >(rule_cuts.generation,rule_cuts.position)",
        params![consumer, source, generation, position],
    )?;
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
        UNION ALL SELECT consumer,source_space,2 FROM rule_sources WHERE consumer=?1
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

    /// The spaces that the trigger queries of `consumer` read.
    pub(super) fn rule_sources(&self, consumer: SpaceId) -> HostResult<RuleSources> {
        let db = self.db();
        let mut stmt = db.prepare_cached(
            "SELECT instance,rule,person,source_space FROM rule_sources WHERE consumer=?",
        )?;
        let mut rows = stmt.query([consumer])?;
        let mut rules = RuleSources::new();
        while let Some(row) = rows.next()? {
            let person = match row.get_ref(2)?.as_blob()? {
                [] => None,
                id => Some(PrincipalId(id.try_into()?)),
            };
            let key = (row.get(0)?, RuleId(row.get(1)?), person);
            rules.entry(key).or_default().insert(row.get(3)?);
        }
        Ok(rules)
    }

    /// Replaces the spaces that each of `rules` reads. An empty set forgets the
    /// rule.
    pub(super) fn replace_rule_sources(
        &self,
        consumer: SpaceId,
        rules: &RuleSources,
    ) -> HostResult<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for (&(instance, rule, person), sources) in rules {
            let person = person.map_or(vec![], |person| person.0.to_vec());
            tx.execute(
                "DELETE FROM rule_sources
                WHERE consumer=? AND instance=? AND rule=? AND person=?",
                params![consumer, instance, rule.0, person],
            )?;
            for source in sources {
                tx.execute(
                    "INSERT INTO rule_sources VALUES(?,?,?,?,?)",
                    params![consumer, instance, rule.0, person, source],
                )?;
            }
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
        self.queue_chain(source, cut, (writer, 0), targets)?;
        Ok(())
    }

    /// As `queue_rules`, for a change that a chain of `depth` rule firings made.
    pub(super) fn queue_chain(
        &self,
        source: SpaceId,
        cut: (u64, u64),
        (writer, depth): (&super::routing::RuleWriter, u32),
        targets: &BTreeSet<SpaceId>,
    ) -> HostResult<()> {
        if targets.is_empty() {
            return Ok(());
        }
        let bytes = rmp_serde::to_vec(writer)?;
        let presses = presses_to_store(&writer.presses)?;
        let limits = writer.limits.as_ref().map(|limits| &limits.bytes);
        let mut db = self.db();
        let tx = db.transaction()?;
        for target in targets {
            tx.execute(
                "INSERT INTO rule_intents(
                    consumer,source,generation,position,writer,depth,presses,limits)
                 VALUES(?,?,?,?,?,?,?,?)
                 ON CONFLICT(consumer,source,generation,position) DO NOTHING",
                params![target, source, cut.0, cut.1, bytes, depth, presses, limits],
            )?;
            record_cut(&tx, *target, source, cut)?;
        }
        // The intent survives a failed queue insertion. Keep the first
        // writer even if another notification retries the same cut.
        tx.commit()?;
        Self::enqueue_intents(&mut db, Some(source))
    }

    /// Queues the rules of `consumer` for the change `cut` because of a later act
    /// in `consumer` itself. If they already wait for that change, they now run
    /// for this act, which is the last one that the rows contain, and also have
    /// the presses of the acts before it. The caller has the turn of `consumer`.
    pub(super) fn queue_later(
        &self,
        consumer: SpaceId,
        cut: RuleCut,
        (writer, depth): (&super::routing::RuleWriter, u32),
    ) -> HostResult<()> {
        let mut db = self.db();
        // Earlier changes whose insertion failed come first.
        Self::enqueue_intents(&mut db, Some(cut.source))?;
        let tx = db.transaction()?;
        let waiting = "SELECT presses FROM rule_queue
            WHERE consumer=? AND source=? AND generation=? AND position=?";
        let key = params![consumer, cut.source, cut.generation, cut.position];
        let waiting: Option<Option<Vec<u8>>> =
            tx.query_row(waiting, key, |row| row.get(0)).optional()?;
        let mut presses = stored_presses(waiting.flatten())?;
        add_presses(&mut presses, &writer.presses);
        tx.execute(
            "INSERT INTO rule_queue(
                consumer,source,generation,position,writer,depth,presses,limits)
             VALUES(?,?,?,?,?,?,?,?)
             ON CONFLICT(consumer,source,generation,position) DO UPDATE
             SET writer=excluded.writer,depth=min(depth,excluded.depth),presses=excluded.presses,
                limits=excluded.limits",
            params![
                consumer,
                cut.source,
                cut.generation,
                cut.position,
                rmp_serde::to_vec(writer)?,
                depth,
                presses_to_store(&presses)?,
                writer.limits.as_ref().map(|limits| &limits.bytes)
            ],
        )?;
        record_cut(&tx, consumer, cut.source, (cut.generation, cut.position))?;
        tx.commit()?;
        Ok(())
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

    /// The depth of the events that `cause` sends. The rules read the last state
    /// of every source, so the events that a later change makes due can be among
    /// them. This is therefore the least depth of `cause` and the changes queued
    /// after it. One queued before it can wait for long, and does not count, or a
    /// loop of rules would not end until then.
    pub(super) fn chain_depth(&self, cause: &PendingRule) -> HostResult<u32> {
        let waiting: Option<u32> = self.db().query_row(
            "SELECT min(depth) FROM rule_queue WHERE consumer=? AND id>=?",
            params![cause.consumer, cause.id],
            |row| row.get(0),
        )?;
        Ok(waiting.unwrap_or(cause.depth).min(cause.depth))
    }

    pub(super) fn recover_intents(&self) -> HostResult<()> {
        Self::enqueue_intents(&mut self.db(), None)
    }

    fn enqueue_intents(db: &mut Connection, source: Option<SpaceId>) -> HostResult<()> {
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO rule_queue(
                consumer,source,generation,position,writer,depth,presses,limits)
             SELECT consumer,source,generation,position,writer,depth,presses,limits FROM rule_intents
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
            "SELECT id,consumer,source,generation,position,writer,depth,presses,limits FROM rule_queue
             WHERE ?1 IS NULL OR (source=?1 AND generation=?2 AND position=?3) ORDER BY id",
        )?;
        PendingRule::read(stmt.query(params![
            cut.map(|c| c.source),
            cut.map(|c| c.generation),
            cut.map(|c| c.position)
        ])?)
    }

    /// The rules of `consumer` that wait for a change of `source`, the last change
    /// last.
    pub(super) fn waiting_rules(
        &self,
        consumer: SpaceId,
        source: SpaceId,
    ) -> HostResult<Vec<PendingRule>> {
        let db = self.db();
        let mut stmt = db.prepare_cached(
            "SELECT id,consumer,source,generation,position,writer,depth,presses,limits FROM rule_queue
             WHERE consumer=? AND source=? ORDER BY generation,position",
        )?;
        PendingRule::read(stmt.query([consumer, source])?)
    }

    /// Records that the rule with this ID waits again, for the last of several
    /// changes, whose least depth is `depth`.
    pub(super) fn keep_depth(&self, id: i64, depth: u32) -> HostResult<()> {
        let update = "UPDATE rule_queue SET depth=min(depth,?) WHERE id=?";
        self.db().execute(update, params![depth, id])?;
        Ok(())
    }

    /// Records that the rule with this ID also runs for the changes that these
    /// `presses` began.
    pub(super) fn keep_presses(&self, id: i64, presses: &[String]) -> HostResult<()> {
        let update = "UPDATE rule_queue SET presses=? WHERE id=?";
        self.db()
            .execute(update, params![presses_to_store(presses)?, id])?;
        Ok(())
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

    /// Records that the rules of `consumer` have read `source` at `cut`, unless
    /// an evaluation was queued for that source before.
    pub(super) fn first_rule_cut(
        &self,
        consumer: SpaceId,
        source: SpaceId,
        cut: (u64, u64),
    ) -> HostResult<()> {
        self.db().execute(
            "INSERT OR IGNORE INTO rule_cuts(consumer,source,generation,position)
             VALUES(?,?,?,?)",
            params![consumer, source, cut.0, cut.1],
        )?;
        Ok(())
    }

    /// The spaces with a rule whose trigger query reads `source`, and for which
    /// no evaluation was queued since `cut`.
    pub(super) fn unqueued_rules(
        &self,
        source: SpaceId,
        cut: (u64, u64),
    ) -> HostResult<BTreeSet<SpaceId>> {
        let db = self.db();
        let mut stmt = db.prepare_cached(
            "SELECT DISTINCT consumer FROM rule_sources INDEXED BY rule_readers
             WHERE source_space=?1 AND NOT EXISTS(
                 SELECT 1 FROM rule_cuts WHERE rule_cuts.consumer=rule_sources.consumer
                 AND source=?1 AND (generation,position)>=(?2,?3))",
        )?;
        Ok(stmt
            .query_map(params![source, cut.0, cut.1], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The spaces with a rule whose trigger query reads `source` itself.
    pub(super) fn watching_rules(&self, source: SpaceId) -> HostResult<BTreeSet<SpaceId>> {
        let db = self.db();
        let mut stmt = db.prepare_cached(
            "SELECT consumer FROM dep_edges INDEXED BY watching_rules
             WHERE source_space=? AND kind=2",
        )?;
        Ok(stmt
            .query_map([source], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Whether a change of `source` evaluates a rule of another space.
    pub(super) fn causes_rules(&self, source: SpaceId) -> HostResult<bool> {
        Ok(self
            .db()
            .prepare_cached(
                "SELECT 1 FROM dep_edges INDEXED BY watching_rules WHERE source_space=?1 AND kind=2
                 UNION ALL SELECT 1 FROM dep_edges INDEXED BY parked_rules
                 WHERE source_space=?1 AND (kind=1 OR rule_backed=1)",
            )?
            .exists([source])?)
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

    #[test]
    fn requests_stay_listed_when_the_space_parks_and_leave_on_release() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(dir.path(), false).unwrap();
        let (person, space) = (PrincipalId([1; 32]), [2; 32]);
        assert!(catalog.reserve(space, person.0, 1).unwrap());
        catalog.mark_open(space, person.0).unwrap();
        catalog.replace_requests(space, &[person]).unwrap();
        catalog.parked(space).unwrap();
        assert_eq!(catalog.request_spaces(person).unwrap(), [space]);
        catalog.release(space).unwrap();
        assert!(catalog.request_spaces(person).unwrap().is_empty());
    }

    #[test]
    fn a_page_and_a_follow_leave_what_a_rule_reads_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let [space, board, other] = [[1u8; 32], [2u8; 32], [3u8; 32]];
        let rule = |n: u8| ([n; 32], RuleId(0), None);
        let personal = ([4; 32], RuleId(1), Some(PrincipalId([8; 32])));
        let reads = |rules: &[(RuleKey, &[SpaceId])]| -> RuleSources {
            let rules = rules.iter();
            let rules = rules.map(|&(rule, read)| (rule, read.iter().copied().collect()));
            rules.collect()
        };
        let catalog = Catalog::open(dir.path(), false).unwrap();
        let wakes =
            |catalog: &Catalog, source| Vec::from_iter(catalog.watching_rules(source).unwrap());
        let all = reads(&[
            (rule(4), &[board]),
            (rule(5), &[board, other]),
            (personal, &[other]),
        ]);
        catalog.replace_rule_sources(space, &all).unwrap();
        assert_eq!(catalog.rule_sources(space).unwrap(), all);

        // A page reads the board without a rule, and then closes.
        let page = BTreeMap::from([(board, EdgeKind::DerivedExport)]);
        catalog.replace_views(space, &page).unwrap();
        catalog.replace_views(space, &BTreeMap::new()).unwrap();
        // The space follows the board's pattern, and then stops.
        let follow = Follow {
            source_space: board,
            lineage: LineageId([9; 32]),
            publisher: board,
        };
        catalog.replace_follows(space, &[follow]).unwrap();
        catalog.replace_follows(space, &[]).unwrap();
        catalog.replace_edges(space, &[]).unwrap();
        drop(catalog);
        let catalog = Catalog::open(dir.path(), false).unwrap();
        assert_eq!(wakes(&catalog, board), [space]);

        // Another rule still reads the board.
        catalog
            .replace_rule_sources(space, &reads(&[(rule(4), &[])]))
            .unwrap();
        assert_eq!(wakes(&catalog, board), [space]);
        catalog
            .replace_rule_sources(space, &reads(&[(rule(5), &[other])]))
            .unwrap();
        assert!(wakes(&catalog, board).is_empty());
        assert_eq!(wakes(&catalog, other), [space]);

        catalog.release(other).unwrap();
        assert!(catalog.rule_sources(space).unwrap().is_empty());
        catalog.replace_rule_sources(space, &all).unwrap();
        catalog.clear_departed_consumer(space).unwrap();
        assert!(catalog.rule_sources(space).unwrap().is_empty());
        assert!(wakes(&catalog, board).is_empty());
    }

    /// Several changes can wait for the rules of one space.
    #[test]
    fn a_chain_is_as_long_as_the_shortest_one_queued_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let [space, board, other] = [[1u8; 32], [2u8; 32], [3u8; 32]];
        let catalog = Catalog::open(dir.path(), false).unwrap();
        let writer = crate::directory::routing::RuleWriter::ended(PrincipalId([8; 32]));
        for (source, position, depth) in
            [(other, 1, 0), (board, 5, 30), (other, 2, 4), (board, 6, 9)]
        {
            let chain = (&writer, depth);
            catalog
                .queue_chain(source, (0, position), chain, &[space].into())
                .unwrap();
        }
        let waiting = catalog.pending_rules(None).unwrap();
        let depths = waiting
            .iter()
            .map(|cause| catalog.chain_depth(cause).unwrap());
        // The first change waits for long and does not shorten later chains.
        assert_eq!(depths.collect::<Vec<_>>(), [0, 4, 4, 9]);
    }

    /// The rules of a space wait for a change of another one, and somebody changes
    /// their own space meanwhile.
    #[test]
    fn rules_that_wait_run_for_the_last_act_in_their_space() {
        let dir = tempfile::tempdir().unwrap();
        let [space, board] = [[1u8; 32], [2u8; 32]];
        let catalog = Catalog::open(dir.path(), false).unwrap();
        let person = |n| crate::directory::routing::RuleWriter::ended(PrincipalId([n; 32]));
        let (mut first, mut second) = (person(8), person(9));
        first.presses = vec!["first".into()];
        second.presses = vec!["second".into()];
        let cut = |position| RuleCut {
            source: board,
            generation: 0,
            position,
        };
        catalog
            .queue_chain(board, (0, 5), (&first, 3), &[space].into())
            .unwrap();
        catalog.queue_later(space, cut(5), (&second, 7)).unwrap();
        catalog.queue_later(space, cut(6), (&second, 7)).unwrap();
        // Another notification of a change keeps its writer.
        catalog
            .queue_chain(board, (0, 6), (&first, 0), &[space].into())
            .unwrap();
        let waiting = catalog.waiting_rules(space, board).unwrap();
        let waits = waiting
            .iter()
            .map(|rule| (rule.cut.position, rule.writer == second, rule.depth));
        assert_eq!(waits.collect::<Vec<_>>(), [(5, true, 3), (6, true, 7)]);
        // Both acts made the first evaluation due.
        assert_eq!(waiting[0].writer.presses, ["first", "second"]);
        assert_eq!(waiting[1].writer.presses, ["second"]);
        catalog.keep_depth(waiting[1].id, 3).unwrap();
        catalog.keep_depth(waiting[1].id, 4).unwrap();
        let both = &waiting[0].writer.presses;
        catalog.keep_presses(waiting[1].id, both).unwrap();
        let kept = catalog.waiting_rules(space, board).unwrap();
        assert_eq!(kept[1].depth, 3);
        assert_eq!(&kept[1].writer.presses, both);
    }

    /// After a restart the rules run for a change only if nothing evaluated them
    /// since. A trigger that belongs to an open page is not a rule of its space.
    #[test]
    fn a_restart_queues_only_rules_that_did_not_see_the_last_change() {
        let dir = tempfile::tempdir().unwrap();
        let [space, board, page] = [[1u8; 32], [2u8; 32], [3u8; 32]];
        let catalog = Catalog::open(dir.path(), false).unwrap();
        let rules = RuleSources::from([(([4; 32], RuleId(0), None), BTreeSet::from([board]))]);
        catalog.replace_rule_sources(space, &rules).unwrap();
        let trigger = BTreeMap::from([(board, EdgeKind::WatchingRule)]);
        catalog.replace_views(page, &trigger).unwrap();
        let left = |position| catalog.unqueued_rules(board, (0, position)).unwrap();
        assert_eq!(left(5), [space].into());

        catalog.first_rule_cut(space, board, (0, 5)).unwrap();
        assert!(left(5).is_empty());
        assert_eq!(left(6), [space].into());

        let writer = crate::directory::routing::RuleWriter::ended(PrincipalId([8; 32]));
        catalog
            .queue_rules(board, (0, 6), &writer, &[space].into())
            .unwrap();
        assert!(left(6).is_empty());
        // Another rule of the space can start to read the board.
        catalog.first_rule_cut(space, board, (0, 7)).unwrap();
        assert_eq!(left(7), [space].into());
    }

    #[test]
    fn an_upgraded_catalog_keeps_the_rules_of_open_pages_out_of_the_waves() {
        let dir = tempfile::tempdir().unwrap();
        let [page, copy, board] = [[1u8; 32], [2u8; 32], [3u8; 32]];
        let catalog = Catalog::open(dir.path(), false).unwrap();
        let trigger = [(board, EdgeKind::RuleTrigger)];
        catalog.replace_views(page, &trigger.into()).unwrap();
        catalog.replace_edges(copy, &trigger).unwrap();
        assert_eq!(catalog.rule_wakes(board, true).unwrap(), [page, copy]);
        catalog
            .db()
            .execute("DROP INDEX watching_rules", [])
            .unwrap();
        drop(catalog);

        let catalog = Catalog::open(dir.path(), false).unwrap();
        assert_eq!(catalog.rule_wakes(board, true).unwrap(), [copy]);
        assert_eq!(catalog.watching_rules(board).unwrap(), [page].into());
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

    /// The queue of an older server has no column for presses, and an older
    /// server writes none.
    #[test]
    fn an_upgraded_queue_keeps_its_rules_and_can_hold_a_press() {
        let dir = tempfile::tempdir().unwrap();
        let person = commonfabric_core_store::events::PrincipalId([1; 32]);
        let mut writer = super::super::routing::RuleWriter::new(person, None);
        let (source, consumer) = ([2; 32], [[3; 32]].into());
        let catalog = Catalog::open(dir.path(), false).unwrap();
        let old = "ALTER TABLE rule_queue DROP COLUMN presses;
            ALTER TABLE rule_intents DROP COLUMN presses;
            ALTER TABLE rule_queue DROP COLUMN limits;
            ALTER TABLE rule_intents DROP COLUMN limits;";
        catalog.db().execute_batch(old).unwrap();
        let bytes = rmp_serde::to_vec(&writer).unwrap();
        let insert = "INSERT INTO rule_queue(consumer,source,generation,position,writer)
            VALUES(?,?,0,5,?)";
        let row = params![[3u8; 32], source, bytes];
        catalog.db().execute(insert, row).unwrap();
        drop(catalog);

        let catalog = Catalog::open(dir.path(), false).unwrap();
        writer.presses = vec!["a press".into()];
        let queued = catalog.queue_rules(source, (0, 6), &writer, &consumer);
        queued.unwrap();
        drop(catalog);
        let catalog = Catalog::open(dir.path(), false).unwrap();
        let rules = catalog.pending_rules(None).unwrap().into_iter();
        let rules: Vec<_> = rules.map(|r| (r.cut.position, r.writer.presses)).collect();
        assert_eq!(rules, [(5, vec![]), (6, writer.presses)]);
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
