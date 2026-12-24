//! Runs browser requests through the directory's single-writer lanes.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use commonfabric_core_exec::outbox::{SinkId, SinkSpec, State, can_resume};
use commonfabric_core_store::{
    binding::Store,
    events::{
        Admission, AdmissionConfig, EventTarget, IngressReservations, PrincipalId, ReadAdmission,
    },
    labels::LabelStore,
    sequencer::{BatchLimits, Sequencer, SequencerState},
};

use crate::{
    HostResult,
    connectors::{OutboxDispatcher, RESPONSE_SHARE, Registry, Turns},
    directory::SpaceId,
    exec_core::ExecSpaceCore,
    protocol::{FirstMessage, SubscribeMessage},
    queue::{BatchDelivery, CoreRead, SpaceCore, SpaceResources, ViewReply, journal},
    session::ActingSession,
};
/// The effect-enabled writer owns the dispatcher, the verified installation
/// and one sequencer epoch. Connector tasks only wake it to consume replies.
pub struct EffectWriter {
    id: SpaceId,
    core: ExecSpaceCore,
    registry: Registry,
    sequencing: SequencerState,
    effects: Effects,
}

/// Owns the store while a space has connector bindings. Demand and browser
/// ingress blocks both advance the dispatcher's restore journal.
pub(crate) struct Effects {
    dispatcher: Option<OutboxDispatcher>,
    admission: ReadAdmission,
    turns: Turns,
    pub(crate) deferred_demand: bool,
}

pub(crate) fn ingress(
    store: &mut Store,
) -> HostResult<commonfabric_core_store::events::IngressBlock> {
    let (bound, append) = journal(store)?;
    Ok(
        IngressReservations::open(store, AdmissionConfig::default().block_size, bound, append)?
            .take_block(store)?,
    )
}

impl EffectWriter {
    /// Reconciles interrupted attempts before accepting new work.
    pub fn open(
        id: SpaceId,
        mut store: Store,
        mut core: ExecSpaceCore,
        registry: Registry,
        limits: BatchLimits,
    ) -> HostResult<Self> {
        core.open(&mut store)?;
        let mut sequencing = SequencerState::open(&mut store, limits)?;
        let mut effects = Effects::open(store, registry.specs())?;
        let now = effects.now(&mut sequencing)?;
        let until = Instant::now() + RESPONSE_SHARE;
        effects.dispatcher()?.start_ready(&registry, now, until)?;
        Ok(Self {
            id,
            core,
            registry,
            effects,
            sequencing,
        })
    }

    /// Waits for connector data or the first durable deadline, whichever
    /// comes first. A retry may become ready without any active channel.
    pub async fn next_delivery(&mut self) -> HostResult<Option<BatchDelivery>> {
        use std::task::Poll;
        let mut timer = None::<(i64, std::pin::Pin<Box<tokio::time::Sleep>>)>;
        std::future::poll_fn(|cx| {
            let (delivery, deadline) = self.drive(cx.waker())?;
            if delivery.is_some() {
                return Poll::Ready(Ok(delivery));
            }
            let Some(deadline) = deadline else {
                let dispatcher = self.effects.dispatcher()?;
                if dispatcher.outbox().ready()?.is_empty() {
                    return Poll::Ready(Ok(None));
                }
                return Poll::Pending;
            };
            if timer.as_ref().is_none_or(|(due, _)| *due != deadline) {
                let delay = deadline
                    .saturating_sub(self.effects.now(&mut self.sequencing)?)
                    .max(0) as u64;
                timer = Some((
                    deadline,
                    Box::pin(tokio::time::sleep(Duration::from_millis(delay))),
                ));
            }
            if let Some((_, sleep)) = &mut timer
                && sleep.as_mut().poll(cx).is_ready()
            {
                timer = None;
                cx.waker().wake_by_ref();
            }
            Poll::Pending
        })
        .await
    }

    /// Registers demand only after the browser release check succeeds.
    pub fn subscribe(
        &mut self,
        actor: ActingSession,
        request: SubscribeMessage,
    ) -> HostResult<(ViewReply<FirstMessage>, Vec<BatchDelivery>)> {
        if request.space != self.id {
            return Err("Wrong subscription space".into());
        }
        let store = self.effects.dispatcher()?.store_mut();
        let mut labels = LabelStore::open(store)?;
        self.core.prepare_view(store, &labels, actor, &request)?;
        let seq = Sequencer::resume(store, &mut self.sequencing);
        let reply = self.core.subscribe_effects(
            CoreRead {
                sequencer: &seq,
                labels: &mut labels,
                worlds: &mut Default::default(),
            },
            actor,
            request,
        )?;
        let mut deliveries = vec![];
        if matches!(reply, ViewReply::Delivery(_)) {
            deliveries =
                self.effects
                    .activate(&mut self.core, &self.registry, &mut self.sequencing)?;
            if !deliveries.is_empty() {
                let now = self.effects.now(&mut self.sequencing)?;
                // The lane sends the rest in its next turns.
                let until = Instant::now() + RESPONSE_SHARE;
                self.effects
                    .dispatcher()?
                    .start_ready(&self.registry, now, until)?;
            }
        }
        Ok((reply, deliveries))
    }

    /// Returns the first settled delivery. A pending connector releases the
    /// writer until a frame or its deadline wakes the task.
    pub fn drive(
        &mut self,
        wake: &std::task::Waker,
    ) -> HostResult<(Option<BatchDelivery>, Option<i64>)> {
        self.effects
            .drive(&mut self.core, &self.registry, &mut self.sequencing, wake)
    }
}

