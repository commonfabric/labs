//! Runs the rules whose trigger query reads another space itself, after that
//! space has published a change (SERVER-62). Its writers do not wait for them.
use super::*;
use crate::directory::{catalog::add_presses, fence::Faults};

/// A watching space, and the space that has changed.
type Key = (SpaceId, SpaceId);

#[derive(Default)]
pub(super) struct Runs {
    waiting: BTreeMap<Key, Run>,
    /// Admits one run at a time to the writer queue of each space, so that the
    /// next writer there waits for at most one evaluation.
    lines: BTreeMap<SpaceId, Weak<Line>>,
}

type Line = tokio::sync::Mutex<()>;

/// How often a run looks for all that it needs at one time.
pub(super) const TRIES: usize = 8;

impl Runs {
    pub(super) fn line(&mut self, space: SpaceId) -> Arc<Line> {
        self.lines.retain(|_, line| line.strong_count() > 0);
        let line = self.lines.get(&space).and_then(Weak::upgrade);
        line.unwrap_or_else(|| {
            let line = Arc::default();
            self.lines.insert(space, Arc::downgrade(&line));
            line
        })
    }
}

/// What an evaluation holds until it ends, besides the turns of its spaces.
#[derive(Default)]
pub(super) struct Place {
    lines: Vec<tokio::sync::OwnedMutexGuard<()>>,
    worker: Option<OwnedSemaphorePermit>,
    order: Option<Order>,
}

/// A wave that arrives while a run holds its turns must see the pause the
/// run sets before it ends, even if the wave came before the first event.
struct Order {
    directory: Arc<Shared>,
    spaces: BTreeSet<SpaceId>,
    token: Arc<CancellationToken>,
}

impl Drop for Order {
    fn drop(&mut self) {
        self.directory
            .waves
            .lock()
            .unwrap()
            .release(&self.spaces, &self.token);
    }
}

impl Place {
    pub(super) fn begin(
        &mut self,
        directory: &Arc<Shared>,
        waves: &mut Waves,
        spaces: &BTreeSet<SpaceId>,
    ) {
        let token = Arc::new(CancellationToken::new());
        let prior = waves.enqueue(spaces, &token);
        debug_assert!(prior.is_empty());
        self.order = Some(Order {
            directory: directory.clone(),
            spaces: spaces.clone(),
            token,
        });
    }

    pub(super) fn worker(permit: OwnedSemaphorePermit) -> Self {
        Self {
            lines: Vec::new(),
            worker: Some(permit),
            order: None,
        }
    }
}

/// Names the rules of a run in the log.
fn rules_of((consumer, source): Key) -> String {
    let [consumer, source] = [consumer, source].map(|id| crate::auth::redacted_space(&id));
    format!("The rules in {consumer} that read {source}")
}

/// How long the rules of `consumer` wait after a failure that follows `count`
/// others. It is up to a quarter less than for other spaces, so that the rules of
/// many spaces do not all run again at once.
fn retry_delay(consumer: SpaceId, count: u32) -> std::time::Duration {
    let delay = Faults::delay(count);
    delay - delay * u32::from(consumer[0]) / 1024
}

/// What an attempt has to wait for.
enum Busy {
    Space(SpaceId),
    Workers,
}

/// The changes of one space that wait for the rules of another. However many
/// there are, one task evaluates the rules for the last of them (VIEW-95).
struct Run {
    /// The last change, and the session of its writer while it is known.
    cut: (u64, u64),
    peer: Option<Arc<Peer>>,
    changed: Arc<tokio::sync::Notify>,
}

/// One evaluation of the rules of a run.
#[derive(Clone)]
pub(super) struct Attempt {
    key: Key,
    taken: Arc<Mutex<Taken>>,
}

#[derive(Default)]
struct Taken {
    /// The changes that the evaluation is for.
    causes: Vec<PendingRule>,
    /// If the last change still waits for a rule: that change, from which depth
    /// it counts, and when the rules run for it again.
    deferred: Option<(i64, u32, RuleRetry)>,
    /// Time spent running rules with the turn of the space.
    elapsed: std::time::Duration,
    settled: Option<Settled>,
}

impl Attempt {
    pub(super) fn new(key: Key) -> Self {
        let taken = Arc::default();
        Self { key, taken }
    }

