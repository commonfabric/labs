//! SERVER-48 recovery information survives replacing the database with an
//! older backup. SQLite remains the authority during ordinary execution.
use super::create::replace;
use crate::HostResult;
use commonfabric_core_exec::outbox::RequestId;
use commonfabric_core_store::{
    binding::{self, Error},
    events::EventTarget,
    members::AuthorityRecord,
    outbox::{Attempt, Outbox},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Restore {
    pub ingress: u64,
    pub journal_gap_gen: u64,
    pub follows: Option<commonfabric_core_store::space::follow::FollowHistory>,
    pub authority: Vec<AuthorityRecord>,
    pub revocations: Vec<Vec<u8>>,
    attempts: Vec<Attempt>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    streaming: bool,
    plane_counts: std::collections::BTreeMap<String, u64>,
    consumed_nonces: std::collections::BTreeSet<Vec<u8>>,
    retry_ingresses: std::collections::BTreeSet<i64>,
}

/// On open, the space transaction can be one sync ahead of the directory.
/// Recovery also runs before catalog construction reads revocation proofs.
pub(super) fn read_restore(path: &Path) -> HostResult<Restore> {
    use super::{
        create::{Registration, read_registration},
        layout,
    };
    let mut state = checkpoint_state(path)?;
    let Some(id) = path
        .file_name()
        .and_then(|x| x.to_str())
        .and_then(crate::auth::decode_hex)
    else {
        return Ok(state);
    };
    let Some(root) = path
        .ancestors()
        .skip(1)
        .take(3)
        .find(|p| p.file_name().is_some_and(|x| x == "restore"))
        .and_then(Path::parent)
    else {
        return Ok(state);
    };
    let Registration::Active { instance, .. } = read_registration(root, id)? else {
        return Ok(state);
    };
    let file = layout::locate(&root.join("data"), id)?.join("space.sqlite");
    if !file.try_exists()? {
        return Ok(state);
    }
    let db = reader(&file)?;
    if state.ingress > 0
        || counter(&db, "ingress_bound")? > 0
        || path.with_extension("entries").try_exists()?
    {
        let mut log = entries(path)?;
        let tx = log.transaction()?;
        capture_changes(&db, &tx, instance, &state.authority)?;
        let bound = counter(&db, "ingress_bound")?.max(state.ingress);
        if bound > 0 {
            tx.execute("INSERT OR IGNORE INTO bounds VALUES(?)", [bound])?;
        }
        state.ingress = bound;
        merge(&tx, &mut state)?;
        tx.commit()?;
    }
    Ok(state)
}

pub(super) fn checkpoint_state(path: &Path) -> HostResult<Restore> {
    let bytes = fs::read(path)?;
    if bytes.first() == Some(&b'[') {
        return Ok(Restore {
            authority: serde_json::from_slice(&bytes)?,
            ..Default::default()
        });
    }
    Ok(serde_json::from_slice(&bytes)?)
}

pub(crate) use super::layout::journal as location;

pub(crate) fn record_bound(database: &Path, bound: u64) -> binding::Result<()> {
    let path = location(database)
        .map_err(|_| Error::Format("Invalid restore path"))?
        .ok_or(Error::Format("Missing restore directory"))?;
    let mut state =
        checkpoint_state(&path).map_err(|_| Error::Format("Missing restore journal"))?;
    if bound > state.ingress {
        install_origins(database).map_err(|_| Error::CommitOutcomeIndeterminate)?;
        append_bound(&path, bound).map_err(|_| Error::CommitOutcomeIndeterminate)?;
        state.ingress = bound;
        let bytes =
            serde_json::to_vec(&state).map_err(|_| Error::Format("Invalid restore journal"))?;
        replace(&path, &bytes).map_err(|_| Error::CommitOutcomeIndeterminate)?;
    }
    Ok(())
}

fn journal(outbox: &Outbox) -> HostResult<PathBuf> {
    let database = outbox.store().path();
    Ok(location(database)?.unwrap_or_else(|| {
        // Standalone dispatcher tests have no directory or space registration.
        let mut name = database.as_os_str().to_owned();
        name.push(".outbox");
        name.into()
    }))
}

pub(crate) fn first_dispatch(store: &binding::Store) -> HostResult<bool> {
    if location(store.path())?.is_some() {
        return Ok(false);
    }
    let mut cursor = store.path().as_os_str().to_owned();
    cursor.push(".ingress");
    Ok(!PathBuf::from(cursor).try_exists()?)
}

/// Repair either half of an interrupted mirror before sending or settling.
pub(crate) fn reconcile(outbox: &mut Outbox, initial: bool) -> HostResult<()> {
    let path = journal(outbox)?;
    if location(outbox.store().path())?.is_some() {
        install_origins(outbox.store().path())?;
    }
    let ready = outbox.ready()?;
    if !path.try_exists()? {
        // A standalone writer may have queued requests before its first
        // dispatcher. Its ingress journal distinguishes that initial open.
        let mut cursor = outbox.store().path().as_os_str().to_owned();
        cursor.push(".ingress");
        let cursor = PathBuf::from(cursor);
        if location(outbox.store().path())?.is_some() || (!ready.is_empty() && !initial) {
            return Err("Missing outbox restore journal".into());
        }
        if !cursor.try_exists()? {
            replace(&cursor, &0u64.to_le_bytes())?;
        }
        replace(&path, &serde_json::to_vec(&Restore::default())?)?;
    }
    let mut state = checkpoint_state(&path)?;
    if path.with_extension("entries").try_exists()? && location(outbox.store().path())?.is_some() {
        merge(&reader(&path.with_extension("entries"))?, &mut state)?;
    }
    let mut ids = ready.into_iter().collect::<std::collections::BTreeSet<_>>();
    // A terminal response may have committed before the last mirror sync.
    for saved in &state.attempts {
        if saved.egress.is_none() && outbox.request(saved.reservation.idempotency_key)?.is_some() {
            ids.insert(saved.reservation.idempotency_key);
        }
    }
    for id in ids {
        for prior in state
            .attempts
            .iter()
            .filter(|r| r.reservation.idempotency_key == id)
        {
            outbox.restore_attempt(prior)?;
        }
        let request = outbox.recover(id)?;
        for number in 1..=request.attempt {
            mirror(outbox, id, number)?;
        }
    }
    Ok(())
}

pub(crate) fn mirror(outbox: &Outbox, id: RequestId, number: u32) -> HostResult<()> {
    let path = journal(outbox)?;
    let mut state = checkpoint_state(&path)?;
    let retry_count = state.retry_ingresses.len();
    let current = outbox
        .attempt(id, number)?
        .ok_or("Missing outbox attempt")?;
    if location(outbox.store().path())?.is_some() {
        let db = reader(outbox.store().path())?;
        let origins = originating_retries(&db, id)?;
        capture_attempt(&path, &current, &origins)?;
        retain_retries(&reader(&path.with_extension("entries"))?, &mut state)?;
    }
    if let Some(saved) = state
        .attempts
        .iter_mut()
        .find(|r| r.reservation.idempotency_key == id && r.number == number)
    {
        if *saved == current {
            if state.retry_ingresses.len() != retry_count {
                replace(&path, &serde_json::to_vec(&state)?)?;
            }
            return Ok(());
        }
        if saved.reservation != current.reservation || saved.egress.is_some() {
            return Err("Conflicting outbox history".into());
        }
        *saved = current;
    } else {
        state.attempts.push(current);
    }
    replace(&path, &serde_json::to_vec(&state)?)
}

// SERVER-48. Keep append-only entries separate from the replaceable directory
// checkpoint. Each row names its original space ingress, even after a restore.
use commonfabric_core_store::log::EventOutcome;
use rusqlite::{Connection, OptionalExtension, params};

fn entries(path: &Path) -> HostResult<Connection> {
    let db = Connection::open(path.with_extension("entries"))?;
    db.execute_batch("PRAGMA wal_autocheckpoint=0; PRAGMA synchronous=FULL;
        CREATE TABLE IF NOT EXISTS origin(singleton INTEGER PRIMARY KEY CHECK(singleton=1),identity BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS history(position INTEGER PRIMARY KEY,record BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS statements(kind TEXT,issuer BLOB,id BLOB,statement BLOB NOT NULL,
        PRIMARY KEY(kind,issuer,id));
        CREATE TABLE IF NOT EXISTS consumed(nonce BLOB PRIMARY KEY,space BLOB,principal BLOB,verb INTEGER,
        expires INTEGER,consumed INTEGER,evidence BLOB,surface INTEGER);
        CREATE TABLE IF NOT EXISTS retries(ingress INTEGER PRIMARY KEY,principal BLOB NOT NULL,
        target BLOB NOT NULL,retry_key BLOB NOT NULL,batch INTEGER NOT NULL,outcome BLOB NOT NULL,
        UNIQUE(principal,target,retry_key));
        CREATE TABLE IF NOT EXISTS lookup_keys(principal BLOB,target BLOB,event BLOB,ingress INTEGER,
        PRIMARY KEY(principal,target,event));
        CREATE TABLE IF NOT EXISTS bounds(bound INTEGER PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS gaps(generation INTEGER PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS dispatch(id BLOB NOT NULL,attempt INTEGER NOT NULL,
        terminal INTEGER NOT NULL,record BLOB NOT NULL,PRIMARY KEY(id,attempt,terminal));
        CREATE TABLE IF NOT EXISTS plane(kind TEXT NOT NULL,id INTEGER NOT NULL,record BLOB NOT NULL,
        PRIMARY KEY(kind,id));")?;
    Ok(db)
}

fn append_bound(path: &Path, bound: u64) -> HostResult<()> {
    entries(path)?.execute("INSERT OR IGNORE INTO bounds VALUES(?)", [bound])?;
    Ok(())
}

fn reader(path: &Path) -> HostResult<Connection> {
    Ok(Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}

// The store assigns immutable numeric IDs to label atoms, classes, policies
// and grant records, including claim consumption and revocation.
const PLANE: [(&str, &str); 4] = [
    ("label_atoms", "atom"),
    ("label_dict", "class"),
    ("policies", "policy"),
    ("grants", "record"),
];

fn capture_plane(db: &Connection, log: &Connection) -> HostResult<()> {
    for (table, column) in PLANE {
        let last: i64 = log.query_row(
            "SELECT coalesce(max(id),-1) FROM plane WHERE kind=?",
            [table],
            |r| r.get(0),
        )?;
        let mut read = db.prepare(&format!(
            "SELECT id,{column} FROM {table} WHERE id>? ORDER BY id"
        ))?;
        let mut rows = read.query([last])?;
        while let Some(row) = rows.next()? {
            log.execute(
                "INSERT INTO plane VALUES(?,?,?)",
                params![table, row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?],
            )?;
        }
    }
    Ok(())
}

fn capture_retries(db: &Connection, log: &Connection, instance: [u8; 32]) -> HostResult<()> {
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='reviewed_origins')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        let mut query = db.prepare(
            "SELECT ingress,principal,target,retry_key,batch,outcome
            FROM reviewed_origins JOIN events USING(ingress)",
        )?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            Origin::read(row)?.capture(log)?;
        }
    }
    let mut query = db.prepare(
        "SELECT ingress,principal,target,retry_key,batch,outcome FROM events
        WHERE retry_key IS NOT NULL AND outcome IS NOT NULL AND substr(target,1,32)=?",
    )?;
    let mut rows = query.query([instance])?;
    while let Some(row) = rows.next()? {
        let origin = Origin::read(row)?;
        if origin.target.len() == 36
            && matches!(
                u32::from_le_bytes(origin.target[32..].try_into()?),
                1..=8 | 19 | 20
            )
        {
            origin.capture(log)?;
        }
    }
    Ok(())
}

impl Origin {
    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            ingress: row.get(0)?,
            principal: row.get(1)?,
            target: row.get(2)?,
            event: row.get(3)?,
            batch: row.get(4)?,
            outcome: row.get(5)?,
        })
    }

    fn capture(&self, log: &Connection) -> HostResult<()> {
        if !matches!(
            EventOutcome::decode(&self.outcome)?,
            EventOutcome::Invocation { applied: true, .. }
        ) {
            return Ok(());
        }
        let key = crate::exec_core::Retry::new(
            self.principal,
            commonfabric_core_ir::bundle::content_hash(&self.target),
            &self.event,
        );
        log.execute(
            "INSERT OR IGNORE INTO lookup_keys VALUES(?,?,?,?)",
            params![self.principal, key.target, key.event, self.ingress],
        )?;
        log.execute(
            "INSERT INTO retries VALUES(?,?,?,?,?,?) ON CONFLICT(ingress) DO NOTHING",
            params![
                self.ingress,
                self.principal,
                self.target,
                self.event,
                self.batch,
                self.outcome
            ],
        )?;
        Ok(())
    }
}

fn claim(row: &rusqlite::Row<'_>) -> rusqlite::Result<impl rusqlite::Params + use<>> {
    Ok((
        row.get::<_, Vec<u8>>(0)?,
        row.get::<_, Vec<u8>>(1)?,
        row.get::<_, Vec<u8>>(2)?,
        row.get::<_, i64>(3)?,
        row.get::<_, i64>(4)?,
        row.get::<_, i64>(5)?,
        row.get::<_, Option<Vec<u8>>>(6)?,
        row.get::<_, Option<i64>>(7)?,
    ))
}

const STATEMENTS: [(&str, &str); 2] = [("delegations", "id"), ("revocations", "target")];

fn capture_changes(
    db: &Connection,
    log: &Connection,
    instance: [u8; 32],
    authority: &[AuthorityRecord],
) -> HostResult<()> {
    capture_records(db, log, authority)?;
    capture_retries(db, log, instance)
}

fn authority_cursor(db: &Connection, log: &Connection) -> HostResult<u64> {
    let identity: [u8; 32] =
        db.query_row("SELECT v FROM meta WHERE k='store_instance_id'", [], |r| {
            r.get(0)
        })?;
    log.execute("INSERT OR IGNORE INTO origin VALUES(1,?)", [identity])?;
    if log.query_row("SELECT identity FROM origin", [], |r| {
        r.get::<_, [u8; 32]>(0)
    })? != identity
    {
        return Err("Restore journal belongs to another space".into());
    }
    let prior: u64 = log.query_row("SELECT coalesce(max(position),0) FROM history", [], |r| {
        r.get(0)
    })?;
    Ok(prior)
}

fn append_history<'a>(
    log: &Connection,
    records: impl Iterator<Item = &'a AuthorityRecord>,
) -> HostResult<()> {
    for change in records {
        log.execute(
            "INSERT INTO history VALUES(?,?)",
            params![change.position, rmp_serde::to_vec_named(change)?],
        )?;
    }
    Ok(())
}

