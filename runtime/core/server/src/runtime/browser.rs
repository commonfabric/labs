//! Runs browser requests through the directory's single-writer lanes.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use commonfabric_core_exec::{
    client::BrowserSession,
    roles::{Role, SpaceRoles, role},
    rules::{Rule, Trigger},
};
use commonfabric_core_ir::plan::{PlanHash, RuleId, RulePrincipal, RuleTrigger};
use commonfabric_core_store::{
    binding::Store,
    events::EventTarget,
    two_commit::{Space, Usage},
};
use commonfabric_core_store::{events::PrincipalId, park::ParkSchedule};

use super::{
    Turn,
    backend::{Backend, Work},
};
use crate::{
    HostResult,
    directory::SpaceId,
    exec_core::{Bootstrap, ExecSpaceCore},
    http::PlanAssets,
    queue::{Limits, Queue, Running, SpaceConfig},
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
