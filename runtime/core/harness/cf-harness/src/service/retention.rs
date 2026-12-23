//! Apply the configured age to the close event. A failed export keeps all
//! records for a later attempt. No timer is needed for an open session.

use std::{sync::Arc, time::Duration};

use harness_loop::Clock;
use harness_records::{EventBody, SessionId, SessionRemoval, SessionStatus, Stamp};

use super::{Service, SystemClock};
use crate::{export, private};

impl Service {
    /// Catch up after downtime before serving requests (RUN-20).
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
            let held = self
                .store
                .session(&id)
                .map_err(|e| e.to_string())?
                .ok_or("Missing closed session")?;
            let last = self
                .store
                .events(&id, held.next_position.saturating_sub(1), 1)
                .map_err(|e| e.to_string())?;
            let Some(closed) = last
                .first()
                .filter(|e| matches!(e.body, EventBody::SessionClosed(_)))
            else {
                return Err("Closed session has no close event.".into());
            };
            let left = closed
                .time
                .0
                .saturating_add(policy.age_ms)
                .saturating_sub(now);
            if left == 0 {
                let slot = self.slot(&id);
                let _lock = slot.lifecycle.lock().await;
                self.remove_locked(&id).await?;
            } else {
                self.expire_after(id, left);
            }
        }
        Ok(())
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
            if let Some(service) = service.upgrade()
                && let Err(error) = service.expire(id).await
            {
                eprintln!("cf-harness: session removal failed: {error}");
            }
        });
    }

    async fn expire(&self, id: SessionId) -> Result<(), String> {
        let slot = self.slot(&id);
        let _lock = slot.lifecycle.lock().await;
        self.expire_locked(&id).await
    }

    pub(super) async fn expire_locked(&self, id: &SessionId) -> Result<(), String> {
        self.remove_locked(id).await?;
        self.sweep_skills();
        Ok(())
    }

    async fn remove_locked(&self, id: &SessionId) -> Result<(), String> {
        let exported_to =
            if let Some(root) = self.retention.as_ref().and_then(|r| r.export_root.as_ref()) {
                let root = root.canonicalize().map_err(|e| e.to_string())?;
                if root.starts_with(
                    self.store
                        .root()
                        .canonicalize()
                        .map_err(|e| e.to_string())?,
                ) {
                    return Err("Retention exports must be outside the store.".into());
                }
                let path = root.join(format!("{id}-{}", private::random_hexadecimal::<8>()?));
                let session = self
                    .store
                    .session(id)
                    .map_err(|e| e.to_string())?
                    .ok_or("Missing closed session")?;
                let signer = export::signing_key(&session.salt).did().to_string();
                export::write(&self.store, id, &path)?;
                let archive = harness_audit::audit(&path, Some(&signer)).map_err(str::to_owned)?;
                if archive.session != *id {
                    return Err("Archive names another session.".into());
                }
                Some(path.to_str().ok_or("Export path is not text")?.to_owned())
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
