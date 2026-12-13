//! Runs browser requests through the directory's single-writer lanes.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use commonfabric_core_exec::{
    client::BrowserSession,
    outbox::{State, can_resume},
    roles::{Role, SpaceRoles, role},
    rules::{Rule, Trigger},
};
use commonfabric_core_ir::plan::{PlanHash, RuleId, RulePrincipal, RuleTrigger};
use commonfabric_core_store::{
    binding::Store,
    events::{
        Admission, AdmissionConfig, EventTarget, IngressReservations, PrincipalId, ReadAdmission,
    },
    labels::LabelStore,
    park::ParkSchedule,
    sequencer::{BatchLimits, Sequencer, SequencerState},
    two_commit::{Space, Usage},
};

use super::{
    Turn,
    backend::{Backend, Work},
};
use crate::{
    HostResult,
    connectors::{OutboxDispatcher, Registry},
    directory::SpaceId,
    exec_core::{Bootstrap, ExecSpaceCore},
    http::PlanAssets,
    protocol::{FirstMessage, SubscribeMessage},
    queue::{
        BatchDelivery, CoreRead, Limits, Queue, Running, SpaceConfig, SpaceCore, SpaceResources,
        ViewReply, journal,
    },
    session::ActingSession,
};

/// Only active spaces retain verified code. Distinct hashes load independently.
pub(crate) struct Catalog {
    pub dir: PathBuf,
    pub libraries: BTreeMap<PlanHash, Vec<PlanHash>>,
    pub imports: Mutex<BTreeMap<PlanHash, PlanHash>>,
    pub hashes: BTreeMap<PlanHash, Mutex<Weak<PlanAssets>>>,
}

impl Catalog {
    pub fn for_asset(&self, hash: PlanHash) -> HostResult<Arc<PlanAssets>> {
        let root = if self.hashes.contains_key(&hash) {
            hash
        } else {
            *self
                .imports
                .lock()
                .map_err(|_| "Plan cache fault")?
                .get(&hash)
                .ok_or("Unknown plan")?
        };
        self.load(root)
    }

    pub fn load(&self, hash: PlanHash) -> HostResult<Arc<PlanAssets>> {
        let mut entry = self
            .hashes
            .get(&hash)
            .ok_or("Unknown plan")?
            .lock()
            .map_err(|_| "Plan cache fault")?;
        if let Some(assets) = entry.upgrade() {
            return Ok(assets);
        }
        let assets = Arc::new(PlanAssets::catalog(
            &self.dir,
            hash,
            &self.libraries[&hash],
        )?);
        if !assets.entries.contains_key(&hash) {
            return Err("Configured plan hash mismatch".into());
        }
        let mut imports = self.imports.lock().map_err(|_| "Plan cache fault")?;
        for &child in assets.entries.keys() {
            imports.insert(child, hash);
        }
        *entry = Arc::downgrade(&assets);
        Ok(assets)
    }
}

pub(crate) struct Deadline {
    pub rule: RuleId,
    pub installer: PrincipalId,
    pub due_ms: u64,
}

impl Deadline {
    fn resolve(&self, id: SpaceId, assets: &Arc<PlanAssets>, store: &Store) -> HostResult<Rule> {
        let assets = assets.current(store)?;
        let (&hash, asset) = assets.roots().next().ok_or("Missing plan")?;
        let plan = asset.installed.verified().executable();
        let row = crate::exec_core::install::configured(store, plan.header.lineage)?
            .filter(|row| row.owner.is_none() && row.plan == hash)
            .ok_or("Missing scheduled instance")?;
        let rule = plan.rules.get(&self.rule).ok_or("Missing scheduled rule")?;
        let RuleTrigger::Schedule { schedule } = &rule.trigger else {
            return Err("Expected a clock rule".into());
        };
        if !matches!(rule.principal, RulePrincipal::InstalledBy)
            || String::from_utf16(&schedule.to_utf16())? != self.due_ms.to_string()
            || !plan.queries[&rule.query].parameters.is_empty()
        {
            return Err("Incompatible installed rule schedule or principal".into());
        }
        Ok(Rule {
            id: self.rule.0,
            destination: id,
            trigger: Trigger::Schedule {
                due_ms: self.due_ms,
            },
            mode: rule.mode.clone(),
            principal: self.installer.0,
            installer: self.installer.0,
            plan: hash.0,
            target: EventTarget {
                instance: *row.id.as_bytes(),
                handler: self.rule.0,
                owning_row: None,
            },
            budget: rule.budget.clone(),
            cost: Usage {
                fuel: rule.budget.fuel,
                effects: 0,
            },
        })
    }
}