    /// An attempt that has evaluated the rules for `causes`. An event of the one
    /// with the ID `deferred` is over a rule's allowance.
    #[cfg(test)]
    pub(super) fn after(key: Key, causes: Vec<PendingRule>, deferred: Option<i64>) -> Self {
        let attempt = Self::new(key);
        let mut taken = attempt.taken.lock().unwrap();
        taken.causes = causes;
        taken.deferred = deferred.map(|id| (id, 0, RuleRetry::At(0)));
        drop(taken);
        attempt
    }

    pub(super) fn source(&self) -> SpaceId {
        self.key.1
    }

    /// Runs the rules of `live` for the last change that waits, with the turns
    /// of `held`. The result names the other spaces whose turns the rules need.
    pub(super) fn fire(
        &self,
        directory: &Arc<Shared>,
        live: Live,
        held: &BTreeSet<SpaceId>,
    ) -> HostResult<(Live, BTreeSet<SpaceId>, Refreshed)> {
        let (consumer, source) = self.key;
        let none = BTreeSet::new();
        let (mut causes, peer) = {
            let mut waves = directory.waves.lock().unwrap();
            let causes = directory.unowned_rules(&waves, self.key)?;
            for cause in &causes {
                waves.stalled.remove(&cause.id);
            }
            let run = waves.runs.waiting.get(&self.key);
            (causes, run.and_then(|run| run.peer.clone()))
        };
        self.taken.lock().unwrap().causes = causes.clone();
        let Some(mut cause) = causes.pop() else {
            return Ok((live, none, Refreshed::Done));
        };
        let changed = directory.gate_changed(source);
        let last = match directory.admit_local(source) {
            Ok(_permit) => directory.last_cut(source),
            Err(refusal) => {
                let closed = matches!(refusal, GateRefusal::GateClosed { current: None });
                let refused = Refreshed::Refused {
                    space: source,
                    was_known: !closed,
                    changed,
                };
                return Ok((live, none, refused));
            }
        };
        let last = match last {
            Ok(last) => last,
            Err(error) => {
                let context = "Cannot verify queued rule cut";
                if directory.fenced(source) {
                    crate::auth::log_error(context, error);
                    return Ok((live, none, Refreshed::Fenced));
                }
                let failed = Refreshed::Failed(format!("{context}: {error}"));
                return Ok((live, none, failed));
            }
        };
        let live = live.replace_causes(&causes, &cause)?;
        let depths = causes.iter().map(|cause| cause.depth);
        cause.depth = depths.fold(cause.depth, u32::min);
        // The rules run once for all these changes. If the last one waits again,
        // it stands for the others too.
        let known = cause.writer.presses.len();
        for earlier in &causes {
            add_presses(&mut cause.writer.presses, &earlier.writer.presses);
        }
        if cause.writer.presses.len() > known {
            let presses = &cause.writer.presses;
            directory.catalog.keep_presses(cause.id, presses)?;
        }
        let (id, depth) = (cause.id, cause.depth);
        let deferred = Arc::<Mutex<BTreeMap<_, _>>>::default();
        let turn = RuleTurn {
            current: last == (cause.cut.generation, cause.cut.position),
            cause,
            peer,
            followed: false,
            deferred: deferred.clone(),
            #[cfg(test)]
            executed: Default::default(),
        };
        debug_assert_eq!(live.core.space_id(), consumer);
        let began = std::time::Instant::now();
        let (live, busy) = directory.fire_queued(live, turn, held)?;
        let retry = deferred.lock().unwrap().remove(&id);
        let elapsed = began.elapsed();
        if matches!(retry, Some(RuleRetry::At(_) | RuleRetry::Undecided(_))) {
            directory.waves.lock().unwrap().pause(held, elapsed);
        }
        let mut taken = self.taken.lock().unwrap();
        taken.elapsed = elapsed;
        taken.deferred = retry.map(|retry| (id, depth, retry));
        Ok((live, busy, Refreshed::Done))
    }
}

impl Shared {
    /// The queued rules of a run that no wave owns.
    fn unowned_rules(
        &self,
        waves: &Waves,
        (consumer, source): Key,
    ) -> HostResult<Vec<PendingRule>> {
        let mut rules = self.catalog.waiting_rules(consumer, source)?;
        rules.retain(|rule| !waves.owned.contains(&rule.id));
        Ok(rules)
    }

