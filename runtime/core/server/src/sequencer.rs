//! Bounded admission of socket events to the SQLite writer.

use serde_json::Value;
use std::{
    collections::VecDeque,
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};

use crate::{
    Event, Failure, Result, Subscribers,
    directory::Space,
    store::{Change, Store, Turn, transform::Transform, upgrade::OnlineUpgrade},
};

// Ordinary requests carry at most 32 KiB each. Composed sends can also hold
// 8 MiB of file data each and share a separate four-request limit.
const MAX_BATCH: usize = 128;
const QUEUE_CAPACITY: usize = 1024;

pub(crate) struct Admission {
    pub(crate) token: Option<String>,
    pub(crate) event: Event,
    pub(crate) fence: Option<crate::peers::live_mirror::Confirmed>,
    pub(crate) incoming: Option<commonfabric_core_store::public_feed::Change>,
    pub(crate) attachments: Option<crate::store::chat_files::Bundle>,
    pub(crate) reply: oneshot::Sender<Result<Turn>>,
}

enum Entry {
    Event(Admission),
    Local(Admission, HostInput),
    Upgrade(Box<Cutover>),
}

pub(crate) enum HostInput {
    Undo(crate::store::boolean_undo::Request),
    ConfirmTool(String),
}

struct Cutover {
    workload: String,
    action: CutoverAction,
    reply: oneshot::Sender<Result<Value>>,
    _admission: Arc<OwnedSemaphorePermit>,
}

enum CutoverAction {
    Compatible(OnlineUpgrade),
    Begin(Transform, bool),
    Advance { automatic: bool },
    Reclaim(u64),
}

#[derive(Clone)]
pub(crate) struct Sequencer {
    sender: mpsc::Sender<Entry>,
    upgrades: Arc<Semaphore>,
    active: Arc<AtomicUsize>,
}

impl Sequencer {
    pub(crate) fn start(
        db: Arc<Space>,
        subscribers: Arc<Subscribers>,
        workers: Arc<Semaphore>,
    ) -> Self {
        let (sender, receiver) = mpsc::channel(QUEUE_CAPACITY);
        let active = Arc::new(AtomicUsize::new(0));
        let pressure = db.clone();
        tokio::spawn(run_turns(
            receiver,
            workers,
            active.clone(),
            move || {
                let pressure = pressure.clone();
                async move { pressure.prepare_wal_turn().await }
            },
            |entry, error| match entry {
                Entry::Event(entry) | Entry::Local(entry, _) => {
                    let _ = entry.reply.send(Err(error));
                }
                Entry::Upgrade(entry) => {
                    let _ = entry.reply.send(Err(error));
                }
            },
            move |mut arrivals| {
                finish_entry(&mut arrivals, &db, &subscribers);
                arrivals
            },
        ));
        Self {
            sender,
            active,
            upgrades: Arc::new(Semaphore::new(1)),
        }
    }

    pub(crate) fn gauges(&self) -> (usize, usize) {
        (
            self.sender.max_capacity() - self.sender.capacity(),
            self.active.load(Ordering::Relaxed),
        )
    }

    fn admit_upgrade(&self) -> Result<Arc<OwnedSemaphorePermit>> {
        self.upgrades
            .clone()
            .try_acquire_owned()
            .map(Arc::new)
            .map_err(|_| Failure::new(503, "An upgrade is already queued for this space"))
    }

    pub(crate) async fn upgrade(&self, workload: String, request: OnlineUpgrade) -> Result<Value> {
        let permit = self.admit_upgrade()?;
        self.cutover_turn(workload, CutoverAction::Compatible(request), permit)
            .await
    }

    pub(crate) async fn transform(
        &self,
        workload: String,
        request: Transform,
        turns: Option<usize>,
    ) -> Result<Value> {
        let permit = self.admit_upgrade()?;
        self.cutover_turn(
            workload.clone(),
            CutoverAction::Begin(request, turns.is_none()),
            permit.clone(),
        )
        .await?;
        self.drain_transform(workload, turns, false, permit).await
    }

    pub(crate) async fn resume_transform(&self, workload: String) -> Result<Value> {
        let permit = self.admit_upgrade()?;
        self.drain_transform(workload, None, true, permit).await
    }

    pub(crate) async fn reclaim_transform(&self, workload: String, version: u64) -> Result<Value> {
        let permit = self.admit_upgrade()?;
        self.cutover_turn(workload, CutoverAction::Reclaim(version), permit)
            .await
    }

