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

use rusqlite::{ErrorCode, OpenFlags};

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
                        checkpoint(&job.connection.db, "PRAGMA wal_checkpoint(PASSIVE)").err();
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

    /// Fails once the disk has failed a checkpoint, and from then on (STORE-93).
    /// The store's connections can then keep outdated pages in memory, and a
    /// write would save them.
    pub(super) fn check(&self) -> Result<()> {
        if self.failed.get() {
            return Err(Error::CheckpointClosed);
        }
        let mut state = self.state.borrow_mut();
        if let State::Running(receiver) = &*state {
            // The next barrier reports a pool that has ended.
            let Ok(connection) = receiver.try_recv() else {
                return Ok(());
            };
            *state = State::Ready(connection);
        }
        let State::Ready(connection) = &mut *state else {
            unreachable!()
        };
        let Some(error) = connection.error.take_if(|error| is_disk_failure(error)) else {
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
        if matches!(state, State::Ready(connection)
            if connection.error.as_ref().is_some_and(is_disk_failure))
        {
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
            Some(error) if is_disk_failure(&error) => Err(error),
            earlier => match (checkpoint(&connection.db, sql), earlier) {
                (Err(Error::CheckpointBusy), Some(error)) => Err(error),
                (result, _) => result,
            },
        });
        if result.as_ref().is_err_and(is_disk_failure) {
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

/// Whether the disk may have lost a page. A full disk refuses one and loses none.
fn is_disk_failure(error: &Error) -> bool {
    matches!(error, Error::Sqlite(rusqlite::Error::SqliteFailure(error, _))
        if error.code == ErrorCode::SystemIoFailure)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binding::Store;
    use rusqlite::ffi;
    use std::time::Duration;

    #[test]
    fn t_store_33_only_a_failure_of_the_disk_in_a_background_copy_refuses_writes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("space")).unwrap();
        let checkpointer = store.checkpointer().unwrap();
        let ended_with = |code| {
            let error = rusqlite::Error::SqliteFailure(ffi::Error::new(code), None);
            let connection = checkpointer.with_connection(|connection| {
                connection.error = Some(Error::Sqlite(error));
                Ok(())
            });
            connection.unwrap();
        };
        ended_with(ffi::SQLITE_FULL);
        checkpointer.check().unwrap();
        checkpointer.backfill().unwrap();
        ended_with(ffi::SQLITE_IOERR_FSYNC);
        assert!(matches!(checkpointer.check(), Err(Error::Sqlite(_))));
        for _ in 0..2 {
            let refused = checkpointer.check();
            assert!(matches!(refused, Err(Error::CheckpointClosed)));
            assert!(checkpointer.backfill().is_err());
        }
    }

    #[test]
    fn a_checkpoint_that_an_open_reader_stops_reports_busy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space");
        let store = Store::open(&path).unwrap();
        let open = || Database::open(&path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
        let (writer, reader) = (open(), open());
        writer.db.busy_timeout(Duration::ZERO).unwrap();
        let count = "SELECT count(*) FROM sqlite_schema";
        reader.db.execute_batch("BEGIN").unwrap();
        let read = reader.db.query_row(count, [], |row| row.get::<_, i64>(0));
        read.unwrap();
        writer.db.execute_batch("CREATE TABLE later(id)").unwrap();
        let truncate = || checkpoint(&writer, "PRAGMA wal_checkpoint(TRUNCATE)");
        assert!(matches!(truncate(), Err(Error::CheckpointBusy)));
        reader.db.execute_batch("COMMIT").unwrap();
        truncate().unwrap();
        drop(store);
    }
}
