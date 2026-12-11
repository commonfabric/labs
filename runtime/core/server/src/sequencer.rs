//! Bounded admission of socket events to the SQLite writer.

use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::{Semaphore, mpsc, oneshot};

use crate::{
    Event, Failure, Result, Subscribers,
    directory::Space,
    store::{Store, Turn},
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

#[derive(Clone)]
pub(crate) struct Sequencer {
    sender: mpsc::Sender<Admission>,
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
        tokio::spawn(run_turns(
            receiver,
            workers,
            active.clone(),
            move |mut arrivals| {
                finish_turn(&mut arrivals, &subscribers, |batch, count| {
                    let outcome = db.with(|store| submit_prefix(store, batch, count));
                    if let Ok(turns) = &outcome {
                        for change in turns
                            .iter()
                            .filter_map(|turn| turn.as_ref().ok()?.change.as_ref())
                        {
                            db.publish_durable_change(change);
                        }
                    }
                    outcome
                });
                arrivals
            },
        ));
        Self { sender, active }
    }

    pub(crate) fn gauges(&self) -> (usize, usize) {
        (
            self.sender.max_capacity() - self.sender.capacity(),
            self.active.load(Ordering::Relaxed),
        )
    }

    pub(crate) async fn submit(&self, token: Option<String>, event: Event) -> Result<Turn> {
        self.enqueue(token, event, None, None, None).await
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
            .try_send(Admission {
                token,
                event,
                fence,
                incoming,
                attachments,
                reply,
            })
            .map_err(|_| {
                Failure::new(
                    503,
                    "The event queue is unavailable. Retry with the same event ID",
                )
            })?;
        receive.await.map_err(Failure::internal)?
    }
}

async fn run_turns(
    mut receiver: mpsc::Receiver<Admission>,
    workers: Arc<Semaphore>,
    active: Arc<AtomicUsize>,
    turn: impl Fn(VecDeque<Admission>) -> VecDeque<Admission> + Clone + Send + 'static,
) {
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

fn submit_prefix(
    store: &mut Store,
    batch: &[Admission],
    count: &mut usize,
) -> Result<Vec<Result<Turn>>> {
    if batch[0].fence.is_none() {
        *count += batch[1..]
            .iter()
            .take_while(|next| next.fence.is_none() && store.same_space(&batch[0], next))
            .count();
    }
    store.submit(&batch[..*count])
}

fn finish_turn(
    arrivals: &mut VecDeque<Admission>,
    subscribers: &Subscribers,
    submit: impl FnOnce(&[Admission], &mut usize) -> Result<Vec<Result<Turn>>>,
) {
    let mut count = 1;
    let result = submit(arrivals.make_contiguous(), &mut count);
    match result {
        Ok(outcomes) => {
            if let Some(change) = outcomes
                .iter()
                .filter_map(|outcome| outcome.as_ref().ok()?.change.as_ref())
                .next()
            {
                subscribers.publish(change.clone());
            }
            for (admission, outcome) in arrivals.drain(..count).zip(outcomes) {
                let _ = admission.reply.send(outcome);
            }
        }
        Err(error) => {
            for admission in arrivals.drain(..count) {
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