fn capture_records(
    db: &Connection,
    log: &Connection,
    authority: &[AuthorityRecord],
) -> HostResult<()> {
    let prior = authority_cursor(db, log)?;
    append_history(log, authority.iter().filter(|r| r.position > prior))?;
    for (table, column) in STATEMENTS {
        let mut stmt = db.prepare(&format!("SELECT issuer,{column},statement FROM {table}"))?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            log.execute(
                "INSERT OR IGNORE INTO statements VALUES(?,?,?,?)",
                params![
                    table,
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, Vec<u8>>(2)?
                ],
            )?;
        }
    }
    let mut stmt=db.prepare("SELECT nonce,space,principal,verb,expires,consumed,evidence,surface FROM review_nonces WHERE consumed IS NOT NULL")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        log.execute(
            "INSERT OR IGNORE INTO consumed VALUES(?,?,?,?,?,?,?,?)",
            claim(row)?,
        )?;
    }
    capture_plane(db, log)
}

// Compare the independent checkpoint before the active database can repair
// a truncated sidecar and conceal an interval lost from both databases.
fn covers(log: &Connection, state: &Restore) -> HostResult<bool> {
    let (bound, gap): (u64, u64) = log.query_row(
        "SELECT coalesce((SELECT max(bound) FROM bounds),0),
                coalesce((SELECT max(generation) FROM gaps),0)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if bound < state.ingress || gap < state.journal_gap_gen {
        return Ok(false);
    }
    if !state.consumed_nonces.is_subset(&consumed_nonces(log)?) {
        return Ok(false);
    }
    for (table, _) in PLANE {
        let first = u64::from(matches!(table, "grants" | "policies"));
        let (count, min, max): (u64, Option<u64>, Option<u64>) = log.query_row(
            "SELECT count(*),min(id),max(id) FROM plane WHERE kind=?",
            [table],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        if count < state.plane_counts.get(table).copied().unwrap_or_default()
            || count > 0 && (min != Some(first) || max != Some(first + count - 1))
        {
            return Ok(false);
        }
    }
    let mut rows = log.prepare(
        "SELECT r.ingress FROM retries r JOIN lookup_keys k USING(ingress,principal) ORDER BY r.ingress",
    )?;
    let mut present = rows.query_map([], |r| r.get::<_, i64>(0))?;
    for expected in &state.retry_ingresses {
        loop {
            match present.next().transpose()? {
                Some(id) if id < *expected => continue,
                Some(id) if id == *expected => break,
                _ => return Ok(false),
            }
        }
    }
    for record in &state.authority {
        if !log.query_row(
            "SELECT EXISTS(SELECT 1 FROM history WHERE position=? AND record IN (?,?))",
            params![
                record.position,
                rmp_serde::to_vec_named(record)?,
                rmp_serde::to_vec(record)?
            ],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(false);
        }
    }
    for proof in &state.revocations {
        if !log.query_row(
            "SELECT EXISTS(SELECT 1 FROM statements WHERE kind='revocations' AND statement=?)",
            [proof],
            |row| row.get::<_, bool>(0),
        )? {
            return Ok(false);
        }
    }
    for attempt in &state.attempts {
        if !log.query_row(
            "SELECT EXISTS(SELECT 1 FROM dispatch
                WHERE id IN (?,?) AND attempt=? AND terminal=? AND record IN (?,?))",
            params![
                rmp_serde::to_vec_named(&attempt.reservation.idempotency_key)?,
                rmp_serde::to_vec(&attempt.reservation.idempotency_key)?,
                attempt.number,
                attempt.egress.is_some(),
                rmp_serde::to_vec_named(attempt)?,
                rmp_serde::to_vec(attempt)?
            ],
            |row| row.get::<_, bool>(0),
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

// The sidecar can be one commit ahead. Never shrink the expected set when
// opening a store that may have trimmed some of the original invocations.
fn retain_retries(log: &Connection, state: &mut Restore) -> HostResult<()> {
    let mut rows = log.prepare("SELECT ingress FROM retries")?;
    for row in rows.query_map([], |r| r.get::<_, i64>(0))? {
        state.retry_ingresses.insert(row?);
    }
    Ok(())
}

fn consumed_nonces(log: &Connection) -> HostResult<std::collections::BTreeSet<Vec<u8>>> {
    let mut stmt = log.prepare("SELECT nonce FROM consumed WHERE consumed IS NOT NULL")?;
    Ok(stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

fn merge(log: &Connection, state: &mut Restore) -> HostResult<()> {
    state.consumed_nonces.extend(consumed_nonces(log)?);
    retain_retries(log, state)?;
    for (table, _) in PLANE {
        let count: u64 =
            log.query_row("SELECT count(*) FROM plane WHERE kind=?", [table], |row| {
                row.get(0)
            })?;
        let expected = state.plane_counts.entry(table.to_owned()).or_default();
        *expected = (*expected).max(count);
    }
    let mut history = log.prepare("SELECT record FROM history ORDER BY position")?;
    let mut rows = history.query([])?;
    let mut n = 0;
    while let Some(row) = rows.next()? {
        let record: AuthorityRecord = rmp_serde::from_slice(&row.get::<_, Vec<u8>>(0)?)?;
        if let Some(known) = state.authority.get(n) {
            if known != &record {
                return Err("Conflicting authority history".into());
            }
        } else {
            state.authority.push(record);
        }
        n += 1;
    }
    let mut statements =
        log.prepare("SELECT statement FROM statements WHERE kind='revocations'")?;
    for bytes in statements.query_map([], |r| r.get::<_, Vec<u8>>(0))? {
        let bytes = bytes?;
        if !state.revocations.contains(&bytes) {
            state.revocations.push(bytes)
        }
    }
    let mut attempts = log.prepare("SELECT record FROM dispatch ORDER BY id,attempt,terminal")?;
    let mut rows = attempts.query([])?;
    while let Some(row) = rows.next()? {
        let current: Attempt = rmp_serde::from_slice(&row.get::<_, Vec<u8>>(0)?)?;
        if let Some(saved) = state.attempts.iter_mut().find(|a| {
            a.reservation.idempotency_key == current.reservation.idempotency_key
                && a.number == current.number
        }) {
            if saved.reservation != current.reservation
                || (saved.egress.is_some() && current.egress.is_some() && *saved != current)
            {
                return Err("Conflicting outbox history".into());
            }
            if current.egress.is_some() {
                *saved = current
            }
        } else {
            state.attempts.push(current)
        }
    }
    Ok(())
}

/// Holds the journal WAL open across a writer's turns. The independent
/// checkpoint marks the live interval before the first append and records
/// the complete retry set when the writer closes.
pub(super) struct Journal {
    path: PathBuf,
    log: Connection,
    // Keep the schema and statement cache warm without holding a read transaction.
    source: Connection,
    // A clean close can certify only the interval this writer observed.
    incomplete: bool,
    frame_bytes: u64,
    pending: bool,
    checkpoint: CheckpointResult,
}

type CheckpointResult = std::sync::Arc<std::sync::Mutex<Option<Checkpoint>>>;

/// A passive result belongs to this connection's data version. A commit
/// can restart the WAL at frame one without shrinking the file.
struct Checkpoint {
    db: Connection,
    version: i64,
    log: u64,
    remaining: u64,
}

fn data_version(db: &Connection) -> rusqlite::Result<i64> {
    db.pragma_query_value(None, "data_version", |row| row.get(0))
}

/// Returns the logical frame counts only when SQLite acquired the checkpoint lock.
fn passive(db: &Connection) -> HostResult<Option<(u64, u64)>> {
    let (busy, log, done): (i32, i64, i64) =
        db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    if busy != 0 || done < 0 || done > log {
        return Ok(None);
    }
    Ok(Some((log as u64, (log - done) as u64)))
}

/// SQLite can backfill the entire log in one call. Run oversized attempts
/// outside the writer turn and invalidate the result on any intervening write.
pub(super) struct Passive {
    db: Connection,
    checkpoint: CheckpointResult,
}

impl Passive {
    pub(super) fn run(self) -> HostResult<()> {
        let version = data_version(&self.db)?;
        if let Some((log, remaining)) = passive(&self.db)? {
            *self.checkpoint.lock().unwrap() = Some(Checkpoint {
                db: self.db,
                version,
                log,
                remaining,
            });
        }
        Ok(())
    }
}

impl Journal {
    // Arm before entering the space transaction. Any error return leaves the
    // interval uncertified, even if later calls succeed and the writer closes.
    pub(super) fn begin(slot: &mut Option<Self>, store: &binding::Store) -> HostResult<bool> {
        let journal = match slot {
            Some(journal) => journal,
            None => {
                let Some(path) = location(store.path())? else {
                    return Ok(false);
                };
                let mut state = checkpoint_state(&path)?;
                let incomplete = state.streaming;
                state.streaming = true;
                replace(&path, &serde_json::to_vec(&state)?)?;
                let log = entries(&path)?;
                log.execute_batch(
                    "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; PRAGMA fullfsync=ON; PRAGMA synchronous=FULL;",
                )?;
                slot.insert(Self {
                    path,
                    frame_bytes: log
                        .pragma_query_value(None, "page_size", |r| r.get::<_, u64>(0))?
                        + 24,
                    pending: false,
                    checkpoint: Default::default(),
                    log,
                    source: reader(store.path())?,
                    incomplete,
                })
            }
        };
        Ok(std::mem::replace(&mut journal.incomplete, true))
    }

    pub(super) fn complete(slot: &mut Option<Self>, previous: bool) {
        if let Some(journal) = slot {
            journal.incomplete = previous;
        }
    }

    pub(super) fn append(
        slot: &mut Option<Self>,
        store: &binding::Store,
        batch: u64,
    ) -> HostResult<()> {
        #[cfg(feature = "measure")]
        {
            super::measurement::record(super::measurement::Observation::JournalAppend(true));
        }
        let result = Self::append_batch(slot, store, batch);
        #[cfg(feature = "measure")]
        super::measurement::record(super::measurement::Observation::JournalAppend(false));
        result
    }

    fn append_batch(slot: &mut Option<Self>, store: &binding::Store, batch: u64) -> HostResult<()> {
        let Some(journal) = slot else { return Ok(()) };
        let db = &journal.source;
        let tx = journal.log.transaction()?;
        // Leave changes membership and reviewed application calls consume
        // grants. Administrative statements and nonces use capture_records.
        let prior = authority_cursor(db, &tx)?;
        append_history(&tx, store.authority_records_after(prior)?.iter())?;
        capture_plane(db, &tx)?;
        // The completed_batch index covers both invocations of a paired
        // commit. Recovery can also find them by the durable ingress marks.
        let mut count = 0;
        {
            let mut query = db.prepare(
                "SELECT ingress,principal,target,retry_key,batch,outcome FROM events
                WHERE batch=? AND retry_key IS NOT NULL AND outcome IS NOT NULL",
            )?;
            let mut rows = query.query([batch])?;
            while let Some(row) = rows.next()? {
                Origin::read(row)?.capture(&tx)?;
                count += 1;
            }
        }
        if count == 0 {
            return Err("Missing retry record for restore journal".into());
        }
        tx.commit()?;
        Ok(())
    }

    // Ingress reservations and dispatch records append through independent
    // connections. Check the shared WAL when the space turn ends.
    pub(super) fn needs_maintenance(&self) -> bool {
        self.pending || self.frames().is_ok_and(|frames| frames >= 512)
    }

    fn frames(&self) -> HostResult<u64> {
        let size = fs::metadata(self.path.with_extension("entries-wal"))?.len();
        Ok(size.saturating_sub(32).div_ceil(self.frame_bytes))
    }

    /// Bounds the remaining checkpoint work under the space turn. A pinned
    /// reader leaves maintenance pending for the next sweep.
    pub(super) fn maintain(&mut self, budget: u64) -> HostResult<Option<Passive>> {
        // The allocation only bounds the cost of a fresh PASSIVE. It can
        // cover several generations and says nothing about backfill progress.
        let allocation = self.frames()?;
        self.pending = allocation != 0;
        let prior = self.checkpoint.lock().unwrap().take();
        if !self.pending {
            return Ok(None);
        }
        let _frames = if allocation <= budget {
            self.log.busy_timeout(std::time::Duration::ZERO)?;
            let result = passive(&self.log);
            self.log.busy_timeout(std::time::Duration::from_secs(5))?;
            let Some((log, remaining)) = result? else {
                return Ok(None);
            };
            if remaining > budget {
                return Ok(None);
            }
            log
        } else if let Some(prior) = prior
            && prior.remaining <= budget
            && data_version(&prior.db)? == prior.version
        {
            prior.log
        } else {
            let db = Connection::open_with_flags(
                self.path.with_extension("entries"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
            )?;
            db.busy_timeout(std::time::Duration::ZERO)?;
            db.execute_batch("PRAGMA fullfsync=ON; PRAGMA synchronous=FULL;")?;
            return Ok(Some(Passive {
                db,
                checkpoint: self.checkpoint.clone(),
            }));
        };
        self.log.busy_timeout(std::time::Duration::ZERO)?;
        let result = self
            .log
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                r.get::<_, i32>(0)
            });
        self.log.busy_timeout(std::time::Duration::from_secs(5))?;
        if result? == 0 {
            self.pending = false;
            // Pay the new WAL header sync in the same maintenance turn.
            self.log
                .execute("INSERT OR REPLACE INTO origin SELECT * FROM origin", [])?;
            #[cfg(feature = "measure")]
            super::measurement::record(super::measurement::Observation::JournalFrames(_frames));
        }
        Ok(None)
    }

    fn finish(&self) -> HostResult<()> {
        if self.incomplete {
            return Ok(());
        }
        let mut state = checkpoint_state(&self.path)?;
        merge(&self.log, &mut state)?;
        // Compare the independent grant head before certifying the interval.
        // A missing tail has no following record to expose a discontinuity.
        let grants: u64 =
            self.source
                .query_row("SELECT coalesce(max(id),0) FROM grants", [], |r| r.get(0))?;
        if state
            .plane_counts
            .get("grants")
            .copied()
            .unwrap_or_default()
            < grants
            || !covers(&self.log, &state)?
        {
            return Err("Incomplete restore journal".into());
        }
        state.streaming = false;
        replace(&self.path, &serde_json::to_vec(&state)?)
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        if let Err(error) = self.finish() {
            eprintln!("Cannot checkpoint restore journal: {error}");
        }
    }
}

/// Mirrors the committed authority change before the directory publishes it.
pub(super) fn capture(store: &binding::Store, instance: [u8; 32]) -> HostResult<()> {
    let Some(path) = location(store.path())? else {
        return Ok(());
    };
    let db = reader(store.path())?;
    let mut log = entries(&path)?;
    let tx = log.transaction()?;
    capture_changes(&db, &tx, instance, &store.authority_records()?)?;
    if !path.try_exists()? {
        tx.commit()?;
        return Ok(());
    }
    let mut state = checkpoint_state(&path)?;
    merge(&tx, &mut state)?;
    tx.commit()?;
    replace(&path, &serde_json::to_vec(&state)?)?;
    Ok(())
}

// The open store registers this VFS. All writers must truncate the old WAL
// frames when starting a new cycle or the store can reject the next open.
pub(super) fn space_writer(database: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags_and_vfs(
        database,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        "cf_store_observed",
    )?;
    db.execute_batch(
        "PRAGMA synchronous=FULL; PRAGMA wal_autocheckpoint=0;
         PRAGMA fullfsync=ON; PRAGMA checkpoint_fullfsync=ON;
         PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;",
    )?;
    Ok(db)
}

// A rule firing changes the pending event's batch when it settles. Preserve
// its source before that update, then bind the retries to the outbox request
// in the same transaction as the effect. Ordinary batches never open the log.
pub(super) fn install_origins(database: &Path) -> HostResult<()> {
    let mut connection = space_writer(database)?;
    let db = connection.transaction()?;
    db.execute_batch("
      CREATE TABLE IF NOT EXISTS engine_intent(
        slot INTEGER PRIMARY KEY CHECK(slot=1),generation INTEGER,position INTEGER,
        writer BLOB NOT NULL, targets BLOB NOT NULL);
      CREATE TABLE IF NOT EXISTS rule_sources(batch INTEGER,source INTEGER,PRIMARY KEY(batch,source));
      CREATE TABLE IF NOT EXISTS rule_origins(
        source INTEGER,ingress INTEGER,principal BLOB,target BLOB,retry_key BLOB,
        batch INTEGER,outcome BLOB,PRIMARY KEY(source,ingress));
      CREATE TRIGGER IF NOT EXISTS retain_rule_origins AFTER INSERT ON events
      WHEN NEW.retry_key IS NULL AND NEW.outcome IS NULL
      BEGIN
        INSERT OR IGNORE INTO rule_origins
        SELECT NEW.batch,ingress,principal,target,retry_key,batch,outcome
        FROM events WHERE batch=NEW.batch AND retry_key IS NOT NULL AND outcome IS NOT NULL;
        INSERT OR IGNORE INTO rule_origins
        SELECT NEW.batch,ingress,principal,target,retry_key,o.batch,outcome
        FROM rule_sources s JOIN rule_origins o USING(source) WHERE s.batch=NEW.batch;
      END;
      CREATE TABLE IF NOT EXISTS outbox_origins(request BLOB,ingress INTEGER,principal BLOB,target BLOB,retry_key BLOB,batch INTEGER,outcome BLOB,PRIMARY KEY(request,ingress));
      CREATE TRIGGER IF NOT EXISTS remember_rule_source BEFORE UPDATE OF outcome ON events
      WHEN OLD.retry_key IS NULL AND OLD.outcome IS NULL AND NEW.batch>OLD.batch
      BEGIN
        INSERT OR IGNORE INTO rule_sources VALUES(NEW.batch,OLD.batch);
      END;
      DROP TRIGGER IF EXISTS remember_issue_scan;
      DROP TRIGGER IF EXISTS remember_deferred_issue_source;
      DROP TRIGGER IF EXISTS remember_issue_source;
      DROP TABLE IF EXISTS issue_scans;
      CREATE TABLE IF NOT EXISTS deferred_issue_scans(ingress INTEGER PRIMARY KEY, scan BLOB NOT NULL);
      CREATE TRIGGER IF NOT EXISTS finish_deferred_scan AFTER UPDATE OF outcome ON events
      WHEN OLD.outcome IS NULL AND NEW.outcome IS NOT NULL AND OLD.retry_key IS NULL
      BEGIN DELETE FROM deferred_issue_scans WHERE ingress=NEW.ingress; END;
      CREATE TABLE IF NOT EXISTS issue_writers(target BLOB PRIMARY KEY,writer BLOB NOT NULL);
      DROP TRIGGER IF EXISTS consume_issue_writer;
      CREATE TABLE IF NOT EXISTS queued_issues(
        target BLOB PRIMARY KEY, cause INTEGER NOT NULL, instance BLOB, handler INTEGER, marker BLOB);
      CREATE INDEX IF NOT EXISTS issue_cause ON queued_issues(cause);
      CREATE TRIGGER IF NOT EXISTS consume_queued_issue AFTER INSERT ON events
      WHEN length(NEW.target)=68 AND substr(NEW.target,37)=NEW.retry_key
      BEGIN DELETE FROM queued_issues WHERE target=NEW.target; END;
      CREATE TABLE IF NOT EXISTS issue_sources(target BLOB PRIMARY KEY,source INTEGER NOT NULL);
      CREATE TRIGGER IF NOT EXISTS consume_issue_source AFTER INSERT ON events
      WHEN length(NEW.target)=68 AND substr(NEW.target,37)=NEW.retry_key
      BEGIN
        INSERT OR IGNORE INTO rule_sources SELECT NEW.batch,source FROM issue_sources
        WHERE target=NEW.target;
        DELETE FROM issue_sources WHERE target=NEW.target;
      END;
    ")?;
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='outbox')",
        [],
        |row| row.get::<_, bool>(0),
    )? {
        db.commit()?;
        return Ok(());
    }
    db.execute_batch(
        "
      CREATE TRIGGER IF NOT EXISTS remember_effect_origins AFTER INSERT ON outbox
      BEGIN
        INSERT OR IGNORE INTO outbox_origins
        SELECT NEW.idempotency_key,ingress,principal,target,retry_key,batch,outcome
        FROM events WHERE batch=NEW.batch AND retry_key IS NOT NULL AND outcome IS NOT NULL;
        INSERT OR IGNORE INTO outbox_origins
        SELECT NEW.idempotency_key,ingress,principal,target,retry_key,o.batch,outcome
        FROM rule_sources s JOIN rule_origins o USING(source) WHERE s.batch=NEW.batch;
      END;
    ",
    )?;
    db.commit()?;
    Ok(())
}

// One engine write owns the space turn. Record its starting cut before
// execution so a crash on either side of the commit is distinguishable.
pub(super) fn stage_engine_intent(
    store: &binding::Store,
    writer: &super::routing::RuleWriter,
    targets: &std::collections::BTreeSet<super::SpaceId>,
) -> HostResult<()> {
    let head = store.read(|s| s.image_positions())?;
    space_writer(store.path())?.execute(
        "INSERT INTO engine_intent VALUES(1,?,?,?,?)",
        params![
            head.generation,
            head.space_position,
            rmp_serde::to_vec(writer)?,
            rmp_serde::to_vec(targets)?
        ],
    )?;
    Ok(())
}

// The catalog deduplicates the cut if recovery repeats the handoff.
pub(super) fn transfer_engine_intent(
    store: &binding::Store,
    source: super::SpaceId,
    catalog: &super::catalog::Catalog,
) -> HostResult<Option<super::catalog::RuleCut>> {
    let Some((generation, before, writer, targets)) = reader(store.path())?
        .query_row(
            "SELECT generation,position,writer,targets FROM engine_intent WHERE slot=1",
            [],
            |r| {
                Ok((
                    r.get::<_, u64>(0)?,
                    r.get::<_, u64>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(None);
    };
    let head = store.read(|s| s.image_positions())?;
    let position = head.space_position;
    let mut cut = None;
    if generation == head.generation && position > before {
        catalog.queue_rules(
            source,
            (generation, position),
            &rmp_serde::from_slice(&writer)?,
            &rmp_serde::from_slice(&targets)?,
        )?;
        cut = Some(super::catalog::RuleCut {
            source,
            generation,
            position,
        });
    }
    space_writer(store.path())?.execute("DELETE FROM engine_intent", [])?;
    Ok(cut)
}

// The internal event retains the original batch and plan. Its ingress
// identifies the exact candidates still eligible on a later projection.
#[derive(Serialize, Deserialize)]
pub(super) struct DeferredScan {
    pub writer: super::routing::RuleWriter,
    pub deadline: u64,
    pub targets: std::collections::BTreeSet<Vec<u8>>,
}

// Only a still-pending local source identifies a withdrawn candidate.
// Refused events consume the source and retain their writer pin.
pub(super) fn settle_withdrawn(
    database: &Path,
    batch: u64,
    withdrawn: &std::collections::BTreeSet<Vec<u8>>,
) -> HostResult<()> {
    let mut db = space_writer(database)?;
    let tx = db.transaction()?;
    for key in withdrawn {
        if tx.execute(
            "DELETE FROM issue_sources WHERE target=? AND source=?",
            params![key, batch],
        )? == 1
        {
            tx.execute("DELETE FROM issue_writers WHERE target=?", [key])?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn defer_scan(database: &Path, ingress: u64, scan: &DeferredScan) -> HostResult<()> {
    space_writer(database)?.execute(
        "INSERT OR REPLACE INTO deferred_issue_scans VALUES(?,?)",
        params![ingress, rmp_serde::to_vec(scan)?],
    )?;
    Ok(())
}

pub(super) fn deferred_scan(database: &Path, ingress: u64) -> HostResult<Option<DeferredScan>> {
    use rusqlite::OptionalExtension;
    let bytes: Option<Vec<u8>> = reader(database)?
        .query_row(
            "SELECT scan FROM deferred_issue_scans WHERE ingress=?",
            [ingress],
            |r| r.get(0),
        )
        .optional()?;
    Ok(bytes.map(|b| rmp_serde::from_slice(&b)).transpose()?)
}

/// Pin a marker before checking the interval budget. Later scans may
/// observe the same key but cannot substitute their own authority.
pub(super) fn issue_writers(
    database: &Path,
    batch: Option<u64>,
    cause: Option<i64>,
    writer: &super::routing::RuleWriter,
    targets: impl Iterator<Item = EventTarget>,
) -> HostResult<Vec<(super::routing::RuleWriter, bool)>> {
    let mut connection = space_writer(database)?;
    let tx = connection.transaction()?;
    let mut writers = Vec::new();
    let bytes = rmp_serde::to_vec(writer)?;
    for target in targets {
        let key = target.encode();
        if tx.execute(
            "INSERT OR IGNORE INTO issue_writers VALUES(?,?)",
            params![key, bytes],
        )? == 1
        {
            if let Some(batch) = batch {
                tx.execute(
                    "INSERT OR IGNORE INTO issue_sources VALUES(?,?)",
                    params![key, batch],
                )?;
            }
            if let Some(id) = cause {
                tx.execute(
                    "INSERT INTO queued_issues VALUES(?,?,?,?,?)",
                    params![key, id, target.instance, target.handler, target.owning_row],
                )?;
            }
        }
        // Even the same principal can have several cuts in flight. A
        // response scan cannot take ownership of an earlier rule cause.
        let (stored, owns): (Vec<u8>, bool) = tx.query_row(
            "SELECT writer,
                NOT EXISTS(SELECT 1 FROM issue_sources WHERE target=?1 AND source IS NOT ?2)
                AND NOT EXISTS(SELECT 1 FROM queued_issues WHERE target=?1 AND cause IS NOT ?3)
             FROM issue_writers WHERE target=?1",
            params![key, batch, cause],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        writers.push((rmp_serde::from_slice(&stored)?, owns));
    }
    tx.commit()?;
    Ok(writers)
}

pub(super) fn queued_issues(database: &Path, cause: i64) -> HostResult<Vec<EventTarget>> {
    let db = reader(database)?;
    let mut stmt = db.prepare(
        "SELECT instance,handler,marker FROM queued_issues WHERE cause=? ORDER BY target",
    )?;
    Ok(stmt
        .query_map([cause], |row| {
            Ok(EventTarget {
                instance: row.get(0)?,
                handler: row.get(1)?,
                owning_row: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

// A refused commit has no materialized marker. Keep the writer pin so
// another scan cannot retry the same key under a different principal.
pub(super) fn materialized_issue(database: &Path, target: EventTarget) -> HostResult<()> {
    space_writer(database)?.execute(
        "DELETE FROM issue_writers WHERE target=?",
        [target.encode()],
    )?;
    Ok(())
}

struct Origin {
    ingress: i64,
    principal: [u8; 32],
    target: Vec<u8>,
    event: Vec<u8>,
    batch: i64,
    outcome: Vec<u8>,
}

fn originating_retries(db: &Connection, id: RequestId) -> HostResult<Vec<Origin>> {
    let mut query = db.prepare(
        "SELECT ingress,principal,target,retry_key,batch,outcome
         FROM outbox_origins WHERE request=? ORDER BY ingress",
    )?;
    let mut rows = query.query([id])?;
    let mut origins = vec![];
    while let Some(row) = rows.next()? {
        origins.push(Origin::read(row)?);
    }
    Ok(origins)
}

fn capture_attempt(path: &Path, attempt: &Attempt, origins: &[Origin]) -> HostResult<()> {
    let id = attempt.reservation.idempotency_key;
    let mut log = entries(path)?;
    let tx = log.transaction()?;
    for origin in origins {
        origin.capture(&tx)?;
    }
    tx.execute(
        "INSERT OR IGNORE INTO dispatch VALUES(?,?,?,?)",
        params![
            rmp_serde::to_vec_named(&id)?,
            attempt.number,
            attempt.egress.is_some(),
            rmp_serde::to_vec_named(attempt)?
        ],
    )?;
    tx.commit()?;
    Ok(())
}

pub(super) fn public_key(root: &Path, id: super::SpaceId) -> HostResult<Option<Vec<u8>>> {
    let path = super::layout::locate(&root.join("restore"), id)?.with_extension("pub");
    Ok(if path.try_exists()? {
        Some(fs::read(path)?)
    } else {
        None
    })
}

/// A restored effect can predate every retained batch in the backup.
pub(super) fn restored_receipt(
    path: &Path,
    key: crate::exec_core::Retry,
) -> HostResult<Option<(Vec<u8>, crate::protocol::call::Outcome)>> {
    let file = path.with_extension("entries");
    if !file.try_exists()? {
        return Ok(None);
    }
    let log = reader(&file)?;
    let row = log
        .query_row(
            "SELECT r.target,r.outcome FROM lookup_keys k JOIN retries r USING(ingress)
        WHERE k.principal=? AND k.target=? AND k.event=? AND r.principal=k.principal",
            params![key.principal, key.target, key.event],
            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )
        .optional()?;
    let Some((target, bytes)) = row else {
        return Ok(None);
    };
    let EventOutcome::Invocation { receipt, .. } = EventOutcome::decode(&bytes)? else {
        return Err("Invalid journal receipt".into());
    };
    Ok(Some((target, *receipt)))
}

fn counter(db: &Connection, name: &str) -> HostResult<u64> {
    Ok(db
        .query_row("SELECT v FROM meta WHERE k=?", [name], |r| {
            r.get::<_, [u8; 8]>(0)
        })
        .optional()?
        .map_or(0, u64::from_le_bytes))
}

fn install(
    db: &mut Connection,
    log: &Connection,
    generation: u64,
    bound: u64,
    gap: u64,
) -> HostResult<()> {
    let tx = db.transaction()?;
    for (table, column) in PLANE {
        let mut query = log.prepare("SELECT id,record FROM plane WHERE kind=? ORDER BY id")?;
        let mut rows = query.query([table])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let bytes: Vec<u8> = row.get(1)?;
            let sql = format!("SELECT {column} FROM {table} WHERE id=?");
            if let Some(saved) = tx
                .query_row(&sql, [id], |r| r.get::<_, Vec<u8>>(0))
                .optional()?
            {
                if saved != bytes {
                    return Err("Conflicting restore plane".into());
                }
            } else {
                tx.execute(
                    &format!("INSERT INTO {table}(id,{column}) VALUES(?,?)"),
                    params![id, bytes],
                )?;
            }
        }
    }
    for (table, column) in STATEMENTS {
        let mut stmt = log.prepare("SELECT issuer,id,statement FROM statements WHERE kind=?")?;
        let mut rows = stmt.query([table])?;
        while let Some(row) = rows.next()? {
            let sql = format!(
                "INSERT INTO {table}(issuer,{column},statement) VALUES(?,?,?) ON CONFLICT(issuer,{column}) DO UPDATE SET statement=excluded.statement WHERE statement=excluded.statement"
            );
            if tx.execute(
                &sql,
                params![
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, Vec<u8>>(2)?
                ],
            )? != 1
            {
                return Err("Conflicting delegation statement".into());
            }
        }
    }
    let mut claims = log.prepare(
        "SELECT nonce,space,principal,verb,expires,consumed,evidence,surface FROM consumed",
    )?;
    let mut rows = claims.query([])?;
    while let Some(row) = rows.next()? {
        if tx.execute("INSERT INTO review_nonces(nonce,space,principal,verb,expires,consumed,evidence,surface) VALUES(?,?,?,?,?,?,?,?)
          ON CONFLICT(nonce) DO UPDATE SET consumed=excluded.consumed,evidence=excluded.evidence,surface=excluded.surface
          WHERE space=excluded.space AND principal=excluded.principal AND verb=excluded.verb AND expires=excluded.expires
          AND (consumed IS NULL OR consumed=excluded.consumed)",claim(row)?)?!=1 {return Err("Conflicting review claim".into())}
    }
    let mut query = log.prepare(
        "SELECT ingress,principal,target,retry_key,batch,outcome FROM retries ORDER BY ingress",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let ingress: i64 = row.get(0)?;
        let bytes: Vec<u8> = row.get(5)?;
        let mut outcome = EventOutcome::decode(&bytes)?;
        let EventOutcome::Invocation { receipt, .. } = &mut outcome else {
            return Err("Invalid restored receipt".into());
        };
        receipt.generation = generation;
        if tx.execute("INSERT INTO events(ingress,principal,target,retry_key,batch,outcome)
             VALUES(?,?,?,?,?,?) ON CONFLICT(ingress) DO UPDATE SET outcome=excluded.outcome
             WHERE principal=excluded.principal AND target=excluded.target AND retry_key=excluded.retry_key",
             params![ingress,row.get::<_,Vec<u8>>(1)?,row.get::<_,Vec<u8>>(2)?,row.get::<_,Vec<u8>>(3)?,row.get::<_,i64>(4)?,outcome.encode()?])?!=1 {
            return Err("Conflicting restore retry".into())
        }
    }
    for (name, n) in [
        ("generation", generation),
        ("ingress_bound", bound),
        ("journal_gap_gen", gap),
    ] {
        if n != 0 {
            tx.execute(
                "INSERT OR REPLACE INTO meta(k,v) VALUES(?,?)",
                params![name, n.to_le_bytes()],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn remember_genesis(
    root: &Path,
    genesis: &commonfabric_core_abi::space::Genesis,
) -> HostResult<()> {
    let Some(public) = genesis.signature.first_chunk::<1952>() else {
        return Ok(());
    };
    if commonfabric_core_identity::did_from_public_key(public).digest() != genesis.space_id {
        return Ok(());
    }
    let path =
        super::layout::locate(&root.join("restore"), genesis.space_id)?.with_extension("pub");
    if path.with_extension("").is_file() && !path.try_exists()? {
        replace(&path, public)?;
    }
    Ok(())
}

impl super::Directory {
    pub(crate) fn public_key(&self, id: super::SpaceId) -> HostResult<Option<Vec<u8>>> {
        public_key(&self.shared.root, id)
    }

    /// A refused predecessor also satisfies CLIENT-116 ordering. The query
    /// is scoped to this acting principal and this exact invocation site.
    pub(crate) fn predecessor_settled(
        &self,
        actor: commonfabric_core_exec::space_instance::PrincipalId,
        event: &crate::protocol::EventMessage,
        prior: &[u8],
    ) -> HostResult<bool> {
        let space = event.space.as_slice().try_into()?;
        let file =
            super::layout::locate(&self.shared.root.join("data"), space)?.join("space.sqlite");
        if !file.try_exists()? {
            return Ok(false);
        }
        let target = commonfabric_core_store::events::EventTarget {
            instance: event.instance.as_slice().try_into()?,
            handler: event.handler,
            owning_row: event
                .owning_row
                .as_deref()
                .map(TryInto::try_into)
                .transpose()?,
        };
        if let Some(readers) = self.shared.readers(space)
            && let Some(lane) = readers.lock().unwrap().as_ref()
        {
            return Ok(lane.reader.predecessor_settled(actor, target, prior)?);
        }
        Ok(reader(&file)?.query_row("SELECT EXISTS(SELECT 1 FROM events WHERE principal=? AND target=? AND retry_key=? AND outcome IS NOT NULL)",
          params![actor.0,target.encode(),prior],|r|r.get(0))?)
    }

    /// Restores an offline directory space from a consistent SQLite backup.
    /// The operator must explicitly accept a gap for missing or stale history.
    pub fn restore_backup(
        root: &Path,
        id: super::SpaceId,
        backup: &Path,
        accept_gap: bool,
    ) -> HostResult<u64> {
        use super::{
            create::{Registration, read_registration},
            layout,
        };
        let lock = fs::File::options()
            .write(true)
            .open(root.join("writer.lock"))?;
        lock.try_lock()?;
        let Registration::Active {
            owner,
            genesis,
            instance,
            generation,
        } = read_registration(root, id)?
        else {
            return Err("Inactive space".into());
        };
        let directory = layout::locate(&root.join("data"), id)?;
        let file = directory.join("space.sqlite");
        let path = layout::locate(&root.join("restore"), id)?;
        let present = file.try_exists()?;
        if !present
            && (file.with_extension("sqlite-wal").try_exists()?
                || file.with_extension("sqlite-shm").try_exists()?)
        {
            return Err("Detached SQLite files require recovery".into());
        }
        let current = present.then(|| binding::Store::open(&file)).transpose()?;
        let mut state = if path.try_exists()? {
            checkpoint_state(&path)?
        } else if accept_gap {
            Restore::default()
        } else {
            return Err("Missing restore journal".into());
        };
        let tmp = tempfile::tempdir_in(&directory)?;
        let staged = tmp.path().join("space.sqlite");
        let source = reader(backup)?;
        let identity = |db: &Connection| {
            db.query_row("SELECT v FROM meta WHERE k='store_instance_id'", [], |r| {
                r.get::<_, [u8; 32]>(0)
            })
        };
        let active = reader(if present { &file } else { backup })?;
        if identity(&source)? != identity(&active)? {
            return Err("Wrong space backup".into());
        }
        let sidecar = path.with_extension("entries");
        let covered = if sidecar.try_exists()? {
            covers(&reader(&sidecar)?, &state)?
        } else {
            state.ingress == 0
                && state.plane_counts.values().all(|&n| n == 0)
                && state.consumed_nonces.is_empty()
                && state.retry_ingresses.is_empty()
                && state.attempts.is_empty()
                && state.revocations.is_empty()
                && state.journal_gap_gen == 0
        };
        let stale = !covered
            || state.streaming
            || counter(&source, "ingress_bound")? > state.ingress
            || counter(&source, "generation")? > generation
            || !path.try_exists()?;
        if stale && !accept_gap {
            return Err("Stale restore journal".into());
        }
        if let Some(current) = &current {
            if current.space_genesis()?.is_none_or(|g| g.space_id != id) {
                return Err("Wrong active space".into());
            }
            let authority = current.authority_records()?;
            if authority.starts_with(&state.authority) {
                state.authority = authority
            } else if !state.authority.starts_with(&authority) {
                return Err("Conflicting authority history".into());
            }
            capture(current, instance)?;
        }
        let log = entries(&path)?;
        if let Some(origin) = log
            .query_row("SELECT identity FROM origin", [], |r| {
                r.get::<_, [u8; 32]>(0)
            })
            .optional()?
            && origin != identity(&source)?
        {
            return Err("Wrong backup lineage".into());
        }
        if !covered {
            state.retry_ingresses.clear();
            state.consumed_nonces.clear();
            state.plane_counts.clear();
        }
        merge(&log, &mut state)?;
        state.streaming = false;
        let last: u64 = log.query_row("SELECT coalesce(max(generation),0) FROM gaps", [], |r| {
            r.get(0)
        })?;
        let next = generation
            .max(last)
            .max(state.journal_gap_gen)
            .max(counter(&active, "generation")?)
            .max(counter(&active, "journal_gap_gen")?)
            .max(counter(&source, "journal_gap_gen")?)
            .max(counter(&source, "generation")?)
            .checked_add(1)
            .ok_or("Generation exhausted")?;
        let bound: u64 = log.query_row("SELECT coalesce(max(bound),0) FROM bounds", [], |r| {
            r.get(0)
        })?;
        state.ingress = state
            .ingress
            .max(bound)
            .max(counter(&source, "ingress_bound")?)
            .max(counter(&active, "ingress_bound")?);
        state.journal_gap_gen = state
            .journal_gap_gen
            .max(last)
            .max(counter(&active, "journal_gap_gen")?)
            .max(counter(&source, "journal_gap_gen")?);
        if stale {
            state.journal_gap_gen = next;
        }
        source.execute(
            "VACUUM INTO ?",
            [staged.to_str().ok_or("Invalid restore path")?],
        )?;
        drop(source);
        drop(active);
        drop(current);
        install(
            &mut Connection::open(&staged)?,
            &log,
            next,
            state.ingress,
            state.journal_gap_gen,
        )?;
        {
            let mut store = binding::Store::open(&staged)?;
            if store.space_genesis()?.is_none_or(|g| g.space_id != id) {
                return Err("Wrong space backup".into());
            }
            if state.authority.is_empty() && accept_gap {
                state.authority = store.authority_records()?
            }
            store.restore_authority(&state.authority)?;
            if let Some(history) = &state.follows {
                store.restore_follows(history)?;
            }
        }
        for db in [&staged, &file] {
            if !db.try_exists()? {
                continue;
            }
            let db = Connection::open(db)?;
            let busy: i64 = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
            if busy != 0 {
                return Err("Space is still in use".into());
            }
        }
        if stale {
            log.execute("INSERT OR IGNORE INTO bounds VALUES(?)", [state.ingress])?;
            for record in &state.authority {
                log.execute(
                    "INSERT OR IGNORE INTO history VALUES(?,?)",
                    params![record.position, rmp_serde::to_vec_named(record)?],
                )?;
            }
            for a in &state.attempts {
                log.execute(
                    "INSERT OR IGNORE INTO dispatch VALUES(?,?,?,?)",
                    params![
                        rmp_serde::to_vec_named(&a.reservation.idempotency_key)?,
                        a.number,
                        a.egress.is_some(),
                        rmp_serde::to_vec_named(a)?
                    ],
                )?;
            }
        }
        if state.journal_gap_gen > 0 {
            log.execute(
                "INSERT OR IGNORE INTO gaps VALUES(?)",
                [state.journal_gap_gen],
            )?;
        }
        replace(&path, &serde_json::to_vec(&state)?)?;
        fs::File::open(&staged)?.sync_all()?;
        fs::rename(staged, &file)?;
        fs::File::open(&directory)?.sync_all()?;
        replace(
            &layout::locate(&root.join("records"), id)?,
            &serde_json::to_vec(&Registration::Active {
                owner,
                genesis,
                instance,
                generation: next,
            })?,
        )?;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deferred_markers_inherit_only_their_first_scan_across_writers() -> HostResult<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("space.sqlite");
        let store = binding::Store::open(&path)?;
        install_origins(store.path())?;
        let db = space_writer(&path)?;
        let actor = [1u8; 32];
        let target = |marker| EventTarget {
            instance: [3; 32],
            handler: 4,
            owning_row: Some([marker; 32]),
        };
        let scan = EventTarget {
            handler: u32::MAX - 4,
            ..target(0)
        };
        // The first scan of this instance sees only marker 5. A later
        // scan sees two new markers and revisits the deferred one.
        for (batch, markers) in [(10, vec![5]), (20, vec![5, 6, 7])] {
            db.execute(
                "INSERT INTO events VALUES(?,?,?,?,?,?)",
                params![
                    batch,
                    actor,
                    target(0).encode(),
                    [batch as u8; 32],
                    batch,
                    b"accepted"
                ],
            )?;
            db.execute(
                "INSERT INTO events(ingress,principal,target,batch) VALUES(?,?,?,?)",
                params![batch + 1, actor, scan.encode(), batch],
            )?;
            let writer = super::super::routing::RuleWriter::new(
                commonfabric_core_store::events::PrincipalId([batch as u8; 32]),
                None,
            );
            let writers = issue_writers(
                &path,
                Some(batch),
                None,
                &writer,
                markers.into_iter().map(target),
            )?;
            assert_eq!(writers[0].0.actor.0, [10; 32]);
            assert_eq!(writers[0].1, batch == 10);
            assert!(
                writers
                    .iter()
                    .skip(1)
                    .all(|(w, owns)| *owns && w == &writer)
            );
            db.execute(
                "UPDATE events SET outcome=? WHERE ingress=?",
                params![b"delivered", batch + 1],
            )?;
            db.execute("DELETE FROM events WHERE batch=?", [batch])?;
        }
        drop(db);
        install_origins(store.path())?;
        let db = space_writer(&path)?;
        for (marker, writer, expected) in [(6, actor, 20), (7, [2; 32], 20), (5, actor, 10)] {
            let batch = 30 + marker;
            db.execute(
                "INSERT INTO events VALUES(?,?,?,?,?,?)",
                params![
                    batch,
                    writer,
                    target(marker).encode(),
                    [marker; 32],
                    batch,
                    b"accepted"
                ],
            )?;
            let origins = db
                .prepare(
                    "SELECT ingress FROM rule_sources JOIN rule_origins USING(source)
                 WHERE rule_sources.batch=?",
                )?
                .query_map([batch], |row| row.get::<_, i64>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            assert_eq!(origins, [expected]);
        }
        assert_eq!(
            db.query_row("SELECT count(*) FROM issue_sources", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
}

#[test]
fn restore_checkpoint_respects_the_frame_budget() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("restore");
    let log = entries(&path)?;
    log.execute_batch("PRAGMA journal_mode=WAL; INSERT INTO origin VALUES(1,zeroblob(32));")?;
    let other = entries(&path)?;
    assert_eq!(
        other.pragma_query_value(None, "wal_autocheckpoint", |r| r.get::<_, u32>(0))?,
        0
    );
    other.execute("INSERT INTO history VALUES(1,zeroblob(65536))", [])?;
    let mut journal = Journal {
        frame_bytes: log.pragma_query_value(None, "page_size", |r| r.get::<_, u64>(0))? + 24,
        log,
        path,
        source: Connection::open_in_memory()?,
        incomplete: true,
        pending: true,
        checkpoint: Default::default(),
    };
    let frames = journal.frames()?;
    assert!(frames > 1);
    journal.maintain(frames - 1)?.unwrap().run()?;
    assert!(journal.pending);
    assert_eq!(journal.frames()?, frames);
    assert!(journal.maintain(frames - 1)?.is_none());
    assert!(!journal.pending);
    assert_eq!(journal.frames()?, 1);
    assert_eq!(
        other.query_row("SELECT length(record) FROM history", [], |r| r
            .get::<_, u32>(0))?,
        65536
    );
    Ok(())
}

#[test]
fn oversized_journal_recovers_after_a_pinned_reader() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("restore");
    let log = entries(&path)?;
    log.execute_batch("PRAGMA journal_mode=WAL; INSERT INTO origin VALUES(1,zeroblob(32));")?;
    let reader = entries(&path)?;
    reader.execute_batch("BEGIN; SELECT * FROM origin;")?;
    let page = log.pragma_query_value(None, "page_size", |r| r.get::<_, u64>(0))?;
    log.execute("INSERT INTO history VALUES(1,zeroblob(?))", [page * 4100])?;
    let mut journal = Journal {
        path,
        log,
        source: Connection::open_in_memory()?,
        incomplete: true,
        frame_bytes: page + 24,
        pending: true,
        checkpoint: Default::default(),
    };
    assert!(journal.frames()? > 4096);
    journal.maintain(4096)?.unwrap().run()?;
    assert!(journal.pending);
    let retry = journal.maintain(4096)?.unwrap();
    journal.log.execute("INSERT INTO bounds VALUES(42)", [])?;
    reader.execute_batch("COMMIT")?;
    retry.run()?;
    assert!(journal.maintain(4096)?.is_none());
    assert!(!journal.pending);
    assert_eq!(journal.frames()?, 1);
    assert_eq!(
        reader.query_row("SELECT bound FROM bounds", [], |r| r.get::<_, u64>(0))?,
        42
    );
    Ok(())
}

#[test]
fn legacy_history_covers_the_authority_checkpoint() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let log = entries(&dir.path().join("log"))?;
    let record: AuthorityRecord = serde_json::from_value(
        serde_json::json!({"origin": vec![0u8;32], "position":1, "change":null, "invitation":null}),
    )?;
    let state = Restore {
        authority: vec![record.clone()],
        ..Default::default()
    };
    assert!(!covers(&log, &state)?);
    log.execute(
        "INSERT INTO history VALUES(?,?)",
        params![record.position, rmp_serde::to_vec(&record)?],
    )?;
    assert!(covers(&log, &state)?);
    Ok(())
}

#[test]
fn reused_wal_recovers_after_reader_release_and_bounds_the_next_large_write() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("restore");
    let log = entries(&path)?;
    log.execute_batch("PRAGMA journal_mode=WAL; INSERT INTO origin VALUES(1,zeroblob(32));")?;
    let reader = entries(&path)?;
    let page = log.pragma_query_value(None, "page_size", |r| r.get::<_, u64>(0))?;
    let mut journal = Journal {
        path,
        log,
        source: Connection::open_in_memory()?,
        incomplete: true,
        frame_bytes: page + 24,
        pending: true,
        checkpoint: Default::default(),
    };
    let large = "INSERT INTO history VALUES(?,zeroblob(?))";
    journal.log.execute(large, [1, page * 4200])?;
    journal.maintain(4096)?.unwrap().run()?;
    // SQLite restarts at frame one while keeping the allocation on disk.
    journal.log.execute("INSERT INTO bounds VALUES(42)", [])?;
    reader.execute_batch("BEGIN; SELECT * FROM bounds;")?;
    journal.log.execute("INSERT INTO bounds VALUES(43)", [])?;
    if let Some(job) = journal.maintain(4096)? {
        job.run()?;
    }
    assert!(journal.pending);
    reader.execute_batch("COMMIT")?;
    for _ in 0..3 {
        if let Some(job) = journal.maintain(4096)? {
            job.run()?;
        } else if !journal.pending {
            break;
        }
    }
    assert!(!journal.pending, "released reader still blocks truncation");
    journal.log.execute(large, [2, page * 4200])?;
    journal.maintain(4096)?.unwrap().run()?;
    journal.log.execute(large, [3, page * 4100])?;
    journal
        .maintain(4096)?
        .expect("reused pages need passive backfill outside the turn")
        .run()?;
    assert!(journal.maintain(4096)?.is_none());
    assert!(!journal.pending);
    Ok(())
}

#[tokio::test]
async fn independent_journal_writers_schedule_checkpoints() -> HostResult<()> {
    use commonfabric_core_store::outbox::{Binding, Reservation};

    let root = tempfile::tempdir()?;
    let (directory, id) = super::application::test_directory(root.path())?;
    let shared = &directory.shared;
    let mut turn = shared.turn(id).await;
    turn.slot.wake(shared, id)?;
    let live = turn.slot.live.as_mut().unwrap();
    let worker = &mut live.application;
    let previous = Journal::begin(&mut worker.journal, live.core.store())?;
    let journal = worker.journal.as_ref().unwrap();
    capture_changes(
        &journal.source,
        &journal.log,
        live.instance,
        &live.core.store().authority_records()?,
    )?;
    Journal::complete(&mut worker.journal, previous);
    let path = worker.journal.as_ref().unwrap().path.clone();
    assert!(!worker.needs_maintenance());

    for dispatch in [false, true] {
        let mut checkpoints = 0;
        for number in 1..=1050 {
            if dispatch {
                let attempt = Attempt {
                    number,
                    reservation: Reservation {
                        idempotency_key: [1; 32],
                        sink_id: [2; 32],
                        digest: [3; 32],
                        principal: id,
                        binding: Binding {
                            grant: [4; 32],
                            idempotent: true,
                            response_label: Default::default(),
                            instance: [5; 32],
                            handler: 0,
                            owning_row: None,
                        },
                        reserved_at_ms: 0,
                    },
                    egress: None,
                };
                capture_attempt(&path, &attempt, &[])?;
            } else {
                append_bound(&path, u64::from(number))?;
            }
            if worker.needs_maintenance() {
                assert!(worker.maintain(&mut live.core)?.is_none());
                checkpoints += 1;
            }
            assert!(
                worker.journal.as_ref().unwrap().frames()? < 512,
                "dispatch={dispatch}"
            );
        }
        assert!(checkpoints >= 2);
    }
    Ok(())
}
