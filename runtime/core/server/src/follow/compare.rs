//! Compiles the bundle that came with an installed release and compares the
//! result with the release's plan (LIFE-97). A release is installed without
//! waiting for this, and a difference changes nothing: the publisher may have
//! used another compiler version.

use super::*;
use crate::{
    auth::log_error,
    compile::{CompileError, CompilePool},
    source::{FromSource, compiled_plan},
};
use commonfabric_core_exec::space_instance::Saved;
use tokio::sync::OnceCell;

/// How often a compile may fail to finish before the server gives up on a
/// release until it restarts, and how long it waits after the first failure.
const ATTEMPTS: u32 = 3;
const RETRY: Duration = Duration::from_secs(30);

/// The compiler that compiles stored bundles again. The server owns it, and
/// where it has none, no bundle is compiled again.
pub(super) struct Compiler {
    pool: Weak<CompilePool>,
    /// Held during a compile, which leaves the pool's other workers to users.
    turn: Semaphore,
    /// Only one background compile can queue ahead of a refused plan.
    later: Semaphore,
}

impl Compiler {
    pub(super) fn new(pool: Weak<CompilePool>) -> Self {
        Self {
            pool,
            turn: Semaphore::new(1),
            later: Semaphore::new(1),
        }
    }

    pub(super) fn pool(&self) -> Option<Arc<CompilePool>> {
        self.pool.upgrade()
    }

    /// Waits for the turn to compile. Of the compiles that are not `urgent`,
    /// at most one is in front of an urgent one that comes later.
    pub(super) async fn turn(
        &self,
        urgent: bool,
    ) -> Result<tokio::sync::SemaphorePermit<'_>, tokio::sync::AcquireError> {
        let _later = match urgent {
            true => None,
            false => Some(self.later.acquire().await?),
        };
        self.turn.acquire().await
    }
}

/// For a plan and a bundle, what this server's compiler gives if that is the
/// plan. Spaces that run one release share the entry. It ends with the process,
/// so another build compares again.
pub(super) type Compared = Mutex<Cache<(Hash, Hash), Arc<OnceCell<Option<FromSource>>>, 128>>;

/// Why a comparison could not reach its space.
enum Stopped {
    /// The space is parked or runs another release, and starts again itself.
    Gone,
    /// The gate refused the space and may admit it later.
    Refused,
    Failed(Box<dyn std::error::Error + Send + Sync>),
}

/// Starts to compare each release that an awake space runs and that is still
/// to be compared. Never fails, because a space works the same without it.
pub(super) fn start(dir: &Arc<Shared>, live: &mut Live) {
    let Some(rt) = dir.following.runtime.get() else {
        return;
    };
    let Some(pool) = rt.compiler.pool.upgrade() else {
        return;
    };
    let space = live.core.space_id();
    let releases = live.core.running_with_source().collect::<Vec<_>>();
    for release in releases {
        let seen = live
            .application
            .compared
            .insert(release.lineage, release.revision);
        if seen == Some(release.revision) {
            continue;
        }
        let wanted = || -> HostResult<bool> {
            Ok(live.core.uncompared_release(&release)?
                && (pool.is_isolated() || !from_peer(rt, live, release.lineage)?))
        };
        match wanted() {
            Ok(false) => {}
            Ok(true) => {
                dir.tasks
                    .spawn_on(run(dir.clone(), space, release), &rt.handle);
            }
            Err(error) => log_error("Reading a release's source failed", error),
        }
    }
}

/// Returns true if the bundle may have been written on another server. A
/// compile in this process needs an operator who trusts it (SERVER-50). A
/// follow that has ended counts too, because its release can still run.
pub(super) fn from_peer(rt: &Runtime, live: &Live, lineage: LineageId) -> HostResult<bool> {
    let follows = live.core.store().list_follows()?;
    Ok(follows
        .iter()
        .filter(|f| f.target.lineage == lineage.0)
        .any(|f| rt.config.is_peer_source(f.target.source_space)))
}

/// Waits for a space's turn and runs `work` if the space is still awake.
async fn with_space<T: Send + 'static>(
    dir: &Arc<Shared>,
    space: SpaceId,
    work: impl FnOnce(&mut Live) -> HostResult<T> + Send + 'static,
) -> Result<T, Stopped> {
    let mut turn = dir.turn(space).await.map_err(|_| Stopped::Refused)?;
    dir.tasks
        .spawn_blocking(move || match turn.slot.live.as_mut() {
            Some(live) => work(live).map_err(Stopped::Failed),
            None => Err(Stopped::Gone),
        })
        .await
        .unwrap_or_else(|error| Err(Stopped::Failed(error.into())))
}

