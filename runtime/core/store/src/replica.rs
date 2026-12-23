//! Private SQLite storage for complete, confirmed output windows. A reader
//! supplies its key separately. SQLite sees space and hold digests, positions,
//! generations and timestamps. The payload is encrypted before insertion.

use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use std::path::{Path, PathBuf};

mod archives;
mod calls;
mod description;
mod instances;
mod recovery;
pub use calls::{Call, Queue};
pub use instances::LoginObserver;

type Id = [u8; 32];
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// One whole output at a pair of positions. A missing user position differs
/// from a position of zero.
pub struct Output {
    pub hold: Id,
    pub space: Id,
    pub generation: u64,
    pub position: u64,
    pub user_position: Option<u64>,
    pub confirmed: u64,
    pub expires: u64,
    pub bytes: Vec<u8>,
}

/// The positions of an observation whose labels or shape prevent retention.
pub struct Withdrawal {
    pub space: Id,
    pub generation: u64,
    pub position: u64,
    pub user_position: Option<u64>,
}

/// One output hold in a delivery. An installation carries the barrier
/// checkpoint observed when the subscription opened.
pub enum OutputChange {
    Install(Output, u64),
    Withdraw(Id, Option<Withdrawal>),
}

const MAX_WITHDRAWALS: u64 = 4096;
const MAX_DEFERRED: u64 = 4096;

#[derive(Clone, Copy, PartialEq)]
struct Cut(u64, Option<u64>);

impl Cut {
    fn succeeds(self, older: Self) -> bool {
        self != older
            && self.0 >= older.0
            && match (self.1, older.1) {
                (Some(user), Some(previous)) => user >= previous,
                (None, None) => true,
                _ => false,
            }
    }

    fn join(self, other: Self) -> Self {
        Self(self.0.max(other.0), self.1.max(other.1))
    }
}

