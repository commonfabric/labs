//! The agent harness's store: one SQLite file under the work root that holds
//! sessions, turns, the event log, and handle tables, with the files of
//! large outputs and attachments beside it (RUN-16, AGENT-45 to AGENT-48,
//! AGENT-52).
//!
//! An event is _recorded_ when [`Store::record`] has returned it, and
//! _durable_ when the sync that covers it has completed, which
//! [`Store::sync`] waits for. One writer commits waiting appends together
//! (AGENT-46) and limits how many late commands can join the transaction.
//! Each removal commits separately.
//!
//! A step's cost does not grow with the log. An event is one row, added at
//! the end of the event table whichever session it belongs to, and one entry
//! of an index from the session's number and the event's position to that
//! row. An append writes the pages of the new row and one leaf of the index.
//! No row is rewritten as a session grows: the session's own row changes
//! when a turn starts, when a run ends, and when the context is replaced,
//! and at no other event (AGENT-45).
//!
//! The crate is empty on WebAssembly, as the records crate is.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

// A build without debug assertions is a release, and no release has a defect.
#[cfg(all(feature = "faults", not(debug_assertions)))]
compile_error!("The feature `faults` is for tests, and no release has it.");

mod block;
mod files;

mod removal;
mod writer;

use std::{
    collections::HashMap,
    fmt,
    fs::{self, File},
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
};

use harness_records::{
    Digest, Event, EventBody, EventId, EventKind, EventLabels, FileRef, Handle, HandleEntry,
    IdempotencyKey, ProfileName, RunId, SessionId, SessionStatus, Snapshot, Stamp, Timestamp,
    TurnId,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use tokio::sync::{mpsc, oneshot, watch};

pub use files::{digest, digest_bytes};
use writer::{Command, HandleRow, Mark, Row, SessionInsert};

/// The name of the SQLite file under the work root.
pub const STORE_FILE: &str = "store.sqlite";

/// The name of the file under the work root whose lock one process holds
/// while it has the store open (RUN-16).
pub const LOCK_FILE: &str = "store.lock";

/// The greatest length of a session's identifier, in bytes.
pub const SESSION_ID_MAX_BYTES: usize = 128;

/// How a store is opened.
#[derive(Clone, Debug)]
pub struct StoreOptions {
    /// Whether a commit waits until its bytes are on stable media. A store
    /// opened with `false` loses durable events when the machine loses
    /// power, so it is for tests and for measurements on a file system
    /// whose sync returns at once.
    pub sync: bool,
    /// After how many pages of write-ahead log the writer moves the log into
    /// the SQLite file. The writer does it after it has told the sessions
    /// that wait for a sync, so no session waits for it.
    pub checkpoint_pages: u32,
    /// The faults a test injects.
    #[cfg(any(test, feature = "faults"))]
    pub faults: Faults,
}

/// The faults of a store that a test injects. Only a build with the feature
/// `faults` has them.
#[cfg(any(test, feature = "faults"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Faults {
    /// The number of events at which the writer stops as a killed process
    /// does. An append that would take the store past the number is not
    /// written, in whole or in part, and nothing recorded after it is. It
    /// injects the fault of a kill between two commits, for tests of
    /// resuming a run (AGENT-47).
    pub halt_after_events: Option<u64>,
    /// Whether the process kills itself where the writer stops, after the
    /// last commit and before any caller is told of it (HTEST-15).
    pub halt_ends_process: bool,
    /// How long each commit waits before it starts, in milliseconds: a
    /// slow disk. A caller that does not wait for its sync is found by it.
    pub commit_delay_ms: u64,
}

impl Default for StoreOptions {
    fn default() -> Self {
        Self {
            sync: true,
            // A busy writer can append several MiB in a burst. Amortize
            // the database sync and WAL restart over multiple bursts.
            checkpoint_pages: 3072,
            #[cfg(any(test, feature = "faults"))]
            faults: Faults::default(),
        }
    }
}