pub(crate) struct Browser {
    pub roles: BTreeMap<SpaceId, SpaceRoles>,
    pub remote: Option<std::sync::Weak<super::SpaceRuntime<Browser>>>,
    pub homes: crate::exec_core::roots::Homes,
    pub home_bootstrap: Bootstrap,
    pub exports: BTreeMap<SpaceId, crate::exec_core::across::Source>,
    pub deadlines: BTreeMap<SpaceId, Deadline>,
    pub plans: Arc<Catalog>,
    pub spaces: Vec<(SpaceId, PlanHash)>,
    pub principals: Vec<PrincipalId>,
    pub bootstrap: Bootstrap,
    pub bootstraps: BTreeMap<SpaceId, Bootstrap>,
    pub idle: Duration,
}

#[derive(Clone)]
pub(crate) struct Endpoint {
    pub roles: SpaceRoles,
    pub queue: Arc<Queue>,
    pub plans: Arc<PlanAssets>,
}

#[derive(Clone)]
pub(crate) enum Root {
    Sessions(Endpoint, Arc<commonfabric_core_ir::identity::SpaceIdentity>),
    Source(Arc<Snapshot>),
}

impl Root {
    pub(crate) fn endpoint(&self) -> Option<&Endpoint> {
        match self {
            Self::Sessions(e, _) => Some(e),
            Self::Source(..) => None,
        }
    }
}

pub(crate) struct Snapshot {
    space: Mutex<Option<Space<'static>>>,
    plans: Arc<PlanAssets>,
}

pub(crate) enum Live {
    Sessions(Box<Writer>),
    Source(Arc<Snapshot>),
}

pub(crate) struct Writer {
    endpoint: Endpoint,
    core: ExecSpaceCore,
    running: Option<Running>,
    step: Option<crate::queue::Step>,
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.endpoint.queue.finish();
    }
}

impl Backend for Browser {
    type Writer = Live;
    type Root = Root;

    fn take_service(&self, live: &mut Live) -> bool {
        let Live::Sessions(writer) = live else {
            unreachable!()
        };
        writer.step = writer.endpoint.queue.take_step();
        writer
            .step
            .as_ref()
            .is_some_and(crate::queue::Step::needs_sync)
    }