async fn run(dir: Arc<Shared>, space: SpaceId, release: Saved) {
    let stop = dir.stop.clone();
    let work = async {
        loop {
            let changed = dir.gate_changed(space);
            match compare(&dir, space, release).await {
                Ok(()) | Err(Stopped::Gone) => return,
                Err(Stopped::Refused) => changed.await,
                Err(Stopped::Failed(error)) => {
                    return log_error("Comparing a release with its source failed", error);
                }
            }
        }
    };
    tokio::select! {
        _ = stop.cancelled() => {}
        _ = work => {}
    }
}

/// Compiles one release and records the compiler if it gives the release's
/// plan. The functions that a policy of the plan names have evidence from then
/// on.
async fn compare(dir: &Arc<Shared>, space: SpaceId, release: Saved) -> Result<(), Stopped> {
    let (plan, Some(bundle)) = (release.plan_hash, release.bundle_id) else {
        return Ok(());
    };
    let result = {
        let mut compared = dir.following.compared.lock().unwrap();
        match compared.get(&(plan.0, bundle)) {
            Some(result) => result.clone(),
            None => {
                let result = Arc::<OnceCell<_>>::default();
                compared.insert((plan.0, bundle), result.clone());
                result
            }
        }
    };
    let compiled = result
        .get_or_try_init(|| async {
            let read = move |live: &mut Live| Ok(live.core.installed_source(plan)?);
            let source = with_space(dir, space, read).await?;
            let source = source.filter(|source| source.bundle_hash == bundle);
            let source = source.ok_or(Stopped::Gone)?;
            Ok::<_, Stopped>(compile(dir.following.runtime(), &source, plan).await)
        })
        .await?;
    if let Some(FromSource { version, linked }) = compiled.clone() {
        let record = move |live: &mut Live| {
            live.core.record_compiler(plan, &linked, bundle, &version)?;
            live.application.plans.gains_evidence(live.core.store())
        };
        if with_space(dir, space, record).await? {
            reload(dir, space, release).await?;
        }
        #[cfg(test)]
        dir.following.compiler_changed.notify_waiters();
    }
    Ok(())
}

/// Makes the pages of a space use new copies of its plans. As after an
/// installation, a browser can have to connect again.
async fn reload(dir: &Arc<Shared>, space: SpaceId, release: Saved) -> Result<(), Stopped> {
    let turn = dir.turn(space).await.map_err(|_| Stopped::Refused)?;
    let reloaded = recompile::in_turn(dir, turn, release, |live| {
        live.publication_changed(true)?;
        Ok(Some(()))
    });
    if reloaded.await.map_err(Stopped::Failed)?.is_some() {
        let shared = dir.clone();
        let announce = move || shared.invalidate_home(space);
        let announced = dir.tasks.spawn_blocking(announce).await;
        announced.map_err(|error| Stopped::Failed(error.into()))?;
        dir.deliver_once_admitted(space);
    }
    Ok(())
}

/// Returns what this server's compiler gives from `source` if that is `plan`.
async fn compile(rt: &Runtime, source: &StoredSourceBundle, plan: PlanHash) -> Option<FromSource> {
    let server = PrincipalId(rt.key.did().digest());
    let mut failures = 0;
    loop {
        let turn = rt.compiler.turn(false).await.ok()?;
        let pool = rt.compiler.pool.upgrade()?;
        let result = compiled_plan(&pool, server, source, plan).await;
        drop((pool, turn));
        let wait = match result {
            Ok(compiled) => return compiled,
            Err(CompileError::Busy { retry_after_ms }) => {
                Duration::from_millis(retry_after_ms).max(Duration::from_secs(1))
            }
            Err(error) => {
                failures += 1;
                log_error("Compiling a release's source failed", format!("{error:?}"));
                let limit = matches!(
                    error,
                    CompileError::Forbidden
                        | CompileError::InvalidRequest
                        | CompileError::SizeLimit
                );
                if limit || failures == ATTEMPTS {
                    return None;
                }
                RETRY * failures
            }
        };
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
#[path = "compare/tests.rs"]
pub(super) mod tests;
