//! SERVER-48 recovery information survives replacing the database with an
//! older backup. SQLite remains the authority during ordinary execution.
use super::create::replace;
use crate::{HostResult, lifecycle::chain::SessionLimits};
use commonfabric_core_exec::outbox::RequestId;
use commonfabric_core_kernel::FactoredLabel;
use commonfabric_core_store::{
    binding::{self, Error},
    events::{EventTarget, PrincipalId},
    members::AuthorityRecord,
    outbox::{self, Attempt, Outbox},
    two_commit::{decode_label, encode_label},
};
use serde::{Deserialize, Serialize, de::IgnoredAny};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Restore {
    pub ingress: u64,
    pub journal_gap_gen: u64,
    pub follows: Option<commonfabric_core_store::space::follow::FollowHistory>,
    pub authority: Vec<AuthorityRecord>,
    pub revocations: Vec<Vec<u8>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    streaming: bool,
    plane_counts: BTreeMap<String, u64>,
    /// How many of each of [`ROWS`] the entries must hold.
    rows: BTreeMap<String, u64>,
    /// The entries may lack the attempts of requests that had ended and expired
    /// by this time. A sweep removes them (SERVER-48).
    swept: i64,
    /// The lists that an earlier version kept in place of `rows`. Reading a
    /// checkpoint turns them into counts.
    #[serde(skip_serializing)]
    attempts: Vec<ListedAttempt>,
    #[serde(skip_serializing)]
    consumed_nonces: Vec<IgnoredAny>,
    #[serde(skip_serializing)]
    retry_ingresses: Vec<IgnoredAny>,
}

#[derive(Deserialize)]
struct ListedAttempt {
    egress: Option<IgnoredAny>,
}

impl Restore {
    /// Whether the entries must hold an attempt to send a request.
    pub fn attempted(&self) -> bool {
        self.rows.get(ATTEMPT).is_some_and(|&count| count > 0)
    }

    /// Requires the entries to hold as many rows as the lists named.
    fn count_lists(&mut self) {
        let attempts = std::mem::take(&mut self.attempts);
        let retries = std::mem::take(&mut self.retry_ingresses).len();
        for (kind, listed) in [
            (CONSUMED, std::mem::take(&mut self.consumed_nonces).len()),
            (RETRY, retries),
            (LOOKUP, retries),
            (ATTEMPT, attempts.len()),
            (
                ENDED,
                attempts.iter().filter(|a| a.egress.is_some()).count(),
            ),
        ] {
            if listed > 0 {
                let expected = self.rows.entry(kind.to_owned()).or_default();
                *expected = (*expected).max(listed as u64);
            }
        }
    }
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
        let counted = state.rows.clone();
        merge(&tx, &mut state)?;
        tx.commit()?;
        // A stop can leave a row that the checkpoint does not count.
        if counted != state.rows {
            save(path, &state)?;
        }
    }
    Ok(state)
}

pub(super) fn save(path: &Path, state: &Restore) -> HostResult<()> {
    replace(path, &serde_json::to_vec(state)?)
}

pub(super) fn checkpoint_state(path: &Path) -> HostResult<Restore> {
    let bytes = fs::read(path)?;
    if bytes.first() == Some(&b'[') {
        return Ok(Restore {
            authority: serde_json::from_slice(&bytes)?,
            ..Default::default()
        });
    }
    let mut state: Restore = serde_json::from_slice(&bytes)?;
    state.count_lists();
    Ok(state)
}

pub(crate) use super::layout::journal as location;

pub(crate) fn record_bound(database: &Path, bound: u64) -> binding::Result<()> {
    let path = location(database)
        .map_err(|_| Error::Format("Invalid restore path"))?
        .ok_or(Error::Format("Missing restore directory"))?;
    let mut state =
        checkpoint_state(&path).map_err(|_| Error::Format("Missing restore journal"))?;
    if bound > state.ingress {
        append_bound(&path, bound).map_err(|_| Error::CommitOutcomeIndeterminate)?;
        state.ingress = bound;
        save(&path, &state).map_err(|_| Error::CommitOutcomeIndeterminate)?;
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

/// Repairs either half of an interrupted mirror before sending or settling.
/// `opening` is true when the space opens or wakes, which also checks that the
/// journal still holds every attempt that it counted.
pub(crate) fn reconcile(outbox: &mut Outbox, initial: bool, opening: bool) -> HostResult<()> {
    let path = journal(outbox)?;
    if location(outbox.store().path())?.is_some() {
        outbox.store_mut().install_origins()?;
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
        save(&path, &Restore::default())?;
    }
    let mut ids = ready.into_iter().collect::<BTreeSet<_>>();
    if path.with_extension("entries").try_exists()? {
        let log = entries(&path)?;
        // A stop can leave the end of an attempt in the space alone. A request
        // that was fenced or canceled has no end, and needs nothing here.
        let open = if opening { unanswered(&log)? } else { vec![] };
        for (id, number) in open {
            if outbox.egress(id, number)?.is_some() {
                ids.insert(id);
            }
        }
        for id in &ids {
            for prior in attempts(&log, *id)? {
                outbox.restore_attempt(&prior)?;
            }
        }
    }
    let mut repaired = false;
    for id in ids {
        let request = outbox.recover(id)?;
        for number in 1..=request.attempt {
            repaired |= !record(&path, outbox.store(), id, number)?.is_empty();
        }
    }
    if opening || repaired {
        recount(&path, outbox.store())?;
    }
    Ok(())
}

/// Compares the attempts in the journal with their count and with the space,
/// and writes back those that only the space still holds. An attempt that both
/// have lost was perhaps sent, so its request must not go out again (SERVER-49).
fn recount(path: &Path, store: &binding::Store) -> HostResult<()> {
    let mut state = checkpoint_state(path)?;
    let held = outbox::count_attempts(store, state.swept)?;
    if !path.with_extension("entries").try_exists()? && state.rows.is_empty() && held == [0, 0] {
        return Ok(());
    }
    let counted = |kind| state.rows.get(kind).copied().unwrap_or_default();
    let expected = [
        (ATTEMPT, counted(ATTEMPT).max(held[0])),
        (ENDED, counted(ENDED).max(held[1])),
    ];
    if lacks_attempts(path, expected)? {
        record_all(path, store, state.swept)?;
        if lacks_attempts(path, expected)? {
            return Err(
                "The restore journal lost records of effect attempts. The space opens after a \
                 `Directory::restore_backup` that accepts the gap"
                    .into(),
            );
        }
    }
    let counted = state.rows.clone();
    raise_counts(&entries(path)?, &mut state)?;
    if counted != state.rows {
        save(path, &state)?;
    }
    Ok(())
}

fn lacks_attempts(path: &Path, expected: [(&str, u64); 2]) -> HostResult<bool> {
    let log = entries(path)?;
    for (kind, expected) in expected {
        let rows = ROWS.iter().find(|(name, _)| *name == kind);
        if count(&log, rows.ok_or("Unknown kind of entry")?.1)? < expected {
            return Ok(true);
        }
    }
    Ok(false)
}

fn record_all(path: &Path, store: &binding::Store, over: i64) -> HostResult<()> {
    for (id, number) in outbox::attempts(store, over)? {
        record(path, store, id, number)?;
    }
    Ok(())
}

/// What a sweep removes at once, so that the space does not wait long for it.
const SWEPT_REQUESTS: usize = 100;
const SWEPT_BYTES: u64 = 4 << 20;

/// Removes the attempts of the requests that had ended and expired by `before`,
/// to give the space on disk back (SERVER-48). If a restore puts such a request
/// back as one that was not sent, its time is over, so it ends as expired and
/// does not go out again. Returns whether more are left.
pub(crate) fn sweep(outbox: &Outbox, before: i64) -> HostResult<bool> {
    let path = journal(outbox)?;
    if !path.with_extension("entries").try_exists()? {
        return Ok(false);
    }
    let mut log = entries(&path)?;
    let (old, more) = old_requests(&log, outbox.store(), before)?;
    if old.is_empty() {
        return Ok(false);
    }
    let mut state = checkpoint_state(&path)?;
    let tx = log.transaction()?;
    for id in &old {
        let removed: [u64; 2] = tx.query_row(
            "SELECT count(DISTINCT attempt),sum(terminal) FROM dispatch WHERE id=?",
            [id],
            |r| Ok([r.get(0)?, r.get(1)?]),
        )?;
        for (kind, removed) in [ATTEMPT, ENDED].into_iter().zip(removed) {
            let counted = state.rows.entry(kind.to_owned()).or_default();
            *counted = counted.saturating_sub(removed);
        }
        tx.execute("DELETE FROM dispatch WHERE id=?", [id])?;
    }
    state.swept = state.swept.max(before);
    // The checkpoint goes first. After a stop between the two, the entries
    // hold more than it counts, which is no loss.
    save(&path, &state)?;
    tx.commit()?;
    Ok(more)
}

/// Finds the first requests that a sweep removes, and whether it may leave some.
fn old_requests(
    log: &Connection,
    store: &binding::Store,
    before: i64,
) -> HostResult<(BTreeSet<Vec<u8>>, bool)> {
    let mut old = BTreeSet::new();
    let mut bytes = 0;
    // The length of a record is known without reading the record.
    let mut size = log.prepare("SELECT sum(length(record)) FROM dispatch WHERE id=?")?;
    let mut query = log.prepare("SELECT id FROM dispatch ORDER BY rowid")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let id: Vec<u8> = row.get(0)?;
        if old.contains(&id) {
            continue;
        }
        let Some([made, expires]) = outbox::ended(store, rmp_serde::from_slice(&id)?)? else {
            continue;
        };
        // The rows follow the order of the attempts, since an end takes the
        // place of its reservation. Those after this one expire later still.
        // Where a repair has changed the order, a later sweep finds the rest.
        if made >= before {
            break;
        }
        if expires <= before {
            if old.len() == SWEPT_REQUESTS || bytes >= SWEPT_BYTES {
                return Ok((old, true));
            }
            // Later attempts of the request can lie past the end of this batch.
            bytes += size.query_row([&id], |r| r.get::<_, u64>(0))?;
            old.insert(id);
        }
    }
    Ok((old, false))
}

/// Writes one attempt to the entries and returns the kind of each new row.
fn record(
    path: &Path,
    store: &binding::Store,
    id: RequestId,
    number: u32,
) -> HostResult<Vec<&'static str>> {
    let attempt = outbox::attempt(store, id, number)?.ok_or("Missing outbox attempt")?;
    let origins = if location(store.path())?.is_some() {
        originating_retries(&reader(store.path())?, id)?
    } else {
        vec![]
    };
    capture_attempt(path, &attempt, &origins)
}