    /// Starts the runs for `pending`, whose writer has the session `peer`. The
    /// result has the rules of the `mounted` spaces, which a wave runs.
    pub(super) fn start_runs(
        self: &Arc<Self>,
        waves: &mut Waves,
        pending: Vec<PendingRule>,
        mounted: &BTreeSet<SpaceId>,
        peer: &Option<Arc<Peer>>,
    ) -> Vec<PendingRule> {
        let (stay, own) = pending
            .into_iter()
            .partition::<Vec<_>, _>(|rule| mounted.contains(&rule.consumer));
        for rule in own {
            self.start_run(waves, rule.consumer, rule.cut, peer.clone());
        }
        stay
    }

    /// Lets the rules of `consumer` run for the change `cut`, which is queued.
    pub(in crate::directory) fn watch_run(
        self: &Arc<Self>,
        consumer: SpaceId,
        cut: RuleCut,
        peer: Option<Arc<Peer>>,
    ) {
        let mut waves = self.waves.lock().unwrap();
        self.start_run(&mut waves, consumer, cut, peer);
    }

    fn start_run(
        self: &Arc<Self>,
        waves: &mut Waves,
        consumer: SpaceId,
        cut: RuleCut,
        peer: Option<Arc<Peer>>,
    ) {
        use std::collections::btree_map::Entry;
        let key = (consumer, cut.source);
        let cut = (cut.generation, cut.position);
        match waves.runs.waiting.entry(key) {
            Entry::Occupied(mut run) => {
                let run = run.get_mut();
                if run.cut <= cut {
                    run.peer = peer.or(run.peer.take().filter(|_| run.cut == cut));
                    run.cut = cut;
                    run.changed.notify_one();
                }
            }
            Entry::Vacant(slot) => {
                let changed = Arc::<tokio::sync::Notify>::default();
                slot.insert(Run {
                    cut,
                    peer,
                    changed: changed.clone(),
                });
                let directory = self.clone();
                self.tasks.spawn(async move {
                    directory.run_rules(key, &changed).await;
                    #[cfg(test)]
                    directory.resting_runs.send_modify(|_| ());
                });
            }
        }
    }

    /// Evaluates the rules of a run until no change waits for them.
    async fn run_rules(self: &Arc<Self>, key: Key, changed: &tokio::sync::Notify) {
        let mut held = BTreeSet::new();
        let mut failures = 0;
        loop {
            let attempt = Attempt::new(key);
            let refreshed = match self.attempt(&attempt, &held).await {
                Ok(refreshed) => refreshed,
                Err(busy) => {
                    held.extend(busy);
                    #[cfg(test)]
                    self.awaited_sources.send_replace(held.clone());
                    continue;
                }
            };
            if self.stop.is_cancelled() {
                return;
            }
            held.clear();
            if let Refreshed::Refused {
                space,
                was_known,
                changed,
            } = refreshed
            {
                #[cfg(test)]
                self.rest(key, true);
                let goes_on = self.await_gate(key.1, (space, was_known, changed)).await;
                #[cfg(test)]
                self.rest(key, false);
                // If the changed space has left, its changes wait for nothing here.
                // If the watching one has, they are no longer queued.
                // If the queue cannot be read, the next attempt finds that too.
                let mut waves = self.waves.lock().unwrap();
                let left = self.unowned_rules(&waves, key);
                if !goes_on || left.is_ok_and(|left| left.is_empty()) {
                    waves.runs.waiting.remove(&key);
                    return;
                }
                continue;
            }
            let settled = attempt.taken.lock().unwrap().settled.take();
            let settled = settled.unwrap_or_else(|| self.settle_run(&attempt, refreshed));
            if failures > 0 && !matches!(settled, Settled::Failed(_)) {
                failures = 0;
                eprintln!("{} no longer fail", rules_of(key));
            }
            match settled {
                Settled::Ended => return,
                Settled::Changed => (),
                Settled::Failed(error) => {
                    // The longest delay repeats without a new line in the log.
                    if failures == 0 || Faults::delay(failures) > Faults::delay(failures - 1) {
                        crate::auth::log_error(&format!("{} fail", rules_of(key)), error);
                    }
                    let delay = retry_delay(key.0, failures);
                    failures += 1;
                    #[cfg(test)]
                    self.rest(key, true);
                    tokio::select! {
                        _ = self.stop.cancelled() => return,
                        _ = tokio::time::sleep(delay) => (),
                    }
                    #[cfg(test)]
                    self.rest(key, false);
                }
                Settled::Deferred(at, limits, elapsed) => {
                    // A change can already be among those this attempt ran for.
                    // Its notification must not shorten the pause (VIEW-112).
                    tokio::select! {
                        _ = self.stop.cancelled() => return,
                        _ = self.next_round(elapsed) => (),
                    }
                    tokio::select! {
                        _ = self.stop.cancelled() => return,
                        () = self.time_or_word(at, limits.as_ref()) => (),
                        _ = changed.notified() => (),
                    }
                }
            }
        }
    }

