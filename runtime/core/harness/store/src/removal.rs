//! Closed session removal (RUN-20). The transaction that removes the
//! records leaves a durable list of directories to finish after a crash.

use std::{collections::BTreeSet, fs, path::Path};

use harness_records::{SessionId, SessionRemoval, SessionStatus, Stamp};
use rusqlite::Connection;
use tokio::sync::oneshot;

use crate::{Command, Store, StoreError, checked, encode, lock};

fn discard(root: &Path, session: &SessionId) -> Result<(), StoreError> {
    let path = root.join(checked(session)?);
    match fs::remove_dir_all(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Runs under the store lock before the writer starts.
pub(super) fn finish(connection: &Connection, root: &Path) -> Result<(), StoreError> {
    let mut pending = connection.prepare("SELECT id FROM removal WHERE pending = 1")?;
    for session in pending.query_map([], |row| row.get::<_, String>(0))? {
        discard(root, &SessionId(session?))?;
    }
    connection.execute("UPDATE removal SET pending = 0 WHERE pending = 1", [])?;
    Ok(())
}

impl Store {
    /// Remove a closed root and its children after any required export.
    /// A child is retained for the lifetime of its parent's records.
    pub async fn remove_closed(&self, removal: SessionRemoval) -> Result<(), StoreError> {
        let root = self
            .session(&removal.session)?
            .ok_or_else(|| StoreError::UnknownSession(removal.session.clone()))?;
        if root.status != SessionStatus::Closed || root.snapshot.parent.is_some() {
            return Err(StoreError::Failed(
                "Only a closed root session can be removed.".into(),
            ));
        }
        let mut rows = Vec::new();
        let mut ids = BTreeSet::new();
        let mut pending = vec![removal];
        while let Some(event) = pending.pop() {
            let session = &event.session;
            if !ids.insert(session.clone()) {
                return Err(StoreError::Failed(
                    "A session is its own descendant.".into(),
                ));
            }
            for child in self.children(session)? {
                checked(&child)?;
                pending.push(SessionRemoval {
                    schema: Stamp::current(),
                    exported_to: event
                        .exported_to
                        .as_ref()
                        .map(|path| format!("{path}/children/{child}")),
                    removed: event.removed,
                    session: child,
                });
            }
            rows.push((
                checked(session)?.to_owned(),
                self.number(session)?,
                encode(&event)?,
            ));
        }
        let (done, reply) = oneshot::channel();
        {
            // Appends, handle updates and file writes hold their tail lock
            // through enqueue. Take locks in session ID order so overlapping
            // removals agree on the order and unrelated sessions can write.
            let tails = self
                .inner
                .shared
                .tails
                .read()
                .unwrap_or_else(|e| e.into_inner());
            let mut tree = Vec::with_capacity(ids.len());
            for id in &ids {
                let tail = tails
                    .get(id.as_str())
                    .ok_or_else(|| StoreError::UnknownSession(id.clone()))?;
                let tail = lock(tail);
                if tail.removing {
                    return Err(StoreError::UnknownSession(id.clone()));
                }
                tree.push(tail);
            }
            for tail in &mut tree {
                tail.removing = true;
            }
            self.send(Command::Remove { rows, done })?;
        }
        self.reply(reply).await?;
        for session in &ids {
            discard(self.root(), session)?;
        }
        let (done, reply) = oneshot::channel();
        self.send(Command::RemovedFiles {
            ids: ids.into_iter().map(|id| id.0).collect(),
            done,
        })?;
        self.reply(reply).await
    }
}