/// Records one attempt. Its cost does not depend on the attempts before it.
pub(crate) fn mirror(outbox: &Outbox, id: RequestId, number: u32) -> HostResult<()> {
    let path = journal(outbox)?;
    let added = record(&path, outbox.store(), id, number)?;
    if !added.is_empty() {
        // Replacing the checkpoint also syncs the directory, and with it the
        // end of SQLite's own journal beside the entries.
        let mut state = checkpoint_state(&path)?;
        for kind in added {
            *state.rows.entry(kind.to_owned()).or_default() += 1;
        }
        save(&path, &state)?;
    }
    Ok(())
}

/// The attempts whose end is not recorded. A file that an earlier version
/// wrote can hold the reservation of an attempt beside its end.
fn unanswered(log: &Connection) -> HostResult<Vec<(RequestId, u32)>> {
    let mut query = log.prepare(
        "SELECT id,attempt FROM dispatch AS d WHERE terminal=0 AND NOT EXISTS(
            SELECT 1 FROM dispatch AS t WHERE t.id=d.id AND t.attempt=d.attempt AND t.terminal=1)",
    )?;
    let rows = query.query_map([], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get(1)?)))?;
    rows.map(|row| {
        let (id, number) = row?;
        Ok((rmp_serde::from_slice(&id)?, number))
    })
    .collect()
}

fn attempts(log: &Connection, id: RequestId) -> HostResult<Vec<Attempt>> {
    let mut query =
        log.prepare("SELECT record FROM dispatch WHERE id=? ORDER BY attempt,terminal")?;
    let rows = query.query_map([rmp_serde::to_vec_named(&id)?], |r| r.get::<_, Vec<u8>>(0))?;
    rows.map(|row| Ok(rmp_serde::from_slice(&row?)?)).collect()
}

// SERVER-48. Keep the entries, which grow by a row at a time, separate from the
// directory checkpoint, which is replaced as a whole. The end of an effect
// attempt replaces a row, and a sweep removes the rows of old requests. Each
// row names its original space ingress, even after a restore.
use commonfabric_core_store::log::EventOutcome;
use rusqlite::{Connection, OptionalExtension, params, types::ValueRef};

