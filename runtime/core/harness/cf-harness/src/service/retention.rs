//! Apply the configured age to the close event. A failed export keeps all
//! records for a later attempt, and the other sessions are removed as usual.
//! No timer is needed for an open session.

use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use harness_loop::Clock;
use harness_records::{EventBody, SessionId, SessionRemoval, SessionStatus, Stamp};

use super::{Service, SystemClock};
use crate::{export, private};

impl Service {
    /// Catch up after downtime before serving requests (RUN-20). A session that
    /// cannot be removed is named and stays. An unusable export root concerns
    /// every session that is due, so the harness does not start with it.
    pub(crate) async fn retain(self: &Arc<Self>) -> Result<(), String> {
        let retained = self.retain_sessions().await;
        self.sweep_skills();
        retained
    }

    async fn retain_sessions(self: &Arc<Self>) -> Result<(), String> {
        let Some(policy) = &self.retention else {
            return Ok(());
        };
        let now = SystemClock.now().0;
        for listed in self.store.sessions().map_err(|e| e.to_string())? {
            if listed.parent.is_some() || listed.status != SessionStatus::Closed {
                continue;
            }
            let id = listed.id;
            self.sent.remove(&id);
            match self.closed_at(&id) {
                Ok(closed) => {
                    let left = closed.saturating_add(policy.age_ms).saturating_sub(now);
                    if left == 0 {
                        self.archive_root()?;
                        self.remove(&id).await;
                    } else {
                        self.expire_after(id, left);
                    }
                }
                Err(problem) => stays(&id, &problem),
            }
        }
        Ok(())
    }

    fn closed_at(&self, id: &SessionId) -> Result<u64, String> {
        let held = self
            .store
            .session(id)
            .map_err(|e| e.to_string())?
            .ok_or("Missing closed session")?;
        let last = self
            .store
            .events(id, held.next_position.saturating_sub(1), 1)
            .map_err(|e| e.to_string())?;
        last.first()
            .filter(|e| matches!(e.body, EventBody::SessionClosed(_)))
            .map(|closed| closed.time.0)
            .ok_or_else(|| "Closed session has no close event.".into())
    }

    /// Removes acquired skills that no session of the store still names. A
    /// failure keeps them for a later attempt and stops nothing.
    fn sweep_skills(&self) {
        let (home, work) = &self.skills;
        let swept = harness_skills::sweep(home, work, |session| {
            self.store
                .session(session)
                .map(|held| held.is_some())
                .map_err(std::io::Error::other)
        });
        if let Err(error) = swept {
            eprintln!("cf-harness: acquired skills were not removed: {error}");
        }
    }

    pub(super) fn expire_after(self: &Arc<Self>, id: SessionId, ms: u64) {
        let service = Arc::downgrade(self);
        self.spawn(async move {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            if let Some(service) = service.upgrade() {
                service.remove(&id).await;
                service.sweep_skills();
            }
        });
    }

    async fn remove(&self, id: &SessionId) {
        let slot = self.slot(id);
        let _lock = slot.lifecycle.lock().await;
        if let Err(problem) = self.remove_locked(id).await {
            stays(id, &problem);
        }
    }

    /// The directory for archives, which exists outside the store. `None` where
    /// sessions are removed without one.
    fn archive_root(&self) -> Result<Option<PathBuf>, String> {
        let Some(root) = self.retention.as_ref().and_then(|r| r.export_root.as_ref()) else {
            return Ok(None);
        };
        let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
        let store = self.store.root();
        let store = store.canonicalize().map_err(|e| failed(store, e))?;
        let root = root.canonicalize().map_err(|e| failed(root, e))?;
        let shown = root.display();
        if !root.is_dir() {
            return Err(format!("The export root {shown} is not a directory."));
        }
        if root.starts_with(store) {
            return Err(format!("The export root {shown} is inside the store."));
        }
        Ok(Some(root))
    }

    /// Writes the archive of a session at `path` and audits it.
    fn archive(&self, id: &SessionId, path: &Path) -> Result<String, String> {
        let session = self
            .store
            .session(id)
            .map_err(|e| e.to_string())?
            .ok_or("Missing closed session")?;
        let signer = export::signing_key(&session.salt).did().to_string();
        export::write(&self.store, id, path)?;
        let archive = harness_audit::audit(path, Some(&signer)).map_err(str::to_owned)?;
        if archive.session != *id {
            return Err("Archive names another session.".into());
        }
        Ok(path.to_str().ok_or("Export path is not text")?.to_owned())
    }

    pub(super) async fn expire_locked(&self, id: &SessionId) -> Result<(), String> {
        self.remove_locked(id).await?;
        self.sweep_skills();
        Ok(())
    }

    async fn remove_locked(&self, id: &SessionId) -> Result<(), String> {
        let exported_to = if let Some(root) = self.archive_root()? {
            let path = root.join(format!("{id}-{}", private::random_hexadecimal::<8>()?));
            // This fails where the name is taken, so a failed archive that is
            // removed below is always the one written here.
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let written =
                self.archive(id, &path)
                    .map_err(|problem| match fs::remove_dir_all(&path) {
                        Ok(()) => problem,
                        Err(e) => format!("{problem} {} is left over: {e}", path.display()),
                    });
            Some(written?)
        } else {
            None
        };
        self.store
            .remove_closed(SessionRemoval {
                schema: Stamp::current(),
                session: id.clone(),
                removed: SystemClock.now(),
                exported_to,
            })
            .await
            .map_err(|e| e.to_string())?;
        self.harness.forget(id).await;
        super::lock(&self.sessions).remove(id);
        Ok(())
    }
}

fn stays(id: &SessionId, problem: &str) {
    eprintln!("cf-harness: The closed session {id} stays in the store: {problem}");
}
