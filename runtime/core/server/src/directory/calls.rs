//! Delivers the calls that one space made into another.
//!
//! A call is durable in the calling space before it is delivered, so a step
//! that fails leaves it there. Delivery starts again when either space opens,
//! when the caller's Home opens if the called verb reads it, with the next
//! request to the calling space, or when the server restarts (XSPACE-13).

use super::{
    SpaceId,
    application::{Answer, Delivered, Delivery},
    create::{Shared, Turn, Unavailable},
};
use crate::{HostResult, interconnect::GateRefusal, lifecycle::now, protocol::ReasonClass};
use commonfabric_core_exec::space_instance::{Busy, PrincipalId, QueueSlot};
use std::{
    collections::BTreeSet,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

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

/// Whether a delivery can read a space that it needs.
enum Source {
    Open,
    /// The server tries to open the space again later.
    Closed,
    Elsewhere,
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

    /// Continues the deliveries that stopped at `space`, on the way to it, or
    /// because the called verb reads it as the caller's Home. Continues all that
    /// stopped if there is no `space`.
    pub(super) fn resume_calls(self: &Arc<Self>, space: Option<SpaceId>) {
        let stalled: Vec<_> = self
            .calling
            .lock()
            .unwrap()
            .iter()
            .filter(|(route, progress)| {
                let needs = [route.source, route.destination, route.person.0];
                **progress == Progress::Stalled && space.is_none_or(|space| needs.contains(&space))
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
        let mut waited = false;
        // An attempt that has to wait for another space keeps its place, so
        // the person's rate counts the call once.
        let mut admitted = None;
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
            let Some(mut delivery) = self.call_turn(route, source, next).await? else {
                return Ok(());
            };
            let mut slot = admitted.take();
            let receive = move |shared: &Arc<Self>, turn: &mut Turn| {
                let delivered = match delivery.create(shared, turn)? {
                    Some(answer) => answer,
                    None => shared.receive_call(turn, &delivery, &mut slot)?,
                };
                Ok((delivery, delivered, slot))
            };
            let (delivery, delivered, slot) = self.call_turn(route, destination, receive).await?;
            let answer = match delivered {
                Delivered::Answered(answer) => answer,
                Delivered::Needs(space) => match self.open_source(route, space).await? {
                    Source::Open => {
                        admitted = slot;
                        continue;
                    }
                    Source::Closed => return Ok(()),
                    Source::Elsewhere => Answer::refused(ReasonClass::Unavailable),
                },
                Delivered::Undecided(limits) => {
                    tokio::select! {
                        _ = self.stop.cancelled() => return Ok(()),
                        () = self.word(&limits) => {
                            admitted = slot;
                            continue;
                        }
                    }
                }
                // A rate counts the events of one second.
                Delivered::Full if !waited => {
                    waited = true;
                    let rest = Duration::from_millis(1000 - now() % 1000);
                    tokio::select! {
                        _ = self.stop.cancelled() => return Ok(()),
                        _ = tokio::time::sleep(rest) => continue,
                    }
                }
                Delivered::Full => Answer::refused(ReasonClass::Budget),
            };
            drop(slot);
            waited = false;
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

    /// Waits until `space` has a turn to give, and publishes it if it is a
    /// Home, so that the next attempt can read it. If that fails, or the space
    /// cannot be opened now, the route stalls.
    async fn open_source(self: &Arc<Self>, route: Route, space: SpaceId) -> HostResult<Source> {
        let Some(mut turn) = self.turn_once_admitted(space).await else {
            return Ok(Source::Elsewhere);
        };
        let permit = self.deliveries.clone().acquire_owned().await?;
        let shared = self.clone();
        let opened = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let loaded = shared.publish_loaded(&mut turn);
            let closed = turn.slot.fenced();
            // The space opens again under this turn, and then continues the
            // routes that have stalled.
            if closed || loaded.is_err() {
                shared.stall_calls(route);
            }
            // A closed space logs why.
            if closed {
                return Ok(Source::Closed);
            }
            loaded.map(|()| Source::Open)
        });
        opened.await.unwrap_or_else(|error| {
            self.stall_calls(route);
            Err(error.into())
        })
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

    /// Runs a call in the space that has the turn.
    pub(super) fn receive_call(
        self: &Arc<Self>,
        turn: &mut Turn,
        delivery: &Delivery,
        admitted: &mut Option<QueueSlot>,
    ) -> HostResult<Delivered> {
        // An earlier delivery can have run before the space was deleted.
        let Some(live) = turn.slot.live.as_mut() else {
            return Ok(Delivered::refused(ReasonClass::Expired));
        };
        if let Some(answer) = live.settled_call(delivery)? {
            return Ok(Delivered::Answered(answer));
        }
        let id = turn.id;
        let previous_members = live.core.membership_position();
        let person = delivery.principal().0;
        // The rules and the views of the called pattern can read the caller's
        // Home as well, so it is loaded also for a verb that does not.
        if person != id
            && let Some(needed) = live.call_reads_home(delivery)?
        {
            let waits = match self.load_home(person) {
                Ok(()) => self.homes.waits(person),
                Err(error) if error.is::<Unavailable>() || error.is::<GateRefusal>() => true,
                Err(error) => return Err(error),
            };
            if needed && waits {
                return Ok(Delivered::Needs(person));
            }
        }
        let charge = |cap| {
            let mut spaces = self.ingress.lock().unwrap();
            let space = spaces.get_mut(&id).ok_or(Busy)?;
            space.charge(delivery.principal(), cap, now())
        };
        let maker = delivery.maker();
        let home = turn.slot.home(id);
        let mut delivered = None;
        let updated = turn.slot.update(|mut live| {
            let before = live.application.changed.as_ref().map(|c| c.0);
            // An event that waits for its rule's allowance keeps this session.
            let open = maker.as_ref().filter(|peer| !peer.detached);
            live.application.writer = open.map(Arc::downgrade).unwrap_or_default();
            let (mut live, reply) = live.receive_call(delivery, &self.policy, admitted, charge)?;
            live.application.writer = Weak::new();
            self.finish_sources(&mut live)?;
            if before != live.application.changed.as_ref().map(|c| c.0) {
                self.invalidate_from(id, Some(delivery.cause(maker.as_ref())))?;
            }
            delivered = Some(reply);
            Ok(live)
        });
        let updated =
            updated.and_then(|()| self.finish_membership(id, &mut turn.slot, previous_members));
        // A Home that failed must not stay published.
        if home {
            self.publish_home(id, &mut turn.slot)?;
        }
        updated?;
        if let Some(live) = &turn.slot.live {
            self.deliver_calls(id, &live.application.calls.routes);
        }
        delivered.ok_or_else(|| "Missing call answer".into())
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
