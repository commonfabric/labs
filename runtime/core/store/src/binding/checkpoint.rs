//! Runs passive WAL checkpoints on a shared pool and drains them at high water.

#![forbid(unsafe_code)]

use std::{
    cell::{Cell, RefCell},
    path::Path,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender, SyncSender, TryRecvError},
    },
    thread,
};

use rusqlite::OpenFlags;

use super::{
    Error, Result,
    connection::{Database, Work},
};

pub(super) const CHECKPOINT_PAGES: u32 = 128;
pub(super) const BACKPRESSURE_PAGES: u32 = 512;
const WORKERS: usize = 2;

struct Connection {
    db: Database,
    /// Why the last passive checkpoint failed, until the store reads it.
    error: Option<Error>,
}

struct Job {
    connection: Box<Connection>,
    reply: SyncSender<Box<Connection>>,
}

/// Only the store holding a connection can enqueue it, bounding the queue to
/// one entry per active writer. Workers hold the queue lock only for dequeue.
fn pool() -> Result<Sender<Job>> {
    static POOL: Mutex<Option<Sender<Job>>> = Mutex::new(None);
    let mut pool = POOL.lock().map_err(|_| Error::CheckpointClosed)?;
    if let Some(sender) = pool.as_ref() {
        return Ok(sender.clone());
    }
    let (sender, receiver) = mpsc::channel::<Job>();
    let receiver = Arc::new(Mutex::new(receiver));
    for _ in 0..WORKERS {
        let queue = receiver.clone();
        thread::Builder::new()
            .name("cf-store-checkpoint".into())
            .spawn(move || {
                loop {
                    let next = queue.lock().expect("checkpoint queue").recv();
                    let Ok(mut job) = next else { break };
                    job.connection.error =
                        checkpoint(&job.connection.db, "PRAGMA wal_checkpoint(PASSIVE)")
                            .err()
                            .filter(|error| !matches!(error, Error::CheckpointBusy));
                    let _ = job.reply.send(job.connection);
                }
            })?;
    }
    *pool = Some(sender.clone());
    Ok(sender)
}

enum State {
    Ready(Box<Connection>),
    Running(Receiver<Box<Connection>>),
}

pub(super) struct Checkpointer {
    queue: Sender<Job>,
    state: RefCell<State>,
    failed: Cell<bool>,
}

impl Checkpointer {
    pub(super) fn start(path: &Path, managed: bool) -> Result<Self> {
        let db = Database::open(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        if managed {
            db.keep_wal_on_close()?;
        }
        #[cfg(all(test, unix))]
        crate::park::fault::wake("checkpoint worker startup")?;
        Ok(Self {
            queue: pool()?,
            state: RefCell::new(State::Ready(Box::new(Connection { db, error: None }))),
            failed: Cell::new(false),
        })
    }

    /// Fails once a checkpoint has failed, and from then on (STORE-93). The
    /// store's connections can then keep outdated pages in memory, and a write
    /// would save them.
    pub(super) fn check(&self) -> Result<()> {
        if self.failed.get() {
            return Err(Error::CheckpointClosed);
        }
        let mut state = self.state.borrow_mut();
        if let State::Running(receiver) = &*state {
            match receiver.try_recv() {
                Ok(connection) => *state = State::Ready(connection),
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => return Err(Error::CheckpointClosed),
            }
        }
        let State::Ready(connection) = &mut *state else {
            unreachable!()
        };
        let Some(error) = connection.error.take() else {
            return Ok(());
        };
        self.failed.set(true);
        Err(error)
    }

    /// Coalesces requests while the connection is queued or in use.
    pub(super) fn passive(&mut self) {
        let state = self.state.get_mut();
        if let State::Running(receiver) = state {
            match receiver.try_recv() {
                Ok(connection) => *state = State::Ready(connection),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => return,
            }
        }
        if matches!(state, State::Ready(connection) if connection.error.is_some()) {
            return;
        }
        let (reply, receiver) = mpsc::sync_channel(1);
        let State::Ready(connection) = std::mem::replace(state, State::Running(receiver)) else {
            unreachable!()
        };
        // A disconnected pool drops the reply sender, so the next barrier
        // reports CheckpointClosed without failing an already durable commit.
        let _ = self.queue.send(Job { connection, reply });
    }

    /// Waits only for this store. Synchronous work uses its separate
    /// connection directly so a busy reader cannot tie up a pool worker.
    fn with_connection<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut state = self.state.borrow_mut();
        if let State::Running(receiver) = &*state {
            *state = State::Ready(receiver.recv().map_err(|_| Error::CheckpointClosed)?);
        }
        let State::Ready(connection) = &mut *state else {
            unreachable!()
        };
        f(connection)
    }

    pub(super) fn take_work(&self) -> Result<Work> {
        self.with_connection(|connection| Ok(connection.db.take_work()))
    }

    pub(super) fn truncate(&self) -> Result<()> {
        self.reset("PRAGMA wal_checkpoint(TRUNCATE)")
    }

    pub(super) fn backfill(&self) -> Result<()> {
        self.reset("PRAGMA wal_checkpoint(PASSIVE)")
    }

    pub(super) fn restart(&self) -> Result<()> {
        self.reset("PRAGMA wal_checkpoint(RESTART)")
    }

    fn reset(&self, sql: &str) -> Result<()> {
        if self.failed.get() {
            return Err(Error::CheckpointClosed);
        }
        let result = self.with_connection(|connection| match connection.error.take() {
            Some(error) => Err(error),
            None => checkpoint(&connection.db, sql),
        });
        if !matches!(result, Ok(()) | Err(Error::CheckpointBusy)) {
            self.failed.set(true);
        }
        result
    }
}

impl Drop for Checkpointer {
    fn drop(&mut self) {
        if let State::Running(receiver) = self.state.get_mut() {
            let _ = receiver.recv();
        }
    }
}

fn checkpoint(db: &Database, sql: &str) -> Result<()> {
    #[cfg(all(test, unix))]
    let _io = crate::crash_tests::io::Trace::checkpoint(&db.db);
    let results = db.query(sql, [], |row| row.get::<_, i32>(0))?;
    match results.as_slice() {
        [0] => Ok(()),
        [1] => Err(Error::CheckpointBusy),
        _ => Err(Error::Format("Unexpected WAL checkpoint result")),
    }
}
