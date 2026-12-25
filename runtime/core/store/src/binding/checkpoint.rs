//! Runs passive WAL checkpoints on a shared pool and drains them at high water.

#![forbid(unsafe_code)]

use std::{
    cell::RefCell,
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
    error: Option<Error>,
}

/// What to call when a checkpoint has ended, with whether it left almost nothing
/// of the log. `None` from then on. Only the job owns it, so a job that ends in a
/// panic drops the callbacks.
type Waiting = Mutex<Option<Vec<Box<dyn FnOnce(bool) + Send>>>>;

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
                        ended(copied);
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
    #[cfg(feature = "test-support")]
    hold: Arc<Hold>,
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
            #[cfg(feature = "test-support")]
            hold: Default::default(),
        })
    }

    /// Coalesces requests while the connection is queued or in use.
    pub(super) fn passive(&self) {
        let mut state = self.state.borrow_mut();
        if let State::Running(receiver, _) = &*state {
            match receiver.try_recv() {
                Ok(connection) => *state = State::Ready(connection),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => return,
            }
        }
        let (reply, receiver) = mpsc::sync_channel(1);
        let waiting = Arc::new(Mutex::new(Some(vec![])));
        let running = State::Running(receiver, Arc::downgrade(&waiting));
        let State::Ready(connection) = std::mem::replace(&mut *state, running) else {
            unreachable!()
        };
        // A disconnected pool drops the reply sender, so the next barrier
        // reports CheckpointClosed without failing an already durable commit.
        let _ = self.queue.send(Job {
            connection,
            reply,
            waiting,
            #[cfg(feature = "test-support")]
            hold: self.hold.clone(),
        });
    }

    /// Requests a passive checkpoint, or uses the one that is queued or
    /// running. When it has ended, calls `ended` with whether less than one
    /// ordinary checkpoint is left to copy. Drops `ended` if the checkpoint
    /// panics.
    pub(super) fn passive_then(&self, ended: impl FnOnce(bool) + Send + 'static) {
        self.passive();
        let waiting = match &*self.state.borrow() {
            State::Running(_, waiting) => waiting.upgrade(),
            State::Ready(_) => None,
        };
        if let Some(waiting) = waiting
            && let Some(waiting) = &mut *waiting.lock().expect("checkpoint waiters")
        {
            waiting.push(Box::new(ended));
            return;
        }
        ended(false);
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

    pub(super) fn backfill(&self) -> Result<()> {
        self.reset("PRAGMA wal_checkpoint(PASSIVE)")
    }

    pub(super) fn restart(&self) -> Result<()> {
        self.reset("PRAGMA wal_checkpoint(RESTART)")
    }

    fn reset(&self, sql: &str) -> Result<()> {
        self.with_connection(|connection| {
            match (checkpoint(&connection.db, sql), connection.error.take()) {
                (Err(Error::CheckpointBusy), Some(error)) => Err(error),
                (result, _) => result.map(drop),
            }
        })
    }
}

impl Drop for Checkpointer {
    fn drop(&mut self) {
        if let State::Running(receiver, _) = self.state.get_mut() {
            let _ = receiver.recv();
        }
    }
}

/// Returns the number of frames that are left to copy.
fn checkpoint(db: &Database, sql: &str) -> Result<i32> {
    #[cfg(all(test, unix))]
    let _io = crate::crash_tests::io::Trace::checkpoint(&db.db);
    let results = db.query(sql, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    match results.as_slice() {
        &[(0, frames, copied)] => Ok(frames - copied),
        [(1, ..)] => Err(Error::CheckpointBusy),
        _ => Err(Error::Format("Unexpected WAL checkpoint result")),
    }
}