    fn open(&self, record: &crate::directory::Record, limits: &Limits) -> HostResult<Live> {
        let id = record.space_id;
        let path = record.path.clone();
        let index = self
            .spaces
            .binary_search_by_key(&id, |e| e.0)
            .map_err(|_| "Unknown space")?;
        let plans = self.plans.load(self.spaces[index].1)?;
        if self.exports.contains_key(&id) {
            if !path.is_file() {
                return Err("Missing snapshot source".into());
            }
            let store = Store::open(path)?;
            if let Some(generation) = record.generation
                && store
                    .reader()?
                    .read(|s| Ok(s.image_positions()?.generation))?
                    != generation
            {
                return Err("Space restore generation mismatch".into());
            }
            let (bound, journal) = crate::queue::journal(&store)?;
            let space = Space::open(id, store, bound, journal)?;
            let mut members = crate::plans::open(space.store(), 1)?;
            members.load(self.spaces[index].1)?;
            return Ok(Live::Source(Arc::new(Snapshot {
                space: Mutex::new(Some(space)),
                plans,
            })));
        }
        let config = SpaceConfig {
            id: id.to_vec(),
            database: path,
            limits: limits.clone(),
        };
        let queue = config.queue(true)?;
        let mut core = ExecSpaceCore::new(
            plans.clone(),
            self.homes
                .get(&id)
                .map_or_else(|| self.principals.clone(), |h| vec![h.owner]),
            if self.homes.contains_key(&id) {
                self.home_bootstrap.clone()
            } else {
                self.bootstraps
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| self.bootstrap.clone())
            },
        );
        let roles = self
            .homes
            .get(&id)
            .map_or_else(|| self.roles[&id].clone(), |h| SpaceRoles::home(h.owner));
        core.route_roots(id, roles.clone(), self.homes.clone());
        let running = Running::open(&config, &mut core, &queue, record.generation)?;
        let roles = roles.with_members(running.store().members());
        core.cache_members(running.store())?;
        Ok(Live::Sessions(Box::new(Writer {
            endpoint: Endpoint {
                queue,
                plans,
                roles,
            },
            core,
            running: Some(running),
            step: None,
        })))
    }

    fn process(&self, live: &mut Live, work: &mut Work<Root>) -> HostResult<Root> {
        let live = match live {
            Live::Sessions(writer) => writer,
            Live::Source(source) => {
                let generation = source
                    .space
                    .lock()
                    .map_err(|_| "Source fault")?
                    .as_ref()
                    .ok_or("Closed source")?
                    .durable()
                    .generation;
                work.record.check_generation(generation)?;
                return Ok(Root::Source(source.clone()));
            }
        };
        match work.turn {
            Turn::Wake => {
                let generation = live
                    .running
                    .as_ref()
                    .unwrap()
                    .store()
                    .reader()?
                    .read(|s| Ok(s.image_positions()?.generation))?;
                work.record.check_generation(generation)?;
            }
            Turn::Due(_) => {
                work.record.next_due = None;
                let rule = self
                    .deadlines
                    .get(&work.id)
                    .ok_or("Missing scheduled rule")?
                    .resolve(
                        work.id,
                        &live.endpoint.plans,
                        live.running.as_ref().unwrap().store(),
                    )?;
                if role(PrincipalId(rule.installer), &live.endpoint.roles)
                    .is_some_and(Role::can_write)
                    && !live.endpoint.queue.schedule(&rule)?
                {
                    work.record.next_due = Some(
                        std::time::SystemTime::now()
                            + Duration::from_millis(work.limits.retry_after_ms.into()),
                    );
                }
                *work.more = true;
            }
            Turn::Service => {
                if let Some(step) = live.step.take() {
                    *work.more = live.running.as_mut().unwrap().step(
                        &live.endpoint.queue,
                        &mut live.core,
                        work.worlds,
                        step,
                    )?;
                }
            }
            _ => return Err("Unexpected browser turn".into()),
        }
        Ok(Root::Sessions(
            live.endpoint.clone(),
            live.core.connections(),
        ))
    }

    fn park(&self, live: &mut Option<Live>, _: &ParkSchedule) -> HostResult<()> {
        let mut writer = match live.take().unwrap() {
            Live::Sessions(writer) => writer,
            Live::Source(source) => {
                let mut space = source.space.lock().unwrap_or_else(|e| e.into_inner());
                return Ok(space.take().unwrap().park()?);
            }
        };
        let running = writer.running.take().unwrap();
        let queue = writer.endpoint.queue.clone();
        drop(writer);
        running.park(&queue)
    }

    fn idle(&self, root: &Root) -> Option<Duration> {
        root.endpoint()
            .is_none_or(|e| e.queue.idle())
            .then_some(self.idle)
    }
}

impl super::SpaceRuntime<Browser> {
    pub(crate) fn home_sources(&self) -> crate::exec_core::roots::Homes {
        self.shared.core.homes.clone()
    }

    pub(crate) fn watch_home(
        &self,
        actor: PrincipalId,
    ) -> Option<tokio::sync::watch::Receiver<Option<Arc<crate::exec_core::roots::Snapshot>>>> {
        self.shared
            .core
            .homes
            .get(&crate::exec_core::roots::address(actor))
            .map(|h| h.updates.subscribe())
    }

    pub(crate) async fn ensure_home(&self, id: SpaceId, actor: PrincipalId) -> HostResult<()> {
        let homes = &self.shared.core.homes;
        if let Some(home) = homes.get(&id)
            && role(actor, &SpaceRoles::home(home.owner)) != Some(Role::Owner)
        {
            return Err("Private space".into());
        }
        let home = crate::exec_core::roots::address(actor);
        if home != id
            && homes
                .get(&home)
                .is_some_and(|h| h.updates.borrow().is_none())
        {
            if let Some(peer) = &self.shared.core.remote {
                peer.upgrade()
                    .ok_or("Home server stopped")?
                    .access(home, |_| ())
                    .await?;
            } else {
                self.access(home, |_| ()).await?;
            }
        }
        Ok(())
    }

    pub(crate) fn has_sessions(&self, id: SpaceId) -> bool {
        let core = &self.shared.core;
        !core.exports.contains_key(&id) && core.spaces.binary_search_by_key(&id, |e| e.0).is_ok()
    }

