//! The store's writer commits waiting appends together (AGENT-46).

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::Ordering},
    thread::JoinHandle,
};

use harness_records::{Event, SessionId};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use tokio::sync::{mpsc, oneshot, watch};

use crate::{Created, Shared, StoreError, StoreOptions, Tail, files, key, kind_name};

/// The size of one frame of the write-ahead log: a page and its header.
const FRAME_BYTES: u64 = 4096 + 24;

/// One event as a row.
pub(crate) struct Row {
    position: u64,
    kind: &'static str,
    body: Vec<u8>,
}

impl Row {
    pub(crate) fn of(event: &Event) -> Result<Self, StoreError> {
        Ok(Self {
            position: event.position,
            kind: kind_name(event.body.kind()),
            // A message that releases queued prompts stays directly
            // readable by the partial index in the store schema.
            body: match &event.body {
                harness_records::EventBody::ModelMessage(message)
                    if message.raw.as_ref().is_none_or(|raw| raw.through.is_none()) =>
                {
                    crate::block::encode(crate::encode(event)?)
                }
                harness_records::EventBody::ToolCallOutcome(_) => {
                    crate::block::encode(crate::encode(event)?)
                }
                _ => crate::encode(event)?,
            },
        })
    }
}

/// A change to a session's row that an event causes, committed with the
/// event.
pub(crate) enum Mark {
    /// A turn started.
    RunStarted {
        position: u64,
        turn: String,
        run: String,
    },
    /// The run in flight reached a terminal state.
    RunEnded,
    /// The session closed.
    Closed,
    /// The session's context was replaced.
    ContextReplaced { position: u64 },
}

/// The row of a new session, with its first event.
pub(crate) struct SessionInsert {
    pub id: String,
    pub opened_at: u64,
    pub idempotency_key: Option<String>,
    pub parent: Option<String>,
    pub salt: [u8; 32],
    pub snapshot: Vec<u8>,
    pub event: Row,
    pub opened: Box<Event>,
}

/// One entry of a handle table as a row.
pub(crate) struct HandleRow {
    pub handle: String,
    pub ordinal: u64,
    pub entry: Vec<u8>,
}

/// The identifier and the number of a session that was created.
type NewTail = Option<(String, i64)>;

type Done<T> = oneshot::Sender<Result<T, StoreError>>;

/// One write, or a wait for the writes before it.
pub(crate) enum Command {
    Create {
        row: SessionInsert,
        done: Done<Created>,
    },
    Append {
        durable: watch::Sender<u64>,
        no: i64,
        rows: Vec<Row>,
        marks: Vec<Mark>,
        turn_key: Option<(String, String, String)>,
        /// The turn the events belong to, and the captures of commands it
        /// was started with, which are committed with the events
        /// (AGENT-50).
        captures: Option<(String, Vec<String>)>,
    },
    Handles {
        no: i64,
        rows: Vec<HandleRow>,
    },
    File {
        directory: PathBuf,
        name: String,
        bytes: Vec<u8>,
        done: Done<()>,
    },
    Remove {
        rows: Vec<(String, i64, Vec<u8>)>,
        done: Done<()>,
    },
    RemovedFiles {
        ids: Vec<String>,
        done: Done<()>,
    },
    Fail {
        id: String,
        done: Done<()>,
    },
    Sync {
        done: Done<()>,
    },
    /// Blocks the writer until the sender is dropped.
    #[cfg(test)]
    Hold(std::sync::mpsc::Receiver<()>),
}

/// What a commit owes once it has completed.
enum Owed {
    /// The reply to a creation, with what became of it once it is applied:
    /// the session's identifier and number where one was created.
    Created(
        Done<Created>,
        Option<Result<(Created, NewTail), StoreError>>,
    ),
    Done(Done<()>),
    /// The tails to evict before acknowledging a removal.
    Removed(Done<()>, Vec<String>),
    /// The session's events below this position are durable.
    Durable(watch::Sender<u64>, u64),
}

struct Writer {
    connection: Connection,
    shared: Arc<Shared>,
    log: PathBuf,
    sync: bool,
    checkpoint_bytes: u64,
    /// How many more events the writer writes before it stops.
    events_left: Option<u64>,
    #[cfg(any(test, feature = "faults"))]
    faults: crate::Faults,
}