    async fn drain_transform(
        &self,
        workload: String,
        turns: Option<usize>,
        automatic: bool,
        permit: Arc<OwnedSemaphorePermit>,
    ) -> Result<Value> {
        let mut retries = 0;
        let mut processed = 0;
        while processed < turns.unwrap_or(usize::MAX) {
            let response = self
                .cutover_turn(
                    workload.clone(),
                    CutoverAction::Advance { automatic },
                    permit.clone(),
                )
                .await;
            match response {
                Err(error) if automatic && error.status.as_u16() == 503 && retries < 5 => {
                    retries += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(50 * retries)).await;
                }
                Ok(state) if state["transferring"] == true => {
                    retries = 0;
                    processed += 1;
                }
                other => return other,
            }
        }
        Ok(serde_json::json!({"ok":true,"transferring":true}))
    }

    async fn cutover_turn(
        &self,
        workload: String,
        action: CutoverAction,
        permit: Arc<OwnedSemaphorePermit>,
    ) -> Result<Value> {
        let (reply, receive) = oneshot::channel();
        self.sender
            .try_send(Entry::Upgrade(Box::new(Cutover {
                workload,
                action,
                reply,
                _admission: permit,
            })))
            .map_err(|_| Failure::new(503, "The upgrade queue is unavailable"))?;
        receive.await.map_err(Failure::internal)?
    }

    pub(crate) async fn submit(&self, token: Option<String>, event: Event) -> Result<Turn> {
        self.enqueue(token, event, None, None, None).await
    }

    pub(crate) async fn undo(
        &self,
        token: Option<String>,
        workload: String,
        request: crate::store::boolean_undo::Request,
    ) -> Result<Turn> {
        let event = Event {
            id: request.id,
            workload,
            action: String::new(),
            args: serde_json::json!({}),
            instance: None,
        };
        self.enqueue_local(token, event, HostInput::Undo(request))
            .await
    }

    pub(crate) async fn confirm_tool(
        &self,
        token: Option<String>,
        event: Event,
        effect: String,
    ) -> Result<Turn> {
        self.enqueue_local(token, event, HostInput::ConfirmTool(effect))
            .await
    }

    async fn enqueue_local(
        &self,
        token: Option<String>,
        event: Event,
        input: HostInput,
    ) -> Result<Turn> {
        let (reply, receive) = oneshot::channel();
        let admission = Admission {
            token,
            event,
            fence: None,
            incoming: None,
            attachments: None,
            reply,
        };
        self.sender
            .try_send(Entry::Local(admission, input))
            .map_err(|_| Failure::new(503, "The event queue is unavailable"))?;
        receive.await.map_err(Failure::internal)?
    }

    pub(crate) async fn submit_fenced(
        &self,
        token: Option<String>,
        event: Event,
        fence: crate::peers::live_mirror::Confirmed,
    ) -> Result<Turn> {
        self.enqueue(token, event, Some(fence), None, None).await
    }

    pub(crate) async fn submit_public_rule(
        &self,
        event: Event,
        incoming: commonfabric_core_store::public_feed::Change,
    ) -> Result<Turn> {
        self.enqueue(None, event, None, Some(incoming), None).await
    }

    pub(crate) async fn submit_composed(
        &self,
        token: String,
        event: Event,
        attachments: crate::store::chat_files::Bundle,
    ) -> Result<Turn> {
        self.enqueue(Some(token), event, None, None, Some(attachments))
            .await
    }

    async fn enqueue(
        &self,
        token: Option<String>,
        event: Event,
        fence: Option<crate::peers::live_mirror::Confirmed>,
        incoming: Option<commonfabric_core_store::public_feed::Change>,
        attachments: Option<crate::store::chat_files::Bundle>,
    ) -> Result<Turn> {
        let (reply, receive) = oneshot::channel();
        self.sender
            .try_send(Entry::Event(Admission {
                token,
                event,
                fence,
                incoming,
                attachments,
                reply,
            }))
            .map_err(|_| {
                Failure::new(
                    503,
                    "The event queue is unavailable. Retry with the same event ID",
                )
            })?;
        receive.await.map_err(Failure::internal)?
    }
}

