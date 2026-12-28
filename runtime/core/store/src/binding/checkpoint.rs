//! Runs passive WAL checkpoints on a shared pool and drains them at high water.

#![forbid(unsafe_code)]

use std::{
    cell::{Cell, RefCell},
    path::Path,
    sync::{
        Arc, Mutex, Weak,
        mpsc::{self, Receiver, Sender, SyncSender, TryRecvError},
    },
    thread,
    time::Duration,
};

use rusqlite::{ErrorCode, OpenFlags};

use super::{
    Error, Result,
    connection::{BUSY_TIMEOUT, Database, Work},
};

pub(super) const CHECKPOINT_PAGES: u32 = 128;
pub(super) const BACKPRESSURE_PAGES: u32 = 512;
const WORKERS: usize = 2;

struct Connection {
    db: Database,
    /// Why the last passive checkpoint failed, until the store reads it.
    error: Option<Error>,
}

/// What to call when a checkpoint has ended, with whether it left almost nothing
/// of the log. `None` from then on. Only the job owns it, so a job that ends in a
/// panic drops the callbacks.
type Waiting = Mutex<Option<Vec<Ended>>>;
type Ended = Box<dyn FnOnce(bool) + Send>;

struct Job {
    connection: Box<Connection>,
    reply: SyncSender<Box<Connection>>,
    waiting: Arc<Waiting>,
    #[cfg(feature = "test-support")]
    hold: Arc<Hold>,
}

/// Whether a test keeps passive checkpoints of a space from starting.
#[cfg(feature = "test-support")]
#[derive(Default)]
struct Hold {
    held: Mutex<bool>,
    released: std::sync::Condvar,
}

/// Keeps passive checkpoints of a space from starting until it drops.
#[cfg(feature = "test-support")]
pub struct HeldCheckpoints(Arc<Hold>);

#[cfg(feature = "test-support")]
impl Drop for HeldCheckpoints {
    fn drop(&mut self) {
        *self.0.held.lock().expect("checkpoint hold") = false;
        self.0.released.notify_all();
    }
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
                    #[cfg(feature = "test-support")]
                    drop(
                        job.hold
                            .released
                            .wait_while(job.hold.held.lock().expect("checkpoint hold"), |held| {
                                *held
                            }),
                    );
                    let result = checkpoint(&job.connection.db, "PRAGMA wal_checkpoint(PASSIVE)");
                    let copied = matches!(result, Ok(left) if left < CHECKPOINT_PAGES as i32);
                    job.connection.error = result.err();
                    let waiting = job.waiting.lock().expect("checkpoint waiters").take();
                    let _ = job.reply.send(job.connection);
                    for ended in waiting.into_iter().flatten() {
                        // The connection is back with the store. A failing
                        // callback must leave the worker and other waiters alive.
                        let notify = std::panic::AssertUnwindSafe(|| ended(copied));
                        let _ = std::panic::catch_unwind(notify);
                    }
                }
            })?;
    }
    *pool = Some(sender.clone());
    Ok(sender)
}

enum State {
    Ready(Box<Connection>),
    Running(Receiver<Box<Connection>>, Weak<Waiting>),
}

pub(super) struct Checkpointer {
    queue: Sender<Job>,
    state: RefCell<State>,
    failed: Cell<bool>,
    #[cfg(feature = "test-support")]
    hold: Arc<Hold>,
}