pub(crate) fn spawn(
    connection: Connection,
    queue: mpsc::UnboundedReceiver<Command>,
    shared: Arc<Shared>,
    log: PathBuf,
    options: &StoreOptions,
) -> Result<JoinHandle<()>, StoreError> {
    let mut writer = Writer {
        connection,
        shared,
        log,
        sync: options.sync,
        checkpoint_bytes: u64::from(options.checkpoint_pages).saturating_mul(FRAME_BYTES),
        #[cfg(any(test, feature = "faults"))]
        events_left: options.faults.halt_after_events,
        #[cfg(not(any(test, feature = "faults")))]
        events_left: None,
        #[cfg(any(test, feature = "faults"))]
        faults: options.faults,
    };
    std::thread::Builder::new()
        .name("harness-store-writer".into())
        .spawn(move || writer.run(queue))
        .map_err(StoreError::from)
}

impl Writer {
    fn run(&mut self, mut queue: mpsc::UnboundedReceiver<Command>) {
        let mut pending = None;
        while let Some(first) = pending.take().or_else(|| queue.blocking_recv()) {
            #[cfg(test)]
            let first = match first {
                Command::Hold(gate) => {
                    while gate.recv().is_ok() {}
                    continue;
                }
                other => other,
            };
            if self.shared.halted.load(Ordering::Acquire) || self.shared.failure.get().is_some() {
                // Dropping a command drops its reply, which tells the caller
                // that waits for it that the writer has stopped.
                continue;
            }
            #[cfg(any(test, feature = "faults"))]
            std::thread::sleep(std::time::Duration::from_millis(
                self.faults.commit_delay_ms,
            ));
            // Include the opening backlog and one refill. If different
            // sessions are already sharing this commit, keep accepting
            // ready commands while applying that refill. Bound the extra
            // work so continuous arrivals cannot starve a sync.
            let alone = matches!(first, Command::Remove { .. });
            let mut remaining = if alone { 0 } else { queue.len() };
            let mut drained = alone;
            let mut session = match &first {
                Command::Append { no, .. } => Some(*no),
                _ => None,
            };
            let mut shared = false;
            let mut extra = 512usize;
            let rest = std::iter::from_fn(|| {
                if remaining == 0 && !drained {
                    remaining = queue.len();
                    drained = true;
                }
                if remaining > 0 {
                    remaining -= 1;
                } else if shared {
                    extra = extra.checked_sub(1)?;
                } else {
                    return None;
                }
                let command = queue.try_recv().ok()?;
                if matches!(command, Command::Remove { .. }) {
                    pending = Some(command);
                    return None;
                }
                if let Command::Append { no, .. } = &command {
                    shared |= *session.get_or_insert(*no) != *no;
                }
                Some(command)
            });
            let mut batch = std::iter::once(first).chain(rest);
            let mut owed = Vec::new();
            match self.commit(&mut batch, &mut owed) {
                Ok(()) => {
                    if self.events_left == Some(0) {
                        #[cfg(all(any(test, feature = "faults"), unix))]
                        if self.faults.halt_ends_process {
                            let _ = rustix::process::kill_process(
                                rustix::process::getpid(),
                                rustix::process::Signal::KILL,
                            );
                            // Nobody is told of the commit before the
                            // signal arrives.
                            loop {
                                std::thread::park();
                            }
                        }
                        self.shared.halted.store(true, Ordering::Release);
                    }
                    self.settle(owed);
                }
                Err(error) => {
                    let detail = match error {
                        StoreError::Failed(detail) => detail,
                        other => other.to_string(),
                    };
                    let _ = self.shared.failure.set(detail);
                    // Replies are in command order. A duplicate survives
                    // rollback only if the ID predates this transaction.
                    let mut inserted = HashSet::new();
                    for item in owed {
                        let Owed::Created(done, Some(result)) = item else {
                            continue;
                        };
                        match result {
                            Ok((_, Some((id, _)))) => {
                                inserted.insert(SessionId(id));
                            }
                            Err(StoreError::SessionExists(id)) if !inserted.contains(&id) => {
                                let _ = done.send(Err(StoreError::SessionExists(id)));
                            }
                            _ => {}
                        }
                    }
                }
            }
            // The commands that were not written are dropped here, after the
            // reason is stated, so a caller that waits for one reads it.
            drop(batch);
            self.checkpoint();
        }
    }

