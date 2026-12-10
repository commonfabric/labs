//! Bounded admission of socket events to the SQLite writer.

use std::{collections::VecDeque, sync::Arc};
use tokio::sync::{Semaphore, mpsc, oneshot};

use crate::{
    Event, Failure, Result, Subscribers,
    directory::Space,
    store::{Store, Turn},
};

// HTTP bodies are capped at 32 KiB, bounding a drain to 4 MiB of wire input.
const MAX_BATCH: usize = 128;
const QUEUE_CAPACITY: usize = 1024;

pub(crate) struct Admission {
    pub(crate) token: Option<String>,
    pub(crate) event: Event,
    pub(crate) reply: oneshot::Sender<Result<Turn>>,
}

#[derive(Clone)]
pub(crate) struct Sequencer(mpsc::Sender<Admission>);

impl Sequencer {
    pub(crate) fn start(
        db: Arc<Space>,
        subscribers: Arc<Subscribers>,
        workers: Arc<Semaphore>,
    ) -> Self {
        let (sender, mut receiver) = mpsc::channel(QUEUE_CAPACITY);
        tokio::spawn(async move {
            while let Some(first) = receiver.recv().await {
                let Ok(permit) = workers.clone().acquire_owned().await else {
                    break;
                };
                let mut batch = VecDeque::from([first]);
                while batch.len() < MAX_BATCH {
                    let Ok(next) = receiver.try_recv() else { break };
                    batch.push_back(next);
                }
                let store = db.clone();
                let changes = subscribers.clone();
                // Only this task owns the receiver. It joins the fair semaphore
                // queue again after each turn without retaining a worker.
                let joined = tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    drain(batch, &changes, |batch, count| {
                        store.with(|s| submit_prefix(s, batch, count))
                    });
                })
                .await;
                if let Err(e) = joined {
                    Failure::internal(e);
                }
            }
        });
        Self(sender)
    }

    pub(crate) async fn submit(&self, token: Option<String>, event: Event) -> Result<Turn> {
        let (reply, receive) = oneshot::channel();
        self.0
            .try_send(Admission {
                token,
                event,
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
    *count += batch[1..]
        .iter()
        .take_while(|next| store.same_space(&batch[0], next))
        .count();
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