async fn run_turns<T, Preparation, Guard>(
    mut receiver: mpsc::Receiver<T>,
    workers: Arc<Semaphore>,
    active: Arc<AtomicUsize>,
    prepare: impl Fn() -> Preparation,
    reject: impl Fn(T, Failure),
    turn: impl Fn(VecDeque<T>) -> VecDeque<T> + Clone + Send + 'static,
) where
    T: Send + 'static,
    Preparation: Future<Output = Result<Guard>>,
    Guard: Send + 'static,
{
    let mut arrivals = VecDeque::new();
    loop {
        let refill = arrivals.is_empty();
        if refill {
            arrivals = VecDeque::new();
            let Some(first) = receiver.recv().await else {
                break;
            };
            arrivals.push_back(first);
            active.store(1, Ordering::Relaxed);
        }
        let gate = match prepare().await {
            Ok(gate) => gate,
            Err(error) => {
                for entry in arrivals.drain(..) {
                    reject(entry, error.clone());
                }
                active.store(0, Ordering::Relaxed);
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                continue;
            }
        };
        // One waiter per space. A space with prefetched work joins the back
        // of the shared FIFO after each transaction, including fenced turns.
        let Ok(permit) = workers.clone().acquire_owned().await else {
            break;
        };
        if refill {
            while arrivals.len() < MAX_BATCH {
                let Ok(next) = receiver.try_recv() else { break };
                arrivals.push_back(next);
            }
        }
        active.store(arrivals.len(), Ordering::Relaxed);
        let turn = turn.clone();
        let joined = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let _gate = gate;
            turn(arrivals)
        })
        .await;
        arrivals = match joined {
            Ok(remaining) => remaining,
            Err(error) => {
                Failure::internal(error);
                VecDeque::new()
            }
        };
        active.store(arrivals.len(), Ordering::Relaxed);
    }
    active.store(0, Ordering::Relaxed);
}

fn finish_entry(arrivals: &mut VecDeque<Entry>, db: &Space, subscribers: &Subscribers) {
    let (first, input) = match arrivals.pop_front().expect("a queued turn") {
        Entry::Event(first) => (first, None),
        Entry::Local(admission, input) => (admission, Some(input)),
        Entry::Upgrade(upgrade) => {
            let Cutover {
                workload,
                action,
                reply,
                _admission,
            } = *upgrade;
            let outcome = db.with(|store| {
                let outcome = match action {
                    CutoverAction::Compatible(request) => store.upgrade_online(&workload, request),
                    CutoverAction::Begin(request, auto_resume) => {
                        store.begin_transform(&workload, request, auto_resume)
                    }
                    CutoverAction::Advance { automatic } => {
                        store.advance_transform(&workload, automatic)
                    }
                    CutoverAction::Reclaim(version) => store.reclaim_transform(
                        &workload,
                        version,
                        subscribers.watches.has_workload(&workload),
                    ),
                };
                db.observe_wal_pressure(store);
                outcome
            });
            if outcome
                .as_ref()
                .is_ok_and(|result| result["to"].is_string())
            {
                let change = Change {
                    workload,
                    scope: String::new(),
                };
                db.publish_durable_change(&change);
                subscribers.publish(change);
            }
            let _ = reply.send(outcome);
            return;
        }
    };
    let mut batch = vec![first];
    let outcome = db.with(|store| {
        if input.is_none() && batch[0].fence.is_none() {
            while let Some(Entry::Event(next)) = arrivals.front() {
                if !same_batch(store, &batch[0], next) {
                    break;
                }
                let Some(Entry::Event(next)) = arrivals.pop_front() else {
                    unreachable!("checked event prefix");
                };
                batch.push(next);
            }
        }
        let outcome = match &input {
            Some(input) => store.submit_local(&batch[0], input),
            None => store.submit(&batch),
        };
        db.observe_wal_pressure(store);
        outcome
    });
    if let Ok(turns) = &outcome {
        for change in turns
            .iter()
            .filter_map(|turn| turn.as_ref().ok()?.change.as_ref())
        {
            db.publish_durable_change(change);
        }
    }
    complete(batch, outcome, subscribers);
}

fn same_batch(store: &Store, first: &Admission, next: &Admission) -> bool {
    next.fence.is_none() && store.same_space(first, next)
}

#[cfg(test)]
pub(crate) fn run(
    mut receiver: mpsc::Receiver<Admission>,
    db: &std::sync::Mutex<Store>,
    subscribers: &Subscribers,
) {
    let mut arrivals = VecDeque::with_capacity(MAX_BATCH);
    while let Some(first) = receiver.blocking_recv() {
        arrivals.push_back(first);
        while arrivals.len() < MAX_BATCH {
            let Ok(next) = receiver.try_recv() else { break };
            arrivals.push_back(next);
        }

        while !arrivals.is_empty() {
            finish_turn(&mut arrivals, subscribers, |batch, count| {
                crate::with_store_lock(db, |store| submit_prefix(store, batch, count))
            });
        }
    }
}

#[cfg(test)]
fn submit_prefix(
    store: &mut Store,
    batch: &[Admission],
    count: &mut usize,
) -> Result<Vec<Result<Turn>>> {
    if batch[0].fence.is_none() {
        *count += batch[1..]
            .iter()
            .take_while(|next| same_batch(store, &batch[0], next))
            .count();
    }
    store.submit(&batch[..*count])
}

#[cfg(test)]
fn finish_turn(
    arrivals: &mut VecDeque<Admission>,
    subscribers: &Subscribers,
    submit: impl FnOnce(&[Admission], &mut usize) -> Result<Vec<Result<Turn>>>,
) {
    let mut count = 1;
    let result = submit(arrivals.make_contiguous(), &mut count);
    complete(arrivals.drain(..count), result, subscribers);
}