    /// Foreign subscriptions are one-shot reads. A new request rechecks the grant.
    pub(crate) async fn snapshot(
        &self,
        consumer: SpaceId,
        actor: crate::session::ActingSession,
        session: BrowserSession,
        request: crate::protocol::SubscribeMessage,
    ) -> crate::protocol::ServerMessage {
        use crate::protocol::{Refusal, RefusalMessage, ServerMessage};
        let sub_id = request.sub_id;
        let request_id = request.request_id;
        let refusal = |reason| {
            ServerMessage::Refusal(RefusalMessage {
                seq: 0,
                sub_id,
                request_id,
                reason,
            })
        };
        let Ok(id) = SpaceId::try_from(request.space.as_slice()) else {
            return refusal(Refusal::Refused);
        };
        let Some(&binding) = self
            .shared
            .core
            .exports
            .get(&id)
            .filter(|b| b.consumer == consumer)
        else {
            return refusal(Refusal::Refused);
        };
        let roles = self.shared.core.roles[&id].clone();
        let result = self
            .access(id, move |root| {
                let Root::Source(source) = root else {
                    return Err("Expected source".into());
                };
                let guard = source.space.lock().map_err(|_| "Source fault")?;
                let space = guard.as_ref().ok_or("Source closed")?;
                if !role(
                    actor.principal,
                    &roles.with_members(space.store().members()),
                )
                .is_some_and(Role::can_read)
                {
                    return Err("Space read refused".into());
                }
                binding.first(space, &source.plans, actor, session, request)
            })
            .await;
        match result {
            Ok(Ok(first)) => ServerMessage::First(first),
            Ok(Err(_)) => refusal(Refusal::Refused),
            Err(_) => refusal(Refusal::Busy {
                retry_after_ms: self.shared.limits.retry_after_ms,
            }),
        }
    }
}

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
        let mut effects = Effects::open(store, &registry)?;
        let now = effects.now(&mut sequencing)?;
        effects.dispatcher()?.start_ready(&registry, now)?;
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
        let reply = self.core.subscribe(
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
                self.effects
                    .dispatcher()?
                    .start_ready(&self.registry, now)?;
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
    pub(crate) fn open(mut store: Store, registry: &Registry) -> HostResult<Self> {
        let block = ingress(&mut store)?;
        let admission = ReadAdmission::open(&store, AdmissionConfig::default(), block)?;
        let dispatcher = OutboxDispatcher::open(store, registry.specs().clone())?;
        Ok(Self {
            dispatcher: Some(dispatcher),
            deferred_demand: false,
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
    pub(crate) fn can_reserve(&mut self, registry: &Registry) -> HostResult<bool> {
        let outbox = self.dispatcher()?.outbox();
        for id in outbox.ready()? {
            if let Some(request) = outbox.request(id)?
                && request.state == State::Reserved
                && !can_resume(&request, registry.specs())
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

    /// Activates each subscribed, sponsored rule once per installed plan.
    pub(crate) fn activate(
        &mut self,
        core: &mut ExecSpaceCore,
        registry: &Registry,
        sequencing: &mut SequencerState,
    ) -> HostResult<Vec<BatchDelivery>> {
        let mut deliveries = vec![];
        self.deferred_demand = false;
        for (hash, id) in core.demanded_effects(registry) {
            if self.admission.needs_ingress() && !self.can_reserve(registry)? {
                self.deferred_demand = true;
                break;
            }
            let (installer, target) = core.demand_target(registry, hash, id)?;
            let mut key = b"rule\0demand".to_vec();
            key.extend(hash.0);
            key.extend(id.0.to_be_bytes());
            let now = self.now(sequencing)?;
            let Admission::New(entry) = self.admit(installer, target, key, now, now)? else {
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
            let delivery = core.activate_demand(resources, registry, hash, id, entry, now)?;
            deliveries.push(delivery);
        }
        Ok(deliveries)
    }

    /// Advances one response at a time so queued browser work can interleave.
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
        let deadline = dispatcher.drive(registry, now.max(wall), wake)?;
        let delivery = core.receive_effect(dispatcher, registry, sequencing, now)?;
        if delivery.is_some() {
            wake.wake_by_ref();
        }
        Ok((delivery, deadline))
    }
}
