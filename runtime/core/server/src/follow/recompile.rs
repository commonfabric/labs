//! Compiles the stored bundle of a plan again that this server refuses or that
//! is outdated, and installs the result (LIFE-99). The space is open meanwhile.
//! Only the instances of a refused plan are unavailable (LIFE-98).

use super::*;
use crate::{
    auth::{hex, log_error},
    compile::CompileError,
    directory::{create::Turn, source::emitted},
    source::stored_request,
};
use commonfabric_core_compiler::{CompileRequest, CompiledPlan, VERSION, is_older};
use commonfabric_core_exec::space_instance::{Recompile, Saved};

/// Raise this when a try that failed can succeed with the same compiler
/// version, for example after a change of what an install accepts.
const RULES: u32 = 1;

/// A compile can end without an answer, because the server is overloaded or
/// the source stops the compiler. It starts again after a short wait. After
/// this many starts, a day has to pass before each further one.
const STARTS: u64 = 3;
const RETRY: Duration = Duration::from_secs(30);
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Names what decides how a try ends.
fn build() -> String {
    format!("{VERSION}.{RULES}")
}

/// Starts to replace each running plan that was found refused or outdated since
/// the last call.
pub(in crate::directory) fn start(dir: &Arc<Shared>, live: &mut Live) {
    // The plans stay in their list until the server can compile.
    let Some(rt) = dir.following.runtime.get() else {
        return;
    };
    let found = live.application.plans.take_unreplaced();
    let running = live.core.running_with_source();
    let running = running.filter(|r| found.contains(&r.plan_hash));
    for running in running.collect::<Vec<_>>() {
        match wanted(rt, live, &running) {
            Ok(false) => {}
            Ok(true) => {
                let job = run(dir.clone(), live.core.space_id(), running);
                dir.tasks.spawn_on(job, &rt.handle);
            }
            Err(error) => log_error("Reading the source of a plan failed", error),
        }
    }
}

/// Returns true if this server may compile the source of `running` again and
/// does not know yet that it gives no plan the space can run.
fn wanted(rt: &Runtime, live: &Live, running: &Saved) -> HostResult<bool> {
    let Some(pool) = rt.compiler.pool() else {
        return Ok(false);
    };
    let source = live.core.installed_source(running.plan_hash)?;
    let Some(source) = source.filter(|s| Some(s.bundle_hash) == running.bundle_id) else {
        return Ok(false);
    };
    let refused = live.application.plans.refusal(running.plan_hash).is_some();
    if !is_older(&source.compiler_version, &VERSION.to_string()) {
        if refused {
            let plan = format!("Plan {} stays refused", hex(&running.plan_hash.0));
            log_error(&plan, "it is not known to come from an older compiler");
        }
        return Ok(false);
    }
    // An owner can go back to an outdated plan, because it still runs.
    Ok((refused || !live.core.replaced_by_host(running))
        && due(&last(live, running)?)
        && (pool.is_isolated() || !compare::from_peer(rt, live, running.lineage)?))
}

/// Returns the last try of this build, or one that has not started.
fn last(live: &Live, running: &Saved) -> HostResult<Recompile> {
    let last = live.core.recompile(running.lineage)?;
    let last = last.filter(|last| last.build == build());
    Ok(last.unwrap_or_else(|| Recompile {
        plan: running.plan_hash,
        build: build(),
        starts: 0,
        time_ms: 0,
        refused: None,
    }))
}

/// Whether another compile can start now.
fn due(last: &Recompile) -> bool {
    let wait = if last.starts < STARTS { 0 } else { DAY_MS };
    last.refused.is_none() && last.time_ms.saturating_add(wait) <= now() as i64
}

/// Runs `work` in the space's turn if the space is awake and the lineage still
/// runs the version `running`.
async fn in_turn<T: Send + 'static>(
    dir: &Shared,
    mut turn: Turn,
    running: Saved,
    work: impl FnOnce(&mut Live) -> HostResult<Option<T>> + Send + 'static,
) -> HostResult<Option<T>> {
    dir.tasks
        .spawn_blocking(move || {
            let live = turn.slot.live.as_mut();
            let live = live.filter(|l| l.core.running(running.lineage) == Some(running));
            let result = live.map_or(Ok(None), |live| work(live));
            if let Err(error) = &result {
                turn.slot.fence(&**error);
            }
            result
        })
        .await?
}

async fn run(dir: Arc<Shared>, space: SpaceId, running: Saved) {
    // A space with a lease does not go to sleep.
    let _lease = dir.lease(space);
    let stop = dir.stop.clone();
    if let Some(Err(error)) = stop
        .run_until_cancelled(replace(&dir, space, running))
        .await
    {
        log_error("Compiling an installed plan again failed", error);
    }
}