#[cfg(feature = "test-support")]
impl super::Store {
    /// Counts callbacks still waiting for the passive checkpoint.
    pub fn log_waiters_for_test(&self) -> Result<usize> {
        let state = self.checkpointer()?.state.borrow();
        let State::Running(_, waiting) = &*state else {
            return Ok(0);
        };
        let Some(waiting) = waiting.upgrade() else {
            return Ok(0);
        };
        Ok(waiting
            .lock()
            .expect("checkpoint waiters")
            .as_ref()
            .map_or(0, Vec::len))
    }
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
            #[cfg(feature = "test-support")]
            hold: Default::default(),
        })
    }

    /// Fails once the disk has failed a checkpoint, and from then on (STORE-93).
    /// The store's connections can then keep outdated pages in memory, and a
    /// write would save them.
    pub(super) fn check(&self) -> Result<()> {
        if self.failed.get() {
            return Err(Error::CheckpointClosed);
        }
        // The next barrier reports a pool that has ended.
        if self.take_back().is_err() {
            return Ok(());
        }
        let mut state = self.state.borrow_mut();
        let State::Ready(connection) = &mut *state else {
            unreachable!()
        };
        let Some(error) = connection.error.take_if(|error| is_disk_failure(error)) else {
            return Ok(());
        };
        self.failed.set(true);
        Err(error)
    }

    /// Takes the connection back if the last passive checkpoint has ended.
    fn take_back(&self) -> std::result::Result<(), TryRecvError> {
        let mut state = self.state.borrow_mut();
        if let State::Running(receiver, _) = &*state {
            let connection = receiver.try_recv()?;
            *state = State::Ready(connection);
        }
        Ok(())
    }

    /// Whether a passive checkpoint is queued or running.
    pub(super) fn is_running(&self) -> bool {
        self.take_back() == Err(TryRecvError::Empty)
    }

    /// Coalesces requests while the connection is queued or in use.
    pub(super) fn passive(&self) {
        if self.take_back().is_ok() {
            self.start_passive(vec![]);
        }
    }

    /// Starts a passive checkpoint that calls `waiting` when it has ended.
    /// Returns them if it cannot start.
    fn start_passive(&self, waiting: Vec<Ended>) -> Vec<Ended> {
        let mut state = self.state.borrow_mut();
        if matches!(&*state, State::Ready(connection)
            if connection.error.as_ref().is_some_and(is_disk_failure))
        {
            return waiting;
        }
        let (reply, receiver) = mpsc::sync_channel(1);
        let waiting = Arc::new(Mutex::new(Some(waiting)));
        let running = State::Running(receiver, Arc::downgrade(&waiting));
        let State::Ready(connection) = std::mem::replace(&mut *state, running) else {
            unreachable!()
        };
        // A disconnected pool drops the reply sender, so the next barrier
        // reports CheckpointClosed without failing an already durable commit.
        let sent = self.queue.send(Job {
            connection,
            reply,
            waiting,
            #[cfg(feature = "test-support")]
            hold: self.hold.clone(),
        });
        let Err(mpsc::SendError(job)) = sent else {
            return vec![];
        };
        let waiting = job.waiting.lock().expect("checkpoint waiters").take();
        waiting.unwrap_or_default()
    }

    /// Calls `ended` with `false` when the running passive checkpoint has ended.
    /// Returns it if that has happened already.
    fn join_passive(&self, ended: Ended) -> Option<Ended> {
        let state = self.state.borrow();
        let State::Running(_, waiting) = &*state else {
            return Some(ended);
        };
        let Some(waiting) = waiting.upgrade() else {
            return Some(ended);
        };
        match &mut *waiting.lock().expect("checkpoint waiters") {
            Some(waiting) => waiting.push(Box::new(move |_| ended(false))),
            None => return Some(ended),
        }
        None
    }

    /// Requests a passive checkpoint, or uses the one that is queued or
    /// running. When it has ended, calls `ended` with whether less than one
    /// ordinary checkpoint is left to copy. One that was running does not
    /// count the commits since it started, so `ended` then gets `false`. Drops
    /// `ended` if the checkpoint panics.
    pub(super) fn passive_then(&self, ended: impl FnOnce(bool) + Send + 'static) {
        let ended: Ended = Box::new(ended);
        let left = match self.take_back() {
            Ok(()) => self.start_passive(vec![ended]),
            Err(_) => self.join_passive(ended).into_iter().collect(),
        };
        for ended in left {
            ended(false);
        }
    }

    #[cfg(feature = "test-support")]
    pub(super) fn hold(&self) -> HeldCheckpoints {
        *self.hold.held.lock().expect("checkpoint hold") = true;
        HeldCheckpoints(self.hold.clone())
    }

    /// Waits only for this store. Synchronous work uses its separate
    /// connection directly so a busy reader cannot tie up a pool worker.
    fn with_connection<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut state = self.state.borrow_mut();
        if let State::Running(receiver, _) = &*state {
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

    /// Fails at once if a connection that the read gate does not count keeps the
    /// log, such as that of a parked read.
    pub(super) fn truncate_at_once(&self) -> Result<()> {
        let wait = |time| {
            self.with_connection(|connection| connection.db.run(|db| Ok(db.busy_timeout(time)?)))
        };
        wait(Duration::ZERO)?;
        let result = self.truncate();
        wait(BUSY_TIMEOUT)?;
        result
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
                (result, _) => result.map(drop),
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
        if let State::Running(receiver, _) = self.state.get_mut() {
            let _ = receiver.recv();
        }
    }
}

