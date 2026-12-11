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
        let (sender, mut receiver) = mpsc::channel(QUEUE_CAPACITY);
        let active = Arc::new(AtomicUsize::new(0));
        let current = active.clone();
        tokio::spawn(async move {
            while let Some(first) = receiver.recv().await {
                current.store(1, Ordering::Relaxed);
                let Ok(permit) = workers.clone().acquire_owned().await else {
                    break;
                };
                let mut batch = VecDeque::from([first]);
                while batch.len() < MAX_BATCH {
                    let Ok(next) = receiver.try_recv() else { break };
                    batch.push_back(next);
                }
                current.store(batch.len(), Ordering::Relaxed);
                let store = db.clone();
                let changes = subscribers.clone();
                // Only this task owns the receiver. It joins the fair semaphore
                // queue again after each batch without retaining a worker.
                let joined = tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    drain(batch, &changes, |batch, count| {
                        let outcome = store.with(|s| submit_prefix(s, batch, count));
                        if let Ok(turns) = &outcome {
                            for change in turns
                                .iter()
                                .filter_map(|turn| turn.as_ref().ok()?.change.as_ref())
                            {
                                store.publish_durable_change(change);
                            }
                        }
                        outcome
                    });
                })
                .await;
                current.store(0, Ordering::Relaxed);
                if let Err(e) = joined {
                    Failure::internal(e);
                }
            }
        });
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

        drain(
            std::mem::take(&mut arrivals),
            subscribers,
            |batch, count| crate::with_store_lock(db, |store| submit_prefix(store, batch, count)),
        );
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

fn drain(
    mut arrivals: VecDeque<Admission>,
    subscribers: &Subscribers,
    mut submit: impl FnMut(&[Admission], &mut usize) -> Result<Vec<Result<Turn>>>,
) {
    while !arrivals.is_empty() {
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
}