async fn replace(dir: &Arc<Shared>, space: SpaceId, running: Saved) -> HostResult<()> {
    let rt = dir.following.runtime();
    let compiled = loop {
        let permit = rt.compiler.turn().await?;
        let Ok(turn) = dir.turn(space).await else {
            // Other spaces can compile until the gate admits this one.
            drop(permit);
            match dir.turn_once_admitted(space).await {
                Some(_) => continue,
                None => return Ok(()),
            }
        };
        let begun = in_turn(dir, turn, running, move |live| begin(live, &running));
        let Some((request, before)) = begun.await? else {
            return Ok(());
        };
        let compiled = compile(rt, request).await;
        drop(permit);
        match compiled {
            Ok(compiled) => break compiled,
            Err(CompileError::Busy { retry_after_ms }) => {
                // The compile did not start.
                let Some(turn) = dir.turn_once_admitted(space).await else {
                    return Ok(());
                };
                let undo = in_turn(dir, turn, running, move |live| {
                    live.core.record_recompile(running.lineage, &before)?;
                    Ok(Some(()))
                });
                undo.await?;
                let wait = Duration::from_millis(retry_after_ms);
                tokio::time::sleep(wait.max(Duration::from_secs(1))).await;
            }
            Err(CompileError::Forbidden | CompileError::InvalidRequest) => {
                break Err("The compiler does not accept the stored source".into());
            }
            Err(CompileError::SizeLimit) => {
                break Err("The source is too large to compile".into());
            }
            Err(
                CompileError::Timeout | CompileError::MemoryLimit | CompileError::CompilerFailed,
            ) => tokio::time::sleep(RETRY).await,
        }
    };
    let Some(turn) = dir.turn_once_admitted(space).await else {
        return Ok(());
    };
    let installed = in_turn(dir, turn, running, move |live| {
        finish(live, running, compiled)
    });
    if installed.await?.is_some() {
        let shared = dir.clone();
        let announce = move || shared.invalidate_home(space);
        dir.tasks.spawn_blocking(announce).await?;
        dir.deliver_once_admitted(space);
    }
    Ok(())
}

/// Counts a start. Returns what to compile and the entry from before, or
/// nothing where no compile is due.
fn begin(live: &mut Live, running: &Saved) -> HostResult<Option<(CompileRequest, Recompile)>> {
    let before = last(live, running)?;
    if !due(&before) {
        return Ok(None);
    }
    let source = live.core.installed_source(running.plan_hash)?;
    let source = source.ok_or("Missing source of a running plan")?;
    let request = stored_request(&source).ok();
    let mut entry = before.clone();
    entry.time_ms = now() as i64;
    match request {
        Some(_) => entry.starts += 1,
        None => entry.refused = Some("The stored source has no lock".into()),
    }
    live.core.record_recompile(running.lineage, &entry)?;
    Ok(request.map(|request| (request, before)))
}

type Compiled = Result<(CompileRequest, Box<CompiledPlan>), String>;

async fn compile(rt: &Runtime, request: CompileRequest) -> Result<Compiled, CompileError> {
    let pool = rt.compiler.pool().ok_or(CompileError::Forbidden)?;
    let server = PrincipalId(rt.key.did().digest());
    let frame = request.encode().map_err(|_| CompileError::InvalidRequest)?;
    let compiled = pool.submit_with(server, &frame, false, |request, response| {
        Ok(emitted(&request, response).map(|plan| (request, plan)))
    })?;
    compiled.await.map_err(|_| CompileError::CompilerFailed)?
}

/// Installs the new plan, or records why there is none.
fn finish(live: &mut Live, running: Saved, compiled: Compiled) -> HostResult<Option<()>> {
    let installed = match compiled {
        Ok((request, plan)) => live.install_recompiled(running, request, plan)?,
        Err(reason) => Err(reason),
    };
    let plan = format!("Plan {}", hex(&running.plan_hash.0));
    match installed {
        Ok(new) => {
            log_error(&plan, format!("replaced by {}", hex(&new.plan_hash.0)));
            live.publication_changed(true)?;
            Ok(Some(()))
        }
        Err(reason) => {
            // The reason can quote the source, so only the space keeps it.
            log_error(
                &plan,
                "stays as it is: its source gives no plan to replace it",
            );
            let mut entry = last(live, &running)?;
            entry.refused = Some(reason);
            live.core.record_recompile(running.lineage, &entry)?;
            Ok(None)
        }
    }
}