    /// Evaluates the rules of a run once, with the turns of `held` from start to
    /// end. The error names the other spaces whose turns they need.
    async fn attempt(
        self: &Arc<Self>,
        attempt: &Attempt,
        held: &BTreeSet<SpaceId>,
    ) -> Result<Refreshed, BTreeSet<SpaceId>> {
        let (consumer, source) = attempt.key;
        let sources = Some(Arc::new([source].into()));
        let rules = Some(Rules::Run(attempt.clone()));
        self.refresh_once(consumer, BTreeSet::new(), sources, held, true, rules)
            .await
    }

    /// Waits for the turns of `spaces` and for a place among the rules that run
    /// at one time. While it waits for one of these it has none of the others, so
    /// that a writer in one space does not wait for the work of another.
    pub(super) async fn run_place(
        &self,
        spaces: &BTreeSet<SpaceId>,
    ) -> (BTreeMap<SpaceId, Turn>, Place) {
        let mut turns = BTreeMap::new();
        let mut place = Place::default();
        for _ in 0..TRIES {
            let Some(busy) = self.take_free(spaces, &mut turns, &mut place) else {
                return (turns, place);
            };
            turns.clear();
            place = Place::default();
            // Keep what this waits for, because the next one in a steady queue
            // would take as long again.
            match busy {
                Busy::Space(space) => self.await_turn(space, &mut turns, &mut place).await,
                Busy::Workers => place.worker = Some(self.await_worker().await),
            }
        }
        // They are never free together, and the rules still have to run. The run can
        // have a worker or a line from its last try. It may not wait for a worker
        // with either: those who have one can wait for that line.
        turns.clear();
        place.lines.clear();
        if place.worker.is_none() {
            place.worker = Some(self.await_worker().await);
        }
        // Whoever waits for a turn while they have another one takes them in this
        // order, so that no two of them wait in a circle.
        for &space in spaces {
            self.await_turn(space, &mut turns, &mut place).await;
        }
        (turns, place)
    }

    /// Takes what is free now of the turns of `spaces` and a worker, up to the
    /// first that is not, which is the result.
    fn take_free(
        &self,
        spaces: &BTreeSet<SpaceId>,
        turns: &mut BTreeMap<SpaceId, Turn>,
        place: &mut Place,
    ) -> Option<Busy> {
        for &space in spaces {
            if turns.contains_key(&space) {
                continue;
            }
            let line = self.waves.lock().unwrap().runs.line(space);
            let line = line.try_lock_owned().ok();
            let Some((line, turn)) = line.zip(self.free_turn(space)) else {
                return Some(Busy::Space(space));
            };
            place.lines.push(line);
            turns.insert(space, turn);
        }
        if place.worker.is_none() {
            place.worker = self.rule_runs.clone().try_acquire_owned().ok();
        }
        place.worker.is_none().then_some(Busy::Workers)
    }

    async fn await_turn(
        &self,
        space: SpaceId,
        turns: &mut BTreeMap<SpaceId, Turn>,
        place: &mut Place,
    ) {
        let line = self.waves.lock().unwrap().runs.line(space);
        place.lines.push(line.lock_owned().await);
        turns.insert(space, self.projection_turn(space).await);
    }

    async fn await_worker(&self) -> OwnedSemaphorePermit {
        let worker = self.rule_runs.clone().acquire_owned().await;
        worker.expect("rule runs")
    }

    /// Notes whether a run waits for the gate or to try again.
    #[cfg(test)]
    fn rest(&self, key: Key, rests: bool) {
        self.resting_runs.send_modify(|runs| {
            match rests {
                true => runs.insert(key),
                false => runs.remove(&key),
            };
        });
    }

    /// Waits until the rules of `consumer` have run, or wait for the gate or to
    /// try again.
    #[cfg(test)]
    pub(super) async fn rules_rest(&self, consumer: SpaceId) {
        let mut resting = self.resting_runs.subscribe();
        let rest = |resting: &BTreeSet<Key>| {
            let waves = self.waves.lock().unwrap();
            let mut runs = waves.runs.waiting.keys();
            runs.all(|key| key.0 != consumer || resting.contains(key))
        };
        let _ = resting.wait_for(rest).await;
    }

