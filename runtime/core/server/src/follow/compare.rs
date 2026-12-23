//! Compiles the bundle that came with an installed release and compares the
//! result with the release's plan (LIFE-97). A release is installed without
//! waiting for this, and a difference changes nothing: the publisher may have
//! used another compiler version.

use super::*;
use crate::{
    compile::{CompileError, CompilePool},
    directory::create::Turn,
    source::compiled_plan,
};
use commonfabric_core_exec::space_instance::Saved;

/// An installed release whose source this server has not compiled yet.
#[derive(Clone, Copy)]
pub(super) struct Uncompared {
    pub(super) space: SpaceId,
    pub(super) release: Saved,
}

/// For a plan and a bundle, the version of this server's compiler if it gives
/// that plan from that bundle. Spaces that follow one release share the entry.
/// It ends with the process, so another build compares again.
pub(super) type Compared = tokio::sync::Mutex<Cache<(Hash, Hash), Option<String>, 128>>;

impl Mirror {
    /// Returns the release that a space runs if it is still to be compared.
    /// Each installation is returned once.
    pub(super) fn uncompared(&self, live: &Live) -> HostResult<Option<Uncompared>> {
        let lineage = LineageId(self.key.lineage);
        let Some(running) = live.core.running(lineage) else {
            return Ok(None);
        };
        let space = live.core.space_id();
        let seen = self
            .compared
            .lock()
            .unwrap()
            .insert(space, running.revision);
        if seen == Some(running.revision) {
            return Ok(None);
        }
        let release = live.core.uncompared_release(lineage)?;
        Ok(release.map(|release| Uncompared { space, release }))
    }
}

/// Runs `work` on a space that is awake and that the gate admits.
async fn with_space<T: Send + 'static>(
    dir: &Arc<Shared>,
    space: SpaceId,
    work: impl FnOnce(&mut Live) -> HostResult<T> + Send + 'static,
) -> HostResult<Option<T>> {
    let Ok(mut turn): Result<Turn, _> = dir.turn(space).await else {
        return Ok(None);
    };
    tokio::task::spawn_blocking(move || {
        let live = turn.slot.live.as_mut();
        live.map(|live| work(live)).transpose()
    })
    .await?
}

/// Compiles one release and records the compiler if it gives the release's
/// plan. Where the space was not reachable, its next refresh tries again.
pub(super) async fn run(dir: Arc<Shared>, mirror: Arc<Mirror>, item: Uncompared) {
    let stop = dir.stop.clone();
    let result = tokio::select! {
        _ = stop.cancelled() => return,
        result = compare(&dir, item) => result,
    };
    match result {
        Ok(true) => {}
        Ok(false) => {
            mirror.compared.lock().unwrap().remove(&item.space);
        }
        Err(error) => crate::auth::log_error("Release source comparison failed", error),
    }
}

/// Returns false if the space was parked or the gate refused it.
async fn compare(dir: &Arc<Shared>, item: Uncompared) -> HostResult<bool> {
    let Uncompared { space, release } = item;
    let Some(bundle) = release.bundle_id else {
        return Ok(true);
    };
    let plan = release.plan_hash;
    // Held during the compile, so the server compiles each release once and
    // leaves the pool's other workers to its users.
    let mut compared = dir.following.compared.lock().await;
    let version = match compared.get(&(plan.0, bundle)) {
        Some(version) => version.clone(),
        None => {
            let read = move |live: &mut Live| Ok(live.core.installed_source(plan)?);
            let Some(source) = with_space(dir, space, read).await? else {
                return Ok(false);
            };
            // Another release took this one's place.
            let Some(source) = source.filter(|s| s.bundle_hash == bundle) else {
                return Ok(true);
            };
            let rt = dir.following.runtime();
            let server = PrincipalId(rt.key.did().digest());
            let version = loop {
                let Some(pool) = rt.compiler.upgrade() else {
                    return Ok(true);
                };
                let result = compiled_plan(&pool, server, &source, plan).await;
                drop(pool);
                match result {
                    Err(CompileError::Busy { retry_after_ms }) => {
                        let wait = Duration::from_millis(retry_after_ms);
                        tokio::time::sleep(wait.max(Duration::from_secs(1))).await;
                    }
                    // The pool has logged a compile that did not finish.
                    result => break result.unwrap_or(None),
                }
            };
            compared.insert((plan.0, bundle), version.clone());
            version
        }
    };
    drop(compared);
    let Some(version) = version else {
        return Ok(true);
    };
    let record = move |live: &mut Live| Ok(live.core.record_compiler(release, &version)?);
    Ok(with_space(dir, space, record).await?.is_some())
}

pub(super) type Pool = Weak<CompilePool>;

#[cfg(test)]
#[path = "compare/tests.rs"]
mod tests;