/// Whether the disk may have lost a page. A full disk refuses one and loses none.
fn is_disk_failure(error: &Error) -> bool {
    matches!(error, Error::Sqlite(rusqlite::Error::SqliteFailure(error, _))
        if error.code == ErrorCode::SystemIoFailure)
}

/// Returns the number of frames that are left to copy.
fn checkpoint(db: &Database, sql: &str) -> Result<i32> {
    #[cfg(all(test, unix))]
    let _io = crate::crash_tests::io::Trace::checkpoint(&db.db);
    let results = db.query(sql, [], |row| {
        Ok((
            row.get::<_, i32>(0)?,
            row.get::<_, i32>(1)?,
            row.get::<_, i32>(2)?,
        ))
    })?;
    match results.as_slice() {
        &[(0, frames, copied)] => Ok(frames - copied),
        [(1, ..)] => Err(Error::CheckpointBusy),
        _ => Err(Error::Format("Unexpected WAL checkpoint result")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binding::Store;
    use rusqlite::ffi;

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
    fn a_panicking_callback_leaves_the_other_waiters_and_worker_alive() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("space")).unwrap();
        let checkpointer = store.checkpointer().unwrap();
        let (sender, receiver) = mpsc::channel();
        let waiting: Vec<Ended> = vec![
            Box::new(|_| panic!("failed checkpoint callback")),
            Box::new(move |_| sender.send(()).unwrap()),
        ];
        assert!(checkpointer.start_passive(waiting).is_empty());
        receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        checkpointer.backfill().unwrap();
    }

    /// A large event waits for this call, so it must come in every case.
    #[test]
    fn a_copy_of_the_log_that_cannot_run_says_so_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space");
        let _store = Store::open(&path).unwrap();
        let copied = |checkpointer: &Checkpointer| {
            let (sender, receiver) = mpsc::channel();
            checkpointer.passive_then(move |copied| sender.send(copied).unwrap());
            receiver.try_recv()
        };

        let failed = Checkpointer::start(&path, false).unwrap();
        let error = rusqlite::Error::SqliteFailure(ffi::Error::new(ffi::SQLITE_IOERR), None);
        let connection = failed.with_connection(|connection| {
            connection.error = Some(Error::Sqlite(error));
            Ok(())
        });
        connection.unwrap();
        assert_eq!(copied(&failed), Ok(false));

        // The first call finds that the workers have ended, and the second that
        // the first one has not got its connection back.
        let mut ended = Checkpointer::start(&path, false).unwrap();
        ended.queue = mpsc::channel().0;
        assert_eq!(copied(&ended), Ok(false));
        assert_eq!(copied(&ended), Ok(false));

        // A worker has told all who waited, but has not given back the connection.
        let (_reply, receiver) = mpsc::sync_channel(1);
        let told = Arc::new(Mutex::new(None));
        *ended.state.borrow_mut() = State::Running(receiver, Arc::downgrade(&told));
        assert_eq!(copied(&ended), Ok(false));
    }

    #[test]
    fn a_checkpoint_reports_a_busy_log_and_an_unknown_answer() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(
            &dir.path().join("space"),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .unwrap();
        assert_eq!(checkpoint(&db, "SELECT 0, 5, 3").unwrap(), 2);
        let busy = checkpoint(&db, "SELECT 1, 5, 3");
        assert!(matches!(busy, Err(Error::CheckpointBusy)));
        let unknown = checkpoint(&db, "SELECT 2, 5, 3");
        assert!(matches!(unknown, Err(Error::Format(_))));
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
