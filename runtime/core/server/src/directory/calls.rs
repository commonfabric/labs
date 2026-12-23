//! Delivers the calls that one space made into another.
//!
//! A call is durable in the calling space before it is delivered, so a step
//! that fails leaves it there. Delivery starts again when either space opens,
//! with the next request to the calling space, or when the server restarts
//! (XSPACE-13).

use super::{
    SpaceId,
    application::{Answer, Delivery},
    create::{Shared, Turn, Unavailable},
    routing::{RuleCause, RuleWriter},
};
use crate::{HostResult, interconnect::GateRefusal, lifecycle::now, protocol::ReasonClass};
use commonfabric_core_exec::space_instance::{Busy, PrincipalId, Role};
use std::{collections::BTreeSet, sync::Arc, time::Instant};

/// The calls by one person from one space to another. They run in the order
/// they were made, and do not wait for the calls of anybody else.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Route {
    source: SpaceId,
    destination: SpaceId,
    person: PrincipalId,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Progress {
    /// A task is delivering the calls, in order.
    Running,
    /// No task is delivering the calls. The last one ended with an error, or
    /// none could start yet.
    Stalled,
}

impl Shared {
    /// Starts delivering the calls from `source`, whose turn the caller holds.
    pub(super) fn deliver_calls(
        self: &Arc<Self>,
        source: SpaceId,
        routes: &BTreeSet<(SpaceId, PrincipalId)>,
    ) {
        for &(destination, person) in routes {
            self.start_calls(Route {
                source,
                destination,
                person,
            });
        }
    }

    /// Whether a task is delivering calls that `source` made.
    pub(super) fn delivers_calls(&self, source: SpaceId) -> bool {
        let calling = self.calling.lock().unwrap();
        let mut routes = calling.iter();
        routes.any(|(route, progress)| route.source == source && *progress == Progress::Running)
    }

    /// Continues the deliveries that stopped at `space` or on the way to it,
    /// or all that stopped if there is no `space`.
    pub(super) fn resume_calls(self: &Arc<Self>, space: Option<SpaceId>) {
        let stalled: Vec<_> = self
            .calling
            .lock()
            .unwrap()
            .iter()
            .filter(|(route, progress)| {
                let ends = [route.source, route.destination];
                **progress == Progress::Stalled && space.is_none_or(|space| ends.contains(&space))
            })
            .map(|(&route, _)| route)
            .collect();
        for route in stalled {
            self.start_calls(route);
        }
    }

    fn start_calls(self: &Arc<Self>, route: Route) {
        let mut calling = self.calling.lock().unwrap();
        // A space can open before the host's runtime is known. Reading it
        // under this lock lets `adopt_runtime` find every route left here.
        let Some(host) = self.runtime.get() else {
            calling.insert(route, Progress::Stalled);
            return;
        };
        let earlier = calling.insert(route, Progress::Running);
        drop(calling);
        if earlier == Some(Progress::Running) {
            return;
        }
        let shared = self.clone();
        let delivery = async move {
            if let Err(error) = shared.deliver_along(route).await
                && !shared.stop.is_cancelled()
            {
                crate::auth::log_error("Cross-space call delivery failed", error);
            }
        };
        self.tasks.spawn_on(delivery, host);
    }

    fn stall_calls(&self, route: Route) {
        let mut calling = self.calling.lock().unwrap();
        calling.insert(route, Progress::Stalled);
    }

    async fn deliver_along(self: &Arc<Self>, route: Route) -> HostResult<()> {
        let Route {
            source,
            destination,
            person,
        } = route;
        loop {
            let next = move |shared: &Arc<Self>, turn: &mut Turn| {
                let delivery = match turn.slot.live.as_ref() {
                    Some(live) => live.next_call(&destination, person)?,
                    None => None,
                };
                // Under this turn, a new call finds either this task or none.
                if delivery.is_none() {
                    shared.calling.lock().unwrap().remove(&route);
                }
                Ok(delivery)
            };
            let Some(delivery) = self.call_turn(route, source, next).await? else {
                return Ok(());
            };
            let receive = |shared: &Arc<Self>, turn: &mut Turn| {
                let answer = shared.receive_call(turn, &delivery)?;
                Ok((delivery, answer))
            };
            let (delivery, answer) = self.call_turn(route, destination, receive).await?;
            let answer = match answer {
                Some(answer) => answer,
                None if self.open_home(route).await? => continue,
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
            self.call_turn(route, source, settle).await?;
        }
    }

    /// Opens the caller's Home when that space has a turn to give, so that the
    /// next attempt finds it published. Returns whether this server holds it.
    async fn open_home(self: &Arc<Self>, route: Route) -> HostResult<bool> {
        let Some(turn) = self.turn_once_admitted(route.person.0).await else {
            return Ok(false);
        };
        let permit = self.deliveries.clone().acquire_owned().await?;
        let shared = self.clone();
        let opened = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            shared.publish_loaded(turn)
        });
        let opened = opened.await;
        opened
            .map_err(Into::into)
            .flatten()
            .inspect_err(|_| self.stall_calls(route))?;
        Ok(true)
    }

    /// Takes one step of a delivery under the turn of the space `id`. A step
    /// that fails stalls the route.
    async fn call_turn<T: Send + 'static>(
        self: &Arc<Self>,
        route: Route,
        id: SpaceId,
        step: impl FnOnce(&Arc<Self>, &mut Turn) -> HostResult<T> + Send + 'static,
    ) -> HostResult<T> {
        // The turn comes before the worker, as in the delivery of effects.
        let Some(mut turn) = self.turn_once_admitted(id).await else {
            if id == route.source {
                // The calls left with the space that made them.
                self.calling.lock().unwrap().remove(&route);
            } else {
                self.stall_calls(route);
            }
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
                shared.stall_calls(route);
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
            self.stall_calls(route);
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
        // An earlier delivery can have run before the space was deleted.
        let Some(live) = turn.slot.live.as_mut() else {
            return Ok(Some(Answer::refused(ReasonClass::Expired)));
        };
        if let Some(answer) = live.settled_call(delivery)? {
            return Ok(Some(answer));
        }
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
            let space = spaces.get_mut(&id).ok_or(Busy)?;
            space.charge(delivery.principal(), Role::Owner, now())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directory::Directory;

    #[test]
    fn a_delivery_waits_until_the_runtime_of_the_host_is_known() -> HostResult<()> {
        let root = tempfile::tempdir()?;
        let directory = Directory::open(root.path(), Default::default())?;
        let shared = &directory.shared;
        let route = Route {
            source: [1; 32],
            destination: [2; 32],
            person: PrincipalId([3; 32]),
        };
        shared.start_calls(route);
        let progress = || shared.calling.lock().unwrap().get(&route).copied();
        assert!(progress() == Some(Progress::Stalled));
        let runtime = tokio::runtime::Runtime::new()?;
        runtime.block_on(async {
            // The first request to any space makes the runtime known. The
            // delivery then finds no call and ends.
            drop(shared.turn([4; 32]).await);
            shared.tasks.close();
            shared.tasks.wait().await;
        });
        assert!(progress().is_none());
        Ok(())
    }
}
