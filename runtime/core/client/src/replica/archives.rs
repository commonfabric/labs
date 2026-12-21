//! Use the live export's plan hash to select an immutable executable.
//! A busy reader, a missing import or a rejected plan means a normal first.
use super::*;
use crate::EngineMount;
use commonfabric_core_abi::{Core, VerifiedArchive};

impl Replica {
    pub(crate) fn archive_mount(&self, client: &Client, mount: &EngineMount, core: &Core) {
        if !self.locally_retired()
            && let Ok(permit) = self.archive.clone().try_acquire_owned()
            && let Some((hash, bytes)) = core.native_archive(mount.id())
            && client.check_guest_mount(mount, hash).is_ok()
        {
            let _ = self.writer.try_send(Work::Archive(hash, bytes, permit));
        }
    }

    pub(crate) async fn verified_archive(
        &self,
        root: Id,
        cache_wait: std::time::Duration,
    ) -> Option<VerifiedArchive> {
        let permit = self.archive.clone().try_acquire_owned().ok()?;
        let source = self.clone();
        let job = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let bytes = source.database().ok()?.load_archive(root).ok()??;
            let verified = VerifiedArchive::verify(root, &bytes)?;
            (!source.is_invalid()).then_some(verified)
        });
        tokio::time::timeout(cache_wait, job).await.ok()?.ok()?
    }
}
