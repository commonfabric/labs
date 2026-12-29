//! Compiles the stored bundle of a plan again that this server refuses, that is
//! outdated, or that lacks a fix for installed patterns, and installs the result
//! (LIFE-99). The space is open meanwhile.
//! Only the instances of a refused plan are unavailable (LIFE-98).

use super::*;
use crate::{
    auth::{hex, log_error},
    compile::CompileError,
    directory::{create::Turn, source::emitted},
    source::stored_request,
};
use commonfabric_core_compiler::{
    CompileRequest, CompiledPlan, VERSION, is_older, lacks_installed_fix, last_installed_fix,
};
use commonfabric_core_exec::space_instance::{Recompile, Saved};
use tokio::sync::OnceCell;

/// Raise this when a try that failed can succeed with the same compiler
/// version, for example after a change of what an install accepts.
const RULES: u32 = 1;

/// A try can end without a lasting result, because the source stops the
/// compiler or the rest of the space does not fit the plan yet. These are the
/// times until the next start after the first one, the second one and each
/// further one.
const WAITS: [Duration; 3] = [
    Duration::from_secs(60),
    Duration::from_secs(10 * 60),
    Duration::from_secs(24 * 60 * 60),
];

/// What the bundle of a plan gives, or why it gives no plan.
type Compiled = Result<(CompileRequest, Box<CompiledPlan>), String>;

/// The answers of this server's compiler, by plan and bundle. Spaces that run
/// one release share them.
pub(super) type Answers = Mutex<Cache<(Hash, Hash), Arc<OnceCell<Compiled>>, 8>>;

/// Why there is no answer from the compiler.
enum Stopped {
    /// The space is parked, or no compile is due for it.
    Gone,
    /// The gate refused the space and may admit it later.
    Refused,
    Unanswered(Option<Duration>),
    Failed(Box<dyn std::error::Error + Send + Sync>),
}

/// Names what decides how a try ends.
fn build() -> String {
    format!("{VERSION}.{RULES}")
}

/// Returns the running plans that lack a fix for installed patterns, when a
/// space opens. Leaves out a followed lineage, which gets the fix with its next
/// release. Also leaves out a plan for whose source a compiler with all fixes
/// gave the same plan, or one that the space does not take. So a compiler from
/// after an unrelated change does not try it again.
pub(in crate::directory) fn unfixed(live: &Live) -> BTreeSet<PlanHash> {
    let core = &live.core;
    let lacks_fix = |running: &Saved| -> HostResult<bool> {
        let version = core.compiler_version(running)?;
        Ok(version.is_some_and(|version| lacks_installed_fix(&version))
            && !core.recompile(running.lineage)?.is_some_and(has_all_fixes)
            && !core.store().is_lineage_followed(running.lineage.0)?)
    };
    let running = core.running_with_source().filter(|running| {
        lacks_fix(running).unwrap_or_else(|error| {
            log_error("Reading the compiler version of a plan failed", error);
            false
        })
    });
    running.map(|running| running.plan_hash).collect()
}

