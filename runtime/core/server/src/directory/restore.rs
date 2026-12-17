//! SERVER-48 recovery information survives replacing the database with an
//! older backup. SQLite remains the authority during ordinary execution.
use super::create::replace;
use crate::HostResult;
use commonfabric_core_exec::outbox::RequestId;
use commonfabric_core_store::{
    binding::{self, Error},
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
    let current = outbox
        .attempt(id, number)?
        .ok_or("Missing outbox attempt")?;
    if location(outbox.store().path())?.is_some() {
        capture_attempt(outbox, &path, &current)?;
    }
    if let Some(saved) = state
        .attempts
        .iter_mut()
        .find(|r| r.reservation.idempotency_key == id && r.number == number)
    {
        if *saved == current {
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
    db.execute_batch("PRAGMA synchronous=FULL;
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

fn capture_retries(
    db: &Connection,
    log: &Connection,
    instance: Option<[u8; 32]>,
    batch: Option<u64>,
) -> HostResult<()> {
    let floor: u64 = if let Some(id) = instance {
        log.query_row(
            "SELECT coalesce(max(ingress),0) FROM retries WHERE substr(target,1,32)=?",
            [id],
            |r| r.get(0),
        )?
    } else {
        0
    };
    let mut query = db.prepare(
        "SELECT ingress,principal,target,retry_key,batch,outcome FROM events
        WHERE ingress>?3 AND retry_key IS NOT NULL AND outcome IS NOT NULL AND
        ((?1 IS NOT NULL AND substr(target,1,32)=?1) OR batch=?2)",
    )?;
    let mut rows = query.query(params![instance, batch, floor])?;
    while let Some(row) = rows.next()? {
        let target: Vec<u8> = row.get(2)?;
        if instance.is_some()
            && !(target.len() == 36
                && matches!(
                    u32::from_le_bytes(target[32..].try_into()?),
                    1..=5 | 7 | 8 | 19 | 20
                ))
        {
            continue;
        }
        let outcome: Vec<u8> = row.get(5)?;
        if !matches!(
            EventOutcome::decode(&outcome)?,
            EventOutcome::Invocation { applied: true, .. }
        ) {
            continue;
        }
        let principal: [u8; 32] = row.get(1)?;
        let event: Vec<u8> = row.get(3)?;
        let key = crate::exec_core::Retry::new(
            principal,
            commonfabric_core_ir::bundle::content_hash(&target),
            &event,
        );
        log.execute(
            "INSERT OR IGNORE INTO lookup_keys VALUES(?,?,?,?)",
            params![principal, key.target, key.event, row.get::<_, i64>(0)?],
        )?;
        log.execute(
            "INSERT INTO retries VALUES(?,?,?,?,?,?) ON CONFLICT(ingress) DO NOTHING",
            params![
                row.get::<_, i64>(0)?,
                row.get::<_, Vec<u8>>(1)?,
                target,
                row.get::<_, Vec<u8>>(3)?,
                row.get::<_, i64>(4)?,
                outcome
            ],
        )?;
    }
    Ok(())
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
    for change in authority.iter().filter(|r| r.position > prior) {
        log.execute(
            "INSERT INTO history VALUES(?,?)",
            params![change.position, rmp_serde::to_vec(change)?],
        )?;
    }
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
    capture_plane(db, log)?;
    capture_retries(db, log, Some(instance), None)
}

fn merge(log: &Connection, state: &mut Restore) -> HostResult<()> {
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

/// Mirrors the committed authority change before the directory publishes it.
pub(super) fn capture(store: &binding::Store, instance: [u8; 32]) -> HostResult<()> {
    let Some(path) = location(store.path())? else {
        return Ok(());
    };
    let db = reader(store.path())?;
    let mut log = entries(&path)?;
    let tx = log.transaction()?;
    capture_changes(&db, &tx, instance, &store.authority_records()?)?;
    tx.commit()?;
    Ok(())
}

fn capture_attempt(outbox: &Outbox, path: &Path, attempt: &Attempt) -> HostResult<()> {
    let id = attempt.reservation.idempotency_key;
    let request = outbox.request(id)?.ok_or("Missing reserved request")?;
    let db = reader(outbox.store().path())?;
    let mut log = entries(path)?;
    let tx = log.transaction()?;
    capture_retries(&db, &tx, None, Some(request.batch))?;
    tx.execute(
        "INSERT OR IGNORE INTO dispatch VALUES(?,?,?,?)",
        params![
            rmp_serde::to_vec(&id)?,
            attempt.number,
            attempt.egress.is_some(),
            rmp_serde::to_vec(attempt)?
        ],
    )?;
    tx.commit()?;
    Ok(())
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

impl super::Directory {
    /// A refused predecessor also satisfies CLIENT-116 ordering. The query
    /// is scoped to this acting principal and this exact invocation site.
    pub(crate) fn predecessor_settled(
        &self,
        actor: commonfabric_core_exec::space_instance::PrincipalId,
        event: &crate::protocol::EventMessage,
        prior: [u8; 16],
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
        let stale = counter(&source, "ingress_bound")? > state.ingress
            || counter(&source, "generation")? > generation
            || !path.try_exists()?
            || (state.ingress > 0 && !path.with_extension("entries").try_exists()?);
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
        merge(&log, &mut state)?;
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
