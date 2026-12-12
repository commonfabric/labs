//! Runs checkpoints on a separate connection, with backpressure at high water.

#![forbid(unsafe_code)]

use std::{
    path::Path,
    sync::mpsc::{self, SyncSender, TrySendError},
    thread::{self, JoinHandle},
};

use rusqlite::OpenFlags;

use super::{
    Error, Result,
    connection::{Database, Work},
};

pub(super) const CHECKPOINT_PAGES: u32 = 128;
pub(super) const BACKPRESSURE_PAGES: u32 = 512;

enum Request {
    Passive,
    Reset {
        truncate: bool,
        reply: SyncSender<Result<()>>,
    },
    Work(SyncSender<Work>),
}

pub(super) struct Checkpointer {
    sender: Option<SyncSender<Request>>,
    worker: Option<JoinHandle<()>>,
}

impl Checkpointer {
    pub(super) fn start(path: &Path, managed: bool) -> Result<Self> {
        let db = Database::open(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        if managed {
            db.keep_wal_on_close()?;
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        #[cfg(all(test, unix))]
        crate::park::fault::wake("checkpoint worker startup")?;
        let worker = thread::Builder::new()
            .name("cf-store-checkpoint".into())
            .spawn(move || {
                let mut error = None;
                while let Ok(request) = receiver.recv() {
                    match request {
                        Request::Passive => {
                            if let Err(fault) = checkpoint(&db, "PRAGMA wal_checkpoint(PASSIVE)") {
                                error = Some(fault);
                            }
                        }
                        Request::Work(reply) => {
                            let _ = reply.send(db.take_work());
                        }
                        Request::Reset { truncate, reply } => {
                            let sql = if truncate {
                                "PRAGMA wal_checkpoint(TRUNCATE)"
                            } else {
                                "PRAGMA wal_checkpoint(RESTART)"
                            };
                            let result = checkpoint(&db, sql);
                            // A successful truncate also recovers from a previous
                            // passive checkpoint error.
                            let result = match (result, error.take()) {
                                (Err(Error::CheckpointBusy), Some(error)) => Err(error),
                                (result, _) => result,
                            };
                            let _ = reply.send(result);
                        }
                    }
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            worker: Some(worker),
        })
    }

    pub(super) fn passive(&self) {
        match self
            .sender
            .as_ref()
            .expect("live checkpoint worker")
            .try_send(Request::Passive)
        {
            Ok(()) | Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {}
        }
    }

    pub(super) fn take_work(&self) -> Result<Work> {
        let (sender, receiver) = mpsc::sync_channel(1);
        self.sender
            .as_ref()
            .expect("live checkpoint worker")
            .send(Request::Work(sender))
            .map_err(|_| Error::CheckpointClosed)?;
        receiver.recv().map_err(|_| Error::CheckpointClosed)
    }

    pub(super) fn truncate(&self) -> Result<()> {
        self.reset(true)
    }

    pub(super) fn restart(&self) -> Result<()> {
        self.reset(false)
    }

    fn reset(&self, truncate: bool) -> Result<()> {
        let (sender, receiver) = mpsc::sync_channel(1);
        self.sender
            .as_ref()
            .expect("live checkpoint worker")
            .send(Request::Reset {
                truncate,
                reply: sender,
            })
            .map_err(|_| Error::CheckpointClosed)?;
        receiver.recv().map_err(|_| Error::CheckpointClosed)?
    }
}

impl Drop for Checkpointer {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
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