/// Whether `last` ended for good with a compiler that has every fix.
fn has_all_fixes(last: Recompile) -> bool {
    let version = last.build.strip_suffix(&format!(".{RULES}"));
    let version = version.and_then(|version| version.parse::<u32>().ok());
    last.refused.is_some() && version.is_some_and(|version| version >= last_installed_fix())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cause {
    Refused,
    Outdated,
    Unfixed,
}

/// Starts replacements for refused and outdated plans and their importers.
/// A listed fix applies only to the running plan whose compiler predates it.
pub(in crate::directory) fn start(dir: &Arc<Shared>, live: &mut Live) {
    // The plans stay in their list until the server can compile.
    let Some(rt) = dir.following.runtime.get() else {
        return;
    };
    let plans = &live.application.plans;
    let found = plans.take_unreplaced();
    let used = plans.take_unfixed();
    for running in live.core.running_with_source() {
        let hash = running.plan_hash;
        let cause = if !found.is_empty() && plans.reaches(hash, &found) {
            if plans.refusal(hash).is_some() {
                Cause::Refused
            } else {
                Cause::Outdated
            }
        } else if used.contains(&hash) {
            Cause::Unfixed
        } else {
            continue;
        };
        match wanted(dir, rt, live, &running, cause) {
            Ok(None) => {}
            Ok(Some(wait)) => {
                let job = run(dir.clone(), live.core.space_id(), running, cause, wait);
                dir.tasks.spawn_on(job, &rt.handle);
            }
            Err(error) => log_error("Reading the source of a plan failed", error),
        }
    }
}

/// Returns the time until this server can compile the source of `running`
/// again. Returns nothing where it may not, or where it knows that this gives
/// no plan the space can run.
fn wanted(
    dir: &Shared,
    rt: &Runtime,
    live: &Live,
    running: &Saved,
    cause: Cause,
) -> HostResult<Option<Duration>> {
    let Some(pool) = rt.compiler.pool() else {
        return Ok(None);
    };
    let source = live.core.installed_source(running.plan_hash)?;
    let Some(source) = source.filter(|s| Some(s.bundle_hash) == running.bundle_id) else {
        return Ok(None);
    };
    let refused = cause == Cause::Refused;
    if cause == Cause::Unfixed
        && (!lacks_installed_fix(&source.compiler_version)
            || live.core.store().is_lineage_followed(running.lineage.0)?)
    {
        return Ok(None);
    }
    let kept = |reason| {
        // A plan that lacks only a fix can stay for good, so the log would
        // repeat this each time the space opens.
        if cause != Cause::Unfixed {
            let plan = hex(&running.plan_hash.0);
            log_error(&format!("Plan {plan} is not compiled again"), reason);
        }
    };
    if !is_older(&source.compiler_version, &VERSION.to_string()) {
        if refused {
            kept("it is not known to come from an older compiler");
        }
        return Ok(None);
    }
    // A space can go back to an outdated plan, because it still runs. A
    // restored one first installs the releases that it lacks.
    if !refused && live.core.replaced_by_host(running)
        || stage::lacks_releases(live, running.lineage)?
        || !pool.is_isolated() && compare::from_peer(rt, live, running.lineage)?
    {
        return Ok(None);
    }
    // What names a plan by its hash would not apply to the new one, until
    // LABEL-126 is built.
    if dir.policy.names_plans() || dir.policy.supplied.proposals(running.plan_hash).is_some() {
        kept("this server has rules that name plans by their hashes");
        return Ok(None);
    }
    if keep_release(live, running, cause)? {
        return Ok(None);
    }
    Ok(wait(&last(live, running)?))
}

/// A reader can create a room from a published pattern while its publisher
/// runs the plan of a release. No room can run a refused plan (LIFE-99).
fn keep_release(live: &Live, running: &Saved, cause: Cause) -> HostResult<bool> {
    if live.application.plans.refusal(running.plan_hash).is_some() {
        return Ok(false);
    }
    let store = live.core.store();
    let mut actions = vec![];
    for record in store.list_release_statements(running.lineage.0)? {
        let signed = SignedStatement::decode_stored(&record.bytes)?;
        if let Statement::Publication(p) = signed.statement {
            actions.push((p.number, p.action));
        }
    }
    let offered = offers(actions, running.plan_hash.0);
    if offered && cause != Cause::Unfixed {
        let plan = format!("Plan {} stays as it is", hex(&running.plan_hash.0));
        log_error(&plan, "it still runs, and the space has released it");
    }
    Ok(offered)
}

/// Whether a release of `plan` is left after `actions`. The page that proposes
/// a room decides in the same way (`publishedRoot` in the shell).
fn offers(actions: Vec<(u64, Action)>, plan: Hash) -> bool {
    let mut release = None;
    for (number, action) in actions {
        match action {
            Action::Release { plan: released, .. } if released == plan => release = Some(number),
            Action::Retract { target, .. } if release == Some(target) => release = None,
            Action::Deprecate { .. } => release = None,
            _ => {}
        }
    }
    release.is_some()
}

/// Returns the last try of this build, or one that has not started.
fn last(live: &Live, running: &Saved) -> HostResult<Recompile> {
    let last = live.core.recompile(running.lineage)?;
    let last = last.filter(|last| last.build == build());
    let bundle = running.bundle_id.ok_or("Missing bundle")?;
    Ok(last.unwrap_or_else(|| Recompile {
        plan: running.plan_hash,
        bundle,
        build: build(),
        starts: 0,
        time_ms: 0,
        refused: None,
    }))
}

/// The time until the next start after `last`. Returns nothing where none
/// follows, or where the space tries again only after it has opened anew.
fn wait(last: &Recompile) -> Option<Duration> {
    if last.refused.is_some() {
        return None;
    }
    let Some(starts) = last.starts.checked_sub(1) else {
        return Some(Duration::ZERO);
    };
    let wait = WAITS[(starts as usize).min(WAITS.len() - 1)];
    let next = last.time_ms.saturating_add(wait.as_millis() as i64);
    let left = Duration::from_millis(next.saturating_sub(now() as i64).max(0) as u64);
    // The clock of the server can run a little behind that of a sleeping task.
    if left < Duration::from_secs(1) {
        return Some(Duration::ZERO);
    }
    // LIFE-99 schedules the second and third tries in an open space.
    // A later opening checks the day-long delay against the stored start.
    (left <= WAITS[1]).then_some(left)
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
            let live = turn.slot.live.as_ref();
            let current = live.and_then(|live| live.core.running(running.lineage));
            let mut result = None;
            if current == Some(running) {
                turn.slot.update(|mut live| {
                    result = work(&mut live)?;
                    Ok(live)
                })?;
            }
            Ok(result)
        })
        .await?
}