impl Effects {
    pub(crate) fn open(mut store: Store, specs: &BTreeMap<SinkId, SinkSpec>) -> HostResult<Self> {
        let block = ingress(&mut store)?;
        let admission = ReadAdmission::open(&store, AdmissionConfig::default(), block)?;
        let dispatcher = OutboxDispatcher::open(store, specs.clone())?;
        Ok(Self {
            dispatcher: Some(dispatcher),
            deferred_demand: false,
            turns: Default::default(),
            admission,
        })
    }

    pub(crate) fn dispatcher(&mut self) -> HostResult<&mut OutboxDispatcher> {
        self.dispatcher
            .as_mut()
            .ok_or_else(|| "Closed effect writer".into())
    }

    pub(crate) fn store(&self) -> &Store {
        self.dispatcher
            .as_ref()
            .expect("open effect writer")
            .outbox()
            .store()
    }

    pub(crate) fn into_store(self) -> HostResult<Store> {
        Ok(self.dispatcher.ok_or("Closed effect writer")?.into_store())
    }

    /// Refilling a block reopens the dispatcher. Recovery would fence a
    /// live non-idempotent attempt as interrupted, so wait for its reply.
    pub(crate) fn can_reserve(&mut self, specs: &BTreeMap<SinkId, SinkSpec>) -> HostResult<bool> {
        let outbox = self.dispatcher()?.outbox();
        for id in outbox.ready()? {
            if let Some(request) = outbox.request(id)?
                && request.state == State::Reserved
                && !can_resume(&request, specs)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Resumes response allocation beyond the newly reserved block.
    pub(crate) fn reserve(&mut self) -> HostResult<commonfabric_core_store::events::IngressBlock> {
        let dispatcher = self.dispatcher.take().ok_or("Closed effect writer")?;
        let (dispatcher, block) = dispatcher.reserve_browser_block()?;
        self.dispatcher = Some(dispatcher);
        Ok(block)
    }

    fn now(&mut self, sequencing: &mut SequencerState) -> HostResult<i64> {
        let seq = Sequencer::resume(self.dispatcher()?.store_mut(), sequencing);
        Ok(seq
            .coarse_time_ms()
            .max(i64::try_from(std::time::UNIX_EPOCH.elapsed()?.as_secs())?.saturating_mul(1000)))
    }

    fn admit(
        &mut self,
        actor: PrincipalId,
        target: EventTarget,
        key: Vec<u8>,
        created: i64,
        now: i64,
    ) -> HostResult<Admission> {
        if self.admission.needs_ingress() {
            let block = self.reserve()?;
            self.admission.supply_ingress(block);
        }
        self.admission.clear_completed_retries();
        let decision = self
            .admission
            .admit(actor, target, Some(key), created, now)?
            .ok_or("Missing ingress")?;
        Ok(decision)
    }

    /// Activates each distinct sponsored demand under its durable retry key.
    pub(crate) fn activate(
        &mut self,
        core: &mut ExecSpaceCore,
        registry: &Registry,
        sequencing: &mut SequencerState,
    ) -> HostResult<Vec<BatchDelivery>> {
        let mut deliveries = vec![];
        self.deferred_demand = false;
        let now = self.now(sequencing)?;
        for (key, demand) in core.demanded_effects(registry, now) {
            if self.admission.needs_ingress() && !self.can_reserve(registry.specs())? {
                self.deferred_demand = true;
                break;
            }
            let Admission::New(entry) =
                self.admit(demand.installer, demand.target, key, now, now)?
            else {
                continue;
            };
            let store = self.dispatcher()?.store_mut();
            let mut labels = LabelStore::open(store)?;
            let mut seq = Sequencer::resume(store, sequencing);
            let resources = SpaceResources {
                sequencer: &mut seq,
                labels: &mut labels,
                worlds: &mut Default::default(),
                admission_work: Default::default(),
            };
            let delivery = core.activate_demand(resources, registry, &demand, entry, now)?;
            deliveries.push(delivery);
        }
        Ok(deliveries)
    }

    /// Sends requests and records responses for a bounded time, and runs the
    /// event of at most one response, so queued browser work can interleave.
    /// While requests wait to be sent, most turns run none (EFFECT-83).
    pub(crate) fn drive(
        &mut self,
        core: &mut ExecSpaceCore,
        registry: &Registry,
        sequencing: &mut SequencerState,
        wake: &std::task::Waker,
    ) -> HostResult<(Option<BatchDelivery>, Option<i64>)> {
        let now = self.now(sequencing)?;
        let dispatcher = self.dispatcher()?;
        // Expiry uses wall time even between coarse sequencer ticks.
        let wall = i64::try_from(std::time::UNIX_EPOCH.elapsed()?.as_millis())?;
        let deadline = dispatcher.drive(registry, now.max(wall), wake, RESPONSE_SHARE)?;
        let unsent = dispatcher.has_unsent();
        if self.turns.only_sends(unsent) {
            return Ok((None, deadline));
        }
        let dispatcher = self.dispatcher()?;
        let delivery = core.receive_effect(dispatcher, registry, sequencing, now)?;
        if delivery.is_some() {
            wake.wake_by_ref();
        }
        Ok((delivery, deadline))
    }
}