#[cfg(test)]
thread_local! {
    pub(super) static AUXILIARY_IO: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn entries(path: &Path) -> HostResult<Connection> {
    #[cfg(test)]
    AUXILIARY_IO.set(AUXILIARY_IO.get() + 1);
    let db = Connection::open(path.with_extension("entries"))?;
    // What a sweep removes goes back to the disk. SQLite takes this for an
    // empty file only, and in another it would write a page at each open.
    if db.query_row("PRAGMA page_count", [], |r| r.get::<_, u64>(0))? == 0 {
        db.execute_batch("PRAGMA auto_vacuum=FULL")?;
    }
    db.execute_batch(include_str!("entries.sql"))?;
    Ok(db)
}

fn append_bound(path: &Path, bound: u64) -> HostResult<()> {
    entries(path)?.execute("INSERT OR IGNORE INTO bounds VALUES(?)", [bound])?;
    Ok(())
}

/// The position of the last change of membership or invitations that the
/// journal at `path` holds, or 0.
pub(super) fn authority_position(path: &Path) -> HostResult<u64> {
    let state = checkpoint_state(path)?;
    let checkpoint = state.authority.last().map_or(0, |last| last.position);
    // The entries can be one commit ahead of the checkpoint.
    let entries = path.with_extension("entries");
    if !entries.try_exists()? {
        return Ok(checkpoint);
    }
    let entries: u64 = reader(&entries)?.query_row(
        "SELECT coalesce(max(position),0) FROM history",
        [],
        |row| row.get(0),
    )?;
    Ok(checkpoint.max(entries))
}

pub(super) fn reader(path: &Path) -> HostResult<Connection> {
    #[cfg(test)]
    AUXILIARY_IO.set(AUXILIARY_IO.get() + 1);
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

// The entries that the checkpoint counts and does not repeat. An attempt is
// one row, which its end replaces, so the ends have a count of their own. A
// file that an earlier version wrote can have a second row for an attempt.
const CONSUMED: &str = "consumed";
const ATTEMPT: &str = "attempts";
const ENDED: &str = "ended";
const RETRY: &str = "retries";
const LOOKUP: &str = "lookup_keys";
const ROWS: [(&str, &str); 5] = [
    (CONSUMED, "consumed WHERE consumed IS NOT NULL"),
    (RETRY, "retries"),
    (LOOKUP, "lookup_keys"),
    (ATTEMPT, "(SELECT DISTINCT id,attempt FROM dispatch)"),
    (ENDED, "dispatch WHERE terminal=1"),
];

fn count(log: &Connection, rows: &str) -> rusqlite::Result<u64> {
    log.query_row(&format!("SELECT count(*) FROM {rows}"), [], |r| r.get(0))
}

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

    /// Returns whether the journal lacked this retry.
    fn capture(&self, log: &Connection) -> HostResult<bool> {
        if !matches!(
            EventOutcome::decode(&self.outcome)?,
            EventOutcome::Invocation { applied: true, .. }
        ) {
            return Ok(false);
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
        let added = log.execute(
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
        Ok(added > 0)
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
    for (kind, rows) in ROWS {
        if count(log, rows)? < state.rows.get(kind).copied().unwrap_or_default() {
            return Ok(false);
        }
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
    Ok(true)
}

fn merge(log: &Connection, state: &mut Restore) -> HostResult<()> {
    raise_counts(log, state)?;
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
    merge_revocations(log, &mut state.revocations)
}

/// The entries can be one commit ahead of the checkpoint. A smaller number of
/// rows shows a loss, so a count falls only by what a sweep removes.
fn raise_counts(log: &Connection, state: &mut Restore) -> HostResult<()> {
    for (kind, rows) in ROWS {
        let expected = state.rows.entry(kind.to_owned()).or_default();
        *expected = (*expected).max(count(log, rows)?);
    }
    Ok(())
}

fn merge_revocations(log: &Connection, revocations: &mut Vec<Vec<u8>>) -> HostResult<()> {
    let statements = "SELECT statement FROM statements WHERE kind='revocations'";
    read_revocations(log, statements, revocations)
}

fn read_revocations(
    db: &Connection,
    query: &str,
    revocations: &mut Vec<Vec<u8>>,
) -> HostResult<()> {
    let mut statements = db.prepare(query)?;
    let rows = statements.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
    add_new(revocations, rows.collect::<rusqlite::Result<Vec<_>>>()?);
    Ok(())
}

fn add_new(known: &mut Vec<Vec<u8>>, more: Vec<Vec<u8>>) {
    for bytes in more {
        if !known.contains(&bytes) {
            known.push(bytes);
        }
    }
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
    pub(super) fn begin(active: &mut Option<Self>, store: &binding::Store) -> HostResult<bool> {
        let journal = match active {
            Some(journal) => journal,
            None => {
                let Some(path) = location(store.path())? else {
                    return Ok(false);
                };
                let mut state = checkpoint_state(&path)?;
                let incomplete = state.streaming;
                state.streaming = true;
                save(&path, &state)?;
                let log = entries(&path)?;
                log.execute_batch(
                    "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; PRAGMA fullfsync=ON; PRAGMA synchronous=FULL;",
                )?;
                active.insert(Self {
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
        save(&self.path, &state)
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        if let Err(error) = self.finish() {
            crate::auth::log_error("Cannot checkpoint restore journal", error);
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
    save(&path, &state)
}

// The open store registers this VFS. It removes old WAL frames when a write
// starts a new cycle, and those after the last commit at a connection's first
// write. Without that the store can reject the next open. Each connection from
// here therefore makes one transaction.
pub(super) fn space_writer(database: &Path) -> rusqlite::Result<Connection> {
    #[cfg(test)]
    AUXILIARY_IO.set(AUXILIARY_IO.get() + 1);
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

// Erases what `stage_engine_intent` stored, once the rules of other spaces wait in
// the catalog or nothing was committed.
pub(super) fn clear_engine_intent(store: &binding::Store) -> HostResult<()> {
    let db = space_writer(store.path())?;
    // The catalog takes the same rules twice if a loss of power undoes this.
    db.execute_batch("PRAGMA synchronous=NORMAL")?;
    db.execute("DELETE FROM engine_intent", [])?;
    Ok(())
}

// One engine write owns the space turn. Record its starting cut before
// execution so a crash on either side of the commit is distinguishable.
pub(super) fn stage_engine_intent(
    store: &binding::Store,
    writer: &super::routing::RuleWriter,
    targets: &BTreeSet<super::SpaceId>,
) -> HostResult<()> {
    let head = store.read(|s| s.image_positions())?;
    space_writer(store.path())?.execute(
        "INSERT INTO engine_intent VALUES(1,?,?,?,?)",
        params![
            head.generation,
            head.space_position,
            writer.encode()?,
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
    let Some(intent) = store.engine_intent()? else {
        return Ok(None);
    };
    let generation = intent.generation;
    let before = intent.position;
    let head = store.read(|s| s.image_positions())?;
    let position = head.space_position;
    let mut cut = None;
    if generation == head.generation && position > before {
        catalog.queue_rules(
            source,
            (generation, position),
            &rmp_serde::from_slice(&intent.writer)?,
            &rmp_serde::from_slice(&intent.targets)?,
        )?;
        cut = Some(super::catalog::RuleCut {
            source,
            generation,
            position,
        });
    }
    clear_engine_intent(store)?;
    Ok(cut)
}

/// The limits of a scan caused by a change in another instance.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Follow {
    /// A run whose recorded answer continues the chain (VIEW-70).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<[u8; 32]>,
    /// A read or a change in another space can start a chain without a
    /// press in the local batch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub presses: Vec<String>,
    /// An immediate scan has no timer to restore.
    pub immediate: bool,
    /// A forwarded event changed the instance itself.
    pub changed: bool,
    /// A superseded cause can send only the creator's events.
    pub personal: bool,
    /// The depth of the next event, also when a retry keeps only some rules.
    pub depth: u32,
    /// Other changes that happened while this scan waited. Only a call
    /// that reads such a change follows it in the chain (VIEW-70).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<[u8; 32], u32>,
}

// The internal event retains the original batch and plan. Its ingress
// identifies the exact candidates still eligible on a later projection.
#[derive(Serialize, Deserialize)]
pub(super) struct DeferredScan {
    pub writer: super::routing::RuleWriter,
    pub deadline: u64,
    pub targets: BTreeSet<Vec<u8>>,
    /// The rules whose trigger query failed in this scan.
    #[serde(default)]
    pub failed: BTreeSet<u32>,
    /// Whether a rule could not tell which of its events are due, because its
    /// trigger query reads a Home that could not be read, or because the calls
    /// of a creator have not seen the refusals yet. The scan then runs again as a
    /// whole. `failed` decides nothing, and `targets` only says what is held.
    #[serde(default)]
    pub again: bool,
    /// The Homes that rules of this scan need and that could not be read.
    #[serde(default)]
    pub homes: BTreeSet<super::SpaceId>,
    /// When the scan runs again even if none of `homes` can be read.
    #[serde(default)]
    pub due: Option<u64>,
    /// The rule firings that a scan follows which runs as a whole (VIEW-70).
    #[serde(default)]
    pub depth: u32,
    /// The rules that have rows of their list left for a later turn, and where each
    /// of them goes on.
    #[serde(default)]
    pub unfinished: Unfinished,
    /// The change that queued this scan. Positional records must keep
    /// the writer, deadline and targets first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<Follow>,
}

/// For each rule, the last common row and the last other row that had a turn.
pub(super) type Unfinished = BTreeMap<u32, [Option<[u8; 32]>; 2]>;

// Only a still-pending local source identifies a withdrawn candidate.
// Refused events consume the source and retain their writer pin.
pub(super) fn settle_withdrawn(
    database: &Path,
    batch: u64,
    withdrawn: &BTreeSet<Vec<u8>>,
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
        params![ingress, rmp_serde::to_vec_named(scan)?],
    )?;
    Ok(())
}

#[cfg(test)]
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

/// The writer of an event, and the depth at which it was first found.
#[derive(Serialize, Deserialize)]
pub(super) struct IssueWriter {
    actor: PrincipalId,
    session: Option<super::SpaceId>,
    proof: Option<commonfabric_core_store::space::Provenance>,
    #[serde(default)]
    pub depth: u32,
    /// Whether the event runs as the creator of its instance, whoever caused it.
    #[serde(default)]
    creator: bool,
    /// The call, if no later act can send its event.
    #[serde(default)]
    pub call: Option<HeldCall>,
    /// Whether a later change of the same space has replaced the one that caused
    /// the event, which then can only be refused (VIEW-95).
    #[serde(default)]
    pub replaced: bool,
}

/// A call whose event can be refused after everybody who could evaluate the call
/// has left. The refusal records these facts, so that the call reads as an
/// error.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct HeldCall {
    pub rule: u32,
    /// The row that the call belongs to, or the instance or person if none.
    pub owner: [u8; 32],
    pub partition: u32,
    label: Vec<u8>,
}

impl HeldCall {
    pub fn new(
        rule: u32,
        owner: [u8; 32],
        partition: u32,
        label: &FactoredLabel,
    ) -> HostResult<Self> {
        Ok(Self {
            rule,
            owner,
            partition,
            label: encode_label(label)?,
        })
    }

    /// The label of the call's event.
    pub fn label(&self) -> HostResult<FactoredLabel> {
        Ok(decode_label(&self.label)?)
    }

    /// What decides which allowance the event uses (VIEW-69).
    pub fn charge(&self) -> (u32, &[u8]) {
        (self.rule, &self.label)
    }
}

impl IssueWriter {
    fn new(
        writer: &super::routing::RuleWriter,
        depth: u32,
        creator: bool,
        call: Option<HeldCall>,
    ) -> Self {
        Self {
            actor: writer.actor,
            session: writer.session,
            proof: writer.proof.clone(),
            depth,
            creator,
            call,
            replaced: false,
        }
    }

    /// The bytes that are stored. They name the fields, because a release that
    /// does not know one of them skips it then, and refuses a longer list.
    fn encode(&self) -> HostResult<Vec<u8>> {
        Ok(rmp_serde::to_vec_named(self)?)
    }

    pub fn writer(&self) -> super::routing::RuleWriter {
        super::routing::RuleWriter {
            actor: self.actor,
            session: self.session,
            proof: self.proof.clone(),
            hops: 0,
            presses: vec![],
            // Who refuses the event needs only their name.
            limits: None,
        }
    }

    #[cfg(test)]
    pub fn actor(&self) -> PrincipalId {
        self.actor
    }

    pub fn is(&self, writer: &super::routing::RuleWriter) -> bool {
        (self.actor, self.session, &self.proof) == (writer.actor, writer.session, &writer.proof)
    }
}

/// The events that `batch` caused and that have not been sent.
pub(super) fn pinned_issues(database: &Path, batch: u64) -> HostResult<Vec<Vec<u8>>> {
    Ok(reader(database)?
        .prepare("SELECT target FROM issue_sources WHERE source=?")?
        .query_map([batch], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
}

/// What holds an event until it is sent.
pub(super) enum Holder {
    /// The scan of a batch in one instance.
    Batch(u64, [u8; 32]),
    /// A change in another space.
    Cause(i64),
}

impl Holder {
    /// The events that this holds, each with the act that it waits for.
    fn issues(&self, tx: &rusqlite::Transaction<'_>) -> HostResult<Vec<(Vec<u8>, IssueWriter)>> {
        let (table, column, id) = match *self {
            Holder::Batch(batch, _) => ("issue_sources", "source", batch.try_into()?),
            Holder::Cause(cause) => ("queued_issues", "cause", cause),
        };
        let mut issues = Vec::new();
        let mut query = tx.prepare(&format!(
            "SELECT target,writer FROM {table} JOIN issue_writers USING(target)
             WHERE {column}=? ORDER BY target"
        ))?;
        let mut rows = query.query([id])?;
        while let Some(row) = rows.next()? {
            let (target, writer): (Vec<u8>, Vec<u8>) = (row.get(0)?, row.get(1)?);
            let held = match self {
                Holder::Batch(_, instance) => target.starts_with(instance),
                Holder::Cause(_) => true,
            };
            if held {
                issues.push((target, rmp_serde::from_slice(&writer)?));
            }
        }
        Ok(issues)
    }
}

/// Gives up the events that `holder` has not sent and that run as the creator of
/// the instance, so that the next evaluation can send them.
pub(super) fn release_issues(database: &Path, holder: Holder) -> HostResult<()> {
    let mut db = space_writer(database)?;
    let tx = db.transaction()?;
    for (target, pin) in holder.issues(&tx)? {
        if pin.creator {
            for table in ["issue_sources", "queued_issues", "issue_writers"] {
                tx.execute(&format!("DELETE FROM {table} WHERE target=?"), [&target])?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

/// Leaves the events that `batch` caused in `instance` and that run as a person,
/// if they have no call to refuse. A read or the next act of that person can send
/// one of the user scope. A run of an agent that an older server stored without
/// its call stays pending.
pub(super) fn leave_issues(database: &Path, batch: u64, instance: [u8; 32]) -> HostResult<()> {
    let mut db = space_writer(database)?;
    let tx = db.transaction()?;
    for (target, pin) in Holder::Batch(batch, instance).issues(&tx)? {
        if !pin.creator && pin.call.is_none() {
            tx.execute("DELETE FROM issue_sources WHERE target=?", [&target])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Leaves what `earlier` still holds to `later`, a change of the same space that
/// has replaced it.
pub(super) fn replace_issues(database: &Path, earlier: i64, later: i64) -> HostResult<()> {
    let mut db = space_writer(database)?;
    let tx = db.transaction()?;
    for (target, mut pin) in Holder::Cause(earlier).issues(&tx)? {
        if std::mem::replace(&mut pin.replaced, true) {
            continue;
        }
        tx.execute(
            "UPDATE issue_writers SET writer=? WHERE target=?",
            params![pin.encode()?, target],
        )?;
    }
    tx.execute(
        "UPDATE queued_issues SET cause=? WHERE cause=?",
        [later, earlier],
    )?;
    tx.commit()?;
    Ok(())
}

/// The events that `cause` holds for the changes that it has replaced. None of
/// them runs as the creator of its instance: those are given up before a change
/// is replaced.
pub(super) fn replaced_issues(database: &Path, cause: i64) -> HostResult<Vec<EventTarget>> {
    let mut db = reader(database)?;
    let mut issues = Holder::Cause(cause).issues(&db.transaction()?)?;
    issues.retain(|(_, pin)| pin.replaced);
    let targets = issues.iter().map(|(target, _)| target);
    let targets = targets.map(|target| EventTarget::decode(ValueRef::Blob(target)));
    Ok(targets.collect::<Result<_, _>>()?)
}

/// Whose act each of the events `targets` waits for.
pub(super) fn issue_pins(
    database: &Path,
    targets: &[EventTarget],
) -> HostResult<Vec<Option<IssueWriter>>> {
    let db = reader(database)?;
    targets.iter().map(|t| pin(&db, &t.encode())).collect()
}

fn pin(db: &Connection, key: &[u8]) -> HostResult<Option<IssueWriter>> {
    let mut query = db.prepare_cached("SELECT writer FROM issue_writers WHERE target=?")?;
    let pin: Option<Vec<u8>> = query.query_row([key], |r| r.get(0)).optional()?;
    Ok(pin.map(|pin| rmp_serde::from_slice(&pin)).transpose()?)
}

/// Those of the events `held` that no later act can send.
pub(super) fn held_calls(
    database: &Path,
    held: &BTreeSet<Vec<u8>>,
) -> HostResult<Vec<EventTarget>> {
    let db = reader(database)?;
    let mut calls = Vec::new();
    for key in held {
        if pin(&db, key)?.is_some_and(|pin| pin.call.is_some()) {
            calls.push(EventTarget::decode(ValueRef::Blob(key))?);
        }
    }
    Ok(calls)
}

/// Gives up the pin of an event that its writer does not send any more. A server
/// that ran the events of a creator as the person who caused them stored such
/// pins: only the scan of that person's act could send the event, and that scan
/// can have ended. A scan also leaves an event that a read of the person can send,
/// and so does a read whose session ends before the event is sent. The next act
/// or read of the same person then sends the event with the authority of its own
/// session. `reads` tells whether an open session waits to send what its read
/// left. Returns the depth of the event, whose pin the caller then replaces.
fn release_pin(
    tx: &rusqlite::Transaction<'_>,
    key: &[u8],
    (writer, creator): (&super::routing::RuleWriter, bool),
    reads: &impl Fn(&super::routing::RuleWriter) -> bool,
) -> HostResult<Option<u32>> {
    let Some(pin) = pin(tx, key)?.filter(|pin| !pin.creator) else {
        return Ok(None);
    };
    if !creator {
        if pin.actor != writer.actor {
            return Ok(None);
        }
        if pin.call.is_none() {
            // An older server did not take the event from a scan that had ended.
            let scans = super::application::ISSUE_SCANS.map(|scan| scan.to_le_bytes());
            tx.prepare_cached(
                "DELETE FROM issue_sources WHERE target=?1 AND NOT EXISTS(
                   SELECT 1 FROM events e WHERE e.batch=source AND e.outcome IS NULL
                   AND substr(e.target,1,32)=substr(?1,1,32)
                   AND substr(e.target,33,4) IN (?2,?3))",
            )?
            .execute(params![key, scans[0], scans[1]])?;
        }
        let mut waits = tx.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM issue_sources WHERE target=?1)
             OR EXISTS(SELECT 1 FROM queued_issues WHERE target=?1)",
        )?;
        // An event that this writer left is then stored as one of the new act.
        let stays = match pin.is(writer) {
            true => pin.call.is_some(),
            false => reads(&pin.writer()),
        };
        if stays || waits.query_row([key], |r| r.get::<_, bool>(0))? {
            return Ok(None);
        }
    } else {
        for table in ["issue_sources", "queued_issues"] {
            tx.execute(&format!("DELETE FROM {table} WHERE target=?"), [key])?;
        }
    }
    Ok(Some(pin.depth))
}

/// Pin a marker before checking the interval budget. Later scans may
/// observe the same key but cannot substitute their own authority, except where
/// `release_pin` says that nobody sends the event.
pub(super) fn issue_writers(
    database: &Path,
    batch: Option<u64>,
    cause: Option<i64>,
    (writer, depth, creator): (&super::routing::RuleWriter, u32, bool),
    targets: impl IntoIterator<Item = (EventTarget, Option<HeldCall>)>,
    reads: impl Fn(&super::routing::RuleWriter) -> bool,
) -> HostResult<Vec<(IssueWriter, bool)>> {
    let mut connection = space_writer(database)?;
    let tx = connection.transaction()?;
    // A read can leave many events, and each later read of the same session finds
    // them again. The pin of such an event is already the one of this writer.
    let mut set_pin = tx.prepare_cached(
        "INSERT INTO issue_writers VALUES(?1,?2) ON CONFLICT(target)
         DO UPDATE SET writer=excluded.writer WHERE ?3 AND writer<>excluded.writer",
    )?;
    let mut hold_batch = tx.prepare_cached("INSERT OR IGNORE INTO issue_sources VALUES(?,?)")?;
    let mut hold_cause = tx.prepare_cached("INSERT INTO queued_issues VALUES(?,?,?,?,?)")?;
    // Even the same principal can have several cuts in flight. A
    // response scan cannot take ownership of an earlier rule cause.
    let mut get_pin = tx.prepare_cached(
        "SELECT writer,
            NOT EXISTS(SELECT 1 FROM issue_sources WHERE target=?1 AND source IS NOT ?2)
            AND NOT EXISTS(SELECT 1 FROM queued_issues WHERE target=?1 AND cause IS NOT ?3)
         FROM issue_writers WHERE target=?1",
    )?;
    let mut writers = Vec::new();
    for (target, call) in targets {
        let key = target.encode();
        let released = release_pin(&tx, &key, (writer, creator), &reads)?;
        let free = released.is_some();
        let pin = IssueWriter::new(writer, released.unwrap_or(depth), creator, call);
        if set_pin.execute(params![key, pin.encode()?, free])? == 1 || free {
            if let Some(batch) = batch {
                hold_batch.execute(params![key, batch])?;
            }
            if let Some(id) = cause {
                let row = params![key, id, target.instance, target.handler, target.owning_row];
                hold_cause.execute(row)?;
            }
        }
        let (stored, owns): (Vec<u8>, bool) =
            get_pin.query_row(params![key, batch, cause], |r| Ok((r.get(0)?, r.get(1)?)))?;
        writers.push((rmp_serde::from_slice(&stored)?, owns));
    }
    drop((set_pin, hold_batch, hold_cause, get_pin));
    tx.commit()?;
    Ok(writers)
}

/// Gives up the pin of an event that waits for a space. If a later change takes
/// the place of this cause meanwhile, the evaluation for that change can send
/// the event.
pub(super) fn unpin_issue(database: &Path, cause: i64, target: EventTarget) -> HostResult<()> {
    let mut db = space_writer(database)?;
    let tx = db.transaction()?;
    let key = target.encode();
    if tx.execute(
        "DELETE FROM queued_issues WHERE target=? AND cause=?",
        params![key, cause],
    )? == 1
    {
        tx.execute("DELETE FROM issue_writers WHERE target=?", [key])?;
    }
    tx.commit()?;
    Ok(())
}

/// As the commit does for the scans that it asks for. Some answers are committed
/// where no batch can record more. The record is then written before the commit.
pub(super) fn record_scan_limits(
    database: &Path,
    scans: &[(u64, Arc<SessionLimits>)],
) -> HostResult<()> {
    let mut db = space_writer(database)?;
    let tx = db.transaction()?;
    // An earlier commit with such a record can have failed.
    tx.execute(
        "DELETE FROM scan_limits WHERE NOT EXISTS(
           SELECT 1 FROM events e WHERE e.ingress=scan_limits.ingress)",
        [],
    )?;
    for (ingress, limits) in scans {
        let row = params![ingress, limits.name, limits.bytes];
        tx.execute("INSERT OR REPLACE INTO scan_limits VALUES(?,?,?)", row)?;
    }
    tx.commit()?;
    Ok(())
}

/// Records that a chain that `person` began waits for the answers to `requests`.
/// `person` can be the name of `limits`, those of the session that began it. The
/// limits are stored with the record.
/// A request is named by its stored response, or by the random seed of the event
/// that made it. The record is written before the commit that makes a request, so
/// the answer always finds it. If that commit fails, the record has no request.
pub(super) fn record_causes(
    store: &binding::Store,
    requests: &BTreeSet<[u8; 32]>,
    (person, limits): (PrincipalId, Option<&SessionLimits>),
) -> HostResult<()> {
    let mut new = Vec::new();
    for request in requests {
        if !store.request_causes(request)?.contains(&person) {
            new.push(request);
        }
    }
    write_causes(store, &new, Some((person, limits)), false)
}

/// As `record_causes`, for `requests` that have no stored response and so have
/// not been made. What earlier attempts recorded under the same names is removed,
/// because their commits failed. A person whose chain still wants the answer
/// evaluates it again and is then recorded. `person` is None where only a view
/// reads the request.
pub(super) fn replace_causes(
    store: &binding::Store,
    requests: &BTreeSet<[u8; 32]>,
    person: Option<(PrincipalId, Option<&SessionLimits>)>,
) -> HostResult<()> {
    let mut stale = Vec::new();
    for request in requests {
        if store.request_causes(request)? != person.map(|(person, _)| person).as_slice() {
            stale.push(request);
        }
    }
    write_causes(store, &stale, person, true)
}

/// Forgets who waited for the answer that `event` has brought: those who waited
/// for the row `row`, and those of the `acts` that can have made the request in
/// `batch`, once the batch waits for no other answer. Limits that nothing names go
/// too.
pub(super) fn forget_causes(
    store: &binding::Store,
    (row, acts): (Option<[u8; 32]>, &[[u8; 32]]),
    batch: u64,
) -> HostResult<()> {
    let mut db = space_writer(store.path())?;
    let tx = db.transaction()?;
    let waits = "SELECT EXISTS(
           SELECT 1 FROM outbox WHERE binding IS NOT NULL AND state IN (0,1,2) AND batch=?1)
         OR EXISTS(
           SELECT 1 FROM outbox o JOIN outbox_responses r ON r.request_id=o.idempotency_key
           JOIN events e USING(ingress)
           WHERE o.binding IS NOT NULL AND o.state IN (3,4,5,6) AND o.batch=?1
           AND e.outcome IS NULL)";
    let waiting = acts.is_empty() || tx.query_row(waits, [batch], |r| r.get::<_, bool>(0))?;
    let acts = if waiting { &[] } else { acts };
    delete_causes(&tx, row.into_iter().chain(acts.iter().copied()))?;
    tx.commit()?;
    Ok(())
}

/// As [`forget_causes`], when a space opens. A commit that failed, or a server that
/// stopped after an answer, leaves records that no request needs.
pub(crate) fn forget_unused_causes(outbox: &Outbox) -> HostResult<()> {
    use commonfabric_core_store::{events::pending_internal, log::read_batch};
    let store = outbox.store();
    let mut requests = store.awaited_requests()?;
    if requests.is_empty() {
        return Ok(());
    }
    let mut waiting = outbox.ready()?;
    let mut reader = store.reader()?;
    for entry in reader.read(pending_internal)? {
        let answer = outbox.response_for_ingress(entry.event.ingress())?;
        waiting.extend(answer.map(|answer| answer.request_id));
    }
    let mut batches = BTreeSet::new();
    for id in waiting {
        let Some(request) = outbox.request(id)? else {
            continue;
        };
        if let Some(row) = &request.binding.owning_row {
            requests.remove(row);
        }
        if !batches.insert(request.batch) {
            continue;
        }
        let batch = reader.read(|s| {
            let generation = s.image_positions()?.generation;
            read_batch(s, generation, request.batch)
        })?;
        for act in batch.into_iter().flat_map(|batch| batch.events) {
            requests.remove(&act.random_seed);
        }
    }
    if requests.is_empty() {
        return Ok(());
    }
    let mut db = space_writer(store.path())?;
    let tx = db.transaction()?;
    delete_causes(&tx, requests)?;
    tx.commit()?;
    Ok(())
}

fn delete_causes(
    tx: &rusqlite::Transaction<'_>,
    requests: impl IntoIterator<Item = [u8; 32]>,
) -> HostResult<()> {
    let mut delete = tx.prepare("DELETE FROM request_causes WHERE request=? RETURNING person")?;
    let mut limits = tx.prepare(
        "DELETE FROM cause_limits WHERE name=?1
         AND NOT EXISTS(SELECT 1 FROM request_causes WHERE person=?1)",
    )?;
    for request in requests {
        let people = delete
            .query_map([request], |r| r.get(0))?
            .collect::<Result<Vec<[u8; 32]>, _>>()?;
        for name in people {
            limits.execute([name])?;
        }
    }
    Ok(())
}

fn write_causes(
    store: &binding::Store,
    requests: &[&[u8; 32]],
    person: Option<(PrincipalId, Option<&SessionLimits>)>,
    replace: bool,
) -> HostResult<()> {
    if requests.is_empty() {
        return Ok(());
    }
    let mut connection = space_writer(store.path())?;
    let tx = connection.transaction()?;
    if replace {
        delete_causes(&tx, requests.iter().map(|request| **request))?;
    }
    if let Some((_, Some(limits))) = person {
        tx.execute(
            "INSERT OR IGNORE INTO cause_limits VALUES(?,?)",
            params![limits.name, limits.bytes],
        )?;
    }
    for request in requests {
        if let Some((person, _)) = person {
            tx.execute(
                "INSERT OR IGNORE INTO request_causes VALUES(?,?)",
                params![request, person.0],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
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

/// Writes the attempt, or its end in place of its reservation, which the
/// record of the end repeats. Returns the kind of each row that is new.
fn capture_attempt(
    path: &Path,
    attempt: &Attempt,
    origins: &[Origin],
) -> HostResult<Vec<&'static str>> {
    let id = rmp_serde::to_vec_named(&attempt.reservation.idempotency_key)?;
    let record = rmp_serde::to_vec_named(attempt)?;
    let ended = attempt.egress.is_some();
    let mut added = vec![];
    let mut log = entries(path)?;
    let tx = log.transaction()?;
    for origin in origins {
        if origin.capture(&tx)? {
            added.extend([RETRY, LOOKUP]);
        }
    }
    let saved = tx
        .query_row(
            "SELECT record FROM dispatch WHERE id=? AND attempt=? ORDER BY terminal DESC LIMIT 1",
            params![id, attempt.number],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .optional()?
        .map(|bytes| rmp_serde::from_slice::<Attempt>(&bytes))
        .transpose()?;
    match saved {
        None => {
            tx.execute(
                "INSERT INTO dispatch VALUES(?,?,?,?)",
                params![id, attempt.number, ended, record],
            )?;
            added.push(ATTEMPT);
        }
        // After a restore the journal can know the end that the space lacks.
        Some(saved)
            if saved.agrees(attempt) || !ended && saved.reservation == attempt.reservation =>
        {
            tx.commit()?;
            return Ok(added);
        }
        Some(saved) if saved.reservation == attempt.reservation && saved.egress.is_none() => {
            tx.execute(
                "UPDATE dispatch SET terminal=?,record=? WHERE id=? AND attempt=?",
                params![ended, record, id, attempt.number],
            )?;
        }
        Some(_) => return Err("Conflicting outbox history".into()),
    }
    if ended {
        added.push(ENDED);
    }
    tx.commit()?;
    Ok(added)
}

/// Removes what the journal holds of a deleted space, except the statements
/// that revoke its delegations: other spaces and hosts still ask for them.
/// Adds those statements to `revocations`, also when it fails later. The space
/// and its journal both hold them, so one of the two has to be readable.
pub(super) fn clear(
    root: &Path,
    id: super::SpaceId,
    revocations: &mut Vec<Vec<u8>>,
) -> HostResult<()> {
    use super::{
        create::{Registration, read_registration},
        layout,
    };
    if !matches!(read_registration(root, id)?, Registration::Deleted) {
        return Err("Only the restore journal of a deleted space can be removed".into());
    }
    let database = layout::locate(&root.join("data"), id)?.join("space.sqlite");
    let read_space = |revocations: &mut Vec<Vec<u8>>| {
        read_revocations(
            &reader(&database)?,
            "SELECT statement FROM revocations",
            revocations,
        )
    };
    let from_space = database.try_exists()?.then(|| read_space(revocations));
    let path = layout::locate(&root.join("restore"), id)?;
    let from_journal = journaled_revocations(&path, revocations);
    let readable = matches!(from_space, Some(Ok(()))) || from_journal.is_ok();
    let results = [from_space, Some(from_journal)].into_iter().flatten();
    for error in results.filter_map(Result::err) {
        if !readable {
            return Err(error);
        }
        crate::auth::log_error("Cannot read a file of a deleted space", error);
    }
    if path.try_exists()? || !revocations.is_empty() {
        let state = Restore {
            revocations: revocations.clone(),
            ..Default::default()
        };
        save(&path, &state)?;
    }
    remove_entries(&path)
}

/// The statements that revoke delegations in `id`'s files under `root`. The
/// space can be one sync ahead of its journal, so this reads both, and it
/// repairs neither: the caller need not hold the space's turn.
pub(super) fn recorded_revocations(root: &Path, id: super::SpaceId) -> HostResult<Vec<Vec<u8>>> {
    use super::layout::locate;
    let mut revocations = vec![];
    let database = locate(&root.join("data"), id)?.join("space.sqlite");
    if database.try_exists()? {
        let statements = "SELECT statement FROM revocations";
        read_revocations(&reader(&database)?, statements, &mut revocations)?;
    }
    journaled_revocations(&locate(&root.join("restore"), id)?, &mut revocations)?;
    Ok(revocations)
}

fn journaled_revocations(path: &Path, revocations: &mut Vec<Vec<u8>>) -> HostResult<()> {
    if path.try_exists()? {
        add_new(revocations, checkpoint_state(path)?.revocations);
    }
    if path.with_extension("entries").try_exists()? {
        merge_revocations(&entries(path)?, revocations)?;
    }
    Ok(())
}

pub(super) fn remove_entries(path: &Path) -> HostResult<()> {
    let mut removed = false;
    // SQLite applies a journal that it finds beside a database, so the
    // database goes first.
    for name in ["entries", "entries-journal", "entries-wal", "entries-shm"] {
        match fs::remove_file(path.with_extension(name)) {
            Ok(()) => removed = true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    if removed {
        fs::File::open(path.parent().unwrap())?.sync_all()?;
    }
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

/// Keeps the key that verified a space's genesis beside its restore
/// record, where one is held and has no key yet.
pub(super) fn remember_genesis(
    root: &Path,
    space: super::SpaceId,
    public: &commonfabric_core_identity::PublicKey,
) -> HostResult<()> {
    let path = super::layout::locate(&root.join("restore"), space)?.with_extension("pub");
    if path.with_extension("").is_file() && !path.try_exists()? {
        replace(&path, public)?;
    }
    Ok(())
}

impl super::Directory {
    pub(crate) fn public_key(&self, id: super::SpaceId) -> HostResult<Option<Vec<u8>>> {
        let Ok(_permit) = self.shared.admit_local(id) else {
            return Ok(None);
        };
        public_key(&self.shared.space_root(id), id)
    }

    /// A refused predecessor also satisfies CLIENT-116 ordering. The query
    /// is scoped to this acting principal and this exact invocation site.
    pub(crate) async fn predecessor_settled(
        &self,
        pool: &crate::http::LookupPool,
        actor: commonfabric_core_exec::space_instance::PrincipalId,
        event: &crate::protocol::EventMessage,
        prior: &[u8],
    ) -> HostResult<bool> {
        let space = event.space.as_slice().try_into()?;
        let target = commonfabric_core_store::events::EventTarget {
            instance: event.instance.as_slice().try_into()?,
            handler: event.handler,
            owning_row: event
                .owning_row
                .as_deref()
                .map(TryInto::try_into)
                .transpose()?,
        };
        // The lookup reads the space's files, even parked, so it holds the
        // gate's permit as a write would: a space the gate refuses is not
        // read, and one being evicted is not drained until it is done.
        let permit = self.shared.admit_local(space)?;
        // Both the live lane and the parked fallback can block. In
        // particular, WAL maintenance pauses admission to new snapshots.
        let shared = self.shared.clone();
        let prior = prior.to_vec();
        pool.lookup(move || -> HostResult<bool> {
            let _permit = permit;
            if let Some(readers) = shared.readers(space)
                && let Some(lane) = readers.lock().unwrap().as_mut()
            {
                return Ok(lane
                    .reader
                    .read(|s| s.predecessor_settled(actor, target, &prior))?);
            }
            if shared.fenced(space) {
                return Ok(false);
            }
            let file = super::layout::locate(&shared.space_root(space).join("data"), space)?
                .join("space.sqlite");
            if !file.try_exists()? {
                return Ok(false);
            }
            Ok(reader(&file)?.query_row(
                "SELECT EXISTS(SELECT 1 FROM events WHERE principal=? AND target=?
                 AND retry_key=? AND outcome IS NOT NULL)",
                params![actor.0, target.encode(), prior],
                |r| r.get(0),
            )?)
        })
        .await?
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
            create::{Registration, WriterLock, read_registration},
            layout,
        };
        let file = fs::File::options()
            .write(true)
            .open(root.join("writer.lock"))?;
        let _lock = WriterLock::acquire(file)?;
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
                && state.rows.values().all(|&n| n == 0)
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
            // The active space can hold the only record of what was sent, also
            // when the journal agrees with its count: both files can be old.
            record_all(&path, current, state.swept)?;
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
            state.rows.clear();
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
        }
        if state.journal_gap_gen > 0 {
            log.execute(
                "INSERT OR IGNORE INTO gaps VALUES(?)",
                [state.journal_gap_gen],
            )?;
        }
        save(&path, &state)?;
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
    fn a_new_journal_gives_space_back_and_opening_it_again_writes_nothing() -> HostResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("space");
        drop(entries(&path)?);
        let file = path.with_extension("entries");
        let made = std::fs::read(&file)?;
        let log = entries(&path)?;
        let full: u32 = log.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
        assert_eq!(full, 1);
        assert_eq!(std::fs::read(&file)?, made);
        Ok(())
    }

    /// Each start asks the catalog, which the first start fills from the
    /// journal of the deleted space and the last one builds again.
    #[test]
    fn a_deleted_space_still_revokes_its_delegations_after_a_restart() -> HostResult<()> {
        use crate::{
            directory::{CreationPolicy, Directory, layout::sharded_path},
            lifecycle::{
                Deployment,
                chain::{Policy, Revocations},
            },
        };
        use commonfabric_core_identity::{
            DelegationId, MlDsa65Did, Revocation, SigningKey, Target,
        };
        struct Nothing;
        impl Revocations for Nothing {
            fn revoked(&self, _: &MlDsa65Did, _: DelegationId, _: &MlDsa65Did) -> Option<bool> {
                Some(false)
            }
            fn record(&self, _: &MlDsa65Did, _: &Target) -> HostResult<()> {
                Ok(())
            }
        }
        let [space, delegate, server] = [1, 2, 3].map(|n| SigningKey::from_seed(&[n; 32]));
        let sessions = Deployment::new(server, Default::default())?.sessions;
        let id = space.did().digest();
        let link = [4; 16];
        let proof = Revocation::sign(&space, space.did().clone(), Target::Id(link))?;
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let [record, data, journal] =
            ["records", "data", "restore"].map(|tree| sharded_path(&root.join(tree), id));
        for path in [&record, &data, &journal] {
            fs::create_dir_all(path.parent().unwrap())?;
        }
        fs::create_dir(&data)?;
        fs::write(&record, br#""Deleted""#)?;
        save(&journal, &Restore::default())?;
        entries(&journal)?.execute(
            "INSERT INTO statements VALUES('revocations',?,?,?)",
            params![id, link, proof.encode()?],
        )?;
        for start in 0..3 {
            if start == 2 {
                fs::remove_file(root.join("catalog.sqlite"))?;
            }
            let directory = Directory::open(root, CreationPolicy::default())?;
            assert!(!data.exists() && !journal.with_extension("entries").exists());
            let mut policy = Policy {
                represents_ms: 0,
                acts_for_ms: 0,
                reads_for_ms: 0,
                revocations: std::sync::Arc::new(Nothing),
            };
            directory.install_revocations(&mut policy, &sessions)?;
            let revoked = |link| {
                policy
                    .revocations
                    .revoked(space.did(), link, delegate.did())
            };
            assert_eq!(revoked(link), Some(true), "start {start}");
            assert_eq!(revoked([5; 16]), Some(false), "start {start}");
        }
        Ok(())
    }

    /// A request that was not made leaves its record behind. The next attempt to
    /// make one with the same content starts it anew.
    #[test]
    fn a_new_request_replaces_who_waited_for_one_that_was_not_made() -> HostResult<()> {
        let temp = tempfile::tempdir()?;
        let mut store = binding::Store::open(temp.path().join("space.sqlite"))?;
        store.install_origins()?;
        let [first, second, third] = [3, 1, 2].map(|n| PrincipalId([n; 32]));
        let request = [7; 32];
        let requests = BTreeSet::from([request]);
        replace_causes(&store, &requests, Some((first, None)))?;
        replace_causes(&store, &requests, Some((second, None)))?;
        record_causes(&store, &requests, (third, None))?;
        record_causes(&store, &requests, (second, None))?;
        assert_eq!(store.request_causes(&request)?, [second, third]);
        replace_causes(&store, &requests, None)?;
        assert!(store.request_causes(&request)?.is_empty());
        Ok(())
    }

    /// A host checks no delegation of a home before it has read the home's
    /// files, and it reads them once: at its start, if the catalog marks the
    /// home open, and otherwise at the first check that can read them.
    #[test]
    fn a_host_reads_the_revocations_of_a_home_once_after_its_start() -> HostResult<()> {
        use crate::{
            directory::{CreationPolicy, Directory, layout::sharded_path},
            lifecycle::Deployment,
        };
        use commonfabric_core_abi::space::{CreateResult, Genesis};
        use commonfabric_core_identity::{Revocation, SigningKey, Target};
        let [home, delegate] = [1, 2].map(|n| SigningKey::from_seed(&[n; 32]));
        let id = home.did().digest();
        let owner = commonfabric_core_store::events::PrincipalId(id);
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let open = || {
            let policy = CreationPolicy {
                creators: [(home.did().to_string(), 1)].into(),
                ..Default::default()
            };
            Directory::open(root, policy)
        };
        let mut genesis = Genesis {
            space_id: id,
            first_owner: id,
            root: None,
            created_at_ms: 7,
            space_key: vec![],
            signature: vec![],
        };
        genesis.sign(&home)?;
        let directory = open()?;
        let created = directory.create(owner, &genesis)?;
        assert!(matches!(created, CreateResult::Created { .. }));
        drop(directory);

        let journal = sharded_path(&root.join("restore"), id);
        for (link, marked) in [([4; 16], false), ([5; 16], true)] {
            let catalog = Connection::open(root.join("catalog.sqlite"))?;
            catalog.execute("DELETE FROM active", [])?;
            if marked {
                catalog.execute("INSERT INTO active VALUES(?1,?1,0)", [id])?;
            }
            drop(catalog);
            let proof = Revocation::sign(&home, home.did().clone(), Target::Id(link))?;
            entries(&journal)?.execute(
                "INSERT INTO statements VALUES('revocations',?,?,?)",
                params![id, link, proof.encode()?],
            )?;
            let directory = open()?;
            let server = SigningKey::from_seed(&[3; 32]);
            let mut deployment = Deployment::new(server, Default::default())?;
            let mut policy = deployment.config.delegations.take().unwrap();
            directory.install_revocations(&mut policy, &deployment.sessions)?;
            let revoked = |link| policy.revocations.revoked(home.did(), link, delegate.did());
            let before = AUXILIARY_IO.get();
            if !marked {
                let saved = fs::read(&journal)?;
                fs::write(&journal, b"{")?;
                assert_eq!(revoked(link), None);
                assert_eq!(revoked([6; 16]), None);
                assert!(policy.revocations.has_home(home.did()));
                assert!(!policy.revocations.has_home(delegate.did()));
                fs::write(&journal, saved)?;
                assert_eq!(revoked([6; 16]), Some(false));
                assert!(AUXILIARY_IO.get() > before);
            }
            let read = AUXILIARY_IO.get();
            assert_eq!(revoked(link), Some(true), "marked: {marked}");
            assert_eq!(revoked([6; 16]), Some(false), "marked: {marked}");
            assert_eq!(AUXILIARY_IO.get(), read, "marked: {marked}");
        }
        Ok(())
    }

    #[test]
    fn a_deferred_scan_without_a_record_of_failures_can_be_read() -> HostResult<()> {
        let actor = commonfabric_core_store::events::PrincipalId([1; 32]);
        let writer = super::super::routing::RuleWriter::new(actor, None);
        let targets = BTreeSet::from([vec![2u8]]);
        let bytes = rmp_serde::to_vec(&(&writer, 3u64, &targets))?;
        let scan: DeferredScan = rmp_serde::from_slice(&bytes)?;
        assert_eq!((scan.deadline, scan.targets), (3, targets));
        assert!(scan.failed.is_empty());
        assert!(scan.follow.is_none());
        Ok(())
    }

    /// A server of an earlier release can start again with the files of this one,
    /// and reads the writer of an event when it sends the event.
    #[test]
    fn an_older_server_reads_the_writer_of_a_held_call() -> HostResult<()> {
        use commonfabric_core_store::{events::PrincipalId, space::Provenance};
        #[derive(Serialize, Deserialize)]
        struct Older {
            actor: PrincipalId,
            session: Option<super::super::SpaceId>,
            proof: Option<Provenance>,
            #[serde(default)]
            depth: u32,
            #[serde(default)]
            creator: bool,
        }
        let mut writer = super::super::routing::RuleWriter::new(PrincipalId([1; 32]), None);
        writer.session = Some([2; 32]);
        writer.proof = Some(Provenance {
            delegate: PrincipalId([3; 32]),
            delegation_ids: vec![[4; 16]],
        });
        let call = HeldCall {
            rule: 5,
            owner: [6; 32],
            partition: 7,
            label: vec![8],
        };
        let mut pin = IssueWriter::new(&writer, 9, true, Some(call));
        pin.replaced = true;

        let older: Older = rmp_serde::from_slice(&pin.encode()?)?;
        assert!(older.actor == writer.actor && older.session == writer.session);
        assert!(older.proof == writer.proof);
        assert_eq!((older.depth, older.creator), (9, true));

        let newer: IssueWriter = rmp_serde::from_slice(&rmp_serde::to_vec(&older)?)?;
        assert!(newer.is(&writer) && newer.call.is_none() && !newer.replaced);
        Ok(())
    }

    /// The scan can have ended to which a server pinned an event of the creator,
    /// also where the creator caused it.
    #[test]
    fn an_event_of_the_creator_leaves_the_scan_of_an_older_server() -> HostResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("space.sqlite");
        let mut store = binding::Store::open(&path)?;
        store.install_origins()?;
        let creator = commonfabric_core_store::events::PrincipalId([1; 32]);
        let writer = super::super::routing::RuleWriter::new(creator, None);
        let target = EventTarget {
            instance: [3; 32],
            handler: 4,
            owning_row: Some([5; 32]),
        };
        for (batch, depth, creator) in [(10, 3, false), (20, 6, true)] {
            let pin = (&writer, depth, creator);
            let pins = issue_writers(&path, Some(batch), None, pin, [(target, None)], |_| false)?;
            assert!(pins[0].1, "{batch}");
            assert_eq!(pins[0].0.depth, 3);
        }
        Ok(())
    }

    #[test]
    fn deferred_markers_inherit_only_their_first_scan_across_writers() -> HostResult<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("space.sqlite");
        let mut store = binding::Store::open(&path)?;
        store.install_origins()?;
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
        // Its writer then takes one of them from the scan that has ended.
        for (batch, by, markers, first) in [
            (10, 10, vec![5], (10, 10, true)),
            (20, 20, vec![5, 6, 7], (10, 10, false)),
            (30, 20, vec![6], (20, 20, true)),
        ] {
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
                commonfabric_core_store::events::PrincipalId([by; 32]),
                None,
            );
            let writers = issue_writers(
                &path,
                Some(batch),
                None,
                (&writer, batch as u32, false),
                markers.into_iter().map(|marker| (target(marker), None)),
                |_| false,
            )?;
            let (pin, owns) = &writers[0];
            assert_eq!((pin.actor.0[0], pin.depth, *owns), first);
            assert!(
                writers
                    .iter()
                    .skip(1)
                    .all(|(w, owns)| *owns && w.is(&writer) && w.depth == 20)
            );
            db.execute(
                "UPDATE events SET outcome=? WHERE ingress=?",
                params![b"delivered", batch + 1],
            )?;
            db.execute("DELETE FROM events WHERE batch=?", [batch])?;
        }
        drop(db);
        store.install_origins()?;
        let db = space_writer(&path)?;
        for (marker, writer, expected) in [(6, actor, 30), (7, [2; 32], 20), (5, actor, 10)] {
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
fn a_membership_change_without_a_pattern_covers_its_checkpoint() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let log = entries(&dir.path().join("log"))?;
    // Positional history has eight fields for a change with no sending plan.
    let mut change = (
        1u64,
        [0u8; 16],
        None::<u8>,
        "Everyone",
        None::<u8>,
        Some("Reader"),
        "Projection",
        None::<u8>,
    );
    let bytes = rmp_serde::to_vec(&([0u8; 32], 1u64, Some(change), None::<u8>))?;
    let state = Restore {
        authority: vec![rmp_serde::from_slice(&bytes)?],
        ..Default::default()
    };
    log.execute("INSERT INTO history VALUES(1,?)", [bytes])?;
    assert!(covers(&log, &state)?);
    change.5 = Some("Writer");
    let wrong = rmp_serde::to_vec(&([0u8; 32], 1u64, Some(change), None::<u8>))?;
    log.execute("UPDATE history SET record=?", [wrong])?;
    assert!(!covers(&log, &state)?);
    Ok(())
}

/// A checkpoint of an earlier version lists what the entries must hold.
#[test]
fn an_older_checkpoint_requires_each_row_that_it_lists() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("checkpoint");
    let lists = serde_json::json!({
        "attempts": [
            {"number": 1, "reservation": {}, "egress": null},
            {"number": 2, "reservation": {}, "egress": {"response": "Ok"}},
        ],
        "consumed_nonces": [[1, 2]],
        "retry_ingresses": [7],
    });
    fs::write(&path, serde_json::to_vec(&lists)?)?;
    let log = entries(&path)?;
    let rows = [
        "INSERT INTO dispatch VALUES(x'01',1,0,x'')",
        "INSERT INTO dispatch VALUES(x'01',2,1,x'')",
        "INSERT INTO consumed(nonce,consumed) VALUES(x'0102',1)",
        "INSERT INTO retries VALUES(7,x'01',x'02',x'03',1,x'')",
        "INSERT INTO lookup_keys VALUES(x'01',x'02',x'03',7)",
    ];
    for row in rows {
        assert!(!covers(&log, &checkpoint_state(&path)?)?, "before {row}");
        log.execute(row, [])?;
    }
    let state = checkpoint_state(&path)?;
    assert!(covers(&log, &state)?);
    // The next write of the checkpoint keeps the counts and drops the lists.
    save(&path, &state)?;
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    assert!(
        lists
            .as_object()
            .unwrap()
            .keys()
            .all(|k| saved.get(k).is_none())
    );
    assert_eq!(checkpoint_state(&path)?.rows, state.rows);
    Ok(())
}

/// A stop between the entries and the checkpoint leaves a count too low. An
/// older `entries` file leaves it too high.
#[test]
fn a_row_without_a_count_is_counted_and_a_count_without_its_row_is_a_loss() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let log = entries(&dir.path().join("log"))?;
    let mut state = Restore::default();
    log.execute("INSERT INTO dispatch VALUES(x'01',1,1,x'')", [])?;
    assert!(covers(&log, &state)?);
    merge(&log, &mut state)?;
    assert_eq!((state.rows[ATTEMPT], state.rows[ENDED]), (1, 1));
    assert!(covers(&log, &state)?);
    log.execute("UPDATE dispatch SET terminal=0", [])?;
    assert!(!covers(&log, &state)?);
    log.execute("DELETE FROM dispatch", [])?;
    assert!(!covers(&log, &state)?);
    merge(&log, &mut state)?;
    assert_eq!((state.rows[ATTEMPT], state.rows[ENDED]), (1, 1));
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
    let mut turn = shared.turn(id).await.unwrap();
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
                            idempotent: true,
                            response_role: None,
                            plan: None,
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
