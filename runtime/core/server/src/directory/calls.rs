//! Delivers the calls that one space made into another.
//!
//! A call is durable in the calling space before it is delivered, so a step
//! that fails leaves it there. Delivery starts again when either space
//! reopens after the failure, with the next request to the calling space, or
//! when the server restarts (XSPACE-13).

use super::{
    SpaceId,
    application::{Answer, Delivery},
    create::{Shared, Turn, Unavailable},
    routing::{RuleCause, RuleWriter},
};
use crate::{HostResult, interconnect::GateRefusal, lifecycle::now, protocol::ReasonClass};
use commonfabric_core_exec::space_instance::Role;
use std::{collections::BTreeSet, sync::Arc, time::Instant};

/// The calling space and the called space.
pub(super) type Pair = (SpaceId, SpaceId);

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Progress {
    /// A task is delivering the calls, in order.
    Running,
    /// The task ended with an error and left calls behind.
    Stalled,
}

impl Shared {
    /// Starts delivering the calls from `source`, whose turn the caller holds.
    pub(super) fn deliver_calls(
        self: &Arc<Self>,
        source: SpaceId,
        destinations: &BTreeSet<SpaceId>,
    ) {
        for &destination in destinations {
            self.start_calls((source, destination));
        }
    }

    /// Continues the deliveries that stopped at `space` or on the way to it.
    pub(super) fn resume_calls(self: &Arc<Self>, space: SpaceId) {
        let stalled: Vec<_> = self
            .calling
            .lock()
            .unwrap()
            .iter()
            .filter(|((source, destination), progress)| {
                **progress == Progress::Stalled && (*source == space || *destination == space)
            })
            .map(|(&pair, _)| pair)
            .collect();
        for pair in stalled {
            self.start_calls(pair);
        }
    }

    fn start_calls(self: &Arc<Self>, pair: Pair) {
        let earlier = self.calling.lock().unwrap().insert(pair, Progress::Running);
        if earlier == Some(Progress::Running) {
            return;
        }
        let shared = self.clone();
        self.tasks.spawn(async move {
            if let Err(error) = shared.deliver_between(pair).await
                && !shared.stop.is_cancelled()
            {
                crate::auth::log_error("Cross-space call delivery failed", error);
            }
        });
    }

    fn stall_calls(&self, pair: Pair) {
        self.calling.lock().unwrap().insert(pair, Progress::Stalled);
    }

    async fn deliver_between(self: &Arc<Self>, pair: Pair) -> HostResult<()> {
        let (source, destination) = pair;
        loop {
            let next = move |shared: &Arc<Self>, turn: &mut Turn| {
                let delivery = match turn.slot.live.as_ref() {
                    Some(live) => live.next_call(&destination)?,
                    None => None,
                };
                // Under this turn, a new call finds either this task or none.
                if delivery.is_none() {
                    shared.calling.lock().unwrap().remove(&pair);
                }
                Ok(delivery)
            };
            let Some(delivery) = self.call_turn(pair, source, next).await? else {
                return Ok(());
            };
            let receive = |shared: &Arc<Self>, turn: &mut Turn| {
                let answer = shared.receive_call(turn, &delivery)?;
                Ok((delivery, answer))
            };
            let (delivery, answer) = self.call_turn(pair, destination, receive).await?;
            let person = delivery.principal().0;
            let answer = match answer {
                Some(answer) => answer,
                None if self.turn_once_admitted(person).await.is_some() => continue,
                None => Answer::refused(ReasonClass::Unavailable),
            };
            let settle = |shared: &Arc<Self>, turn: &mut Turn| {
                if turn.slot.live.is_none() {
                    return Ok(());
                }
                turn.slot.update(|live| {
                    let mut live = live.settle_call(delivery, answer, &shared.policy)?;
                    shared.finish_sources(&mut live)?;
                    Ok(live)
                })
            };
            self.call_turn(pair, source, settle).await?;
        }
    }

    /// Takes one step of a delivery under the turn of the space `id`. A step
    /// that fails stalls the pair.
    async fn call_turn<T: Send + 'static>(
        self: &Arc<Self>,
        pair: Pair,
        id: SpaceId,
        step: impl FnOnce(&Arc<Self>, &mut Turn) -> HostResult<T> + Send + 'static,
    ) -> HostResult<T> {
        // The turn comes before the worker, as in the delivery of effects.
        let Some(mut turn) = self.turn_once_admitted(id).await else {
            self.stall_calls(pair);
            return Err("Space is not on this server".into());
        };
        let permit = self.deliveries.clone().acquire_owned().await?;
        let shared = self.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let result = turn.slot.wake(&shared, id).and_then(|()| {
                let _use = shared.authority.read().expect("authority turn");
                step(&shared, &mut turn)
            });
            // The space can reopen once this turn ends, and then continues
            // the deliveries that have stalled.
            if result.is_err() {
                shared.stall_calls(pair);
            }
            turn.slot.last_activity = Instant::now();
            if turn
                .slot
                .live
                .as_ref()
                .is_some_and(|l| l.application.pending)
            {
                shared.deliver(turn);
            }
            result
        })
        .await
        .unwrap_or_else(|error| {
            self.stall_calls(pair);
            Err(error.into())
        })
    }

    /// Runs a call in the space that has the turn. Returns `None` while the
    /// verb needs the caller's Home and that space has no turn to give.
    fn receive_call(
        self: &Arc<Self>,
        turn: &mut Turn,
        delivery: &Delivery,
    ) -> HostResult<Option<Answer>> {
        let Some(live) = turn.slot.live.as_ref() else {
            return Ok(Some(Answer::refused(ReasonClass::NotFound)));
        };
        let id = turn.id;
        let person = delivery.principal().0;
        if person != id
            && live.call_reads_home(delivery)?
            && let Err(error) = self.load_home(person)
        {
            return if error.is::<Unavailable>() || error.is::<GateRefusal>() {
                Ok(None)
            } else {
                Err(error)
            };
        }
        let charge = || {
            let mut spaces = self.ingress.lock().unwrap();
            spaces.get_mut(&id).is_none_or(|space| {
                space
                    .charge(delivery.principal(), Role::Owner, now())
                    .is_ok()
            })
        };
        let mut answer = None;
        turn.slot.update(|live| {
            let before = live.application.changed.as_ref().map(|c| c.0);
            let (mut live, reply) = live.receive_call(delivery, &self.policy, charge)?;
            self.finish_sources(&mut live)?;
            if before != live.application.changed.as_ref().map(|c| c.0) {
                let writer = RuleWriter::new(delivery.principal(), None);
                self.invalidate_from(id, Some(RuleCause::detached(writer)))?;
            }
            answer = Some(reply);
            Ok(live)
        })?;
        if turn.slot.home(id) {
            self.publish_home(id, &turn.slot)?;
        }
        answer.map(Some).ok_or_else(|| "Missing call answer".into())
    }
}