async fn run(dir: Arc<Shared>, space: SpaceId, running: Saved, cause: Cause, wait: Duration) {
    let stop = dir.stop.clone();
    let work = replace(&dir, space, running, cause, wait);
    if let Some(Err(error)) = stop.run_until_cancelled(work).await {
        log_error("Compiling an installed plan again failed", error);
    }
}

async fn replace(
    dir: &Arc<Shared>,
    space: SpaceId,
    running: Saved,
    cause: Cause,
    mut left: Duration,
) -> HostResult<()> {
    let bundle = running.bundle_id.ok_or("Missing bundle")?;
    let key = (running.plan_hash.0, bundle);
    let answer = {
        let mut answers = dir.following.answers.lock().unwrap();
        match answers.get(&key) {
            Some(answer) => answer.clone(),
            None => {
                let answer = Arc::<OnceCell<_>>::default();
                answers.insert(key, answer.clone());
                answer
            }
        }
    };
    let (compiled, counted) = loop {
        // The space can go to sleep meanwhile. Then its next opening starts
        // from here.
        tokio::time::sleep(left).await;
        let mut asked = false;
        let compiled = answer.get_or_try_init(|| {
            asked = true;
            ask(dir, space, running, cause == Cause::Refused)
        });
        match compiled.await {
            Ok(compiled) => break (compiled.clone(), asked),
            Err(Stopped::Gone) => return Ok(()),
            Err(Stopped::Refused) => {
                if dir.turn_once_admitted(space).await.is_none() {
                    return Ok(());
                }
                left = Duration::ZERO;
            }
            Err(Stopped::Unanswered(delay)) => match delay {
                Some(wait) => left = wait,
                None => return Ok(()),
            },
            Err(Stopped::Failed(error)) => return Err(error),
        }
    };
    let _lease = dir.lease(space);
    let Some(turn) = dir.turn_once_admitted(space).await else {
        return Ok(());
    };
    let shared = dir.clone();
    let installed = in_turn(dir, turn, running, move |live| {
        finish(&shared, live, running, compiled, counted, cause)
    });
    if installed.await?.is_some() {
        let shared = dir.clone();
        let announce = move || shared.invalidate_home(space);
        dir.tasks.spawn_blocking(announce).await?;
        dir.deliver_once_admitted(space);
    }
    Ok(())
}

/// Compiles the bundle of `running` for `space`, which counts the start.
async fn ask(
    dir: &Arc<Shared>,
    space: SpaceId,
    running: Saved,
    refused: bool,
) -> Result<Compiled, Stopped> {
    let rt = dir.following.runtime();
    let permit = rt.compiler.turn(refused).await;
    let _permit = permit.map_err(|error| Stopped::Failed(error.into()))?;
    // A space with a lease does not go to sleep.
    let _lease = dir.lease(space);
    let turn = dir.turn(space).await.map_err(|_| Stopped::Refused)?;
    let begun = in_turn(dir, turn, running, move |live| begin(live, &running));
    let begun = begun.await.map_err(Stopped::Failed)?;
    let (request, entry) = begun.ok_or(Stopped::Gone)?;
    compile(rt, request)
        .await
        .ok_or_else(|| Stopped::Unanswered(wait(&entry)))
}

/// Counts a start and returns the new entry, or nothing where none is due.
fn count(live: &mut Live, running: &Saved) -> HostResult<Option<Recompile>> {
    let mut entry = last(live, running)?;
    if wait(&entry) != Some(Duration::ZERO) {
        return Ok(None);
    }
    entry.starts += 1;
    entry.time_ms = now() as i64;
    live.core.record_recompile(running.lineage, &entry)?;
    Ok(Some(entry))
}