    /// Applies the commands of `batch` in one transaction and commits it. A
    /// failure rolls the transaction back, and nothing of the batch is
    /// stored. Every reply a command carries is moved into `owed` before the
    /// command is applied, so the caller of this function decides when a
    /// reply is dropped.
    fn commit(
        &mut self,
        batch: &mut impl Iterator<Item = Command>,
        owed: &mut Vec<Owed>,
    ) -> Result<(), StoreError> {
        let mut events_left = self.events_left;
        let transaction = self.connection.transaction()?;
        // The writer stops at its last event as a killed process does: what
        // follows that event is not written. A creation is one event.
        while events_left != Some(0)
            && let Some(command) = batch.next()
        {
            match command {
                Command::Create { row, done } => {
                    owed.push(Owed::Created(done, None));
                    let created = create(&transaction, &row)?;
                    if matches!(created, Ok((_, Some(_)))) {
                        events_left = events_left.map(|left| left - 1);
                    }
                    let created = created.map(|(created, no)| (created, no.map(|no| (row.id, no))));
                    if let Some(Owed::Created(_, slot)) = owed.last_mut() {
                        *slot = Some(created);
                    }
                }
                Command::Append {
                    durable,
                    no,
                    rows,
                    marks,
                    turn_key,
                    captures,
                } => {
                    if events_left.is_some_and(|left| left < rows.len() as u64) {
                        events_left = Some(0);
                        break;
                    }
                    let mut insert = transaction.prepare_cached(
                        "INSERT INTO event (key, kind, body) VALUES (?1, ?2, ?3)",
                    )?;
                    for row in &rows {
                        insert.execute(params![key(no, row.position), row.kind, row.body])?;
                    }
                    events_left = events_left.map(|left| left - rows.len() as u64);
                    let Some(last) = rows.last().map(|row| row.position) else {
                        continue;
                    };
                    for mark in &marks {
                        apply(&transaction, no, mark)?;
                    }
                    if let Some((turn_key, turn, run)) = turn_key {
                        transaction.execute(
                            "INSERT OR IGNORE INTO turn_key (session, key, turn, run)
                             VALUES (?1, ?2, ?3, ?4)",
                            params![no, turn_key, turn, run],
                        )?;
                    }
                    if let Some((turn, captures)) = captures {
                        for capture in captures {
                            transaction.execute(
                                "INSERT OR IGNORE INTO capture (id, session, turn)
                                 VALUES (?1, ?2, ?3)",
                                params![capture, no, turn],
                            )?;
                        }
                    }
                    owed.push(Owed::Durable(durable, last + 1));
                }
                Command::Handles { no, rows } => {
                    for row in rows {
                        transaction
                            .prepare_cached(
                                "INSERT INTO handle (session, handle, ordinal, entry)
                                 VALUES (?1, ?2, ?3, ?4)
                                 ON CONFLICT (session, handle) DO UPDATE SET entry = excluded.entry",
                            )?
                            .execute(params![no, row.handle, row.ordinal as i64, row.entry])?;
                    }
                }
                Command::File {
                    directory,
                    name,
                    bytes,
                    done,
                } => {
                    owed.push(Owed::Done(done));
                    files::write(&directory, &name, &bytes, self.sync)?;
                }
                Command::Remove { rows, done } => {
                    let ids = rows.iter().map(|(id, _, _)| id.clone()).collect();
                    owed.push(Owed::Removed(done, ids));
                    for (id, no, body) in rows {
                        transaction.execute(
                            "INSERT INTO removal (id, body, pending) VALUES (?1, ?2, 1)",
                            params![id, body],
                        )?;
                        transaction.execute(
                            "DELETE FROM event WHERE key >= ?1 AND key <= ?2",
                            params![key(no, 0), key(no, u32::MAX.into())],
                        )?;
                        // Capture IDs stay spent across removal (AGENT-50).
                        transaction.execute("DELETE FROM turn_key WHERE session = ?1", [no])?;
                        transaction.execute("DELETE FROM handle WHERE session = ?1", [no])?;
                        transaction.execute("DELETE FROM session WHERE no = ?1", [no])?;
                    }
                }
                Command::RemovedFiles { ids, done } => {
                    owed.push(Owed::Done(done));
                    for id in ids {
                        transaction
                            .execute("UPDATE removal SET pending = 0 WHERE id = ?1", [id])?;
                    }
                }
                Command::Fail { id, done } => {
                    owed.push(Owed::Done(done));
                    transaction.execute(
                        "UPDATE session SET status = 'failed', in_flight = 0 WHERE id = ?1",
                        [id],
                    )?;
                }
                Command::Sync { done } => owed.push(Owed::Done(done)),
                #[cfg(test)]
                Command::Hold(gate) => while gate.recv().is_ok() {},
            }
        }
        transaction.commit()?;
        self.events_left = events_left;
        self.shared.commits.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    /// Tells the callers of a committed batch, and those that follow its
    /// sessions, that it is durable.
    fn settle(&self, owed: Vec<Owed>) {
        for item in owed {
            match item {
                Owed::Created(done, created) => {
                    let Some(created) = created else { continue };
                    let _ = done.send(created.map(|(created, tail)| {
                        // A caller that read the new session's row after the
                        // commit may have set up its tail and appended to it
                        // already: that tail is kept, and this one is the tail
                        // of a session no one has appended to.
                        if let Some((id, no)) = tail {
                            self.shared
                                .tails
                                .write()
                                .unwrap_or_else(|e| e.into_inner())
                                .entry(id)
                                .or_insert_with(|| {
                                    Mutex::new(Tail {
                                        no,
                                        next: 1,
                                        handles: 0,
                                        turn: None,
                                        durable: watch::channel(1).0,
                                        closed: false,
                                        removing: false,
                                    })
                                });
                        }
                        created
                    }));
                }
                Owed::Removed(done, ids) => {
                    let mut tails = self.shared.tails.write().unwrap_or_else(|e| e.into_inner());
                    for id in ids {
                        tails.remove(&id);
                    }
                    drop(tails);
                    let _ = done.send(Ok(()));
                }
                Owed::Done(done) => {
                    let _ = done.send(Ok(()));
                }
                Owed::Durable(durable, next) => {
                    durable.send_replace(next);
                }
            }
        }
    }

    /// Moves the write-ahead log into the SQLite file once the log has
    /// passed the configured size. It runs after the callers of the commit
    /// were told, so none of them waits for it.
    fn checkpoint(&self) {
        let Ok(metadata) = std::fs::metadata(&self.log) else {
            return;
        };
        if metadata.len() < self.checkpoint_bytes {
            return;
        }
        // Reuse allocated WAL pages on restart. A reader holding the log
        // open can keep the checkpoint from completing.
        // The next commit tries again.
        let _ = self
            .connection
            .query_row("PRAGMA wal_checkpoint(RESTART)", [], |row| {
                row.get::<_, i64>(0)
            });
    }
}

/// Inserts a session and its first event, and returns the session's number.
/// Where a session with the same idempotency key exists, nothing is inserted.
/// The inner error refuses the creation and leaves the batch as it is. The
/// outer one fails the batch.
fn create(
    transaction: &Transaction<'_>,
    row: &SessionInsert,
) -> Result<Result<(Created, Option<i64>), StoreError>, StoreError> {
    if let Some(idempotency_key) = &row.idempotency_key {
        let existing = transaction
            .query_row(
                "SELECT id FROM session WHERE idempotency_key = ?1",
                [idempotency_key],
                |found| found.get::<_, String>(0),
            )
            .optional()?;
        if let Some(id) = existing {
            return Ok(Ok((Created::Existing(SessionId(id)), None)));
        }
    }
    let exists = transaction
        .query_row(
            "SELECT 1 FROM session WHERE id = ?1 UNION ALL SELECT 1 FROM removal WHERE id = ?1",
            [&row.id],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if exists {
        return Ok(Err(StoreError::SessionExists(SessionId(row.id.clone()))));
    }
    transaction.execute(
        "INSERT INTO session (id, opened, idempotency_key, parent, status, salt, snapshot)
         VALUES (?1, ?2, ?3, ?4, 'open', ?5, ?6)",
        params![
            row.id,
            row.opened_at as i64,
            row.idempotency_key,
            row.parent,
            row.salt.as_slice(),
            row.snapshot,
        ],
    )?;
    let no = transaction.last_insert_rowid();
    transaction.execute(
        "INSERT INTO event (key, kind, body) VALUES (?1, ?2, ?3)",
        params![key(no, row.event.position), row.event.kind, row.event.body],
    )?;
    Ok(Ok((Created::New(row.opened.clone()), Some(no))))
}

fn apply(transaction: &Transaction<'_>, no: i64, mark: &Mark) -> Result<(), StoreError> {
    match mark {
        Mark::RunStarted {
            position,
            turn,
            run,
        } => transaction.execute(
            "UPDATE session SET turns = turns + 1, turn = ?2, run = ?3, in_flight = 1,
                 run_from = ?4
             WHERE no = ?1",
            params![no, turn, run, *position as i64],
        )?,
        Mark::RunEnded => {
            transaction.execute("UPDATE session SET in_flight = 0 WHERE no = ?1", [no])?
        }
        Mark::Closed => transaction.execute(
            "UPDATE session SET status = 'closed', in_flight = 0 WHERE no = ?1",
            [no],
        )?,
        Mark::ContextReplaced { position } => transaction.execute(
            "UPDATE session SET context_from = ?2, context_parts_from = run_from WHERE no = ?1",
            params![no, *position as i64],
        )?,
    };
    Ok(())
}