/// Why the store refused or failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// The identifier would name a path outside the work root, or is not one
    /// the store accepts (AGENT-52).
    InvalidSessionId(String),
    /// Another process holds the store under this work root (RUN-16).
    Locked(PathBuf),
    /// The store holds no session of this identifier.
    UnknownSession(SessionId),
    /// The store already holds a session of this identifier.
    SessionExists(SessionId),
    /// The session's log has no event at this position, though it has later
    /// ones (AGENT-47, AH-ART-5).
    Incomplete {
        /// The session.
        session: SessionId,
        /// The first position with no event.
        position: u64,
    },
    /// A record of the session does not parse (AGENT-47, AH-ART-5).
    Corrupt {
        /// The session.
        session: SessionId,
        /// What does not parse.
        what: String,
    },
    /// The session holds no file of this digest.
    MissingFile {
        /// The session.
        session: SessionId,
        /// The digest.
        digest: Digest,
    },
    /// The work root is not private to the user the store runs as: another
    /// user owns it, or its mode lets another user read, write, or search
    /// it (AGENT-37).
    Exposed(PathBuf),
    /// Events were presented for a turn whose run is not in flight at the
    /// end of the session's log (AGENT-11). Nothing was recorded.
    RunEnded,
    /// A turn presented captures of commands that another turn was started
    /// with (AGENT-50). Nothing was recorded.
    CaptureUsed(Vec<String>),
    /// Events were presented for a session that is closed, or after the
    /// event that closes it. Nothing was recorded.
    SessionClosed(SessionId),
    /// The writer stopped at the event count the store was opened with.
    Halted,
    /// SQLite or the file system failed, with the operator's detail.
    Failed(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSessionId(id) => {
                let shown: String = id.chars().take(80).collect();
                write!(formatter, "{shown:?} is not a session identifier")
            }
            Self::Locked(root) => write!(
                formatter,
                "another process holds the store under `{}`",
                root.display()
            ),
            Self::UnknownSession(session) => {
                write!(formatter, "the store holds no session `{session}`")
            }
            Self::SessionExists(session) => {
                write!(formatter, "the store already holds a session `{session}`")
            }
            Self::Incomplete { session, position } => write!(
                formatter,
                "the log of session `{session}` has no event at position {position}"
            ),
            Self::Corrupt { session, what } => {
                write!(
                    formatter,
                    "a record of session `{session}` does not parse: {what}"
                )
            }
            Self::MissingFile { session, digest } => {
                write!(formatter, "session `{session}` holds no file `{digest}`")
            }
            Self::Exposed(root) => write!(
                formatter,
                "the store's directory `{}` is not private to the user the harness runs as",
                root.display()
            ),
            Self::RunEnded => write!(formatter, "the turn's run is not in flight"),
            Self::CaptureUsed(captures) => write!(
                formatter,
                "{} captured commands were presented that another turn was started with",
                captures.len()
            ),
            Self::SessionClosed(session) => {
                write!(formatter, "session `{session}` is closed")
            }
            Self::Halted => formatter.write_str("the store's writer has stopped"),
            Self::Failed(detail) => write!(formatter, "the store failed: {detail}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

impl From<std::io::Error> for StoreError {
    fn from(error: std::io::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

/// An event before the store has given it a position.
#[derive(Clone, Debug, PartialEq)]
pub struct NewEvent {
    /// When the event is recorded.
    pub time: Timestamp,
    /// The turn the event belongs to.
    pub turn: Option<TurnId>,
    /// The run the event belongs to.
    pub run: Option<RunId>,
    /// The kind and the body.
    pub body: EventBody,
    /// The event's label and the conversation's.
    pub labels: Option<EventLabels>,
}

/// A session to create.
#[derive(Clone, Debug, PartialEq)]
pub struct NewSession {
    /// The snapshot, which states the session's identifier, when it was
    /// opened, its idempotency key, and its parent.
    pub snapshot: Snapshot,
    /// The event that the session opened, which takes position 0.
    pub opened: NewEvent,
    /// The salt the session's handles are derived from. The store draws one
    /// from the system's random source where this is `None`. A harness that
    /// runs the same scenario twice and compares what the model is shown
    /// states one, so that both runs derive the same handles (AGENT-37).
    pub salt: Option<[u8; 32]>,
}

/// What became of a request to create a session.
#[derive(Clone, Debug, PartialEq)]
pub enum Created {
    /// The session was created, and this is its first event. Both are
    /// durable.
    New(Box<Event>),
    /// A session with the same idempotency key exists, and nothing was
    /// created (RUN-4).
    Existing(SessionId),
}

/// A session as the store holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredSession {
    /// The session's identifier.
    pub id: SessionId,
    /// Whether it is open.
    pub status: SessionStatus,
    /// The snapshot it was created with.
    pub snapshot: Snapshot,
    /// The salt its handles are derived from (AGENT-37).
    pub salt: [u8; 32],
    /// How many turns it has started.
    pub turns: u64,
    /// Its last turn.
    pub turn: Option<TurnId>,
    /// The run of its last turn.
    pub run: Option<RunId>,
    /// Whether that run has no terminal state.
    pub in_flight: bool,
    /// The position of the event that started its last turn.
    pub run_from: u64,
    /// The position its next event takes.
    pub next_position: u64,
}

/// One session of a listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedSession {
    /// The session's identifier.
    pub id: SessionId,
    /// Whether it is open.
    pub status: SessionStatus,
    /// When it was opened.
    pub opened: Timestamp,
    /// The session that started it, for a child.
    pub parent: Option<SessionId>,
    /// The run in flight.
    pub run: Option<RunId>,
}

/// What the writer and the callers share.
struct Shared {
    /// The sessions with an event recorded since the store was opened.
    tails: RwLock<HashMap<String, Mutex<Tail>>>,
    /// The transactions the writer has committed.
    commits: AtomicU64,
    /// Whether the writer stopped at the configured event count.
    halted: AtomicBool,
    /// The failure that stopped the writer.
    failure: OnceLock<String>,
    /// The captures of commands that turns were started with since the
    /// store was opened, and those read from the store since: for each, the
    /// session's number and the turn (AGENT-50).
    captures: Mutex<HashMap<String, (i64, String)>>,
}

/// The end of one session's log.
struct Tail {
    /// The session's number, which is the high half of its events' keys.
    no: i64,
    /// The position the session's next event takes.
    next: u64,
    /// The ordinal the session's next handle takes.
    handles: u64,
    /// The turn whose run is in flight at the end of the log, as the events
    /// recorded so far leave it, whether or not they are durable.
    turn: Option<String>,
    /// The position after the session's last durable event.
    durable: watch::Sender<u64>,
    /// Whether the session's log ends with the event that closes it, as
    /// the events recorded so far leave it.
    closed: bool,
    /// Whether the writer has a removal queued for this session.
    removing: bool,
}

struct Inner {
    root: PathBuf,
    /// Held so that a second process cannot open the store.
    _lock: File,
    shared: Arc<Shared>,
    commands: Option<mpsc::UnboundedSender<Command>>,
    reader: Mutex<Connection>,
    writer: Option<JoinHandle<()>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Closing the channel lets the writer commit what is queued and
        // return.
        drop(self.commands.take());
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

/// The store under one work root. A clone is another handle on the same
/// store.
#[derive(Clone)]
pub struct Store {
    inner: Arc<Inner>,
}

impl fmt::Debug for Store {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Store({})", self.inner.root.display())
    }
}

/// Locks `mutex`. A thread that panicked while it held the lock left the
/// data as the last complete statement wrote it, so the lock is taken again.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether `id` may name a session: at most [`SESSION_ID_MAX_BYTES`] of
/// letters, digits, `_`, and `-`. The form holds no separator and no dot, so
/// an identifier names one directory under the work root (AGENT-52).
pub fn is_session_id(id: &str) -> bool {
    (1..=SESSION_ID_MAX_BYTES).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn checked(session: &SessionId) -> Result<&str, StoreError> {
    if is_session_id(session.as_str()) {
        Ok(session.as_str())
    } else {
        Err(StoreError::InvalidSessionId(session.as_str().into()))
    }
}

/// The name of an event's kind, as the records crate writes it.
pub(crate) fn kind_name(kind: EventKind) -> &'static str {
    match kind {
        EventKind::SessionOpened => "session-opened",
        EventKind::SessionClosed => "session-closed",
        EventKind::TurnStarted => "turn-started",
        EventKind::TurnMessage => "turn-message",
        EventKind::CancelRequested => "cancel-requested",
        EventKind::RunCompleted => "run-completed",
        EventKind::RunFailed => "run-failed",
        EventKind::RunCancelled => "run-cancelled",
        EventKind::StatusChanged => "status-changed",
        EventKind::ModelAttempt => "model-attempt",
        EventKind::ModelMessage => "model-message",
        EventKind::ToolCallOutcome => "tool-call-outcome",
        EventKind::ToolDescribed => "tool-described",
        EventKind::ChildStarted => "child-started",
        EventKind::ChildCompleted => "child-completed",
        EventKind::Decision => "decision",
        EventKind::ContextReplaced => "context-replaced",
        EventKind::Usage => "usage",
    }
}

/// The key of the event at `position` of the session numbered `no`.
fn key(no: i64, position: u64) -> i64 {
    (no << 32) | position as i64
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS removal (
    id TEXT PRIMARY KEY,
    body BLOB NOT NULL,
    pending INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS session (
    no INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    opened INTEGER NOT NULL,
    idempotency_key TEXT UNIQUE,
    parent TEXT,
    status TEXT NOT NULL,
    salt BLOB NOT NULL,
    snapshot BLOB NOT NULL,
    turns INTEGER NOT NULL DEFAULT 0,
    turn TEXT,
    run TEXT,
    in_flight INTEGER NOT NULL DEFAULT 0,
    run_from INTEGER NOT NULL DEFAULT 0,
    context_from INTEGER NOT NULL DEFAULT 0,
    context_parts_from INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS session_in_flight ON session (no) WHERE in_flight = 1;
CREATE INDEX IF NOT EXISTS session_parent ON session (parent) WHERE parent IS NOT NULL;
CREATE TABLE IF NOT EXISTS event (
    row INTEGER PRIMARY KEY,
    key INTEGER NOT NULL,
    kind TEXT NOT NULL,
    body BLOB NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS event_key ON event (key);
CREATE INDEX IF NOT EXISTS event_prompts ON event (key)
    WHERE kind IN ('turn-started', 'turn-message');
-- Keep malformed messages for the owning session's decoder. SQLite needs
-- the same predicate in the indexed context query.
CREATE INDEX IF NOT EXISTS event_releases ON event (key)
    WHERE kind = 'model-message'
      AND substr(body, 1, 3) != x'004c5a' AND CASE WHEN json_valid(CAST(body AS TEXT))
               THEN json_extract(CAST(body AS TEXT), '$.body.raw.through') IS NOT NULL
               ELSE 1 END;
CREATE INDEX IF NOT EXISTS event_described ON event (key) WHERE kind = 'tool-described';
CREATE TABLE IF NOT EXISTS handle (
    session INTEGER NOT NULL,
    handle TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    entry BLOB NOT NULL,
    PRIMARY KEY (session, handle)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS turn_key (
    session INTEGER NOT NULL,
    key TEXT NOT NULL,
    turn TEXT NOT NULL,
    run TEXT NOT NULL,
    PRIMARY KEY (session, key)
) WITHOUT ROWID;
-- The captures of commands that turns were started with, for the whole
-- store: a capture authorizes one turn (AGENT-50).
CREATE TABLE IF NOT EXISTS capture (
    id TEXT PRIMARY KEY,
    session INTEGER NOT NULL,
    turn TEXT NOT NULL
) WITHOUT ROWID;
";

// A gap is indexed by the first event after it. Only a changed key and
// its successor can gain or lose a predecessor. Normal appends leave the
// index empty, so checking continuity costs no extra page write per step.
const GAP_INDEX: &str = "
BEGIN;
CREATE TABLE event_gap (key INTEGER PRIMARY KEY);
CREATE VIEW after_gap AS
    SELECT e.key FROM event AS e
    WHERE (e.key & 4294967295) != 0
      AND NOT EXISTS (SELECT 1 FROM event WHERE key = e.key - 1);
INSERT INTO event_gap SELECT key FROM after_gap;
CREATE TRIGGER event_insert AFTER INSERT ON event BEGIN
    DELETE FROM event_gap WHERE key = NEW.key + 1;
    INSERT INTO event_gap SELECT key FROM after_gap WHERE key = NEW.key;
END;
CREATE TRIGGER event_delete AFTER DELETE ON event BEGIN
    DELETE FROM event_gap WHERE key = OLD.key;
    INSERT INTO event_gap SELECT key FROM after_gap WHERE key = OLD.key + 1;
END;
CREATE TRIGGER event_move AFTER UPDATE OF key ON event BEGIN
    DELETE FROM event_gap WHERE key IN (OLD.key, NEW.key + 1);
    INSERT INTO event_gap SELECT key FROM after_gap WHERE key IN (NEW.key, OLD.key + 1);
END;
COMMIT;
";

impl Store {
    /// Opens the store under `root`, and creates it where there is none.
    /// A second process that opens the same root is refused (RUN-16).
    ///
    /// The store holds handle tables, accepted evidence, and snapshots, and
    /// a resume trusts what it reads there. On Unix the root and every
    /// directory under it are created with mode `0700` and every file with
    /// mode `0600`, and a root that another user owns, or whose mode gives
    /// any other user any access, is refused with `Exposed` before anything
    /// in it is read or written. On another system the store creates its
    /// directories and files with that system's defaults and checks
    /// nothing, so the operator makes the work root private (AGENT-37).
    pub fn open(root: &Path, options: StoreOptions) -> Result<Self, StoreError> {
        files::private_directory(root)?;
        let lock_file = files::private_file()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join(LOCK_FILE))?;
        if lock_file.try_lock().is_err() {
            return Err(StoreError::Locked(root.into()));
        }

        let path = root.join(STORE_FILE);
        // SQLite gives its write-ahead log and its shared-memory file the
        // mode of the database file, so the file is made first.
        files::private_file()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)?;
        let connection = Connection::open(&path)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(
            None,
            "synchronous",
            if options.sync { "FULL" } else { "OFF" },
        )?;
        // The writer checkpoints after it has told the sessions that wait.
        connection.pragma_update(None, "wal_autocheckpoint", 0)?;
        // Keep the allocated pages for reuse. A restarted WAL shrinks to
        // this limit, below the threshold for the next checkpoint.
        connection.pragma_update(
            None,
            "journal_size_limit",
            i64::from(options.checkpoint_pages) * 2060,
        )?;
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        // An unguarded index cannot serve the guarded INDEXED BY query.
        if connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'index'
             AND name = 'event_releases' AND (instr(sql, 'json_valid(') = 0 OR instr(sql, '004c5a') = 0))",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            connection.execute("DROP INDEX event_releases", [])?;
        }
        connection.execute_batch(SCHEMA)?;
        // Backfill existing logs once, atomically with installing the triggers.
        if !connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'event_gap')",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            connection.execute_batch(GAP_INDEX)?;
        }
        removal::finish(&connection, root)?;

        let reader = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        reader.busy_timeout(std::time::Duration::from_secs(5))?;

        let shared = Arc::new(Shared {
            tails: RwLock::new(HashMap::new()),
            commits: AtomicU64::new(0),
            halted: AtomicBool::new(false),
            failure: OnceLock::new(),
            captures: Mutex::new(HashMap::new()),
        });
        let (commands, queue) = mpsc::unbounded_channel();
        let writer = writer::spawn(
            connection,
            queue,
            Arc::clone(&shared),
            path.with_extension("sqlite-wal"),
            &options,
        )?;
        Ok(Self {
            inner: Arc::new(Inner {
                root: root.into(),
                _lock: lock_file,
                shared,
                commands: Some(commands),
                reader: Mutex::new(reader),
                writer: Some(writer),
            }),
        })
    }

    /// The work root.
    pub fn root(&self) -> &Path {
        &self.inner.root
    }

    /// The number of transactions the writer has committed since the store
    /// was opened. Each is one sync of a store opened with `sync`.
    pub fn commits(&self) -> u64 {
        self.inner.shared.commits.load(Ordering::Acquire)
    }

    /// The failure that stops every write, where there is one.
    fn stopped(&self) -> Result<(), StoreError> {
        if let Some(detail) = self.inner.shared.failure.get().cloned() {
            return Err(StoreError::Failed(detail));
        }
        if self.inner.shared.halted.load(Ordering::Acquire) {
            return Err(StoreError::Halted);
        }
        Ok(())
    }

    fn send(&self, command: Command) -> Result<(), StoreError> {
        self.stopped()?;
        match self.inner.commands.as_ref() {
            Some(commands) if commands.send(command).is_ok() => Ok(()),
            _ => Err(StoreError::Halted),
        }
    }

    /// Waits for the writer's reply to a command.
    async fn reply<T>(
        &self,
        done: oneshot::Receiver<Result<T, StoreError>>,
    ) -> Result<T, StoreError> {
        match done.await {
            Ok(result) => result,
            // The writer dropped the command: it stopped before it reached
            // it.
            Err(_) => Err(self.stopped().err().unwrap_or(StoreError::Halted)),
        }
    }

    //
    // Sessions
    //

    /// Creates a session with its snapshot and its first event, and returns
    /// when both are durable (AGENT-7). Where the snapshot states an
    /// idempotency key that a stored session has, nothing is created and
    /// that session is returned (RUN-4).
    pub async fn create(&self, new: NewSession) -> Result<Created, StoreError> {
        let snapshot = &new.snapshot;
        let id = checked(&snapshot.session)?;
        let salt = match new.salt {
            Some(salt) => salt,
            None => {
                let mut salt = [0; 32];
                getrandom::fill(&mut salt)
                    .map_err(|error| StoreError::Failed(error.to_string()))?;
                salt
            }
        };
        let opened = Event {
            schema: Stamp::current(),
            id: event_id(&snapshot.session, 0),
            session: snapshot.session.clone(),
            position: 0,
            time: new.opened.time,
            turn: new.opened.turn,
            run: new.opened.run,
            body: new.opened.body,
            labels: new.opened.labels,
        };
        let row = SessionInsert {
            id: id.into(),
            opened_at: snapshot.opened.0,
            idempotency_key: snapshot
                .idempotency_key
                .as_ref()
                .map(|key| key.as_str().into()),
            parent: snapshot
                .parent
                .as_ref()
                .map(|parent| parent.session.as_str().into()),
            salt,
            snapshot: encode(snapshot)?,
            event: Row::of(&opened)?,
            opened: Box::new(opened),
        };
        let (done, reply) = oneshot::channel();
        self.send(Command::Create { row, done })?;
        self.reply(reply).await
    }

    /// The session of this identifier, where the store holds one.
    pub fn session(&self, session: &SessionId) -> Result<Option<StoredSession>, StoreError> {
        let id = checked(session)?;
        let reader = lock(&self.inner.reader);
        let found = reader
            .query_row(
                "SELECT no, status, salt, snapshot, turns, turn, run, in_flight, run_from
                 FROM session WHERE id = ?1",
                [id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Vec<u8>>(2)?,
                        row.get::<_, Vec<u8>>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, bool>(7)?,
                        row.get::<_, i64>(8)?,
                    ))
                },
            )
            .optional()?;
        let Some((no, status, salt, snapshot, turns, turn, run, in_flight, run_from)) = found
        else {
            return Ok(None);
        };
        let corrupt = |what: String| StoreError::Corrupt {
            session: session.clone(),
            what,
        };
        let snapshot = decode_snapshot(&snapshot)
            .map_err(|error| corrupt(format!("the snapshot: {error}")))?;
        let salt: [u8; 32] = salt
            .try_into()
            .map_err(|_| corrupt("the salt is not 32 bytes".into()))?;
        let next_position = stored_next(&reader, no)?;
        Ok(Some(StoredSession {
            id: session.clone(),
            status: status_of(&status).ok_or_else(|| corrupt(format!("the status {status:?}")))?,
            snapshot,
            salt,
            turns: turns as u64,
            turn: turn.map(TurnId),
            run: run.map(RunId),
            in_flight,
            run_from: run_from as u64,
            next_position,
        }))
    }

    /// The session that was created with this idempotency key (RUN-4).
    pub fn session_by_key(&self, key: &IdempotencyKey) -> Result<Option<SessionId>, StoreError> {
        let reader = lock(&self.inner.reader);
        Ok(reader
            .query_row(
                "SELECT id FROM session WHERE idempotency_key = ?1",
                [key.as_str()],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(SessionId))
    }

    /// The session that started `session`, for a child.
    pub fn parent(&self, session: &SessionId) -> Result<Option<SessionId>, StoreError> {
        let parent = lock(&self.inner.reader)
            .prepare_cached("SELECT parent FROM session WHERE id = ?1")?
            .query_row([checked(session)?], |row| row.get::<_, Option<String>>(0))
            .optional()?
            .ok_or_else(|| StoreError::UnknownSession(session.clone()))?;
        Ok(parent.map(SessionId))
    }

    /// The name of the profile that a session was opened with, without
    /// decoding the rest of its snapshot.
    pub fn profile_name(&self, session: &SessionId) -> Result<Option<ProfileName>, StoreError> {
        let name = lock(&self.inner.reader)
            .prepare_cached(
                "SELECT json_extract(CAST(snapshot AS TEXT), '$.profile_name')
                 FROM session WHERE id = ?1",
            )?
            .query_row([checked(session)?], |row| row.get::<_, Option<String>>(0))
            .optional()?
            .ok_or_else(|| StoreError::UnknownSession(session.clone()))?;
        Ok(name.map(ProfileName))
    }

    /// Every stored session, in the order they were created.
    pub fn sessions(&self) -> Result<Vec<ListedSession>, StoreError> {
        self.listed("SELECT id, status, opened, parent, run, in_flight FROM session ORDER BY no")
    }

    /// The stored sessions that have a run in flight (RUN-25). The store
    /// reads the rows of those sessions and of no other.
    pub fn sessions_in_flight(&self) -> Result<Vec<ListedSession>, StoreError> {
        self.listed(
            "SELECT id, status, opened, parent, run, in_flight FROM session
             WHERE in_flight = 1 ORDER BY no",
        )
    }

    /// The sessions that `parent`'s runs started, in the order they were
    /// created (AGENT-43).
    pub fn children(&self, parent: &SessionId) -> Result<Vec<SessionId>, StoreError> {
        let reader = lock(&self.inner.reader);
        let mut statement =
            reader.prepare_cached("SELECT id FROM session WHERE parent = ?1 ORDER BY no")?;
        let ids = statement
            .query_map([checked(parent)?], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids.into_iter().map(SessionId).collect())
    }

    fn listed(&self, query: &str) -> Result<Vec<ListedSession>, StoreError> {
        let reader = lock(&self.inner.reader);
        let mut statement = reader.prepare_cached(query)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, bool>(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(id, status, opened, parent, run, in_flight)| {
                let session = SessionId(id);
                let status = status_of(&status).ok_or_else(|| StoreError::Corrupt {
                    session: session.clone(),
                    what: format!("the status {status:?}"),
                })?;
                Ok(ListedSession {
                    id: session,
                    status,
                    opened: Timestamp(opened as u64),
                    parent: parent.map(SessionId),
                    run: run.filter(|_| in_flight).map(RunId),
                })
            })
            .collect()
    }

    /// Marks a session whose log cannot be read as failed, so that it is not
    /// resumed (RUN-25, AH-ART-5).
    pub async fn mark_failed(&self, session: &SessionId) -> Result<(), StoreError> {
        let id = checked(session)?.to_owned();
        let (done, reply) = oneshot::channel();
        self.send(Command::Fail { id, done })?;
        self.reply(reply).await
    }

    //
    // Events
    //

    /// Runs `with` on the end of `session`'s log, which is read from the
    /// SQLite file the first time.
    fn with_tail<T>(
        &self,
        session: &SessionId,
        with: impl FnOnce(&mut Tail) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let id = checked(session)?;
        // Keep the entry in the map through enqueue. Only writers of this
        // session serialize their events under the same lock.
        let tails = &self.inner.shared.tails;
        if let Some(tail) = tails.read().unwrap_or_else(|e| e.into_inner()).get(id) {
            return with(&mut lock(tail));
        }
        let mut tails = tails.write().unwrap_or_else(|e| e.into_inner());
        if !tails.contains_key(id) {
            let reader = lock(&self.inner.reader);
            let no = reader
                .query_row("SELECT no FROM session WHERE id = ?1", [id], |row| {
                    row.get::<_, i64>(0)
                })
                .optional()?
                .ok_or_else(|| StoreError::UnknownSession(session.clone()))?;
            let next = stored_next(&reader, no)?;
            // Nothing of the session is waiting to be written when its tail
            // is first read, so the session's row says what the log does.
            let turn = reader.query_row(
                "SELECT turn FROM session WHERE no = ?1 AND in_flight = 1",
                [no],
                |row| row.get::<_, Option<String>>(0),
            );
            let turn = turn.optional()?.flatten();
            let handles = reader.query_row(
                "SELECT COALESCE(MAX(ordinal) + 1, 0) FROM handle WHERE session = ?1",
                [no],
                |row| row.get::<_, i64>(0),
            )? as u64;
            let closed = reader.query_row(
                "SELECT status = 'closed' FROM session WHERE no = ?1",
                [no],
                |row| row.get::<_, bool>(0),
            )?;
            tails.insert(
                id.into(),
                Mutex::new(Tail {
                    no,
                    next,
                    handles,
                    turn,
                    durable: watch::channel(next).0,
                    closed,
                    removing: false,
                }),
            );
        }
        with(&mut lock(
            tails.get(id).expect("the tail was inserted above"),
        ))
    }

    /// Keeps the removal fence in place from the check through enqueue.
    fn with_writable_tail<T>(
        &self,
        session: &SessionId,
        write: impl FnOnce(&mut Tail) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.with_tail(session, |tail| {
            if tail.removing {
                return Err(StoreError::UnknownSession(session.clone()));
            }
            write(tail)
        })
    }

    /// Appends events to a session's log and returns them with their
    /// positions, which rise by one (RUN-8). The events are recorded and not
    /// yet durable: [`Store::sync`] waits for that.
    ///
    /// An event that starts a turn marks the session as having a run in
    /// flight, an event that ends a run clears the mark, an event that
    /// closes the session closes it, and an event that replaces the context
    /// moves the position from which the context is read. Each mark is
    /// committed with its event.
    pub fn record(
        &self,
        session: &SessionId,
        events: Vec<NewEvent>,
    ) -> Result<Vec<Event>, StoreError> {
        self.record_keyed(session, events, None, None, &[], false)
    }

    /// Appends the event that starts a turn, with the idempotency key the
    /// turn was started with (RUN-4) and the captures of the commands whose
    /// evidence the turn's parts were accepted with (AGENT-50).
    ///
    /// A capture authorizes one turn, for the whole store. Where another
    /// turn was started with one of `captures`, nothing is recorded and the
    /// error is `CaptureUsed` with those captures. Otherwise the captures
    /// are committed with the event, so a later process refuses them too.
    pub fn record_turn(
        &self,
        session: &SessionId,
        started: NewEvent,
        key: Option<&IdempotencyKey>,
        captures: &[String],
    ) -> Result<Event, StoreError> {
        let turn = match &started.body {
            EventBody::TurnStarted(started) => Some(started.turn.clone()),
            _ => started.turn.clone(),
        };
        let mut events =
            self.record_keyed(session, vec![started], key, turn.as_ref(), captures, false)?;
        Ok(events.pop().expect("one event was recorded"))
    }

    /// Appends the events of prompt parts that arrived for the turn `turn`
    /// in flight, with the captures of the commands whose evidence the
    /// parts were accepted with. The captures are tested and committed as
    /// [`Store::record_turn`] does it, and one the same turn was started
    /// with is the turn's own (AGENT-50, RUN-7).
    ///
    /// The events are refused with [`StoreError::RunEnded`] where the
    /// turn's run is not in flight at the end of the log. Every event of a
    /// session takes its position under one lock, so parts that arrive
    /// while a run ends are either before the run's terminal event or
    /// refused (AGENT-11).
    pub fn record_message(
        &self,
        session: &SessionId,
        turn: &TurnId,
        events: Vec<NewEvent>,
        captures: &[String],
    ) -> Result<Vec<Event>, StoreError> {
        self.record_keyed(session, events, None, Some(turn), captures, true)
    }

    /// Appends events that belong to the run of the turn `turn` only while
    /// that run is in flight: a request to cancel it is one (AGENT-18). The
    /// events are refused with [`StoreError::RunEnded`] where the run's
    /// terminal event has its position already, as
    /// [`Store::record_message`] refuses parts.
    pub fn record_in_flight(
        &self,
        session: &SessionId,
        turn: &TurnId,
        events: Vec<NewEvent>,
    ) -> Result<Vec<Event>, StoreError> {
        self.record_keyed(session, events, None, Some(turn), &[], true)
    }

    /// The turn that was started with the capture `capture`, where one was
    /// and its start is durable (AGENT-50).
    pub fn capture_turn(&self, capture: &str) -> Result<Option<TurnId>, StoreError> {
        Ok(self.capture_owner(capture)?.map(|(_, turn)| TurnId(turn)))
    }

    fn capture_owner(&self, capture: &str) -> Result<Option<(i64, String)>, StoreError> {
        let reader = lock(&self.inner.reader);
        Ok(reader
            .query_row(
                "SELECT session, turn FROM capture WHERE id = ?1",
                params![capture],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?)
    }

    fn record_keyed(
        &self,
        session: &SessionId,
        events: Vec<NewEvent>,
        key: Option<&IdempotencyKey>,
        turn: Option<&TurnId>,
        captures: &[String],
        in_flight: bool,
    ) -> Result<Vec<Event>, StoreError> {
        self.stopped()?;
        // The captures are tested and claimed under one lock, which is held
        // until the events are queued, so two turns that present the same
        // capture at the same time cannot both be started with it.
        let mut claims = Vec::new();
        let mut held = None;
        let mut owner = None;
        if let Some(turn) = turn.filter(|_| !captures.is_empty()) {
            let claimed = held.insert(lock(&self.inner.shared.captures));
            let no = self.number(session)?;
            let mut used = Vec::new();
            for capture in captures {
                let owner = match claimed.get(capture) {
                    Some(owner) => Some(owner.clone()),
                    None => self.capture_owner(capture)?,
                };
                match owner {
                    Some(owner) if owner != (no, turn.as_str().to_owned()) => {
                        used.push(capture.clone());
                    }
                    Some(_) => {}
                    None => claims.push(capture.clone()),
                }
            }
            if !used.is_empty() {
                return Err(StoreError::CaptureUsed(used));
            }
            owner = Some((no, turn.as_str().to_owned()));
        }
        let captures = turn.map(|turn| (turn.as_str().to_owned(), claims.clone()));
        let recorded = self.with_writable_tail(session, |tail| {
            if in_flight && tail.turn.as_deref() != turn.map(TurnId::as_str) {
                return Err(StoreError::RunEnded);
            }
            // `session-closed` is a session's last event (AGENT-7).
            let mut closed = tail.closed;
            let mut in_flight_turn = tail.turn.clone();
            let mut recorded = Vec::with_capacity(events.len());
            let mut rows = Vec::with_capacity(events.len());
            let mut marks = Vec::new();
            let mut turn_key = None;
            for new in events {
                if closed {
                    return Err(StoreError::SessionClosed(session.clone()));
                }
                let position = tail.next + recorded.len() as u64;
                let event = Event {
                    schema: Stamp::current(),
                    id: event_id(session, position),
                    session: session.clone(),
                    position,
                    time: new.time,
                    turn: new.turn,
                    run: new.run,
                    body: new.body,
                    labels: new.labels,
                };
                match &event.body {
                    EventBody::TurnStarted(started) => {
                        in_flight_turn = Some(started.turn.as_str().to_owned());
                        marks.push(Mark::RunStarted {
                            position,
                            turn: started.turn.as_str().into(),
                            run: started.run.as_str().into(),
                        });
                        if let Some(key) = key {
                            turn_key = Some((
                                key.as_str().to_owned(),
                                started.turn.as_str().to_owned(),
                                started.run.as_str().to_owned(),
                            ));
                        }
                    }
                    EventBody::RunCompleted(_)
                    | EventBody::RunFailed(_)
                    | EventBody::RunCancelled(_) => {
                        in_flight_turn = None;
                        marks.push(Mark::RunEnded);
                    }
                    EventBody::SessionClosed(_) => {
                        closed = true;
                        marks.push(Mark::Closed);
                    }
                    EventBody::ContextReplaced(_) => {
                        marks.push(Mark::ContextReplaced { position });
                    }
                    _ => {}
                }
                rows.push(Row::of(&event)?);
                recorded.push(event);
            }
            // The command is queued while the tail is locked, so the queue
            // holds a session's events in the order of their positions.
            self.send(Command::Append {
                durable: tail.durable.clone(),
                no: tail.no,
                rows,
                marks,
                turn_key,
                captures,
            })?;
            tail.next += recorded.len() as u64;
            tail.turn = in_flight_turn;
            tail.closed = closed;
            Ok(recorded)
        })?;
        // A capture is claimed once its events are queued. The lock on the
        // claims is held until here.
        if let (Some(claimed), Some(owner)) = (&mut held, owner) {
            for capture in claims {
                claimed.insert(capture, owner.clone());
            }
        }
        Ok(recorded)
    }

    /// Returns a future that completes when everything recorded before this
    /// call is durable. Sessions in the same batch share a sync (AGENT-46).
    pub fn sync(&self) -> impl Future<Output = Result<(), StoreError>> + Send + 'static {
        let (done, reply) = oneshot::channel();
        let sent = self.send(Command::Sync { done });
        let store = self.clone();
        async move {
            sent?;
            store.reply(reply).await
        }
    }

    /// The position after a session's last durable event, as a value that
    /// changes when a commit makes more of the session's events durable. A
    /// caller that follows a session reads the events below it (RUN-8).
    pub fn durable(&self, session: &SessionId) -> Result<watch::Receiver<u64>, StoreError> {
        self.with_tail(session, |tail| Ok(tail.durable.subscribe()))
    }

    /// At most `limit` durable events of a session, from the position
    /// `from`, in order. A log with a position missing is refused
    /// (AH-ART-5).
    pub fn events(
        &self,
        session: &SessionId,
        from: u64,
        limit: u64,
    ) -> Result<Vec<Event>, StoreError> {
        let no = self.number(session)?;
        let reader = lock(&self.inner.reader);
        let mut statement = reader.prepare_cached(
            "SELECT key, body FROM event WHERE key >= ?1 AND key < ?2 ORDER BY key LIMIT ?3",
        )?;
        let rows = statement
            .query_map(
                params![key(no, from), key(no + 1, 0), limit as i64],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?)),
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let mut events = Vec::with_capacity(rows.len());
        for (index, (row_key, body)) in rows.into_iter().enumerate() {
            let position = from + index as u64;
            if row_key != key(no, position) {
                return Err(StoreError::Incomplete {
                    session: session.clone(),
                    position,
                });
            }
            events.push(decode_event(session, position, &body)?);
        }
        Ok(events)
    }

    /// The events a session's model context is read from, in order: the
    /// events that carried or released prompt parts of the turn whose context
    /// was last replaced, and every event from that replacement on. For a
    /// session whose context was never replaced, they are all of its events
    /// (AGENT-19, AGENT-45).
    pub fn context_events(&self, session: &SessionId) -> Result<Vec<Event>, StoreError> {
        let no = self.number(session)?;
        let (parts_from, context_from) = {
            let reader = lock(&self.inner.reader);
            reader.query_row(
                "SELECT context_parts_from, context_from FROM session WHERE no = ?1",
                [no],
                |row| Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64)),
            )?
        };
        let mut events = Vec::new();
        if parts_from < context_from {
            let reader = lock(&self.inner.reader);
            // Merge the two sparse indexes in log order. A release can fall
            // between a caller message and a note from the loop.
            let mut statement = reader.prepare_cached(
                "SELECT key, body FROM event INDEXED BY event_prompts
                 WHERE key >= ?1 AND key < ?2
                   AND kind IN ('turn-started', 'turn-message')
                 UNION ALL
                 SELECT key, body FROM event INDEXED BY event_releases
                 WHERE key >= ?1 AND key < ?2 AND kind = 'model-message'
                   AND substr(body, 1, 3) != x'004c5a' AND CASE WHEN json_valid(CAST(body AS TEXT))
                            THEN json_extract(CAST(body AS TEXT), '$.body.raw.through') IS NOT NULL
                            ELSE 1 END
                 ORDER BY key",
            )?;
            let rows = statement
                .query_map(params![key(no, parts_from), key(no, context_from)], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (row_key, body) in rows {
                let position = (row_key - key(no, 0)) as u64;
                events.push(decode_event(session, position, &body)?);
            }
        }
        events.extend(self.events(session, context_from, u64::MAX >> 1)?);
        Ok(events)
    }

    /// The durable events that described a session's tools again, in order
    /// (TOOL-18). An index holds these events and no other, so the store
    /// reads none of the session's other events.
    pub fn described_events(&self, session: &SessionId) -> Result<Vec<Event>, StoreError> {
        let no = self.number(session)?;
        let reader = lock(&self.inner.reader);
        let mut statement = reader.prepare_cached(
            "SELECT key, body FROM event INDEXED BY event_described
             WHERE key >= ?1 AND key < ?2 AND kind = 'tool-described'
             ORDER BY key",
        )?;
        let rows = statement
            .query_map(params![key(no, 0), key(no + 1, 0)], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(row_key, body)| decode_event(session, (row_key - key(no, 0)) as u64, &body))
            .collect()
    }

    /// The durable events of a session's kinds `kinds`, in order. It reads
    /// the kind of every event of the session.
    pub fn events_of(
        &self,
        session: &SessionId,
        kinds: &[EventKind],
    ) -> Result<Vec<Event>, StoreError> {
        let no = self.number(session)?;
        let reader = lock(&self.inner.reader);
        let mut statement = reader.prepare_cached(
            "SELECT key, kind, body FROM event WHERE key >= ?1 AND key < ?2 ORDER BY key",
        )?;
        let mut rows = statement.query(params![key(no, 0), key(no + 1, 0)])?;
        let names: Vec<&str> = kinds.iter().map(|&kind| kind_name(kind)).collect();
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            let kind = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
            if names.contains(&kind) {
                let position = (row.get::<_, i64>(0)? - key(no, 0)) as u64;
                let body = row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?;
                events.push(decode_event(session, position, body)?);
            }
        }
        Ok(events)
    }

    /// Checks that a session's log begins with the event that opens the
    /// session, holds an event at every position below its end, and reaches
    /// each position the session's row names; and refuses one that does
    /// not (AGENT-47, AH-ART-5).
    pub fn verify(&self, session: &SessionId) -> Result<(), StoreError> {
        let no = self.number(session)?;
        let reader = lock(&self.inner.reader);
        let next = stored_next(&reader, no)? as i64;
        let first = reader
            .query_row(
                "SELECT kind FROM event WHERE key = ?1",
                [key(no, 0)],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        if first.as_deref() != Some("session-opened") {
            return Err(StoreError::Incomplete {
                session: session.clone(),
                position: 0,
            });
        }
        // The positions the row names are inside the log, and a closed
        // session's last event is the one that closed it.
        let (run_from, context_from, context_parts_from, closed) = reader.query_row(
            "SELECT run_from, context_from, context_parts_from, status = 'closed'
             FROM session WHERE no = ?1",
            [no],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, bool>(3)?,
                ))
            },
        )?;
        let named = run_from.max(context_from).max(context_parts_from);
        if named >= next {
            return Err(StoreError::Incomplete {
                session: session.clone(),
                position: next as u64,
            });
        }
        if closed {
            let last = reader.query_row(
                "SELECT kind FROM event WHERE key = ?1",
                [key(no, next as u64 - 1)],
                |row| row.get::<_, String>(0),
            );
            if last.optional()?.as_deref() != Some("session-closed") {
                return Err(StoreError::Incomplete {
                    session: session.clone(),
                    position: next as u64,
                });
            }
        }
        let after_gap = reader
            .query_row(
                "SELECT key FROM event_gap WHERE key >= ?1 AND key < ?2 ORDER BY key LIMIT 1",
                params![key(no, 0), key(no + 1, 0)],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        if let Some(end) = after_gap {
            let before = reader.query_row(
                "SELECT key FROM event WHERE key < ?1 ORDER BY key DESC LIMIT 1",
                [end],
                |row| row.get::<_, i64>(0),
            )?;
            return Err(StoreError::Incomplete {
                session: session.clone(),
                position: (before + 1 - key(no, 0)) as u64,
            });
        }
        Ok(())
    }

    /// The turn and the run that were started with this idempotency key
    /// (RUN-4).
    pub fn turn_by_key(
        &self,
        session: &SessionId,
        key: &IdempotencyKey,
    ) -> Result<Option<(TurnId, RunId)>, StoreError> {
        let no = self.number(session)?;
        let reader = lock(&self.inner.reader);
        Ok(reader
            .query_row(
                "SELECT turn, run FROM turn_key WHERE session = ?1 AND key = ?2",
                params![no, key.as_str()],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?
            .map(|(turn, run)| (TurnId(turn), RunId(run))))
    }

    fn number(&self, session: &SessionId) -> Result<i64, StoreError> {
        self.with_tail(session, |tail| Ok(tail.no))
    }

    //
    // Handles
    //

    /// Adds entries to a session's handle table (AGENT-37). They are
    /// recorded, and durable with the next sync.
    pub fn record_handles(
        &self,
        session: &SessionId,
        entries: &[HandleEntry],
    ) -> Result<(), StoreError> {
        self.stopped()?;
        self.with_writable_tail(session, |tail| {
            let mut rows = Vec::with_capacity(entries.len());
            for (index, entry) in entries.iter().enumerate() {
                rows.push(HandleRow {
                    handle: entry.handle.as_str().into(),
                    ordinal: tail.handles + index as u64,
                    entry: encode(entry)?,
                });
            }
            self.send(Command::Handles { no: tail.no, rows })?;
            tail.handles += entries.len() as u64;
            Ok(())
        })
    }

    /// Replaces the entry of a session's handle table for the handle
    /// `entry` names, which keeps its place in the table. It is recorded,
    /// and durable with the next sync.
    pub fn update_handle(
        &self,
        session: &SessionId,
        entry: &HandleEntry,
    ) -> Result<(), StoreError> {
        self.stopped()?;
        self.with_writable_tail(session, |tail| {
            let rows = vec![HandleRow {
                handle: entry.handle.as_str().into(),
                ordinal: tail.handles,
                entry: encode(entry)?,
            }];
            self.send(Command::Handles { no: tail.no, rows })
        })
    }

    /// The durable entry of a session's handle table for `handle`.
    pub fn handle(
        &self,
        session: &SessionId,
        handle: &Handle,
    ) -> Result<Option<HandleEntry>, StoreError> {
        let no = self.number(session)?;
        let reader = lock(&self.inner.reader);
        let entry = reader
            .query_row(
                "SELECT entry FROM handle WHERE session = ?1 AND handle = ?2",
                params![no, handle.as_str()],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()?;
        entry
            .map(|bytes| decode_handle(session, &bytes))
            .transpose()
    }

    /// The durable entries of a session's handle table, in the order they
    /// were minted. The table is as sensitive as the addresses in it
    /// (AH-CFC-19).
    pub fn handles(&self, session: &SessionId) -> Result<Vec<HandleEntry>, StoreError> {
        let no = self.number(session)?;
        let reader = lock(&self.inner.reader);
        let mut statement = reader
            .prepare_cached("SELECT entry FROM handle WHERE session = ?1 ORDER BY ordinal")?;
        let entries = statement
            .query_map([no], |row| row.get::<_, Vec<u8>>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        entries
            .iter()
            .map(|bytes| decode_handle(session, bytes))
            .collect()
    }

    //
    // Files
    //

    /// The directory that holds a session's files: the one under the work
    /// root that the session's identifier names (AGENT-52).
    pub fn directory(&self, session: &SessionId) -> Result<PathBuf, StoreError> {
        // A session the store does not hold has no files.
        self.number(session)?;
        Ok(self.inner.root.join(checked(session)?))
    }

    /// Writes `bytes` as a file of the session, named by the digest of its
    /// content, and returns when the file is durable. A file is never
    /// changed: content the session already holds is not written again
    /// (AGENT-48, AH-OBS-1).
    pub async fn put_file(
        &self,
        session: &SessionId,
        bytes: Vec<u8>,
        media_type: Option<String>,
    ) -> Result<FileRef, StoreError> {
        let reference = FileRef {
            digest: digest(&bytes),
            bytes: bytes.len() as u64,
            media_type,
        };
        let (done, reply) = oneshot::channel();
        self.with_writable_tail(session, |_| {
            self.send(Command::File {
                directory: self.root().join(session.as_str()),
                name: reference.digest.as_str().into(),
                bytes,
                done,
            })
        })?;
        self.reply(reply).await?;
        Ok(reference)
    }

    /// The content of a session's file.
    pub fn read_file(&self, session: &SessionId, digest: &Digest) -> Result<Vec<u8>, StoreError> {
        let path = self.directory(session)?.join(digest.as_str());
        match fs::read(path) {
            // A file is named by the digest of its content, and one whose
            // content has another digest is not that file.
            Ok(bytes) if self::digest(&bytes) == *digest => Ok(bytes),
            Ok(_) => Err(StoreError::Corrupt {
                session: session.clone(),
                what: format!("the content of file `{digest}` has another digest"),
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(StoreError::MissingFile {
                    session: session.clone(),
                    digest: digest.clone(),
                })
            }
            Err(error) => Err(error.into()),
        }
    }

    /// The size in bytes of a session's file, where the session holds it.
    pub fn file_bytes(
        &self,
        session: &SessionId,
        digest: &Digest,
    ) -> Result<Option<u64>, StoreError> {
        let path = self.directory(session)?.join(digest.as_str());
        match fs::metadata(path) {
            Ok(metadata) => Ok(Some(metadata.len())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// The digests of a session's files, in order.
    pub fn files(&self, session: &SessionId) -> Result<Vec<Digest>, StoreError> {
        let directory = self.directory(session)?;
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut digests = Vec::new();
        for entry in entries {
            // A name that is not a digest is a file still being written.
            if let Some(digest) = entry?
                .file_name()
                .to_str()
                .and_then(|name| Digest::new(name).ok())
            {
                digests.push(digest);
            }
        }
        digests.sort();
        Ok(digests)
    }

    /// Blocks the writer until the returned sender is dropped, so that a
    /// test can queue writes and count the commits that serve them.
    #[cfg(test)]
    fn hold(&self) -> std::sync::mpsc::SyncSender<()> {
        let (release, gate) = std::sync::mpsc::sync_channel(0);
        self.send(Command::Hold(gate)).unwrap();
        release
    }
}

fn event_id(session: &SessionId, position: u64) -> EventId {
    EventId(format!("{session}-e{position}"))
}

fn status_of(name: &str) -> Option<SessionStatus> {
    match name {
        "open" => Some(SessionStatus::Open),
        "closed" => Some(SessionStatus::Closed),
        "failed" => Some(SessionStatus::Failed),
        _ => None,
    }
}

/// The position after the last stored event of the session numbered `no`.
fn stored_next(reader: &Connection, no: i64) -> Result<u64, StoreError> {
    let next = reader.query_row(
        "SELECT COALESCE(MAX(key) + 1, ?1) FROM event WHERE key >= ?1 AND key < ?2",
        params![key(no, 0), key(no + 1, 0)],
        |row| row.get::<_, i64>(0),
    )?;
    Ok((next - key(no, 0)) as u64)
}

fn encode<T: serde::Serialize>(value: &T) -> Result<Vec<u8>, StoreError> {
    serde_json::to_vec(value).map_err(|error| StoreError::Failed(error.to_string()))
}

/// Reads stored profiles without granting a deployment service by default.
/// Only snapshots through revision 8 can have endpoints without a recipient.
fn decode_snapshot(bytes: &[u8]) -> serde_json::Result<Snapshot> {
    let error = match serde_json::from_slice(bytes) {
        Ok(snapshot) => return Ok(snapshot),
        Err(error) => error,
    };
    let mut doc: serde_json::Value = serde_json::from_slice(bytes)?;
    if !matches!(
        doc.pointer("/schema/revision").and_then(|n| n.as_u64()),
        Some(1..=8)
    ) {
        return Err(error);
    }
    let upgrade = |profile: &mut serde_json::Value| {
        if let Some(providers) = profile.get_mut("providers").and_then(|p| p.as_array_mut()) {
            for provider in providers {
                if let Some(endpoint) = provider
                    .pointer_mut("/source/tool_endpoint")
                    .and_then(|v| v.as_object_mut())
                {
                    endpoint.remove("spaces");
                    endpoint.insert("recipient".into(), "everyone".into());
                }
            }
        }
    };
    upgrade(&mut doc["profile"]);
    if let Some(children) = doc
        .get_mut("child_profiles")
        .and_then(|v| v.as_object_mut())
    {
        children.values_mut().for_each(upgrade);
    }
    serde_json::from_value(doc)
}

#[test]
fn stored_endpoints_without_recipients_gain_no_private_access() {
    let mut doc: serde_json::Value =
        serde_json::from_str(include_str!("../../records/examples/Snapshot.session.json")).unwrap();
    let endpoint = doc
        .pointer_mut("/profile/providers/1/source/tool_endpoint")
        .unwrap();
    endpoint.as_object_mut().unwrap().remove("recipient");
    endpoint["spaces"] = serde_json::json!(["bakery"]);
    assert!(decode_snapshot(&serde_json::to_vec(&doc).unwrap()).is_err());
    doc["schema"]["revision"] = 8.into();
    let stored = decode_snapshot(&serde_json::to_vec(&doc).unwrap()).unwrap();
    assert_eq!(
        stored.profile.providers[1].recipient(),
        Some(harness_records::Recipient::Everyone)
    );
}

fn decode_event(session: &SessionId, position: u64, body: &[u8]) -> Result<Event, StoreError> {
    let corrupt = |what: String| StoreError::Corrupt {
        session: session.clone(),
        what,
    };
    let decoded;
    let body = if let Some(block) = body.strip_prefix(block::PREFIX) {
        decoded = block::decode(block)
            .ok_or_else(|| corrupt(format!("invalid event block at {position}")))?;
        &decoded[..]
    } else {
        body
    };
    let event: Event = serde_json::from_slice(body)
        .map_err(|error| corrupt(format!("the event at position {position}: {error}")))?;
    if event.position != position || event.session != *session {
        return Err(corrupt(format!(
            "the event stored at position {position} states another place"
        )));
    }
    Ok(event)
}

fn decode_handle(session: &SessionId, bytes: &[u8]) -> Result<HandleEntry, StoreError> {
    serde_json::from_slice(bytes).map_err(|error| StoreError::Corrupt {
        session: session.clone(),
        what: format!("an entry of the handle table: {error}"),
    })
}

#[cfg(test)]
mod tests;