/// Counts a start. Returns what to compile and the new entry, or nothing where
/// no compile is due.
fn begin(live: &mut Live, running: &Saved) -> HostResult<Option<(CompileRequest, Recompile)>> {
    let Some(mut entry) = count(live, running)? else {
        return Ok(None);
    };
    let source = live.core.installed_source(running.plan_hash)?;
    let source = source.ok_or("Missing source of a running plan")?;
    let request = stored_request(&source).ok();
    if request.is_none() {
        let reason = "The stored source is damaged or has no lock";
        log_error(&format!("Plan {}", hex(&running.plan_hash.0)), reason);
        entry.refused = Some(reason.into());
        live.core.record_recompile(running.lineage, &entry)?;
    }
    Ok(request.map(|request| (request, entry)))
}

/// Returns nothing where the compiler ended without an answer.
async fn compile(rt: &Runtime, request: CompileRequest) -> Option<Compiled> {
    let server = PrincipalId(rt.key.did().digest());
    let refused = |reason: &str| Some(Err(reason.into()));
    let Ok(frame) = request.encode() else {
        return refused("The stored source is not a valid request");
    };
    loop {
        let pool = rt.compiler.pool()?;
        let answer = pool.submit_with(server, &frame, false, |request, response| {
            Ok(emitted(&request, response).map(|plan| (request, plan)))
        });
        drop(pool);
        let answer = match answer {
            Ok(answer) => answer.await.unwrap_or(Err(CompileError::CompilerFailed)),
            Err(error) => Err(error),
        };
        match answer {
            Ok(compiled) => return Some(compiled),
            Err(CompileError::Busy { retry_after_ms }) => {
                // The compile did not start.
                let wait = Duration::from_millis(retry_after_ms);
                tokio::time::sleep(wait.max(Duration::from_secs(1))).await;
            }
            Err(CompileError::Forbidden | CompileError::InvalidRequest) => {
                return refused("The compiler does not accept the stored source");
            }
            Err(CompileError::SizeLimit) => return refused("The source is too large to compile"),
            Err(
                CompileError::Timeout | CompileError::MemoryLimit | CompileError::CompilerFailed,
            ) => return None,
        }
    }
}

/// Installs the new plan, or records why there is none. Counts the start
/// where the answer came from another space's compile, since an installation
/// can fail each time as well.
fn finish(
    dir: &Shared,
    live: &mut Live,
    running: Saved,
    compiled: Compiled,
    counted: bool,
    cause: Cause,
) -> HostResult<Option<()>> {
    // Publishing or following during the compile leaves the revision unchanged.
    if keep_release(live, &running, cause)?
        || cause == Cause::Unfixed && live.core.store().is_lineage_followed(running.lineage.0)?
    {
        return Ok(None);
    }
    if !counted && count(live, &running)?.is_none() {
        return Ok(None);
    }
    let quoted = compiled.is_err();
    let installed = match compiled {
        Ok((request, plan)) => {
            let source = live
                .core
                .installed_source(running.plan_hash)?
                .ok_or("Missing source of a running plan")?;
            if let Err(error) = stage::retain_recompiled(dir, live, running, &source, &plan) {
                log_error("Keeping a plan for a restore failed", error);
                return Ok(None);
            }
            live.install_recompiled(running, source, request, plan)?
        }
        Err(reason) => Err(reason.into()),
    };
    let plan = format!("Plan {}", hex(&running.plan_hash.0));
    match installed {
        Ok(new) => {
            log_error(&plan, format!("replaced by {}", hex(&new.plan_hash.0)));
            live.publication_changed(true)?;
            #[cfg(test)]
            dir.following.compiler_changed.notify_waiters();
            Ok(Some(()))
        }
        Err(declined) => {
            // An error of the compiler can quote the source, so only the space
            // keeps it.
            let reason = match quoted {
                true => "the compiler gives no plan for its source",
                false => &declined.reason,
            };
            log_error(&plan, format!("stays as it is: {reason}"));
            if !declined.for_now {
                let mut entry = last(live, &running)?;
                entry.refused = Some(declined.reason);
                live.core.record_recompile(running.lineage, &entry)?;
            }
            Ok(None)
        }
    }
}

#[cfg(test)]
#[path = "recompile/tests.rs"]
mod tests;