fn complete(
    admissions: impl IntoIterator<Item = Admission>,
    result: Result<Vec<Result<Turn>>>,
    subscribers: &Subscribers,
) {
    match result {
        Ok(outcomes) => {
            if let Some(change) = outcomes
                .iter()
                .filter_map(|outcome| outcome.as_ref().ok()?.change.as_ref())
                .next()
            {
                subscribers.publish(change.clone());
            }
            for (admission, outcome) in admissions.into_iter().zip(outcomes) {
                let _ = admission.reply.send(outcome);
            }
        }
        Err(error) => {
            for admission in admissions {
                let _ = admission.reply.send(Err(error.clone()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::Mutex, time::Duration};

    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    fn enqueue(
        sender: &mpsc::Sender<Admission>,
        workload: &str,
        id: u128,
    ) -> oneshot::Receiver<Result<Turn>> {
        let (reply, read) = oneshot::channel();
        sender
            .try_send(Admission {
                token: None,
                event: Event {
                    workload: workload.to_owned(),
                    action: "apply".into(),
                    args: json!({}),
                    id: Uuid::from_u128(id),
                    instance: None,
                },
                fence: None,
                incoming: None,
                attachments: None,
                reply,
            })
            .unwrap_or_else(|_| panic!("fixture admission queue is full"));
        read
    }

    #[tokio::test]
    async fn an_eligible_neighbor_runs_between_prefetched_transaction_prefixes() {
        let workers = Arc::new(Semaphore::new(1));
        let quiet_pending = Arc::new(AtomicUsize::new(0));
        let (hot, hot_queue) = mpsc::channel(4);
        let (quiet, quiet_queue) = mpsc::channel(1);
        let (started, mut order) = mpsc::unbounded_channel();
        let (release, hold) = oneshot::channel();
        let hold = Arc::new(Mutex::new(Some(hold)));

        // Each distinct workload prefix stands for a separate SQLite transaction.
        let execute = move |mut batch: VecDeque<Admission>| {
            let workload = batch[0].event.workload.clone();
            let count = batch
                .iter()
                .take_while(|next| next.event.workload == workload)
                .count();
            let ids: Vec<_> = batch
                .iter()
                .take(count)
                .map(|entry| entry.event.id.as_u128())
                .collect();
            started.send(ids.clone()).unwrap();
            if ids[0] == 1 {
                hold.lock()
                    .unwrap()
                    .take()
                    .unwrap()
                    .blocking_recv()
                    .unwrap();
            }
            for admission in batch.drain(..count) {
                let _ = admission.reply.send(Ok(Turn {
                    reply: json!(workload),
                    status: 200,
                    change: None,
                }));
            }
            batch
        };

        // A cancelled response does not retract an accepted event or split its prefix.
        drop(enqueue(&hot, "first", 1));
        let first = enqueue(&hot, "first", 2);
        let second = enqueue(&hot, "second", 3);
        let third = enqueue(&hot, "third", 4);
        drop(hot);
        let hot_worker = tokio::spawn(run_turns(
            hot_queue,
            workers.clone(),
            Arc::new(AtomicUsize::new(0)),
            || std::future::ready(Ok(())),
            |_, _| unreachable!("the fixture never refuses a turn"),
            execute.clone(),
        ));
        let observed = tokio::time::timeout(Duration::from_secs(5), order.recv())
            .await
            .unwrap();
        assert_eq!(observed, Some(vec![1, 2]));

        let quiet_reply = enqueue(&quiet, "neighbor", 5);
        drop(quiet);
        let quiet_worker = tokio::spawn(run_turns(
            quiet_queue,
            workers,
            quiet_pending.clone(),
            || std::future::ready(Ok(())),
            |_, _| unreachable!("the fixture never refuses a turn"),
            execute,
        ));
        // This test's async tasks share one runtime thread. Before we resume here,
        // the quiet task must have polled acquire and joined the semaphore queue.
        tokio::time::timeout(Duration::from_secs(5), async {
            while quiet_pending.load(Ordering::Relaxed) == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        release.send(()).unwrap();

        for expected in [vec![5], vec![3], vec![4]] {
            let observed = tokio::time::timeout(Duration::from_secs(5), order.recv())
                .await
                .unwrap();
            assert_eq!(observed, Some(expected));
        }
        for (reply, expected) in [
            (first, "first"),
            (quiet_reply, "neighbor"),
            (second, "second"),
            (third, "third"),
        ] {
            assert_eq!(reply.await.unwrap().unwrap().reply, expected);
        }
        hot_worker.await.unwrap();
        quiet_worker.await.unwrap();
    }
}
