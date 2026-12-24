//! Runs the rules whose trigger query reads another space itself, after that
//! space has published a change (SERVER-62). Its writers do not wait for them.
use super::*;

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

impl Runs {
    fn line(&mut self, space: SpaceId) -> Arc<Line> {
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
}

impl Place {
    pub(super) fn worker(permit: OwnedSemaphorePermit) -> Self {
        Self {
            lines: Vec::new(),
            worker: Some(permit),
        }
    }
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
                crate::auth::log_error("Cannot verify queued rule cut", error);
                let ended = match directory.fenced(source) {
                    true => Refreshed::Fenced,
                    false => Refreshed::Failed,
                };
                return Ok((live, none, ended));
            }
        };
        let live = live.replace_causes(&causes, &directory.policy)?;
        let depths = causes.iter().map(|cause| cause.depth);
        cause.depth = depths.fold(cause.depth, u32::min);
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
        let (live, busy) = directory.fire_queued(live, turn, held)?;
        let retry = deferred.lock().unwrap().remove(&id);
        self.taken.lock().unwrap().deferred = retry.map(|retry| (id, depth, retry));
        Ok((live, busy, Refreshed::Done))
    }
}

impl Shared {
    /// The queued rules of a run that did not fail before.
    fn unowned_rules(
        &self,
        waves: &Waves,
        (consumer, source): Key,
    ) -> HostResult<Vec<PendingRule>> {
        let mut rules = self.catalog.waiting_rules(consumer, source)?;
        rules.retain(|rule| !waves.owned.contains(&rule.id));
        Ok(rules)
    }

    /// As above, or none if the catalog cannot be read.
    fn left(&self, waves: &Waves, key: Key) -> Vec<PendingRule> {
        self.unowned_rules(waves, key).unwrap_or_else(|error| {
            crate::auth::log_error("Cannot settle rules", error);
            self.keep_queued(key.0);
            Vec::new()
        })
    }

    /// Leaves the rules of `consumer` in the queue, which keeps them. The effects
    /// of the space wait until it is opened again, as after a wave that failed.
    fn keep_queued(&self, consumer: SpaceId) {
        self.failed_effects.lock().unwrap().insert(consumer);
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

    /// Lets the rules of `consumer` run for the change `cut`, which was queued
    /// with this ID. They run once more if they failed for it before.
    pub(in crate::directory) fn watch_run(
        self: &Arc<Self>,
        consumer: SpaceId,
        (id, cut): (i64, RuleCut),
        peer: Option<Arc<Peer>>,
    ) {
        let mut waves = self.waves.lock().unwrap();
        waves.owned.remove(&id);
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
                    directory.refused_runs.send_modify(|_| ());
                });
            }
        }
    }

    /// Evaluates the rules of a run until no change waits for them.
    async fn run_rules(self: &Arc<Self>, key: Key, changed: &tokio::sync::Notify) {
        let mut held = BTreeSet::new();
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
                self.refused_runs.send_modify(|runs| {
                    runs.insert(key);
                });
                let goes_on = self.await_gate(key.1, (space, was_known, changed)).await;
                #[cfg(test)]
                self.refused_runs.send_modify(|runs| {
                    runs.remove(&key);
                });
                // If the changed space has left, its changes wait for nothing here.
                // If the watching one has, they are no longer queued.
                let mut waves = self.waves.lock().unwrap();
                if !goes_on || self.left(&waves, key).is_empty() {
                    waves.runs.waiting.remove(&key);
                    return;
                }
                continue;
            }
            let settled = attempt.taken.lock().unwrap().settled.take();
            match settled.unwrap_or_else(|| self.settle_run(&attempt, refreshed)) {
                Settled::Ended => return,
                Settled::Changed => (),
                Settled::Deferred(at) => {
                    let delay = at.saturating_sub(crate::lifecycle::now());
                    let delay = std::time::Duration::from_millis(delay);
                    tokio::select! {
                        _ = self.stop.cancelled() => return,
                        _ = tokio::time::sleep(delay) => (),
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
        // If they are never free together, the rules still have to run.
        const TRIES: usize = 8;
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
        turns.clear();
        place = Place::worker(self.await_worker().await);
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

    /// Waits until the rules of `consumer` have run or wait for the gate.
    #[cfg(test)]
    pub(super) async fn rules_rest(&self, consumer: SpaceId) {
        let mut refused = self.refused_runs.subscribe();
        let rest = |refused: &BTreeSet<Key>| {
            let waves = self.waves.lock().unwrap();
            let mut runs = waves.runs.waiting.keys();
            runs.all(|key| key.0 != consumer || refused.contains(key))
        };
        let _ = refused.wait_for(rest).await;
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
        let (queued, unread) = match self.unowned_rules(&waves, key) {
            Ok(queued) => (queued, false),
            // The changes of the attempt are still known.
            Err(error) => {
                crate::auth::log_error("Cannot settle rules", error);
                (causes.clone(), true)
            }
        };
        if self.fenced(consumer) || self.fenced(source) {
            let run = waves.runs.waiting.remove(&key);
            let peer = run.and_then(|run| run.peer);
            for rule in queued {
                waves.stall(rule.id, peer.as_ref());
            }
            return Settled::Ended;
        }
        let causes = match refreshed {
            // The fence has ended since. Reopening the space resumed no rules of a
            // run that still existed.
            Refreshed::Fenced => return Settled::Changed,
            Refreshed::Done => causes,
            _ => queued,
        };
        let mut done: Vec<_> = causes.iter().map(|cause| cause.id).collect();
        let mut failed = matches!(refreshed, Refreshed::Failed);
        if !failed {
            done.retain(|&id| deferred.is_none_or(|(deferred, ..)| id != deferred));
            // The changes that this one now runs for as well do not come back.
            let keep = |(id, depth, _)| self.catalog.keep_depth(id, depth);
            let kept = deferred.map_or(Ok(()), keep);
            if unread {
                failed = true;
            } else if let Err(error) = kept.and_then(|()| self.catalog.finish_rules(&done)) {
                crate::auth::log_error("Cannot settle rules", error);
                failed = true;
            }
        }
        if failed {
            waves.owned.extend(done);
            self.keep_queued(consumer);
        } else {
            #[cfg(test)]
            if matches!(refreshed, Refreshed::Done) {
                let mut completed = self.completed_rules.lock().unwrap();
                for cause in causes.iter().filter(|cause| done.contains(&cause.id)) {
                    *completed.entry((cause.cut, consumer)).or_default() += 1;
                }
            }
        }
        match (self.left(&waves, key).last(), deferred) {
            (None, _) => {
                waves.runs.waiting.remove(&key);
                Settled::Ended
            }
            (Some(last), Some((id, _, retry))) if last.id == id => match retry {
                RuleRetry::At(at) => Settled::Deferred(at),
                RuleRetry::Reopened => {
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
    /// The last change waits until this time for the allowance of a rule.
    Deferred(u64),
}