    /// Settles the changes that `attempt` has evaluated the rules for, while it
    /// has the turn of their space.
    pub(super) fn settle_attempt(&self, attempt: &Attempt) {
        let settled = self.settle_run(attempt, Refreshed::Done);
        attempt.taken.lock().unwrap().settled = Some(settled);
    }

    /// Settles the changes that an attempt was for.
    pub(super) fn settle_run(&self, attempt: &Attempt, refreshed: Refreshed) -> Settled {
        let key @ (consumer, source) = attempt.key;
        let taken = std::mem::take(&mut *attempt.taken.lock().unwrap());
        let (causes, deferred) = (taken.causes, taken.deferred);
        let mut waves = self.waves.lock().unwrap();
        let queued = self.unowned_rules(&waves, key);
        if self.fenced(consumer) || self.fenced(source) {
            let run = waves.runs.waiting.remove(&key);
            let peer = run.and_then(|run| run.peer);
            // The changes of the attempt are known even without the queue.
            for rule in queued.unwrap_or(causes) {
                waves.stall(rule.id, peer.as_ref());
            }
            return Settled::Ended;
        }
        #[cfg(test)]
        let ran = matches!(refreshed, Refreshed::Done);
        #[cfg(test)]
        if ran {
            waves.tried.extend(causes.iter().map(|cause| cause.id));
        }
        let mut failed = None;
        let causes = match refreshed {
            // The fence has ended since. Reopening the space resumed no rules of a
            // run that still existed.
            Refreshed::Fenced => return Settled::Changed,
            Refreshed::Done => Ok(causes),
            Refreshed::Failed(error) => {
                failed = Some(error);
                Ok(Vec::new())
            }
            _ => queued,
        };
        let finish = |causes: Vec<PendingRule>| {
            // The changes that a deferred one now runs for as well do not come back.
            if let Some((id, depth, _)) = deferred {
                self.catalog.keep_depth(id, depth)?;
            }
            let mut done: Vec<_> = causes.iter().map(|cause| cause.id).collect();
            done.retain(|&id| deferred.is_none_or(|(deferred, ..)| id != deferred));
            self.catalog.finish_rules(&done)?;
            #[cfg(test)]
            if ran {
                let mut completed = self.completed_rules.lock().unwrap();
                for cause in causes.iter().filter(|cause| done.contains(&cause.id)) {
                    *completed.entry((cause.cut, consumer)).or_default() += 1;
                }
            }
            self.unowned_rules(&waves, key)
        };
        let left = match causes.and_then(finish) {
            Ok(left) => left,
            Err(error) => return Settled::Failed(format!("Cannot settle rules: {error}")),
        };
        match (left.last(), failed, deferred) {
            (None, ..) => {
                waves.runs.waiting.remove(&key);
                Settled::Ended
            }
            (_, Some(error), _) => Settled::Failed(error),
            (Some(last), None, Some((id, _, retry))) if last.id == id => match retry {
                RuleRetry::At(at) => Settled::Deferred(Some(at), None, taken.elapsed),
                RuleRetry::Undecided(at) => {
                    Settled::Deferred(at, last.writer.limits.clone(), taken.elapsed)
                }
                RuleRetry::Reopened => {
                    let error = "This server refuses the plan of an instance";
                    crate::auth::log_error(&format!("{} wait", rules_of(key)), error);
                    let run = waves.runs.waiting.remove(&key);
                    let peer = run.and_then(|run| run.peer);
                    waves.stall(id, peer.as_ref());
                    Settled::Ended
                }
            },
            _ => Settled::Changed,
        }
    }
}

/// What is left of a run after an attempt.
pub(super) enum Settled {
    Ended,
    /// A later change waits.
    Changed,
    /// Why the rules could not run, or why the queue could not be read or
    /// written. The changes stay there, and the rules run again after a delay.
    Failed(String),
    /// The last change waits until this time for the allowance of a rule, or for
    /// word about the session with these limits.
    Deferred(Option<u64>, Option<Arc<SessionLimits>>, std::time::Duration),
}

#[cfg(test)]
mod tests {
    use super::retry_delay;

    #[test]
    fn rules_of_many_spaces_do_not_try_again_at_once() {
        let delays = |count| [0, 128, 255].map(|n| retry_delay([n; 32], count).as_millis());
        assert_eq!(delays(0), [250, 218, 187]);
        assert_eq!(delays(16), [30_000, 26_250, 22_529]);
    }
}