fn withdrawn(tx: &Transaction<'_>, hold: Id) -> Result<Option<Cut>> {
    Ok(tx
        .query_row(
            "SELECT position,user_position FROM withdrawals WHERE hold=?",
            [hold],
            |row| Ok(Cut(row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

/// Identifies the exact record that was authenticated on load. Replacement
/// can leave both deadlines and positions unchanged.
#[derive(Clone)]
pub struct OutputVersion {
    hold: Id,
    epoch: Id,
    confirmed: u64,
    expires: u64,
    digest: ring::digest::Digest,
}

impl OutputVersion {
    pub fn expires(&self) -> u64 {
        self.expires
    }
}

pub struct Database {
    db: Connection,
    instance: instances::Instance,
    key: LessSafeKey,
    epoch: Id,
    login: Id,
    budget: u64,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Replica randomness unavailable")?;
    Ok(bytes)
}

fn seal(key: &LessSafeKey, context: &[u8], mut bytes: Vec<u8>) -> Result<Vec<u8>> {
    let nonce = random()?;
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce),
        Aad::from(context),
        &mut bytes,
    )
    .map_err(|_| "Could not protect replica")?;
    bytes.extend(nonce);
    Ok(bytes)
}

fn open(key: &LessSafeKey, context: &[u8], bytes: &mut [u8]) -> Result<()> {
    let (body, nonce) =
        bytes.split_at_mut(bytes.len().checked_sub(12).ok_or("Missing replica nonce")?);
    key.open_in_place(
        Nonce::assume_unique_for_key(nonce.try_into()?),
        Aad::from(context),
        body,
    )
    .map_err(|_| "Invalid replica record")?;
    Ok(())
}

fn check_epoch(tx: &Transaction<'_>, epoch: &Id) -> Result<()> {
    let current: Id = tx.query_row(
        "SELECT epoch FROM meta WHERE format=1 AND retired=0",
        [],
        |r| r.get(0),
    )?;
    if &current != epoch {
        return Err("Replica retired".into());
    }
    Ok(())
}

fn context(epoch: Id, hold: Id, confirmed: u64, expires: u64) -> Vec<u8> {
    [
        epoch.as_slice(),
        &hold,
        &confirmed.to_le_bytes(),
        &expires.to_le_bytes(),
    ]
    .concat()
}

fn advance(tx: &Transaction<'_>, space: Id, generation: u64) -> Result<bool> {
    let current: Option<u64> = tx
        .query_row(
            "SELECT generation FROM spaces WHERE space=?",
            [space],
            |r| r.get(0),
        )
        .optional()?;
    if current.is_some_and(|old| old > generation) {
        return Ok(false);
    }
    if current != Some(generation) {
        tx.execute("DELETE FROM held_output WHERE space=?", [space])?;
        tx.execute("DELETE FROM withdrawals WHERE space=?", [space])?;
        tx.execute("DELETE FROM deferred_output WHERE space=?", [space])?;
        tx.execute(
            "INSERT OR REPLACE INTO spaces VALUES(?,?)",
            params![space, generation],
        )?;
    }
    Ok(true)
}

fn aead(key: Id) -> Result<LessSafeKey> {
    Ok(LessSafeKey::new(
        UnboundKey::new(&CHACHA20_POLY1305, &key).map_err(|_| "Invalid replica key")?,
    ))
}

/// SQLite checks every path component with NOFOLLOW. Resolve an OS alias
/// such as macOS's /var before arriving at the private directory.
fn resolve(path: &Path) -> Result<PathBuf> {
    let directory = path
        .parent()
        .ok_or("Missing replica directory")?
        .canonicalize()?;
    Ok(directory.join(path.file_name().ok_or("Missing replica file")?))
}

fn connect(path: &Path) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?)
}

impl Database {
    /// The caller creates the parent directory in private application storage.
    pub fn open(path: &Path, owner: Id, key: Id, budget: u64) -> Result<Self> {
        Self::create(path, owner, key, budget, (None, None))
    }

    /// Opens the file with what was kept of the one it replaces and a notice
    /// of what was lost.
    fn create(
        path: &Path,
        owner: Id,
        key: Id,
        budget: u64,
        (kept, notice): (Option<recovery::Kept>, Option<&[u8]>),
    ) -> Result<Self> {
        let key = aead(key)?;
        let path = resolve(path)?;
        let mut db = connect(&path)?;
        db.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;
            PRAGMA journal_mode=WAL;
            PRAGMA trusted_schema=OFF;
            PRAGMA secure_delete=ON;
            PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS calls(
                ordinal INTEGER PRIMARY KEY AUTOINCREMENT, event BLOB UNIQUE NOT NULL,
                created INTEGER NOT NULL, uncertain INTEGER NOT NULL, record BLOB NOT NULL);
            CREATE TABLE IF NOT EXISTS finished(
                event BLOB PRIMARY KEY,expires INTEGER NOT NULL,
                failure INTEGER NOT NULL,record BLOB NOT NULL);
            CREATE TABLE IF NOT EXISTS meta(format INTEGER PRIMARY KEY CHECK(format=1),login BLOB NOT NULL,epoch BLOB NOT NULL,proof BLOB NOT NULL, lifetime INTEGER NOT NULL, retired INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS plan_archive(
                root BLOB UNIQUE NOT NULL, record BLOB NOT NULL);
            CREATE TABLE IF NOT EXISTS server_description(
                slot INTEGER PRIMARY KEY CHECK(slot=1), observed INTEGER NOT NULL,
                expires INTEGER NOT NULL, record BLOB);
            CREATE TABLE IF NOT EXISTS spaces(space BLOB PRIMARY KEY,generation INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS barriers(
                serial INTEGER PRIMARY KEY AUTOINCREMENT, hold BLOB UNIQUE NOT NULL);
            CREATE TABLE IF NOT EXISTS withdrawals(
                hold BLOB PRIMARY KEY, space BLOB NOT NULL, position INTEGER NOT NULL, user_position INTEGER);
            CREATE TABLE IF NOT EXISTS deferred_output(
                hold BLOB PRIMARY KEY, space BLOB NOT NULL, position INTEGER NOT NULL,
                user_position INTEGER, confirmed INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS instances(
                slot INTEGER NOT NULL,hold BLOB NOT NULL,PRIMARY KEY(slot,hold)) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS mounted_output ON instances(hold);
            CREATE TABLE IF NOT EXISTS held_output(
                hold BLOB PRIMARY KEY,space BLOB NOT NULL,position INTEGER NOT NULL,
                user_position INTEGER,confirmed INTEGER NOT NULL,expires INTEGER NOT NULL,
                touched INTEGER NOT NULL,record BLOB NOT NULL);")?;
        let check: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        if check != "ok" {
            return Err(recovery::Unreadable("Damaged replica").into());
        }
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE format<>1)",
            [],
            |r| r.get(0),
        )? {
            return Err(recovery::Unreadable("Unknown replica format").into());
        }
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<(Id, Id, Vec<u8>, bool)> = tx
            .query_row(
                "SELECT login,epoch,proof,retired FROM meta WHERE format=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        // Revoking a lease retires its output handles. An explicit sign-out
        // also erases queued calls and renewed leases for this login.
        let (login, active) = if let Some((login, epoch, mut proof, retired)) = current {
            open(&key, &[owner, login, epoch].concat(), &mut proof)?;
            (login, (!retired).then_some(epoch))
        } else {
            (kept.as_ref().map_or_else(random, |k| Ok(k.login()))?, None)
        };
        let epoch = if let Some(epoch) = active {
            epoch
        } else {
            let epoch = random()?;
            let proof = seal(&key, &[owner, login, epoch].concat(), vec![])?;
            tx.execute(
                "INSERT OR REPLACE INTO meta VALUES(1,?,?,?,0,0)",
                params![login, epoch, proof],
            )?;
            epoch
        };
        if let Some(kept) = kept {
            kept.store(&tx)?;
        }
        if let Some(notice) = notice {
            let event = random()?;
            let record = seal(
                &key,
                &calls::summary_binding(login, event, 0),
                notice.to_vec(),
            )?;
            tx.execute(
                "INSERT INTO finished VALUES(?,0,1,?)",
                params![event, record],
            )?;
        }
        let instance = instances::Instance::claim(&tx, path)?;
        tx.commit()?;
        Ok(Self {
            db,
            instance,
            key,
            epoch,
            login,
            budget,
        })
    }

    /// A second process may have withdrawn authorization since the last read.
    pub fn active(&self) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE format=1 AND retired=0 AND epoch=?)",
            [self.epoch],
            |row| row.get(0),
        )?)
    }

    /// Returns the registered writer lifetime if it and every retained
    /// window fit the offer. Reading metadata never expands a writer grant.
    pub fn accepted_lifetime(&self, ceiling: u64) -> Result<Option<u64>> {
        Ok(self
            .db
            .query_row(
                "SELECT lifetime FROM meta WHERE epoch=?1 AND retired=0 AND lifetime<=?2
             AND NOT EXISTS(SELECT 1 FROM held_output WHERE expires-confirmed>?2)",
                params![self.epoch, ceiling],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// All writers of an epoch must comply with the new lifetime. A stricter
    /// policy retires the epoch, including writers that have not flushed.
    pub fn permit_lifetime(&mut self, lifetime_ms: u64) -> Result<bool> {
        // A reconnect with an unchanged grant only needs a WAL read.
        if self.accepted_lifetime(lifetime_ms)? == Some(lifetime_ms) {
            return Ok(true);
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_epoch(&tx, &self.epoch)?;
        let allowed = tx.execute(
            "UPDATE meta SET lifetime=?1 WHERE lifetime<=?1
            AND NOT EXISTS(SELECT 1 FROM held_output WHERE expires-confirmed>?1)",
            [lifetime_ms],
        )? == 1;
        tx.commit()?;
        Ok(allowed)
    }

    /// Returns only complete, unexpired records, on a clock at least as
    /// recent as the one that confirmed the window.
    pub fn load(&mut self, hold: Id, now: u64) -> Result<Option<(Vec<u8>, u64)>> {
        Ok(self
            .load_versioned(hold, now)?
            .map(|(bytes, version)| (bytes, version.expires)))
    }

    /// An online subscription can request a fresh baseline instead of
    /// waiting for another instance to finish its write transaction.
    pub fn try_resume(&mut self, hold: Id, now: u64) -> Result<Option<(Vec<u8>, u64)>> {
        self.without_waiting(|db| db.load(hold, now))
    }

    fn without_waiting<T>(&mut self, operation: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        use std::time::Duration;
        let timeout: u64 = self.db.query_row("PRAGMA busy_timeout", [], |r| r.get(0))?;
        self.db.busy_timeout(Duration::ZERO)?;
        let result = operation(self);
        self.db.busy_timeout(Duration::from_millis(timeout))?;
        result
    }

    /// Read-only liveness check for a mounted copy. A disconnected reader
    /// must see another process's withdrawals without extending the LRU.
    pub fn contains(&self, version: &OutputVersion, now: u64) -> Result<bool> {
        if self.epoch != version.epoch || now < version.confirmed || now >= version.expires {
            return Ok(false);
        }
        let current = self
            .db
            .query_row(
                "SELECT record FROM held_output, meta
             WHERE hold=?1 AND confirmed=?2 AND expires=?3
             AND format=1 AND retired=0 AND epoch=?4",
                params![version.hold, version.confirmed, version.expires, self.epoch],
                |row| {
                    let record = row.get_ref(0)?.as_blob()?;
                    Ok(ring::digest::digest(&ring::digest::SHA256, record).as_ref()
                        == version.digest.as_ref())
                },
            )
            .optional()?;
        Ok(current.unwrap_or(false))
    }

    pub fn load_versioned(
        &mut self,
        hold: Id,
        now: u64,
    ) -> Result<Option<(Vec<u8>, OutputVersion)>> {
        self.read_version(hold, now, false)
    }

    /// Register a displayed copy in the same transaction that reads it.
    /// The instance releases it with the next set_live_outputs update.
    pub fn load_mounted(&mut self, hold: Id, now: u64) -> Result<Option<(Vec<u8>, OutputVersion)>> {
        self.read_version(hold, now, true)
    }

    fn read_version(
        &mut self,
        hold: Id,
        now: u64,
        mount: bool,
    ) -> Result<Option<(Vec<u8>, OutputVersion)>> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_epoch(&tx, &self.epoch)?;
        tx.execute(
            "DELETE FROM held_output WHERE expires<=?1 OR confirmed>?1",
            [now],
        )?;
        let record = tx
            .query_row(
                "UPDATE held_output SET touched=? WHERE hold=? RETURNING confirmed,expires,record",
                params![now, hold],
                |r| {
                    Ok((
                        r.get::<_, u64>(0)?,
                        r.get::<_, u64>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((confirmed, expires, mut bytes)) = record else {
            tx.commit()?;
            return Ok(None);
        };
        let digest = ring::digest::digest(&ring::digest::SHA256, &bytes);
        if open(
            &self.key,
            &context(self.epoch, hold, confirmed, expires),
            &mut bytes,
        )
        .is_err()
        {
            tx.execute("DELETE FROM held_output WHERE hold=?", [hold])?;
            tx.commit()?;
            return Ok(None);
        }
        bytes.truncate(bytes.len() - 12 - CHACHA20_POLY1305.tag_len());
        if mount {
            self.instance.mount(&tx, hold)?;
        }
        tx.commit()?;
        Ok(Some((
            bytes,
            OutputVersion {
                hold,
                epoch: self.epoch,
                confirmed,
                expires,
                digest,
            },
        )))
    }

    /// Installation of a new generation, window replacement and whole-window
    /// eviction are indivisible. Older writers cannot regress either position.
    /// Without a checkpoint this write predates every barrier. For a
    /// fresh authorized read, use install_after with its opening checkpoint.
    pub fn write(&mut self, item: Output) -> Result<()> {
        self.install_after(item, false, 0).map(|_| ())
    }

    /// Speculative reads cannot evict another window. Until the first local
    /// use, their records lose every eviction tie with a mounted read.
    /// As with write, a missing checkpoint predates every barrier.
    pub fn preload(&mut self, item: Output) -> Result<bool> {
        self.install_after(item, true, 0)
    }

    /// Read before opening a subscription. A refusal without positions
    /// requires a new authorized read even if no previous image existed.
    pub fn checkpoint(&self) -> Result<u64> {
        Ok(self
            .db
            .query_row("SELECT coalesce(max(serial),0) FROM barriers", [], |r| {
                r.get(0)
            })?)
    }

    /// A read begun before a refusal cannot supersede it. Other holds
    /// and subsequent authorized reads continue normally.
    pub fn install_after(&mut self, item: Output, preload: bool, checkpoint: u64) -> Result<bool> {
        self.publish(vec![OutputChange::Install(item, checkpoint)], preload)
    }

    /// Publish all confirmed outputs and withdrawals from one delivery.
    /// Eviction uses the final size after every replacement and removal.
    pub fn publish_frame(&mut self, changes: Vec<OutputChange>) -> Result<()> {
        self.publish(changes, false).map(|_| ())
    }

    /// A delayed delivery from another writer must not restore a withdrawn
    /// image. A refusal without positions fences the last known image.
    pub fn withdraw(&mut self, hold: Id, observed: Option<Withdrawal>) -> Result<()> {
        self.publish_frame(vec![OutputChange::Withdraw(hold, observed)])
    }

    fn publish(&mut self, mut changes: Vec<OutputChange>, preload: bool) -> Result<bool> {
        // Encrypt before taking the write lock shared with other instances.
        for change in &mut changes {
            if let OutputChange::Install(output, _) = change {
                output.bytes = seal(
                    &self.key,
                    &context(self.epoch, output.hold, output.confirmed, output.expires),
                    std::mem::take(&mut output.bytes),
                )?;
            }
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_epoch(&tx, &self.epoch)?;
        let mut installed = std::collections::BTreeMap::new();
        let mut removals = false;
        for change in changes {
            match change {
                OutputChange::Install(output, checkpoint) => {
                    let hold = output.hold;
                    if let Some(previous) =
                        install(&tx, output, checkpoint, preload.then_some(self.budget))?
                    {
                        if previous == 0 {
                            installed.insert(hold, 0);
                        } else {
                            installed.entry(hold).or_insert(previous);
                        }
                    }
                }
                OutputChange::Withdraw(hold, observed) => {
                    withdraw(&tx, hold, observed)?;
                    removals = true;
                }
            }
        }
        if !installed.is_empty() && !preload {
            evict(&tx, self.budget, &self.instance, &installed)?;
        }
        if !installed.is_empty() {
            description::make_room(&tx, self.budget)?;
        }
        if removals {
            let count: u64 = tx.query_row(
                "SELECT (SELECT count(*) FROM withdrawals)+(SELECT count(*) FROM barriers WHERE length(hold)>0)",
                [],
                |r| r.get(0),
            )?;
            if count > MAX_WITHDRAWALS {
                // Evicting a single fence would let an old writer restore that
                // page. Retire all output writers and preserve the call queue.
                tx.execute("UPDATE meta SET retired=1", [])?;
                tx.execute_batch(
                    "DELETE FROM plan_archive; DELETE FROM server_description; DELETE FROM instances; DELETE FROM held_output; DELETE FROM spaces;
                     DELETE FROM deferred_output; DELETE FROM barriers; DELETE FROM withdrawals",
                )?;
                tx.commit()?;
                return Err("Replica withdrawal capacity reached".into());
            }
        }
        tx.commit()?;
        if !installed.is_empty() && !preload {
            self.db.execute_batch("PRAGMA incremental_vacuum(64)")?;
        }
        Ok(!installed.is_empty())
    }

    /// Explicit local removal for records that can be refreshed in place.
    pub fn remove(&mut self, hold: Id, generation: Option<(Id, u64)>) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_epoch(&tx, &self.epoch)?;
        if let Some((space, generation)) = generation
            && !advance(&tx, space, generation)?
        {
            return Ok(());
        }
        tx.execute("DELETE FROM held_output WHERE hold=?", [hold])?;
        tx.commit()?;
        Ok(())
    }

    /// Revoke the output generation. Unsettled invocations remain encrypted
    /// for reconciliation by the same reader on a newly authorized session.
    pub fn retire(&mut self) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute("UPDATE meta SET retired=1 WHERE epoch=?", [self.epoch])? == 1 {
            tx.execute_batch(
                "DELETE FROM plan_archive; DELETE FROM server_description; DELETE FROM instances; DELETE FROM held_output; DELETE FROM spaces; DELETE FROM deferred_output; DELETE FROM barriers; DELETE FROM withdrawals",
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// A worker retiring a reader must outlast a sibling's write lock.
    /// Neither SQLite nor the backoff may sleep with the local mutex held.
    pub fn retire_when_idle(
        store: &std::sync::Mutex<Self>,
        mut backoff: impl FnMut(),
    ) -> Result<()> {
        loop {
            let attempt = store
                .lock()
                .map_err(|_| "Replica unavailable")?
                .without_waiting(Self::retire);
            match attempt {
                Err(error)
                    if error
                        .downcast_ref::<rusqlite::Error>()
                        .and_then(rusqlite::Error::sqlite_error_code)
                        == Some(rusqlite::ErrorCode::DatabaseBusy) =>
                {
                    backoff()
                }
                result => return result,
            }
        }
    }

    /// Invalidates other open instances as well as clearing the local copy.
    pub fn clear(&mut self) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Other owners may have retired this epoch and opened a new one.
        if tx.execute("DELETE FROM meta WHERE format=1 AND login=?", [self.login])? == 1 {
            tx.execute_batch("DELETE FROM plan_archive; DELETE FROM server_description; DELETE FROM instances; DELETE FROM held_output; DELETE FROM spaces; DELETE FROM deferred_output; DELETE FROM barriers; DELETE FROM withdrawals; DELETE FROM calls; DELETE FROM finished")?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn install(
    tx: &Transaction<'_>,
    sealed: Output,
    checkpoint: u64,
    preload_budget: Option<u64>,
) -> Result<Option<u64>> {
    let Output {
        hold,
        space,
        generation,
        position,
        user_position,
        confirmed,
        expires,
        bytes: record,
    } = sealed;
    let blocked: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM barriers WHERE hold=? AND serial>?)",
        params![hold, checkpoint],
        |row| row.get(0),
    )?;
    // The hold includes its space. An inconsistent writer cannot use a
    // foreign withdrawal to advance a generation and evict other windows.
    let foreign: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM withdrawals WHERE hold=?1 AND space<>?2)
             OR EXISTS(SELECT 1 FROM deferred_output WHERE hold=?1 AND space<>?2)",
        params![hold, space],
        |row| row.get(0),
    )?;
    if foreign || !advance(tx, space, generation)? {
        return Ok(None);
    }
    if blocked {
        // Even a retired subscription can observe a restore before
        // another reader of the space has advanced.
        return Ok(None);
    }
    if let Some(floor) = withdrawn(tx, hold)?
        && !Cut(position, user_position).succeeds(floor)
    {
        return Ok(None);
    }
    // A capacity miss is not a policy withdrawal. A new confirmation
    // at the same positions can fit when another screen closes.
    let deferred = tx
        .query_row(
            "SELECT space,position,user_position,confirmed FROM deferred_output WHERE hold=?",
            [hold],
            |r| {
                Ok((
                    r.get::<_, Id>(0)?,
                    Cut(r.get(1)?, r.get(2)?),
                    r.get::<_, u64>(3)?,
                ))
            },
        )
        .optional()?;
    if let Some((origin, floor, time)) = deferred {
        let next = Cut(position, user_position);
        if origin != space || !(next.succeeds(floor) || (next == floor && confirmed >= time)) {
            return Ok(None);
        }
    }
    tx.execute("DELETE FROM held_output WHERE expires<=?", [confirmed])?;
    let previous = tx
        .query_row(
            "SELECT length(record) FROM held_output WHERE hold=?",
            [hold],
            |r| r.get::<_, u64>(0),
        )
        .optional()?
        .unwrap_or(0);
    if previous == 0
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM barriers WHERE hold=X'' AND serial>?)",
            [checkpoint],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Ok(None);
    }
    if let Some(budget) = preload_budget {
        let others: u64 = tx.query_row(
            "SELECT coalesce(sum(length(record)),0) FROM held_output WHERE hold<>?",
            [hold],
            |row| row.get(0),
        )?;
        if record.len() as u64 > budget.saturating_sub(others) {
            return Ok(None);
        }
    }
    let touched = if preload_budget.is_some() {
        0
    } else {
        confirmed
    };
    let changed = tx.execute("INSERT INTO held_output VALUES(?1,?2,?3,?4,?5,?6,?8,?7)
            ON CONFLICT(hold) DO UPDATE SET position=excluded.position,user_position=excluded.user_position,
            confirmed=excluded.confirmed,expires=excluded.expires,touched=excluded.touched,record=excluded.record
            WHERE (excluded.touched > 0 OR touched = 0) AND excluded.position >= position AND (excluded.user_position >= user_position
            OR excluded.user_position IS user_position)
            AND (excluded.position > position OR excluded.user_position > user_position OR excluded.confirmed >= confirmed)",
            params![hold,space,position,user_position,confirmed,expires,record,touched])?;
    if changed == 1 && deferred.is_some() {
        tx.execute("DELETE FROM deferred_output WHERE hold=?", [hold])?;
    }
    Ok((changed == 1).then_some(previous))
}

fn evict(
    tx: &Transaction<'_>,
    budget: u64,
    instance: &instances::Instance,
    changed: &std::collections::BTreeMap<Id, u64>,
) -> Result<()> {
    let mut used: u64 = tx.query_row(
        "SELECT coalesce(sum(length(record)),0) FROM held_output",
        [],
        |r| r.get(0),
    )?;
    if used <= budget {
        return Ok(());
    }
    instance.reap(tx)?;
    let mut pinned: u64 = tx.query_row(
        "SELECT coalesce(sum(length(record)),0) FROM held_output
         WHERE hold IN (SELECT hold FROM instances)",
        [],
        |r| r.get(0),
    )?;
    if pinned > budget {
        // Fit replacements before admitting new windows. A client with
        // a smaller budget cannot evict an unrelated live window.
        let mut growth = Vec::new();
        let mut size = tx.prepare(
            "SELECT length(record) FROM held_output WHERE hold=?1
             AND EXISTS(SELECT 1 FROM instances WHERE hold=?1)",
        )?;
        for (&id, &previous) in changed {
            if let Some(length) = size.query_row([id], |r| r.get::<_, u64>(0)).optional()?
                && length > previous
            {
                pinned -= length;
                growth.push((previous == 0, length, id));
            }
        }
        growth.sort_unstable();
        for (_, length, id) in growth {
            if length <= budget.saturating_sub(pinned) {
                pinned += length;
                continue;
            }
            // Even if this was the first delivery, an older writer could
            // still arrive after capacity returns. Fence those positions.
            tx.execute(
                "INSERT OR REPLACE INTO deferred_output
                 SELECT hold,space,position,user_position,confirmed FROM held_output WHERE hold=?",
                [id],
            )?;
            tx.execute("DELETE FROM held_output WHERE hold=?", [id])?;
            used -= length;
        }
        if tx.query_row("SELECT count(*) FROM deferred_output", [], |r| {
            r.get::<_, u64>(0)
        })? > MAX_DEFERRED
        {
            // Fold capacity misses into a single checkpoint for new
            // admissions. Existing windows keep receiving updates. A hold
            // is always 32 bytes, so the empty key cannot name a window.
            tx.execute("INSERT OR REPLACE INTO barriers(hold) VALUES(X'')", [])?;
            tx.execute("DELETE FROM deferred_output", [])?;
        }
    }
    // A window that cannot fit on its own must not displace smaller ones.
    let mut candidates = tx.prepare(
        "SELECT hold,length(record) FROM held_output
         WHERE hold NOT IN (SELECT hold FROM instances)
         ORDER BY (length(record)>?) DESC,touched,rowid",
    )?;
    let mut rows = candidates.query([budget.saturating_sub(pinned)])?;
    let mut remove = Vec::new();
    while used > budget
        && let Some(row) = rows.next()?
    {
        remove.push(row.get::<_, Id>(0)?);
        used -= row.get::<_, u64>(1)?;
    }
    drop(rows);
    for id in remove {
        tx.execute("DELETE FROM held_output WHERE hold=?", [id])?;
    }
    Ok(())
}

fn withdraw(tx: &Transaction<'_>, hold: Id, observed: Option<Withdrawal>) -> Result<()> {
    if let Some(version) = &observed
        && !advance(tx, version.space, version.generation)?
    {
        return Ok(());
    }
    if observed.is_none() {
        // Use a monotonic serial even when replacing the last entry.
        tx.execute("INSERT OR REPLACE INTO barriers(hold) VALUES(?)", [hold])?;
    }
    let current: Option<(Id, Cut)> = tx
        .query_row(
            "SELECT space,position,user_position FROM held_output WHERE hold=?",
            [hold],
            |row| Ok((row.get(0)?, Cut(row.get(1)?, row.get(2)?))),
        )
        .optional()?;
    if let Some((space, mut floor)) = observed
        .map(|v| (v.space, Cut(v.position, v.user_position)))
        .or(current)
    {
        if let Some(previous) = withdrawn(tx, hold)? {
            floor = floor.join(previous);
        }
        if let Some((_, cut)) = current
            && !cut.succeeds(floor)
        {
            floor = floor.join(cut);
            tx.execute("DELETE FROM held_output WHERE hold=?", [hold])?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO withdrawals VALUES(?,?,?,?)",
            params![hold, space, floor.0, floor.1],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
