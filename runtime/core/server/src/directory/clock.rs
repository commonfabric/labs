//! Wakes a space when time alone changes what its subscribers see.
//!
//! A view that reads the date or a time bucket changes at the end of the period
//! with no write (T-VIEW-20). A demanded request with a freshness interval is
//! issued again in the same way (EFFECT-27), and a row that expires leaves its
//! views. Each release records the last second of the periods and the rows that
//! it read. A space keeps one timer, for the earliest of these seconds.

use super::{
    SpaceId,
    application::ProviderExpiry,
    create::{Shared, Turn},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
    time::Duration,
};

/// The time in milliseconds at which each space wakes, and its timer.
pub(super) type Timers = BTreeMap<SpaceId, (u64, tokio::task::AbortHandle)>;

/// The least delay before a wake that is already due. The space's other work
/// gets the turn in between when a refresh fails or takes longer than a period.
const RETRY: u64 = 1000;

/// The longest single sleep. The host's clock can be set, and the runtime's
/// timers can stand still while the host sleeps.
const SLEEP: Duration = Duration::from_secs(60);

impl Shared {
    /// Replaces the timer of the space `id` with one for the first second
    /// after `expiry`.
    pub(super) fn schedule_views(&self, id: SpaceId, expiry: ProviderExpiry) {
        let due = expiry
            .0
            .and_then(|end| u64::try_from(end.checked_add(1)?).ok()?.checked_mul(1000));
        let mut timers = self.view_timers.lock().expect("view timers");
        if timers.get(&id).map(|&(at, _)| at) == due {
            return;
        }
        if let Some((_, previous)) = timers.remove(&id) {
            previous.abort();
        }
        // A directory without a runtime serves no subscriptions.
        let (Some(due), Some(host)) = (
            due,
            tokio::runtime::Handle::try_current()
                .ok()
                .or_else(|| self.runtime.get().cloned()),
        ) else {
            return;
        };
        let now = crate::lifecycle::now();
        let at = if due > now { due } else { now + RETRY };
        let timer = self
            .tasks
            .spawn_on(wake(self.weak.clone(), self.stop.clone(), id, at), &host);
        timers.insert(id, (due, timer.abort_handle()));
    }

    /// Sends the views of a space again after an index was built.
    pub(super) fn refresh_searches(self: &Arc<Self>, turn: &mut Turn) {
        let refreshed = turn.slot.update(|mut live| {
            live.application.index_ready = false;
            let mut live = live.refresh_searches()?;
            self.finish_sources(&mut live)?;
            Ok(live)
        });
        // A page in another space does not wait for an index. Its search can
        // have passed a limit without one. A commit that is not published yet
        // refreshes such a page itself.
        let refreshed = refreshed.and_then(|()| match self.unpublished_cut(turn.id) {
            Some(_) => Ok(()),
            None => self.invalidate_from(turn.id, None),
        });
        if let Err(error) = refreshed {
            crate::auth::log_error("Cannot refresh the searches of a space", error);
        }
    }

    /// Sends the views of the space `id` that changed with the clock.
    async fn refresh_views(self: Arc<Self>, id: SpaceId) {
        let stop = self.stop.clone();
        // Every space that reads the date is due at midnight. Each holds its
        // turn while it waits for a delivery, so only a few may start.
        let ready = async {
            let (refresh, turn) = loop {
                let refresh = self.view_refreshes.clone().acquire_owned().await.ok()?;
                if let Ok(turn) = self.turn(id).await {
                    break (refresh, turn);
                }
                // A move can take long. The other spaces go first.
                drop(refresh);
                self.turn_once_admitted(id).await?;
            };
            let permit = self.deliveries.clone().acquire_owned().await.ok()?;
            Some((refresh, turn, permit))
        };
        let ready = tokio::select! {
            biased;
            _ = stop.cancelled() => return,
            ready = ready => ready,
        };
        {
            // The timer stays until here, so that other work of the space does
            // not start a second one. The refresh sets the next timer, which
            // must not cancel this task.
            let mut timers = self.view_timers.lock().expect("view timers");
            if timers
                .get(&id)
                .is_none_or(|(_, timer)| timer.id() != tokio::task::id())
            {
                return;
            }
            timers.remove(&id);
        }
        let Some((_refresh, mut turn, permit)) = ready else {
            return;
        };
        let refreshed = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            // A parked space has no subscriber.
            if turn.slot.fenced() || turn.slot.live.is_none() {
                return Ok(());
            }
            let _use = self.authority.read().expect("authority turn");
            let now = i64::try_from(crate::lifecycle::now() / 1000)?;
            turn.slot.update(|live| {
                let mut live = live.refresh_clock(now)?;
                self.finish_sources(&mut live)?;
                Ok(live)
            })?;
            if turn
                .slot
                .live
                .as_ref()
                .is_some_and(|live| live.application.pending)
            {
                self.deliver(turn);
            }
            crate::HostResult::Ok(())
        })
        .await;
        match refreshed {
            Ok(Ok(())) => {}
            Ok(Err(error)) => crate::auth::log_error("Cannot refresh views on time", error),
            Err(error) => crate::auth::log_error("Cannot refresh views on time", error),
        }
    }
}

/// Holds no reference to the directory while it sleeps.
async fn wake(
    shared: Weak<Shared>,
    stop: tokio_util::sync::CancellationToken,
    id: SpaceId,
    at: u64,
) {
    loop {
        let left = at.saturating_sub(crate::lifecycle::now());
        if left == 0 {
            break;
        }
        tokio::select! {
            _ = stop.cancelled() => return,
            _ = tokio::time::sleep(SLEEP.min(Duration::from_millis(left))) => {}
        }
    }
    if let Some(shared) = shared.upgrade() {
        shared.refresh_views(id).await;
    }
}
